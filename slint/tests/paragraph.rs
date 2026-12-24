// SPDX-License-Identifier: MPL-2.0
//! Line spacing, the space around paragraphs and indents, from the menu that
//! people use, with the keyboard and by the names a screen reader says.
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{Command, EditorWindow, ParagraphFormat, editor};
use slint::{
    ComponentHandle, LogicalSize, SharedString,
    platform::{Key, WindowEvent},
};

fn settle() {
    mock_elapsed_time(std::time::Duration::from_millis(1));
}

fn press(ui: &EditorWindow, keys: &[SharedString]) {
    for text in keys {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    }
    for text in keys.iter().rev() {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: text.clone() });
    }
    settle();
}

fn write(ui: &EditorWindow, text: &str) {
    for c in text.chars() {
        press(ui, &[c.into()]);
    }
}

fn find(ui: &EditorWindow, label: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.size().width > 0.)
}

fn click(ui: &EditorWindow, label: &str) {
    find(ui, label)
        .unwrap_or_else(|| panic!("no {label}"))
        .invoke_accessible_default_action();
    settle();
}

fn window(text: &str) -> EditorWindow {
    thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor(deck, None).unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1440., 900.));
    ui.show().unwrap();
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_more_open(true);
    ui.invoke_action(Command::TextBox);
    ui.invoke_text_changed(text.into());
    settle();
    ui
}

fn seen(ui: &EditorWindow) -> [String; 5] {
    let s = ui.get_selection();
    [s.lines, s.before, s.after, s.indent, s.first_line].map(Into::into)
}

#[test]
fn the_menu_sets_the_spaces_with_the_keyboard() {
    let ui = window("One\nTwo");
    assert_eq!(seen(&ui), ["1", "0", "0", "0", "0"]);
    click(&ui, "Paragraph");
    click(&ui, "Line spacing 1.5");
    assert_eq!(seen(&ui)[0], "1.5");
    // The four numbers come first, then the fields. Tab applies a value and
    // goes on.
    for _ in 0..4 {
        press(&ui, &[Key::Tab.into()]);
    }
    for value in ["18 pt", "6", "١٢", "2"] {
        press(&ui, &[Key::Tab.into()]);
        write(&ui, value);
    }
    press(&ui, &[Key::Tab.into()]);
    write(&ui, "-0.5");
    press(&ui, &[Key::Return.into()]);
    assert_eq!(seen(&ui), ["18 pt", "6", "12", "2", "-0.5"]);
    // A value that is none says so, and changes nothing.
    write(&ui, "far");
    press(&ui, &[Key::Return.into()]);
    assert_eq!(seen(&ui)[4], "-0.5");
    let wrong = "Type centimeters up to 55.88, with a minus for a hanging line.";
    assert!(find(&ui, wrong).is_some());
    press(&ui, &[Key::Escape.into()]);
    assert!(find(&ui, "Space before (pt)").is_none());
    // Each value is a step of its own.
    ui.invoke_action(Command::Undo);
    assert_eq!(seen(&ui)[4], "0");
}

#[test]
fn only_the_line_with_the_caret_changes() {
    let ui = window("One\nTwo");
    let format = ui.global::<ParagraphFormat>();
    ui.invoke_write_here();
    settle();
    ui.invoke_choose_part(1, 1);
    assert_eq!(format.invoke_apply("before".into(), "6".into()), "");
    assert_eq!(seen(&ui)[1], "6");
    ui.invoke_choose_part(5, 5);
    assert_eq!(seen(&ui)[1], "0");
    // Different values show none.
    ui.invoke_choose_part(0, 7);
    assert_eq!(seen(&ui)[1], "");
    assert_eq!(format.invoke_apply("before".into(), "3".into()), "");
    assert_eq!(seen(&ui)[1], "3");
}

#[test]
fn the_command_field_sets_the_line_spacing() {
    let ui = window("One");
    for (id, lines) in [(126, "1.5"), (127, "2"), (125, "1")] {
        ui.invoke_palette_run(id);
        assert_eq!(seen(&ui)[0], lines);
    }
    ui.invoke_palette_run(124);
    settle();
    assert!(find(&ui, "Before text (cm)").is_some());
}
