// SPDX-License-Identifier: MPL-2.0
//! A presentation opened as a double-click opens it: straight in the editor
//! window, on its original slides, then editable. One that the editor cannot
//! hold stays open for reading and the window says why.
use i_slint_backend_testing::ElementHandle;
use maktab_kit::{
    settings,
    shared::{Choices, Language, Theme},
};
use shara2e7_core::{Box2, Deck, Page, Slide};
use shara2e7_slint::{Command, EditorWindow, UpdatePhase, open_deck};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, LogicalSize, SharedString};
use std::{
    cell::RefCell,
    io::Write,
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

/// The user chooses this theme in Settings, and English.
fn look(theme: Theme) {
    settings::change(Choices {
        language: Some(Language::English),
        theme: Some(theme),
        ..Choices::default()
    });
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
        languages: vec![],
        paragraphs: vec![],
        lines: vec![],
        jumps: vec![],
        runs: vec![],
        annotations: vec![],
        shape_items: vec![],
        line_samples: Default::default(),
        skipped_object: false,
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

    ui.show().unwrap();
    // Load from the session that replaced the temporary blank slide.
    ui.invoke_load_layouts();
    assert!(slint::Model::row_count(&ui.get_file_layouts()) > 0);
    ui.invoke_insert_layout(0);
    assert_eq!(ui.get_count(), 7);
    assert_eq!(ui.get_current(), 3);
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_count(), 6);

    // The same window edits, and then a close asks.
    ui.invoke_action(Command::TextBox);
    assert!(ui.get_dirty() && ui.get_selection().active);
    ui.window().dispatch_event(WindowEvent::CloseRequested);
    assert!(ui.get_confirm_close());
    ui.invoke_discard();
    std::fs::remove_dir_all(&dir).unwrap();
}

fn opendocument_objects_are_keyboard_selectable() {
    let deck = shara2e7_core::open(include_bytes!("../../docs/arabic.odp")).unwrap();
    let ui = show(deck.clone());
    settled(&ui);
    assert!(!ui.get_flattened() && !ui.get_read_only() && !ui.get_dirty());
    until("a thumbnail", || {
        ui.invoke_thumbnail(1).size().width > 0 && ui.invoke_thumbnail(0).size().width > 0
    });
    // One that comes when nobody wants it any more draws nothing again.
    let epoch = ui.get_thumbnail_epoch();
    ui.invoke_thumbnail_ready(9999, 0, true, Default::default());
    assert_eq!(ui.get_thumbnail_epoch(), epoch);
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
    press(&ui, Key::Tab);
    assert!(ui.get_selection().active);
    press(&ui, Key::Escape);
    // An object on top is drawn from the edited slide.
    ui.invoke_action(Command::Rectangle);
    until("the edited slide", || ui.get_frame().size().width == 1600);
    assert!(ui.invoke_thumbnail(ui.get_current()).size().width > 0);
}

fn the_dark_page_is_only_in_the_editor() {
    use shara2e7_core::edit::{DeckSession, SlideAspect, SlideLayoutKind};
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    deck.add_slide(None, SlideLayoutKind::Title, false).unwrap();
    deck.add_slide(None, SlideLayoutKind::Blank, false).unwrap();
    deck.set_slide_background(2, [20, 40, 80, 255]).unwrap();
    let ui = show(deck.to_deck().unwrap());
    settled(&ui);
    let corner = |picture: slint::Image| {
        let pixels = picture.to_rgba8_premultiplied().unwrap();
        let p = pixels.as_slice()[0];
        [p.r, p.g, p.b]
    };
    let (white, graphite) = ([255; 3], [57, 58, 60]);
    let night = |ui: &EditorWindow| ui.get_night_frame().size().width;
    let dir = std::env::temp_dir().join(format!("shara2e7-dark-page-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let export = |name: &str| {
        let path = dir.join(name);
        assert!(ui.invoke_save_to(path.to_string_lossy().as_ref().into(), true));
        std::fs::read(path).unwrap()
    };
    // The slides pane: the colour of a thumbnail once it is drawn.
    let pane = |i: i32| {
        let picture = ui.invoke_thumbnail(i);
        (picture.size().width > 0).then(|| corner(picture))
    };
    let blue = [20, 40, 80];
    until("white thumbnails", || {
        [pane(0), pane(1), pane(2)] == [Some(white), Some(white), Some(blue)]
    });
    let light = export("light.pptx");
    assert_eq!(night(&ui), 0);

    look(Theme::Dark);
    until("the dark page", || night(&ui) == 1600);
    assert_eq!(corner(ui.get_night_frame()), graphite);
    // The current slide in the slides pane, and the others.
    assert_eq!(corner(ui.get_shown_frame()), graphite);
    until("dark thumbnails", || {
        [pane(0), pane(1), pane(2)] == [Some(graphite), Some(graphite), Some(blue)]
    });
    // The slide itself keeps its colours, for the show and the file.
    assert_eq!(corner(ui.get_frame()), white);
    assert!(export("dark.pptx") == light, "the file changed");
    ui.invoke_present(true);
    assert!(ui.get_presenting(), "{}", ui.get_error());
    assert_eq!((night(&ui), corner(ui.get_frame())), (0, white));
    assert_eq!(ui.get_frame().size().width, 2048);
    assert_eq!(corner(ui.get_preview()), white);
    assert_eq!(corner(ui.get_shown_frame()), white);
    ui.invoke_end_show();
    until("the dark page again", || night(&ui) == 1600);

    // The shortcut and the button flip to white and back.
    let flip = |key: &str| {
        ui.invoke_focus_canvas();
        for text in [Key::Control, Key::Shift] {
            let text = text.into();
            ui.window().dispatch_event(WindowEvent::KeyPressed { text });
        }
        press(&ui, key);
        for text in [Key::Shift, Key::Control] {
            let text = text.into();
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
        }
    };
    assert!(labelled(&ui, "White page"));
    flip("9");
    until("the white page", || {
        night(&ui) == 0 && ui.get_frame().size().width == 1600
    });
    assert!(labelled(&ui, "Dark page") && !ui.get_dirty());
    assert_eq!(corner(ui.get_shown_frame()), white);
    until("white thumbnails again", || {
        [pane(0), pane(1), pane(2)] == [Some(white), Some(white), Some(blue)]
    });
    let button = ElementHandle::find_by_accessible_label(&ui, "Dark page")
        .next()
        .unwrap();
    button.invoke_accessible_default_action();
    until("the dark page by the button", || night(&ui) == 1600);
    until("a dark thumbnail", || pane(1) == Some(graphite));
    // Shift+9 types ")" on an Arabic keyboard, and "(" on an English one.
    // Windows tells which keyboard it is; elsewhere the language decides.
    for (rtl, key, elsewhere) in [
        (true, "٩", true),
        (true, ")", true),
        (true, "(", true),
        (false, "(", true),
        (false, ")", false),
        (true, "0", false),
    ] {
        let flips = maktab_kit::paper::is_nine(key, rtl);
        assert!(cfg!(windows) || flips == elsewhere, "{key} {rtl}");
        ui.set_ui_rtl(rtl);
        let before = ui.get_white_page();
        flip(key);
        assert_eq!(ui.get_white_page() != before, flips, "{key} {rtl}");
    }
    look(Theme::Dark);
    settings::choose_page(1);
    until("the dark page after the keys", || night(&ui) == 1600);

    // Every dark page of Settings, in the slides pane too.
    for number in [3, 2, 1] {
        let paper = maktab_kit::paper::THEMES[number - 1];
        settings::choose_page(number as i32);
        until("the chosen page", || {
            night(&ui) == 1600 && corner(ui.get_night_frame()) == paper.page
        });
        until("its thumbnails", || {
            [pane(0), pane(1), pane(2)] == [Some(paper.page), Some(paper.page), Some(blue)]
        });
        assert_eq!(corner(ui.get_frame()), white);
        assert!(
            export(&format!("paper-{number}.pptx")) == light,
            "the file changed"
        );
    }

    // A slide with a background of its own keeps it.
    ui.invoke_navigate(2);
    until("the coloured slide", || ui.get_frame().size().width == 1600);
    assert_eq!((night(&ui), corner(ui.get_frame())), (0, [20, 40, 80]));
    // In the light appearance nothing is dark, and there is no button.
    ui.invoke_navigate(1);
    until("the title slide", || night(&ui) == 1600);
    look(Theme::Light);
    until("the light appearance", || night(&ui) == 0);
    assert!(!labelled(&ui, "White page") && !labelled(&ui, "Dark page"));
    until("light thumbnails", || pane(0) == Some(white));

    // An edited slide is drawn anew, and follows the page as well.
    look(Theme::Dark);
    ui.invoke_action(Command::Rectangle);
    assert!(ui.get_dirty());
    ui.invoke_navigate(0);
    assert_eq!(pane(1), Some(graphite));
    ui.invoke_toggle_page();
    assert_eq!(pane(1), Some(white));
    ui.hide().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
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

/// `count` slides, with a link on the first.
fn long_deck(count: usize) -> Vec<u8> {
    let names = [
        "office",
        "drawing",
        "style",
        "text",
        "xsl-fo-compatible",
        "svg-compatible",
    ]
    .iter()
    .zip(["office", "draw", "style", "text", "fo", "svg"])
    .map(|(uri, prefix)| {
        format!(r#" xmlns:{prefix}="urn:oasis:names:tc:opendocument:xmlns:{uri}:1.0""#)
    })
    .collect::<String>()
        + r#" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    let page = |i: usize| {
        let text = if i == 0 {
            r#"<text:a xlink:href="https://example.test/first">Link</text:a>"#.into()
        } else {
            format!("Slide {i}")
        };
        format!(
            r#"<draw:page draw:name="s{i}" draw:master-page-name="m"><draw:frame svg:x="0pt" svg:y="0pt" svg:width="480pt" svg:height="270pt"><draw:text-box><text:p>{text}</text:p></draw:text-box></draw:frame></draw:page>"#
        )
    };
    let pages: String = (0..count).map(page).collect();
    let content = format!(
        r#"<office:document-content{names}><office:body><office:presentation>{pages}</office:presentation></office:body></office:document-content>"#
    );
    let styles = format!(
        r#"<office:document-styles{names}><office:automatic-styles><style:page-layout style:name="p"><style:page-layout-properties fo:page-width="960pt" fo:page-height="540pt"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="m" style:page-layout-name="p"/></office:master-styles></office:document-styles>"#
    );
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, part) in [
        (
            "mimetype",
            "application/vnd.oasis.opendocument.presentation",
        ),
        ("content.xml", &content),
        ("styles.xml", &styles),
    ] {
        zip.start_file(name, stored).unwrap();
        zip.write_all(part.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn a_link_works_after_the_other_slides_were_drawn() {
    let deck = shara2e7_core::open(&long_deck(40)).unwrap();
    let area = deck.slide(0).unwrap().page.links[0].0;
    let ui = show(deck.clone());
    settled(&ui);
    // Draw the other slides until the first one is no longer kept.
    for index in 1..40 {
        until("a thumbnail", || {
            ui.invoke_thumbnail(index).size().width > 0
        });
    }
    assert!(deck.cached_slide(0).is_none());
    assert_eq!(ui.get_current(), 0);
    ui.invoke_follow((area.x + area.w / 2.) / 960., (area.y + area.h / 2.) / 540.);
    assert_eq!(ui.get_link(), "https://example.test/first");
}

fn typing_in_read_only_notes_keeps_the_slide() {
    let slides = (0..3).map(|_| slide(640., true)).collect();
    let ui = show(Deck::from_slides(slides));
    settled(&ui);
    pump();
    assert!(ui.get_read_only());
    ui.invoke_navigate(1);
    let notes = ElementHandle::find_by_element_type_name(&ui, "Memo")
        .filter(|e| e.size().width > 0.)
        .max_by(|a, b| a.absolute_position().y.total_cmp(&b.absolute_position().y))
        .unwrap();
    let at = notes.absolute_position();
    let position = LogicalPosition::new(at.x + 60., at.y + notes.size().height / 2.);
    let button = PointerEventButton::Left;
    ui.window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    ui.window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    assert!(!ui.get_canvas_has_focus() && ui.get_editing_active());
    for key in ["n", "N", " ", "p", "P"] {
        press(&ui, key);
        assert_eq!(ui.get_current(), 1, "{key:?} in the notes");
    }
    for key in [
        Key::Return,
        Key::LeftArrow,
        Key::RightArrow,
        Key::Home,
        Key::End,
    ] {
        press(&ui, key);
        assert_eq!(ui.get_current(), 1, "a key in the notes");
    }
    assert_eq!(ui.get_notes(), "Notes");
    // On the slide the same keys still turn it.
    ui.invoke_focus_canvas();
    press(&ui, "n");
    assert_eq!(ui.get_current(), 2);
}

fn save_while_loading_says_so_and_leaves_nothing_behind() {
    let deck = shara2e7_core::open(include_bytes!("../../docs/arabic.odp")).unwrap();
    let ui = show(deck);
    // The import is delivered by the event loop, which has not run yet.
    assert!(ui.get_read_only() && ui.get_read_only_reason() == 0);
    let en = "The presentation is still loading. Try again in a moment.";
    let ar = "ما زال العرض قيد التحميل. حاول مرة أخرى بعد لحظات.";
    assert!(!labelled(&ui, en));
    ui.invoke_focus_canvas();
    let control = SharedString::from(Key::Control);
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: control.clone(),
    });
    press(&ui, "s");
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: control });
    assert!(labelled(&ui, en));
    ui.set_ui_rtl(true);
    assert!(labelled(&ui, ar));
    ui.set_ui_rtl(false);
    settled(&ui);
    // Editable ODP slides need no picture warning after loading.
    assert!(!ui.get_read_only() && !labelled(&ui, en));
    assert!(!ui.get_flattened() && !labelled(&ui, "Dismiss"));
}

// The event loop of the testing backend belongs to the process: one test.
#[test]
fn a_file_opens_in_the_editor() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    shara2e7_slint::document_fonts().unwrap();
    an_unchanged_file_opens_becomes_editable_and_closes_silently();
    opendocument_objects_are_keyboard_selectable();
    the_dark_page_is_only_in_the_editor();
    what_the_editor_cannot_hold_opens_for_reading_and_says_why();
    a_link_opens_only_after_a_confirmation();
    a_link_works_after_the_other_slides_were_drawn();
    typing_in_read_only_notes_keeps_the_slide();
    save_while_loading_says_so_and_leaves_nothing_behind();
    about_names_the_version_and_the_licences();
}
