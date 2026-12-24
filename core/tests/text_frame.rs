// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! The settings of text in its box: they are read, changed, drawn and saved,
//! and text and boxes fit themselves to each other.
use samples::{Page, Parts, deck, line, shape, text, unzip, zip_up};
use shara2e7_core::{
    Box2,
    edit::{
        Anchor, DeckSession, ElementKind, Fit, ShapeKind, SlideAspect, TextFrame, TextParagraph,
        Turn,
    },
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const SLIDE: &str = "ppt/slides/slide1.xml";
const CM: i32 = 360_000;

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

/// A file with one box of 400 × 200 that says this about its text.
fn file(frame: &str, lines: &str) -> Parts {
    let page = Page {
        name: "framed",
        objects: shape(2, [60, 60, 400, 200], "", lines).replacen("<a:bodyPr/>", frame, 1),
        ..Default::default()
    };
    deck(&write_pptx_bytes(&blank()).unwrap(), &[page])
}

fn read(parts: &Parts) -> DeckSession {
    let deck = open(&zip_up(parts)).unwrap();
    DeckSession::import(&deck, |_| panic!("a slide became a picture"))
        .unwrap()
        .0
}

fn save(name: &str, s: &DeckSession) -> Parts {
    let bytes = write_pptx_bytes(s).unwrap();
    if let Some(dir) = std::env::var_os("PPTX_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(name), &bytes).unwrap();
    }
    unzip(&bytes)
}

fn made(words: &str, rtl: bool) -> DeckSession {
    let mut s = blank();
    let kind = ElementKind::Shape {
        shape: ShapeKind::TextBox,
        fill: None,
        stroke: None,
        paragraphs: words
            .split('\n')
            .map(|words| TextParagraph::plain(words, 18., rtl))
            .collect(),
    };
    s.add_element(0, Box2::new(60., 60., 400., 200.), kind)
        .unwrap();
    s
}

fn set(s: &mut DeckSession, change: impl Fn(&mut TextFrame)) {
    let id = s.slides()[0].elements[0].id;
    s.set_text_frame(0, &[id], change).unwrap();
}

fn frame(s: &DeckSession) -> TextFrame {
    s.slides()[0].elements[0].text_frame
}

fn bounds(s: &DeckSession) -> Box2 {
    s.slides()[0].elements[0].bounds
}

fn say(s: &mut DeckSession, words: &str) {
    let el = &s.slides()[0].elements[0];
    let id = el.id;
    let ElementKind::Shape { paragraphs, .. } = &el.kind else {
        panic!("no text")
    };
    let new = TextParagraph::reconcile(paragraphs, words, 18., false).unwrap();
    s.set_shape_paragraphs(0, id, new).unwrap();
}

/// Where the lines are on the slide.
fn lines(s: &DeckSession) -> Vec<Box2> {
    let slide = s.to_deck().unwrap().slide(0).unwrap();
    (0..slide.paragraphs.len())
        .flat_map(|i| slide.areas(i, &(0..slide.paragraphs[i].text.len())))
        .collect()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.
}

#[test]
fn every_setting_comes_back_from_both_ways_of_saving() {
    let change = |frame: &mut TextFrame| {
        *frame = TextFrame {
            margins: [CM, 0, CM / 2, CM / 4],
            anchor: Anchor::Bottom,
            fit: Fit::Overflow,
            wrap: false,
            columns: 2,
            gap: CM,
            columns_rtl: false,
            turn: Turn::Counter,
        };
    };
    let mut new = made("Tides\nHarbour", false);
    set(&mut new, change);
    let mut opened = read(&file("<a:bodyPr/>", &line("Tides")));
    set(&mut opened, change);
    for (name, s) in [("frame-new.pptx", new), ("frame-kept.pptx", opened)] {
        let was = frame(&s);
        assert_eq!((was.columns, was.turn), (2, Turn::Counter));
        assert_eq!(s.losses(), []);
        assert_eq!(frame(&read(&save(name, &s))), was, "{name}");
    }
}

#[test]
fn a_file_keeps_what_nobody_changed() {
    let all = r#"<a:bodyPr rot="0" vert="eaVert" wrap="square" lIns="7" anchor="dist" anchorCtr="1"><a:prstTxWarp prst="textNoShape"><a:avLst/></a:prstTxWarp><a:normAutofit fontScale="92500" lnSpcReduction="10000"/></a:bodyPr>"#;
    let parts = file(all, &line("Tides"));
    let mut s = read(&parts);
    assert_eq!(frame(&s).turn, Turn::Other);
    // The same again changes nothing.
    set(&mut s, |_| {});
    assert!(!s.can_undo());
    assert_eq!(save("frame-same.pptx", &s), parts);
    set(&mut s, |frame| frame.margins[1] = CM);
    let xml = text(&save("frame-one.pptx", &s), SLIDE);
    let now = all.replace("<a:bodyPr", r#"<a:bodyPr tIns="360000""#);
    assert!(xml.contains(&now), "{xml}");
    s.undo();
    assert_eq!(save("frame-undone.pptx", &s), parts);
    // What PowerPoint could not read is refused.
    let id = s.slides()[0].elements[0].id;
    for change in [
        (|frame| frame.columns = 0) as fn(&mut TextFrame),
        |frame| frame.columns = 17,
        |frame| frame.gap = -1,
        |frame| frame.margins[0] = i32::MAX,
    ] {
        assert!(s.set_text_frame(0, &[id], change).is_err());
    }
    assert!(!s.can_undo());
}

#[test]
fn text_stands_where_the_settings_say() {
    let mut s = made("Tides", false);
    let top = lines(&s)[0];
    assert!(near(top.x, 69.6));
    set(&mut s, |frame| frame.margins = [CM, CM, 0, 0]);
    let inside = lines(&s)[0];
    assert!(near(inside.x, 60. + 37.8) && near(inside.y - top.y, 37.8 - 4.8));
    set(&mut s, |frame| {
        *frame = TextFrame {
            anchor: Anchor::Bottom,
            ..Default::default()
        }
    });
    let bottom = lines(&s)[0];
    assert!(bottom.y > 200. && bottom.y + bottom.h <= 256.);
    set(&mut s, |frame| frame.anchor = Anchor::Middle);
    let middle = lines(&s)[0];
    assert!(near(middle.y - top.y, bottom.y - middle.y));

    // Upwards and downwards, it stays in its box and starts at the other end.
    set(&mut s, |frame| {
        *frame = TextFrame {
            turn: Turn::Clockwise,
            ..Default::default()
        }
    });
    let down = lines(&s)[0];
    assert!(down.h > down.w && down.x > 400. && near(down.y, 64.8));
    set(&mut s, |frame| frame.turn = Turn::Counter);
    let up = lines(&s)[0];
    assert!(up.h > up.w && up.x < 100. && near(up.y + up.h, 255.2));

    // A line that does not break goes on beyond the box.
    let long = "The harbour is open to all ships that come with the tide";
    let mut s = made(long, false);
    let broken = lines(&s).len();
    set(&mut s, |frame| frame.wrap = false);
    assert!(broken > 1 && lines(&s).len() == 1);
    assert!(lines(&s)[0].w > 400.);
}

#[test]
fn columns_start_where_the_text_does() {
    let words = ["Tides"; 12].join("\n");
    for rtl in [false, true] {
        let mut s = made(&words, rtl);
        set(&mut s, |frame| {
            frame.columns = 2;
            frame.gap = CM;
        });
        assert_eq!(frame(&s).columns_rtl, rtl);
        let all = lines(&s);
        let (first, last) = (all[0], *all.last().unwrap());
        assert_eq!(first.x > last.x, rtl, "{all:?}");
        let width = (400. - 19.2 - 37.8) / 2.;
        assert!(near((first.x - last.x).abs(), width + 37.8), "{all:?}");
    }
}

#[test]
fn a_box_grows_and_gets_smaller_with_its_text() {
    for anchor in [Anchor::Top, Anchor::Middle, Anchor::Bottom] {
        let mut s = made("Tides", false);
        set(&mut s, |frame| {
            frame.anchor = anchor;
            frame.fit = Fit::Grow;
        });
        let one = bounds(&s);
        assert!(one.h < 60. && one.w == 400., "{one:?}");
        let side = |b: Box2| match anchor {
            Anchor::Top => b.y,
            Anchor::Middle => b.y + b.h / 2.,
            _ => b.y + b.h,
        };
        assert!(near(side(one), side(Box2::new(60., 60., 400., 200.))));
        say(&mut s, "Tides\nand\nships");
        let three = bounds(&s);
        assert!(three.h > one.h * 2. && near(side(three), side(one)));
        say(&mut s, "Tides");
        assert!(near(bounds(&s).h, one.h) && near(bounds(&s).y, one.y));
        // Its height is not up to anybody, and its width is.
        let id = s.slides()[0].elements[0].id;
        let now = bounds(&s);
        let taller = Box2::new(now.x, now.y, now.w, now.h + 80.);
        s.resize_element(0, id, taller).unwrap();
        assert_eq!(bounds(&s), now);
        say(&mut s, "The harbour is open to all ships");
        let wide = bounds(&s);
        s.resize_element(0, id, Box2::new(wide.x, wide.y, 120., wide.h))
            .unwrap();
        assert!(bounds(&s).w == 120. && bounds(&s).h > wide.h * 1.5);
    }
}

#[test]
fn a_box_of_powerpoint_does_not_jump() {
    // PowerPoint made it a little higher than it would be with the fonts here.
    let mut s = read(&file(
        r#"<a:bodyPr wrap="square"><a:spAutoFit/></a:bodyPr>"#,
        &line("Tides"),
    ));
    let was = bounds(&s);
    say(&mut s, "Ships");
    assert_eq!(bounds(&s), was);
    say(&mut s, "Ships\nTides");
    let more = bounds(&s).h - was.h;
    assert!(more > 15. && more < 60., "{more}");
    s.move_element(0, s.slides()[0].elements[0].id, 5., 5.)
        .unwrap();
    assert!(near(bounds(&s).h, was.h + more));
}

#[test]
fn text_gets_smaller_until_it_fits() {
    let mut s = made("Tides", false);
    set(&mut s, |frame| frame.fit = Fit::SHRINK);
    assert_eq!(frame(&s).fit, Fit::SHRINK);
    say(&mut s, &["Tides"; 14].join("\n"));
    let Fit::Shrink { scale, less } = frame(&s).fit else {
        panic!("another fit")
    };
    assert!((25_000..80_000).contains(&scale) && less == 20_000);
    let end = lines(&s).last().copied().unwrap();
    assert!(end.y + end.h < 262., "{end:?}");
    let saved = save("frame-shrunk.pptx", &s);
    let xml = text(&saved, SLIDE);
    assert!(xml.contains(&format!(
        r#"<a:normAutofit fontScale="{scale}" lnSpcReduction="20000"/>"#
    )));
    assert_eq!(frame(&read(&saved)), frame(&s));
    // With more room it is bigger again.
    let id = s.slides()[0].elements[0].id;
    s.resize_element(0, id, Box2::new(60., 20., 400., 500.))
        .unwrap();
    assert_eq!(frame(&s).fit, Fit::SHRINK);

    // What PowerPoint measured counts as long as the text needs no other size.
    let mut s = read(&file(
        r#"<a:bodyPr><a:normAutofit fontScale="62500" lnSpcReduction="20000"/></a:bodyPr>"#,
        &line("Tides"),
    ));
    let was = frame(&s);
    say(&mut s, "Ships");
    assert_eq!(frame(&s), was);
}

#[test]
fn a_line_has_no_text_box() {
    let mut s = blank();
    let kind = ElementKind::Shape {
        shape: ShapeKind::Line,
        fill: None,
        stroke: Some(([0, 0, 0, 255], 2.)),
        paragraphs: vec![],
    };
    s.add_element(0, Box2::new(60., 60., 100., 20.), kind)
        .unwrap();
    set(&mut s, |frame| frame.columns = 2);
    assert_eq!(frame(&s), TextFrame::default());
}
