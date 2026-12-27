// SPDX-License-Identifier: MPL-2.0
//! The comments drawer, keyboard focus, pins and announcements.
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{EditorWindow, editor};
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

#[test]
fn review_by_keyboard_in_both_directions() {
    i_slint_backend_testing::init_no_event_loop();
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    deck.duplicate_slide(0).unwrap();
    deck.add_comment(1, "Reviewer", "Second slide", 20., 40.)
        .unwrap();
    let ui = editor(deck, None).unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1440., 900.));
    ui.show().unwrap();
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.invoke_resume();
    settle();
    press(&ui, &[Key::Control.into(), Key::Shift.into(), "M".into()]);
    assert!(ui.get_comments_open());
    assert!(find(&ui, "New comment").is_some());
    ui.set_comment_author("علي".into());
    write(&ui, "مرحبا");
    press(&ui, &[Key::Control.into(), Key::Return.into()]);
    assert_eq!(ui.get_comment_count(), 1);
    assert_eq!(ui.get_comment_notice(), "Comment added");
    assert!(find(&ui, "Comment 1 · علي").is_some());
    click(&ui, "Reply");
    write(&ui, "H");
    press(&ui, &[Key::Control.into(), "z".into()]);
    assert_eq!(ui.get_comment_draft(), "");
    assert_eq!(ui.get_comment_count(), 1);
    press(&ui, &[Key::Control.into(), "y".into()]);
    assert_eq!(ui.get_comment_draft(), "H");
    write(&ui, "ello");
    click(&ui, "Post reply");
    assert_eq!(ui.get_comment_count(), 2);
    click(&ui, "Resolve");
    assert!(find(&ui, "Reopen").is_some());
    press(&ui, &[Key::Alt.into(), Key::PageDown.into()]);
    assert_eq!(ui.get_current(), 1);
    press(&ui, &[Key::Alt.into(), Key::PageUp.into()]);
    assert_eq!(ui.get_current(), 0);
    ui.set_ui_rtl(true);
    settle();
    click(&ui, "إعادة فتح");
    assert_eq!(ui.get_comment_notice(), "أُعيد فتح التعليق");
    click(&ui, "حذف الرد");
    assert_eq!(ui.get_comment_count(), 1);
    press(&ui, &[Key::Control.into(), "z".into()]);
    assert_eq!(ui.get_comment_count(), 2);
    press(&ui, &[Key::Control.into(), "y".into()]);
    assert_eq!(ui.get_comment_count(), 1);
    press(&ui, &[Key::Escape.into()]);
    assert!(!ui.get_comments_open());
    ui.hide().unwrap();
}
