// SPDX-License-Identifier: MPL-2.0
//! The margins, the position, the fit, the columns and the direction of text
//! in its box, by the names a screen reader says.
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use shara2e7_core::Box2;
use shara2e7_core::edit::{DeckSession, ElementKind, ShapeKind, SlideAspect, TextParagraph};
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

const LONG: &str = "The market opens at dawn, and the first boats arrive with the tide";

/// Three shapes: a text box, a rectangle and a line.
fn window() -> EditorWindow {
    thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let mut add = |x, shape, text: &str| {
        let paragraphs = vec![TextParagraph::plain(text, 24., false)];
        let kind = ElementKind::Shape {
            shape,
            fill: None,
            stroke: Some(([0, 0, 0, 255], 2.)),
            paragraphs,
        };
        deck.add_element(0, Box2::new(x, 60., 300., 60.), kind)
            .unwrap();
    };
    add(60., ShapeKind::TextBox, LONG);
    add(460., ShapeKind::Rect, "Two");
    add(860., ShapeKind::Line, "");
    let ui = editor(deck, None).unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1440., 900.));
    ui.show().unwrap();
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    ui.set_inspector_open(true);
    ui.invoke_hit(100., 80.);
    settle();
    ui
}

fn margins(ui: &EditorWindow) -> [String; 4] {
    let s = ui.get_selection();
    [s.margin_left, s.margin_top, s.margin_right, s.margin_bottom].map(Into::into)
}

#[test]
fn the_text_moves_up_and_down_in_its_box() {
    let ui = window();
    let at = |ui: &EditorWindow| ui.get_selection().text_anchor;
    assert!(ui.get_selection().boxed);
    assert_eq!(at(&ui), 0);
    click(&ui, "Text at the bottom");
    assert_eq!(at(&ui), 2);
    click(&ui, "Text in the middle");
    assert_eq!(at(&ui), 1);
    ui.invoke_action(Command::Undo);
    assert_eq!(at(&ui), 2);
    ui.invoke_palette_run(151);
    assert_eq!(at(&ui), 0);
}

#[test]
fn the_menu_sets_the_margins_with_the_keyboard() {
    let ui = window();
    assert_eq!(margins(&ui), ["0.25", "0.13", "0.25", "0.13"]);
    click(&ui, "Text box settings");
    // Top, bottom, left, right. Tab applies a value and goes on.
    for value in ["1", "\u{0662}", "0.5"] {
        press(&ui, &[Key::Tab.into()]);
        write(&ui, value);
    }
    press(&ui, &[Key::Tab.into()]);
    write(&ui, "0");
    press(&ui, &[Key::Return.into()]);
    assert_eq!(margins(&ui), ["0.5", "1", "0", "2"]);
    write(&ui, "far");
    press(&ui, &[Key::Return.into()]);
    assert_eq!(margins(&ui)[2], "0");
    assert!(find(&ui, "Type centimeters from 0 to 55.88.").is_some());
    press(&ui, &[Key::Escape.into()]);
    assert!(find(&ui, "Top margin (cm)").is_none());
    // Each value is a step of its own.
    ui.invoke_action(Command::Undo);
    assert_eq!(margins(&ui)[2], "0.25");
    // In Arabic the right side comes first.
    ui.set_ui_rtl(true);
    settle();
    click(&ui, "إعدادات مربع النص");
    let x = |label: &str| find(&ui, label).unwrap().absolute_position().x;
    assert!(x("الهامش الأيمن (سم)") > x("الهامش الأيسر (سم)"));
}

#[test]
fn text_and_box_fit_each_other() {
    let ui = window();
    let high = |ui: &EditorWindow| ui.get_selection().h;
    let was = high(&ui);
    click(&ui, "Text box settings");
    click(&ui, "Shrink the text to fit");
    assert_eq!((ui.get_selection().text_fit, high(&ui)), (1, was));
    click(&ui, "Resize the box to fit the text");
    assert_eq!(ui.get_selection().text_fit, 2);
    assert!(high(&ui) > was, "{} {was}", high(&ui));
    click(&ui, "Let the text overflow");
    assert_eq!(ui.get_selection().text_fit, 0);

    click(&ui, "Wrap lines in the box");
    assert_eq!(ui.get_selection().text_wraps, 0);
    click(&ui, "Rotate the text 270 degrees");
    assert_eq!(ui.get_selection().text_turn, 2);
    click(&ui, "No text rotation");
    assert_eq!(ui.get_selection().text_turn, 0);
}

#[test]
fn several_boxes_change_as_one() {
    let ui = window();
    let format = ui.global::<ParagraphFormat>();
    assert_eq!(format.invoke_apply("box-columns".into(), "2".into()), "");
    assert_eq!(format.invoke_apply("box-gap".into(), "1".into()), "");
    assert_ne!(format.invoke_apply("box-columns".into(), "17".into()), "");
    let columns = |ui: &EditorWindow| ui.get_selection().text_columns;
    assert_eq!(columns(&ui), "2");
    // The line has no text, and does not count.
    ui.invoke_select_all();
    settle();
    assert!(ui.get_selection().boxed);
    assert_eq!(columns(&ui), "");
    assert_eq!(format.invoke_apply("box-columns".into(), "3".into()), "");
    assert_eq!(columns(&ui), "3");
    // One step back, both boxes are as different as they were.
    ui.invoke_action(Command::Undo);
    assert_eq!(columns(&ui), "");
    // A press on one of several keeps them all, so press beside them first.
    for (x, own) in [(100., "2"), (500., "1")] {
        ui.invoke_hit(900., 500.);
        ui.invoke_hit(x, 80.);
        assert_eq!(columns(&ui), own);
    }
}

#[test]
fn the_settings_stay_while_people_write() {
    let ui = window();
    ui.invoke_write_here();
    settle();
    assert!(ui.get_inline_open());
    click(&ui, "Text at the bottom");
    assert_eq!(ui.get_selection().text_anchor, 2);
    assert!(ui.get_inline_open());
}

#[test]
fn link_and_size_keyboard_commands_have_accessible_names() {
    let ui = window();
    press(&ui, &[Key::Control.into(), "k".into()]);
    assert!(find(&ui, "Address or slide number").is_some());
    ui.set_destination("https://example.test/".into());
    click(&ui, "Apply link");
    assert!(ui.get_dirty() && ui.get_link().is_empty());
    ui.invoke_follow(0.1, 0.15);
    assert_eq!(ui.get_link(), "https://example.test/");
    let opened = std::rc::Rc::new(std::cell::Cell::new(false));
    let observed = opened.clone();
    ui.on_open_link(move |address| {
        assert_eq!(address, "https://example.test/");
        observed.set(true);
    });
    ui.invoke_focus_canvas();
    press(&ui, &[Key::Escape.into()]);
    assert!(!opened.get() && ui.get_link().is_empty());
    press(&ui, &[Key::Control.into(), "k".into()]);
    click(&ui, "Follow link");
    assert!(!opened.get());
    click(&ui, "Open in browser");
    assert!(opened.get() && ui.get_link().is_empty());
    ui.set_ui_rtl(true);
    press(&ui, &[Key::Control.into(), "ن".into()]);
    assert_eq!(ui.get_destination(), "https://example.test/");
    click(&ui, "إزالة الارتباط");
    ui.invoke_follow(0.1, 0.15);
    assert!(ui.get_link().is_empty());
    press(&ui, &[Key::Control.into(), Key::Shift.into(), "k".into()]);
    assert!(find(&ui, "عرض الشريحة").is_some());
    ui.set_page_w("٧٢٠".into());
    ui.set_page_h("٥٤٠".into());
    click(&ui, "تطبيق الحجم");
    assert_eq!(ui.get_page_width(), 720.);
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_page_width(), 960.);
}
