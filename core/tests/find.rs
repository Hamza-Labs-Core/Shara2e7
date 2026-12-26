// SPDX-License-Identifier: MPL-2.0
//! Find and replace over the text and notes of a presentation.
use shara2e7_core::{
    Box2,
    edit::{
        DeckSession, ElementKind, Found, SlideAspect, SlideLayoutKind, Spot, TableCell, TableRow,
        TextParagraph, TextRun,
    },
    find::Find,
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;

fn find(text: &str) -> Find {
    Find {
        text: text.into(),
        ..Default::default()
    }
}

fn text_box(lines: Vec<TextParagraph>) -> ElementKind {
    ElementKind::Shape {
        shape: shara2e7_core::edit::ShapeKind::TextBox,
        fill: None,
        stroke: None,
        paragraphs: lines,
    }
}

/// Two slides: a text box of several runs and a table, then only notes.
fn deck() -> (DeckSession, u64, u64) {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let mut styled = TextParagraph::plain("The ti", 24., false);
    styled.runs.push(
        TextRun::plain("de ta", 24.)
            .bold()
            .with_color([200, 0, 0, 255]),
    );
    styled.runs.push(TextRun::plain("ble of tides", 24.));
    let lines = vec![styled, TextParagraph::plain("مَرفأ الشمال", 24., true)];
    let shape = s
        .add_element(0, Box2::new(60., 60., 600., 160.), text_box(lines))
        .unwrap();
    let rows = vec![TableRow {
        origin: Default::default(),
        height: 50.,
        cells: vec![
            TableCell::text("tide", false),
            TableCell::text("مرفا", true),
        ],
    }];
    let kind = ElementKind::Table {
        style: Default::default(),
        rtl: false,
        col_widths: vec![200., 200.],
        rows,
    };
    let table = s
        .add_element(0, Box2::new(60., 300., 400., 50.), kind)
        .unwrap();
    s.set_slide_notes(0, "High tide\nLow Tide".into()).unwrap();
    s.add_slide(None, SlideLayoutKind::Blank, false).unwrap();
    s.set_slide_notes(1, "المرفأ والمد".into()).unwrap();
    s.mark_clean();
    (s, shape, table)
}

fn runs(s: &DeckSession, id: u64, line: usize) -> Vec<TextRun> {
    match &s.slides()[0].element(id).unwrap().kind {
        ElementKind::Shape { paragraphs, .. } => paragraphs[line].runs.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn finds_text_boxes_tables_and_notes_in_order() {
    let (s, shape, table) = deck();
    let spots: Vec<_> = s
        .find(&find("TIDE"))
        .into_iter()
        .map(|f| (f.slide, f.spot, f.range))
        .collect();
    assert_eq!(
        spots,
        [
            (0, Spot::Shape(shape), 4..8),
            (0, Spot::Shape(shape), 18..22),
            (0, Spot::Cell(table, 0, 0), 0..4),
            (0, Spot::Notes, 5..9),
            (0, Spot::Notes, 14..18),
        ]
    );
    let places: Vec<_> = s
        .find(&find("مرفأ"))
        .into_iter()
        .map(|f| (f.slide, f.spot))
        .collect();
    assert_eq!(
        places,
        [
            (0, Spot::Shape(shape)),
            (0, Spot::Cell(table, 0, 1)),
            (1, Spot::Notes),
        ]
    );
    assert!(s.find(&find("")).is_empty());
}

#[test]
fn replacing_keeps_the_look_of_the_text_around() {
    let (mut s, shape, _) = deck();
    let first = s.find(&find("tide")).remove(0);
    s.replace(&find("tide"), &first, "wave\nx").unwrap();
    let now = runs(&s, shape, 0);
    let texts: Vec<_> = now.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(texts, ["The wave x", " ta", "ble of tides"]);
    assert!(!now[0].bold && now[1].bold);
    // It is no longer there.
    assert!(s.replace(&find("tide"), &first, "wave").is_err());
    let gone = Found { slide: 9, ..first };
    assert!(s.replace(&find("tide"), &gone, "wave").is_err());
    s.undo();
    assert!(!s.is_dirty());
}

#[test]
fn replacing_all_is_one_step() {
    let (mut s, shape, table) = deck();
    let before = s.slides().to_vec();
    // The new text has the old one in it.
    assert_eq!(s.replace_all(&find("tide"), "tide time").unwrap(), 5);
    assert_eq!(s.find(&find("tide time")).len(), 5);
    assert_eq!(s.slides()[0].notes, "High tide time\nLow tide time");
    let after = s.slides().to_vec();
    assert!(s.undo());
    assert_eq!(s.slides(), before);
    assert!(!s.is_dirty());
    assert!(s.redo());
    assert_eq!(s.slides(), after);

    // Arabic, with its marks, in a saved file.
    assert_eq!(s.replace_all(&find("مرفأ"), "ميناء").unwrap(), 3);
    assert_eq!(s.slides()[1].notes, "الميناء والمد");
    let deck = open(&write_pptx_bytes(&s).unwrap()).unwrap();
    let (again, _) = DeckSession::import(&deck, |_| panic!()).unwrap();
    assert_eq!(again.find(&find("ميناء")).len(), 3);
    assert_eq!(runs(&s, shape, 1)[0].text, "ميناء الشمال");
    let ElementKind::Table { rows, .. } = &s.slides()[0].element(table).unwrap().kind else {
        panic!()
    };
    assert_eq!(rows[0].cells[1].paragraphs[0].plain_text(), "ميناء");
}

#[test]
fn text_can_be_taken_out() {
    let (mut s, shape, table) = deck();
    assert_eq!(
        s.replace_all(&find("The tide table of tides"), "").unwrap(),
        1
    );
    let left = runs(&s, shape, 0);
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].text, "");
    s.replace_all(&find("tide"), "").unwrap();
    let ElementKind::Table { rows, .. } = &s.slides()[0].element(table).unwrap().kind else {
        panic!()
    };
    assert_eq!(rows[0].cells[0].paragraphs[0].plain_text(), "");
    open(&write_pptx_bytes(&s).unwrap()).unwrap();
}

#[test]
fn nothing_changes_without_a_match_or_room() {
    let (mut s, ..) = deck();
    let steps = s.can_undo();
    assert_eq!(s.replace_all(&find("whale"), "x").unwrap(), 0);
    assert_eq!(s.replace_all(&find(""), "x").unwrap(), 0);
    // The same text again is no edit.
    let case = Find {
        match_case: true,
        ..find("tide")
    };
    s.replace_all(&case, "tide").unwrap();
    assert!(!s.is_dirty());
    assert_eq!(s.can_undo(), steps);
    // More than a slide can hold: all or nothing.
    let before = s.slides().to_vec();
    assert!(s.replace_all(&find("tide"), &"x".repeat(60_000)).is_err());
    assert_eq!(s.slides(), before);
    assert!(!s.is_dirty());
}

#[test]
fn many_slides_are_replaced_quickly() {
    let (mut s, ..) = deck();
    let text = "tide and time ".repeat(100);
    for i in 0..200 {
        let i = s.add_slide(Some(i), SlideLayoutKind::Blank, false).unwrap();
        let lines = vec![TextParagraph::plain(text.as_str(), 12., false); 4];
        s.add_element(i, Box2::new(0., 0., 900., 500.), text_box(lines))
            .unwrap();
    }
    let start = std::time::Instant::now();
    assert_eq!(s.replace_all(&find("time"), "hour").unwrap(), 80_000);
    assert!(start.elapsed().as_secs() < 20, "{:?}", start.elapsed());
    s.undo();
    assert_eq!(s.find(&find("time")).len(), 80_000);
}

#[test]
fn marks_are_where_the_text_is_drawn() {
    let (s, ..) = deck();
    let deck = s.to_deck().unwrap();
    let slide = deck.slide(0).unwrap();
    let marks = slide.marks(&find("tide"));
    // Notes are not on the slide.
    assert_eq!(marks.len(), 3);
    assert_eq!(&*marks[0].text, "The tide table of tides");
    // Places in one paragraph share its text.
    assert!(std::sync::Arc::ptr_eq(&marks[0].text, &marks[1].text));
    assert_eq!((marks[0].start, marks[1].start), (4, 18));
    let inside = |inner: &Box2, outer: Box2| {
        inner.x >= outer.x - 1.
            && inner.y >= outer.y - 1.
            && inner.x + inner.w <= outer.x + outer.w + 1.
            && inner.y + inner.h <= outer.y + outer.h + 1.
    };
    for (mark, b) in marks.iter().zip([
        Box2::new(60., 60., 600., 160.),
        Box2::new(60., 60., 600., 160.),
        Box2::new(60., 300., 200., 50.),
    ]) {
        assert!(!mark.areas.is_empty());
        for area in &mark.areas {
            assert!(inside(area, b) && area.w > 4. && area.h > 4., "{area:?}");
        }
    }
    assert!(marks[0].areas[0].x < marks[1].areas[0].x);

    // In a turned box the mark turns too.
    let mut s = s;
    let id = s.slides()[0].elements[0].id;
    s.rotate_element(0, id, 90.).unwrap();
    let slide = s.to_deck().unwrap().slide(0).unwrap();
    let area = slide.marks(&find("tide"))[0].areas[0];
    assert!(area.h > area.w, "{area:?}");
    assert!(
        inside(&area, Box2::new(280., -160., 160., 600.)),
        "{area:?}"
    );
}
