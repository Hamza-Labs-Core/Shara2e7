// SPDX-License-Identifier: MPL-2.0
//! End-to-end integration tests driving the REAL production `EditorWindow`
//! constructor (`editor_with_updater`) with ONE injected `UpdateBackend` + exit hook per window through a real Slint
//! event loop.
//!
//! Exercises:
//! 1. Delayed handoff freezing ALL presentation/slide/shape/notes/toolbar/grid/zoom/
//!    navigation/palette/a11y mutations and rejecting palette "Check for updates"
//! 2. Real `WindowEvent::CloseRequested` during active checks, delayed successful
//!    handoff, and failed handoff recovery
//! 3. Safe default Save As / Export paths, and rejecting Save/Export inside the managed
//!    install dir (bilingual error, deck stays dirty)
//! 4. The question about unsaved changes: Save, Cancel update and Discard changes, and what each
//!    leaves for the new version to open
//! 5. Pending inspector draft applied before that question
//! 6. Calling the update off from the banner while the question is open
//! 7. Reachable bilingual UI Cancel control (`Cancel` / `إلغاء` button and `Escape`)
//!    during active checks (and forbidden during install)
//! 8. Deterministic dismissal-vs-completion race: queued successful check completion
//!    cannot resurrect the banner after dismissal
//! 9. Direct banner focus for BOTH `Shift+F6` and `Ctrl+Shift+U` while
//!    modifiers remain held across an event-loop pump, plus activation & focus restore

#[path = "support/updater.rs"]
mod updater;
use updater::{UpdateBackend, scripted};

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use maktab_kit::update::{
    AuthenticodePolicy, Lang, ReleaseAsset, StagedUpdate, TransferCause, TransferError,
    UpdateConfig, UpdateError,
    peers::{Handoff, Initiator, Progress, Stopped},
};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::update::{
    RELEASE_PUB_HEX, UpdateInjection, is_inside_install_dir, parse_release_public_key,
};
use shara2e7_slint::{
    Command, EditorWindow, Geometry, KitText, Paint, ParagraphFormat, UpdatePhase,
    editor_with_updater,
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{Color, ComponentHandle, LogicalPosition, LogicalSize, SharedString};

const PATIENCE: Duration = Duration::from_secs(30);

static TEST_DIR_SEQ: AtomicUsize = AtomicUsize::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let id = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "shara2e7-ctrl-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn pump() {
    for _ in 0..3 {
        slint::quit_event_loop().expect("queue quit");
        slint::run_event_loop().expect("run event loop");
    }
}

fn pump_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    loop {
        pump();
        if done() {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + PATIENCE;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn tap(window: &slint::Window, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
}

fn click_label(component: &impl ComponentHandle, label: &str) {
    let element = ElementHandle::find_by_accessible_label(component, label)
        .filter(|e| e.size().width > 0.)
        // A dialog is above the toolbar, which may have a button of that name.
        .last()
        .unwrap_or_else(|| panic!("no visible element labelled {label:?}"));
    let (at, size) = (element.absolute_position(), element.size());
    tap(
        component.window(),
        at.x + size.width / 2.,
        at.y + size.height / 2.,
    );
}

/// Answers the question about unsaved changes, as a screen reader does it.
fn answer(ui: &shara2e7_slint::EditorWindow, label: &str) {
    pump_until("the question", || {
        // An event brings the question up on a window that is not drawn.
        ui.window().dispatch_event(WindowEvent::PointerExited);
        ui.get_unsaved_open() && has_visible_label(ui, "Discard changes")
    });
    ElementHandle::find_by_accessible_label(ui, label)
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        // The toolbar has a Save too.
        .last()
        .unwrap()
        .invoke_accessible_default_action();
}

fn has_visible_label(component: &impl ComponentHandle, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(component, label).any(|e| e.size().width > 0.)
}

fn press_key(window: &slint::Window, text: impl Into<SharedString>) {
    let text = text.into();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
}

fn type_text(window: &slint::Window, text: &str) {
    for c in text.chars() {
        press_key(window, c.to_string());
    }
}

fn sample_staged(version: &str) -> StagedUpdate {
    StagedUpdate {
        version: version.to_owned(),
        target: "windows-x64".to_owned(),
        path: PathBuf::from(format!("Shara2e7Setup-{version}-windows-x64.exe")),
        asset: ReleaseAsset {
            size: 4096,
            sha256: "a".repeat(64),
            url: None,
            filename: None,
        },
    }
}

fn test_config_in(root: &Path) -> UpdateConfig {
    let install_dir = root.join("install");
    let staging_dir = root.join("staging");
    std::fs::create_dir_all(&install_dir).unwrap();
    std::fs::create_dir_all(&staging_dir).unwrap();
    let key = parse_release_public_key(RELEASE_PUB_HEX).unwrap();
    let mut cfg = UpdateConfig::with_dirs(
        "Shara2e7",
        "شرائح",
        "0.1.6",
        "https://github.com/Hamza-Labs-Core/Shara2e7/releases/latest/download/release.json",
        key,
        install_dir,
        staging_dir,
    );
    cfg.authenticode_policy = AuthenticodePolicy::RequireValid;
    cfg
}

enum CheckMode {
    Immediate(Result<Option<StagedUpdate>, TransferError>),
    WaitForCancel,
}

struct GateState {
    entered: bool,
    released: bool,
    outcome: Result<(), UpdateError>,
}

struct MockBackend {
    check_calls: AtomicUsize,
    handoff_calls: AtomicUsize,
    replaces_in_place: bool,
    check_mode: Mutex<CheckMode>,
    check_started: AtomicBool,
    check_completed: AtomicBool,
    check_observed_cancel: AtomicBool,
    handoff_gate: (Mutex<GateState>, Condvar),
}

impl MockBackend {
    fn new(mode: CheckMode) -> Arc<Self> {
        Self::with_in_place(mode, false)
    }

    fn with_in_place(mode: CheckMode, replaces_in_place: bool) -> Arc<Self> {
        Arc::new(Self {
            check_calls: AtomicUsize::new(0),
            handoff_calls: AtomicUsize::new(0),
            replaces_in_place,
            check_mode: Mutex::new(mode),
            check_started: AtomicBool::new(false),
            check_completed: AtomicBool::new(false),
            check_observed_cancel: AtomicBool::new(false),
            handoff_gate: (
                Mutex::new(GateState {
                    entered: false,
                    released: false,
                    outcome: Ok(()),
                }),
                Condvar::new(),
            ),
        })
    }

    fn set_check_mode(&self, mode: CheckMode) {
        self.check_started.store(false, Ordering::SeqCst);
        self.check_completed.store(false, Ordering::SeqCst);
        self.check_observed_cancel.store(false, Ordering::SeqCst);
        *self.check_mode.lock().unwrap() = mode;
    }

    /// The Kit asks this window on its event loop, so that has to run.
    fn wait_for_handoff_entered(&self, ui: &EditorWindow) {
        pump_until("the installation to start", || {
            self.handoff_gate.0.lock().unwrap().entered
        });
        // Progress reaches the banner on the next controller poll.
        pump_until("install progress", || {
            ui.get_update_phase() == UpdatePhase::Closing
        });
    }

    fn release_handoff(&self, outcome: Result<(), UpdateError>) {
        let (lock, cvar) = &self.handoff_gate;
        let mut g = lock.lock().unwrap();
        g.outcome = outcome;
        g.released = true;
        cvar.notify_all();
    }
}

impl UpdateBackend for MockBackend {
    fn check_and_stage(
        &self,
        _config: &UpdateConfig,
        _asked: &AtomicBool,
        cancelled: &AtomicBool,
    ) -> Result<Option<StagedUpdate>, TransferError> {
        self.check_calls.fetch_add(1, Ordering::SeqCst);
        self.check_started.store(true, Ordering::SeqCst);
        let wait_cancel = {
            let mode = self.check_mode.lock().unwrap();
            match &*mode {
                CheckMode::Immediate(res) => {
                    let out = res.clone();
                    self.check_completed.store(true, Ordering::SeqCst);
                    return out;
                }
                CheckMode::WaitForCancel => true,
            }
        };
        if wait_cancel {
            let deadline = Instant::now() + PATIENCE;
            while !cancelled.load(Ordering::Acquire) {
                if Instant::now() >= deadline {
                    self.check_completed.store(true, Ordering::SeqCst);
                    return Err(TransferError {
                        error: UpdateError::Network("test timeout".into()),
                        cause: TransferCause::Stalled,
                    });
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            self.check_observed_cancel.store(true, Ordering::SeqCst);
            self.check_completed.store(true, Ordering::SeqCst);
            return Err(TransferError {
                error: UpdateError::Cancelled,
                cause: TransferCause::Stalled,
            });
        }
        self.check_completed.store(true, Ordering::SeqCst);
        Ok(None)
    }

    fn install(
        &self,
        initiator: &Initiator,
        _config: &UpdateConfig,
        staged: &StagedUpdate,
        _lang: Lang,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Handoff<()>, Stopped> {
        let replace = || {
            self.handoff_calls.fetch_add(1, Ordering::SeqCst);
            let (lock, cvar) = &self.handoff_gate;
            let mut g = lock.lock().unwrap();
            g.entered = true;
            cvar.notify_all();
            let deadline = Instant::now() + PATIENCE;
            while !g.released {
                let rem = deadline.saturating_duration_since(Instant::now());
                assert!(!rem.is_zero(), "timed out waiting for handoff release");
                let (guard, _) = cvar.wait_timeout(g, rem).unwrap();
                g = guard;
            }
            g.outcome.clone()
        };
        initiator.update(&staged.version, cancel, progress, replace, |()| Ok(()))
    }

    fn replaces_in_place(&self) -> bool {
        self.replaces_in_place
    }
}

/// The presentations the new version would open: their files and views.
fn records(dir: &Path) -> Vec<String> {
    let Ok(files) = std::fs::read_dir(dir.join("staging").join("reopen")) else {
        return vec![];
    };
    files
        .map(|f| f.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .map(|p| std::fs::read_to_string(p).unwrap())
        .collect()
}

/// 0.2.0 is ready, and the presentation has unsaved work.
fn unsaved_editor(
    source: Option<PathBuf>,
) -> (
    EditorWindow,
    TempDirGuard,
    Arc<AtomicUsize>,
    Arc<MockBackend>,
) {
    let backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (ui, dir, exits) = new_editor_with_backend(backend.clone(), source);
    ui.invoke_check_updates();
    pump_until("Available banner", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
    ui.invoke_action(Command::TextBox);
    assert!(ui.get_dirty());
    (ui, dir, exits, backend)
}

fn new_editor_with_backend(
    backend: Arc<MockBackend>,
    source: Option<PathBuf>,
) -> (EditorWindow, TempDirGuard, Arc<AtomicUsize>) {
    let dir = TempDirGuard::new("editor");
    let config = test_config_in(dir.path());
    let exits = Arc::new(AtomicUsize::new(0));
    let exits_cb = exits.clone();
    let ui = editor_with_updater(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        source,
        UpdateInjection {
            config,
            installed: false,
            backend: Some(scripted(backend)),
            on_exit: Arc::new(move || {
                exits_cb.fetch_add(1, Ordering::SeqCst);
            }),
            choosing: || false,
        },
    )
    .unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    ui.invoke_focus_canvas();
    pump();
    (ui, dir, exits)
}

fn run_palette_check_for_updates(ui: &EditorWindow) {
    let t = ui.global::<KitText>();
    click_label(ui, &t.get_command_field_label());
    type_text(ui.window(), &t.get_check_for_updates());
    press_key(ui.window(), Key::Return);
}

fn delayed_handoff_freezes_edits_and_blocks_close_in_editor() {
    let backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (ui, _dir, exits) = new_editor_with_backend(backend.clone(), None);

    // 1. Check for updates via palette -> stages 0.2.0 and displays Available banner.
    run_palette_check_for_updates(&ui);
    pump_until("Available banner", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
    assert_eq!(backend.check_calls.load(Ordering::SeqCst), 1);
    assert!(!ui.get_update_installing());

    // 2. Trigger Update now -> enters delayed handoff and freezes ALL edits immediately.
    ui.invoke_install_update();
    backend.wait_for_handoff_entered(&ui);
    assert_eq!(ui.get_update_phase(), UpdatePhase::Closing);
    assert!(ui.get_update_busy());
    assert!(ui.get_update_installing());
    assert!(!has_visible_label(&ui, "Cancel"));

    // Real CloseRequested while installing MUST be kept shown (no confirm-close, no shutdown).
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    pump();
    assert!(ui.window().is_visible());
    assert!(!ui.get_confirm_close());
    assert!(ui.get_update_installing());
    assert_eq!(exits.load(Ordering::SeqCst), 0);

    // Attempt slide/shape/notes/paint/draft/save/present/shortcuts/grid/zoom/a11y: ALL rejected.
    ui.invoke_action(Command::TextBox);
    ui.invoke_action(Command::Title);
    ui.invoke_action(Command::Duplicate);
    ui.invoke_notes_changed("mutated".into());
    ui.invoke_text_changed("mutated".into());
    ui.invoke_paint(Paint::Background, Color::from_rgb_u8(38, 134, 235));
    assert_eq!(ui.invoke_draft(Geometry::Left, "200".into()), 0);
    assert!(!ui.invoke_save_to("mutated.pptx".into(), false));
    ui.invoke_present(false);
    press_key(ui.window(), Key::F5);
    for label in ["Text box", "Grid", "Zoom in", "Zoom out"] {
        if let Some(btn) = ElementHandle::find_by_accessible_label(&ui, label).next() {
            assert_eq!(
                btn.accessible_enabled(),
                Some(false),
                "{label} must be disabled while update_installing is true"
            );
            btn.invoke_accessible_default_action();
        }
    }
    assert!(!ui.get_dirty());
    assert_eq!(ui.get_count(), 1);
    assert!(!ui.get_selection().active);
    assert!(ui.get_notes().is_empty());
    assert!(!ui.get_presenting());

    // 3. Palette "Check for updates" during handoff MUST be rejected without starting
    //    a second worker or overwriting Closing.
    run_palette_check_for_updates(&ui);
    pump();
    assert_eq!(backend.check_calls.load(Ordering::SeqCst), 1);
    assert_eq!(ui.get_update_phase(), UpdatePhase::Closing);
    assert!(ui.get_update_installing());

    // Dismiss during handoff is also ignored.
    ui.invoke_dismiss_update();
    assert_eq!(ui.get_update_phase(), UpdatePhase::Closing);
    assert!(ui.get_update_installing());

    // 4. Release handoff with Ok(()) -> clean revalidation passes and exit hook fires
    //    (proving CloseRequested did NOT shut down the updater!).
    backend.release_handoff(Ok(()));
    pump_until("exit hook fired", || exits.load(Ordering::SeqCst) == 1);
    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);
}

fn editor_handoff_failure_unfreezes_and_restores_close_handling() {
    let backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (ui, _dir, exits) = new_editor_with_backend(backend.clone(), None);

    ui.invoke_check_updates();
    pump_until("Available banner", || {
        ui.get_update_phase() == UpdatePhase::Available
    });

    ui.invoke_install_update();
    backend.wait_for_handoff_entered(&ui);
    assert!(ui.get_update_installing());

    // CloseRequested during handoff is blocked cleanly.
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    pump();
    assert!(ui.window().is_visible());

    // Fail handoff -> must unfreeze editing, surface RelaunchFailed, and NOT exit.
    backend.release_handoff(Err(UpdateError::LaunchFailed("spawn failed".into())));
    pump_until("RelaunchFailed banner", || {
        ui.get_update_phase() == UpdatePhase::RelaunchFailed
    });
    assert_eq!(exits.load(Ordering::SeqCst), 0);
    assert!(!ui.get_update_installing());
    assert!(!ui.get_update_busy());

    // Editing is cleanly restored and CloseRequested now triggers normal dirty confirmation.
    ui.invoke_action(Command::TextBox);
    ui.invoke_text_changed("Restored".into());
    assert!(ui.get_selection().active);
    assert_eq!(ui.get_body(), "Restored");
    assert!(ui.get_dirty());

    ui.window().dispatch_event(WindowEvent::CloseRequested);
    pump();
    assert!(ui.get_confirm_close());
    assert!(ui.window().is_visible());
}

fn install_dir_save_rejection_and_handoff_protection() {
    let backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (ui, dir, exits) = new_editor_with_backend(backend.clone(), None);
    let install_dir = dir.path().join("install");

    // 1. Default Save As & Export paths are absolute and outside install_dir.
    let default_save = PathBuf::from(ui.invoke_default_save_target(false).as_str());
    let default_export = PathBuf::from(ui.invoke_default_save_target(true).as_str());
    assert!(default_save.is_absolute());
    assert!(default_export.is_absolute());
    assert_eq!(default_save.file_name().unwrap(), "Presentation.pptx");
    assert_eq!(default_export.file_name().unwrap(), "Export.pptx");
    assert!(!is_inside_install_dir(&default_save, &install_dir));
    assert!(!is_inside_install_dir(&default_export, &install_dir));

    // 2. Reject Save & Export inside install_dir with bilingual errors, keeping deck dirty.
    ui.invoke_action(Command::TextBox);
    assert!(ui.get_dirty());

    let bad_save = install_dir.join("Presentation.pptx");
    assert!(!ui.invoke_save_to(bad_save.to_string_lossy().as_ref().into(), false));
    assert!(ui.get_dirty());
    assert!(ui.get_error().contains("installation folder"));
    assert!(!bad_save.exists());

    ui.set_ui_rtl(true);
    let bad_export = install_dir.join("sub").join("..").join("Export.pptx");
    assert!(!ui.invoke_save_to(bad_export.to_string_lossy().as_ref().into(), true));
    assert!(ui.get_dirty());
    assert!(ui.get_error().contains("مجلد تثبيت التطبيق"));
    assert!(!install_dir.join("Export.pptx").exists());
    ui.set_ui_rtl(false);

    // Save to a safe path outside install_dir succeeds and clears dirty.
    let safe_save = dir.path().join("SafePresentation.pptx");
    assert!(ui.invoke_save_to(safe_save.to_string_lossy().as_ref().into(), false));
    assert!(!ui.get_dirty());

    // Setup keeps the user's files in the folder: they do not stop the update.
    ui.invoke_check_updates();
    pump_until("Available with a file in the folder", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
    let legacy = install_dir.join("legacy-deck.pptx");
    std::fs::write(&legacy, b"legacy").unwrap();
    // An open presentation in the install folder must be moved first.
    ui.set_document_path(legacy.to_string_lossy().as_ref().into());
    ui.invoke_install_update();
    assert_eq!(ui.get_update_phase(), UpdatePhase::Blocked);
    assert!(ui.get_update_message().contains("installation folder"));
    assert!(!ui.get_update_installing());
    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
    ui.set_document_path(safe_save.to_string_lossy().as_ref().into());
    backend.release_handoff(Ok(()));
    ui.invoke_install_update();
    pump_until("the update goes on", || exits.load(Ordering::SeqCst) == 1);
}

fn cancelling_the_question_keeps_everything_as_it_was() {
    let (ui, dir, exits, backend) = unsaved_editor(None);
    // A show and a dialog do not hide the question.
    ui.invoke_present(false);
    ui.invoke_install_update();
    pump_until("the question", || ui.get_update_asking());
    assert!(!ui.get_presenting());
    assert_eq!(ui.get_update_phase(), UpdatePhase::Waiting);
    assert!(!ui.get_update_installing());
    press_key(ui.window(), Key::Escape);
    pump_until("the update is offered again", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
    assert!(!ui.get_update_asking() && !ui.get_update_installing());

    // The banner's Cancel does the same while the question is open.
    ui.set_ui_rtl(true);
    ui.invoke_install_update();
    pump_until("the question again", || ui.get_update_asking());
    ui.invoke_dismiss_update();
    pump_until("the update is offered once more", || {
        ui.get_update_phase() == UpdatePhase::Available && !ui.get_update_asking()
    });

    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
    assert_eq!(exits.load(Ordering::SeqCst), 0);
    assert!(records(dir.path()).is_empty());
    assert!(ui.get_dirty() && ui.window().is_visible());
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_dirty());
}

fn the_same_update_waits_through_cancelled_and_failed_saves() {
    let (ui, dir, exits, backend) = unsaved_editor(None);
    ui.on_ask_place(|_| true);
    ui.invoke_install_update();
    for path in [PathBuf::new(), dir.path().join("missing/deck.pptx")] {
        answer(&ui, "Save");
        assert!(!ui.get_unsaved_open());
        ui.invoke_place_chosen(path.to_string_lossy().as_ref().into(), false);
        pump_until("save question returns", || ui.get_unsaved_open());
        assert!(ui.get_dirty() && ui.get_update_asking() && !ui.get_update_installing());
        assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
    }
    answer(&ui, "Save");
    let saved = dir.path().join("saved.pptx");
    ui.invoke_place_chosen(saved.to_string_lossy().as_ref().into(), false);
    backend.wait_for_handoff_entered(&ui);
    assert!(saved.is_file() && !ui.get_dirty());
    backend.release_handoff(Ok(()));
    pump_until("exit after retry", || exits.load(Ordering::SeqCst) == 1);
}

fn saving_brings_the_new_file_back_at_the_same_place() {
    let (ui, dir, exits, backend) = unsaved_editor(None);
    ui.invoke_action(Command::Blank);
    ui.invoke_action(Command::Blank);
    ui.invoke_navigate(1);
    ui.set_zoom(150);
    ui.set_pan_x(40.);
    ui.invoke_install_update();
    pump_until("the question", || ui.get_update_asking());
    answer(&ui, "Save");
    let file = dir.path().join("saved.pptx");
    type_text(ui.window(), &file.to_string_lossy());
    press_key(ui.window(), Key::Return);
    backend.wait_for_handoff_entered(&ui);
    assert!(file.is_file() && !ui.get_update_asking() && ui.get_update_installing());
    let saved = records(dir.path());
    assert_eq!(saved.len(), 1);
    assert!(saved[0].contains("saved.pptx"), "{saved:?}");
    assert!(saved[0].contains("\"2 1 150 40 0\""), "{saved:?}");
    backend.release_handoff(Ok(()));
    pump_until("exit", || exits.load(Ordering::SeqCst) == 1);
    // The new version reads the record after this process.
    assert_eq!(records(dir.path()).len(), 1);
}

fn not_saving_brings_back_only_what_was_saved() {
    for source in [None, Some(std::env::temp_dir().join("before.pptx"))] {
        let named = source.is_some();
        let (ui, dir, exits, backend) = unsaved_editor(source);
        ui.invoke_install_update();
        pump_until("the question", || ui.get_update_asking());
        answer(&ui, "Discard changes");
        backend.wait_for_handoff_entered(&ui);
        let saved = records(dir.path());
        assert_eq!(saved.len(), usize::from(named));
        assert!(saved.iter().all(|r| r.contains("before.pptx")), "{saved:?}");
        // A failed installation gives the window back with its changes.
        backend.release_handoff(Err(UpdateError::Io("disk full".into())));
        pump_until("the failure", || {
            ui.get_update_phase() == UpdatePhase::Failed && !ui.get_update_installing()
        });
        assert!(ui.get_dirty() && records(dir.path()).is_empty());
        assert_eq!(exits.load(Ordering::SeqCst), 0);
    }
}

fn a_typed_value_is_applied_before_the_question() {
    let backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (ui, dir, _exits) = new_editor_with_backend(backend.clone(), None);
    ui.invoke_check_updates();
    pump_until("Available banner", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
    ui.invoke_action(Command::Rectangle);
    let save_file = dir.path().join("draft-deck.pptx");
    assert!(ui.invoke_save_to(save_file.to_string_lossy().as_ref().into(), false));
    assert!(!ui.get_dirty());
    assert!(ui.invoke_draft(Geometry::Left, "240".into()) > 0);
    assert!(ui.get_pending_edit());

    ui.invoke_install_update();
    pump_until("the question", || ui.get_update_asking());
    assert_eq!(ui.get_selection().left, 240.0);
    assert!(!ui.get_pending_edit() && ui.get_dirty());
    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
    press_key(ui.window(), Key::Escape);
    pump_until("the update is offered again", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
}

fn a_number_that_cannot_be_used_stops_the_update() {
    let (ui, _dir, exits, backend) = unsaved_editor(None);
    let left = ui.get_selection().left;
    assert!(ui.invoke_draft(Geometry::Left, "12,x".into()) > 0);
    ui.invoke_install_update();
    pump_until("the reason", || !ui.get_error().is_empty());
    pump_until("the update is offered again", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
    assert!(ui.get_error().contains("a number you typed"));
    assert!(ui.get_pending_edit(), "it is still in its field");
    assert!(!ui.get_update_asking() && ui.window().is_visible());
    assert_eq!(ui.get_selection().left, left);
    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
    assert_eq!(exits.load(Ordering::SeqCst), 0);
    // Put right, it counts, and the question comes.
    ui.invoke_draft(Geometry::Left, "240".into());
    ui.invoke_install_update();
    pump_until("the question", || ui.get_update_asking());
    assert_eq!(ui.get_selection().left, 240.);
    press_key(ui.window(), Key::Escape);
    pump_until("the update is offered again", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
}

fn a_value_that_waits_in_a_menu_counts_before_the_update() {
    let (ui, _dir, exits, backend) = unsaved_editor(None);
    let format = ui.global::<ParagraphFormat>();
    let was = ui.get_selection().margin_top;
    format.set_waiting_kind("box-top".into());
    format.set_waiting("far".into());
    ui.invoke_install_update();
    pump_until("the reason", || !ui.get_error().is_empty());
    pump_until("the update is offered again", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
    assert_eq!(
        ui.get_error(),
        "The update stopped. Type centimeters from 0 to 55.88."
    );
    assert!(format.get_waiting_kind().is_empty());
    assert!(!ui.get_update_asking() && ui.window().is_visible());
    assert_eq!(ui.get_selection().margin_top, was);
    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
    assert_eq!(exits.load(Ordering::SeqCst), 0);
    // One that can be used is there before the question.
    format.set_waiting_kind("box-top".into());
    format.set_waiting("1".into());
    ui.invoke_install_update();
    pump_until("the question", || ui.get_update_asking());
    assert_eq!(ui.get_selection().margin_top, "1");
    press_key(ui.window(), Key::Escape);
    pump_until("the update is offered again", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
}

fn reachable_ui_cancel_and_dismissal_resurrection_race() {
    // 1. EditorWindow: Cancel active check via actual bilingual Cancel button (LTR & RTL)
    //    AND via real WindowEvent::CloseRequested.
    let backend = MockBackend::new(CheckMode::WaitForCancel);
    let (ui, _dir, _exits) = new_editor_with_backend(backend.clone(), None);

    // LTR Cancel button click.
    ui.set_ui_rtl(false);
    ui.invoke_check_updates();
    wait_until("editor worker started (LTR)", || {
        backend.check_started.load(Ordering::Acquire)
    });
    assert_eq!(ui.get_update_phase(), UpdatePhase::Checking);
    assert!(has_visible_label(&ui, "Cancel"));
    click_label(&ui, "Cancel");
    wait_until("worker observed cancel via LTR Cancel button", || {
        backend.check_observed_cancel.load(Ordering::Acquire)
    });
    pump();
    assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
    assert!(!ui.get_update_busy());
    assert!(ui.get_canvas_has_focus());

    // RTL Cancel button click.
    backend.set_check_mode(CheckMode::WaitForCancel);
    ui.set_ui_rtl(true);
    pump();
    ui.invoke_check_updates();
    wait_until("editor worker started (RTL)", || {
        backend.check_started.load(Ordering::Acquire)
    });
    assert!(has_visible_label(&ui, "إلغاء"));
    click_label(&ui, "إلغاء");
    wait_until("worker observed cancel via RTL Cancel button", || {
        backend.check_observed_cancel.load(Ordering::Acquire)
    });
    pump();
    assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
    ui.set_ui_rtl(false);
    pump();

    // Subsequent check after cancel completes cleanly.
    backend.set_check_mode(CheckMode::Immediate(Ok(None)));
    ui.invoke_check_updates();
    pump_until("Latest banner after fresh check", || {
        ui.get_update_phase() == UpdatePhase::Latest
    });

    // 2. Deterministic dismissal-vs-completion race:
    //    Worker completes Ok(Some(staged)) and queues its UI completion BEFORE
    //    the user clicks Cancel (without pumping in between!). Pumping MUST NOT
    //    resurrect the dismissed check!
    backend.set_check_mode(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    ui.invoke_check_updates();
    wait_until("race worker completed check_and_stage", || {
        backend.check_completed.load(Ordering::Acquire)
    });
    // Let the worker queue its result before the next controller poll.
    std::thread::sleep(Duration::from_millis(25));
    assert_eq!(ui.get_update_phase(), UpdatePhase::Checking);

    // Dismiss through the real Cancel UI control BEFORE pumping the queued completion!
    click_label(&ui, "Cancel");
    assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);

    // Pump the event loop so the queued completion runs -> MUST be rejected!
    pump();
    assert_eq!(
        ui.get_update_phase(),
        UpdatePhase::Idle,
        "queued check completion must never resurrect a dismissed banner"
    );
    assert!(!ui.get_update_busy());

    // 3. Real CloseRequested on EditorWindow during active check cancels worker cooperatively.
    backend.set_check_mode(CheckMode::WaitForCancel);
    ui.invoke_check_updates();
    wait_until("editor worker started before CloseRequested", || {
        backend.check_started.load(Ordering::Acquire)
    });
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    wait_until("editor CloseRequested cancelled worker", || {
        backend.check_observed_cancel.load(Ordering::Acquire)
    });
}

fn update_banner_shortcuts_immune_to_held_modifiers_in_editor() {
    // --- EditorWindow: Shift+F6 and Ctrl+Shift+U with modifiers HELD across pump() ---
    let e_backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (ui, _dir, exits) = new_editor_with_backend(e_backend.clone(), None);
    ui.invoke_check_updates();
    pump_until("editor Available", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
    ui.invoke_focus_canvas();
    assert!(ui.get_canvas_has_focus());

    // Shift+F6 while Shift remains held across pump().
    let shift: SharedString = Key::Shift.into();
    let ctrl: SharedString = Key::Control.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press_key(ui.window(), Key::F6);
    pump();
    assert!(
        ui.get_update_banner_has_focus(),
        "Shift+F6 must focus banner action directly even while Shift stays held"
    );
    assert!(!ui.get_canvas_has_focus());
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: shift.clone(),
    });

    // Escape restores canvas focus without dismissing Available.
    press_key(ui.window(), Key::Escape);
    pump();
    assert!(ui.get_canvas_has_focus());
    assert!(!ui.get_update_banner_has_focus());
    assert_eq!(ui.get_update_phase(), UpdatePhase::Available);

    // Ctrl+Shift+U while BOTH Ctrl and Shift remain held across pump().
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press_key(ui.window(), "u");
    pump();
    assert!(
        ui.get_update_banner_has_focus(),
        "Ctrl+Shift+U must focus banner action directly even while Ctrl+Shift stay held"
    );
    assert!(!ui.get_canvas_has_focus());
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: shift.clone(),
    });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: ctrl.clone() });

    // Tab to Dismiss + Return dismisses and restores canvas focus.
    press_key(ui.window(), Key::Tab);
    press_key(ui.window(), Key::Return);
    pump();
    assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
    assert!(ui.get_canvas_has_focus());

    // Restore Available via manual check, focus via Shift+F6 (Shift held), release Shift,
    // press Return to activate Update now directly!
    e_backend.release_handoff(Ok(()));
    ui.invoke_check_updates();
    pump_until("editor Available restored", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
    ui.invoke_focus_canvas();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press_key(ui.window(), Key::F6);
    pump();
    assert!(ui.get_update_banner_has_focus());
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: shift.clone(),
    });
    press_key(ui.window(), Key::Return);
    pump_until("editor Return activated Update now", || {
        exits.load(Ordering::SeqCst) == 1
    });
}

fn in_place_post_replacement_relaunch_failure_disables_superseded_controller() {
    let backend =
        MockBackend::with_in_place(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))), true);
    let (ui, _dir, exits) = new_editor_with_backend(backend.clone(), None);

    ui.invoke_check_updates();
    pump_until("Available banner for in-place handoff", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
    assert_eq!(backend.check_calls.load(Ordering::SeqCst), 1);

    ui.invoke_install_update();
    backend.wait_for_handoff_entered(&ui);
    assert!(ui.get_update_installing());

    // Post-replacement LaunchFailed: disk was already replaced on Unix!
    backend.release_handoff(Err(UpdateError::LaunchFailed(
        "spawn new binary failed".into(),
    )));
    pump_until("in-place reopen notice", || {
        ui.get_update_phase() == UpdatePhase::Latest
    });
    assert!(
        ui.get_update_message().contains("reopen") || ui.get_update_message().contains("أعد فتحه")
    );
    assert_eq!(exits.load(Ordering::SeqCst), 0);
    assert!(!ui.get_update_installing());
    assert!(!ui.get_update_busy());

    // Further manual checks and handoffs MUST be ignored in the superseded process.
    ui.invoke_check_updates();
    ui.invoke_install_update();
    pump();
    assert_eq!(backend.check_calls.load(Ordering::SeqCst), 1);
    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);
    assert_eq!(ui.get_update_phase(), UpdatePhase::Latest);
    ui.invoke_dismiss_update();
    assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);

    // Editing is unfrozen so the user can still inspect/save before manually restarting.
    ui.invoke_action(Command::TextBox);
    assert!(ui.get_selection().active);
    assert!(ui.get_dirty());
}

#[test]
fn production_update_controller_hardening_guarantees() {
    i_slint_backend_testing::init_integration_test_with_system_time();

    delayed_handoff_freezes_edits_and_blocks_close_in_editor();
    editor_handoff_failure_unfreezes_and_restores_close_handling();
    install_dir_save_rejection_and_handoff_protection();
    cancelling_the_question_keeps_everything_as_it_was();
    the_same_update_waits_through_cancelled_and_failed_saves();
    saving_brings_the_new_file_back_at_the_same_place();
    not_saving_brings_back_only_what_was_saved();
    a_typed_value_is_applied_before_the_question();
    a_number_that_cannot_be_used_stops_the_update();
    a_value_that_waits_in_a_menu_counts_before_the_update();
    reachable_ui_cancel_and_dismissal_resurrection_race();
    update_banner_shortcuts_immune_to_held_modifiers_in_editor();
    in_place_post_replacement_relaunch_failure_disables_superseded_controller();
}
