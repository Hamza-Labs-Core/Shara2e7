// SPDX-License-Identifier: MPL-2.0
//! Several objects at once: groups, order, alignment, copies, and all of it
//! after a save.
use shara2e7_core::{
    Box2,
    edit::{
        Align, Arrived, DeckSession, Design, ElementKind, Picture, ShapeKind, SlideAspect,
        SlideLayoutKind, Stack, TableCell, TableRow, TextFont, TextParagraph,
    },
    open,
    write::write_pptx_bytes,
};
use std::io::Cursor;

#[cfg(not(feature = "bundled-fonts"))]
mod common;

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

fn shape(s: &mut DeckSession, slide: usize, x: f32, y: f32, w: f32, h: f32) -> u64 {
    s.add_element(
        slide,
        Box2::new(x, y, w, h),
        ElementKind::Shape {
            shape: ShapeKind::Rect,
            fill: Some([200, 30, 40, 255]),
            stroke: Some(([10, 20, 30, 255], 2.)),
            paragraphs: vec![TextParagraph::plain("مرحبا", 20., true)],
        },
    )
    .unwrap()
}

fn photo(seed: u8) -> Picture {
    let img = image::RgbImage::from_fn(64, 48, |x, y| {
        image::Rgb([seed, (x * 3) as u8, (y * 5) as u8])
    });
    let mut out = Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    Picture::read(&out.into_inner()).unwrap()
}

fn order(s: &DeckSession) -> Vec<u64> {
    s.slides()[0].elements.iter().map(|el| el.id).collect()
}

fn at(s: &DeckSession, id: u64) -> Box2 {
    s.slides()[0].element(id).unwrap().bounds
}

fn reopen(s: &DeckSession, name: &str) -> DeckSession {
    let bytes = write_pptx_bytes(s).unwrap();
    publish(name, &bytes);
    let (again, flat) =
        DeckSession::import(&open(&bytes).unwrap(), |_| panic!("not editable")).unwrap();
    assert!(!flat);
    // Its own files hold nothing that a save leaves out.
    assert_eq!(again.losses(), []);
    again
}

#[test]
fn groups_nest_move_together_and_come_apart() {
    let mut s = blank();
    let [a, b, c, d] = [0., 100., 200., 300.].map(|x| shape(&mut s, 0, x, 50., 80., 40.));
    s.group_elements(0, &[a, c]).unwrap();
    // The group is where its front object was.
    assert_eq!(order(&s), [b, a, c, d]);
    let slide = &s.slides()[0];
    assert_eq!(slide.unit(a, &[]), [a, c]);
    assert_eq!(slide.unit(b, &[]), [b]);
    assert_eq!(slide.inside(c, &[a, c]), [c]);
    // With one object of the group chosen, a click stays inside of it.
    assert_eq!(slide.unit(a, &[c]), [a]);
    assert_eq!(slide.unit(d, &[c]), [d]);
    s.group_elements(0, &[a, c, d]).unwrap();
    let slide = &s.slides()[0];
    assert_eq!(slide.unit(a, &[]), [a, c, d]);
    assert_eq!(slide.inside(a, &[a, c, d]), [a, c]);
    assert_eq!(slide.elements[1].groups.len(), 2);
    assert!(s.group_elements(0, &[a, c, d]).is_err());

    let again = reopen(&s, "groups.pptx");
    let depth: Vec<_> = again.slides()[0]
        .elements
        .iter()
        .map(|el| el.groups.len())
        .collect();
    assert_eq!(depth, [0, 2, 2, 1]);

    s.ungroup_elements(0, &[a, c, d]).unwrap();
    assert_eq!(s.slides()[0].unit(a, &[]), [a, c]);
    assert_eq!(s.slides()[0].unit(d, &[]), [d]);
    // A group with one object left in it is no group.
    s.delete_elements(0, &[c]).unwrap();
    assert!(!s.slides()[0].grouped(&[a]));
    s.undo();
    assert!(s.slides()[0].grouped(&[a, c]));
}

#[test]
fn order_treats_a_group_as_one_object() {
    let mut s = blank();
    let [a, b, c, d] = [0., 100., 200., 300.].map(|x| shape(&mut s, 0, x, 50., 80., 40.));
    s.group_elements(0, &[b, c]).unwrap();
    s.stack_elements(0, &[a], Stack::Forward).unwrap();
    assert_eq!(order(&s), [b, c, a, d]);
    s.stack_elements(0, &[b, c], Stack::Front).unwrap();
    assert_eq!(order(&s), [a, d, b, c]);
    // One object of the group moves inside of it only.
    s.stack_elements(0, &[c], Stack::Back).unwrap();
    assert_eq!(order(&s), [a, d, c, b]);
    s.stack_elements(0, &[c, b], Stack::Backward).unwrap();
    assert_eq!(order(&s), [a, c, b, d]);
    s.stack_elements(0, &[a, d], Stack::Back).unwrap();
    assert_eq!(order(&s), [a, d, c, b]);
}

#[test]
fn alignment_and_equal_gaps() {
    let mut s = blank();
    let a = shape(&mut s, 0, 10., 20., 100., 40.);
    let b = shape(&mut s, 0, 150., 80., 60., 90.);
    let c = shape(&mut s, 0, 400., 200., 80., 50.);
    s.align_elements(0, &[a, b, c], Align::Right, false)
        .unwrap();
    assert_eq!([at(&s, a).x, at(&s, b).x, at(&s, c).x], [380., 420., 400.]);
    s.undo();
    assert_eq!(at(&s, a).x, 10.);
    s.distribute_elements(0, &[c, a, b], true, false).unwrap();
    assert_eq!([at(&s, a).x, at(&s, b).x, at(&s, c).x], [10., 225., 400.]);
    s.align_elements(0, &[b], Align::Middle, false).unwrap();
    assert_eq!(at(&s, b).center().1, s.height() / 2.);
    s.distribute_elements(0, &[a, b], false, true).unwrap();
    let gap = (s.height() - 130.) / 3.;
    assert!((at(&s, a).y - gap).abs() < 0.01);
    assert!((at(&s, b).y - gap * 2. - 40.).abs() < 0.01);
    assert!(s.distribute_elements(0, &[a, b], true, false).is_err());
    // A group lines up as one.
    s.group_elements(0, &[a, b]).unwrap();
    let before = at(&s, b).x - at(&s, a).x;
    s.align_elements(0, &[a, b], Align::Center, true).unwrap();
    assert!((at(&s, b).x - at(&s, a).x - before).abs() < 0.01);
}

#[test]
fn objects_grow_and_turn_together() {
    let mut s = blank();
    let a = shape(&mut s, 0, 100., 100., 100., 50.);
    let b = shape(&mut s, 0, 300., 200., 100., 50.);
    s.rotate_element(0, b, 90.).unwrap();
    // The one on its side is 50 wide and 100 high on the slide.
    let whole = s.slides()[0].frame(&[a, b]).unwrap();
    let near = |a: Box2, b: Box2| {
        [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)]
            .iter()
            .all(|(a, b)| (a - b).abs() < 0.01)
    };
    assert!(near(whole, Box2::new(100., 100., 275., 175.)), "{whole:?}");
    s.fit_elements(0, &[a, b], Box2::new(100., 100., 550., 175.))
        .unwrap();
    assert!(near(at(&s, a), Box2::new(100., 100., 200., 50.)));
    let b_now = at(&s, b);
    assert!((b_now.w - 100.).abs() < 0.01 && (b_now.h - 100.).abs() < 0.01);
    s.undo();
    s.turn_elements(0, &[a, b], 180.).unwrap();
    let turned = s.slides()[0].frame(&[a, b]).unwrap();
    assert!((turned.x - whole.x).abs() < 0.01 && (turned.w - whole.w).abs() < 0.01);
    assert!((at(&s, a).x - 275.).abs() < 0.01);
}

#[test]
fn a_failed_step_changes_nothing() {
    let mut s = blank();
    let a = shape(&mut s, 0, 100., 100., 100., 50.);
    s.mark_clean();
    let before = s.slides().to_vec();
    assert!(
        s.together(|s| {
            s.move_element(0, a, 5., 5.)?;
            s.delete_element(0, 999)
        })
        .is_err()
    );
    assert_eq!(s.slides(), before);
    assert!(!s.is_dirty());
    s.together(|s| {
        s.move_element(0, a, 5., 5.)?;
        s.move_element(0, a, -5., -5.)
    })
    .unwrap();
    assert!(
        !s.is_dirty(),
        "nothing changed, so there is nothing to undo"
    );
}

#[test]
fn objects_travel_between_presentations() {
    let mut s = blank();
    let a = shape(&mut s, 0, 100., 100., 100., 50.);
    let b = s.insert_picture(0, photo(7)).unwrap();
    s.set_picture_alt(0, b, "ميناء".into()).unwrap();
    s.group_elements(0, &[a, b]).unwrap();
    s.rotate_element(0, a, 30.).unwrap();
    let copied = s.copy_elements(0, &[a, b]).unwrap();
    assert!(DeckSession::is_copied(&copied.html));
    assert_eq!(copied.text, "مرحبا\nميناء");

    // The same slide: beside the first ones, as a group of their own.
    let Arrived::Objects(new) = s.paste(0, &copied.html, Design::Keep).unwrap() else {
        panic!()
    };
    let slide = &s.slides()[0];
    assert_eq!(slide.unit(new[0], &[]), new);
    assert_eq!(slide.unit(a, &[]), [a, b]);
    assert!((at(&s, new[0]).x - 116.).abs() < 0.01);
    assert!((slide.element(new[0]).unwrap().rotation_deg - 30.).abs() < 0.01);
    s.undo();
    assert_eq!(s.slides()[0].elements.len(), 2);

    // Another presentation, in its own design.
    let mut other = blank();
    other.set_slide_background(0, [20, 24, 32, 255]).unwrap();
    let title = other
        .add_element(
            0,
            Box2::new(40., 40., 400., 60.),
            ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: vec![TextParagraph::plain("A title", 30., false)],
            },
        )
        .unwrap();
    let mut lines = vec![TextParagraph::plain("A title", 30., false)];
    lines[0].runs[0].color = [240, 200, 90, 255];
    lines[0].runs[0].font = TextFont::named("Alexandria");
    other.set_shape_paragraphs(0, title, lines).unwrap();
    let copied = {
        let mut s = blank();
        let t = s
            .add_element(
                0,
                Box2::new(40., 200., 400., 60.),
                ElementKind::Shape {
                    shape: ShapeKind::TextBox,
                    fill: None,
                    stroke: None,
                    paragraphs: vec![TextParagraph::plain("Dark on white", 18., false)],
                },
            )
            .unwrap();
        s.copy_elements(0, &[t]).unwrap()
    };
    for (design, color, font) in [
        (
            Design::Target,
            Some([240, 200, 90, 255]),
            TextFont::named("Alexandria"),
        ),
        (Design::Keep, None, TextFont::default()),
    ] {
        let Arrived::Objects(new) = other.paste(0, &copied.html, design).unwrap() else {
            panic!()
        };
        let ElementKind::Shape { paragraphs, .. } =
            &other.slides()[0].element(new[0]).unwrap().kind
        else {
            panic!()
        };
        let run = &paragraphs[0].runs[0];
        assert_eq!(run.font, font);
        assert_eq!(run.color == [240, 200, 90, 255], color.is_some());
    }
}

#[test]
fn slides_travel_with_notes_and_pictures_once() {
    let mut s = blank();
    let p = s.insert_picture(0, photo(9)).unwrap();
    s.set_slide_notes(0, "ملاحظة\nsecond line".into()).unwrap();
    s.set_slide_hidden(0, true).unwrap();
    s.add_slide(None, SlideLayoutKind::TitleAndContent, true)
        .unwrap();
    let copied = s.copy_slides(&[0, 1]).unwrap();
    assert_eq!(
        s.paste(1, &copied.html, Design::Keep).unwrap(),
        Arrived::Slides(2, 2)
    );
    assert_eq!(s.slide_count(), 4);
    assert_eq!(s.slides()[2].notes, s.slides()[0].notes);
    assert!(s.slides()[2].hidden);
    s.undo();
    assert_eq!(s.slide_count(), 2);
    s.redo();
    // The same picture, used on two slides and twice on one, is stored once.
    let html = s.copy_elements(0, &[p]).unwrap().html;
    s.paste(0, &html, Design::Keep).unwrap();
    let bytes = write_pptx_bytes(&s).unwrap();
    let zip = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let media = (0..zip.len())
        .filter(|i| {
            zip.name_for_index(*i)
                .and_then(Result::ok)
                .is_some_and(|name| name.starts_with("ppt/media/"))
        })
        .count();
    assert_eq!(media, 1);
    let again = reopen(&s, "copies.pptx");
    assert_eq!(again.slide_count(), 4);
    assert_eq!(again.retained_media_bytes(), s.retained_media_bytes());
}

#[test]
fn damaged_and_foreign_clipboards_change_nothing() {
    let mut s = blank();
    let a = shape(&mut s, 0, 100., 100., 100., 50.);
    let good = s.copy_elements(0, &[a]).unwrap().html;
    s.mark_clean();
    let cut = &good[..good.len() / 2];
    let odd = good.replacen("objects:", "objects:!!", 1);
    let other = good.replacen("objects:", "charts:", 1);
    let empty = r#"<div data-shara2e7="objects:"></div>"#;
    for html in [cut, &odd, &other, empty, "<p>hello</p>", ""] {
        assert!(s.paste(0, html, Design::Target).is_err());
    }
    assert!(!s.is_dirty());
    assert_eq!(s.slides()[0].elements.len(), 1);
}

#[test]
fn several_slides_move_copy_and_go_together() {
    let mut s = blank();
    for _ in 0..4 {
        s.add_slide(None, SlideLayoutKind::Blank, false).unwrap();
    }
    let ids = |s: &DeckSession| s.slides().iter().map(|s| s.id).collect::<Vec<_>>();
    let was = ids(&s);
    let [a, b, c, d, e] = was[..] else { panic!() };
    s.shift_slides(&[0, 1, 3], true).unwrap();
    assert_eq!(ids(&s), [a, b, d, c, e]);
    s.shift_slides(&[1, 2, 4], false).unwrap();
    assert_eq!(ids(&s), [a, c, b, d, e]);
    s.undo();
    s.undo();
    assert_eq!(ids(&s), was);
    for i in 0..5 {
        s.set_slide_notes(i, i.to_string()).unwrap();
    }
    assert_eq!(s.duplicate_slides(&[1, 3]).unwrap(), 4);
    let notes: Vec<_> = s.slides().iter().map(|s| s.notes.as_str()).collect();
    assert_eq!(notes, ["0", "1", "2", "3", "1", "3", "4"]);
    s.delete_slides(&[0, 4, 5]).unwrap();
    assert_eq!(s.slide_count(), 4);
    assert!(s.delete_slides(&[0, 1, 2, 3]).is_err());
    assert_eq!(s.slide_count(), 4);
}

#[test]
fn a_table_stays_out_of_groups() {
    let mut s = blank();
    let a = shape(&mut s, 0, 100., 100., 100., 50.);
    let t = s
        .add_element(
            0,
            Box2::new(10., 200., 200., 40.),
            ElementKind::Table {
                style: Default::default(),
                rtl: true,
                col_widths: vec![100.; 2],
                rows: vec![TableRow {
                    origin: Default::default(),
                    height: 40.,
                    cells: vec![TableCell::text("خلية", true); 2],
                }],
            },
        )
        .unwrap();
    assert!(s.group_elements(0, &[a, t]).is_err());
    let copied = s.copy_elements(0, &[a, t]).unwrap();
    assert_eq!(copied.text, "مرحبا\nخلية\tخلية");
    assert!(matches!(
        s.paste(0, &copied.html, Design::Target).unwrap(),
        Arrived::Objects(ids) if ids.len() == 2
    ));
}

/// A group from PowerPoint, turned and with a scale of its own, opens for
/// editing at the same place the viewer draws it.
#[test]
fn a_scaled_group_opens_in_place() {
    let mut s = blank();
    let a = shape(&mut s, 0, 100., 100., 100., 50.);
    let b = shape(&mut s, 0, 300., 100., 100., 50.);
    s.group_elements(0, &[a, b]).unwrap();
    let bytes = write_pptx_bytes(&s).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut part = vec![];
        std::io::Read::read_to_end(&mut file, &mut part).unwrap();
        if name == "ppt/slides/slide1.xml" {
            let xml = String::from_utf8(part).unwrap();
            let px = |v: i64| v * 9525;
            // Twice the size, moved and on its side.
            let from = format!(
                r#"<p:grpSpPr><a:xfrm><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/>"#,
                px(100),
                px(100),
                px(300),
                px(50)
            );
            assert!(xml.contains(&from));
            let to = format!(
                r#"<p:grpSpPr><a:xfrm rot="5400000"><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/>"#,
                px(0),
                px(200),
                px(600),
                px(100)
            );
            part = xml.replacen(&from, &to, 1).into_bytes();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut out, &part).unwrap();
    }
    let bytes = out.finish().unwrap().into_inner();
    let (s, flat) =
        DeckSession::import(&open(&bytes).unwrap(), |_| panic!("not editable")).unwrap();
    assert!(!flat);
    let [a, b] = &s.slides()[0].elements[..] else {
        panic!()
    };
    // The box is 600 by 100 around (300, 250); a quarter turn puts the first
    // object at its top.
    for (el, x, y) in [(a, 300., 50.), (b, 300., 450.)] {
        let (cx, cy) = el.bounds.center();
        assert!((cx - x).abs() < 0.1 && (cy - y).abs() < 0.1, "{cx} {cy}");
        assert!((el.bounds.w - 200.).abs() < 0.1 && (el.bounds.h - 100.).abs() < 0.1);
        assert!((el.rotation_deg - 90.).abs() < 0.01);
    }
}

#[test]
fn mirroring_a_deck_moves_nested_groups_without_reversing_children() {
    let mut s = blank();
    let a = shape(&mut s, 0, 20., 40., 80., 50.);
    let b = shape(&mut s, 0, 150., 40., 80., 50.);
    let c = shape(&mut s, 0, 300., 40., 80., 50.);
    s.group_elements(0, &[a, b]).unwrap();
    s.group_elements(0, &[a, b, c]).unwrap();
    s.add_slide(Some(0), SlideLayoutKind::Blank, true).unwrap();
    let other = shape(&mut s, 1, 10., 10., 100., 100.);
    let before = s.slides().to_vec();
    s.mirror_layout().unwrap();
    assert!((at(&s, a).x - (s.width() - 380.)).abs() < 0.01);
    assert!((at(&s, b).x - at(&s, a).x - 130.).abs() < 0.01);
    assert!((s.slides()[1].element(other).unwrap().bounds.x - (s.width() - 110.)).abs() < 0.01);
    assert!(s.undo());
    assert_eq!(s.slides(), before);
    assert!(s.redo());
    let again = reopen(&s, "mirrored-groups.pptx");
    let slide = &again.slides()[0];
    assert_eq!(slide.elements[0].groups.len(), 2);
    assert!((slide.elements[1].bounds.x - slide.elements[0].bounds.x - 130.).abs() < 0.01);
}

#[test]
fn repeated_nudges_keep_the_first_snapshot_and_respect_saved_revisions() {
    let mut s = blank();
    let id = shape(&mut s, 0, 40., 40., 60., 60.);
    let before = at(&s, id);
    let mut last = None;
    for _ in 0..120 {
        s.nudge_elements(0, &[id], 1., 0., last).unwrap();
        last = Some(s.revision());
    }
    let moved = at(&s, id);
    assert_eq!(moved.x, before.x + 120.);
    s.mark_clean();
    s.nudge_elements(0, &[id], 0., 8., last).unwrap();
    assert!(s.undo());
    assert_eq!(at(&s, id), moved);
    assert!(!s.is_dirty());
    assert!(s.undo());
    assert_eq!(at(&s, id), before);
    assert!(s.redo());
    assert_eq!(at(&s, id), moved);
}
