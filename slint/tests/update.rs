// SPDX-License-Identifier: MPL-2.0
//! UI integration tests for the in-app update banner, bilingual "Check for updates"
//! command palette entry, mutation freeze, and dirty/mid-edit install handoff guard
//! across `EditorWindow` and `ViewerWindow`.

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::ElementHandle;
use maktab_kit::update::{AuthenticodePolicy, Lang, ReleaseAsset, StagedUpdate, UpdateConfig};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::update::{
    HandoffDecision, ManualCheckAction, RELEASE_PUB_HEX, UpdateModel, parse_release_public_key,
};
use shara2e7_slint::{
    Accents, Command, Geometry, KitText, Paint, Tokens, UpdatePhase, editor, viewer,
};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{Color, ComponentHandle, LogicalPosition, LogicalSize, SharedString};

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

fn staged_update_model() -> UpdateModel {
    let key = parse_release_public_key(RELEASE_PUB_HEX).unwrap();
    let mut cfg = UpdateConfig::with_dirs(
        "Shara2e7",
        "شرائح",
        "0.1.6",
        "https://github.com/Hamza-Labs-Core/Shara2e7/releases/latest/download/release.json",
        key,
        PathBuf::from("/tmp/shara2e7-install"),
        PathBuf::from("/tmp/shara2e7-staging"),
    );
    cfg.authenticode_policy = AuthenticodePolicy::RequireValid;
    let mut model = UpdateModel::new(cfg, true, Lang::En);
    assert_eq!(
        model.request_manual_check(Duration::from_secs(5)),
        ManualCheckAction::StartWorker
    );
    model.finish_check(
        Duration::from_secs(6),
        0,
        Ok(Some(StagedUpdate {
            version: "0.2.0".to_owned(),
            target: "windows-x64".to_owned(),
            path: PathBuf::from("Shara2e7Setup-0.2.0-windows-x64.exe"),
            asset: ReleaseAsset {
                size: 1024,
                sha256: "0".repeat(64),
                url: None,
                filename: None,
            },
        })),
    );
    model
}

#[test]
fn editor_palette_and_update_banner_wire_check_install_and_dismiss() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = editor(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        None,
    )
    .unwrap();
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    ui.invoke_focus_canvas();

    // Shara2e7 keeps its orange accent and hides the banner while idle.
    assert_eq!(
        ui.global::<Tokens>().get_accent(),
        ui.global::<Accents>().get_shara2e7()
    );
    assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
    assert_eq!(ui.get_update_banner_height(), 0.0);
    let baseline_workspace_y = ui.get_workspace_y();

    let checks = Rc::new(Cell::new(0usize));
    let installs = Rc::new(Cell::new(0usize));
    let dismisses = Rc::new(Cell::new(0usize));

    let c = checks.clone();
    ui.on_check_updates(move || c.set(c.get() + 1));
    let i = installs.clone();
    ui.on_install_update(move || i.set(i.get() + 1));
    let d = dismisses.clone();
    ui.on_dismiss_update(move || d.set(d.get() + 1));

    // Command palette runs "Check for updates" in both English (LTR) and Arabic (RTL).
    for (rtl, dark) in [(false, false), (true, true)] {
        ui.set_ui_rtl(rtl);
        ui.set_dark(dark);
        let t = ui.global::<KitText>();
        let before = checks.get();
        click_label(&ui, &t.get_command_field_label());
        type_text(ui.window(), &t.get_check_for_updates());
        press_key(ui.window(), Key::Return);
        assert_eq!(
            checks.get(),
            before + 1,
            "palette check-for-updates command should fire (rtl={rtl}, dark={dark})"
        );
    }

    // Banner slides cleanly below TitleBar, shifting workspace down by 42px in LTR & RTL, light & dark.
    for (rtl, dark) in [(false, false), (true, true)] {
        ui.set_ui_rtl(rtl);
        ui.set_dark(dark);
        ui.set_update_phase(UpdatePhase::Available);
        ui.set_update_version("0.2.0".into());
        ui.set_update_message(if rtl {
            "الإصدار 0.2.0 من «شرائح» متاح الآن.".into()
        } else {
            "Shara2e7 0.2.0 is available.".into()
        });
        assert_eq!(ui.get_update_banner_height(), 42.0);
        assert_eq!(ui.get_workspace_y(), baseline_workspace_y + 42.0);

        let t = ui.global::<KitText>();
        let before_install = installs.get();
        click_label(&ui, &t.get_update_now());
        assert_eq!(installs.get(), before_install + 1);

        let before_dismiss = dismisses.get();
        click_label(&ui, &t.get_update_dismiss());
        assert_eq!(dismisses.get(), before_dismiss + 1);
    }

    // Error state exposes retry button wired to check-updates.
    ui.set_ui_rtl(false);
    ui.set_update_phase(UpdatePhase::Failed);
    ui.set_update_message("Update failed. Could not reach the update server.".into());
    let t = ui.global::<KitText>();
    let before = checks.get();
    click_label(&ui, &t.get_update_retry());
    assert_eq!(checks.get(), before + 1);

    // Blocked state routes banner Retry to install-update (distinct from palette check-updates).
    ui.set_update_phase(UpdatePhase::Blocked);
    ui.set_update_message("Finish saving before updating.".into());
    let before_installs = installs.get();
    let before_checks = checks.get();
    click_label(&ui, &t.get_update_retry());
    assert_eq!(installs.get(), before_installs + 1);
    assert_eq!(checks.get(), before_checks);

    // Returning to idle restores exact workspace layout.
    ui.set_update_phase(UpdatePhase::Idle);
    assert_eq!(ui.get_update_banner_height(), 0.0);
    assert_eq!(ui.get_workspace_y(), baseline_workspace_y);
}

#[test]
fn editor_update_installing_freezes_mutations_and_unfreezes_cleanly() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = editor(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        None,
    )
    .unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    ui.invoke_focus_canvas();

    // Freeze presentation edits while installation handoff is in progress.
    ui.set_update_installing(true);
    assert!(!ui.get_dirty());
    assert_eq!(ui.get_count(), 1);
    assert!(!ui.get_selection().active);

    // Direct commands, slide/shape/notes/paint/draft/save/present/shortcuts/a11y are ALL blocked.
    ui.invoke_action(Command::TextBox);
    ui.invoke_action(Command::Title);
    ui.invoke_action(Command::Duplicate);
    ui.invoke_notes_changed("blocked notes".into());
    ui.invoke_text_changed("blocked text".into());
    ui.invoke_paint(Paint::Background, Color::from_rgb_u8(38, 134, 235));
    assert_eq!(ui.invoke_draft(Geometry::Left, "120".into()), 0);
    assert!(!ui.invoke_flush());
    assert!(!ui.invoke_save_to("blocked.pptx".into(), false));
    ui.invoke_present(false);
    press_key(ui.window(), Key::F5);
    if let Some(btn) = ElementHandle::find_by_accessible_label(&ui, "Text box").next() {
        btn.invoke_accessible_default_action();
    }

    assert!(!ui.get_dirty());
    assert_eq!(ui.get_count(), 1);
    assert!(!ui.get_selection().active);
    assert!(ui.get_notes().is_empty());
    assert!(!ui.get_presenting());

    // Unfreezing restores normal editing cleanly.
    ui.set_update_installing(false);
    ui.invoke_action(Command::TextBox);
    assert!(ui.get_selection().active);
    assert!(ui.get_dirty());

    // CloseRequested while update_installing is true returns KeepWindowShown
    // BEFORE invoke_end_show().
    ui.invoke_present(false);
    assert!(ui.get_presenting());
    ui.set_update_installing(true);
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(ui.get_presenting());
    assert!(!ui.get_confirm_close());
    ui.set_update_installing(false);
    ui.invoke_end_show();
    assert!(!ui.get_presenting());
}

#[test]
fn editor_handoff_guard_blocks_inline_notes_modal_and_dirty_presentation() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = editor(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        None,
    )
    .unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    ui.invoke_focus_canvas();

    let mut model = staged_update_model();

    // Clean presentation with canvas focused: not dirty, not mid-edit.
    assert!(!ui.get_dirty());
    assert!(!ui.get_editing_active());

    // 1. Active inline text edit blocks handoff even before any deck commit.
    ui.set_inline_open(true);
    assert!(ui.get_editing_active());
    assert!(!ui.get_dirty());
    assert_eq!(
        model.begin_handoff(ui.get_dirty(), ui.get_editing_active()),
        HandoffDecision::BlockedEditing
    );
    assert_eq!(model.banner_view().phase, UpdatePhase::Blocked);
    ui.set_inline_open(false);
    ui.invoke_focus_canvas();
    assert!(!ui.get_editing_active());

    // 2. Focused speaker notes memo blocks handoff even before commit.
    ui.invoke_focus_notes();
    assert!(ui.get_editing_active());
    assert!(!ui.get_dirty());
    assert_eq!(
        model.begin_handoff(ui.get_dirty(), ui.get_editing_active()),
        HandoffDecision::BlockedEditing
    );
    ui.invoke_focus_canvas();
    assert!(!ui.get_editing_active());

    // 3. Open modal dialog blocks handoff.
    ui.set_confirm_close(true);
    assert!(ui.get_editing_active());
    assert_eq!(
        model.begin_handoff(ui.get_dirty(), ui.get_editing_active()),
        HandoffDecision::BlockedEditing
    );
    ui.set_confirm_close(false);
    ui.invoke_focus_canvas();
    assert!(!ui.get_editing_active());

    // 4. Committed unsaved edit sets dirty=true -> blocks handoff as BlockedDirty.
    ui.invoke_action(Command::TextBox);
    assert!(ui.get_dirty());
    assert!(!ui.get_editing_active());
    assert_eq!(
        model.begin_handoff(ui.get_dirty(), ui.get_editing_active()),
        HandoffDecision::BlockedDirty
    );
    assert_eq!(model.banner_view().phase, UpdatePhase::Blocked);

    // 5. Undo back to clean state -> handoff proceeds cleanly.
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_dirty());
    assert!(!ui.get_editing_active());
    assert!(matches!(
        model.begin_handoff(ui.get_dirty(), ui.get_editing_active()),
        HandoffDecision::Proceed(_)
    ));
}

#[test]
fn viewer_window_wires_palette_and_update_banner_in_ltr_and_rtl() {
    i_slint_backend_testing::init_no_event_loop();
    let deck = shara2e7_core::open(include_bytes!("../../docs/english.odp")).unwrap();
    let ui = viewer(deck).unwrap();
    ui.window().set_size(LogicalSize::new(1120., 740.));
    ui.show().unwrap();

    assert_eq!(
        ui.global::<Tokens>().get_accent(),
        ui.global::<Accents>().get_shara2e7()
    );
    assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
    assert_eq!(ui.get_update_banner_height(), 0.0);

    let checks = Rc::new(Cell::new(0usize));
    let installs = Rc::new(Cell::new(0usize));
    let dismisses = Rc::new(Cell::new(0usize));

    let c = checks.clone();
    ui.on_check_updates(move || c.set(c.get() + 1));
    let i = installs.clone();
    ui.on_install_update(move || i.set(i.get() + 1));
    let d = dismisses.clone();
    ui.on_dismiss_update(move || d.set(d.get() + 1));

    for (rtl, dark) in [(false, false), (true, true)] {
        ui.set_ui_rtl(rtl);
        ui.set_dark(dark);
        let t = ui.global::<KitText>();
        let before_c = checks.get();
        click_label(&ui, &t.get_command_field_label());
        type_text(ui.window(), &t.get_check_for_updates());
        press_key(ui.window(), Key::Return);
        assert_eq!(
            checks.get(),
            before_c + 1,
            "viewer palette check-for-updates should fire (rtl={rtl}, dark={dark})"
        );

        ui.set_update_phase(UpdatePhase::Available);
        ui.set_update_version("0.2.0".into());
        ui.set_update_message("Shara2e7 0.2.0 is available.".into());
        assert_eq!(ui.get_update_banner_height(), 42.0);

        let before_i = installs.get();
        click_label(&ui, &t.get_update_now());
        assert_eq!(installs.get(), before_i + 1);

        let before_d = dismisses.get();
        click_label(&ui, &t.get_update_dismiss());
        assert_eq!(dismisses.get(), before_d + 1);
    }

    ui.set_update_phase(UpdatePhase::Failed);
    ui.set_update_message("Update failed.".into());
    let t = ui.global::<KitText>();
    let before_c = checks.get();
    click_label(&ui, &t.get_update_retry());
    assert_eq!(checks.get(), before_c + 1);

    // Checking phase exposes accessible bilingual Cancel control wired to dismiss-update.
    for (rtl, cancel_label) in [(false, "Cancel"), (true, "إلغاء")] {
        ui.set_ui_rtl(rtl);
        ui.set_update_phase(UpdatePhase::Checking);
        ui.set_update_busy(true);
        ui.set_update_installing(false);
        let before_d = dismisses.get();
        click_label(&ui, cancel_label);
        assert_eq!(dismisses.get(), before_d + 1);
    }

    // Viewer navigation/hit/present callbacks are frozen while update_installing is true.
    ui.set_update_installing(true);
    let current = ui.get_current();
    ui.invoke_navigate(1);
    ui.invoke_step(1);
    ui.invoke_boundary(true);
    ui.invoke_present();
    assert_eq!(ui.get_current(), current);
    assert!(!ui.get_presenting());
    ui.set_update_installing(false);
}

#[test]
fn cancel_pointer_down_then_transition_to_available_never_triggers_install() {
    i_slint_backend_testing::init_no_event_loop();

    let ui = editor(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        None,
    )
    .unwrap();
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    ui.invoke_focus_canvas();

    let checks = Rc::new(Cell::new(0usize));
    let installs = Rc::new(Cell::new(0usize));
    let dismisses = Rc::new(Cell::new(0usize));

    let c = checks.clone();
    ui.on_check_updates(move || c.set(c.get() + 1));
    let i = installs.clone();
    ui.on_install_update(move || i.set(i.get() + 1));
    let d = dismisses.clone();
    ui.on_dismiss_update(move || d.set(d.get() + 1));

    for (rtl, cancel_label) in [(false, "Cancel"), (true, "إلغاء")] {
        ui.set_ui_rtl(rtl);
        ui.set_update_phase(UpdatePhase::Checking);
        ui.set_update_busy(true);
        ui.set_update_installing(false);

        let cancel_el = ElementHandle::find_by_accessible_label(&ui, cancel_label)
            .find(|e| e.size().width > 0.)
            .unwrap_or_else(|| panic!("no visible cancel button {cancel_label:?}"));
        let (at, size) = (cancel_el.absolute_position(), cancel_el.size());
        let position = LogicalPosition::new(at.x + size.width / 2., at.y + size.height / 2.);

        // Pointer down on Cancel...
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position,
            button: PointerEventButton::Left,
        });

        // ...check completes and transitions banner to Available before pointer-up!
        ui.set_update_phase(UpdatePhase::Available);
        ui.set_update_version("0.2.0".into());
        ui.set_update_message("Shara2e7 0.2.0 is available.".into());
        ui.set_update_busy(false);

        let installs_before = installs.get();
        let checks_before = checks.get();
        let dismisses_before = dismisses.get();

        // Pointer release at the same coordinates MUST NOT trigger Update now (or Retry).
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position,
            button: PointerEventButton::Left,
        });

        assert_eq!(
            installs.get(),
            installs_before,
            "pointer-up after Checking->Available race must NEVER trigger install-update (rtl={rtl})"
        );
        assert_eq!(
            checks.get(),
            checks_before,
            "pointer-up after Checking->Available race must NEVER trigger check-updates (rtl={rtl})"
        );
        assert_eq!(
            dismisses.get(),
            dismisses_before,
            "hidden cancel button must not dismiss newly available update (rtl={rtl})"
        );

        // Fresh click on Update now still works normally.
        let t = ui.global::<KitText>();
        click_label(&ui, &t.get_update_now());
        assert_eq!(installs.get(), installs_before + 1);
    }

    // Also verify Checking -> Failed transition between pointer-down on Cancel and pointer-up
    // never dispatches retry (`check-updates`).
    ui.set_ui_rtl(false);
    ui.set_update_phase(UpdatePhase::Checking);
    ui.set_update_busy(true);
    let cancel_el = ElementHandle::find_by_accessible_label(&ui, "Cancel")
        .find(|e| e.size().width > 0.)
        .expect("visible Cancel button");
    let (at, size) = (cancel_el.absolute_position(), cancel_el.size());
    let position = LogicalPosition::new(at.x + size.width / 2., at.y + size.height / 2.);
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    ui.set_update_phase(UpdatePhase::Failed);
    ui.set_update_message("Update failed.".into());
    ui.set_update_busy(false);
    let checks_before = checks.get();
    let installs_before = installs.get();
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    assert_eq!(checks.get(), checks_before);
    assert_eq!(installs.get(), installs_before);
}
