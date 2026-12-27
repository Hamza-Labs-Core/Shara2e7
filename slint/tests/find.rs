// SPDX-License-Identifier: MPL-2.0
//! Find and replace in the window, by keyboard.
use shara2e7_core::{
    Box2,
    edit::{DeckSession, ElementKind, ShapeKind, SlideAspect, SlideLayoutKind, TextParagraph},
};
use shara2e7_slint::{Command, EditorWindow, Geometry, editor};
use slint::{
    ComponentHandle, PhysicalSize, SharedString,
    platform::{Key, WindowEvent},
};

#[path = "../../core/tests/samples/mod.rs"]
#[allow(dead_code)]
mod samples;

fn init() {
    // A thread has one backend for all its windows.
    thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
}

fn sample() -> DeckSession {
    init();
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    for (i, text) in ["Tide one", "أحمد والمد", "tide two, tide three"]
        .into_iter()
        .enumerate()
    {
        if i > 0 {
            deck.add_slide(None, SlideLayoutKind::Blank, false).unwrap();
        }
        let kind = ElementKind::Shape {
            shape: ShapeKind::TextBox,
            fill: None,
            stroke: None,
            paragraphs: vec![TextParagraph::plain(text, 24., i == 1)],
        };
        deck.add_element(i, Box2::new(60., 60., 500., 80.), kind)
            .unwrap();
    }
    deck.set_slide_notes(1, "High tide".into()).unwrap();
    deck.mark_clean();
    deck
}

fn window() -> EditorWindow {
    let ui = editor(sample(), None).unwrap();
    ui.set_ui_rtl(false);
    ui.show().unwrap();
    ui.window().set_size(PhysicalSize::new(1440, 840));
    ui.invoke_focus_canvas();
    ui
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
}

fn write(ui: &EditorWindow, text: &str) {
    for c in text.chars() {
        press(ui, &[c.to_string().into()]);
    }
}

#[test]
fn typing_goes_to_the_slide_and_enter_goes_on() {
    let ui = window();
    assert!(!ui.get_finding());
    press(&ui, &[Key::Control.into(), "f".into()]);
    assert!(ui.get_finding() && !ui.get_find_replacing());
    write(&ui, "tide");
    assert_eq!(ui.get_find_text(), "tide");
    assert_eq!(ui.get_found_count(), 4);
    assert_eq!((ui.get_current(), ui.get_found_at()), (0, 1));
    assert!(ui.get_selection().active);
    assert_eq!(ui.get_find_status(), "1 of 4");

    press(&ui, &[Key::Return.into()]);
    // In the notes nothing is selected on the slide.
    assert_eq!((ui.get_current(), ui.get_found_at()), (1, 2));
    assert!(ui.get_found_in_notes() && !ui.get_selection().active);
    assert_eq!(ui.get_find_status(), "2 of 4, in the notes");
    press(&ui, &[Key::Return.into()]);
    press(&ui, &[Key::F3.into()]);
    assert_eq!((ui.get_current(), ui.get_found_at()), (2, 4));
    press(&ui, &[Key::Return.into()]);
    assert_eq!((ui.get_current(), ui.get_found_at()), (0, 1));
    press(&ui, &[Key::Shift.into(), Key::Return.into()]);
    assert_eq!((ui.get_current(), ui.get_found_at()), (2, 4));

    // From another slide it goes on there.
    ui.invoke_navigate(1);
    press(&ui, &[Key::F3.into()]);
    assert_eq!((ui.get_current(), ui.get_found_at()), (1, 2));

    ui.set_find_case(true);
    ui.invoke_find("Tide".into());
    assert_eq!(ui.get_found_count(), 1);
    ui.invoke_find("whale".into());
    assert_eq!((ui.get_found_count(), ui.get_found_at()), (0, 0));
    ui.set_find_text("whale".into());
    assert_eq!(ui.get_find_status(), "No results");
    ui.set_ui_rtl(true);
    assert_eq!(ui.get_find_status(), "لا نتائج");

    press(&ui, &[Key::Escape.into()]);
    assert!(!ui.get_finding() && ui.get_canvas_has_focus());
    assert_eq!(ui.get_found_count(), 0);
}

#[test]
fn replace_shows_the_place_first_and_all_is_one_step() {
    let ui = window();
    press(&ui, &[Key::Control.into(), "h".into()]);
    assert!(ui.get_find_replacing());
    ui.set_find_exact(false);
    ui.set_find_text("احمد".into());
    ui.invoke_find("احمد".into());
    assert_eq!((ui.get_current(), ui.get_found_count()), (1, 1));
    ui.invoke_replace_one("سالم".into());
    assert_eq!(ui.get_body(), "سالم والمد");
    assert_eq!(ui.get_found_count(), 0);

    ui.invoke_navigate(0);
    ui.invoke_find("tide".into());
    ui.invoke_navigate(2);
    // The place is on another slide: this only shows the next one here.
    ui.invoke_replace_one("tide pool".into());
    assert_eq!((ui.get_current(), ui.get_found_at()), (2, 3));
    assert_eq!(ui.get_body(), "tide two, tide three");
    ui.invoke_replace_one("tide pool".into());
    assert_eq!(ui.get_body(), "tide pool two, tide three");
    // On to the next, not into the new text again.
    assert_eq!(ui.get_found_at(), 4);

    ui.invoke_replace_all("wave".into());
    assert_eq!((ui.get_replaced(), ui.get_found_count()), (4, 0));
    assert_eq!(ui.get_find_status(), "4 replaced, 0 read-only skipped");
    assert_eq!(ui.get_body(), "wave pool two, wave three");
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_body(), "tide pool two, tide three");
    assert_eq!(ui.get_found_count(), 4);
    ui.invoke_action(Command::Undo);
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_dirty());
    press(&ui, &[Key::Escape.into()]);
    assert!(!ui.get_finding());
}

#[test]
fn a_long_search_is_not_cut() {
    let ui = window();
    let long = format!("{}end", "word ".repeat(60));
    ui.invoke_notes_changed(long.as_str().into());
    press(&ui, &[Key::Control.into(), "h".into()]);
    ui.invoke_find(long.as_str().into());
    assert_eq!(ui.get_found_count(), 1);
    ui.invoke_replace_all("short".into());
    assert_eq!(ui.get_notes(), "short");
    // Text that only starts the same is something else.
    ui.invoke_notes_changed(format!("{}other", "word ".repeat(60)).into());
    ui.invoke_find(long.as_str().into());
    assert_eq!(ui.get_found_count(), 0);
}

#[test]
fn a_failed_edit_does_not_leave_the_old_search() {
    let ui = window();
    press(&ui, &[Key::Control.into(), "h".into()]);
    ui.set_find_text("tide".into());
    ui.invoke_find("tide".into());
    assert_eq!(ui.get_found_count(), 4);
    ui.invoke_draft(Geometry::Width, "wide".into());
    ui.set_find_text("three".into());
    ui.invoke_find("three".into());
    assert_eq!(ui.get_found_count(), 0);
    ui.invoke_replace_all("gone".into());
    assert_eq!(ui.get_body(), "Tide one");
    // Enter looks for what the box says now.
    ui.invoke_find_step(1);
    assert_eq!((ui.get_found_count(), ui.get_current()), (1, 2));
}

#[test]
fn the_keys_work_on_an_arabic_keyboard() {
    let ui = window();
    press(&ui, &[Key::Control.into(), "ب".into()]);
    assert!(ui.get_finding() && !ui.get_find_replacing());
    press(&ui, &[Key::Escape.into()]);
    press(&ui, &[Key::Control.into(), "ا".into()]);
    assert!(ui.get_finding() && ui.get_find_replacing());
}

#[test]
fn chart_matches_announce_location_and_skips_in_both_languages() {
    init();
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let base = shara2e7_core::write::write_pptx_bytes(&blank).unwrap();
    let page = samples::pages()
        .into_iter()
        .find(|p| p.name == "chart")
        .unwrap();
    let mut parts = samples::deck(&base, &[page]);
    let key = "ppt/charts/chart1.xml";
    let xml = samples::text(&parts, key)
        .replace("<c:ser>", "<c:ser><c:tx><c:v>أَح\u{200f}مد</c:v></c:tx>");
    parts.insert(key.into(), xml.into_bytes());
    let source = shara2e7_core::open(&samples::zip_up(&parts)).unwrap();
    for rtl in [false, true] {
        let (mut deck, _) = DeckSession::import(&source, |_| panic!("unexpected raster")).unwrap();
        deck.set_slide_notes(0, "احمد".into()).unwrap();
        let ui = editor(deck, None).unwrap();
        ui.set_ui_rtl(rtl);
        ui.show().unwrap();
        ui.window().set_size(PhysicalSize::new(1440, 840));
        ui.invoke_focus_canvas();
        press(&ui, &[Key::Control.into(), "h".into()]);
        ui.set_find_text("احمد".into());
        ui.invoke_find("احمد".into());
        assert_eq!(ui.get_found_count(), 2);
        assert!(
            ui.get_find_status()
                .contains(if rtl { "مخطط" } else { "chart" })
        );
        ui.invoke_replace_one("Ali".into());
        assert!(ui.get_found_in_notes());
        assert_eq!((ui.get_replaced(), ui.get_skipped()), (0, 1));
        press(&ui, &[Key::Shift.into(), Key::F3.into()]);
        assert_eq!(ui.get_found_at(), 1);
        ui.invoke_replace_all("Ali".into());
        assert_eq!(
            (ui.get_replaced(), ui.get_skipped(), ui.get_found_count()),
            (1, 1, 1)
        );
        assert!(ui.get_find_status().contains(if rtl {
            "تخطي 1"
        } else {
            "1 read-only skipped"
        }));
        ui.hide().unwrap();
    }
}

#[test]
fn reading_uses_the_same_find_keys_without_replace() {
    let deck = sample().to_deck().unwrap();
    let ui = shara2e7_slint::open_deck(deck, None).unwrap();
    ui.show().unwrap();
    ui.window().set_size(PhysicalSize::new(1440, 840));
    ui.invoke_focus_canvas();
    assert!(ui.get_read_only());
    press(&ui, &[Key::Control.into(), "f".into()]);
    assert!(ui.get_finding());
    ui.set_find_exact(false);
    write(&ui, "احمد");
    assert_eq!((ui.get_current(), ui.get_found_count()), (1, 1));
    ui.set_find_text("tide".into());
    ui.invoke_find("tide".into());
    assert_eq!(ui.get_found_count(), 4);
    press(&ui, &[Key::F3.into()]);
    assert_eq!(ui.get_current(), 2);
    press(&ui, &[Key::Shift.into(), Key::F3.into()]);
    assert!(ui.get_found_in_notes());
    press(&ui, &[Key::Control.into(), "h".into()]);
    assert!(!ui.get_find_replacing());
    ui.invoke_replace_all("changed".into());
    assert!(!ui.get_dirty());
    assert_eq!(ui.get_found_count(), 4);
}

#[test]
fn find_has_its_own_undo_and_both_redo_shortcuts() {
    let ui = window();
    press(&ui, &[Key::Control.into(), "f".into()]);
    write(&ui, "x");
    for redo in [
        vec![Key::Control.into(), "y".into()],
        vec![Key::Control.into(), Key::Shift.into(), "z".into()],
    ] {
        press(&ui, &[Key::Control.into(), "z".into()]);
        assert_eq!(ui.get_find_text(), "");
        assert!(!ui.get_dirty());
        press(&ui, &redo);
        assert_eq!(ui.get_find_text(), "x");
    }
}

#[test]
fn arrows_coalesce_until_another_key() {
    let ui = window();
    ui.invoke_start_finding(false);
    ui.invoke_find("one".into());
    ui.invoke_end_finding();
    assert!(ui.get_selection().active);
    for _ in 0..3 {
        press(&ui, &[Key::RightArrow.into()]);
    }
    press(&ui, &[Key::Shift.into(), Key::DownArrow.into()]);
    press(&ui, &["q".into()]);
    ui.invoke_focus_canvas();
    press(&ui, &[Key::LeftArrow.into()]);
    press(&ui, &[Key::Control.into(), "z".into()]);
    assert!(ui.get_dirty());
    press(&ui, &[Key::Control.into(), "z".into()]);
    assert!(!ui.get_dirty());
}
