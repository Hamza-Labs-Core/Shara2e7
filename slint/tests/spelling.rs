// SPDX-License-Identifier: MPL-2.0
//! Spelling in the window: from word to word with the keyboard, the card, and
//! the language of the text.
use i_slint_backend_testing::{AccessibleRole, ElementHandle, mock_elapsed_time};
use nosos_spell::Language;
use shara2e7_core::{
    Box2,
    edit::{
        DeckSession, ElementKind, ShapeKind, SlideAspect, SlideLayoutKind, TableCell, TableRow,
        TextParagraph,
    },
};
use shara2e7_slint::{Command, EditorWindow, Spelling, SpellingState, editor};
use slint::{
    ComponentHandle, Model, PhysicalSize, SharedString,
    platform::{Key, WindowEvent},
};
use std::time::{Duration, Instant};

fn text(text: &str, rtl: bool) -> ElementKind {
    ElementKind::Shape {
        shape: ShapeKind::TextBox,
        fill: None,
        stroke: None,
        paragraphs: vec![TextParagraph::plain(text, 24., rtl)],
    }
}

/// A word on the first slide, one in a table and the notes of the second, and
/// an Arabic one on the third.
fn window() -> EditorWindow {
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let frame = Box2::new(60., 60., 700., 120.);
    deck.add_element(0, frame, text("The harbuor is open", false))
        .unwrap();
    deck.add_slide(None, SlideLayoutKind::Blank, false).unwrap();
    let cells = ["Ships", "Beaufitul"].map(|text| TableCell::text(text, false));
    let table = ElementKind::Table {
        style: Default::default(),
        rtl: false,
        col_widths: vec![200., 200.],
        rows: vec![TableRow {
            origin: Default::default(),
            height: 40.,
            cells: cells.to_vec(),
        }],
    };
    deck.add_element(1, Box2::new(60., 60., 400., 40.), table)
        .unwrap();
    deck.set_slide_notes(1, "Say it agian".into()).unwrap();
    deck.add_slide(None, SlideLayoutKind::Blank, false).unwrap();
    deck.add_element(2, frame, text("وصلت السفيننة إلى الميناء", true))
        .unwrap();
    show(deck)
}

fn show(mut deck: DeckSession) -> EditorWindow {
    // A thread has one backend for all its windows.
    thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    Language::Arabic.load();
    Language::English.load();
    deck.mark_clean();
    let ui = editor(deck, None).unwrap();
    ui.set_ui_rtl(false);
    ui.show().unwrap();
    ui.window().set_size(PhysicalSize::new(1440, 840));
    ui.invoke_focus_canvas();
    settle(&ui);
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
    settle(ui);
}

fn card(ui: &EditorWindow) -> SpellingState {
    ui.global::<Spelling>().get_card()
}

/// Wait for the words other threads look for. Without an event loop nobody
/// else takes them.
fn settle(ui: &EditorWindow) {
    mock_elapsed_time(Duration::from_millis(1));
    let end = Instant::now() + Duration::from_secs(30);
    let tools = ui.global::<Spelling>();
    while card(ui).waiting || ui.get_error().contains('…') {
        assert!(Instant::now() < end, "no answer");
        std::thread::sleep(Duration::from_millis(5));
        tools.invoke_run("found".into(), "".into());
    }
    mock_elapsed_time(Duration::from_millis(1));
}

/// The word on the card, or nothing.
fn word(ui: &EditorWindow) -> String {
    let card = card(ui);
    if card.shown {
        card.word.into()
    } else {
        String::new()
    }
}

fn row(ui: &EditorWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.accessible_role() == Some(AccessibleRole::ListItem))
        .unwrap_or_else(|| panic!("no {label}"))
}

#[test]
fn f7_goes_through_the_slides_the_tables_and_the_notes() {
    let ui = window();
    press(&ui, &[Key::F7.into()]);
    assert_eq!((word(&ui).as_str(), ui.get_current()), ("harbuor", 0));
    assert!(ui.get_selection().active && !ui.get_canvas_has_focus());
    // The card stands below its word.
    let at = card(&ui);
    assert!(at.w > 10. && at.w < 200. && at.y >= 60., "{at:?}");

    // The first word is chosen, and Enter puts it in.
    let words: Vec<_> = at.words.iter().collect();
    assert!(words.iter().any(|word| word == "harbor"), "{words:?}");
    let place = words.iter().position(|word| word == "harbor").unwrap();
    for _ in 0..place {
        press(&ui, &[Key::DownArrow.into()]);
    }
    assert_eq!(
        row(&ui, "harbor").accessible_item_selected(),
        Some(true),
        "the screen reader hears it"
    );
    press(&ui, &[Key::Return.into()]);
    assert_eq!((word(&ui).as_str(), ui.get_current()), ("Beaufitul", 1));
    assert_eq!(ui.get_selection().cell, "1 × 2");
    // Pass over it.
    press(&ui, &[Key::F7.into()]);
    assert_eq!(word(&ui), "agian");
    assert!(card(&ui).in_notes && !ui.get_selection().active);
    press(&ui, &[Key::F7.into()]);
    assert_eq!((word(&ui).as_str(), ui.get_current()), ("السفيننة", 2));
    // From the end it goes on at the start: that word is right now.
    press(&ui, &[Key::F7.into()]);
    assert_eq!((word(&ui).as_str(), ui.get_current()), ("Beaufitul", 1));
    press(&ui, &[Key::Escape.into()]);
    assert_eq!(word(&ui), "");
    assert!(ui.get_canvas_has_focus());

    ui.invoke_navigate(0);
    assert!(ui.get_can_undo());
    ui.invoke_hit(100., 80.);
    assert_eq!(ui.get_body(), "The harbor is open");
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_body(), "The harbuor is open");
}

/// Press a key and keep it down for a while.
fn hold(ui: &EditorWindow, key: Key) {
    let text = SharedString::from(key);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    for _ in 0..5 {
        settle(ui);
        ui.window()
            .dispatch_event(WindowEvent::KeyPressRepeated { text: text.clone() });
    }
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    settle(ui);
}

#[test]
fn a_key_that_is_held_down_changes_one_word() {
    let ui = window();
    press(&ui, &[Key::F7.into()]);
    hold(&ui, Key::Return);
    // The next word is shown, and it is as it was.
    assert_eq!((word(&ui).as_str(), ui.get_current()), ("Beaufitul", 1));
    press(&ui, &[Key::Escape.into()]);
    assert!(ui.get_dirty());
    // One step takes back all that happened since the window opened.
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_dirty());

    // After the last word nothing gets to the text behind the card.
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let frame = Box2::new(60., 60., 700., 120.);
    deck.add_element(0, frame, text("The harbuor is open", false))
        .unwrap();
    let ui = show(deck);
    ui.invoke_hit(100., 80.);
    ui.invoke_write_here();
    settle(&ui);
    press(&ui, &[Key::F7.into()]);
    let first = card(&ui).words.row_data(0).unwrap();
    hold(&ui, Key::Return);
    assert_eq!(word(&ui), "");
    assert_eq!(ui.get_body(), format!("The {first} is open").as_str());

    // One that is down since before the card opened does nothing to it.
    ui.invoke_action(Command::Undo);
    settle(&ui);
    let enter = SharedString::from(Key::Return);
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::F7.into(),
    });
    settle(&ui);
    for _ in 0..3 {
        ui.window().dispatch_event(WindowEvent::KeyPressRepeated {
            text: enter.clone(),
        });
        settle(&ui);
    }
    assert_eq!(word(&ui), "harbuor");
}

#[test]
fn ignored_and_added_words_are_right_from_then_on() {
    let ui = window();
    press(&ui, &[Key::F7.into()]);
    row(&ui, "Ignore in this presentation").invoke_accessible_default_action();
    settle(&ui);
    assert_eq!(word(&ui), "Beaufitul");
    row(&ui, "Add to my dictionary").invoke_accessible_default_action();
    settle(&ui);
    assert_eq!(word(&ui), "agian");
    row(&ui, "Ignore in this presentation").invoke_accessible_default_action();
    settle(&ui);
    assert_eq!(word(&ui), "السفيننة");
    row(&ui, "Ignore in this presentation").invoke_accessible_default_action();
    settle(&ui);
    // Nothing is left, and the window says so.
    assert_eq!(word(&ui), "");
    assert!(ui.get_error().contains("complete"), "{}", ui.get_error());
    // None of this is a change of the presentation.
    assert!(!ui.get_dirty());

    // A right click on a word of the dictionary offers to take it out.
    ui.invoke_navigate(1);
    settle(&ui);
    assert!(ui.global::<Spelling>().invoke_at(275., 80.));
    settle(&ui);
    assert!(card(&ui).own && word(&ui) == "Beaufitul");
    row(&ui, "Remove from my dictionary").invoke_accessible_default_action();
    settle(&ui);
    assert_eq!(word(&ui), "");
    press(&ui, &[Key::F7.into()]);
    assert_eq!(word(&ui), "Beaufitul");
    // Beside the words, and on one that is right, nothing opens.
    press(&ui, &[Key::Escape.into()]);
    assert!(!ui.global::<Spelling>().invoke_at(900., 500.));
    assert!(!ui.global::<Spelling>().invoke_at(75., 80.));
}

#[test]
fn whoever_writes_goes_on_behind_the_new_word() {
    let ui = window();
    ui.invoke_hit(100., 80.);
    ui.invoke_write_here();
    settle(&ui);
    press(&ui, &[Key::F7.into()]);
    assert_eq!(word(&ui), "harbuor");
    assert!(ui.get_inline_open());
    // The word is chosen in the text.
    assert_eq!((ui.get_part_from(), ui.get_part_to()), (4, 11));
    let words = card(&ui).words;
    let i = words.iter().position(|word| word == "harbor").unwrap();
    ui.global::<Spelling>()
        .invoke_run("use".into(), i.to_string().into());
    settle(&ui);
    // The next one is on another slide, and the writing ends there.
    assert_eq!(word(&ui), "Beaufitul");
    assert!(!ui.get_inline_open());

    // What changes behind the card closes it.
    ui.invoke_action(Command::Undo);
    settle(&ui);
    assert_eq!(word(&ui), "");
    press(&ui, &[Key::F7.into()]);
    assert_ne!(word(&ui), "");
    ui.invoke_navigate(2);
    settle(&ui);
    assert_eq!(word(&ui), "");
}

#[test]
fn keys_for_the_slide_do_nothing_while_the_card_is_open() {
    let ui = window();
    press(&ui, &[Key::F7.into()]);
    for key in [Key::Delete, Key::RightArrow, Key::Home] {
        press(&ui, &[key.into()]);
    }
    assert_eq!((word(&ui).as_str(), ui.get_current()), ("harbuor", 0));
    assert!(ui.get_selection().active && !ui.get_dirty());
}

#[test]
fn british_text_has_british_words() {
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let frame = Box2::new(60., 60., 700., 120.);
    let line = "The colour of my favorite harbuor";
    deck.add_element(0, frame, text(line, false)).unwrap();
    let ui = show(deck);
    // Without a language both ways to write are right.
    press(&ui, &[Key::F7.into()]);
    assert_eq!(word(&ui), "harbuor");
    press(&ui, &[Key::Escape.into()]);

    ui.invoke_hit(100., 80.);
    ui.invoke_palette_run(143);
    settle(&ui);
    press(&ui, &[Key::F7.into()]);
    assert_eq!(word(&ui), "favorite");
    press(&ui, &[Key::F7.into()]);
    assert_eq!(word(&ui), "harbuor");
    let words: Vec<_> = card(&ui).words.iter().collect();
    assert!(words.iter().any(|word| word == "harbour"), "{words:?}");
    assert!(words.iter().all(|word| word != "harbor"), "{words:?}");
}

#[test]
fn the_language_of_text_is_chosen_from_the_menu() {
    let ui = window();
    ui.invoke_hit(100., 80.);
    assert_eq!(ui.get_selection().language, "");
    ui.invoke_palette_run(143);
    settle(&ui);
    assert_eq!(ui.get_selection().language, "en-GB");
    // It has no Arabic letters, so nothing changes and the window says why.
    ui.invoke_palette_run(144);
    settle(&ui);
    assert_eq!(ui.get_selection().language, "en-GB");
    assert!(ui.get_error().contains("Arabic"), "{}", ui.get_error());
    // Text that is not checked has no wrong words.
    ui.invoke_palette_run(145);
    settle(&ui);
    assert!(ui.get_selection().unchecked);
    press(&ui, &[Key::F7.into()]);
    assert_eq!(word(&ui), "Beaufitul");
    press(&ui, &[Key::Escape.into()]);
    ui.invoke_navigate(2);
    ui.invoke_hit(700., 80.);
    assert!(ui.get_selection().arabic_text);

    assert!(ui.global::<Spelling>().get_marking());
    ui.invoke_palette_run(141);
    settle(&ui);
    assert!(!ui.global::<Spelling>().get_marking());
}

#[test]
fn notes_follow_the_input_and_open_the_card_by_pointer_and_keyboard() {
    use slint::{LogicalPosition, VecModel, platform::PointerEventButton};
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let notes = format!("harbuor السفيننة {} agian", "the ship ".repeat(60));
    deck.set_slide_notes(0, notes.clone()).unwrap();
    let ui = show(deck);
    let tools = ui.global::<Spelling>();
    // The testing backend has no preview event loop. Deliver its byte ranges.
    let marks = ["harbuor", "السفيننة", "agian"].map(|word| {
        let start = notes.find(word).unwrap();
        shara2e7_slint::NoteMark {
            start: start as i32,
            end: (start + word.len()) as i32,
        }
    });
    tools.set_note_marks(VecModel::from_slice(&marks));
    tools.set_checked_notes(notes.as_str().into());
    let field = ElementHandle::find_by_accessible_label(&ui, "Speaker notes")
        .find(|e| e.accessible_role() == Some(AccessibleRole::TextInput) && e.size().width > 0.)
        .unwrap();
    ui.invoke_focus_notes();
    ui.invoke_mark_notes(0, 0);
    settle(&ui);
    let first = ui.get_notes_wave();
    assert_eq!(first.matches('M').count(), 2, "{first}");
    let at = field.absolute_position();
    let position = LogicalPosition::new(at.x + 5., at.y + 6.);
    let button = PointerEventButton::Right;
    ui.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    ui.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    settle(&ui);
    assert!(card(&ui).in_notes);
    assert_eq!(word(&ui), "harbuor");
    press(&ui, &[Key::Escape.into()]);
    ui.invoke_focus_notes();
    ui.invoke_mark_notes(8, 8);
    press(&ui, &[Key::Shift.into(), Key::F10.into()]);
    assert_eq!(word(&ui), "السفيننة");
    tools.invoke_run("ignore".into(), "".into());
    settle(&ui);
    ui.invoke_focus_notes();
    let end = notes.len() as i32;
    ui.invoke_mark_notes(end, end);
    settle(&ui);
    let bottom = ui.get_notes_wave();
    assert_eq!(bottom.matches('M').count(), 1, "{bottom}");
    ui.window().set_size(PhysicalSize::new(1100, 760));
    settle(&ui);
    ui.invoke_mark_notes(end, end);
    settle(&ui);
    let wrapped = ui.get_notes_wave();
    assert!(wrapped.starts_with('M') && wrapped != bottom);
    ui.set_presenting(true);
    assert_eq!(ui.get_notes_wave(), "");
    ui.set_presenting(false);
    ui.invoke_focus_notes();
    ui.invoke_mark_notes(0, 0);
    press(&ui, &[Key::Menu.into()]);
    assert_eq!(word(&ui), "harbuor");
    let choice = card(&ui).words.iter().position(|w| w == "harbor").unwrap();
    tools.invoke_run("use".into(), choice.to_string().into());
    settle(&ui);
    assert!(ui.get_notes().starts_with("harbor "));
    assert_eq!(ui.get_notes_wave(), "");
    ui.invoke_focus_notes();
    ui.invoke_mark_notes(0, 0);
    press(&ui, &["x".into()]);
    assert!(ui.get_notes().starts_with("xharbor"));
}
