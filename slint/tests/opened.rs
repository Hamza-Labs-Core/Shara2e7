// SPDX-License-Identifier: MPL-2.0
//! A presentation opened as a double-click opens it: straight in the editor
//! window, on its original slides, then editable. One that the editor cannot
//! hold stays open for reading and the window says why.
use i_slint_backend_testing::ElementHandle;
use shara2e7_core::{Box2, Deck, Page, Slide};
use shara2e7_slint::{Command, EditorWindow, UpdatePhase, open_deck};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalSize, SharedString};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

fn pump() {
    for _ in 0..3 {
        slint::quit_event_loop().unwrap();
        slint::run_event_loop().unwrap();
    }
}

fn until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for: {what}");
        pump();
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn show(deck: Deck) -> EditorWindow {
    let ui = open_deck(deck, None).unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    ui
}

fn settled(ui: &EditorWindow) {
    until("the import", || {
        !ui.get_read_only() || ui.get_read_only_reason() != 0
    });
    until("the slide", || ui.get_frame().size().width > 0);
}

fn labelled(ui: &EditorWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, label).any(|e| e.size().width > 0.)
}

fn press(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

fn slide(width: f32, truncated: bool) -> Slide {
    Slide {
        page: Page::new("", width, 360.),
        hidden: false,
        notes: "Notes".into(),
        paragraphs: vec![],
        jumps: vec![],
        truncated,
    }
}

fn an_unchanged_file_opens_becomes_editable_and_closes_silently() {
    let dir = std::env::temp_dir().join(format!("shara2e7-opened-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Tideline.pptx");
    let bytes = include_bytes!("../../docs/Tideline.pptx");
    std::fs::write(&path, bytes).unwrap();
    let written = std::fs::metadata(&path).unwrap().modified().unwrap();

    let deck = shara2e7_core::open(bytes).unwrap();
    let ui = open_deck(deck, Some(path.clone())).unwrap();
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    assert_eq!(ui.get_document_name(), "Tideline.pptx");
    assert_eq!(ui.get_count(), 6);
    // Nothing is editable before the import ends, and nothing is lost by it.
    assert!(ui.get_read_only() && !ui.get_read_only_notice());
    ui.invoke_action(Command::RemoveSlide);
    ui.invoke_notes_changed("Too early".into());
    assert_eq!(ui.get_count(), 6);
    ui.invoke_navigate(2);
    settled(&ui);
    assert!(!ui.get_read_only() && !ui.get_flattened() && !ui.get_dirty());
    assert_eq!(ui.get_current(), 2, "the import keeps the slide");
    assert!(ui.get_error().is_empty());

    ui.window().dispatch_event(WindowEvent::CloseRequested);
    pump();
    assert!(!ui.get_confirm_close() && !ui.window().is_visible());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        written
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);

    // The same window edits, and then a close asks.
    ui.show().unwrap();
    ui.invoke_action(Command::TextBox);
    assert!(ui.get_dirty() && ui.get_selection().active);
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(ui.get_confirm_close());
    ui.invoke_discard();
    std::fs::remove_dir_all(&dir).unwrap();
}

fn slides_held_as_pictures_are_drawn_from_the_file() {
    let deck = shara2e7_core::open(include_bytes!("../../docs/arabic.odp")).unwrap();
    let ui = show(deck.clone());
    settled(&ui);
    assert!(ui.get_flattened() && !ui.get_read_only() && !ui.get_dirty());
    until("a thumbnail", || {
        ui.invoke_thumbnail(1).size().width > 0 && ui.invoke_thumbnail(0).size().width > 0
    });
    // Sharper than the 1280 pixel picture that a saved copy holds.
    ui.invoke_present(true);
    assert!(ui.get_presenting(), "{}", ui.get_error());
    assert_eq!(ui.get_frame().size().width, 2048);
    assert_eq!(ui.get_elapsed(), "00:00");
    ui.invoke_end_show();
    // The reading keys turn the slides.
    ui.invoke_focus_canvas();
    press(&ui, Key::RightArrow);
    assert_eq!(ui.get_current(), 1);
    assert_eq!(ui.get_notes(), deck.slide(1).unwrap().notes);
    press(&ui, Key::Home);
    assert_eq!(ui.get_current(), 0);
    press(&ui, Key::End);
    assert_eq!(ui.get_current(), ui.get_count() - 1);
    assert!(!ui.get_dirty());
    // An object on top is drawn from the edited slide.
    ui.invoke_action(Command::Rectangle);
    until("the edited slide", || ui.get_frame().size().width == 1600);
    assert!(ui.invoke_thumbnail(ui.get_current()).size().width > 0);
}

fn what_the_editor_cannot_hold_opens_for_reading_and_says_why() {
    for (slides, reason, en, ar) in [
        (
            vec![slide(640., false), slide(640., true)],
            1,
            "Part of this presentation could not be read, so it is open for reading only.",
            "تعذّرت قراءة جزء من محتوى هذا العرض، لذلك فُتح للقراءة فقط.",
        ),
        (
            vec![slide(40., false), slide(40., false)],
            2,
            "The editor does not support the size or contents of this presentation, so it is open for reading only.",
            "لا يدعم المحرّر حجم هذا العرض أو محتواه، لذلك فُتح للقراءة فقط.",
        ),
    ] {
        let ui = show(Deck::from_slides(slides));
        settled(&ui);
        assert!(ui.get_read_only());
        assert_eq!(ui.get_read_only_reason(), reason);
        pump();
        assert!(labelled(&ui, en));
        ui.set_ui_rtl(true);
        pump();
        assert!(labelled(&ui, ar));
        ui.set_ui_rtl(false);
        // Reading works; no edit, save or question does anything.
        ui.invoke_navigate(1);
        assert_eq!((ui.get_current(), ui.get_notes().as_str()), (1, "Notes"));
        ui.invoke_action(Command::TextBox);
        ui.invoke_notes_changed("Changed".into());
        assert_eq!(ui.get_count(), 2);
        let target = std::env::temp_dir().join("shara2e7-must-not-exist.pptx");
        assert!(!ui.invoke_save_to(target.to_string_lossy().as_ref().into(), false));
        assert!(!target.exists() && !ui.get_dirty());
        ui.invoke_present(false);
        assert!(ui.get_presenting(), "{}", ui.get_error());
        ui.invoke_show_step(1, false);
        assert_eq!(ui.get_current(), 1);
        ui.invoke_end_show();
        ui.window().dispatch_event(WindowEvent::CloseRequested);
        assert!(!ui.get_confirm_close());
    }
}

fn a_link_opens_only_after_a_confirmation() {
    let area = Box2::new(0., 0., 100., 100.);
    let mut slides = vec![slide(640., false), slide(640., false), slide(640., true)];
    slides[0]
        .page
        .links
        .push((area, "https://example.test/a b".into()));
    slides[1].page.links.push((area, "file:///secret".into()));
    slides[1].jumps.push((Box2::new(200., 0., 100., 100.), 0));
    let ui = show(Deck::from_slides(slides));
    let opened = Rc::new(RefCell::new(Vec::<String>::new()));
    let log = opened.clone();
    ui.on_open_link(move |link| log.borrow_mut().push(link.into()));
    settled(&ui);
    ui.invoke_follow(0.9, 0.9);
    assert!(ui.get_link().is_empty(), "no link there");
    ui.invoke_follow(0.1, 0.1);
    pump();
    assert_eq!(ui.get_link(), "https://example.test/a%20b");
    ui.invoke_focus_canvas();
    press(&ui, Key::Escape);
    assert!(ui.get_link().is_empty() && opened.borrow().is_empty());
    ui.invoke_follow(0.1, 0.1);
    pump();
    ElementHandle::find_by_accessible_label(&ui, "Open in browser")
        .next()
        .unwrap()
        .invoke_accessible_default_action();
    assert_eq!(*opened.borrow(), ["https://example.test/a%20b"]);
    assert!(ui.get_link().is_empty());
    // Only web and mail addresses leave the app; jumps stay inside it.
    ui.invoke_navigate(1);
    ui.invoke_follow(0.1, 0.1);
    assert!(ui.get_link().is_empty() && !ui.get_error().is_empty());
    ui.invoke_follow(0.4, 0.1);
    assert_eq!(ui.get_current(), 0);
    assert_eq!(opened.borrow().len(), 1);
    assert_eq!(ui.get_update_phase(), UpdatePhase::Idle);
}

fn about_names_the_version_and_the_licences() {
    let ui = show(Deck::from_slides(vec![slide(640., false)]));
    settled(&ui);
    let button = ElementHandle::find_by_accessible_label(&ui, "About Shara2e7")
        .find(|e| e.size().width > 0.)
        .unwrap();
    button.invoke_accessible_default_action();
    pump();
    let text = ElementHandle::find_by_element_type_name(&ui, "Text")
        .filter_map(|e| e.accessible_label())
        .find(|t| t.contains("MPL-2.0"))
        .unwrap();
    assert!(text.contains(env!("CARGO_PKG_VERSION")) && text.contains("Made with Slint"));
    press(&ui, Key::Escape);
    assert!(!ui.get_about_open());
}

// The event loop of the testing backend belongs to the process: one test.
#[test]
fn a_file_opens_in_the_editor() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    shara2e7_slint::document_fonts().unwrap();
    an_unchanged_file_opens_becomes_editable_and_closes_silently();
    slides_held_as_pictures_are_drawn_from_the_file();
    what_the_editor_cannot_hold_opens_for_reading_and_says_why();
    a_link_opens_only_after_a_confirmation();
    about_names_the_version_and_the_licences();
}
