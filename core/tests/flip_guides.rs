// SPDX-License-Identifier: MPL-2.0
//! Mirrored objects, objects of one size, and the guides of a presentation,
//! before and after a save.
use shara2e7_core::{
    Box2,
    edit::{
        Crop, DeckSession, ElementKind, Picture, ShapeKind, SlideAspect, TableCell, TableRow,
        TextParagraph,
    },
    open,
    write::write_pptx_bytes,
};
use std::io::{Cursor, Read};

#[cfg(not(feature = "bundled-fonts"))]
mod common;

/// With `PPTX_OUT` set, CI checks the file with the Open XML SDK.
fn publish(name: &str, bytes: &[u8]) {
    if let Some(dir) = std::env::var_os("PPTX_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(name), bytes).unwrap();
    }
}

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn shape(s: &mut DeckSession, kind: ShapeKind, b: [f32; 4]) -> u64 {
    let kind = ElementKind::Shape {
        shape: kind,
        fill: Some([200, 30, 40, 255]),
        stroke: None,
        paragraphs: vec![TextParagraph::plain("سهم", 20., true)],
    };
    s.add_element(0, Box2::new(b[0], b[1], b[2], b[3]), kind)
        .unwrap()
}

fn photo(s: &mut DeckSession) -> u64 {
    let img = image::RgbImage::from_fn(80, 40, |x, y| image::Rgb([(x * 3) as u8, y as u8, 90]));
    let mut out = Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    s.insert_picture(0, Picture::read(&out.into_inner()).unwrap())
        .unwrap()
}

fn save(s: &DeckSession, name: &str) -> Vec<u8> {
    let bytes = write_pptx_bytes(s).unwrap();
    publish(name, &bytes);
    bytes
}

fn read(bytes: &[u8]) -> DeckSession {
    let deck = open(bytes).unwrap();
    let (session, flat) = DeckSession::import(&deck, |_| panic!("not editable")).unwrap();
    assert!(!flat);
    session
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(name).ok()?.read_to_string(&mut out).unwrap();
    Some(out)
}

/// Left, top, width, height, angle, and how it is mirrored.
type Place = ([f32; 5], [bool; 2]);

fn place(s: &DeckSession, id: u64) -> Place {
    let el = s.slides()[0].element(id).unwrap();
    let b = el.bounds;
    (
        [b.x, b.y, b.w, b.h, el.rotation_deg],
        [el.flip.across, el.flip.down],
    )
}

fn places(s: &DeckSession) -> Vec<Place> {
    let elements = s.slides()[0].elements.iter();
    elements.map(|el| place(s, el.id)).collect()
}

fn same(a: &[Place], b: &[Place]) {
    assert_eq!(a.len(), b.len());
    for ((a, af), (b, bf)) in a.iter().zip(b) {
        assert_eq!(af, bf);
        assert!(
            a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01),
            "{a:?} {b:?}"
        );
    }
}

#[test]
fn each_object_is_mirrored_about_its_own_middle() {
    let mut s = blank();
    let a = shape(&mut s, ShapeKind::Arrow, [100., 100., 200., 80.]);
    let b = shape(&mut s, ShapeKind::Arrow, [500., 100., 100., 80.]);
    s.rotate_element(0, b, 30.).unwrap();
    let before = places(&s);
    s.flip_elements(0, &[a, b], true).unwrap();
    assert_eq!(
        place(&s, a),
        ([100., 100., 200., 80., 0.], [true, false]),
        "it stays where it is"
    );
    // What went up to the right now goes up to the left.
    assert_eq!(place(&s, b), ([500., 100., 100., 80., 330.], [true, false]));
    let saved = save(&s, "mirrored.pptx");
    let slide = part(&saved, "ppt/slides/slide1.xml").unwrap();
    assert_eq!(slide.matches(r#"flipH="1""#).count(), 2);
    assert!(!slide.contains("flipV"));
    let mut again = read(&saved);
    same(&places(&again), &places(&s));

    // The other way round in the opened file, and both undone.
    let id = again.slides()[0].elements[0].id;
    again.flip_elements(0, &[id], false).unwrap();
    assert_eq!(place(&again, id).1, [true, true]);
    again.flip_elements(0, &[id], true).unwrap();
    let slide = part(
        &save(&again, "mirrored-again.pptx"),
        "ppt/slides/slide1.xml",
    )
    .unwrap();
    assert_eq!(slide.matches(r#"flipH="1""#).count(), 1);
    assert_eq!(slide.matches(r#"flipV="1""#).count(), 1);
    assert!(s.undo());
    assert_eq!(places(&s), before);
}

#[test]
fn a_group_is_mirrored_as_one_object() {
    let mut s = blank();
    let a = shape(&mut s, ShapeKind::Arrow, [100., 100., 100., 60.]);
    let b = shape(&mut s, ShapeKind::TextBox, [300., 200., 200., 60.]);
    s.group_elements(0, &[a, b]).unwrap();
    s.flip_elements(0, &[a, b], true).unwrap();
    assert_eq!(place(&s, a), ([400., 100., 100., 60., 0.], [true, false]));
    assert_eq!(place(&s, b), ([100., 200., 200., 60., 0.], [true, false]));
    s.flip_elements(0, &[a, b], false).unwrap();
    assert_eq!(place(&s, a), ([400., 200., 100., 60., 0.], [true, true]));
    assert_eq!(place(&s, b), ([100., 100., 200., 60., 0.], [true, true]));
    let saved = save(&s, "mirrored-group.pptx");
    same(&places(&read(&saved)), &places(&s));
}

#[test]
fn tables_are_not_mirrored() {
    let mut s = blank();
    let rows = vec![TableRow {
        origin: Default::default(),
        height: 40.,
        cells: vec![TableCell::text("1", false); 2],
    }];
    let kind = ElementKind::Table {
        style: Default::default(),
        rtl: false,
        col_widths: vec![100.; 2],
        rows,
    };
    let table = s
        .add_element(0, Box2::new(300., 100., 200., 40.), kind)
        .unwrap();
    assert!(!s.slides()[0].can_flip(&[table]));
    assert!(s.flip_elements(0, &[table], true).is_err());
}

#[test]
fn a_mirrored_picture_is_cut_where_people_see_it() {
    let mut s = blank();
    let id = photo(&mut s);
    s.resize_element(0, id, Box2::new(100., 100., 400., 200.))
        .unwrap();
    s.flip_elements(0, &[id], true).unwrap();
    // A quarter off the left side that is seen: the right one of the file.
    s.crop_picture(0, id, Box2::new(200., 100., 300., 200.))
        .unwrap();
    let crop = |s: &DeckSession| {
        let slide = &s.slides()[0];
        let ElementKind::Image { crop, .. } = slide.elements[0].kind else {
            panic!("no picture")
        };
        crop
    };
    let quarter = Crop {
        right: 0.25,
        ..Default::default()
    };
    assert_eq!(crop(&s), quarter);
    assert_eq!(place(&s, id).0, [200., 100., 300., 200., 0.]);
    // The picture follows the pointer behind its frame.
    s.pan_picture(0, id, 40., 0.).unwrap();
    let now = crop(&s);
    assert!((now.right - 0.15).abs() < 1e-4 && (now.left - 0.1).abs() < 1e-4);
    let again = read(&save(&s, "mirrored-picture.pptx"));
    same(&places(&again), &places(&s));
    assert!((crop(&again).right - 0.15).abs() < 1e-4);
    // All of it again, in the same place.
    s.set_picture_crop(0, id, Crop::default()).unwrap();
    let whole = place(&s, id).0;
    assert!((whole[0] - 140.).abs() < 0.01 && (whole[2] - 400.).abs() < 0.01);
}

#[test]
fn objects_get_the_size_of_the_first_one() {
    let mut s = blank();
    let a = shape(&mut s, ShapeKind::Rect, [100., 100., 200., 80.]);
    let b = shape(&mut s, ShapeKind::Rect, [400., 100., 50., 60.]);
    let c = photo(&mut s);
    s.resize_element(0, c, Box2::new(600., 100., 100., 50.))
        .unwrap();
    let all = [a, b, c];
    s.match_sizes(0, &all, a, (true, false)).unwrap();
    assert_eq!(place(&s, a).0, [100., 100., 200., 80., 0.]);
    assert_eq!(place(&s, b).0, [400., 100., 200., 60., 0.]);
    // The picture keeps its proportions.
    assert_eq!(place(&s, c).0, [600., 100., 200., 100., 0.]);
    assert!(s.undo(), "in one step");
    assert_eq!(place(&s, b).0, [400., 100., 50., 60., 0.]);
    s.match_sizes(0, &all, b, (false, true)).unwrap();
    assert_eq!(place(&s, a).0, [100., 100., 200., 60., 0.]);
    s.match_sizes(0, &[a, b], b, (true, true)).unwrap();
    assert_eq!(place(&s, a).0, [100., 100., 50., 60., 0.]);
    assert!(s.match_sizes(0, &[a], a, (true, true)).is_err());
    let fits = |s: &DeckSession, ids: &[u64], sides| s.slides()[0].can_match(ids, a, sides);
    assert!(!fits(&s, &[a, b], (true, true)), "they are the same now");
    // A level line has no height to give or to get.
    let line = shape(&mut s, ShapeKind::Line, [100., 400., 300., 0.3]);
    assert!(!fits(&s, &[a, line], (false, true)));
    assert!(fits(&s, &[a, line], (true, false)));
}

#[test]
fn one_on_its_side_gets_the_width_that_is_seen() {
    let mut s = blank();
    let a = shape(&mut s, ShapeKind::Rect, [100., 100., 200., 80.]);
    let b = shape(&mut s, ShapeKind::Rect, [400., 200., 60., 100.]);
    s.rotate_element(0, b, 90.).unwrap();
    let from = s.slides()[0].frame(&[b]).unwrap();
    s.match_sizes(0, &[a, b], a, (true, false)).unwrap();
    let to = s.slides()[0].frame(&[b]).unwrap();
    for (now, want) in [(to.w, 200.), (to.h, from.h), (to.x, from.x), (to.y, from.y)] {
        assert!((now - want).abs() < 0.01, "{now} {want}");
    }
}

#[test]
fn guides_are_saved_where_powerpoint_keeps_them() {
    let mut s = blank();
    shape(&mut s, ShapeKind::Rect, [100., 100., 200., 80.]);
    assert!(s.guides().is_empty() && !s.guides_shown());
    assert_eq!(s.add_guide(true, 480.).unwrap(), 0);
    assert_eq!(s.add_guide(false, 99.5).unwrap(), 1);
    assert!(s.add_guide(true, 961.).is_err() && s.add_guide(false, 541.).is_err());
    s.show_guides(true);
    let saved = save(&s, "guides.pptx");
    let xml = part(&saved, "ppt/presentation.xml").unwrap();
    assert!(xml.contains("{EFAFB233-063F-42B5-8137-9DF3F51BA10A}"));
    // In eighths of a point.
    assert!(xml.contains(r#"pos="2880""#) && xml.contains(r#"orient="horz" pos="597""#));
    assert!(
        part(&saved, "ppt/viewProps.xml")
            .unwrap()
            .contains(r#"showGuides="1""#)
    );

    let mut again = read(&saved);
    let seen = |s: &DeckSession| -> Vec<_> {
        s.guides()
            .iter()
            .map(|guide| (guide.upright, guide.at))
            .collect()
    };
    assert_eq!(seen(&again), [(true, 480.), (false, 99.5)]);
    assert!(again.guides_shown() && !again.is_dirty());
    // One moved, one deleted by a move off the slide, and one more.
    again.move_guide(0, 500.).unwrap();
    again.move_guide(1, -3.).unwrap();
    again.add_guide(false, 270.).unwrap();
    again.show_guides(false);
    let saved = save(&again, "guides-again.pptx");
    let last = read(&saved);
    assert_eq!(seen(&last), [(true, 500.), (false, 270.)]);
    assert!(!last.guides_shown());
    assert!(
        !part(&saved, "ppt/viewProps.xml")
            .unwrap()
            .contains("showGuides")
    );
}

#[test]
fn two_guides_can_be_one_step() {
    let mut s = blank();
    s.mark_clean();
    s.together(|s| {
        s.add_guide(true, 480.)?;
        s.add_guide(false, 270.)
    })
    .unwrap();
    assert!(s.is_dirty());
    assert!(s.undo());
    assert!(s.guides().is_empty() && !s.is_dirty());
    assert!(s.redo());
    assert_eq!(s.guides().len(), 2);
    // When the second one fails, the first one doesn't stay either.
    let failed = s.together(|s| {
        s.add_guide(true, 100.)?;
        s.add_guide(true, 5000.)
    });
    assert!(failed.is_err());
    assert_eq!(s.guides().len(), 2);
}

#[test]
fn guides_can_be_undone_and_leave_the_file_alone() {
    let mut s = blank();
    shape(&mut s, ShapeKind::Rect, [100., 100., 200., 80.]);
    s.add_guide(true, 480.).unwrap();
    s.move_guide(0, 300.).unwrap();
    s.undo();
    assert_eq!(s.guides()[0].at, 480.);
    s.redo();
    assert_eq!(s.guides()[0].at, 300.);
    s.delete_guide(0).unwrap();
    s.undo();
    let saved = save(&s, "one-guide.pptx");
    let before = part(&saved, "ppt/presentation.xml").unwrap();
    // Another edit doesn't touch the guides of the file, and a guide that
    // went and came back is the same one.
    let mut again = read(&saved);
    let id = again.slides()[0].elements[0].id;
    again.move_element(0, id, 5., 0.).unwrap();
    again.delete_guide(0).unwrap();
    again.undo();
    let saved = write_pptx_bytes(&again).unwrap();
    assert_eq!(part(&saved, "ppt/presentation.xml").unwrap(), before);
    assert!(part(&saved, "ppt/viewProps.xml").is_none());
}

#[test]
fn turn_group_and_connector_once_and_keep_picture_pixels() {
    use shara2e7_core::edit::Route;
    let mut s = blank();
    let a = shape(&mut s, ShapeKind::Arrow, [30., 80., 100., 60.]);
    let b = shape(&mut s, ShapeKind::Rect, [370., 190., 80., 80.]);
    let link = s.connect(0, a, b, Route::Straight, false).unwrap();
    let logo = photo(&mut s);
    s.move_elements(0, &[logo], -35., 0.).unwrap();
    s.group_elements(0, &[a, logo]).unwrap();
    s.turn_slides(&[0], false).unwrap();
    s.duplicate_slide(0).unwrap();
    let before = places(&s);
    let second = s.slides()[1].clone();
    assert_eq!(s.turn_slides(&[0, 0], true).unwrap(), 1);
    assert_eq!(second, s.slides()[1]);
    let after = places(&s);
    for ((old, _), (new, _)) in before.iter().zip(&after) {
        assert!((new[0] - (s.width() - old[0] - old[2])).abs() < 0.001);
    }
    assert!(place(&s, a).1[0]);
    assert!(place(&s, link).1[0]);
    assert_eq!(place(&s, logo).1, [false, false]);
    let odp = read(&shara2e7_core::write::write_odp_bytes(&s, None).unwrap());
    assert!(odp.slides()[0].elements.iter().any(|el| matches!(
        el.kind,
        ElementKind::Kept {
            what: shara2e7_core::edit::KeptKind::Connector,
            ..
        }
    ) && el.flip.across));
    assert_eq!(s.turn_slides(&[0], true).unwrap(), 0);
    assert!(s.undo());
    same(&before, &places(&s));
    assert!(s.redo());
    same(&after, &places(&s));
    assert_eq!(s.turn_slides(&[0, 1], false).unwrap(), 1);
    same(&before, &places(&s));
}

#[test]
fn deck_direction_survives_both_formats_and_imported_table_edits() {
    use shara2e7_core::edit::{ListItem, TextAlign};
    let mut s = blank();
    let a = shape(&mut s, ShapeKind::Arrow, [30., 80., 100., 60.]);
    let mut lines = vec![TextParagraph::plain("item", 18., false); 4];
    lines[0].list = ListItem::bullet(18.);
    lines[1].align = TextAlign::Center;
    lines[2].align = TextAlign::Justify;
    lines[3].align = TextAlign::Right;
    s.set_shape_paragraphs(0, a, lines).unwrap();
    s.add_element(
        0,
        Box2::new(140., 100., 200., 40.),
        ElementKind::Table {
            style: Default::default(),
            rtl: false,
            col_widths: vec![80., 120.],
            rows: vec![TableRow {
                origin: Default::default(),
                height: 40.,
                cells: vec![
                    TableCell::text("first", false),
                    TableCell::text("last", false),
                ],
            }],
        },
    )
    .unwrap();
    let mut s = read(&write_pptx_bytes(&s).unwrap());
    s.turn_slides(&[0], true).unwrap();
    let ppt = save(&s, "turn-deck.pptx");
    assert!(
        part(&ppt, "ppt/slides/slide1.xml")
            .unwrap()
            .contains("rtl=\"1\"")
    );
    for bytes in [
        ppt,
        shara2e7_core::write::write_odp_bytes(&s, None).unwrap(),
    ] {
        let mut copy = read(&bytes);
        assert_eq!(copy.turn_slides(&[0], true).unwrap(), 0);
        let els = &copy.slides()[0].elements;
        assert!(els[0].flip.across);
        let ElementKind::Shape { paragraphs, .. } = &els[0].kind else {
            panic!()
        };
        assert!(paragraphs.iter().all(|p| p.rtl));
        assert!(paragraphs[0].list.shows());
        assert_eq!(
            paragraphs.iter().map(|p| p.align).collect::<Vec<_>>(),
            [
                TextAlign::Right,
                TextAlign::Center,
                TextAlign::Justify,
                TextAlign::Left
            ]
        );
        let ElementKind::Table { rtl, rows, .. } = &els[1].kind else {
            panic!()
        };
        assert!(*rtl && rows[0].cells[0].paragraphs[0].rtl);
        copy.turn_slides(&[0], false).unwrap();
        assert!((copy.slides()[0].elements[0].bounds.x - 30.).abs() < 0.1);
    }
}

#[test]
fn turning_custom_paths_preserves_mirrored_anchors_in_both_formats() {
    let mut s = blank();
    let mut path = shara2e7_core::edit::paths::Outline::default();
    let anchors = [[40., 60.], [130., 90.], [70., 150.]];
    for point in anchors {
        assert!(path.add(point));
    }
    s.draw_path(0, path, false).unwrap();
    s.turn_slides(&[0], true).unwrap();
    for bytes in [
        write_pptx_bytes(&s).unwrap(),
        shara2e7_core::write::write_odp_bytes(&s, None).unwrap(),
    ] {
        let mut reopened = read(&bytes);
        for rtl in [true, false] {
            reopened.turn_slides(&[0], rtl).unwrap();
            let outline = reopened.slides()[0].elements[0].points().unwrap();
            assert_eq!(outline.anchors().count(), anchors.len());
            for ([x, y], [u, v]) in anchors.into_iter().zip(outline.anchors()) {
                let expected = if rtl { s.width() - x } else { x };
                assert!((u - expected).abs() < 0.02 && (v - y).abs() < 0.02);
            }
        }
    }
}

#[test]
fn pptx_only_needs_a_direction_extension_when_content_cannot_convey_it() {
    use shara2e7_core::edit::SlideLayoutKind;
    let mut s = blank();
    s.add_slide(None, SlideLayoutKind::Title, true).unwrap();
    let bytes = write_pptx_bytes(&s).unwrap();
    for n in [1, 2] {
        let xml = part(&bytes, &format!("ppt/slides/slide{n}.xml")).unwrap();
        assert!(xml.ends_with("</p:cSld></p:sld>"));
    }
    let mut s = read(&bytes);
    assert_eq!(s.turn_slides(&[1], true).unwrap(), 0);
    photo(&mut s);
    s.turn_slides(&[0], true).unwrap();
    let bytes = write_pptx_bytes(&s).unwrap();
    let xml = part(&bytes, "ppt/slides/slide1.xml").unwrap();
    assert!(xml.contains("layoutDirection"));
    let mut s = read(&bytes);
    assert_eq!(s.turn_slides(&[0], true).unwrap(), 0);
    s.turn_slides(&[0], false).unwrap();
    let bytes = write_pptx_bytes(&s).unwrap();
    assert!(
        part(&bytes, "ppt/slides/slide1.xml")
            .unwrap()
            .ends_with("</p:cSld></p:sld>")
    );
}

#[test]
fn turning_a_slide_mirrors_only_horizontal_push_and_wipe() {
    use shara2e7_core::edit::{Effect, Transition};
    let mut s = blank();
    let target = photo(&mut s);
    let effect = Effect {
        target,
        kind: 1,
        phase: 0,
        start: 0,
        ms: 750,
        ..Default::default()
    };
    s.set_effects(0, vec![effect.clone()]).unwrap();
    for (kind, direction, expected) in [(2, 0, 1), (3, 1, 0), (2, 2, 2), (3, 3, 3), (4, 0, 0)] {
        let transition = Transition {
            kind,
            direction,
            ms: 1000,
        };
        s.set_transition(0, transition, false).unwrap();
        s.turn_slides(&[0], true).unwrap();
        let motion = &s.slides()[0].motion;
        assert_eq!(
            motion.transition,
            Transition {
                direction: expected,
                ..transition
            }
        );
        assert_eq!(motion.effects, std::slice::from_ref(&effect));
        assert_eq!(s.turn_slides(&[0], true).unwrap(), 0);
        if kind == 2 && direction == 0 {
            let bytes = save(&s, "turned-motion.pptx");
            let xml = part(&bytes, "ppt/slides/slide1.xml").unwrap();
            assert!(xml.contains(r#"<p:push dir="r"/>"#));
            assert!(xml.find("<p:timing>").unwrap() < xml.find("layoutDirection").unwrap());
            let mut reopened = read(&bytes);
            assert_eq!(reopened.slides()[0].motion.transition.direction, 1);
            reopened.turn_slides(&[0], false).unwrap();
            let bytes = write_pptx_bytes(&reopened).unwrap();
            assert!(
                part(&bytes, "ppt/slides/slide1.xml")
                    .unwrap()
                    .contains(r#"<p:push dir="l"/>"#)
            );
            assert_eq!(read(&bytes).slides()[0].motion.effects.len(), 1);
        }
        assert!(s.undo());
        assert_eq!(s.slides()[0].motion.transition, transition);
        assert!(s.redo());
        s.turn_slides(&[0], false).unwrap();
        assert_eq!(s.slides()[0].motion.transition, transition);
    }
}

#[test]
fn turning_a_slide_mirrors_motion_paths_and_new_transitions() {
    use shara2e7_core::edit::{Effect, Transition};
    let mut s = blank();
    let id = shape(&mut s, ShapeKind::Rect, [40., 60., 100., 80.]);
    let moves = Effect {
        target: id,
        kind: 5,
        phase: 1,
        ms: 400,
        path: Effect::PATHS[0].into(),
        ..Default::default()
    };
    s.set_effects(0, vec![moves]).unwrap();
    let prism = Transition {
        kind: 8,
        direction: 0,
        ms: 400,
    };
    s.set_transition(0, prism, false).unwrap();
    s.turn_slides(&[0], true).unwrap();
    let state = |s: &DeckSession| {
        let motion = &s.slides()[0].motion;
        let path = motion.effects[0].path.clone();
        (path, motion.transition.direction)
    };
    // An opened file keeps its own timing tree, with the paths mirrored.
    let mut s = read(&save(&s, "turned-motion.pptx"));
    let before = state(&s);
    assert_eq!(s.turn_slides(&[0], false).unwrap(), 1);
    let turned = state(&s);
    let paths = [&before.0, &turned.0];
    assert!(paths.contains(&&Effect::PATHS[0].to_owned()));
    assert!(paths.contains(&&"M 0 0 L -0.25 0 E".to_owned()));
    assert_ne!(before.1, turned.1);
    let mut s = read(&save(&s, "turned-motion-again.pptx"));
    assert_eq!(state(&s), turned);
    s.turn_slides(&[0], true).unwrap();
    assert_eq!(state(&s), before);
}
