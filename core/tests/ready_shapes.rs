// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! All ready shapes: drawn, changed, pulled by their handles, and saved with
//! their values in both ways of saving.
use samples::{Page, Parts, deck, line, shape, text, unzip, zip_up};
use shara2e7_core::{
    Box2,
    edit::{
        Anchor, DeckSession, ElementKind, Fit, Ready, ShapeKind, SlideAspect, SlideElement,
        TextFrame, TextParagraph, Turn, families,
    },
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const SLIDE: &str = "ppt/slides/slide1.xml";
const FILL: &str = r#"<a:solidFill><a:srgbClr val="3366AA"/></a:solidFill>"#;

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn file(objects: String) -> Parts {
    let page = Page {
        name: "shapes",
        objects,
        ..Default::default()
    };
    deck(&write_pptx_bytes(&blank()).unwrap(), &[page])
}

fn read(bytes: &[u8]) -> DeckSession {
    let deck = open(bytes).unwrap();
    DeckSession::import(&deck, |_| panic!("a slide became a picture"))
        .unwrap()
        .0
}

fn save(name: &str, s: &DeckSession) -> Vec<u8> {
    let bytes = write_pptx_bytes(s).unwrap();
    if let Some(dir) = std::env::var_os("PPTX_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(name), &bytes).unwrap();
    }
    bytes
}

fn slide(bytes: &[u8]) -> String {
    text(&unzip(bytes), SLIDE)
}

fn kind(s: &DeckSession, slide: usize, at: usize) -> ShapeKind {
    match &s.slides()[slide].elements[at].kind {
        ElementKind::Shape { shape, .. } => *shape,
        other => panic!("no shape: {other:?}"),
    }
}

fn add(s: &mut DeckSession, slide: usize, b: Box2, shape: Ready) -> u64 {
    let kind = ElementKind::Shape {
        shape: ShapeKind::Ready(shape),
        fill: Some([51, 102, 170, 255]),
        stroke: Some(([20, 30, 40, 255], 2.)),
        paragraphs: vec![],
    };
    s.add_element(slide, b, kind).unwrap()
}

fn find(id: &str) -> Ready {
    Ready::find(id).unwrap()
}

/// Pull every handle a little to the middle.
fn pull_all(s: &mut DeckSession, slide: usize, id: u64) {
    let count = s.slides()[slide].element(id).unwrap().handles().len();
    for i in 0..count {
        let el = s.slides()[slide].element(id).unwrap();
        let ((x, y), (cx, cy)) = (el.handles()[i], el.bounds.center());
        let to = (x + (cx - x) * 0.2 + 2., y + (cy - y) * 0.2 + 2.);
        s.pull_handle(slide, id, i, to).unwrap();
    }
}

#[test]
fn every_shape_is_saved_with_the_values_of_its_handles() {
    let mut s = blank();
    let shapes: Vec<_> = families().iter().flat_map(|f| &f.shapes).collect();
    assert_eq!(shapes.len(), 176);
    let mut want = vec![];
    let mut pulled = 0;
    for (page, shapes) in shapes.chunks(24).enumerate() {
        if page > 0 {
            s.duplicate_slide(page - 1).unwrap();
            let old: Vec<_> = s.slides()[page].elements.iter().map(|el| el.id).collect();
            for id in old {
                s.delete_element(page, id).unwrap();
            }
        }
        for (i, named) in shapes.iter().enumerate() {
            let (x, y) = ((i % 8) as f32 * 155. + 25., (i / 8) as f32 * 220. + 25.);
            let id = add(&mut s, page, Box2::new(x, y, 120., 150.), named.shape);
            pull_all(&mut s, page, id);
            let now = kind(&s, page, i).ready().unwrap();
            assert_eq!(now.id(), named.shape.id());
            pulled += usize::from(now != named.shape);
            want.push(now);
        }
    }
    assert!(pulled > 100, "{pulled}");
    let first = save("ready-shapes.pptx", &s);
    let again = read(&first);
    let known = |s: &DeckSession| -> Vec<_> {
        let elements = s.slides().iter().flat_map(|slide| &slide.elements);
        elements
            .map(|el| match &el.kind {
                ElementKind::Shape { shape, .. } => shape.ready().unwrap(),
                other => panic!("no shape: {other:?}"),
            })
            .collect()
    };
    assert_eq!(known(&again), want);
    // And once more, now that the file is the one that is kept.
    assert_eq!(known(&read(&save("ready-shapes-2.pptx", &again))), want);
}

#[test]
fn only_the_outline_changes_in_the_file() {
    let star = r#"<a:prstGeom prst="star5"><a:avLst><a:gd name="adj" fmla="val 25000"/></a:avLst></a:prstGeom>"#;
    let more = r#"<a:effectLst><a:outerShdw blurRad="50800" dist="38100" dir="2700000"><a:srgbClr val="000000"/></a:outerShdw></a:effectLst>"#;
    let look = format!("{star}{FILL}{more}");
    let bytes = zip_up(&file(shape(2, [100, 100, 200, 200], &look, &line("Star"))));
    let mut s = read(&bytes);
    let before = slide(&save("ready-star.pptx", &s));
    assert!(before.contains(star));
    let id = s.slides()[0].elements[0].id;
    let (x, y) = s.slides()[0].elements[0].handles()[0];
    s.pull_handle(0, id, 0, (x, y + 20.)).unwrap();
    let after = slide(&save("ready-star-pulled.pptx", &s));
    let start = before.find("<a:prstGeom").unwrap();
    assert_eq!(before[..start], after[..start]);
    let rest = |xml: &str| xml.split_once("</a:prstGeom>").unwrap().1.to_owned();
    assert_eq!(rest(&before), rest(&after));
    assert!(!after.contains(star));
    let now = kind(&s, 0, 0);
    assert_eq!(kind(&read(&save("ready-star-2.pptx", &s)), 0, 0), now);

    s.change_shapes(0, &[id], find("heart")).unwrap();
    let heart = slide(&save("ready-heart.pptx", &s));
    assert!(heart.contains(r#"<a:prstGeom prst="heart"><a:avLst/></a:prstGeom>"#));
    assert_eq!(rest(&before), rest(&heart));
    // Two steps back, and the file is what it was.
    assert!(s.undo() && s.undo());
    assert_eq!(slide(&save("ready-star-back.pptx", &s)), before);
}

#[test]
fn a_drawn_outline_becomes_a_ready_shape() {
    let own = format!(
        r#"<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="0" t="0" r="r" b="b"/><a:pathLst><a:path w="100" h="50"><a:moveTo><a:pt x="0" y="50"/></a:moveTo><a:lnTo><a:pt x="50" y="0"/></a:lnTo><a:lnTo><a:pt x="100" y="50"/></a:lnTo><a:close/></a:path></a:pathLst></a:custGeom>{FILL}"#
    );
    let bytes = zip_up(&file(shape(2, [100, 100, 200, 100], &own, "")));
    let mut s = read(&bytes);
    assert_eq!(kind(&s, 0, 0), ShapeKind::Other);
    let el = &s.slides()[0].elements[0];
    assert!(el.can_change_shape() && el.handles().is_empty());
    let id = el.id;
    s.change_shapes(0, &[id], find("cloud")).unwrap();
    let xml = slide(&save("ready-cloud.pptx", &s));
    assert!(!xml.contains("custGeom") && xml.contains(r#"prst="cloud""#));
}

#[test]
fn several_shapes_change_in_one_step_and_lines_stay() {
    let mut s = blank();
    let b = Box2::new(100., 100., 200., 120.);
    let ids = [
        add(&mut s, 0, b, find("plus")),
        add(&mut s, 0, b, find("sun")),
        add(&mut s, 0, b, find("line")),
        add(&mut s, 0, b, find("hexagon")),
    ];
    pull_all(&mut s, 0, ids[3]);
    let hexagon = kind(&s, 0, 3);
    let revision = s.revision();
    s.change_shapes(0, &ids, find("hexagon")).unwrap();
    assert_ne!(s.revision(), revision);
    assert_eq!(kind(&s, 0, 0), ShapeKind::Ready(find("hexagon")));
    assert_eq!(kind(&s, 0, 1), ShapeKind::Ready(find("hexagon")));
    assert_eq!(kind(&s, 0, 2).ready(), Some(find("line")));
    // One that has the shape already keeps what its handles did.
    assert_eq!(kind(&s, 0, 3), hexagon);
    assert!(s.undo());
    assert_eq!(kind(&s, 0, 0), ShapeKind::Ready(find("plus")));
    assert_eq!(kind(&s, 0, 1), ShapeKind::Ready(find("sun")));
    // Nothing to change is no step.
    let revision = s.revision();
    s.change_shapes(0, &ids[..1], find("plus")).unwrap();
    assert_eq!(s.revision(), revision);
    assert!(s.change_shapes(0, &ids[2..3], find("plus")).is_err());
    assert!(s.change_shapes(0, &ids, find("line")).is_err());
    assert!(s.pull_handle(0, ids[0], 9, (0., 0.)).is_err());
    // The usual rectangle is the one of the editor.
    s.change_shapes(0, &ids[..1], find("rect")).unwrap();
    assert_eq!(kind(&s, 0, 0), ShapeKind::Rect);
}

#[test]
fn handles_follow_a_turned_and_mirrored_shape() {
    let mut s = blank();
    let b = Box2::new(300., 200., 300., 160.);
    let id = add(&mut s, 0, b, find("rightArrow"));
    let plain = s.slides()[0].element(id).unwrap().handles();
    s.flip_elements(0, &[id], true).unwrap();
    let el = s.slides()[0].element(id).unwrap();
    for ((x, y), (left, top)) in plain.iter().zip(el.handles()) {
        assert!((x + left - 2. * b.center().0).abs() < 0.1 && (y - top).abs() < 0.1);
    }
    s.rotate_element(0, id, 30.).unwrap();
    for i in 0..plain.len() {
        let el = s.slides()[0].element(id).unwrap();
        let ((x, y), (cx, cy)) = (el.handles()[i], el.bounds.center());
        let near = (x + (cx - x) * 0.1, y + (cy - y) * 0.1);
        s.pull_handle(0, id, i, near).unwrap();
        let el = s.slides()[0].element(id).unwrap();
        let there = el.handles()[i];
        // It is as close as its line lets it be, so pulling again is no change.
        let again = el.pulled(i, there).unwrap();
        let shape = SlideElement {
            kind: ElementKind::Shape {
                shape: ShapeKind::Ready(again),
                fill: None,
                stroke: None,
                paragraphs: vec![],
            },
            ..el.clone()
        };
        let same = shape.handles()[i];
        assert!((there.0 - same.0).hypot(there.1 - same.1) < 0.1);
        assert!((there.0 - x).hypot(there.1 - y) > 1.);
        assert!((there.0 - near.0).hypot(there.1 - near.1) < 20.);
    }
    let el = s.slides()[0].element(id).unwrap();
    let lines = el.outline_of(kind(&s, 0, 0).ready().unwrap());
    assert_eq!(lines.len(), 1);
    let (lines, (cx, cy)) = (lines[0].bounds(), b.center());
    let middle = (lines.left() + lines.right()) / 2.;
    assert!((middle - cx).abs() < 60. && lines.top() < cy && lines.bottom() > cy);
}

#[test]
fn text_stays_inside_the_shape() {
    let mut s = blank();
    let b = Box2::new(200., 100., 400., 300.);
    let id = add(&mut s, 0, b, find("wedgeEllipseCallout"));
    let words = TextParagraph::plain("Tide tables for the harbor", 18., false);
    s.set_shape_paragraphs(0, id, vec![words]).unwrap();
    let left = |s: &DeckSession| {
        let slide = s.to_deck().unwrap().slide(0).unwrap();
        let written = slide.written(&["Tide tables for the harbor".into()]);
        written.expect("text on the slide").caret(0).x
    };
    let ellipse = left(&s);
    s.change_shapes(0, &[id], find("rect")).unwrap();
    // An ellipse leaves about a seventh of its width free on each side.
    assert!(ellipse - left(&s) > 40., "{ellipse} {}", left(&s));
}

/// The margins, the position and the rotation of the text count from the area
/// that its shape has for it.
#[test]
fn turned_text_with_margins_stays_in_the_area_of_its_shape() {
    let mut s = blank();
    let b = Box2::new(100., 100., 400., 200.);
    // An ellipse has room for text up to its points at 45 degrees.
    let part = (1. - std::f32::consts::FRAC_1_SQRT_2) / 2.;
    let (x, y) = (b.w * part, b.h * part);
    let inside = Box2::new(b.x + x, b.y + y, b.w - 2. * x, b.h - 2. * y);
    let frame = |frame: &mut TextFrame| {
        frame.margins = [360_000, 90_000, 0, 180_000];
        frame.anchor = Anchor::Middle;
        frame.turn = Turn::Counter;
    };
    for (b, shape) in [(b, find("ellipse")), (inside, find("rect"))] {
        let id = add(&mut s, 0, b, shape);
        let words = TextParagraph::plain("Tide", 18., false);
        s.set_shape_paragraphs(0, id, vec![words]).unwrap();
        s.set_text_frame(0, &[id], frame).unwrap();
    }
    let lines = |s: &DeckSession| {
        let slide = s.to_deck().unwrap().slide(0).unwrap();
        let line = |i| slide.areas(i, &(0..4))[0];
        [line(0), line(1)]
    };
    let again = read(&save("ready-turned-text.pptx", &s));
    assert_eq!(again.slides()[0].elements[0].text_frame.turn, Turn::Counter);
    for s in [&s, &again] {
        let [own, wanted] = lines(s);
        // The word goes up.
        assert!(own.h > own.w, "{own:?}");
        for (a, b) in [
            (own.x, wanted.x),
            (own.y, wanted.y),
            (own.w, wanted.w),
            (own.h, wanted.h),
        ] {
            assert!((a - b).abs() < 0.5, "{own:?} {wanted:?}");
        }
    }
}

/// Text gets smaller, and a shape higher, by the room inside of the shape: a
/// diamond has half of its sides for text, and an ellipse 0.707 of them.
#[test]
fn text_and_shape_fit_each_other_by_the_area_inside() {
    let words = |lines: usize| {
        let line = TextParagraph::plain("Tide", 18., false);
        vec![line; lines]
    };
    let inside = |s: &DeckSession, id: u64, part: f32| {
        let el = s.slides()[0].element(id).unwrap();
        let b = el.bounds;
        let (w, h) = (b.w * part, b.h * part);
        let (cx, cy) = b.center();
        let room = Box2::new(cx - w / 2., cy - h / 2., w, h);
        let slide = s.to_deck().unwrap().slide(0).unwrap();
        for i in 0..slide.paragraphs.len() {
            for line in slide.areas(i, &(0..4)) {
                assert!(line.x > room.x && line.x + line.w < room.x + room.w);
                assert!(line.y > room.y - 0.5, "{line:?} {room:?}");
                let end = line.y + line.h;
                assert!(end < room.y + room.h + 1., "{line:?} {room:?}");
            }
        }
        room
    };
    for (name, part) in [
        ("diamond", 0.5),
        ("ellipse", std::f32::consts::FRAC_1_SQRT_2),
    ] {
        let mut s = blank();
        let id = add(&mut s, 0, Box2::new(300., 100., 400., 300.), find(name));
        // It needs less than the shape is high, and more than it has inside.
        s.set_shape_paragraphs(0, id, words(9)).unwrap();
        s.set_text_frame(0, &[id], |frame| frame.fit = Fit::SHRINK)
            .unwrap();
        let fit = s.slides()[0].elements[0].text_frame.fit;
        let Fit::Shrink { scale, .. } = fit else {
            panic!("{name}: {fit:?}")
        };
        assert!(scale < 100_000, "{name}: {scale}");
        inside(&s, id, part);

        s.set_text_frame(0, &[id], |frame| frame.fit = Fit::Grow)
            .unwrap();
        let nine = inside(&s, id, part);
        let el = s.slides()[0].element(id).unwrap();
        assert_eq!((el.bounds.y, el.bounds.w), (100., 400.), "{name}");
        s.set_shape_paragraphs(0, id, words(12)).unwrap();
        let twelve = inside(&s, id, part);
        // The room has three lines more, and the margins of 9.6 stay.
        let more = (nine.h - 9.6) / 3.;
        assert!((twelve.h - nine.h - more).abs() < 1., "{nine:?} {twelve:?}");
        s.set_shape_paragraphs(0, id, words(9)).unwrap();
        assert!((inside(&s, id, part).h - nine.h).abs() < 0.1);

        // The same text in a rectangle needs no more than that room.
        s.change_shapes(0, &[id], find("rect")).unwrap();
        let rect = s.slides()[0].element(id).unwrap().bounds;
        assert!((rect.h - nine.h).abs() < 0.1, "{name}: {rect:?} {nine:?}");
        save(&format!("ready-fit-{name}.pptx"), &s);
    }
}

#[test]
fn values_that_are_formulas_stay_in_the_file() {
    let odd = r#"<a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="*/ 50000 1 2"/></a:avLst></a:prstGeom>"#;
    let look = format!("{odd}{FILL}");
    let bytes = zip_up(&file(shape(2, [100, 100, 200, 200], &look, "")));
    let mut s = read(&bytes);
    let id = s.slides()[0].elements[0].id;
    s.move_element(0, id, 30., 40.).unwrap();
    assert!(slide(&save("ready-formula.pptx", &s)).contains(odd));
}
