// SPDX-License-Identifier: MPL-2.0
//! New presentation: from the keyboard, the File menu and the quick commands.
//! `tests/windows.rs` starts the windows for real.
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use shara2e7_core::{
    Deck,
    edit::{DeckSession, SlideAspect},
};
use shara2e7_slint::{EditorWindow, editor, open_deck};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalSize, Model, SharedString};
use std::{cell::Cell, rc::Rc};

fn press(ui: &EditorWindow, held: &[Key], text: impl Into<SharedString>) {
    let text = text.into();
    let window = ui.window();
    for key in held {
        let text = (*key).into();
        window.dispatch_event(WindowEvent::KeyPressed { text });
    }
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
    for key in held {
        let text = (*key).into();
        window.dispatch_event(WindowEvent::KeyReleased { text });
    }
}

fn click(ui: &EditorWindow, label: &str) {
    ElementHandle::find_by_accessible_label(ui, label)
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .last()
        .unwrap_or_else(|| panic!("no button {label:?}"))
        .invoke_accessible_default_action();
}

fn shown(ui: EditorWindow, answer: bool) -> (EditorWindow, Rc<Cell<usize>>) {
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    let count = Rc::new(Cell::new(0));
    let started = count.clone();
    ui.on_new_presentation(move || {
        started.set(started.get() + 1);
        answer
    });
    (ui, count)
}

fn blank() -> DeckSession {
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

#[test]
fn every_way_to_a_new_presentation_works_in_both_languages() {
    i_slint_backend_testing::init_no_event_loop();
    let (ui, count) = shown(editor(blank(), None).unwrap(), true);
    for (rtl, file, new) in [
        (false, "File", "New presentation"),
        (true, "ملف", "عرض تقديمي جديد"),
    ] {
        ui.set_ui_rtl(rtl);
        count.set(0);
        ui.invoke_focus_canvas();
        for letter in ["n", "ى"] {
            press(&ui, &[Key::Control], letter);
        }
        assert_eq!(count.get(), 2, "Ctrl+N, rtl={rtl}");
        // Without Ctrl it is the next slide, and with more keys another one.
        press(&ui, &[], "n");
        press(&ui, &[Key::Control, Key::Shift], "n");
        press(&ui, &[Key::Control, Key::Alt], "n");
        assert_eq!(count.get(), 2, "other keys, rtl={rtl}");
        click(&ui, file);
        click(&ui, new);
        assert_eq!(count.get(), 3, "File menu, rtl={rtl}");
        let first = ui.get_palette().row_data(0).unwrap();
        assert_eq!(if rtl { first.ar } else { first.en }, new);
    }
    assert!(ui.get_error().is_empty() && !ui.get_dirty());
    assert_eq!(ui.get_count(), 1);
}

#[test]
fn a_presentation_open_for_reading_does_not_stop_a_new_one() {
    i_slint_backend_testing::init_no_event_loop();
    let deck: Deck = blank().to_deck().unwrap();
    let (ui, count) = shown(open_deck(deck, None).unwrap(), true);
    ui.set_ui_rtl(false);
    assert!(ui.get_read_only());
    ui.invoke_focus_canvas();
    press(&ui, &[Key::Control], "n");
    click(&ui, "File");
    click(&ui, "New presentation");
    assert_eq!(count.get(), 2);
    assert!(!ui.get_read_only_notice());
}

#[test]
fn a_window_that_does_not_start_is_reported_and_a_question_comes_first() {
    i_slint_backend_testing::init_no_event_loop();
    let (ui, count) = shown(editor(blank(), None).unwrap(), false);
    ui.set_ui_rtl(false);
    ui.set_confirm_close(true);
    press(&ui, &[Key::Control], "n");
    assert_eq!(count.get(), 0);
    ui.set_confirm_close(false);
    ui.invoke_focus_canvas();
    press(&ui, &[Key::Control], "n");
    assert_eq!(count.get(), 1);
    assert!(ui.get_error().contains("Could not open another window"));
}
