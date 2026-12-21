// SPDX-License-Identifier: MPL-2.0
//! End-to-end integration tests driving the REAL production `EditorWindow` and
//! `ViewerWindow` constructors (`editor_with_updater` / `viewer_with_updater`)
//! with ONE injected `UpdateBackend` + exit hook per window through a real Slint
//! event loop.
//!
//! Exercises:
//! 1. Delayed handoff freezing ALL presentation/slide/shape/notes/toolbar/grid/zoom/
//!    viewer-navigation/palette/a11y mutations and rejecting palette "Check for updates"
//! 2. Real `WindowEvent::CloseRequested` during active checks, delayed successful
//!    handoff, and failed handoff recovery in BOTH `EditorWindow` and `ViewerWindow`
//! 3. Safe default Save As / Export paths, rejecting Save/Export inside the managed
//!    install dir (bilingual error, deck stays dirty), and blocking update handoff when
//!    the open presentation or existing `.pptx` files reside inside the install dir
//! 4. Dirty presentation -> save -> palette "Check for updates" restoring `Available`
//!    (never auto-installing/exiting) until explicit "Update now"
//! 5. Pending inspector draft flushed before handoff and safely blocking if dirty
//! 6. UI-thread revalidation right before exit aborting exit if mutated
//! 7. Reachable bilingual UI Cancel control (`Cancel` / `إلغاء` button and `Escape`)
//!    during active checks (and forbidden during install) in BOTH windows
//! 8. Deterministic dismissal-vs-completion race: queued successful check completion
//!    cannot resurrect the banner after dismissal
//! 9. Direct banner focus for BOTH `Shift+F6` and `Ctrl+Shift+U` in BOTH windows while
//!    modifiers remain held across an event-loop pump, plus activation & focus restore

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use i_slint_backend_testing::ElementHandle;
use maktab_kit::update::{
    AuthenticodePolicy, Lang, ReleaseAsset, StagedUpdate, TransferCause, TransferError,
    UpdateConfig, UpdateError,
};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::update::{
    RELEASE_PUB_HEX, UpdateBackend, UpdateInjection, ensure_install_dir_safe_for_handoff,
    is_inside_install_dir, parse_release_public_key,
};
use shara2e7_slint::{
    Command, EditorWindow, Geometry, KitText, Paint, UpdatePhase, ViewerWindow,
    editor_with_updater, viewer_with_updater,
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
        .find(|e| e.size().width > 0.)
        .unwrap_or_else(|| panic!("no visible element labelled {label:?}"));
    let (at, size) = (element.absolute_position(), element.size());
    tap(
        component.window(),
        at.x + size.width / 2.,
        at.y + size.height / 2.,
    );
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

    fn reset_handoff_gate(&self, outcome: Result<(), UpdateError>) {
        let mut g = self.handoff_gate.0.lock().unwrap();
        g.entered = false;
        g.released = false;
        g.outcome = outcome;
    }

    fn wait_for_handoff_entered(&self) {
        let (lock, cvar) = &self.handoff_gate;
        let mut g = lock.lock().unwrap();
        let deadline = Instant::now() + PATIENCE;
        while !g.entered {
            let rem = deadline.saturating_duration_since(Instant::now());
            assert!(!rem.is_zero(), "timed out waiting for handoff to start");
            let (guard, _) = cvar.wait_timeout(g, rem).unwrap();
            g = guard;
        }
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

    fn handoff(
        &self,
        _config: &UpdateConfig,
        _staged: &StagedUpdate,
        _lang: Lang,
        _relaunch_args: &[&str],
    ) -> Result<(), UpdateError> {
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
    }

    fn handoff_replaces_in_place(&self) -> bool {
        self.replaces_in_place
    }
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
            backend,
            on_exit: Arc::new(move || {
                exits_cb.fetch_add(1, Ordering::SeqCst);
            }),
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

fn new_viewer_with_backend(
    backend: Arc<MockBackend>,
) -> (ViewerWindow, TempDirGuard, Arc<AtomicUsize>) {
    let dir = TempDirGuard::new("viewer");
    let config = test_config_in(dir.path());
    let exits = Arc::new(AtomicUsize::new(0));
    let exits_cb = exits.clone();
    let deck = shara2e7_core::open(include_bytes!("../../docs/english.odp")).unwrap();
    let ui = viewer_with_updater(
        deck,
        UpdateInjection {
            config,
            installed: false,
            backend,
            on_exit: Arc::new(move || {
                exits_cb.fetch_add(1, Ordering::SeqCst);
            }),
        },
    )
    .unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1120., 740.));
    ui.show().unwrap();
    ui.invoke_focus_slides();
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
    backend.wait_for_handoff_entered();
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
    backend.wait_for_handoff_entered();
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

fn viewer_close_requests_and_interaction_freeze_across_update_lifecycle() {
    // 1. Real CloseRequested during active check cancels the single production updater.
    let cancel_backend = MockBackend::new(CheckMode::WaitForCancel);
    let (ui_cancel, _dir1, _exits1) = new_viewer_with_backend(cancel_backend.clone());
    ui_cancel.invoke_check_updates();
    wait_until("viewer worker started", || {
        cancel_backend.check_started.load(Ordering::Acquire)
    });
    ui_cancel
        .window()
        .dispatch_event(WindowEvent::CloseRequested);
    wait_until("viewer CloseRequested cancelled worker", || {
        cancel_backend.check_observed_cancel.load(Ordering::Acquire)
    });

    // 2. Real CloseRequested during delayed successful handoff keeps viewer open until exit.
    let ok_backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (ui_ok, _dir2, exits_ok) = new_viewer_with_backend(ok_backend.clone());
    ui_ok.invoke_check_updates();
    pump_until("viewer Available", || {
        ui_ok.get_update_phase() == UpdatePhase::Available
    });
    ui_ok.invoke_install_update();
    ok_backend.wait_for_handoff_entered();
    assert!(ui_ok.get_update_installing());
    assert!(!has_visible_label(&ui_ok, "Cancel"));

    // Navigation/hit/present callbacks and keys are frozen while installing.
    let before_slide = ui_ok.get_current();
    ui_ok.invoke_navigate(1);
    ui_ok.invoke_step(1);
    ui_ok.invoke_boundary(true);
    ui_ok.invoke_hit(0.5, 0.5);
    ui_ok.invoke_present();
    press_key(ui_ok.window(), Key::RightArrow);
    assert_eq!(ui_ok.get_current(), before_slide);
    assert!(!ui_ok.get_presenting());

    // CloseRequested MUST NOT hide the window or shut down the updater during install.
    ui_ok.window().dispatch_event(WindowEvent::CloseRequested);
    pump();
    assert!(ui_ok.window().is_visible());
    assert!(ui_ok.get_update_installing());
    assert_eq!(exits_ok.load(Ordering::SeqCst), 0);

    ok_backend.release_handoff(Ok(()));
    pump_until("viewer exit hook fired", || {
        exits_ok.load(Ordering::SeqCst) == 1
    });

    // 3. Failed handoff in ViewerWindow unfreezes navigation and restores normal close handling.
    let fail_backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (ui_fail, _dir3, exits_fail) = new_viewer_with_backend(fail_backend.clone());
    ui_fail.invoke_check_updates();
    pump_until("viewer Available for fail", || {
        ui_fail.get_update_phase() == UpdatePhase::Available
    });
    ui_fail.invoke_install_update();
    fail_backend.wait_for_handoff_entered();

    ui_fail.window().dispatch_event(WindowEvent::CloseRequested);
    pump();
    assert!(ui_fail.window().is_visible());

    fail_backend.release_handoff(Err(UpdateError::LaunchFailed("viewer spawn failed".into())));
    pump_until("viewer RelaunchFailed", || {
        ui_fail.get_update_phase() == UpdatePhase::RelaunchFailed
    });
    assert_eq!(exits_fail.load(Ordering::SeqCst), 0);
    assert!(!ui_fail.get_update_installing());

    // Navigation works again after unfreeze.
    ui_fail.invoke_navigate(1);
    assert_eq!(ui_fail.get_current(), 1);

    // Subsequent CloseRequested now hides window cleanly and shuts down the updater.
    fail_backend.set_check_mode(CheckMode::WaitForCancel);
    ui_fail.invoke_check_updates();
    wait_until("viewer post-recovery worker started", || {
        fail_backend.check_started.load(Ordering::Acquire)
    });
    ui_fail.window().dispatch_event(WindowEvent::CloseRequested);
    wait_until(
        "viewer post-recovery CloseRequested shuts down updater",
        || fail_backend.check_observed_cancel.load(Ordering::Acquire),
    );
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

    // 3. Stage update, then place an existing legacy .pptx inside install_dir -> handoff blocked!
    ui.invoke_check_updates();
    pump_until("Available for install-dir guard", || {
        ui.get_update_phase() == UpdatePhase::Available
    });
    let legacy_file = install_dir.join("legacy-deck.pptx");
    std::fs::write(&legacy_file, b"legacy").unwrap();

    ui.invoke_install_update();
    pump();
    assert_eq!(ui.get_update_phase(), UpdatePhase::Blocked);
    assert!(ui.get_update_message().contains("installation folder"));
    assert!(!ui.get_update_installing());
    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);

    // Switching to Arabic updates the blocked notice to Arabic.
    ui.set_ui_rtl(true);
    pump();
    assert!(ui.get_update_message().contains("مجلد تثبيت التطبيق"));
    ui.set_ui_rtl(false);
    pump();

    // Remove the stray file -> handoff is still blocked if open document_path points into install_dir.
    std::fs::remove_file(&legacy_file).unwrap();
    ui.set_document_path(
        install_dir
            .join("open.pptx")
            .to_string_lossy()
            .as_ref()
            .into(),
    );
    ui.invoke_install_update();
    pump();
    assert_eq!(ui.get_update_phase(), UpdatePhase::Blocked);
    assert!(ui.get_update_message().contains("installation folder"));
    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);

    // Once open document is outside install_dir and install_dir has no presentations, handoff succeeds!
    ui.set_document_path(safe_save.to_string_lossy().as_ref().into());
    backend.release_handoff(Ok(()));
    ui.invoke_install_update();
    pump_until("handoff proceeds after clearing install_dir", || {
        exits.load(Ordering::SeqCst) == 1
    });

    // 4. ViewerWindow also blocks handoff when open document resides inside install_dir.
    let v_backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (v_ui, v_dir, v_exits) = new_viewer_with_backend(v_backend.clone());
    let v_install_dir = v_dir.path().join("install");
    v_ui.set_document_path(
        v_install_dir
            .join("opened-in-viewer.odp")
            .to_string_lossy()
            .as_ref()
            .into(),
    );
    v_ui.invoke_check_updates();
    pump_until("viewer Available for install-dir guard", || {
        v_ui.get_update_phase() == UpdatePhase::Available
    });
    v_ui.invoke_install_update();
    pump();
    assert_eq!(v_ui.get_update_phase(), UpdatePhase::Blocked);
    assert!(v_ui.get_update_message().contains("installation folder"));
    assert_eq!(v_backend.handoff_calls.load(Ordering::SeqCst), 0);
    assert_eq!(v_exits.load(Ordering::SeqCst), 0);
}

fn dirty_save_palette_check_stays_available_until_explicit_update_now() {
    let backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (ui, dir, exits) = new_editor_with_backend(backend.clone(), None);

    ui.invoke_check_updates();
    pump_until("Available banner", || {
        ui.get_update_phase() == UpdatePhase::Available
    });

    // Make presentation dirty.
    ui.invoke_action(Command::TextBox);
    ui.invoke_notes_changed("Speaker note".into());
    ui.invoke_focus_canvas();
    assert!(ui.get_dirty());

    // Attempting Update now while dirty blocks safely without launching handoff.
    ui.invoke_install_update();
    pump();
    assert_eq!(ui.get_update_phase(), UpdatePhase::Blocked);
    assert!(!ui.get_update_installing());
    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
    assert_eq!(exits.load(Ordering::SeqCst), 0);

    // Save presentation to a safe .pptx file outside install_dir so dirty becomes false.
    let save_file = dir.path().join("saved-deck.pptx");
    assert!(ui.invoke_save_to(save_file.to_string_lossy().as_ref().into(), false));
    assert!(!ui.get_dirty());

    // Selecting "Check for updates" from palette MUST restore Available and NEVER
    // auto-install or exit!
    run_palette_check_for_updates(&ui);
    pump();
    assert_eq!(ui.get_update_phase(), UpdatePhase::Available);
    assert!(!ui.get_update_installing());
    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
    assert_eq!(exits.load(Ordering::SeqCst), 0);

    // Only an explicit "Update now" launches the handoff.
    backend.reset_handoff_gate(Ok(()));
    backend.release_handoff(Ok(()));
    ui.invoke_install_update();
    pump_until("explicit Update now exits", || {
        exits.load(Ordering::SeqCst) == 1
    });
    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 1);
}

fn pending_inspector_draft_flushed_and_blocks_before_handoff() {
    let backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (ui, dir, exits) = new_editor_with_backend(backend.clone(), None);

    ui.invoke_check_updates();
    pump_until("Available banner", || {
        ui.get_update_phase() == UpdatePhase::Available
    });

    // Add a shape, save cleanly, then create an unflushed numeric inspector draft.
    ui.invoke_action(Command::Rectangle);
    let save_file = dir.path().join("draft-deck.pptx");
    assert!(ui.invoke_save_to(save_file.to_string_lossy().as_ref().into(), false));
    assert!(!ui.get_dirty());

    let ticket = ui.invoke_draft(Geometry::Left, "240".into());
    assert!(ticket > 0);
    assert!(ui.get_pending_edit());

    // Installing must flush the pending draft, detect dirty state, and block cleanly.
    ui.invoke_install_update();
    pump();
    assert_eq!(ui.get_selection().left, 240.0);
    assert!(!ui.get_pending_edit());
    assert!(ui.get_dirty());
    assert_eq!(ui.get_update_phase(), UpdatePhase::Blocked);
    assert!(!ui.get_update_installing());
    assert_eq!(backend.handoff_calls.load(Ordering::SeqCst), 0);
    assert_eq!(exits.load(Ordering::SeqCst), 0);
}

fn post_handoff_revalidation_aborts_exit_if_presentation_mutated() {
    let backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (ui, _dir, exits) = new_editor_with_backend(backend.clone(), None);

    ui.invoke_check_updates();
    pump_until("Available banner", || {
        ui.get_update_phase() == UpdatePhase::Available
    });

    ui.invoke_install_update();
    backend.wait_for_handoff_entered();
    assert!(ui.get_update_installing());

    // Simulate an unexpected mutation bypassing UI guards right before handoff finishes.
    ui.set_dirty(true);
    backend.release_handoff(Ok(()));
    pump_until("revalidation aborts to Blocked", || {
        ui.get_update_phase() == UpdatePhase::Blocked
    });
    assert_eq!(exits.load(Ordering::SeqCst), 0);
    assert!(!ui.get_update_installing());
}

struct ReplacementBoundaryBackend {
    gate: (Mutex<(bool, bool)>, Condvar),
    replaced: AtomicBool,
}

impl ReplacementBoundaryBackend {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            gate: (Mutex::new((false, false)), Condvar::new()),
            replaced: AtomicBool::new(false),
        })
    }

    fn wait_entered(&self) {
        let (lock, cvar) = &self.gate;
        let mut g = lock.lock().unwrap();
        let deadline = Instant::now() + PATIENCE;
        while !g.0 {
            let rem = deadline.saturating_duration_since(Instant::now());
            assert!(
                !rem.is_zero(),
                "timed out waiting for boundary handoff to enter"
            );
            let (guard, _) = cvar.wait_timeout(g, rem).unwrap();
            g = guard;
        }
    }

    fn release(&self) {
        let (lock, cvar) = &self.gate;
        let mut g = lock.lock().unwrap();
        g.1 = true;
        cvar.notify_all();
    }
}

impl UpdateBackend for ReplacementBoundaryBackend {
    fn check_and_stage(
        &self,
        _config: &UpdateConfig,
        _asked: &AtomicBool,
        _cancelled: &AtomicBool,
    ) -> Result<Option<StagedUpdate>, TransferError> {
        Ok(Some(sample_staged("0.2.0")))
    }

    fn handoff(
        &self,
        config: &UpdateConfig,
        _staged: &StagedUpdate,
        _lang: Lang,
        _relaunch_args: &[&str],
    ) -> Result<(), UpdateError> {
        // Pause right before the destructive replacement boundary so the test can
        // drop a presentation into `install_dir` deterministically.
        {
            let (lock, cvar) = &self.gate;
            let mut g = lock.lock().unwrap();
            g.0 = true;
            cvar.notify_all();
            let deadline = Instant::now() + PATIENCE;
            while !g.1 {
                let rem = deadline.saturating_duration_since(Instant::now());
                assert!(
                    !rem.is_zero(),
                    "timed out waiting for boundary handoff release"
                );
                let (guard, _) = cvar.wait_timeout(g, rem).unwrap();
                g = guard;
            }
        }
        // Mirror `ProductionUpdateBackend::handoff`: fail-closed revalidation right
        // before calling `handoff_unix_archive` / `handoff_windows_in_app`.
        ensure_install_dir_safe_for_handoff(&config.install_dir)?;
        self.replaced.store(true, Ordering::SeqCst);
        Ok(())
    }
}

fn replacement_boundary_aborts_and_unfreezes_when_presentation_appears_in_install_dir() {
    let dir = TempDirGuard::new("boundary");
    let config = test_config_in(dir.path());
    let install_dir = config.install_dir.clone();
    let backend = ReplacementBoundaryBackend::new();
    let exits = Arc::new(AtomicUsize::new(0));
    let exits_cb = exits.clone();

    let ui = editor_with_updater(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        None,
        UpdateInjection {
            config,
            installed: false,
            backend: backend.clone(),
            on_exit: Arc::new(move || {
                exits_cb.fetch_add(1, Ordering::SeqCst);
            }),
        },
    )
    .unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    ui.invoke_focus_canvas();
    pump();

    ui.invoke_check_updates();
    pump_until("Available banner before boundary test", || {
        ui.get_update_phase() == UpdatePhase::Available
    });

    // Install dir is clean at click time -> handoff begins and freezes editing.
    ui.invoke_install_update();
    backend.wait_entered();
    assert_eq!(ui.get_update_phase(), UpdatePhase::Closing);
    assert!(ui.get_update_installing());

    // A presentation appears inside install_dir right before destructive replacement runs!
    std::fs::write(install_dir.join("appeared-late.pptx"), b"deck").unwrap();
    backend.release();

    pump_until("boundary abort transitions to Blocked", || {
        ui.get_update_phase() == UpdatePhase::Blocked
    });
    assert!(
        !backend.replaced.load(Ordering::SeqCst),
        "destructive replacement must be aborted before executing"
    );
    assert_eq!(exits.load(Ordering::SeqCst), 0);
    assert!(
        !ui.get_update_installing(),
        "editing must unfreeze cleanly when boundary revalidation blocks handoff"
    );
    assert!(ui.get_update_message().contains("installation folder"));

    // Verify editing is truly unfrozen again.
    ui.invoke_action(Command::TextBox);
    assert!(ui.get_selection().active);
    assert!(ui.get_dirty());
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
    // Give the worker thread a moment to push its `upgrade_in_event_loop` callback
    // into Slint's event queue while the main thread has NOT pumped yet.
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

    // 4. ViewerWindow: Cancel active check via Escape after focusing banner via Shift+F6.
    let v_backend = MockBackend::new(CheckMode::WaitForCancel);
    let (v_ui, _v_dir, _v_exits) = new_viewer_with_backend(v_backend.clone());
    v_ui.invoke_check_updates();
    wait_until("viewer cancel worker started", || {
        v_backend.check_started.load(Ordering::Acquire)
    });
    assert!(has_visible_label(&v_ui, "Cancel"));
    let shift: SharedString = Key::Shift.into();
    v_ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press_key(v_ui.window(), Key::F6);
    // Keep Shift held across pump to verify direct focus works on Cancel too!
    pump();
    assert!(v_ui.get_update_banner_has_focus());
    v_ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: shift });
    press_key(v_ui.window(), Key::Escape);
    wait_until("viewer Escape cancelled active check", || {
        v_backend.check_observed_cancel.load(Ordering::Acquire)
    });
    pump();
    assert_eq!(v_ui.get_update_phase(), UpdatePhase::Idle);
    assert!(v_ui.get_slides_has_focus());
}

fn update_banner_shortcuts_immune_to_held_modifiers_in_editor_and_viewer() {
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

    // --- ViewerWindow: Shift+F6 and Ctrl+Shift+U with modifiers HELD across pump() ---
    let v_backend = MockBackend::new(CheckMode::Immediate(Ok(Some(sample_staged("0.2.0")))));
    let (v_ui, _v_dir, v_exits) = new_viewer_with_backend(v_backend.clone());
    v_ui.invoke_check_updates();
    pump_until("viewer Available", || {
        v_ui.get_update_phase() == UpdatePhase::Available
    });
    v_ui.invoke_focus_slides();
    assert!(v_ui.get_slides_has_focus());

    // Shift+F6 while Shift remains held across pump().
    v_ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press_key(v_ui.window(), Key::F6);
    pump();
    assert!(
        v_ui.get_update_banner_has_focus(),
        "viewer Shift+F6 must focus banner action directly even while Shift stays held"
    );
    assert!(!v_ui.get_slides_has_focus());
    v_ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: shift.clone(),
    });

    // Escape restores slides focus without dismissing Available.
    press_key(v_ui.window(), Key::Escape);
    pump();
    assert!(v_ui.get_slides_has_focus());
    assert!(!v_ui.get_update_banner_has_focus());
    assert_eq!(v_ui.get_update_phase(), UpdatePhase::Available);

    // Ctrl+Shift+U while BOTH Ctrl and Shift remain held across pump().
    v_ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
    v_ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press_key(v_ui.window(), "U");
    pump();
    assert!(
        v_ui.get_update_banner_has_focus(),
        "viewer Ctrl+Shift+U must focus banner action directly even while Ctrl+Shift stay held"
    );
    assert!(!v_ui.get_slides_has_focus());
    v_ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: shift.clone(),
    });
    v_ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: ctrl.clone() });

    // Tab to Dismiss + Return dismisses and restores slides focus.
    press_key(v_ui.window(), Key::Tab);
    press_key(v_ui.window(), Key::Return);
    pump();
    assert_eq!(v_ui.get_update_phase(), UpdatePhase::Idle);
    assert!(v_ui.get_slides_has_focus());

    // Restore Available and activate Update now via Ctrl+Shift+U (modifiers held) + Return.
    v_backend.release_handoff(Ok(()));
    v_ui.invoke_check_updates();
    pump_until("viewer Available restored", || {
        v_ui.get_update_phase() == UpdatePhase::Available
    });
    v_ui.invoke_focus_slides();
    v_ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: ctrl.clone() });
    v_ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    press_key(v_ui.window(), "u");
    pump();
    assert!(v_ui.get_update_banner_has_focus());
    v_ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: shift });
    v_ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: ctrl });
    press_key(v_ui.window(), Key::Return);
    pump_until("viewer Return activated Update now", || {
        v_exits.load(Ordering::SeqCst) == 1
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
    backend.wait_for_handoff_entered();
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
    viewer_close_requests_and_interaction_freeze_across_update_lifecycle();
    install_dir_save_rejection_and_handoff_protection();
    dirty_save_palette_check_stays_available_until_explicit_update_now();
    pending_inspector_draft_flushed_and_blocks_before_handoff();
    post_handoff_revalidation_aborts_exit_if_presentation_mutated();
    replacement_boundary_aborts_and_unfreezes_when_presentation_appears_in_install_dir();
    reachable_ui_cancel_and_dismissal_resurrection_race();
    update_banner_shortcuts_immune_to_held_modifiers_in_editor_and_viewer();
    in_place_post_replacement_relaunch_failure_disables_superseded_controller();
}
