// SPDX-License-Identifier: MPL-2.0
//! Updating the app while several of its windows are open. Every window is its
//! own process, as in the app: this program copies itself into a temporary
//! install folder and starts from there, without showing anything. The Kit's
//! agreement and records are real; the network and the installer are not.
#[path = "support/updater.rs"]
mod updater;
use updater::{UpdateBackend, scripted};

use maktab_kit::{
    files::{self, Answer},
    recent::Store,
    settings,
    shared::{self, Choices, Language, Theme},
    update::{
        Lang, ReleaseAsset, StagedUpdate, TransferError, UpdateConfig,
        peers::{Handoff, Initiator, Progress, Stopped},
    },
};
use shara2e7_slint::{
    Command as Edit, EditorWindow, RecentFiles, UpdatePhase, launch,
    reopen::start_window,
    update::{RELEASE_PUB_HEX, UpdateInjection, parse_release_public_key},
};
use slint::{
    ComponentHandle, SharedString,
    platform::{Key, WindowEvent},
};
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const ROOT: &str = "SHARA2E7_TEST_ROOT";
const NAME: &str = "SHARA2E7_TEST_NAME";
const VERSION: &str = "SHARA2E7_TEST_VERSION";
const EXE: &str = if cfg!(windows) {
    "shara2e7.exe"
} else {
    "shara2e7"
};
const PATIENCE: Duration = Duration::from_secs(90);

fn main() {
    match std::env::var_os(ROOT) {
        Some(root) => window(Path::new(&root)),
        None => {
            every_window_comes_back_once_and_any_cancel_keeps_them_all();
            nothing_closes_while_the_records_cannot_be_written();
            other_windows_share_the_look_and_leave_this_one_alone();
            println!("windows: 3 passed");
        }
    }
}

// ---------------------------------------------------------------------------
// A window
// ---------------------------------------------------------------------------

fn config(root: &Path, version: &str) -> UpdateConfig {
    UpdateConfig::with_dirs(
        "Shara2e7",
        "شرائح",
        version,
        "https://example.invalid/release.json",
        parse_release_public_key(RELEASE_PUB_HEX).unwrap(),
        root.join("install"),
        root.join("staging"),
    )
}

fn append(path: &Path, line: &str) {
    let mut file = fs::File::options()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    file.write_all(format!("{line}\n").as_bytes()).unwrap();
}

/// The installer of the test only says that it ran.
struct Installer {
    root: PathBuf,
}

impl UpdateBackend for Installer {
    fn check_and_stage(
        &self,
        _: &UpdateConfig,
        _: &AtomicBool,
        _: &AtomicBool,
    ) -> Result<Option<StagedUpdate>, TransferError> {
        Ok(Some(StagedUpdate {
            version: "0.2.0".into(),
            target: "test".into(),
            path: "setup".into(),
            asset: ReleaseAsset {
                size: 1,
                sha256: "0".repeat(64),
                url: None,
                filename: None,
            },
        }))
    }

    fn install(
        &self,
        initiator: &Initiator,
        _: &UpdateConfig,
        staged: &StagedUpdate,
        _: Lang,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Handoff<()>, Stopped> {
        initiator.update(
            &staged.version,
            cancel,
            progress,
            || {
                append(&self.root.join("replaced"), "");
                Ok(())
            },
            |()| Ok(()),
        )
    }
}

/// `A` updates, `C` has unsaved work, `D` is empty. The others show a file.
/// `start` is a start of the new version: it says what it opened and ends.
fn window(root: &Path) {
    let name = std::env::var(NAME).unwrap();
    let version = std::env::var(VERSION).unwrap();
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    i_slint_backend_testing::init_integration_test_with_system_time();
    let log = root.join(format!("{name}.log"));
    let ended = log.clone();
    let closed = Arc::new(AtomicBool::new(false));
    let updates = UpdateInjection {
        config: config(root, &version),
        // Only A needs a scripted feed and installer. Every other window
        // runs the production controller with background downloads disabled.
        installed: false,
        backend: (name == "A").then(|| scripted(Arc::new(Installer { root: root.into() }))),
        on_exit: Arc::new({
            let closed = closed.clone();
            move || {
                append(&ended, "closed for the update");
                closed.store(true, Ordering::Relaxed);
                slint::quit_event_loop().unwrap();
            }
        }),
        // A file stands for the file window of the system.
        choosing: || {
            let of = |name| std::env::var(name).unwrap();
            Path::new(&of(ROOT))
                .join(format!("{}.choosing", of(NAME)))
                .exists()
        },
    };
    let (another, rest) = launch::from_window(&args);
    let file = rest.first().map(PathBuf::from);
    shara2e7_slint::keep_unsaved_work_in(Some(root.join("recovery")));
    let ui = start_window(
        &args,
        file.clone(),
        || Ok(config(root, &version)),
        Some(updates),
    )
    .unwrap();
    assert!(!ui.get_offer_open(), "saved before the update");
    // The files of the test are temporary ones, which the list leaves out.
    maktab_kit::recent::stand_in_temporary(root.join("none"));
    launch::remember_files(&ui, file.as_deref(), Some(root.join("data")));
    if another {
        // Another window of the test started this one.
        let mut line = format!(
            "{}|{}|rtl={}|dark={}|dirty={}",
            ui.get_document_name(),
            ui.get_count(),
            ui.get_ui_rtl(),
            ui.get_dark(),
            ui.get_dirty()
        );
        if !ui.get_read_only() {
            ui.invoke_action(Edit::TextBox);
            line += &format!("|text rtl={}", ui.get_selection().rtl);
        }
        append(&root.join("opened"), &line);
        return;
    }
    if name == "start" {
        let line = format!(
            "{}|{}|{}|{}|{}|{}",
            ui.get_document_name(),
            ui.get_current(),
            ui.get_zoom(),
            ui.get_pan_x(),
            ui.get_lost_document(),
            ui.get_lost_windows()
        );
        append(&root.join("opened"), &line);
        return;
    }
    ui.show().unwrap();
    match name.as_str() {
        "A" => {
            ui.invoke_navigate(4);
            ui.set_zoom(200);
            ui.set_pan_x(-64.);
        }
        "B" => ui.invoke_navigate(1),
        "C" => {
            ui.invoke_action(Edit::TextBox);
            assert!(ui.get_dirty());
        }
        _ => {}
    }
    let timer = slint::Timer::default();
    let (weak, root) = (ui.as_weak(), root.to_owned());
    let (last, checked) = (RefCell::new(String::new()), Cell::new(false));
    let shown = RefCell::new(String::new());
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(20),
        move || {
            // The event loop runs due timers once more before it quits.
            if closed.load(Ordering::Relaxed) {
                return;
            }
            let ui = weak.unwrap();
            let state = format!(
                "{:?} asking={} frozen={} dirty={} {}",
                ui.get_update_phase(),
                ui.get_update_asking(),
                ui.get_update_installing(),
                ui.get_dirty(),
                ui.get_update_message()
            );
            if last.replace(state.clone()) != state {
                append(&log, &state);
            }
            act(&ui, &root, &name, &checked);
            let look = format!("rtl={} dark={}", ui.get_ui_rtl(), ui.get_dark());
            if shown.replace(look.clone()) != look {
                fs::write(root.join(format!("{name}.look")), look).unwrap();
            }
        },
    );
    slint::run_event_loop_until_quit().unwrap();
}

fn look(language: Language, theme: Theme) -> Choices {
    Choices {
        language: Some(language),
        theme: Some(theme),
        ..Choices::default()
    }
}

/// What the test asks of the window: a file that is taken away is an order.
fn act(ui: &EditorWindow, root: &Path, name: &str, checked: &Cell<bool>) {
    let told = |what: &str| fs::remove_file(root.join(format!("{name}.{what}"))).is_ok();
    if name == "A" && !checked.replace(true) {
        ui.invoke_check_updates();
    }
    let ready = matches!(
        ui.get_update_phase(),
        UpdatePhase::Available | UpdatePhase::Blocked
    );
    if ready && told("update") {
        ui.invoke_install_update();
    }
    if ui.get_update_phase() == UpdatePhase::Waiting && told("cancel") {
        ui.invoke_dismiss_update();
    }
    if ui.get_update_asking() {
        if told("refuse") {
            ui.invoke_update_answer(false);
        } else if told("save") {
            let path = root.join("C.pptx");
            assert!(ui.invoke_save_to(path.to_string_lossy().as_ref().into(), false));
            ui.invoke_update_answer(true);
        }
    }
    if told("new") {
        ui.invoke_focus_canvas();
        let control = SharedString::from(Key::Control);
        let press = |text: SharedString| {
            ui.window().dispatch_event(WindowEvent::KeyPressed { text });
        };
        let release = |text: SharedString| {
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
        };
        // The same key on an Arabic keyboard.
        let letter = if ui.get_ui_rtl() { "ى" } else { "n" };
        press(control.clone());
        press(letter.into());
        release(letter.into());
        release(control);
    }
    if told("open") {
        let path = root.join("B.pptx");
        assert!(ui.invoke_open_file(path.to_string_lossy().as_ref().into()));
    }
    if told("choose") {
        let both = ["A.pptx", "B.pptx"].map(|name| root.join(name)).to_vec();
        files::stand_in(move |_| Answer::Files(both.clone()));
        ui.invoke_ask_files();
    }
    if told("recent") {
        // The file opened last is the first of the list.
        ui.global::<RecentFiles>().invoke_refresh();
        ui.global::<RecentFiles>().invoke_open(0);
    }
    if told("arabic") {
        assert!(settings::change(look(Language::Arabic, Theme::Dark)));
    }
    if told("close") {
        slint::quit_event_loop().unwrap();
    }
}

// ---------------------------------------------------------------------------
// The test
// ---------------------------------------------------------------------------

struct App {
    root: PathBuf,
    windows: Vec<(String, Child)>,
}

impl App {
    fn new(name: &str) -> Self {
        // Windows can name the temporary folder in short, like RUNNER~1. The
        // Kit knows the windows of the app by the real path of the program.
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("shara2e7-windows-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("install")).unwrap();
        fs::create_dir_all(root.join("staging")).unwrap();
        fs::copy(
            std::env::current_exe().unwrap(),
            root.join("install").join(EXE),
        )
        .unwrap();
        // The settings that all windows of this test share.
        shared::Store::at(root.join("shared"))
            .change(&look(Language::English, Theme::Light))
            .unwrap();
        let deck = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/Tideline.pptx");
        for name in ["A", "B", "X"] {
            fs::copy(&deck, root.join(format!("{name}.pptx"))).unwrap();
        }
        Self {
            root,
            windows: vec![],
        }
    }

    fn start(&mut self, name: &str, version: &str, file: Option<&str>) {
        let mut command = Command::new(self.root.join("install").join(EXE));
        command
            .args(file.map(|f| self.root.join(f)))
            .env(ROOT, &self.root)
            .env(NAME, name)
            .env(VERSION, version)
            .env("MAKTAB_SETTINGS_DIR", self.root.join("shared"))
            // Not what the person at this computer chose in an older version.
            .env("APPDATA", self.root.join("roaming"))
            .env("LOCALAPPDATA", self.root.join("local"))
            .env("XDG_CONFIG_HOME", self.root.join("roaming"))
            .env("XDG_DATA_HOME", self.root.join("local"))
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        // A copy that was just written can be busy for a moment.
        let mut child = None;
        until("the window to start", || {
            child = command.spawn().ok();
            child.is_some()
        });
        self.windows.push((name.into(), child.unwrap()));
    }

    fn open(&mut self, name: &str, file: Option<&str>) {
        self.start(name, "0.1.0", file);
        self.until(name, if name == "A" { "is available" } else { "Idle" });
    }

    fn order(&self, order: &str) {
        fs::write(self.root.join(order), "").unwrap();
    }

    fn log(&self, name: &str) -> Vec<String> {
        lines(&self.root.join(format!("{name}.log")))
    }

    /// Wait until the last thing the window said contains `what`.
    fn until(&self, name: &str, what: &str) {
        let deadline = Instant::now() + PATIENCE;
        while !self.log(name).last().is_some_and(|l| l.contains(what)) {
            assert!(
                Instant::now() < deadline,
                "{name} never said {what:?}: {:#?}",
                self.log(name)
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn running(&mut self) -> Vec<String> {
        self.windows
            .retain_mut(|(_, child)| child.try_wait().unwrap().is_none());
        self.windows.iter().map(|(name, _)| name.clone()).collect()
    }

    fn records(&self) -> usize {
        fs::read_dir(self.root.join("staging/reopen"))
            .into_iter()
            .flatten()
            .filter(|f| {
                let path = f.as_ref().unwrap().path();
                path.extension().is_some_and(|e| e == "json")
            })
            .count()
    }

    /// Everything the starts of the new version opened, sorted.
    fn opened(&self) -> Vec<String> {
        let mut opened = lines(&self.root.join("opened"));
        opened.sort();
        opened
    }

    /// Everything known about the windows, for a test that failed.
    fn report(&mut self) {
        for (name, child) in &mut self.windows {
            let log = lines(&self.root.join(format!("{name}.log")));
            eprintln!("{name}: exit {:?}, said {log:#?}", child.try_wait());
        }
        let staging = self.root.join("staging");
        for folder in [staging.clone(), staging.join("reopen")] {
            let files = fs::read_dir(&folder)
                .map(|files| files.flatten().map(|f| f.file_name()).collect::<Vec<_>>());
            eprintln!("{}: {files:?}", folder.display());
        }
        eprintln!("opened: {:?}", self.opened());
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.report();
        }
        for (_, child) in &mut self.windows {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn lines(path: &Path) -> Vec<String> {
    let text = fs::read_to_string(path).unwrap_or_default();
    text.lines().map(Into::into).collect()
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn every_window_comes_back_once_and_any_cancel_keeps_them_all() {
    let mut app = App::new("all");
    app.open("A", Some("A.pptx"));
    app.open("B", Some("B.pptx"));
    app.open("C", None);
    app.open("D", None);
    let everyone = ["A", "B", "C", "D"];

    // The user cancels in the window with unsaved work.
    app.order("A.update");
    app.until("C", "asking=true");
    // The others agreed. They take no edits and say why.
    app.until("B", "Another Shara2e7 window is updating");
    app.until("D", "frozen=true");
    app.order("C.refuse");
    app.until("A", "canceled in another Shara2e7 window");
    for name in everyone {
        app.until(name, "asking=false frozen=false");
    }
    app.until("C", "dirty=true");
    assert_eq!(app.running(), everyone);
    assert_eq!(app.records(), 0);

    // The user cancels in the window that updates.
    app.order("A.update");
    app.until("C", "asking=true");
    app.until("A", "Checking the other Shara2e7 windows");
    app.order("A.cancel");
    app.until("A", "is available");
    for name in everyone {
        app.until(name, "asking=false frozen=false");
    }
    assert_eq!(app.running(), everyone);
    assert_eq!(app.records(), 0);
    assert!(!app.root.join("replaced").exists());

    // This time the unsaved work is saved, and every window closes, but not
    // while the user chooses a file in one of them.
    app.order("B.choosing");
    app.order("A.update");
    app.until("C", "asking=true");
    app.order("C.save");
    app.until("C", "frozen=true");
    app.until("D", "frozen=true");
    std::thread::sleep(Duration::from_millis(300));
    assert!(app.log("B").last().unwrap().contains("frozen=false"));
    assert_eq!(app.running(), everyone);
    assert!(!app.root.join("replaced").exists());
    fs::remove_file(app.root.join("B.choosing")).unwrap();
    until("every window to close", || app.running().is_empty());
    for name in everyone {
        assert_eq!(app.log(name).last().unwrap(), "closed for the update");
    }
    assert_eq!(lines(&app.root.join("replaced")).len(), 1);
    let copies = fs::read_dir(app.root.join("recovery")).unwrap().flatten();
    let mut copies = copies.map(|file| file.path());
    let copy = copies.find(|path| path.extension().is_some_and(|e| e == "pptx"));
    assert_eq!(copy, None, "the work is saved");
    // The empty window has nothing to bring back.
    assert_eq!(app.records(), 3);

    // A file opened by hand brings nothing else with it.
    app.start("start", "0.2.0", Some("X.pptx"));
    until("X to open", || app.running().is_empty());
    assert_eq!(app.opened(), ["X.pptx|0|100|0||false"]);
    assert_eq!(app.records(), 3);
    fs::remove_file(app.root.join("opened")).unwrap();

    // The new version brings back the rest. One file is gone meanwhile.
    fs::remove_file(app.root.join("B.pptx")).unwrap();
    app.start("start", "0.2.0", None);
    let expected = [
        "A.pptx|4|200|-64||false",
        "C.pptx|0|100|0||false",
        "|0|100|0|B.pptx|false",
    ];
    until("three windows", || app.opened().len() >= 3);
    assert_eq!(app.opened(), expected);
    until("the first of them to end", || app.running().is_empty());
    until("the records to go", || app.records() == 0);

    // The next start is an ordinary one.
    app.start("start", "0.2.0", None);
    until("the last start", || app.running().is_empty());
    assert_eq!(app.opened().len(), 4);
    assert!(app.opened().contains(&"|0|100|0||false".into()));
}

fn nothing_closes_while_the_records_cannot_be_written() {
    let mut app = App::new("records");
    fs::write(app.root.join("staging/reopen"), "in the way").unwrap();
    app.open("A", Some("A.pptx"));
    app.open("B", Some("B.pptx"));
    app.order("A.update");
    app.until("A", "Close the other Shara2e7 windows");
    app.until("A", "Waiting asking=false frozen=false");
    // B was not closed, and can be used.
    app.until("B", "asking=false frozen=false");
    assert_eq!(app.running(), ["A", "B"]);
    assert!(!app.root.join("replaced").exists());

    // The user closes it, and the update goes on by itself.
    app.order("B.close");
    until("both to end", || app.running().is_empty());
    assert_eq!(app.log("A").last().unwrap(), "closed for the update");
    assert_eq!(lines(&app.root.join("replaced")).len(), 1);
}

fn other_windows_share_the_look_and_leave_this_one_alone() {
    let mut app = App::new("another");
    app.start("C", "0.1.0", None);
    app.until("C", "dirty=true");
    let told = |app: &App, order: &str, starts: usize| {
        app.order(order);
        until("another window", || app.opened().len() == starts);
    };
    told(&app, "C.new", 1);
    assert_eq!(
        app.opened(),
        ["|1|rtl=false|dark=false|dirty=false|text rtl=false"]
    );
    // An open window follows what the user chooses in another one.
    app.open("D", None);
    app.order("C.arabic");
    for name in ["C", "D"] {
        until("the other language", || {
            lines(&app.root.join(format!("{name}.look"))) == ["rtl=true dark=true"]
        });
    }
    app.order("D.close");
    until("D to end", || app.running() == ["C"]);
    told(&app, "C.new", 2);
    told(&app, "C.open", 3);
    assert_eq!(
        app.opened(),
        [
            "B.pptx|6|rtl=true|dark=true|dirty=false",
            "|1|rtl=false|dark=false|dirty=false|text rtl=false",
            "|1|rtl=true|dark=true|dirty=false|text rtl=true",
        ]
    );
    // Two files from the system's window are two more windows, and one from
    // the recent files another.
    told(&app, "C.choose", 5);
    assert_eq!(
        app.opened()
            .iter()
            .filter(|w| w.starts_with("A.pptx|"))
            .count(),
        1
    );
    // As in the windows: the files of the test are temporary ones.
    maktab_kit::recent::stand_in_temporary(app.root.join("none"));
    let recent = Store::at(app.root.join("data"));
    recent.opened(&app.root.join("A.pptx")).unwrap();
    told(&app, "C.recent", 6);
    assert_eq!(
        app.opened()
            .iter()
            .filter(|w| w.starts_with("A.pptx|"))
            .count(),
        2
    );
    let mut names: Vec<_> = recent
        .read()
        .files
        .iter()
        .map(|e| e.path.file_name().unwrap().to_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["A.pptx", "B.pptx"]);
    // The file that is open already does not open a second time.
    app.start("B", "0.1.0", Some("B.pptx"));
    app.until("B", "dirty=false");
    app.order("B.recent");
    until("the order", || !app.root.join("B.recent").exists());
    std::thread::sleep(Duration::from_secs(1));
    told(&app, "B.new", 7);
    assert_eq!(
        app.opened()
            .iter()
            .filter(|w| w.starts_with("B.pptx|"))
            .count(),
        2
    );
    app.order("B.close");
    until("B to end", || app.running() == ["C"]);
    // The first window still holds its unsaved work.
    assert_eq!(app.running(), ["C"]);
    assert_eq!(app.log("C").len(), 1);
    app.order("C.close");
    until("the window to end", || app.running().is_empty());
}
