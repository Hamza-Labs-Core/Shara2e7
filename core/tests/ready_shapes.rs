// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! All ready shapes: drawn, changed, pulled by their handles, and saved with
//! their values in both ways of saving.
use samples::{Page, Parts, deck, line, shape, text, unzip, zip_up};
use shara2e7_core::{
    Box2, Item, Transform,
    edit::{
        Anchor, DeckSession, ElementKind, Fit, Ready, ShapeKind, SlideAspect, TextFrame,
        TextParagraph, Turn, families,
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
        ElementKind::Shape { shape, .. } => shape.clone(),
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
    assert!(matches!(kind(&s, 0, 0), ShapeKind::Custom(_)));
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
        let mut shape = el.clone();
        shape.kind = ElementKind::Shape {
            shape: ShapeKind::Ready(again),
            fill: None,
            stroke: None,
            paragraphs: vec![],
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
        let Fit::Shrink { scale, less } = fit else {
            panic!("{name}: {fit:?}")
        };
        // At first, only the space between the lines gets smaller.
        assert!((scale, less) != (100_000, 0), "{name}");
        inside(&s, id, part);

        s.set_text_frame(0, &[id], |frame| frame.fit = Fit::Grow)
            .unwrap();
        let nine = inside(&s, id, part);
        let el = s.slides()[0].element(id).unwrap();
        assert!((el.bounds.y - 100.).abs() < 0.01, "{name}");
        assert_eq!(el.bounds.w, 400., "{name}");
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

/// The box around the letters of a slide.
fn letters(bytes: &[u8]) -> [f32; 4] {
    fn add(items: &[Item], by: Transform, out: &mut [f32; 4]) {
        for item in items {
            match item {
                Item::Group {
                    items, transform, ..
                } => add(items, by.pre_concat(*transform), out),
                Item::Shape(shape) => {
                    let path = shape.path.clone().transform(by).unwrap();
                    let b = path.bounds();
                    out[0] = out[0].min(b.left());
                    out[1] = out[1].min(b.top());
                    out[2] = out[2].max(b.right());
                    out[3] = out[3].max(b.bottom());
                }
                _ => {}
            }
        }
    }
    let slide = open(bytes).unwrap().slide(0).unwrap();
    let mut out = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    add(&slide.page.items, Transform::identity(), &mut out);
    assert!(out[0] < out[2], "no letters");
    out
}

/// The room for text in a triangle is on its lower left. In a mirrored one, it
/// is where the triangle went, and the text is not mirrored.
#[test]
fn text_goes_where_a_mirrored_shape_has_room() {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let object = |form: &str, at: [i32; 4], flips: &str, turn: &str| {
        let look = format!(
            r#"<a:prstGeom prst="{form}"><a:avLst/></a:prstGeom><a:noFill/><a:ln><a:noFill/></a:ln>"#
        );
        let xml = shape(2, at, &look, &line("Tide"));
        xml.replace("<a:xfrm>", &format!("<a:xfrm{flips}>"))
            .replace("<a:bodyPr/>", &format!("<a:bodyPr{turn}/>"))
    };
    let group = |xml: String| {
        format!(
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="9" name="Group"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm flipH="1"><a:off x="952500" y="476250"/><a:ext cx="5715000" cy="3810000"/><a:chOff x="952500" y="476250"/><a:chExt cx="5715000" cy="3810000"/></a:xfrm></p:grpSpPr>{xml}</p:grpSp>"#
        )
    };
    let triangle = [120, 80, 240, 240];
    let (across, down) = (r#" flipH="1""#, r#" flipV="1""#);
    let both = format!("{across}{down}");
    for (flips, room, grouped) in [
        ("", [140, 220, 120, 80], false),
        (across, [220, 220, 120, 80], false),
        (down, [140, 100, 120, 80], false),
        (both.as_str(), [220, 100, 120, 80], false),
        ("", [140, 220, 120, 80], true),
        (across, [220, 220, 120, 80], true),
        (down, [140, 100, 120, 80], true),
    ] {
        let file = |xml: String| zip_up(&file(if grouped { group(xml) } else { xml }));
        // Text on its side too.
        for turn in ["", r#" vert="vert""#, r#" vert="vert270""#] {
            let own = file(object("rtTriangle", triangle, flips, turn));
            let wanted = file(object("rect", room, flips, turn));
            let what = format!("{flips}{turn} {grouped}");
            for (a, b) in letters(&own).into_iter().zip(letters(&wanted)) {
                assert!((a - b).abs() < 0.5, "{what}: {a} {b}");
            }
        }
        // The caret and what is chosen are there too.
        if flips == across && !grouped {
            let area = |bytes: &[u8]| {
                let slide = open(bytes).unwrap().slide(0).unwrap();
                slide.areas(0, &(0..4))[0]
            };
            let own = area(&file(object("rtTriangle", triangle, flips, "")));
            let wanted = area(&file(object("rect", room, flips, "")));
            assert!((own.x - wanted.x).abs() < 0.5 && (own.y - wanted.y).abs() < 0.5);
        }
    }
}

/// An ellipse with a connector from its lower right to a rectangle: side by
/// side, or the ellipse in one group and the connector in another.
fn joined(grouped: bool) -> Vec<u8> {
    let look = |form: &str| format!(r#"<a:prstGeom prst="{form}"><a:avLst/></a:prstGeom>{FILL}"#);
    let emu = |px: f32| (px * 9525.).round() as i64;
    let corner = 80. * std::f32::consts::FRAC_1_SQRT_2;
    let (x, y) = (140. + corner, 180. + corner);
    let connector = format!(
        r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="4" name="Connector 4"/><p:cNvCxnSpPr><a:stCxn id="2" idx="5"/><a:endCxn id="3" idx="1"/></p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm flipV="1"><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="straightConnector1"><a:avLst/></a:prstGeom><a:ln w="19050">{FILL}</a:ln></p:spPr></p:cxnSp>"#,
        emu(x),
        emu(140.),
        emu(400. - x),
        emu(y - 140.)
    );
    let ellipse = shape(2, [60, 100, 160, 160], &look("ellipse"), "");
    let rect = shape(3, [400, 100, 160, 80], &look("rect"), "");
    if !grouped {
        return zip_up(&file(ellipse + &rect + &connector));
    }
    let group = |id: u32, objects: String| {
        let place = r#"<a:off x="0" y="0"/><a:ext cx="7620000" cy="3810000"/><a:chOff x="0" y="0"/><a:chExt cx="7620000" cy="3810000"/>"#;
        format!(
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{id}" name="Group {id}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm>{place}</a:xfrm></p:grpSpPr>{objects}</p:grpSp>"#
        )
    };
    let more = shape(5, [60, 300, 80, 40], &look("rect"), "");
    zip_up(&file(
        group(6, ellipse + &more) + &group(7, connector + &rect),
    ))
}

/// A connector ends at the lower right of an ellipse, where a rectangle has no
/// joint. It moves to the closest one, in the file and on the slide.
#[test]
fn a_connector_holds_on_to_another_shape() {
    let mut s = read(&joined(false));
    let id = s.slides()[0].elements[0].id;
    let was = s.slides()[0].elements[2].clone();
    s.change_shapes(0, &[id], find("rect")).unwrap();
    let bytes = save("ready-connector.pptx", &s);
    let xml = slide(&bytes);
    let (_, joint) = xml.split_once(r#"<a:stCxn id="2" idx=""#).unwrap();
    let (x, y) = match &joint[..1] {
        "2" => (140., 260.),
        "3" => (220., 180.),
        other => panic!("joint {other}"),
    };
    assert!(xml.contains(r#"<a:endCxn id="3" idx="1"/>"#));
    for s in [&s, &read(&bytes)] {
        let el = &s.slides()[0].elements[2];
        let b = el.bounds;
        for (is, wanted) in [(b.x, x), (b.y, 140.), (b.w, 400. - x), (b.h, y - 140.)] {
            assert!((is - wanted).abs() < 0.1, "{b:?}");
        }
        assert!(el.flip.down && !el.flip.across);
    }
    // Back again, everything is as it was.
    s.change_shapes(0, &[id], find("ellipse")).unwrap();
    let el = &s.slides()[0].elements[2];
    assert!((el.bounds.x - was.bounds.x).abs() < 0.1);
    assert!((el.bounds.h - was.bounds.h).abs() < 0.1);
    let xml = slide(&write_pptx_bytes(&s).unwrap());
    assert!(xml.contains(r#"<a:stCxn id="2" idx="5"/>"#));

    // Moving the ellipse now carries the end along before changing its shape.
    s.move_element(0, id, 0., 40.).unwrap();
    let was = s.slides()[0].elements[2].bounds;
    s.change_shapes(0, &[id], find("rect")).unwrap();
    assert_ne!(s.slides()[0].elements[2].bounds, was);
}

/// The shape and the connector are in two groups, and change in one step.
#[test]
fn a_connector_in_another_group_goes_along() {
    let mut s = read(&joined(true));
    let was = s.slides()[0].elements.clone();
    assert_eq!(was.len(), 4);
    assert!(was[0].groups != was[2].groups && was[2].groups == was[3].groups);
    s.change_shapes(0, &[was[0].id], find("rect")).unwrap();
    let el = s.slides()[0].elements[2].clone();
    assert!((el.bounds.x - was[2].bounds.x).abs() > 1. || el.bounds.h != was[2].bounds.h);
    let bytes = save("ready-connector-groups.pptx", &s);
    let xml = slide(&bytes);
    assert!(!xml.contains(r#"<a:stCxn id="2" idx="5"/>"#));
    assert!(xml.contains(r#"<a:stCxn id="2" idx=""#));
    let (now, again) = (el.bounds, read(&bytes).slides()[0].elements[2].bounds);
    assert!((now.x - again.x).abs() < 0.1 && (now.h - again.h).abs() < 0.1);
    // One step back for both.
    assert!(s.undo());
    assert_eq!(s.slides()[0].elements, was);
    assert!(!s.undo());
}

#[test]
fn a_locked_shape_keeps_its_form() {
    let look = |form: &str| format!(r#"<a:prstGeom prst="{form}"><a:avLst/></a:prstGeom>{FILL}"#);
    let locked = |id: u32, lock: &str| {
        shape(id, [60, 60, 200, 100], &look("roundRect"), "").replace(
            "<p:cNvSpPr/>",
            &format!(r#"<p:cNvSpPr><a:spLocks {lock}="1"/></p:cNvSpPr>"#),
        )
    };
    let objects = locked(2, "noChangeShapeType") + &locked(3, "noAdjustHandles");
    let mut s = read(&zip_up(&file(objects)));
    let [form, handles] = [0, 1].map(|i| s.slides()[0].elements[i].clone());
    assert!(!form.can_change_shape() && form.handles().len() == 1);
    assert!(handles.can_change_shape() && handles.handles().is_empty());
    s.change_shapes(0, &[form.id, handles.id], find("star5"))
        .unwrap();
    assert_eq!(kind(&s, 0, 0), ShapeKind::RoundRect);
    assert_eq!(kind(&s, 0, 1), ShapeKind::Ready(find("star5")));
}

/// A yellow handle at the middle of a side is shown inside of the shape.
#[test]
fn handles_leave_room_for_each_other() {
    let mut s = blank();
    for family in families() {
        for named in &family.shapes {
            let b = Box2::new(300., 200., 300., 200.);
            let id = add(&mut s, 0, b, named.shape);
            s.rotate_element(0, id, 30.).unwrap();
            let el = s.slides()[0].element(id).unwrap();
            let (sin, cos) = 30_f32.to_radians().sin_cos();
            let (cx, cy) = b.center();
            for at in el.handles() {
                let (x, y) = el.handle_beside(at, 13.);
                let mut moves = false;
                for (i, j) in [
                    (-1, -1),
                    (0, -1),
                    (1, -1),
                    (-1, 0),
                    (1, 0),
                    (-1, 1),
                    (0, 1),
                    (1, 1),
                ] {
                    let (dx, dy) = (i as f32 * b.w / 2., j as f32 * b.h / 2.);
                    let (px, py) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
                    let off = (x - px).hypot(y - py);
                    assert!(off > 12.9, "{} {at:?} {off}", named.en);
                    moves |= (at.0 - px).hypot(at.1 - py) < 13.;
                }
                assert_eq!(moves, (x, y) != at, "{}", named.en);
            }
            s.delete_element(0, id).unwrap();
        }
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

#[test]
fn attached_routes_survive_reordering_save_and_history() {
    use shara2e7_core::edit::Route;
    for (route, preset) in [
        (Route::Straight, "straightConnector1"),
        (Route::Elbow, "bentConnector3"),
        (Route::Curve, "curvedConnector3"),
    ] {
        let mut s = blank();
        let a = add(&mut s, 0, Box2::new(20., 20., 100., 80.), find("rect"));
        let b = add(&mut s, 0, Box2::new(420., 20., 100., 80.), find("rect"));
        assert!(s.connect(0, a, a, route, false).is_err());
        let c = s.connect(0, a, b, route, false).unwrap();
        assert!(s.undo());
        assert!(s.slides()[0].element(c).is_none());
        assert!(s.redo());
        s.send_to_back(0, c).unwrap();
        let bytes = write_pptx_bytes(&s).unwrap();
        let xml = slide(&bytes);
        assert!(xml.contains(preset));
        assert!(xml.contains(r#"<a:stCxn id="3" idx="3"/>"#), "{xml}");
        assert!(xml.contains(r#"<a:endCxn id="4" idx="1"/>"#));
        let mut s = read(&bytes);
        let a = s.slides()[0].elements[1].id;
        let bounds = |s: &DeckSession| s.slides()[0].elements[0].bounds;
        let old = bounds(&s);
        s.move_element(0, a, 30., 50.).unwrap();
        let moved = bounds(&s);
        assert!((moved.x - 150.).abs() < 0.1 && (moved.h - 50.).abs() < 0.1);
        assert!(s.undo());
        assert_eq!(bounds(&s), old);
        assert!(s.redo());
        assert_eq!(bounds(&s), moved);
        s.resize_element(0, a, Box2::new(50., 70., 120., 80.))
            .unwrap();
        assert!((bounds(&s).x - 170.).abs() < 0.1);
        s.rotate_element(0, a, 90.).unwrap();
        assert!((bounds(&s).x - 110.).abs() < 0.1);
        assert!((bounds(&s).h - 110.).abs() < 0.1);
        let again = read(&write_pptx_bytes(&s).unwrap());
        assert!((bounds(&again).h - 110.).abs() < 0.1);
    }
}

#[test]
fn rtl_elbows_copies_and_detached_ends() {
    use shara2e7_core::edit::Route;
    let mut s = blank();
    let left = add(&mut s, 0, Box2::new(30., 20., 100., 80.), find("rect"));
    let right = add(&mut s, 0, Box2::new(430., 120., 100., 80.), find("rect"));
    let c = s.connect(0, left, right, Route::Elbow, true).unwrap();
    assert!(s.slides()[0].element(c).unwrap().flip.across);
    let xml = slide(&write_pptx_bytes(&s).unwrap());
    assert!(xml.contains(r#"<a:stCxn id="3" idx="1"/>"#));
    let copy = s.duplicate_elements(0, &[left, right, c]).unwrap();
    let old = s.slides()[0].element(c).unwrap().bounds;
    let copied = s.slides()[0].element(copy[2]).unwrap().bounds;
    s.move_element(0, copy[0], 40., 0.).unwrap();
    assert_eq!(s.slides()[0].element(c).unwrap().bounds, old);
    assert_ne!(s.slides()[0].element(copy[2]).unwrap().bounds, copied);
    let mut s = read(&write_pptx_bytes(&s).unwrap());
    let c = s.slides()[0].elements[2].id;
    s.reroute(0, c, Route::Curve).unwrap();
    let xml = slide(&write_pptx_bytes(&s).unwrap());
    assert!(xml.contains("curvedConnector3"));
    assert_eq!(xml.matches("<a:stCxn ").count(), 2);
    assert!(s.undo());
    assert!(!slide(&write_pptx_bytes(&s).unwrap()).contains("curvedConnector3"));
    let right = s.slides()[0].elements[1].id;
    s.delete_element(0, right).unwrap();
    let xml = slide(&write_pptx_bytes(&s).unwrap());
    assert_eq!(xml.matches("<a:stCxn ").count(), 1);
    assert_eq!(xml.matches("<a:endCxn ").count(), 2);
}

#[test]
fn edits_keep_theme_stops_and_each_end_across_reopen() {
    use shara2e7_core::edit::{Brush, Decoration as D, Ink};
    let mut s = blank();
    let id = add(&mut s, 0, Box2::new(10., 20., 220., 100.), find("rect"));
    let gradient = Brush::Linear(
        315,
        vec![
            (0, Ink::Theme(4, 255)),
            (43210, Ink::Rgb([17, 34, 51, 128])),
            (100000, Ink::Theme(5, 0)),
        ],
    );
    s.decorate(0, id, D::Fill(gradient)).unwrap();
    let before = slide(&write_pptx_bytes(&s).unwrap());
    s.together(|s| {
        for change in [
            D::Dash(6),
            D::Start(2),
            D::End(4),
            D::Width(3.),
            D::Outline(Some(Ink::Theme(6, 128))),
            D::Join(1),
            D::Cap(1),
            D::Compound(1),
        ] {
            s.decorate(0, id, change)?;
        }
        Ok(())
    })
    .unwrap();
    let bytes = write_pptx_bytes(&s).unwrap();
    let xml = slide(&bytes);
    for expected in [
        r#"ang="18900000""#,
        r#"pos="43210""#,
        "accent1",
        "accent2",
        "accent3",
        "112233",
        "lgDashDotDot",
        "stealth",
        "oval",
        "bevel",
        r#"cap="rnd""#,
        r#"cmpd="dbl""#,
        r#"w="28575""#,
    ] {
        assert!(xml.contains(expected), "{expected} in {xml}");
    }
    assert!(s.undo());
    assert_eq!(slide(&write_pptx_bytes(&s).unwrap()), before);
    assert!(s.redo());
    assert_eq!(slide(&write_pptx_bytes(&s).unwrap()), xml);
    let mut again = read(&bytes);
    let id = again.slides()[0].elements[0].id;
    again.decorate(0, id, D::Angle(90)).unwrap();
    again.decorate(0, id, D::End(5)).unwrap();
    let saved = slide(&write_pptx_bytes(&again).unwrap());
    assert!(saved.contains("stealth") && saved.contains("arrow") && saved.contains("lgDashDotDot"));
    assert!(saved.contains("accent3") && saved.contains("43210"));
    assert!(saved.contains(r#"ang="5400000""#));
    assert!(!saved.contains("oval"));
}

#[test]
fn custom_dash_and_arrow_dimensions_survive_fill_changes() {
    use shara2e7_core::edit::{Brush, Decoration as D, Ink};
    let line = r#"<a:ln w="19050"><a:solidFill><a:schemeClr val="accent4"/></a:solidFill><a:custDash><a:ds d="200000" sp="150000"/></a:custDash><a:headEnd type="triangle" w="lg" len="sm"/></a:ln>"#;
    let parts = file(shape(4, [12, 30, 200, 100], line, ""));
    let mut s = read(&zip_up(&parts));
    let id = s.slides()[0].elements[0].id;
    s.decorate(
        0,
        id,
        D::Fill(Brush::Pattern(
            5,
            Ink::Theme(5, 255),
            Ink::Rgb([10, 20, 30, 0]),
        )),
    )
    .unwrap();
    s.decorate(0, id, D::Start(3)).unwrap();
    let bytes = write_pptx_bytes(&s).unwrap();
    let xml = slide(&bytes);
    for part in [
        "diagCross",
        "accent2",
        "accent4",
        "custDash",
        "150000",
        r#"type="diamond" w="lg" len="sm""#,
    ] {
        assert!(xml.contains(part), "{xml}");
    }
    let mut again = read(&bytes);
    let id = again.slides()[0].elements[0].id;
    again.decorate(0, id, D::Dash(0)).unwrap();
    let xml = slide(&write_pptx_bytes(&again).unwrap());
    assert!(!xml.contains("custDash"));
    assert!(xml.contains("prstDash") && xml.contains("diagCross"));
}

#[test]
fn picture_fill_embeds_media_and_styles_remove_direct_paint() {
    use shara2e7_core::edit::{Brush, Decoration as D, ImageFormat, Ink};
    let mut s = blank();
    let id = add(&mut s, 0, Box2::new(20., 40., 250., 140.), find("ellipse"));
    let png = samples::png(89);
    s.decorate(
        0,
        id,
        D::Fill(Brush::Picture(
            ImageFormat::Png,
            png.clone().into(),
            128,
            true,
        )),
    )
    .unwrap();
    let bytes = write_pptx_bytes(&s).unwrap();
    let xml = slide(&bytes);
    assert!(xml.contains("blipFill") && xml.contains("alphaModFix") && xml.contains("<a:tile/>"));
    let parts = unzip(&bytes);
    assert!(
        parts
            .values()
            .any(|bytes| bytes.as_slice() == png.as_slice())
    );
    assert!(text(&parts, "ppt/slides/_rels/slide1.xml.rels").contains("/image"));
    let mut again = read(&bytes);
    let id = again.slides()[0].elements[0].id;
    again.decorate(0, id, D::PictureOpacity(0)).unwrap();
    again.decorate(0, id, D::Dash(2)).unwrap();
    let bytes = write_pptx_bytes(&again).unwrap();
    assert!(slide(&bytes).contains("blipFill"));
    assert!(slide(&bytes).contains(r#"alphaModFix amt="0""#));
    again
        .decorate(0, id, D::Style(2, Ink::Theme(8, 255)))
        .unwrap();
    let xml = slide(&write_pptx_bytes(&again).unwrap());
    assert!(
        xml.contains(r#"fillRef idx="2""#)
            && xml.contains(r#"lnRef idx="2""#)
            && xml.contains("accent5")
    );
    assert!(!xml.contains("blipFill"));
}

#[test]
fn invalid_appearance_does_not_change_history() {
    use shara2e7_core::edit::{Brush, Decoration as D, ImageFormat, Ink};
    let mut s = blank();
    let id = add(&mut s, 0, Box2::new(10., 20., 120., 60.), find("rect"));
    let revision = s.revision();
    for change in [
        D::Start(6),
        D::Dash(11),
        D::Width(f32::NAN),
        D::Fill(Brush::Linear(0, vec![])),
        D::Style(0, Ink::Theme(4, 255)),
        D::Fill(Brush::Solid(Some(Ink::Theme(10, 255)))),
        D::Fill(Brush::Picture(
            ImageFormat::Png,
            vec![1, 2, 3].into(),
            255,
            false,
        )),
    ] {
        assert!(s.decorate(0, id, change).is_err());
    }
    assert_eq!(revision, s.revision());
}

#[test]
fn editable_effects_preserve_depth_and_wordart_on_both_import_paths() {
    use shara2e7_core::edit::Decoration::Effect;
    let depth = r#"<a:scene3d><a:camera prst="orthographicFront"/><a:lightRig rig="threePt" dir="t"/></a:scene3d><a:sp3d extrusionH="63500"><a:bevelT w="25400" h="25400"/></a:sp3d>"#;
    let shadow = r#"<a:outerShdw blurRad="19050" dist="38100" dir="2700000"><a:srgbClr val="223344"/></a:outerShdw>"#;
    let warp = r#"<a:prstTxWarp prst="textArchDown"><a:avLst/></a:prstTxWarp>"#;
    let ink = r#"<a:ln w="9525"><a:solidFill><a:srgbClr val="FF7700"/></a:solidFill></a:ln>"#;
    let object = shape(
        2,
        [120, 100, 400, 140],
        &format!("{FILL}<a:effectLst>{shadow}</a:effectLst>{depth}"),
        &line("Title").replace(
            r#"lang="en-US"/>"#,
            &format!(r#"lang="en-US">{ink}{FILL}</a:rPr>"#),
        ),
    )
    .replace("<a:bodyPr/>", &format!("<a:bodyPr>{warp}</a:bodyPr>"));
    let mut parts = unzip(&write_pptx_bytes(&blank()).unwrap());
    let xml = text(&parts, SLIDE).replace("</p:spTree>", &format!("{object}</p:spTree>"));
    parts.insert(SLIDE.into(), xml.into_bytes());
    let bytes = zip_up(&parts);
    let deck = open(&bytes).unwrap();
    let apart = DeckSession::import_apart(&deck, |_| panic!("flattened effects"))
        .unwrap()
        .0;
    for mut session in [read(&bytes), apart] {
        let el = &session.slides()[0].elements[0];
        assert!(el.has_3d() && matches!(el.kind, ElementKind::Shape { .. }));
        let id = el.id;
        let before = slide(&write_pptx_bytes(&session).unwrap());
        session
            .together(|s| {
                for change in [Effect(1, 1), Effect(2, 2), Effect(3, 1)] {
                    s.decorate(0, id, change)?;
                }
                Ok(())
            })
            .unwrap();
        let saved = write_pptx_bytes(&session).unwrap();
        let xml = slide(&saved);
        for part in [
            depth,
            shadow,
            warp,
            ink,
            "<a:glow ",
            "<a:reflection ",
            "<a:softEdge ",
        ] {
            assert!(xml.contains(part), "{part} in {xml}");
        }
        assert!(xml.find("<a:glow ").unwrap() < xml.find(shadow).unwrap());
        assert!(session.undo());
        assert_eq!(slide(&write_pptx_bytes(&session).unwrap()), before);
        assert!(session.redo());
        assert_eq!(slide(&write_pptx_bytes(&session).unwrap()), xml);
        let mut reopened = read(&saved);
        let id = reopened.slides()[0].elements[0].id;
        reopened.decorate(0, id, Effect(0, 0)).unwrap();
        let changed = slide(&write_pptx_bytes(&reopened).unwrap());
        assert!(!changed.contains(shadow));
        assert!(changed.contains(depth) && changed.contains("<a:glow "));
    }
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn rtl_wordart_bends_the_joined_outline_after_shaping() {
    check_wordart_outlines("سلام");
}

#[cfg(not(feature = "bundled-fonts"))]
#[test]
fn rtl_wordart_with_the_runtime_test_font() {
    // test-ink.ttf has an outline only for U+0049.
    check_wordart_outlines("III");
}

fn check_wordart_outlines(title: &str) {
    use shara2e7_core::{Fill, edit::Decoration::Effect};
    let mut s = blank();
    let id = s
        .add_element(
            0,
            Box2::new(80., 90., 450., 160.),
            ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: vec![TextParagraph::plain(title, 52., true)],
            },
        )
        .unwrap();
    let glyphs = |s: &DeckSession| {
        let page = s.to_deck().unwrap().slide(0).unwrap();
        assert!(!page.truncated);
        let run = page
            .runs
            .iter()
            .find(|r| r.line.text.contains(title))
            .expect("the registered font should draw the RTL title");
        run.line
            .glyphs
            .iter()
            .map(|g| (g.id, g.byte))
            .collect::<Vec<_>>()
    };
    let before = glyphs(&s);
    assert!(!before.is_empty());
    for (i, kind) in ["textArchUp", "textArchDown", "textWave1"]
        .iter()
        .enumerate()
    {
        s.decorate(0, id, Effect(5, i + 1)).unwrap();
        s.decorate(0, id, Effect(4, 1 + i % 2)).unwrap();
        s.decorate(0, id, Effect(0, 1)).unwrap();
        let bytes = write_pptx_bytes(&s).unwrap();
        let xml = slide(&bytes);
        assert!(xml.contains(*kind) && xml.contains(if i == 1 { "FFCA45" } else { "38BDF8" }));
        let page = open(&bytes).unwrap().slide(0).unwrap();
        assert!(page.page.items.iter().any(|item| {
            let Item::Shape(sh) = item else { return false };
            let Some(Fill::Image { rgba, .. }) = &sh.fill else {
                return false;
            };
            rgba.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0)
        }));
        assert!(page.page.items.iter().any(|item|matches!(item,Item::Shape(sh) if sh.stroke.is_some() && matches!(&sh.fill,Some(Fill::Solid(_))))));
        let reopened = read(&bytes);
        assert!(
            reopened.slides()[0].elements[0]
                .read_only_content()
                .next()
                .is_none()
        );
        assert_eq!(glyphs(&reopened), before);
    }
}

#[test]
fn edited_beziers_survive_both_writers_and_history() {
    let geometry = r#"<a:custGeom><a:pathLst><a:path w="100" h="100"><a:moveTo><a:pt x="0" y="10"/></a:moveTo><a:quadBezTo><a:pt x="10" y="80"/><a:pt x="40" y="50"/></a:quadBezTo><a:cubicBezTo><a:pt x="50" y="0"/><a:pt x="80" y="100"/><a:pt x="100" y="80"/></a:cubicBezTo><a:lnTo><a:pt x="100" y="100"/></a:lnTo><a:close/></a:path></a:pathLst></a:custGeom>"#;
    let mut s = read(&zip_up(&file(shape(
        2,
        [100, 100, 200, 100],
        &format!("{geometry}{FILL}"),
        "",
    ))));
    let el = &s.slides()[0].elements[0];
    let id = el.id;
    let mut path = el.points().unwrap();
    assert_eq!(path.anchors().count(), 4);
    assert!(path.edit(1, "insert", [0.; 2]));
    assert!(path.edit(2, "move", [185., 145.]));
    assert!(path.edit(0, "close", [0.; 2]));
    s.set_points(0, id, path.clone()).unwrap();
    let bytes = write_pptx_bytes(&s).unwrap();
    let xml = slide(&bytes);
    assert!(xml.contains("quadBezTo") && xml.contains("cubicBezTo") && !xml.contains("<a:close"));
    let reopened = read(&bytes);
    let points = reopened.slides()[0].elements[0].points().unwrap();
    assert_eq!(points.anchors().count(), 5);
    assert!((points.anchors().nth(2).unwrap()[0] - 185.).abs() < 0.01);
    assert!(s.undo());
    assert_eq!(
        s.slides()[0].elements[0]
            .points()
            .unwrap()
            .anchors()
            .count(),
        4
    );
    assert!(s.redo());
    let mut fresh = blank();
    fresh.draw_path(0, path, true).unwrap();
    for bytes in [
        write_pptx_bytes(&fresh).unwrap(),
        shara2e7_core::write::write_odp_bytes(&fresh, None).unwrap(),
    ] {
        let again = read(&bytes);
        assert_eq!(
            again.slides()[0].elements[0]
                .points()
                .unwrap()
                .anchors()
                .count(),
            5
        );
    }
}

#[test]
fn presets_convert_and_edit_without_changing_the_original_until_committed() {
    let mut s = blank();
    let id = add(&mut s, 0, Box2::new(50., 70., 100., 80.), find("rect"));
    let mut p = s.slides()[0].elements[0].points().unwrap();
    for action in ["smooth", "corner", "straight", "insert", "delete"] {
        assert!(p.edit(1, action, [0.; 2]));
    }
    assert!(!p.edit(999, "move", [1., 2.]));
    s.set_points(0, id, p).unwrap();
    assert!(matches!(kind(&s, 0, 0), ShapeKind::Custom(_)));
    assert!(s.undo());
    assert!(kind(&s, 0, 0).ready().is_some());
    assert!(s.redo());
    assert!(slide(&write_pptx_bytes(&s).unwrap()).contains("custGeom"));
}

#[test]
fn boolean_operations_are_atomic_and_leave_editable_contours() {
    use shara2e7_core::edit::paths::Merge::*;
    for (op, count, width) in [
        (Union, 1, 150.),
        (Intersect, 1, 50.),
        (Subtract, 1, 50.),
        (Xor, 1, 150.),
        (Fragment, 3, 50.),
    ] {
        let mut s = blank();
        let ids = [10., 60.].map(|x| add(&mut s, 0, Box2::new(x, 10., 100., 100.), find("rect")));
        let output = s.merge_paths(0, &ids, op).unwrap();
        assert_eq!(output.len(), count);
        for el in &s.slides()[0].elements {
            assert!((el.bounds.w - width).abs() < 0.01);
            assert!(el.points().is_ok());
        }
        let reopened = read(&write_pptx_bytes(&s).unwrap());
        assert_eq!(reopened.slides()[0].elements.len(), count);
        assert!(s.undo());
        assert!(ids.iter().all(|&id| s.slides()[0].element(id).is_some()));
        assert!(s.redo());
        assert_eq!(s.slides()[0].elements.len(), count);
    }
    let mut s = blank();
    let ids = [10., 200.].map(|x| add(&mut s, 0, Box2::new(x, 10., 50., 50.), find("ellipse")));
    let before = s.revision();
    assert!(s.merge_paths(0, &ids, Intersect).is_err());
    assert_eq!(s.revision(), before);
}
