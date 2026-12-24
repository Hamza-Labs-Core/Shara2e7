// SPDX-License-Identifier: MPL-2.0
//! The caret and the chosen letters are where the slide shows the text.
use shara2e7_core::{
    Box2,
    edit::{
        DeckSession, ElementKind, ShapeKind, SlideAspect, SlideLayoutKind, TextParagraph, TextRun,
    },
    writing::{Unit, Written},
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;

const FRAME: Box2 = Box2 {
    x: 100.,
    y: 80.,
    w: 300.,
    h: 260.,
};

/// The text of a box as it is drawn, turned by an angle.
fn turned(lines: Vec<TextParagraph>, angle: f32) -> Option<Written> {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let text_box = |paragraphs| ElementKind::Shape {
        shape: ShapeKind::TextBox,
        fill: None,
        stroke: None,
        paragraphs,
    };
    let texts: Vec<_> = lines.iter().map(TextParagraph::plain_text).collect();
    let id = s.add_element(0, FRAME, text_box(lines)).unwrap();
    s.rotate_element(0, id, angle).unwrap();
    // Another text on top of it does not count.
    let other = vec![TextParagraph::plain("II", 30., false)];
    s.add_element(0, FRAME, text_box(other)).unwrap();
    let texts = if texts.is_empty() {
        vec![String::new()]
    } else {
        texts
    };
    let only = s.only(0, id).unwrap();
    assert_eq!(s.slides()[0].elements.len(), 2);
    only.to_deck().unwrap().slide(0).unwrap().written(&texts)
}

fn written(lines: Vec<TextParagraph>) -> Written {
    turned(lines, 0.).unwrap()
}

fn line(text: &str) -> TextParagraph {
    TextParagraph::plain(text, 24., false)
}

fn inside(caret: Box2) -> bool {
    caret.x >= FRAME.x - 1. && caret.x <= FRAME.x + FRAME.w + 1. && caret.y >= FRAME.y - 1.
}

#[test]
fn every_place_has_a_caret_and_a_press_finds_it() {
    let mut mixed = line("III");
    mixed.runs.push(TextRun::plain("II", 40.).bold());
    let text = written(vec![mixed, line(""), line("II")]);
    assert_eq!(text.text(), "IIIII\n\nII");
    for at in 0..=text.text().len() {
        let caret = text.caret(at);
        assert!(inside(caret) && caret.w == 0. && caret.h > 10., "{at}");
        assert_eq!(text.place(caret.x, caret.y + caret.h / 2.), at);
    }
    let x = |at| text.caret(at).x;
    assert!((0..5).all(|at| x(at) < x(at + 1)));
    // Larger letters are wider.
    assert!(x(5) - x(4) > x(1) - x(0));
    let y = |at| text.caret(at).y;
    assert!(y(0) == y(5) && y(5) < y(6) && y(6) < y(7));
    // Beside and below the text.
    assert_eq!(text.place(0., y(0) + 5.), 0);
    assert_eq!(text.place(900., y(0) + 5.), 5);
    assert_eq!(text.place(900., 700.), 9);
}

#[test]
fn chosen_letters_are_marked_and_blank_lines_too() {
    let text = written(vec![line("III"), line(""), line("II")]);
    let one = text.areas(&(1..2));
    assert_eq!(one.len(), 1);
    assert!((one[0].x - text.caret(1).x).abs() < 0.1);
    assert!((one[0].x + one[0].w - text.caret(2).x).abs() < 0.1);
    assert_eq!(text.areas(&(0..7)).len(), 3);
    assert!(text.areas(&(2..2)).is_empty());
    assert_eq!(text.around(1, Unit::Word), 0..3);
    assert_eq!(text.around(4, Unit::Word), 4..4);
    assert_eq!(text.around(6, Unit::Line), 5..7);
    assert_eq!(text.around(2, Unit::Letter), 2..2);
}

#[test]
fn the_keys_go_along_the_lines_as_they_are_broken() {
    // More words than fit in a line of the box.
    let words = ["IIII"; 40].join(" ");
    let text = written(vec![line(&words)]);
    let end = text.edge(0, true);
    assert!(end > 0 && end < words.len());
    assert_eq!(text.caret(end).y, text.caret(0).y);
    let next = end + 1;
    assert!(text.caret(next).y > text.caret(end).y);
    assert_eq!(text.edge(next, false), next);
    assert_eq!(text.edge(next + 3, false), next);
    let (below, x) = text.step(2, true, None);
    assert_eq!(below, next + 2);
    assert_eq!(text.step(below, false, Some(x)).0, 2);
    // No line above, and none below.
    assert_eq!(text.step(2, false, None).0, 0);
    assert_eq!(text.step(words.len() - 1, true, None).0, words.len());
}

/// A short line on the way does not change how far from the left it goes on.
#[test]
fn up_and_down_keep_their_place() {
    let text = written(vec![line("IIIII"), line("I"), line("IIIII")]);
    let (short, x) = text.step(4, true, None);
    assert_eq!(short, 7);
    assert_eq!(text.step(short, true, Some(x)).0, 12);
}

#[test]
fn a_shape_without_text_has_a_caret() {
    let text = written(vec![]);
    assert_eq!(text.text(), "");
    assert!(inside(text.caret(0)));
    assert_eq!(text.place(200., 200.), 0);
    let mut bullet = line("");
    bullet.list = shara2e7_core::edit::ListItem::bullet(18.);
    let text = written(vec![bullet]);
    assert!(inside(text.caret(0)) && text.caret(0).x > FRAME.x + 5.);
}

#[test]
fn from_the_right_and_on_its_side() {
    let text = written(vec![TextParagraph::plain("مرفأ", 24., true)]);
    assert!(text.rtl(0));
    let (start, end) = (text.caret(0), text.caret(text.text().len()));
    assert!(start.x > end.x && start.x > FRAME.x + FRAME.w / 2.);
    let text = turned(vec![line("III")], 90.).unwrap();
    let caret = text.caret(2);
    assert!(caret.h < 0.1 && caret.w > 10.);
    assert!(text.caret(0).y < caret.y);
    assert_eq!(text.place(caret.x + caret.w / 2., caret.y), 2);
    // Neither upright nor on its side: people write in a plain field.
    assert!(turned(vec![line("III")], 30.).is_none());
}

/// A new text in a presentation of PowerPoint, whose layouts have texts too.
#[test]
fn on_a_slide_of_a_file() {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let docs = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs");
    for file in ["Tideline.pptx", "مرافئ.pptx"] {
        let deck = shara2e7_core::open(&std::fs::read(docs.join(file)).unwrap()).unwrap();
        let (mut s, _) = DeckSession::import(&deck, |_| panic!("a slide is a picture")).unwrap();
        let at = s.add_slide(Some(0), SlideLayoutKind::Blank, true).unwrap();
        for lines in [
            ["III", "II"],
            ["أعلى مدّ في Tideline عند 11:50", "ومساحة 420 m2"],
        ] {
            let kind = ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: lines.map(|l| TextParagraph::plain(l, 24., true)).into(),
            };
            let id = s.add_element(at, FRAME, kind).unwrap();
            let slide = s.only(at, id).unwrap().to_deck().unwrap().slide(0).unwrap();
            let drawn: Vec<_> = slide
                .paragraphs
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let rows = slide.lines.iter().filter(|l| l.paragraph == i).count();
                    (&p.text, p.bullet_end, rows)
                })
                .collect();
            let written = slide.written(&lines.map(str::to_owned));
            assert!(written.is_some(), "{file}: {drawn:?} {}", slide.truncated);
        }
    }
}
