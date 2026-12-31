// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! Joining and cutting shapes with round sides, and whole groups of them. The sides
//! stay curves, and the new shapes look like the first one that was chosen.
use samples::{Page, deck, shape, text, unzip, zip_up};
use shara2e7_core::{
    Box2,
    edit::{
        DeckSession, ElementKind, Ready, ShapeKind, SlideAspect, SlideElement,
        paths::Merge::{self, *},
    },
    open,
    write::{write_odp_bytes, write_pptx_bytes},
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const BLUE: [u8; 4] = [51, 102, 170, 255];
const RED: [u8; 4] = [170, 40, 30, 255];

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn add(s: &mut DeckSession, name: &str, at: [f32; 4], fill: [u8; 4]) -> u64 {
    let [x, y, w, h] = at;
    let kind = ElementKind::Shape {
        shape: ShapeKind::Ready(Ready::find(name).unwrap()),
        fill: Some(fill),
        stroke: Some(([20, 30, 40, 255], 2.)),
        paragraphs: vec![],
    };
    s.add_element(0, Box2::new(x, y, w, h), kind).unwrap()
}

fn read(bytes: &[u8]) -> DeckSession {
    let deck = open(bytes).unwrap();
    DeckSession::import(&deck, |_| panic!("a slide became a picture"))
        .unwrap()
        .0
}

fn slide_xml(s: &DeckSession) -> String {
    text(
        &unzip(&write_pptx_bytes(s).unwrap()),
        "ppt/slides/slide1.xml",
    )
}

fn close(b: Box2, want: [f32; 4]) {
    for (got, want) in [b.x, b.y, b.w, b.h].into_iter().zip(want) {
        assert!((got - want).abs() < 0.1, "{b:?}, not {want}");
    }
}

fn fill_of(el: &SlideElement) -> Option<[u8; 4]> {
    match &el.kind {
        ElementKind::Shape { fill, .. } => *fill,
        other => panic!("no shape: {other:?}"),
    }
}

/// Two circles of 100 pixels whose centres are 50 apart.
fn circles(s: &mut DeckSession) -> [u64; 2] {
    [
        add(s, "ellipse", [100., 100., 100., 100.], BLUE),
        add(s, "ellipse", [150., 100., 100., 100.], RED),
    ]
}

#[test]
fn round_sides_stay_curves_in_every_operation() {
    // Both circles cross 43.3 above and below their centres.
    let lens = [150., 106.7, 50., 86.6];
    let both = [100., 100., 150., 100.];
    let cases: [(Merge, &[[f32; 4]]); 5] = [
        (Union, &[both]),
        (Xor, &[both]),
        (Intersect, &[lens]),
        (Subtract, &[[100., 100., 75., 100.]]),
        (
            Fragment,
            &[[100., 100., 75., 100.], lens, [175., 100., 75., 100.]],
        ),
    ];
    for (op, want) in cases {
        let mut s = blank();
        let ids = circles(&mut s);
        let made = s.merge_paths(0, &ids, op).unwrap();
        assert_eq!(made.len(), want.len(), "{op:?}");
        let mut got: Vec<_> = made
            .iter()
            .map(|id| s.slides()[0].element(*id).unwrap().bounds)
            .collect();
        got.sort_by(|a, b| a.x.total_cmp(&b.x));
        for (got, want) in got.iter().zip(want) {
            close(*got, *want);
        }
        // Each circle has a few arcs, and a crossing splits an arc in two.
        let xml = slide_xml(&s);
        let curves = xml.matches("BezTo>").count() / 2;
        assert!((2..=32).contains(&curves), "{op:?}: {curves}");
        let lines = xml.matches("<a:lnTo>").count();
        assert!(lines <= 2, "{op:?}: {lines} straight sides");

        for bytes in [
            write_pptx_bytes(&s).unwrap(),
            write_odp_bytes(&s, None).unwrap(),
        ] {
            let again = read(&bytes);
            assert_eq!(again.slides()[0].elements.len(), want.len(), "{op:?}");
            for el in &again.slides()[0].elements {
                assert!(el.points().unwrap().anchors().count() <= 24, "{op:?}");
            }
        }
    }
}

#[test]
fn a_quadratic_side_stays_one_and_its_handle_does_not_count_as_size() {
    // The arch reaches the top of its box; its handle is twice as high.
    let arch = r#"<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="0" t="0" r="r" b="b"/><a:pathLst><a:path w="100" h="100"><a:moveTo><a:pt x="0" y="100"/></a:moveTo><a:quadBezTo><a:pt x="50" y="-100"/><a:pt x="100" y="100"/></a:quadBezTo><a:close/></a:path></a:pathLst></a:custGeom>"#;
    let fill = r#"<a:solidFill><a:srgbClr val="3366AA"/></a:solidFill>"#;
    let page = Page {
        name: "arch",
        objects: shape(2, [100, 100, 100, 100], &format!("{arch}{fill}"), "")
            + &shape(3, [100, 200, 100, 50], fill, ""),
        ..Default::default()
    };
    let file = zip_up(&deck(&write_pptx_bytes(&blank()).unwrap(), &[page]));
    let mut s = read(&file);
    let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
    let made = s.merge_paths(0, &ids, Union).unwrap();
    assert_eq!(made.len(), 1);
    close(
        s.slides()[0].element(made[0]).unwrap().bounds,
        [100., 100., 100., 150.],
    );
    let xml = slide_xml(&s);
    assert_eq!(xml.matches("<a:quadBezTo>").count(), 1, "{xml}");
}

#[test]
fn the_first_chosen_shape_gives_its_look() {
    let mut s = blank();
    let [blue, red] = circles(&mut s);
    // The one behind is not the one that was chosen first.
    let made = s.merge_paths(0, &[red, blue], Subtract).unwrap();
    let el = s.slides()[0].element(made[0]).unwrap();
    assert_eq!(fill_of(el), Some(RED));
    close(el.bounds, [175., 100., 75., 100.]);
    assert!(s.undo());
    assert!(s.slides()[0].element(blue).is_some());
    assert!(s.redo());
    assert_eq!(s.slides()[0].elements.len(), 1);
}

#[test]
fn outline_and_effects_of_the_first_shape_stay() {
    let look = r#"<a:solidFill><a:srgbClr val="3366AA"/></a:solidFill><a:ln w="38100"><a:solidFill><a:srgbClr val="102030"/></a:solidFill><a:prstDash val="dash"/></a:ln><a:effectLst><a:outerShdw blurRad="50800" dist="38100" dir="2700000"><a:srgbClr val="000000"/></a:outerShdw></a:effectLst>"#;
    let plain = r#"<a:solidFill><a:srgbClr val="AA3322"/></a:solidFill>"#;
    let page = Page {
        name: "looks",
        objects: shape(2, [100, 100, 100, 100], look, "")
            + &shape(3, [150, 100, 100, 100], plain, ""),
        ..Default::default()
    };
    let file = zip_up(&deck(&write_pptx_bytes(&blank()).unwrap(), &[page]));
    let mut s = read(&file);
    let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
    s.merge_paths(0, &ids, Union).unwrap();
    let xml = slide_xml(&s);
    assert!(xml.contains("3366AA") && !xml.contains("AA3322"), "{xml}");
    assert!(xml.contains(r#"<a:prstDash val="dash"/>"#), "{xml}");
    assert!(xml.contains("<a:outerShdw"), "{xml}");
}

#[test]
fn a_group_is_one_operand() {
    let mut s = blank();
    let plate = add(&mut s, "rect", [100., 100., 300., 100.], BLUE);
    let holes = [
        add(&mut s, "ellipse", [120., 120., 60., 60.], RED),
        add(&mut s, "ellipse", [320., 120., 60., 60.], RED),
    ];
    s.group_elements(0, &holes).unwrap();
    // One of the group stands for all of it, as when it is clicked.
    let made = s
        .merge_paths(0, &[plate, holes[0], holes[1]], Subtract)
        .unwrap();
    assert_eq!(made.len(), 1);
    let el = s.slides()[0].element(made[0]).unwrap();
    close(el.bounds, [100., 100., 300., 100.]);
    assert_eq!(fill_of(el), Some(BLUE));
    let xml = slide_xml(&s);
    assert_eq!(xml.matches("<a:moveTo>").count(), 3, "two holes: {xml}");

    // All of a group has to be covered for an area both have.
    assert!(s.undo());
    let both = s
        .merge_paths(0, &[plate, holes[0], holes[1]], Intersect)
        .unwrap();
    close(
        s.slides()[0].element(both[0]).unwrap().bounds,
        [120., 120., 260., 60.],
    );
}

#[test]
fn a_group_alone_gives_its_parts_and_nested_ones_count_whole() {
    let mut s = blank();
    let [a, b] = circles(&mut s);
    s.group_elements(0, &[a, b]).unwrap();
    let made = s.merge_paths(0, &[a, b], Union).unwrap();
    assert_eq!(made.len(), 1);
    close(
        s.slides()[0].element(made[0]).unwrap().bounds,
        [100., 100., 150., 100.],
    );
    assert_eq!(s.slides()[0].elements.len(), 1);

    let mut s = blank();
    let [a, b] = circles(&mut s);
    s.group_elements(0, &[a, b]).unwrap();
    let c = add(&mut s, "rect", [100., 100., 300., 50.], RED);
    s.group_elements(0, &[a, b, c]).unwrap();
    let made = s.merge_paths(0, &[a, b, c], Fragment).unwrap();
    // The upper halves together, the lower halves together, and three pieces of the bar:
    // before, between and after the circles.
    assert_eq!(made.len(), 5);
}

#[test]
fn shapes_of_one_group_stay_in_it() {
    let mut s = blank();
    let [a, b] = circles(&mut s);
    let other = add(&mut s, "rect", [400., 100., 50., 50.], BLUE);
    let outside = add(&mut s, "rect", [500., 100., 50., 50.], BLUE);
    s.group_elements(0, &[a, b, other]).unwrap();
    let group = s.slides()[0].element(other).unwrap().groups.clone();
    assert_eq!(group.len(), 1);
    let made = s.merge_paths(0, &[a, b], Union).unwrap();
    let slide = &s.slides()[0];
    assert_eq!(slide.element(made[0]).unwrap().groups, group);
    // Still behind what was in front of the whole group.
    let place = |id: u64| slide.elements.iter().position(|el| el.id == id).unwrap();
    assert!(place(made[0]) < place(outside));
    let xml = slide_xml(&s);
    assert_eq!(xml.matches("<p:grpSp>").count(), 1, "{xml}");
    let again = read(&write_pptx_bytes(&s).unwrap());
    let grouped = again.slides()[0].elements.iter();
    assert_eq!(grouped.filter(|el| !el.groups.is_empty()).count(), 2);
}

#[test]
fn what_has_no_area_changes_nothing() {
    let mut s = blank();
    let apart = [
        add(&mut s, "ellipse", [100., 100., 50., 50.], BLUE),
        add(&mut s, "ellipse", [300., 100., 50., 50.], BLUE),
    ];
    let before = s.revision();
    assert!(s.merge_paths(0, &apart, Intersect).is_err());
    assert!(s.merge_paths(0, &apart[..1], Union).is_err());
    assert!(s.merge_paths(0, &[], Union).is_err());
    assert!(s.merge_paths(0, &[apart[0], 9999], Union).is_err());
    assert_eq!(s.revision(), before);
    assert_eq!(s.slides()[0].elements.len(), 2);
}
