// SPDX-License-Identifier: MPL-2.0
//! UI integration tests for the in-app update banner, bilingual "Check for updates"
//! command palette entry, mutation freeze, and the question about unsaved work
//! of `EditorWindow`.

use std::cell::Cell;
use std::rc::Rc;

use i_slint_backend_testing::ElementHandle;
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{Accents, Command, Geometry, KitText, Paint, Tokens, UpdatePhase, editor};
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
        // A queued language change can arrive after the banner is shown.
        ui.invoke_ui_rtl_changed(rtl);
        assert_eq!(ui.get_update_phase(), UpdatePhase::Available);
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

/// Clicks and keys of the question an update asks about unsaved changes.
#[test]
fn the_update_question_saves_lets_go_or_cancels_in_both_languages() {
    i_slint_backend_testing::init_no_event_loop();
    let dir = std::env::temp_dir().join(format!("shara2e7-question-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (rtl, dark) in [(false, false), (true, true)] {
        let ui = editor(
            DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
            None,
        )
        .unwrap();
        ui.set_ui_rtl(rtl);
        ui.set_dark(dark);
        ui.window().set_size(LogicalSize::new(1360., 840.));
        ui.show().unwrap();
        let answers = Rc::new(std::cell::RefCell::new(vec![]));
        let given = answers.clone();
        ui.on_update_answer(move |a| given.borrow_mut().push(a));
        let label = |en: &'static str, ar: &'static str| if rtl { ar } else { en };
        ui.invoke_action(Command::TextBox);
        assert!(ui.get_dirty());
        let wait = |ms| {
            i_slint_backend_testing::mock_elapsed_time(std::time::Duration::from_millis(ms));
        };
        // The updater takes the question back with each answer. The pointer waits until
        // the question can be read.
        let ask = || {
            ui.set_update_asking(false);
            wait(1);
            assert!(!ui.get_unsaved_open());
            ui.set_update_asking(true);
            wait(1);
            wait(600);
            assert!(ui.get_unsaved_open());
        };
        ask();
        ui.invoke_focus_canvas();

        // The window's close button does not get past the question.
        ui.window().dispatch_event(WindowEvent::CloseRequested);
        assert!(!ui.get_confirm_close() && ui.window().is_visible());
        // Neither does a key of the editor behind it.
        press_key(ui.window(), Key::Delete);
        assert!(ui.get_selection().active);
        assert!(answers.borrow().is_empty());

        press_key(ui.window(), Key::Escape);
        assert_eq!(answers.take(), [false]);
        ask();
        click_label(&ui, label("Cancel update", "إلغاء التحديث"));
        assert_eq!(answers.take(), [false]);
        ask();
        click_label(&ui, label("Discard changes", "تجاهل التغييرات"));
        assert_eq!(answers.take(), [true]);
        assert!(ui.get_dirty());

        // Leaving the file name goes back to the question.
        ask();
        click_label(&ui, label("Save", "حفظ"));
        assert!(ui.get_writing());
        press_key(ui.window(), Key::Escape);
        wait(1);
        wait(600);
        assert!(ui.get_unsaved_open());
        assert!(answers.borrow().is_empty());
        // A name that cannot be used gives no answer, a good one does.
        click_label(&ui, label("Save", "حفظ"));
        type_text(ui.window(), "no.txt");
        press_key(ui.window(), Key::Return);
        assert!(answers.borrow().is_empty() && !ui.get_error().is_empty());
        let file = dir.join(format!("{rtl}.pptx"));
        press_key(ui.window(), Key::Escape);
        wait(1);
        wait(600);
        click_label(&ui, label("Save", "حفظ"));
        type_text(ui.window(), &file.to_string_lossy());
        press_key(ui.window(), Key::Return);
        assert_eq!(answers.take(), [true]);
        assert!(!ui.get_dirty() && file.is_file());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// What did not come back after an update is said in one line, in the
/// language of the window, until it is dismissed.
#[test]
fn a_presentation_that_did_not_come_back_is_named() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = editor(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        None,
    )
    .unwrap();
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    let shows = |text: &str| {
        ElementHandle::find_by_accessible_label(&ui, text).any(|e| e.size().width > 0.)
    };
    ui.set_unread_document("locked.pptx".into());
    ui.set_lost_document("plan.pptx".into());
    ui.set_lost_windows(true);
    ui.set_ui_rtl(true);
    assert!(shows(
        "تعذّر فتح «locked.pptx». قد يكون الملف غير موجود، أو تالفًا، أو محميًا بكلمة مرور، أو أكبر من \u{2066}32 MB\u{2069}."
    ));
    ui.set_ui_rtl(false);
    assert!(shows(
        "Could not open “locked.pptx”. The file may be missing, damaged, protected by a password or larger than 32 MB."
    ));
    click_label(&ui, "Dismiss");
    ui.set_ui_rtl(true);
    assert!(shows(
        "تعذّر فتح «plan.pptx» الذي كان مفتوحًا قبل التحديث. تحقّق من وجود الملف في مكانه."
    ));
    ui.set_ui_rtl(false);
    assert!(shows(
        "Could not open “plan.pptx”, which was open before the update. Check that the file is still in its place."
    ));
    click_label(&ui, "Dismiss");
    assert!(shows(
        "Some presentations that were open before the update could not be reopened. Open them from their folders."
    ));
    ui.set_ui_rtl(true);
    assert!(shows(
        "تعذّرت إعادة فتح بعض العروض التي كانت مفتوحة قبل التحديث. افتحها من مجلداتها."
    ));
    click_label(&ui, "إغلاق الرسالة");
    assert!(!ui.get_lost_windows() && ui.get_lost_document().is_empty());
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
