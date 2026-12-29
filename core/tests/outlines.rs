// SPDX-License-Identifier: MPL-2.0
//! Outlines that come from the style, the layout and the master of a
//! PowerPoint file, and the lines of connectors: how they are read and drawn,
//! and what a new width or colour leaves alone in the saved file.
use samples::{Page, Parts, deck, line, shape, text, unzip, zip_up};
use shara2e7_core::{
    Item, LineCap, LineJoin,
    edit::{DeckSession, Design, ElementKind, KeptKind, SlideAspect},
    is_line_end, open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
mod samples;

type Outline = ([u8; 4], f32);

const SLIDE: &str = "ppt/slides/slide1.xml";
const STYLE: &str = r#"<p:style><a:lnRef idx="2"><a:schemeClr val="accent2"/></a:lnRef><a:fillRef idx="0"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="tx1"/></a:fontRef></p:style>"#;
/// Lines like those of a real theme: of several widths, and one in dashes.
const LINES: &str = r#"<a:lnStyleLst><a:ln w="6350"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="25400" cap="rnd"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:prstDash val="dash"/><a:round/></a:ln><a:ln w="50800"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:prstDash val="sysDot"/></a:ln></a:lnStyleLst>"#;

const THEMED: Outline = ([0x05, 0x96, 0x69, 255], 25400. / 9525.);
const ACCENT1: [u8; 4] = [0xAA, 0x33, 0x66, 255];
const ACCENT4: [u8; 4] = [0xDC, 0x26, 0x26, 255];

/// The objects of the slide: a name, the outline of its own, what is read, and
/// its outline after a width of 6 pixels and after the colour 090807.
const OBJECTS: [(&str, &str, Outline, &str, &str); 8] = [
    ("Styled", "", THEMED, WIDE, RED),
    (
        "Only a width",
        r#"<a:ln w="38100"/>"#,
        (THEMED.0, 4.),
        WIDE,
        r#"<a:ln w="38100"><a:solidFill><a:srgbClr val="090807"/></a:solidFill></a:ln>"#,
    ),
    (
        "Only a colour",
        r#"<a:ln><a:solidFill><a:srgbClr val="102030"/></a:solidFill></a:ln>"#,
        ([0x10, 0x20, 0x30, 255], THEMED.1),
        r#"<a:ln w="57150"><a:solidFill><a:srgbClr val="102030"/></a:solidFill></a:ln>"#,
        RED,
    ),
    // The colour is that of the layout, and the width that of the master.
    ("Held", "", (ACCENT4, 4.), WIDE, RED),
    ("Grouped", "", THEMED, WIDE, RED),
    ("Bare connector", "", THEMED, WIDE, RED),
    (
        "Styled connector",
        r#"<a:ln><a:prstDash val="lgDash"/><a:headEnd type="oval"/><a:tailEnd type="triangle" w="lg"/></a:ln>"#,
        THEMED,
        r#"<a:ln w="57150"><a:prstDash val="lgDash"/><a:headEnd type="oval"/><a:tailEnd type="triangle" w="lg"/></a:ln>"#,
        r#"<a:ln><a:solidFill><a:srgbClr val="090807"/></a:solidFill><a:prstDash val="lgDash"/><a:headEnd type="oval"/><a:tailEnd type="triangle" w="lg"/></a:ln>"#,
    ),
    (
        "Own connector",
        r#"<a:ln w="28575" cap="rnd"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill><a:prstDash val="sysDot"/><a:tailEnd type="arrow"/></a:ln>"#,
        (ACCENT1, 3.),
        r#"<a:ln w="57150" cap="rnd"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill><a:prstDash val="sysDot"/><a:tailEnd type="arrow"/></a:ln>"#,
        r#"<a:ln w="28575" cap="rnd"><a:solidFill><a:srgbClr val="090807"/></a:solidFill><a:prstDash val="sysDot"/><a:tailEnd type="arrow"/></a:ln>"#,
    ),
];
const WIDE: &str = r#"<a:ln w="57150"/>"#;
const RED: &str = r#"<a:ln><a:solidFill><a:srgbClr val="090807"/></a:solidFill></a:ln>"#;

/// The XML with the outline put into the first object after `mark`.
fn put(xml: &str, mark: &str, ln: &str) -> String {
    let from = xml.find(mark).unwrap_or_else(|| panic!("no {mark}"));
    let at = from + xml[from..].find("</p:spPr>").unwrap();
    format!("{}{ln}{}", &xml[..at], &xml[at..])
}

fn connector(id: u32, own: &str, style: &str) -> String {
    let y = i64::from(id) * 300_000;
    format!(
        r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="{id}" name="Connector {id}"/><p:cNvCxnSpPr><a:stCxn id="2" idx="3"/><a:endCxn id="3" idx="1"/></p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm><a:off x="5000000" y="{y}"/><a:ext cx="1905000" cy="190500"/></a:xfrm><a:prstGeom prst="straightConnector1"><a:avLst/></a:prstGeom>{own}</p:spPr>{style}</p:cxnSp>"#
    )
}

fn file() -> Parts {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let own = |i: usize| OBJECTS[i].1;
    let styled = |id: u32, x: i32, ln: &str, words: &str| {
        shape(id, [x, 40, 90, 60], ln, &line(words))
            .replace("</p:spPr>", &format!("</p:spPr>{STYLE}"))
    };
    let held = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="5" name="Held 5"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph idx="1"/></p:nvPr></p:nvSpPr><p:spPr></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/>{}</p:txBody></p:sp>"#,
        line("Held")
    );
    let group = format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="6" name="Group 6"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="4762500" cy="2857500"/><a:chOff x="0" y="0"/><a:chExt cx="4762500" cy="2857500"/></a:xfrm></p:grpSpPr>{}</p:grpSp>"#,
        styled(7, 380, own(4), "Grouped")
    );
    let page = Page {
        // This one has the layout with a title and a text.
        name: "layout",
        objects: styled(2, 20, own(0), "Styled")
            + &styled(3, 140, own(1), "Width")
            + &styled(4, 260, own(2), "Colour")
            + &held
            + &group
            + &connector(8, own(5), STYLE)
            + &connector(9, own(6), STYLE)
            + &connector(10, own(7), ""),
        ..Default::default()
    };
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let mut parts = deck(&write_pptx_bytes(&blank).unwrap(), &[page]);
    let mut change = |name: &str, to: &dyn Fn(String) -> String| {
        let xml = to(text(&parts, name));
        parts.insert(name.into(), xml.into_bytes());
    };
    change("ppt/theme/theme1.xml", &|xml| {
        let from = xml.find("<a:lnStyleLst>").unwrap();
        let end = "</a:lnStyleLst>";
        let to = xml.find(end).unwrap() + end.len();
        format!("{}{LINES}{}", &xml[..from], &xml[to..])
    });
    change("ppt/slideLayouts/slideLayout1.xml", &|xml| {
        let ln = r#"<a:ln><a:solidFill><a:schemeClr val="accent4"/></a:solidFill><a:tailEnd type="triangle"/></a:ln>"#;
        put(&xml, r#"name="Holder 3""#, ln)
    });
    change("ppt/slideMasters/slideMaster1.xml", &|xml| {
        let ln = r#"<a:ln w="38100" cap="rnd"><a:solidFill><a:schemeClr val="accent6"/></a:solidFill><a:prstDash val="sysDot"/></a:ln>"#;
        put(&xml, r#"name="Holder 4""#, ln)
    });
    parts
}

fn read(parts: &Parts) -> DeckSession {
    let deck = open(&zip_up(parts)).unwrap();
    let (session, flat) = DeckSession::import(&deck, |_| panic!("a slide became a picture"))
        .unwrap_or_else(|e| panic!("{e:#}"));
    assert!(!flat);
    session
}

fn save(s: &DeckSession) -> Parts {
    unzip(&write_pptx_bytes(s).unwrap())
}

fn outlines(s: &DeckSession) -> Vec<Option<Outline>> {
    let all = s.slides()[0].elements.iter();
    all.map(|el| el.kind.outline().expect("a line")).collect()
}

fn set(s: &mut DeckSession, i: usize, stroke: Option<Outline>) {
    let el = &s.slides()[0].elements[i];
    let fill = match el.kind {
        ElementKind::Shape { fill, .. } => fill,
        _ => None,
    };
    let id = el.id;
    s.set_shape_paint(0, id, fill, stroke).unwrap();
}

/// The colours and widths of all the lines that are drawn, in their order.
fn drawn(parts: &Parts) -> Vec<Outline> {
    fn walk(items: &[Item], out: &mut Vec<Outline>) {
        for item in items {
            match item {
                Item::Shape(shape) => {
                    out.extend(shape.stroke.as_ref().map(|s| (s.color, s.width)));
                }
                Item::Connector { stroke, .. } => out.push((stroke.color, stroke.width)),
                Item::Group { items, .. } => walk(items, out),
                _ => {}
            }
        }
    }
    let mut out = vec![];
    let deck = open(&zip_up(parts)).unwrap();
    walk(&deck.slide(0).unwrap().page.items, &mut out);
    out
}

#[test]
fn an_outline_has_what_its_style_layout_and_master_say() {
    let parts = file();
    let s = read(&parts);
    let wanted: Vec<_> = OBJECTS.iter().map(|object| object.2).collect();
    let found: Vec<_> = outlines(&s).into_iter().flatten().collect();
    assert_eq!(found, wanted);
    assert_eq!(drawn(&parts), wanted);
    let kinds = s.slides()[0].elements[5..].iter().map(|el| &el.kind);
    for kind in kinds {
        assert!(matches!(
            kind,
            ElementKind::Kept {
                what: KeptKind::Connector,
                ..
            }
        ));
    }
    // Nobody edited it, so all of it is saved as it was.
    assert!(save(&s) == parts);
}

#[test]
fn a_new_width_or_colour_alone_writes_nothing_else() {
    let parts = file();
    let before = text(&parts, SLIDE);
    for (i, (name, own, (ink, width), wide, red)) in OBJECTS.into_iter().enumerate() {
        for (stroke, wanted) in [
            ((ink, 6.), wide),
            // The dashes, the ends and the connected shapes stay as well.
            (([9, 8, 7, 255], width), red),
        ] {
            let mut s = read(&parts);
            set(&mut s, i, Some(stroke));
            let saved = save(&s);
            let id = format!(r#" id="{}" name=""#, [2, 3, 4, 5, 7, 8, 9, 10][i]);
            let without = put(
                &before.replacen(own, "", usize::from(!own.is_empty())),
                &id,
                "",
            );
            assert_eq!(
                text(&saved, SLIDE),
                put(&without, &id, wanted),
                "{name}: {stroke:?}"
            );
            assert!(
                parts
                    .iter()
                    .all(|(part, data)| part == SLIDE || saved[part] == *data),
                "{name}"
            );
            // It is read and drawn like that, and the others as before.
            let mut all: Vec<_> = OBJECTS.iter().map(|object| object.2).collect();
            all[i] = stroke;
            let found: Vec<_> = outlines(&read(&saved)).into_iter().flatten().collect();
            assert_eq!((&found, &drawn(&saved)), (&all, &all), "{name}");
            s.undo();
            assert!(save(&s) == parts, "{name}: undone");
            s.redo();
            assert!(save(&s) == saved, "{name}: done again");
        }
    }
}

#[test]
fn a_width_and_a_colour_after_each_other_are_both_written() {
    let mut s = read(&file());
    let both = Some(([9, 8, 7, 255], 6.));
    for i in [0, 3, 6] {
        let (ink, _) = outlines(&s)[i].unwrap();
        set(&mut s, i, Some((ink, 6.)));
        set(&mut s, i, both);
    }
    let saved = save(&s);
    let again = outlines(&read(&saved));
    assert_eq!([again[0], again[3], again[6]], [both; 3]);
    let xml = text(&saved, SLIDE);
    let whole = r#"<a:ln w="57150"><a:solidFill><a:srgbClr val="090807"/></a:solidFill>"#;
    assert_eq!(xml.matches(whole).count(), 3, "{xml}");
}

#[test]
fn an_outline_of_the_style_can_be_taken_away_and_given_again() {
    let mut s = read(&file());
    for i in [0, 3, 6] {
        set(&mut s, i, None);
    }
    let saved = save(&s);
    let xml = text(&saved, SLIDE);
    assert_eq!(xml.matches("<a:ln><a:noFill/>").count(), 3, "{xml}");
    let mut s = read(&saved);
    let without = outlines(&s);
    assert_eq!([without[0], without[3], without[6]], [None; 3]);
    assert_eq!(drawn(&saved).len(), OBJECTS.len() - 3);
    let new = Some(([9, 8, 7, 255], 2.));
    for i in [0, 3, 6] {
        set(&mut s, i, new);
    }
    let again = outlines(&read(&save(&s)));
    assert_eq!([again[0], again[3], again[6]], [new; 3]);
}

/// A copy of a list has no layout to ask, so everything goes along with it.
#[test]
fn a_copy_of_a_placeholder_keeps_the_dashes_and_ends_of_its_layout() {
    let parts = file();
    let mut s = read(&parts);
    let id = s.slides()[0].elements[3].id;
    s.duplicate_elements(0, &[id]).unwrap();
    let saved = save(&s);
    let xml = text(&saved, SLIDE);
    let whole = r#"<a:ln w="38100" cap="rnd"><a:solidFill><a:srgbClr val="DC2626"/></a:solidFill><a:prstDash val="sysDot"/><a:tailEnd type="triangle"/></a:ln>"#;
    assert_eq!(xml.matches(whole).count(), 1, "{xml}");
    let again = outlines(&read(&saved));
    assert_eq!(
        again.iter().filter(|o| **o == Some(OBJECTS[3].2)).count(),
        2
    );
}

#[test]
fn a_line_takes_no_fill_and_other_objects_take_no_line() {
    let mut s = read(&file());
    let id = s.slides()[0].elements[6].id;
    let line = Some(([9, 8, 7, 255], 6.));
    assert!(
        s.set_shape_paint(0, id, Some([1, 2, 3, 255]), line)
            .is_err()
    );
    assert!(s.set_shape_paint(0, id, None, Some(([0; 4], 0.))).is_err());
    assert!(!s.can_undo());
    let chart = samples::pages().into_iter().find(|p| p.name == "chart");
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let parts = deck(&write_pptx_bytes(&blank).unwrap(), &[chart.unwrap()]);
    let mut s = read(&parts);
    let el = &s.slides()[0].elements[0];
    assert_eq!(el.kind.outline(), None);
    let id = el.id;
    assert!(s.set_shape_paint(0, id, None, line).is_err());
}

/// The file with one part changed. What is changed has to be in it.
fn with(mut parts: Parts, name: &str, old: &str, new: &str) -> Parts {
    let xml = text(&parts, name);
    assert!(xml.contains(old), "{old}");
    parts.insert(name.into(), xml.replace(old, new).into_bytes());
    parts
}

const THEME: &str = "ppt/theme/theme1.xml";

#[test]
fn width_alone_does_not_paint_a_shape_or_connector() {
    for style in [String::new(), STYLE.replace("idx=\"2\"", "idx=\"0\"")] {
        let parts = with(file(), SLIDE, STYLE, &style);
        let all = outlines(&read(&parts));
        assert_eq!([all[0], all[1], all[5], all[6]], [None; 4]);
        assert_eq!(drawn(&parts), all.into_iter().flatten().collect::<Vec<_>>());
    }
}

const GRADIENT: &str = r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:schemeClr val="accent4"/></a:gs><a:gs pos="100000"><a:schemeClr val="accent2"><a:tint val="50000"/></a:schemeClr></a:gs></a:gsLst><a:lin ang="5400000"/></a:gradFill>"#;

#[test]
fn copied_placeholder_keeps_gradient_until_repainted() {
    let layout = "ppt/slideLayouts/slideLayout1.xml";
    let solid = r#"<a:solidFill><a:schemeClr val="accent4"/></a:solidFill>"#;
    let parts = with(file(), layout, solid, GRADIENT);
    for (colour, gradient) in [(None, true), (Some([9, 8, 7, 255]), false)] {
        let mut s = read(&parts);
        let id = s.slides()[0].elements[3].id;
        let ink = colour.unwrap_or_else(|| outlines(&s)[3].unwrap().0);
        set(&mut s, 3, Some((ink, 6.)));
        s.duplicate_elements(0, &[id]).unwrap();
        let xml = text(&save(&s), SLIDE);
        assert_eq!(xml.contains(GRADIENT), gradient, "{xml}");
        assert!(xml.contains(r#"<a:ln w="57150" cap="rnd">"#), "{xml}");
        if !gradient {
            assert!(xml.contains(r#"<a:srgbClr val="090807"/>"#));
        }
    }
}

#[test]
fn pasted_lines_keep_the_old_themes_paint_unless_they_have_their_own() {
    let base = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#;
    for paint in ["<a:noFill/>", GRADIENT] {
        let lines = LINES.replace(base, &paint.replace("accent2", "phClr"));
        let from = read(&with(file(), THEME, LINES, &lines));
        let ids: Vec<_> = from.slides()[0].elements[..3]
            .iter()
            .map(|el| el.id)
            .collect();
        let html = from.copy_elements(0, &ids).unwrap().html;
        let mut s = read(&with(file(), THEME, "059669", "336699"));
        s.paste(0, &html, Design::Keep).unwrap();
        let saved = save(&s);
        let xml = text(&saved, SLIDE);
        let wanted = paint
            .replace("schemeClr", "srgbClr")
            .replace("accent2", "059669")
            .replace("accent4", "DC2626");
        let painted = format!(r#"{wanted}<a:prstDash val="dash"/>"#);
        assert_eq!(xml.matches(&painted).count(), 2, "{xml}");
        let again = outlines(&read(&saved));
        assert_eq!(again[OBJECTS.len() + 2], Some(OBJECTS[2].2));
        if paint == "<a:noFill/>" {
            assert_eq!(again[OBJECTS.len()], None);
            assert_eq!(outlines(&from)[0], None);
        }
    }
}

#[test]
fn a_style_or_layout_can_say_that_there_is_no_line() {
    let parts = with(file(), SLIDE, r#"lnRef idx="2""#, r#"lnRef idx="0""#);
    let all = outlines(&read(&parts));
    assert_eq!([all[0], all[4], all[5]], [None; 3]);
    // One of its own needs no style.
    assert_eq!(all[2], Some(([0x10, 0x20, 0x30, 255], 1.)));
    assert_eq!(all[7], Some((ACCENT1, 3.)));

    let accent = r#"<a:ln><a:solidFill><a:schemeClr val="accent4"/></a:solidFill>"#;
    let layout = "ppt/slideLayouts/slideLayout1.xml";
    let parts = with(file(), layout, accent, "<a:ln><a:noFill/>");
    let mut s = read(&parts);
    assert_eq!(outlines(&s)[3], None);
    assert_eq!(drawn(&parts).len(), OBJECTS.len() - 1);
    // A new one is written whole.
    let new = Some(([9, 8, 7, 255], 2.));
    set(&mut s, 3, new);
    assert_eq!(outlines(&read(&save(&s)))[3], new);
}

#[test]
fn a_theme_without_widths_has_lines_of_one_pixel() {
    for lines in [
        "<a:lnStyleLst/>",
        "<a:lnStyleLst><a:ln/><a:ln/><a:ln/></a:lnStyleLst>",
    ] {
        let parts = with(file(), THEME, LINES, lines);
        let all = outlines(&read(&parts));
        for i in [0, 4, 5, 6] {
            assert_eq!(all[i], Some((THEMED.0, 1.)), "{lines}");
        }
        assert_eq!(all[1], Some((THEMED.0, 4.)));
        assert_eq!(drawn(&parts)[0], (THEMED.0, 1.));
    }
}

#[test]
fn a_line_is_drawn_with_the_cap_and_the_corners_of_its_style() {
    let first = |parts: &Parts| {
        let deck = open(&zip_up(parts)).unwrap();
        let slide = deck.slide(0).unwrap();
        let found = slide.page.items.iter().find_map(|item| match item {
            Item::Shape(shape) => shape.stroke.as_ref().map(|s| (s.cap, s.join)),
            _ => None,
        });
        found.unwrap()
    };
    let parts = file();
    assert_eq!(first(&parts), (LineCap::Round, LineJoin::Round));
    // What the shape says itself comes first.
    let own = put(
        &text(&parts, SLIDE),
        r#" id="2" name=""#,
        r#"<a:ln cap="sq"><a:bevel/></a:ln>"#,
    );
    let mut parts = parts;
    parts.insert(SLIDE.into(), own.into_bytes());
    assert_eq!(first(&parts), (LineCap::Square, LineJoin::Bevel));
    let parts = with(file(), THEME, LINES, "<a:lnStyleLst/>");
    assert_eq!(first(&parts), (LineCap::Butt, LineJoin::Miter));
}

/// The dashes of each line that is drawn, in pixels, and how many ends it has.
fn dashes_and_ends(parts: &Parts) -> Vec<(Vec<f32>, usize)> {
    fn walk(items: &[Item], out: &mut Vec<(Vec<f32>, usize)>) {
        for item in items {
            let stroke = match item {
                Item::Shape(shape) if is_line_end(shape) => {
                    out.last_mut().expect("a line before its ends").1 += 1;
                    None
                }
                Item::Shape(shape) => shape.stroke.as_ref(),
                Item::Connector { stroke, .. } => Some(stroke),
                Item::Group { items, .. } => {
                    walk(items, out);
                    None
                }
                _ => None,
            };
            out.extend(stroke.map(|stroke| (stroke.dash.clone(), 0)));
        }
    }
    let mut out = vec![];
    let deck = open(&zip_up(parts)).unwrap();
    walk(&deck.slide(0).unwrap().page.items, &mut out);
    out
}

/// The first of the object, its layout, its master and the theme that says
/// something about the dashes or an end decides, for each of them alone.
#[test]
fn dashes_and_ends_come_from_where_the_file_has_them() {
    let near = |is: &[(Vec<f32>, usize)], wanted: &[(&[f32], usize)]| {
        let close = |a: &[f32], b: &[f32]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01)
        };
        let same = is.len() == wanted.len()
            && is
                .iter()
                .zip(wanted)
                .all(|(a, b)| close(&a.0, b.0) && a.1 == b.1);
        assert!(same, "{is:?}\n{wanted:?}");
    };
    let thin = 25400. / 9525.;
    // Four and three widths, and the round caps are part of the dash.
    let styled = [3. * thin, 4. * thin];
    let parts = file();
    near(
        &dashes_and_ends(&parts),
        &[
            (&styled, 0),
            (&[12., 16.], 0),
            (&styled, 0),
            // The dots of the master. A closed shape has no ends, although
            // its layout has one.
            (&[0.5, 7.5], 0),
            (&styled, 0),
            (&styled, 0),
            (&[7. * thin, 4. * thin], 2),
            (&[0.5, 5.5], 1),
        ],
    );
    // An object can also say that it has none.
    let own = put(
        &text(&parts, SLIDE),
        r#" id="8" name=""#,
        r#"<a:ln><a:prstDash val="solid"/></a:ln>"#,
    );
    let mut parts = parts;
    parts.insert(SLIDE.into(), own.into_bytes());
    let ends = r#"<a:prstDash val="sysDot"/><a:headEnd type="stealth"/><a:tailEnd type="oval"/></a:ln></a:lnStyleLst>"#;
    let parts = with(
        parts,
        THEME,
        r#"<a:prstDash val="sysDot"/></a:ln></a:lnStyleLst>"#,
        ends,
    );
    let parts = with(parts, SLIDE, r#"lnRef idx="2""#, r#"lnRef idx="3""#);
    let parts = with(
        parts,
        SLIDE,
        r#"<a:headEnd type="oval"/>"#,
        r#"<a:headEnd type="none"/>"#,
    );
    let all = dashes_and_ends(&parts);
    // This one is whole, and both ends are those of the theme.
    assert_eq!(all[5], (vec![], 2));
    // It has no start of its own, so it has none, and its own end.
    assert_eq!(all[6].1, 1);
    let wide = 50800. / 9525.;
    near(&all[..1], &[(&[wide, wide], 0)]);
}

/// In another theme the same number stands for another line.
#[test]
fn pasted_lines_keep_the_width_and_dashes_of_their_theme_or_take_the_new_ones() {
    let from = read(&file());
    let ids: Vec<_> = from.slides()[0].elements.iter().map(|el| el.id).collect();
    let html = from.copy_elements(0, &ids).unwrap().html;
    let other = with(file(), THEME, "059669", "336699");
    let other = with(
        other,
        THEME,
        r#"<a:ln w="25400" cap="rnd">"#,
        r#"<a:ln w="12700">"#,
    );

    let mut s = read(&other);
    s.paste(0, &html, Design::Keep).unwrap();
    let saved = save(&s);
    let all = outlines(&read(&saved));
    let wanted: Vec<_> = OBJECTS.iter().map(|object| Some(object.2)).collect();
    assert_eq!(all[OBJECTS.len()..], wanted);
    let xml = text(&saved, SLIDE);
    for (ln, count) in [
        // The shape alone, the one in the group and the connector.
        (
            r#"<a:ln w="25400" cap="rnd"><a:prstDash val="dash"/><a:round/></a:ln>"#,
            3,
        ),
        (
            r#"<a:ln cap="rnd" w="38100"><a:prstDash val="dash"/><a:round/></a:ln>"#,
            1,
        ),
        // Its own dashes and ends come before those of the theme.
        (
            r#"<a:ln w="25400" cap="rnd"><a:prstDash val="lgDash"/><a:round/><a:headEnd type="oval"/><a:tailEnd type="triangle" w="lg"/></a:ln>"#,
            1,
        ),
    ] {
        assert_eq!(xml.matches(ln).count(), count, "{ln}: {xml}");
    }

    let mut s = read(&other);
    s.paste(0, &html, Design::Target).unwrap();
    let saved = save(&s);
    let all = outlines(&read(&saved));
    let new = Some(([0x33, 0x66, 0x99, 255], 12700. / 9525.));
    assert_eq!([all[0], all[OBJECTS.len()]], [new; 2]);
    assert!(!text(&saved, SLIDE).contains(r#"w="25400""#));
}

#[test]
fn a_connector_in_another_colour_is_copied_pasted_and_deleted_with_it() {
    let mut s = read(&file());
    let red = Some(([9, 8, 7, 255], THEMED.1));
    set(&mut s, 6, red);
    let id = s.slides()[0].elements[6].id;
    s.duplicate_elements(0, &[id]).unwrap();
    let html = s.copy_elements(0, &[id]).unwrap().html;
    s.paste(0, &html, Design::Keep).unwrap();
    let count = |s: &DeckSession| {
        let saved = save(s);
        let found = outlines(&read(&saved));
        let found = found.iter().filter(|line| **line == red).count();
        let xml = text(&saved, SLIDE);
        assert_eq!(xml.matches(OBJECTS[6].4).count(), found, "{xml}");
        found
    };
    assert_eq!(count(&s), 3);
    s.delete_elements(0, &[id]).unwrap();
    assert_eq!(count(&s), 2);
    s.undo();
    assert_eq!(count(&s), 3);
}

/// Another colour in a group that is turned and larger leaves its objects
/// where they are. A plain group gets a new frame only when one is moved.
#[test]
fn a_new_colour_in_a_group_moves_nothing() {
    let frame = r#"<a:xfrm><a:off x="0" y="0"/><a:ext cx="4762500" cy="2857500"/>"#;
    let turned =
        r#"<a:xfrm rot="5400000"><a:off x="95250" y="0"/><a:ext cx="9525000" cy="5715000"/>"#;
    let mut s = read(&with(file(), SLIDE, frame, turned));
    let place = |s: &DeckSession| {
        let el = &s.slides()[0].elements[4];
        let b = el.bounds;
        [b.x, b.y, b.w, b.h, el.rotation_deg]
    };
    let was = place(&s);
    let new = Some(([9, 8, 7, 255], 6.));
    set(&mut s, 4, new);
    let again = read(&save(&s));
    assert_eq!(outlines(&again)[4], new);
    for (now, was) in place(&again).into_iter().zip(was) {
        assert!((now - was).abs() < 0.1, "{now} {was}");
    }

    let mut s = read(&file());
    set(&mut s, 4, new);
    assert!(text(&save(&s), SLIDE).contains(frame));
    let id = s.slides()[0].elements[4].id;
    s.move_element(0, id, 10., 10.).unwrap();
    let was = place(&s);
    let saved = save(&s);
    assert!(!text(&saved, SLIDE).contains(frame));
    assert_eq!(place(&read(&saved)), was);
}
