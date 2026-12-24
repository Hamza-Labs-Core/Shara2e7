// SPDX-License-Identifier: MPL-2.0
//! The caret and the chosen letters are where the slide shows the text.
use shara2e7_core::{
    Box2,
    edit::{
        DeckSession, ElementKind, ShapeKind, SlideAspect, SlideLayoutKind, TextParagraph, TextRun,
    },
    writing::{Spot, Unit, Written},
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

/// All the steps of an arrow, to where it does not go on.
fn walk(text: &Written, from: Spot, right: bool, left_down: &mut Option<bool>) -> Vec<Spot> {
    let mut way = vec![from];
    loop {
        let now = way[way.len() - 1];
        let (next, down) = text.beside(now, right, false, *left_down, None);
        *left_down = down;
        if next == now {
            return way;
        }
        way.push(next);
        assert!(way.len() < 1000);
    }
}

#[test]
fn arrows_go_from_row_to_row() {
    let words = ["IIII"; 40].join(" ");
    let text = written(vec![line(&words)]);
    let mut down = None;
    let on = walk(&text, text.spot(0), true, &mut down);
    let places: Vec<_> = on.iter().map(|spot| spot.at).collect();
    assert_eq!(places, (0..=words.len()).collect::<Vec<_>>());
    let rows = on.iter().map(|spot| text.caret_in(*spot).y);
    assert!(rows.is_sorted());
    let back = walk(&text, on[on.len() - 1], false, &mut down);
    assert_eq!(back.len(), on.len());
    assert_eq!(back[back.len() - 1].at, 0);
    // A space at the end is a letter to pass, and so is a blank line.
    let text = written(vec![line("I "), line(""), line("I")]);
    let places = walk(&text, text.spot(0), true, &mut None);
    let places: Vec<_> = places.iter().map(|spot| spot.at).collect();
    assert_eq!(places, [0, 1, 2, 3, 4, 5]);
}

/// One arrow gets through paragraphs of both directions, and the other back.
#[test]
fn arrows_go_through_both_directions() {
    let rtl = |text: &str| TextParagraph::plain(text, 24., true);
    let text = written(vec![rtl("مرفأ"), line("III"), rtl("بحر")]);
    let mut down = None;
    let on = walk(&text, text.spot(0), false, &mut down);
    let places: Vec<_> = on.iter().map(|spot| spot.at).collect();
    assert_eq!(
        places,
        [0, 2, 4, 6, 8, 12, 11, 10, 9, 13, 15, 17, 19],
        "{on:?}"
    );
    let back = walk(&text, on[on.len() - 1], true, &mut down);
    let places: Vec<_> = back.iter().map(|spot| spot.at).collect();
    assert_eq!(places, [19, 17, 15, 13, 9, 10, 11, 12, 8, 6, 4, 2, 0]);
}

/// Each step passes one letter, and the caret stands beside it.
#[cfg(feature = "bundled-fonts")]
#[test]
fn the_caret_stands_beside_the_letter_it_passed() {
    let long = ["ميناء Port 12 بحر"; 12].join(" ");
    for source in [
        "ميناء 12",
        "ميناء Port بحر",
        "Port ميناء",
        "Portميناء ١٢",
        &long,
    ] {
        for rtl in [true, false] {
            let text = written(vec![TextParagraph::plain(source, 24., rtl)]);
            let mut down = None;
            let begin = walk(&text, text.spot(0), !rtl, &mut down);
            // To the start of the first row, and from there to the end.
            let begin = walk(&text, begin[begin.len() - 1], rtl, &mut down);
            let way = walk(&text, begin[begin.len() - 1], !rtl, &mut down);
            assert_eq!(way.len(), source.chars().count() + 1, "{source} {rtl}");
            for steps in way.windows(2) {
                let [was, now] = [steps[0], steps[1]].map(|spot| text.caret_in(spot));
                if now.y > was.y {
                    continue;
                }
                assert_eq!(now.y, was.y);
                let passed = if rtl { was.x - now.x } else { now.x - was.x };
                assert!(passed > -0.1, "{source} {rtl} {steps:?}");
                let at = steps[1].at;
                // At the sides of a row it is where the row starts or ends.
                if [false, true].iter().any(|end| text.edge(at, *end) == at) {
                    continue;
                }
                let before = source[..at].char_indices().next_back();
                let after = source[at..].chars().next();
                let letters = [
                    before.map(|(start, _)| start..at),
                    after.map(|c| at..at + c.len_utf8()),
                ];
                let beside = letters.into_iter().flatten().any(|letter| {
                    let sides = |b: &Box2| [b.x, b.x + b.w].map(|x| (x - now.x).abs() < 0.1);
                    let areas = text.areas(&letter);
                    let mut areas = areas.iter().filter(|b| (b.y - now.y).abs() < 0.1);
                    areas.any(|area| sides(area).contains(&true))
                });
                assert!(beside, "{source} {rtl} {steps:?}");
            }
        }
    }
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn arrows_go_over_words_as_they_are_drawn() {
    let walk = |source: &str, right: bool| {
        let text = written(vec![TextParagraph::plain(source, 24., true)]);
        let mut now = text.spot(if right { source.len() } else { 0 });
        let mut way = vec![];
        loop {
            let (next, _) = text.beside(now, right, true, None, None);
            if next == now {
                return way;
            }
            way.push(next.at);
            now = next;
            assert!(way.len() < 20);
        }
    };
    // On a Mac to the far side of a word, and elsewhere to where a word starts.
    let mac = cfg!(target_os = "macos");
    let text = "ميناء Port 12 بحر";
    let left = if mac {
        [10, 16, 11, 25]
    } else {
        [11, 15, 19, 25]
    };
    assert_eq!(walk(text, false), left);
    assert_eq!(walk(text, true), [19, 15, 18, 0]);
    // On the left side of the number the text ends.
    let next = if mac { 10 } else { 11 };
    assert_eq!(walk("ميناء 12", false), [next, 13]);
    assert_eq!(walk("ميناء ١٢", false), [next, 15]);
}

/// At the outer sides of a row it starts and ends, whatever way the letters
/// there run. A press of the pointer finds the same.
#[cfg(feature = "bundled-fonts")]
#[test]
fn the_sides_of_a_row_are_its_start_and_end() {
    for (source, rtl, left, right) in [
        ("ميناء 12", true, 13, 0),
        ("ميناء Port", true, 15, 0),
        ("Port ميناء", true, 15, 0),
        ("Port ميناء", false, 0, 15),
        ("ميناء Port", false, 0, 15),
        // One word runs its own way.
        ("ميناء", false, 10, 0),
        ("Port", true, 0, 4),
    ] {
        let text = written(vec![TextParagraph::plain(source, 24., rtl)]);
        let start = text.spot(0);
        // There and back, so that the caret comes to each side with a step.
        let one = walk(&text, start, true, &mut None);
        let one = walk(&text, one[one.len() - 1], false, &mut None);
        let two = walk(&text, one[one.len() - 1], true, &mut None);
        for (way, at) in [(one, left), (two, right)] {
            let spot = way[way.len() - 1];
            assert_eq!(spot.at, at, "{source} {rtl} {way:?}");
            let caret = text.caret_in(spot);
            let found = text.spot_near(caret.x, caret.y + caret.h / 2.);
            assert_eq!(found, spot, "{source} {rtl}");
        }
    }
    // All that the caret passed is chosen, from both ends.
    let text = written(vec![TextParagraph::plain("ميناء 12", 24., true)]);
    let reach = |from: usize, steps: usize| {
        (0..steps).fold(text.spot(from), |now, _| {
            text.beside(now, false, false, None, Some(from)).0
        })
    };
    assert_eq!(reach(0, 8).at, 13);
    assert_eq!(reach(13, 2).at, 11);
}
