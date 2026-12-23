// SPDX-License-Identifier: MPL-2.0
//! The first slide does not wait for the fonts of the computer. It shows with
//! other ones, says nothing of missing fonts, and changes when they are read.
use shara2e7_core::{
    Box2,
    edit::{DeckSession, ElementKind, ShapeKind, SlideAspect, TextFont, TextParagraph},
    write::write_pptx_bytes,
};
use shara2e7_slint::{EditorWindow, open_deck};
use slint::{ComponentHandle, LogicalSize, Model};
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

fn pump(ui: &EditorWindow) {
    slint::quit_event_loop().unwrap();
    slint::run_event_loop().unwrap();
    // Asked for when the slides pane is drawn.
    ui.invoke_thumbnail(0);
    std::thread::sleep(Duration::from_millis(2));
}

fn until(ui: &EditorWindow, what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for: {what}");
        pump(ui);
    }
}

fn pixels(image: slint::Image) -> Vec<u8> {
    let pixels = image.to_rgba8().map(|p| p.as_bytes().to_vec());
    pixels.unwrap_or_default()
}

/// One slide with a letter in a font by each of the names.
fn deck(names: &[&str]) -> shara2e7_core::Deck {
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    for (i, name) in names.iter().enumerate() {
        let mut line = TextParagraph::plain("I", 200., false);
        line.runs[0].font = TextFont::named(name);
        let text = ElementKind::Shape {
            shape: ShapeKind::TextBox,
            fill: None,
            stroke: None,
            paragraphs: vec![line],
        };
        let at = Box2::new(40. + 300. * i as f32, 40., 280., 400.);
        s.add_element(0, at, text).unwrap();
    }
    shara2e7_core::open(&write_pptx_bytes(&s).unwrap()).unwrap()
}

#[test]
fn the_first_slide_does_not_wait_for_fonts() {
    i_slint_backend_testing::init_integration_test_with_system_time();
    let folder = tempfile::tempdir().unwrap();
    // The second name of the font becomes the one that Office fonts have too.
    let mut font = std::fs::read("../core/tests/fixtures/test-ink.ttf").unwrap();
    let record = [0, 3, 0, 1, 4, 9, 0, 2];
    let at = font.windows(8).position(|w| w == record).unwrap();
    font[at + 7] = 6;
    std::fs::write(folder.path().join("ink.ttf"), font).unwrap();

    let (read, wait) = mpsc::channel::<()>();
    let path = folder.path().to_owned();
    shara2e7_core::use_fonts_of(move || {
        let _ = wait.recv_timeout(Duration::from_secs(60));
        path
    });
    assert!(!shara2e7_core::fonts_are_read());
    let ui = open_deck(deck(&["TestInk", "Harbour Nonesuch"]), None).unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1360., 840.));
    ui.show().unwrap();
    until(&ui, "the slide", || {
        ui.get_frame().size().width > 0 && ui.invoke_thumbnail(0).size().width > 0
    });
    until(&ui, "the import", || !ui.get_read_only());
    for _ in 0..50 {
        pump(&ui);
    }
    assert!(!shara2e7_core::fonts_are_read());
    assert_eq!(ui.get_missing_fonts().row_count(), 0);
    let (frame, small) = (pixels(ui.get_frame()), pixels(ui.invoke_thumbnail(0)));
    assert!(!frame.is_empty() && !small.is_empty());

    read.send(()).unwrap();
    until(&ui, "the line", || ui.get_missing_fonts().row_count() > 0);
    let names: Vec<_> = ui.get_missing_fonts().iter().collect();
    assert_eq!(names, ["Harbour Nonesuch"]);
    until(&ui, "the slide in its font", || {
        pixels(ui.get_frame()) != frame && pixels(ui.invoke_thumbnail(0)) != small
    });
    ui.hide().unwrap();
}
