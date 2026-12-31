// SPDX-License-Identifier: MPL-2.0
//! Everything on a PowerPoint slide stays with it: what is not edited is
//! saved as it was, and what is edited keeps the rest of itself.
use samples::{Page, Parts, deck, pages, shape, text, unzip, zip_up};
use shara2e7_core::{
    Box2,
    edit::{
        Arrived, DeckSession, Design, EditableSlide, ElementKind, KeptKind, Merged, ShapeKind,
        SlideAspect, SlideLayoutKind, TextParagraph,
    },
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
mod samples;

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

fn file(pages: &[Page]) -> Parts {
    deck(&write_pptx_bytes(&blank()).unwrap(), pages)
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

fn only(name: &str) -> (Parts, DeckSession) {
    let page = pages().into_iter().find(|p| p.name == name).unwrap();
    let parts = file(&[page]);
    let session = read(&parts);
    (parts, session)
}

fn at(name: &str) -> usize {
    pages().iter().position(|p| p.name == name).unwrap()
}

/// The parts that are not the same in both.
fn differ(a: &Parts, b: &Parts) -> Vec<String> {
    a.keys()
        .chain(b.keys())
        .filter(|name| a.get(*name) != b.get(*name))
        .cloned()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn lines(s: &DeckSession, slide: usize, el: usize) -> &[TextParagraph] {
    match &s.slides()[slide].elements[el].kind {
        ElementKind::Shape { paragraphs, .. } => paragraphs,
        other => panic!("{other:?}"),
    }
}

fn write_text(s: &mut DeckSession, slide: usize, el: usize, text: &str) {
    let new = TextParagraph::reconcile(lines(s, slide, el), text, 18., false).unwrap();
    let id = s.slides()[slide].elements[el].id;
    s.set_shape_paragraphs(slide, id, new).unwrap();
}

#[test]
fn smartart_uses_its_own_drawing_and_survives_an_adjacent_edit() {
    let frame = r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="3" name="Team"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>
        <p:xfrm><a:off x="952500" y="476250"/><a:ext cx="3810000" cy="1905000"/></p:xfrm>
        <a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/diagram">
        <dgm:relIds xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" r:dm="rId2"/>
        </a:graphicData></a:graphic></p:graphicFrame>"#;
    let mut parts = file(&[Page {
        objects: shape(2, [0, 0, 200, 40], "", &samples::line("Title")) + frame,
        links: vec![("diagramData", "../diagrams/data3.xml".into(), false)],
        ..Default::default()
    }]);
    let data = "ppt/diagrams/data3.xml";
    let relationships = "ppt/diagrams/_rels/data3.xml.rels";
    let drawing = "ppt/diagrams/drawing7.xml";
    parts.insert(
        data.into(),
        br#"<dataModel><ptLst><pt><t><p><r><t>Director</t></r></p></t></pt><pt><t><p><r><t>Deputy</t></r></p></t></pt></ptLst><extLst><ext><dataModelExt relId="rId9"/></ext></extLst></dataModel>"#
            .to_vec(),
    );
    parts.insert(relationships.into(), br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId9" Type="http://schemas.microsoft.com/office/2007/relationships/diagramDrawing" Target="drawing7.xml"/></Relationships>"#.to_vec());
    let node = shape(
        4,
        [0, 0, 200, 80],
        r#"<a:solidFill><a:srgbClr val="eeeeff"/></a:solidFill>"#,
        &samples::line("Director"),
    )
    .replace("p:", "dsp:");
    parts.insert(drawing.into(), format!(r#"<dsp:drawing xmlns:dsp="http://schemas.microsoft.com/office/drawing/2008/diagram" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><dsp:spTree>{node}</dsp:spTree></dsp:drawing>"#).into_bytes());
    let deck = open(&zip_up(&parts)).unwrap();
    let slide = deck.slide(0).unwrap();
    assert!(slide.paragraphs.iter().any(|p| p.text.contains("Director")));
    assert!(slide.page.items.iter().any(
        |item| matches!(item, shara2e7_core::Item::Group {transform,items,..}
        if !items.is_empty() && (transform.tx-100.).abs()<0.01 && (transform.ty-50.).abs()<0.01)
    ));
    let mut session = read(&parts);
    assert!(matches!(
        session.slides()[0].elements[1].kind,
        ElementKind::Kept {
            what: KeptKind::Diagram,
            ..
        }
    ));
    assert!(differ(&parts, &save(&session)).is_empty());
    let find = shara2e7_core::find::Find {
        text: "Director".into(),
        ..Default::default()
    };
    let hits = session.find(&find);
    assert_eq!(hits.len(), 1);
    let model_only = session.find(&shara2e7_core::find::Find {
        text: "Deputy".into(),
        ..Default::default()
    });
    assert_eq!(model_only.len(), 1);
    assert_eq!(
        session.read_only_area(&model_only[0]),
        Some(session.slides()[0].elements[1].bounds)
    );
    let area = session.read_only_area(&hits[0]).unwrap();
    assert!((area.x - 100.).abs() < 0.01 && (area.w - 200.).abs() < 0.01);
    assert!(session.replace(&find, &hits[0], "Chief").is_err());
    assert_eq!(session.replace_all(&find, "Chief").unwrap(), 0);
    assert!(differ(&parts, &save(&session)).is_empty());
    write_text(&mut session, 0, 0, "Changed title");
    let saved = save(&session);
    for key in [
        data,
        relationships,
        drawing,
        "ppt/slides/_rels/slide1.xml.rels",
    ] {
        assert_eq!(parts[key], saved[key], "{key}");
    }
}

#[test]
fn diagrams_mirror_arabic_bullets_and_undo_in_one_step() {
    use shara2e7_core::edit::{Diagram, ListItem};
    for kind in [
        Diagram::Process,
        Diagram::Cycle,
        Diagram::Tree,
        Diagram::List,
    ] {
        let mut left: Vec<f32> = vec![];
        for rtl in [false, true] {
            let mut session = blank();
            let words = if rtl {
                ["أول", "ثان", "ثالث"]
            } else {
                ["One", "Two", "Three"]
            };
            let paragraphs = words
                .iter()
                .map(|word| {
                    let mut p = TextParagraph::plain(*word, 20., false);
                    p.list = ListItem::bullet(20.);
                    p
                })
                .collect();
            let source = session
                .add_element(
                    0,
                    Box2::new(0., 0., 400., 300.),
                    ElementKind::Shape {
                        shape: ShapeKind::Rect,
                        fill: None,
                        stroke: None,
                        paragraphs,
                    },
                )
                .unwrap();
            let before = session.slides()[0].elements.clone();
            let first = session.diagram(0, Some(source), kind, false).unwrap();
            let result = session.slides()[0].elements.clone();
            assert_eq!(result[0].id, first);
            assert_eq!(result.len(), if kind == Diagram::Cycle { 6 } else { 5 });
            for (i, word) in words.iter().enumerate() {
                let p = &lines(&session, 0, i)[0];
                assert_eq!(p.plain_text(), *word);
                assert_eq!(p.rtl, rtl);
                assert!(!p.list.shows());
                let b = result[i].bounds;
                if rtl {
                    let mirror: f32 = session.width() - b.x - b.w;
                    assert!((mirror - left[i]).abs() < 0.01);
                } else {
                    left.push(b.x);
                }
            }
            let xml = text(&save(&session), "ppt/slides/slide1.xml");
            assert_eq!(xml.matches("<p:cxnSp>").count(), result.len() - 3);
            assert!(xml.contains("stCxn") && xml.contains("endCxn"));
            assert!(session.undo());
            assert_eq!(session.slides()[0].elements, before);
            assert!(session.redo());
            assert_eq!(session.slides()[0].elements, result);
        }
    }
}

#[test]
fn every_slide_opens_for_editing_and_an_unedited_file_is_saved_as_it_was() {
    let parts = file(&pages());
    publish("sample.pptx", &zip_up(&parts));
    let mut s = read(&parts);
    assert_eq!(differ(&parts, &save(&s)), Vec::<String>::new());
    // An edit that is undone leaves nothing behind.
    let id = s.slides()[1].elements[0].id;
    s.move_element(1, id, 10., 10.).unwrap();
    s.undo();
    assert_eq!(differ(&parts, &save(&s)), Vec::<String>::new());
    // The preview of one slide draws what the file has.
    for i in 0..s.slide_count() {
        let one = s.single_slide(i).unwrap().to_deck().unwrap();
        assert_eq!(one.len(), 1);
        assert!(!one.slide(0).unwrap().truncated, "{}", pages()[i].name);
    }
}

#[test]
fn objects_are_known_for_what_they_are() {
    let s = read(&file(&pages()));
    let kinds = |name: &str| -> Vec<String> {
        s.slides()[at(name)]
            .elements
            .iter()
            .map(|el| match &el.kind {
                ElementKind::Shape {
                    shape: ShapeKind::Custom(_),
                    ..
                } => "Custom".into(),
                ElementKind::Shape { shape, .. } => format!("{shape:?}"),
                ElementKind::Chart(_) => "Chart".into(),
                ElementKind::SmartArt(_) => "SmartArt".into(),
                ElementKind::Table { .. } => "Table".into(),
                ElementKind::Image { .. } => "Image".into(),
                ElementKind::Kept { what, hidden, .. } => {
                    format!("{what:?}{}", if *hidden { " hidden" } else { "" })
                }
            })
            .collect()
    };
    assert_eq!(kinds("layout"), ["TextBox", "TextBox"]);
    assert_eq!(kinds("gradient"), ["Rect"]);
    assert_eq!(
        kinds("other outlines"),
        ["Ready(star5 25000 105146 110557)", "Custom"]
    );
    assert_eq!(kinds("merged table"), ["Table"]);
    assert_eq!(kinds("connector and style"), ["Rect", "Rect", "Connector"]);
    assert_eq!(kinds("chart"), ["Chart"]);
    assert_eq!(kinds("diagram"), ["Diagram"]);
    assert_eq!(kinds("groups"), ["Rect", "Image", "Rect", "Rect"]);
    assert_eq!(kinds("recoloured picture"), ["Image"]);
    assert_eq!(kinds("hidden and choice"), ["Object hidden", "Object"]);
    let chart = &s.slides()[at("chart")].elements[0];
    assert!(matches!(&chart.kind,
        ElementKind::Chart(c) if c.series[0].values == [10.,20.]));
    // The title takes its place, size and colour from the layout and master.
    let title = &s.slides()[0].elements[0];
    assert_eq!((title.bounds.x, title.bounds.w), (60., 840.));
    let run = &lines(&s, 0, 0)[0].runs[0];
    assert_eq!((run.font_size, run.color), (40., [28, 32, 38, 255]));
    assert!(lines(&s, 0, 1)[0].list.shows());
    // The colour of the style is the colour of the shape.
    let ElementKind::Shape { fill, stroke, .. } =
        &s.slides()[at("connector and style")].elements[0].kind
    else {
        panic!()
    };
    assert_eq!(*fill, Some([0xAA, 0x33, 0x66, 255]));
    assert!(stroke.is_some());
    assert_eq!(s.slides()[0].notes, "Welcome\nملاحظة");
}

#[test]
fn a_moved_object_changes_only_its_place() {
    let parts = file(&pages());
    let mut s = read(&parts);
    let n = s.slide_count();
    for i in 0..n {
        let el = &s.slides()[i].elements[0];
        if !el.kind.is_hidden() {
            let id = el.id;
            s.move_element(i, id, 7., 5.).unwrap();
        }
    }
    let saved = save(&s);
    publish("moved.pptx", &zip_up(&saved));
    for name in differ(&parts, &saved) {
        assert!(name.starts_with("ppt/slides/slide"), "{name}");
    }
    for (i, page) in pages().iter().enumerate() {
        let name = format!("ppt/slides/slide{}.xml", i + 1);
        let (old, new) = (text(&parts, &name), text(&saved, &name));
        for mark in [
            "gradFill",
            "outerShdw",
            "prstDash",
            "highlight",
            "custGeom",
            "star5",
            "gridSpan",
            "lnB",
            "stCxn",
            "endCxn",
            "tailEnd",
            "p:style",
            "c:chart",
            "dgm:relIds",
            "grayscl",
            "p:transition",
            "bldP",
            "spTgt",
            "hlinkClick",
            "Fallback",
            "flipH",
            "r:id",
        ] {
            assert_eq!(
                old.matches(mark).count(),
                new.matches(mark).count(),
                "{mark} on {}",
                page.name
            );
        }
    }
    let again = read(&saved);
    for (a, b) in s.slides().iter().zip(again.slides()) {
        for (a, b) in a.elements.iter().zip(&b.elements) {
            assert!((a.bounds.x - b.bounds.x).abs() < 0.01);
            assert!((a.bounds.y - b.bounds.y).abs() < 0.01);
            assert!((a.bounds.w - b.bounds.w).abs() < 0.02, "{a:?} {b:?}");
        }
    }
}

#[test]
fn edited_text_keeps_links_and_what_it_takes_from_the_layout() {
    // With the slide that its link leads to.
    let mut s = read(&file(&pages()));
    assert_eq!(at("layout"), 0);
    // Like someone who types: one place after the other.
    write_text(&mut s, 0, 1, "Look at the tides today\nالجدول");
    write_text(&mut s, 0, 1, "Look at the tides today\nالجدول الجديد");
    write_text(
        &mut s,
        0,
        1,
        "Look at the tides today\nالجدول الجديد\nthird",
    );
    let saved = save(&s);
    publish("text.pptx", &zip_up(&saved));
    let xml = text(&saved, "ppt/slides/slide1.xml");
    assert!(xml.contains(r#"<a:hlinkClick r:id="rId2"/>"#));
    assert!(xml.contains("hlinksldjump"));
    assert!(xml.contains("<a:t>Look at </a:t>"));
    // The size and colour still come from the master.
    assert!(!xml.contains("sz=") && !xml.contains("solidFill"), "{xml}");
    assert!(xml.contains(r#"<p:ph idx="1"/>"#));
    let again = read(&saved);
    let new = lines(&again, 0, 1);
    assert_eq!(new[1].plain_text(), "الجدول الجديد");
    assert!(
        new[1].rtl && new[2].rtl,
        "a new line is like the one before it"
    );

    // One word in bold says only that.
    let mut lines = lines(&s, 0, 0).to_vec();
    lines[0].runs[0].bold = true;
    let id = s.slides()[0].elements[0].id;
    s.set_shape_paragraphs(0, id, lines).unwrap();
    let xml = text(&save(&s), "ppt/slides/slide1.xml");
    assert!(xml.contains(r#"b="1""#) && !xml.contains("sz="), "{xml}");
}

#[test]
fn formulas_and_line_breaks_stay_in_edited_text() {
    let formula = r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Fallback><a:r><a:t>x=1</a:t></a:r></mc:Fallback></mc:AlternateContent>"#;
    let body = format!(
        r#"<a:p><a:r><a:t>Area </a:t></a:r>{formula}<a:r><a:t>metres</a:t></a:r><a:br/><a:r><a:t>end</a:t></a:r></a:p>"#
    );
    let page = Page {
        objects: shape(2, [60, 60, 300, 100], "", &body),
        name: "formula",
        ..Default::default()
    };
    let mut s = read(&file(&[page]));
    write_text(&mut s, 0, 0, "Area square metres\nend");
    write_text(&mut s, 0, 0, "Area square metres\nthe end");
    let xml = text(&save(&s), "ppt/slides/slide1.xml");
    let place = |what: &str| xml.find(what).unwrap_or_else(|| panic!("{what}: {xml}"));
    assert_eq!(xml.matches(formula).count(), 1);
    assert!(place("Area ") < place(formula) && place(formula) < place("metres"));
    assert_eq!(xml.matches("<a:br").count(), 1);
    assert_eq!(xml.matches("<a:p>").count(), 1);
    // Text can go without the formula.
    write_text(&mut s, 0, 0, "");
    let saved = save(&s);
    let xml = text(&saved, "ppt/slides/slide1.xml");
    assert_eq!(xml.matches(formula).count(), 1);
    read(&saved);
}

#[test]
fn colours_change_without_the_rest_of_the_look() {
    let (_, mut s) = only("effects and lines");
    let id = s.slides()[0].elements[0].id;
    s.set_shape_paint(0, id, Some([1, 2, 3, 255]), Some(([9, 8, 7, 255], 5.)))
        .unwrap();
    let xml = text(&save(&s), "ppt/slides/slide1.xml");
    assert!(xml.contains("010203") && xml.contains("090807"));
    assert!(xml.contains("outerShdw") && xml.contains(r#"<a:prstDash val="dash"/>"#));
    assert!(!xml.contains("accent3"));

    let (_, mut s) = only("gradient");
    let id = s.slides()[0].elements[0].id;
    let ElementKind::Shape { stroke, .. } = s.slides()[0].elements[0].kind else {
        panic!()
    };
    s.set_shape_paint(0, id, None, stroke).unwrap();
    let saved = save(&s);
    let xml = text(&saved, "ppt/slides/slide1.xml");
    assert!(!xml.contains("gradFill") && xml.contains("<a:noFill/>"));
    read(&saved);
}

/// A slide with one shape that has this outline, and its XML.
fn outlined(line: &str) -> (String, DeckSession) {
    let (mut parts, _) = only("effects and lines");
    let xml = text(&parts, "ppt/slides/slide1.xml");
    let (from, to) = (xml.find("<a:ln ").unwrap(), xml.find("</a:ln>").unwrap());
    let xml = format!("{}{line}{}", &xml[..from], &xml[to + "</a:ln>".len()..]);
    parts.insert("ppt/slides/slide1.xml".into(), xml.clone().into_bytes());
    let session = read(&parts);
    (xml, session)
}

fn outline(s: &DeckSession) -> Option<([u8; 4], f32)> {
    match s.slides()[0].elements[0].kind {
        ElementKind::Shape { stroke, .. } => stroke,
        ref other => panic!("{other:?}"),
    }
}

/// Give the shape another outline and save it.
fn with_outline(s: &mut DeckSession, stroke: Option<([u8; 4], f32)>) -> String {
    let el = &s.slides()[0].elements[0];
    let (id, ElementKind::Shape { fill, .. }) = (el.id, &el.kind) else {
        panic!()
    };
    let fill = *fill;
    s.set_shape_paint(0, id, fill, stroke).unwrap();
    let saved = save(s);
    // What the session has is what the file says.
    assert_eq!(outline(&read(&saved)), stroke);
    text(&saved, "ppt/slides/slide1.xml")
}

const REST: &str = r#"<a:prstDash val="dash"/><a:round/><a:headEnd type="oval"/><a:tailEnd type="triangle" w="lg"/>"#;

#[test]
fn a_new_width_of_an_outline_leaves_its_colour_alone() {
    for paint in [
        r#"<a:solidFill><a:schemeClr val="accent2"><a:lumMod val="75000"/></a:schemeClr></a:solidFill>"#,
        r#"<a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="AA0000"/></a:gs><a:gs pos="100000"><a:srgbClr val="0000AA"/></a:gs></a:gsLst><a:lin ang="0"/></a:gradFill>"#,
        r#"<a:pattFill prst="pct20"><a:fgClr><a:srgbClr val="AA0000"/></a:fgClr><a:bgClr><a:srgbClr val="FFFFFF"/></a:bgClr></a:pattFill>"#,
    ] {
        let line = format!(r#"<a:ln w="38100" cap="rnd">{paint}{REST}</a:ln>"#);
        let (before, mut s) = outlined(&line);
        let (ink, width) = outline(&s).unwrap();
        assert_eq!(width, 4.);
        let after = with_outline(&mut s, Some((ink, 6.)));
        let wide = line.replace("38100", "57150");
        assert_eq!(after, before.replace(&line, &wide));
        s.undo();
        assert_eq!(text(&save(&s), "ppt/slides/slide1.xml"), before);
    }
    let (_, bare) = outlined(&format!(r#"<a:ln w="38100" cap="rnd">{REST}</a:ln>"#));
    assert_eq!(outline(&bare), None);
}

#[test]
fn a_new_colour_of_an_outline_leaves_its_width_alone() {
    // The thinnest line, thin ones, and one that doesn't say how wide it is.
    for width in [
        r#" w="0""#,
        r#" w="1""#,
        r#" w="3175""#,
        r#" w="38100""#,
        "",
    ] {
        let line = |ink: &str| {
            format!(
                r#"<a:ln{width} cap="rnd"><a:solidFill><a:srgbClr val="{ink}"/></a:solidFill>{REST}</a:ln>"#
            )
        };
        let (before, mut s) = outlined(&line("102030"));
        let (_, now) = outline(&s).unwrap();
        let after = with_outline(&mut s, Some(([9, 8, 7, 255], now)));
        assert_eq!(after, before.replace(&line("102030"), &line("090807")));
    }
}

#[test]
fn a_thin_outline_is_known_as_thin_and_can_be_chosen() {
    let ink = r#"<a:solidFill><a:srgbClr val="102030"/></a:solidFill>"#;
    let (_, mut s) = outlined(&format!(r#"<a:ln w="3175">{ink}</a:ln>"#));
    let (color, width) = outline(&s).unwrap();
    assert!((width * 9525. - 3175.).abs() < 0.01, "{width}");
    // It is still drawn wide enough to be seen.
    let drawn = |s: &DeckSession| -> Vec<f32> {
        let deck = open(&zip_up(&save(s))).unwrap();
        let slide = deck.slide(0).unwrap();
        slide
            .page
            .items
            .iter()
            .filter_map(|item| match item {
                shara2e7_core::Item::Shape(shape) => shape.stroke.as_ref().map(|s| s.width),
                _ => None,
            })
            .collect()
    };
    assert_eq!(drawn(&s), [0.5]);
    let xml = with_outline(&mut s, Some((color, 2400. / 9525.)));
    assert!(xml.contains(r#"<a:ln w="2400">"#), "{xml}");
    assert_eq!(drawn(&s), [0.5]);
    // A shape that was drawn here has it too.
    let mut new = blank();
    let shape = ElementKind::Shape {
        shape: ShapeKind::Rect,
        fill: None,
        stroke: Some((color, 3175. / 9525.)),
        paragraphs: vec![],
    };
    new.add_element(0, Box2::new(10., 10., 100., 50.), shape)
        .unwrap();
    assert!(text(&save(&new), "ppt/slides/slide1.xml").contains(r#"<a:ln w="3175">"#));
}

#[test]
fn an_outline_that_is_taken_away_comes_back_as_it_was() {
    let ink = |hex: &str| format!(r#"<a:solidFill><a:srgbClr val="{hex}"/></a:solidFill>"#);
    let line = |paint: &str| format!(r#"<a:ln w="38100" cap="rnd">{paint}{REST}</a:ln>"#);
    let (before, mut s) = outlined(&line(&ink("102030")));
    let none = with_outline(&mut s, None);
    assert_eq!(
        none,
        before.replace(&line(&ink("102030")), &line("<a:noFill/>"))
    );
    // Also when the file was closed in between.
    let mut again = read(&save(&s));
    let back = with_outline(&mut again, Some(([9, 8, 7, 255], 4.)));
    assert_eq!(
        back,
        before.replace(&line(&ink("102030")), &line(&ink("090807")))
    );
}

#[test]
fn a_merged_table_is_edited_in_its_visible_cells() {
    let (_, mut s) = only("merged table");
    let el = s.slides()[0].elements[0].clone();
    let ElementKind::Table { rows, .. } = &el.kind else {
        panic!()
    };
    assert_eq!(rows[0].cells[1].merged, Merged::Before);
    assert_eq!(el.kind.cell(0, 1), (0, 0));
    assert_eq!(el.kind.cell(1, 1), (1, 1));
    assert!(
        s.set_table_cell_text(0, el.id, 0, 1, "lost".into(), false)
            .is_err()
    );
    s.set_table_cell_text(0, el.id, 0, 0, "الرحلات".into(), true)
        .unwrap();
    s.add_table_row(0, el.id, vec!["May".into(), "24".into()], 40., false)
        .unwrap();
    let saved = save(&s);
    publish("table.pptx", &zip_up(&saved));
    let xml = text(&saved, "ppt/slides/slide1.xml");
    assert!(xml.contains("gridSpan") && xml.contains("hMerge") && xml.contains("الرحلات"));
    assert_eq!(xml.matches("<a:tr ").count(), 3);
    // The new row has the borders of the one above it.
    assert_eq!(xml.matches("<a:lnB").count(), 3);
    read(&saved);
}

#[test]
fn a_deleted_chart_leaves_the_file_and_a_copy_has_its_own() {
    let parts = file(&pages());
    let mut s = read(&parts);
    let chart = at("chart");
    let id = s.slides()[chart].elements[0].id;
    s.delete_element(chart, id).unwrap();
    let saved = save(&s);
    assert!(!saved.contains_key("ppt/charts/chart1.xml"));
    assert!(!text(&saved, "[Content_Types].xml").contains("chart1"));
    s.undo();
    assert_eq!(differ(&parts, &save(&s)), Vec::<String>::new());

    let copy = s.duplicate_slide(chart).unwrap();
    s.duplicate_elements(chart, &[id]).unwrap();
    let saved = save(&s);
    publish("copied.pptx", &zip_up(&saved));
    let charts = saved.keys().filter(|k| k.starts_with("ppt/charts/chart"));
    assert_eq!(charts.count(), 3);
    assert_eq!(
        saved["ppt/charts/chart1.xml"],
        parts["ppt/charts/chart1.xml"]
    );
    let again = read(&saved);
    assert_eq!(again.slides()[copy].elements.len(), 1);
    assert_eq!(again.slides()[chart].elements.len(), 2);
}

#[test]
fn animation_goes_with_its_object() {
    let (_, mut s) = only("animation");
    let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
    s.delete_element(0, ids[0]).unwrap();
    let saved = save(&s);
    publish("animation.pptx", &zip_up(&saved));
    let xml = text(&saved, "ppt/slides/slide1.xml");
    assert!(!xml.contains(r#"spid="2""#), "{xml}");
    assert_eq!(xml.matches(r#"<p:spTgt spid="3"/>"#).count(), 1);
    assert_eq!(xml.matches("<p:bldP ").count(), 1);
    s.delete_element(0, ids[1]).unwrap();
    let xml = text(&save(&s), "ppt/slides/slide1.xml");
    assert!(!xml.contains("p:timing") && xml.contains("p:transition"));
}

#[test]
fn groups_come_apart_and_stay_in_place() {
    let (_, mut s) = only("groups");
    let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
    let before: Vec<_> = s.slides()[0].elements.iter().map(|el| el.bounds).collect();
    assert_eq!((before[0].x, before[0].w), (60., 160.));
    // Inside of the group.
    s.move_element(0, ids[1], 10., 0.).unwrap();
    let saved = save(&s);
    publish("group-edited.pptx", &zip_up(&saved));
    let again = read(&saved);
    let slide = &again.slides()[0];
    assert_eq!(slide.elements[0].groups.len(), 1);
    assert!((slide.elements[0].bounds.x - 60.).abs() < 0.01);
    assert!((slide.elements[1].bounds.x - before[1].x - 10.).abs() < 0.01);
    s.undo();
    s.ungroup_elements(0, &ids[..2]).unwrap();
    s.group_elements(0, &ids).unwrap();
    let saved = save(&s);
    publish("regrouped.pptx", &zip_up(&saved));
    let again = read(&saved);
    for (i, (el, was)) in again.slides()[0].elements.iter().zip(&before).enumerate() {
        assert_eq!(el.groups.len(), if i < 2 { 1 } else { 2 });
        assert!((el.bounds.x - was.x).abs() < 0.02 && (el.bounds.w - was.w).abs() < 0.02);
    }
    assert!(text(&saved, "ppt/slides/slide1.xml").contains("flipH"));
}

#[test]
fn slides_move_and_go_with_their_sections_and_links() {
    let parts = file(&pages());
    let mut s = read(&parts);
    let table = at("merged table");
    assert_eq!(table, 4, "the first slide links to the fifth");
    s.move_slide(7, 1).unwrap();
    s.add_slide(Some(0), SlideLayoutKind::TitleAndContent, true)
        .unwrap();
    let saved = save(&s);
    publish("sections.pptx", &zip_up(&saved));
    let order = |parts: &Parts| -> (Vec<String>, Vec<String>) {
        let xml = text(parts, "ppt/presentation.xml");
        let ids = |tag: &str| {
            xml.split(tag)
                .skip(1)
                .map(|rest| rest.split('"').nth(1).unwrap().to_owned())
                .collect()
        };
        (ids("<p:sldId "), ids("<p14:sldId "))
    };
    let (slides, sections) = order(&saved);
    assert_eq!(slides.len(), pages().len() + 1);
    assert_eq!(slides, sections, "each slide is in one section, in order");
    assert!(text(&saved, "ppt/slides/slide1.xml").contains("hlinksldjump"));
    assert!(saved["ppt/slides/slide1.xml"] == parts["ppt/slides/slide1.xml"]);

    let gone = s
        .slides()
        .iter()
        .position(|slide| matches!(slide.elements.first(), Some(el) if matches!(el.kind, ElementKind::Table { .. })))
        .unwrap();
    s.delete_slide(gone).unwrap();
    let saved = save(&s);
    publish("deleted.pptx", &zip_up(&saved));
    let (slides, sections) = order(&saved);
    assert_eq!(slides, sections);
    assert!(!saved.contains_key("ppt/slides/slide5.xml"));
    let xml = text(&saved, "ppt/slides/slide1.xml");
    assert!(!xml.contains("hlinksldjump") && xml.contains(r#"r:id="rId2""#));
    read(&saved);
}

/// Not every app takes such a file, so a save does not pass it on.
#[test]
fn a_link_to_a_slide_that_was_never_there_goes_with_a_save() {
    const RELS: &str = "ppt/slides/_rels/slide1.xml.rels";
    let mut parts = file(&pages()[..2]);
    let rels = text(&parts, RELS);
    assert!(rels.contains(r#"Target="slide2.xml""#), "{rels}");
    let rels = rels.replace(r#"Target="slide2.xml""#, r#"Target="slide9.xml""#);
    parts.insert(RELS.into(), rels.into_bytes());
    let mut s = read(&parts);
    for (name, edited) in [
        ("broken-link.pptx", false),
        ("broken-link-edited.pptx", true),
    ] {
        if edited {
            write_text(&mut s, 0, 1, "See the tides now\nالجدول الجديد");
        }
        let saved = save(&s);
        publish(name, &zip_up(&saved));
        assert!(!text(&saved, RELS).contains("slide9"));
        let xml = text(&saved, "ppt/slides/slide1.xml");
        assert!(
            !xml.contains("hlinksldjump") && xml.contains("الجدول"),
            "{xml}"
        );
        assert!(xml.contains(r#"<a:hlinkClick r:id="rId2"/>"#), "{xml}");
    }
}

#[test]
fn a_new_slide_has_the_layout_and_colours_of_the_others() {
    let (_, mut s) = only("gradient");
    let i = s
        .add_slide(Some(0), SlideLayoutKind::TitleAndContent, false)
        .unwrap();
    assert_eq!(s.slides()[i].background, s.slides()[0].background);
    s.set_slide_notes(i, "جديدة".into()).unwrap();
    let saved = save(&s);
    publish("new-slide.pptx", &zip_up(&saved));
    let xml = text(&saved, "ppt/slides/slide2.xml");
    assert!(xml.contains(r#"<p:ph type="title"/>"#) && xml.contains(r#"<p:ph idx="1"/>"#));
    assert!(text(&saved, "ppt/slides/_rels/slide2.xml.rels").contains("slideLayout1.xml"));
    let again = read(&saved);
    assert_eq!(again.slides()[1].notes, "جديدة");
    assert_eq!(again.slides()[1].background, s.slides()[0].background);
}

#[test]
fn notes_change_line_by_line() {
    let (parts, mut s) = only("layout");
    s.set_slide_notes(0, "Welcome\nسطر\nملاحظة".into()).unwrap();
    let saved = save(&s);
    assert_eq!(
        differ(&parts, &saved),
        ["ppt/notesSlides/notesSlide1.xml".to_owned()]
    );
    let xml = text(&saved, "ppt/notesSlides/notesSlide1.xml");
    // The new line looks like the one before it.
    assert_eq!(xml.matches(r#"<a:rPr lang="en-US"/>"#).count(), 3);
    assert_eq!(read(&saved).slides()[0].notes, "Welcome\nسطر\nملاحظة");
}

fn copy(from: &DeckSession, name: &str, slides: bool) -> String {
    let i = at(name);
    if slides {
        from.copy_slides(&[i]).unwrap().html
    } else {
        let ids: Vec<_> = from.slides()[i].elements.iter().map(|el| el.id).collect();
        from.copy_elements(i, &ids).unwrap().html
    }
}

#[test]
fn everything_travels_between_presentations() {
    let from = read(&file(&pages()));
    for (design, name) in [(Design::Keep, "keep"), (Design::Target, "target")] {
        let mut new = blank();
        let mut other = {
            // The same file in other colours.
            let mut parts = file(&pages()[..2]);
            let theme = text(&parts, "ppt/theme/theme1.xml").replace("AA3366", "33AA66");
            parts.insert("ppt/theme/theme1.xml".into(), theme.into_bytes());
            read(&parts)
        };
        for page in pages() {
            for slides in [false, true] {
                let html = copy(&from, page.name, slides);
                for (target, base) in [(&mut new, 0), (&mut other, 1)] {
                    target
                        .paste(base, &html, design)
                        .unwrap_or_else(|e| panic!("{} {name}: {e:#}", page.name));
                }
            }
        }
        for (target, file) in [(new, "new"), (other, "other")] {
            let saved = save(&target);
            publish(&format!("pasted-{name}-{file}.pptx"), &zip_up(&saved));
            let again = read(&saved);
            assert_eq!(again.slide_count(), target.slide_count());
            let charts = saved.keys().filter(|k| k.starts_with("ppt/charts/chart"));
            assert_eq!(charts.count(), 2);
        }
    }
}

#[test]
fn pasted_objects_keep_or_change_their_colours() {
    let from = read(&file(&pages()));
    let html = copy(&from, "connector and style", false);
    let mut parts = file(&pages()[1..2]);
    let theme = text(&parts, "ppt/theme/theme1.xml").replace("AA3366", "33AA66");
    parts.insert("ppt/theme/theme1.xml".into(), theme.into_bytes());
    for (design, color) in [
        (Design::Keep, [0xAA, 0x33, 0x66, 255]),
        (Design::Target, [0x33, 0xAA, 0x66, 255]),
    ] {
        let mut s = read(&parts);
        let Arrived::Objects(ids) = s.paste(0, &html, design).unwrap() else {
            panic!()
        };
        let look = |s: &DeckSession, i: usize| match &s.slides()[0].elements[i].kind {
            ElementKind::Shape { fill, .. } => *fill,
            _ => panic!(),
        };
        assert_eq!(ids.len(), 3);
        assert_eq!(look(&s, 1), Some(color));
        let saved = save(&s);
        assert_eq!(look(&read(&saved), 1), Some(color));
        // The connector still holds on to the two that came with it.
        let xml = text(&saved, "ppt/slides/slide1.xml");
        assert!(xml.contains("stCxn") && xml.contains("endCxn"));
        let masters = saved
            .keys()
            .filter(|k| k.starts_with("ppt/slideMasters/slideMaster"));
        assert_eq!(masters.count(), 1);
    }
}

#[test]
fn a_slide_from_the_same_file_brings_no_second_design() {
    let parts = file(&pages());
    let mut s = read(&parts);
    let html = copy(&s, "gradient", true);
    s.paste(0, &html, Design::Keep).unwrap();
    let saved = save(&s);
    let count = |parts: &Parts, start: &str| parts.keys().filter(|k| k.starts_with(start)).count();
    for start in ["ppt/slideMasters/", "ppt/slideLayouts/", "ppt/theme/"] {
        assert_eq!(count(&saved, start), count(&parts, start));
    }
    assert_eq!(count(&saved, "ppt/slides/slide"), pages().len() + 1);
}

#[test]
fn the_clipboard_has_no_properties_of_the_file() {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let s = read(&file(&pages()));
    let html = copy(&s, "gradient", false);
    let data = html.split(':').nth(1).unwrap().split('"').next().unwrap();
    let parts = unzip(&STANDARD.decode(data).unwrap());
    assert!(!parts.keys().any(|k| k.starts_with("docProps/")));
    assert!(!parts.contains_key("ppt/charts/chart1.xml"));
    assert!(!parts.keys().any(|k| k.contains("notesSlide")));
}

#[test]
fn a_hidden_object_is_never_shown_or_moved() {
    let (_, mut s) = only("hidden and choice");
    let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
    s.move_elements(0, &ids, 20., 0.).unwrap();
    let xml = text(&save(&s), "ppt/slides/slide1.xml");
    let hidden = &xml[..xml.find("AlternateContent").unwrap()];
    assert!(hidden.contains(r#"hidden="1""#) && hidden.contains(r#"x="571500""#));
    // Both versions of the other one moved.
    assert_eq!(xml.matches(r#"x="3048000""#).count(), 2);
    let frame = s.slides()[0].frame(&ids).unwrap();
    assert_eq!(frame, Box2::new(320., 60., 200., 80.));
}

#[test]
fn shapes_without_a_known_outline_can_not_be_made() {
    let mut s = blank();
    let kind = ElementKind::Shape {
        shape: ShapeKind::Other,
        fill: None,
        stroke: None,
        paragraphs: vec![],
    };
    assert!(s.add_element(0, Box2::new(0., 0., 9., 9.), kind).is_err());
    let kind = ElementKind::Kept {
        what: KeptKind::Chart,
        name: String::new(),
        hidden: false,
        stroke: None,
    };
    assert!(s.add_element(0, Box2::new(0., 0., 9., 9.), kind).is_err());
}

#[test]
fn damaged_files_open_or_fail_without_loss() {
    let whole = file(&pages());
    let mut lost = vec![];
    for name in whole.keys() {
        for damage in 0..3 {
            let mut parts = whole.clone();
            match damage {
                0 => {
                    parts.remove(name);
                }
                1 => {
                    let data = parts.get_mut(name).unwrap();
                    data.truncate(data.len() / 2);
                }
                _ => {
                    let data = parts.get_mut(name).unwrap();
                    if let Ok(xml) = std::str::from_utf8(data) {
                        *data = xml.replace("rId2", "rId99").into_bytes();
                    }
                }
            }
            let Ok(deck) = open(&zip_up(&parts)) else {
                continue;
            };
            let Ok((s, false)) = DeckSession::import(&deck, |_| anyhow::bail!("a picture")) else {
                continue;
            };
            if !s.slides().iter().all(EditableSlide::is_kept) {
                continue;
            }
            // What opens for editing can be saved, and loses nothing.
            let saved = match write_pptx_bytes(&s) {
                Ok(saved) => saved,
                Err(e) => {
                    lost.push(format!("{name} with damage {damage}: {e:#}"));
                    continue;
                }
            };
            let mut changed = differ(&parts, &unzip(&saved));
            if damage == 0 {
                // The type of the part that is not there goes as well.
                changed.retain(|part| part != "[Content_Types].xml");
            }
            if name.contains("slideLayout") || name.starts_with("ppt/slides/_rels/") {
                // A slide has to have a layout: it gets one of those left.
                changed.retain(|part| !part.starts_with("ppt/slides/_rels/"));
            }
            if !changed.is_empty() {
                lost.push(format!("{name} with damage {damage}: {changed:?}"));
            }
        }
    }
    assert!(lost.is_empty(), "{lost:#?}");
}

#[test]
fn nested_group_transforms_survive_child_edits() {
    let mut page = pages().into_iter().find(|p| p.name == "groups").unwrap();
    // Put both source groups inside a rotated, vertically flipped parent.
    page.objects = format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="9" name="Outer"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm rot="1800000" flipV="1"><a:off x="1905000" y="952500"/><a:ext cx="5715000" cy="2857500"/><a:chOff x="571500" y="571500"/><a:chExt cx="3810000" cy="1905000"/></a:xfrm></p:grpSpPr>{}</p:grpSp>"#,
        page.objects
            .replace(r#"flipH="1""#, r#"flipH="1" rot="5400000""#)
    );
    let mut s = read(&file(&[page]));
    let slide = &s.slides()[0];
    let ids: Vec<_> = slide.elements.iter().map(|el| el.id).collect();
    assert_eq!(ids.len(), 4);
    assert_eq!(slide.inside(ids[2], &ids), ids[2..]);
    assert_eq!(slide.enclosing(&ids[2..]), ids);
    let child = &slide.elements[2];
    assert!(child.flip.across && child.flip.down);
    assert!((child.rotation_deg - 300.).abs() < 0.01);
    let id = child.id;
    let mut b = child.bounds;
    let sibling = slide.elements[3].bounds;
    b.w += 12.;
    b.h += 6.;
    s.resize_element(0, id, b).unwrap();
    s.move_element(0, id, 17., -8.).unwrap();
    s.set_shape_paint(0, id, Some([10, 20, 30, 255]), None)
        .unwrap();
    s.set_shape_paragraphs(0, id, vec![TextParagraph::plain("شعار", 18., true)])
        .unwrap();
    assert!(s.undo() && s.redo());
    assert_eq!(s.slides()[0].elements[3].bounds, sibling);
    let saved = save(&s);
    let xml = text(&saved, "ppt/slides/slide1.xml");
    assert!(xml.contains(r#"rot="1800000" flipV="1""#));
    assert!(xml.contains(r#"flipH="1" rot="5400000""#));
    assert!(xml.contains("شعار") && xml.to_ascii_lowercase().contains("0a141e"));
    let again = read(&saved);
    assert_eq!(again.slides()[0].elements.len(), 4);
    for (a, b) in s.slides()[0]
        .elements
        .iter()
        .zip(&again.slides()[0].elements)
    {
        assert_eq!(b.groups.len(), 2);
        assert_eq!(a.flip, b.flip);
        assert!((a.rotation_deg - b.rotation_deg).abs() < 0.01);
        let (a, b) = (a.bounds, b.bounds);
        for d in [a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h] {
            assert!(d.abs() < 0.01);
        }
    }
}

#[test]
fn rtl_translation_moves_group_frames_and_keeps_local_coordinates() {
    let (_, mut s) = only("groups");
    let width = s.width();
    let before = s.slides()[0].elements.clone();
    s.mirror_layout().unwrap();
    let saved = save(&s);
    let slide = text(&saved, "ppt/slides/slide1.xml");
    let doc = roxmltree::Document::parse(&slide).unwrap();
    let groups: Vec<_> = doc
        .descendants()
        .filter(|n| n.has_tag_name("grpSp"))
        .collect();
    assert_eq!(groups.len(), 2);
    for group in groups {
        let off = group.descendants().find(|n| n.has_tag_name("off")).unwrap();
        let x = off.attribute("x").unwrap().parse::<f32>().unwrap() / 9525.;
        assert!((x - (width - 460.)).abs() < 0.01);
    }
    let again = read(&saved);
    for (el, old) in again.slides()[0].elements.iter().zip(before) {
        assert_eq!(el.flip, old.flip);
        assert!((el.bounds.x - old.bounds.x - (width - 520.)).abs() < 0.01);
        assert_eq!(el.bounds.y, old.bounds.y);
    }
}

#[test]
fn named_layout_creates_editable_placeholders_that_follow_the_master() {
    let (mut parts, _) = only("layout");
    let path = "ppt/slideLayouts/slideLayout1.xml";
    let layout = text(&parts, path)
        .replace("Title and Content", "Harbour")
        .replace("idx=\"1\"", "type=\"body\" idx=\"7\"");
    parts.insert(path.into(), layout.into_bytes());
    let mut s = read(&parts);
    assert_eq!(s.layout_names().unwrap(), ["Harbour", "Blank"]);
    let i = s.add_from_layout(0, 0, true).unwrap();
    assert_eq!(s.slides()[i].elements.len(), 2);
    assert!(lines(&s, i, 0)[0].rtl);
    assert!(s.slides()[i].elements[0].is_title());
    write_text(&mut s, i, 0, "New heading");
    let saved = save(&s);
    let xml = text(&saved, "ppt/slides/slide2.xml");
    assert!(xml.contains("New heading") && xml.contains(r#"<p:ph type="title"/>"#));
    assert!(xml.contains(r#"<p:ph type="body" idx="7"/>"#));
    assert!(!xml.contains("srgbClr") && !xml.contains("typeface=") && !xml.contains("<a:xfrm"));
    assert!(text(&saved, "ppt/slides/_rels/slide2.xml.rels").contains("slideLayout1.xml"));
    assert_eq!(lines(&read(&saved), 1, 0)[0].plain_text(), "New heading");
    assert!(s.undo()); // text
    assert!(s.undo()); // insertion
    assert_eq!(s.slide_count(), 1);
    assert!(s.redo());
    assert_eq!(s.slide_count(), 2);
}

#[test]
fn rtl_design_and_theme_references_survive_a_title_edit() {
    let (mut parts, _) = only("layout");
    let mut replace = |path: &str, from: &str, to: &str| {
        let xml = text(&parts, path);
        assert!(xml.contains(from));
        parts.insert(path.into(), xml.replace(from, to).into_bytes());
    };
    replace(
        "ppt/slideMasters/slideMaster1.xml",
        r#"algn="l""#,
        r#"rtl="1" algn="r""#,
    );
    replace(
        "ppt/theme/theme1.xml",
        r#"<a:cs typeface=""/>"#,
        r#"<a:cs typeface=""/><a:font script="Arab" typeface="Amiri"/>"#,
    );
    let slide = "ppt/slides/slide1.xml";
    let colour = r#"<a:schemeClr val="accent1"><a:tint val="80000"/><a:shade val="90000"/><a:lumMod val="60000"/><a:lumOff val="20000"/></a:schemeClr>"#;
    for (word, font) in [("Spring results", "mj"), (" today", "mn")] {
        replace(
            slide,
            &format!(r#"<a:rPr lang="en-US"/><a:t>{word}"#),
            &format!(
                r#"<a:rPr lang="en-US"><a:solidFill>{colour}</a:solidFill><a:latin typeface="+{font}-lt"/><a:cs typeface="+{font}-cs"/></a:rPr><a:t>{word}"#
            ),
        );
    }
    replace(
        "ppt/presentation.xml",
        "<p:sldIdLst>",
        r#"<p:handoutMasterIdLst><p:handoutMasterId r:id="hand"/></p:handoutMasterIdLst><p:sldIdLst>"#,
    );
    replace(
        "ppt/_rels/presentation.xml.rels",
        "</Relationships>",
        r#"<Relationship Id="hand" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/handoutMaster" Target="handoutMasters/handoutMaster1.xml"/></Relationships>"#,
    );
    replace(
        "[Content_Types].xml",
        "</Types>",
        r#"<Override PartName="/ppt/handoutMasters/handoutMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.handoutMaster+xml"/></Types>"#,
    );
    let handout = text(&parts, "ppt/notesMasters/notesMaster1.xml")
        .replace("p:notesMaster", "p:handoutMaster");
    parts.insert(
        "ppt/handoutMasters/handoutMaster1.xml".into(),
        handout.into_bytes(),
    );
    parts.insert(
        "ppt/handoutMasters/_rels/handoutMaster1.xml.rels".into(),
        parts["ppt/notesMasters/_rels/notesMaster1.xml.rels"].clone(),
    );
    let mut s = read(&parts);
    write_text(&mut s, 0, 0, "Spring results 2");
    let saved = save(&s);
    assert_eq!(differ(&parts, &saved), [slide.to_owned()]);
    let xml = text(&saved, slide);
    for token in [
        colour,
        "+mj-lt",
        "+mn-lt",
        "+mj-cs",
        "+mn-cs",
        r#"<p:ph type="title"/>"#,
        r#"<p:ph idx="1"/>"#,
    ] {
        assert!(xml.contains(token), "{token}");
    }
    // Substitute only the theme, as PowerPoint does when switching designs.
    let theme = "ppt/theme/theme1.xml";
    let changed = text(&saved, theme)
        .replace("AA3366", "0088FF")
        .replace("DejaVu Sans", "Aptos")
        .replace("Amiri", "Tahoma");
    let mut switched = saved;
    switched.insert(theme.into(), changed.into_bytes());
    let again = read(&switched);
    let before = &lines(&s, 0, 0)[0].runs[0];
    let after = &lines(&again, 0, 0)[0].runs[0];
    assert_ne!(before.color, after.color);
    assert_ne!(before.font, after.font);
}

#[test]
fn starter_titles_keep_their_role_when_copied_and_edited() {
    let mut s = blank();
    let i = s.add_slide(None, SlideLayoutKind::Title, false).unwrap();
    write_text(&mut s, i, 0, "Quarterly results");
    let title = s.slides()[i].elements[0].id;
    s.duplicate_elements(i, &[title]).unwrap();
    assert!(s.slides()[i].elements[0].is_title());
    assert_eq!(
        s.slides()[i]
            .elements
            .iter()
            .filter(|el| el.is_title())
            .count(),
        1
    );
    let saved = save(&s);
    let xml = text(&saved, "ppt/slides/slide2.xml");
    assert_eq!(xml.matches(r#"<p:ph type="ctrTitle"/>"#).count(), 1);
    assert!(xml.contains(r#"<p:ph type="subTitle" idx="1"/>"#));
    assert_eq!(
        lines(&read(&saved), i, 0)[0].plain_text(),
        "Quarterly results"
    );
}

#[test]
fn alternate_slide_prefix_preserves_effects_when_editing_a_neighbor() {
    let effect = shape(
        2,
        [10, 10, 120, 60],
        r#"<a:effectLst><a:blur rad="9525"/><a:glow rad="12700"><a:srgbClr val="ABCDEF"/></a:glow></a:effectLst>"#,
        "",
    );
    let mut parts = file(&[Page {
        objects: effect.clone() + &shape(3, [10, 100, 120, 60], "", &samples::line("Before")),
        ..Default::default()
    }]);
    let path = "ppt/slides/slide1.xml";
    let xml = text(&parts, path)
        .replace("xmlns:p=", "xmlns:q=")
        .replace("<p:", "<q:")
        .replace("</p:", "</q:");
    parts.insert(path.into(), xml.into_bytes());
    let mut s = read(&parts);
    assert!(
        s.slides()[0].elements[0]
            .read_only_content()
            .eq([KeptKind::Effect])
    );
    write_text(&mut s, 0, 1, "After");
    let saved = save(&s);
    let xml = text(&saved, path);
    assert!(xml.contains(&effect.replace("p:", "q:")) && xml.contains("After"));
    assert_eq!(read(&saved).slides()[0].elements.len(), 2);
}

#[test]
fn mixed_slide_without_layout_keeps_frames_and_editable_arabic_text() {
    for master in [true, false] {
        check_mixed_slide(master);
    }
}

fn check_mixed_slide(master: bool) {
    let frames = [
        samples::frame(3, "Chart", [20, 120, 200, 80], "chart", "<a:chart/>"),
        samples::frame(4, "Diagram", [240, 120, 200, 80], "diagram", "<a:relIds/>"),
        samples::frame(5, "Sheet", [460, 120, 200, 80], "ole", "<p:oleObj/>"),
        samples::frame(6, "Model", [680, 120, 200, 80], "model", "<a:model3d/>"),
    ];
    let title = shape(
        2,
        [20, 20, 400, 80],
        "",
        r#"<a:p><a:pPr rtl="1"/><a:r><a:t>عنوان</a:t></a:r></a:p>"#,
    );
    let mut parts = file(&[Page {
        objects: title + &frames.concat(),
        ..Default::default()
    }]);
    assert!(parts.remove("ppt/slides/_rels/slide1.xml.rels").is_some());
    if !master {
        let rels = "ppt/_rels/presentation.xml.rels";
        let xml = text(&parts, rels).replace("relationships/slideMaster", "relationships/unused");
        parts.insert(rels.into(), xml.into_bytes());
    }
    let mut session = read(&parts);
    let items = &session.slides()[0].elements;
    assert_eq!(items.len(), 5);
    for (el, expected) in items[1..].iter().zip([
        KeptKind::Chart,
        KeptKind::Diagram,
        KeptKind::Ole,
        KeptKind::Model,
    ]) {
        assert!(matches!(el.kind, ElementKind::Kept { what, .. } if what == expected));
    }
    write_text(&mut session, 0, 0, "عنوان جديد");
    let saved = save(&session);
    let xml = text(&saved, "ppt/slides/slide1.xml");
    assert!(xml.contains("عنوان جديد") && xml.contains(r#"rtl="1""#));
    for frame in frames {
        assert!(xml.contains(&frame));
    }
    assert_eq!(read(&saved).slides()[0].elements.len(), 5);
}

#[test]
fn outline_has_a_body_even_when_the_file_only_offers_a_title() {
    let (mut parts, _) = only("gradient");
    let path = "ppt/slideLayouts/slideLayout1.xml";
    let layout = text(&parts, path)
        .replace(r#"type="obj""#, r#"type="titleOnly""#)
        .replace(r#"<p:ph idx="1"/>"#, r#"<p:ph type="ftr" idx="12"/>"#);
    parts.insert(path.into(), layout.into_bytes());
    let mut deck = read(&parts);
    deck.insert_outline(0, b"Heading\n\tPoint", false).unwrap();
    let again = read(&save(&deck));
    assert_eq!(lines(&again, 1, 0)[0].plain_text(), "Heading");
    assert_eq!(lines(&again, 1, 1)[0].plain_text(), "Point");
    let at = deck.add_from_layout(1, 0, false).unwrap();
    assert_eq!(deck.slides()[at].elements.len(), 1);
}

#[test]
fn default_slides_end_with_the_common_slide_data() {
    let mut deck = blank();
    for layout in [SlideLayoutKind::Blank, SlideLayoutKind::TitleAndContent] {
        deck.apply_layout(&[0], layout, false).unwrap();
        let parts = save(&deck);
        assert!(text(&parts, "ppt/slides/slide1.xml").ends_with("</p:cSld></p:sld>"));
    }
}

#[test]
fn apply_named_layout_rebinds_existing_text_and_undo_restores_the_source() {
    let (mut parts, _) = only("layout");
    let path = "ppt/slideLayouts/slideLayout1.xml";
    let layout = text(&parts, path).replace(r#"idx="1""#, r#"type="body" idx="7""#);
    parts.insert(path.into(), layout.into_bytes());
    let mut deck = read(&parts);
    let id = deck.slides()[0].elements[0].id;
    deck.move_element(0, id, 32., 48.).unwrap();
    let before = deck.slides().to_vec();
    deck.apply_from_layout(&[0], 0, true).unwrap();
    let after = deck.slides().to_vec();
    assert_ne!(after[0].elements[0].bounds, before[0].elements[0].bounds);
    assert_eq!(after[0].elements[1].kind, before[0].elements[1].kind);
    assert!(deck.undo());
    assert_eq!(deck.slides(), before);
    assert!(deck.redo());
    assert_eq!(deck.slides(), after);
    let saved = save(&deck);
    let xml = text(&saved, "ppt/slides/slide1.xml");
    assert!(xml.contains(r#"<p:ph type="body" idx="7"/>"#));
    assert!(!xml.contains("<a:xfrm"));
    let again = read(&saved);
    assert_eq!(again.slides()[0].notes, before[0].notes);
    assert!(lines(&again, 0, 1)[0].runs[1].bold);
    assert!(lines(&again, 0, 1)[1].rtl);
    assert_eq!(lines(&again, 0, 1)[1].plain_text(), "الجدول");
    deck.apply_from_layout(&[0], 1, false).unwrap();
    let blank = save(&deck);
    assert!(text(&blank, "ppt/slides/_rels/slide1.xml.rels").contains("slideLayout2.xml"));
    assert!(!text(&blank, "ppt/slides/slide1.xml").contains("<p:ph"));
    let again = read(&blank);
    assert_eq!(lines(&again, 0, 0)[0].plain_text(), "Spring results");
    assert_eq!(lines(&again, 0, 1)[1].plain_text(), "الجدول");
}

#[test]
fn applying_to_several_slides_keeps_extra_content_in_both_formats() {
    let mut deck = blank();
    deck.add_slide(None, SlideLayoutKind::TwoContent, true)
        .unwrap();
    deck.add_slide(None, SlideLayoutKind::TwoContent, false)
        .unwrap();
    write_text(&mut deck, 1, 2, "تفاصيل");
    write_text(&mut deck, 2, 2, "Details");
    deck.set_slide_notes(1, "ملاحظات".into()).unwrap();
    let before = deck.slides().to_vec();
    assert!(
        deck.apply_layout(&[1, 99], SlideLayoutKind::Blank, false)
            .is_err()
    );
    assert_eq!(deck.slides(), before);
    deck.apply_layout(&[1, 2], SlideLayoutKind::TitleOnly, false)
        .unwrap();
    let after = deck.slides().to_vec();
    assert_eq!(before[0], after[0]);
    assert!(deck.undo());
    assert_eq!(deck.slides(), before);
    assert!(deck.redo());
    assert_eq!(deck.slides(), after);
    for bytes in [
        write_pptx_bytes(&deck).unwrap(),
        shara2e7_core::write::write_odp_bytes(&deck, None).unwrap(),
    ] {
        let (mut reopened, flat) =
            DeckSession::import(&open(&bytes).unwrap(), |_| panic!("unexpected raster")).unwrap();
        assert!(!flat);
        assert_eq!(reopened.slides()[1].notes, "ملاحظات");
        for (i, rtl, text) in [(1, true, "تفاصيل"), (2, false, "Details")] {
            assert!(reopened.slides()[i].elements[0].is_title());
            assert_eq!(lines(&reopened, i, 2)[0].rtl, rtl);
            assert_eq!(lines(&reopened, i, 2)[0].plain_text(), text);
            let b = reopened.slides()[i].elements[2].bounds;
            let old = before[i].elements[2].bounds;
            assert!((b.x - old.x).abs() < 0.1 && (b.w - old.w).abs() < 0.1);
        }
        reopened
            .apply_layout(&[1, 2], SlideLayoutKind::Blank, false)
            .unwrap();
        assert_eq!(reopened.slides()[1].elements.len(), 3);
    }
}

#[test]
fn picture_and_table_placeholders_keep_their_payload_when_repositioned() {
    for name in ["recoloured picture", "merged table"] {
        let (mut parts, _) = only(name);
        let path = "ppt/slides/slide1.xml";
        let xml = text(&parts, path)
            .replace(
                "<p:nvPr/></p:nvPicPr>",
                r#"<p:nvPr><p:ph idx="1"/></p:nvPr></p:nvPicPr>"#,
            )
            .replace(
                "<p:nvPr/></p:nvGraphicFramePr>",
                r#"<p:nvPr><p:ph idx="1"/></p:nvPr></p:nvGraphicFramePr>"#,
            );
        parts.insert(path.into(), xml.into_bytes());
        let mut deck = read(&parts);
        let old = deck.slides()[0].elements[0].clone();
        deck.apply_from_layout(&[0], 0, false).unwrap();
        let moved = deck.slides()[0].element(old.id).unwrap();
        let check_payload = |kind: &ElementKind| match (&old.kind, kind) {
            (ElementKind::Table { rows, .. }, ElementKind::Table { rows: next, .. }) => {
                assert_eq!(rows.len(), next.len());
                for (a, b) in rows.iter().zip(next) {
                    assert_eq!(a.cells, b.cells);
                }
            }
            (ElementKind::Image { .. }, ElementKind::Image { .. }) => assert_eq!(kind, &old.kind),
            _ => panic!("missing picture or table"),
        };
        check_payload(&moved.kind);
        assert_ne!(moved.bounds, old.bounds);
        let saved = save(&deck);
        assert_eq!(text(&saved, path).matches("<p:ph").count(), 2);
        let again = read(&saved);
        assert_eq!(again.slides()[0].elements.len(), 2);
        check_payload(&again.slides()[0].elements[1].kind);
    }
}

#[test]
fn comparison_uses_both_columns_and_leaves_free_objects_alone() {
    let mut deck = DeckSession::new_with_layout(
        SlideAspect::Widescreen16x9,
        SlideLayoutKind::TwoContent,
        true,
    )
    .unwrap();
    let loose = deck.slides()[0].elements[1].clone();
    let id = deck.add_element(0, loose.bounds, loose.kind).unwrap();
    let original = deck.slides()[0].clone();
    deck.apply_layout(&[0], SlideLayoutKind::Comparison, false)
        .unwrap();
    let slide = &deck.slides()[0];
    assert_eq!(slide.elements.len(), 6);
    assert_eq!(slide.element(id), original.element(id));
    let right = slide.element(original.elements[1].id).unwrap();
    let left = slide.element(original.elements[2].id).unwrap();
    assert!(right.bounds.x > left.bounds.x && right.bounds.y == left.bounds.y);
    assert_eq!(right.kind, original.elements[1].kind);
    deck.apply_layout(&[0], SlideLayoutKind::Blank, false)
        .unwrap();
    assert_eq!(deck.slides()[0].elements.len(), 6);
    assert_eq!(deck.slides()[0].element(id), original.element(id));
}

#[test]
fn changing_layout_preserves_explicit_fills_and_follows_inherited_backgrounds() {
    use shara2e7_core::edit::Background;
    let (mut parts, _) = only("layout");
    let path = "ppt/slideLayouts/slideLayout2.xml";
    let xml=text(&parts,path).replace("<p:spTree>",r#"<p:bg><p:bgPr><a:solidFill><a:srgbClr val="123456"/></a:solidFill></p:bgPr></p:bg><p:spTree>"#);
    parts.insert(path.into(), xml.into_bytes());
    let mut session = read(&parts);
    session.duplicate_slide(0).unwrap();
    let fill = Background::Pattern {
        preset: 0,
        foreground: [0, 0, 0, 255],
        background: session.slides()[0].background,
    };
    session.set_background(1, fill.clone(), false).unwrap();
    session.hide_background_graphics(1, true, false).unwrap();
    session.apply_from_layout(&[0, 1], 1, false).unwrap();
    let saved = save(&session);
    assert!(!text(&saved, "ppt/slides/slide1.xml").contains("<p:bg>"));
    let again = read(&saved);
    assert_eq!(again.slides()[0].background, [0x12, 0x34, 0x56, 255]);
    assert_eq!(again.slides()[1].background_fill.as_ref(), Some(&fill));
    assert!(again.slides()[1].hide_master_graphics);
}

#[test]
fn chart_labels_survive_mixed_replace_all() {
    let (mut parts, _) = only("chart");
    let key = "ppt/charts/chart1.xml";
    let xml=String::from_utf8(parts[key].clone()).unwrap()
        .replace("<c:ser>",r#"<c:ser><c:tx><c:v>Port</c:v></c:tx><c:cat><c:strRef><c:f>Port!A1</c:f><c:strCache><c:pt idx="0"><c:v>Port</c:v></c:pt></c:strCache></c:strRef></c:cat><c:dLbls><c:dLbl><c:tx><c:v>Port</c:v></c:tx></c:dLbl></c:dLbls>"#)
        .replace("<c:catAx>","<c:catAx><c:title><c:tx><c:rich><a:p><a:r><a:t>Po</a:t></a:r><a:r><a:t>rt</a:t></a:r></a:p></c:rich></c:tx></c:title>");
    parts.insert(key.into(), xml.into_bytes());
    let mut s = read(&parts);
    s.set_slide_notes(0, "Port".into()).unwrap();
    let find = shara2e7_core::find::Find {
        text: "port".into(),
        ..Default::default()
    };
    assert_eq!(s.find(&find).len(), 5);
    assert_eq!(s.replace_all(&find, "Dock").unwrap(), 1);
    let saved = save(&s);
    assert_eq!(saved[key], parts[key]);
    assert_eq!(read(&saved).find(&find).len(), 4);
}

#[test]
fn a_flattened_slide_retains_the_original_text_position() {
    let mut page = pages().into_iter().find(|p| p.name == "chart").unwrap();
    page.objects += &shape(7, [80, 90, 200, 70], "", &samples::line("أَح\u{200f}مد"));
    let parts = file(&[page]);
    let deck = open(&zip_up(&parts)).unwrap();
    let (mut s, flat) = DeckSession::import_apart(&deck, |_| Ok(samples::png(1))).unwrap();
    assert!(flat);
    let find = shara2e7_core::find::Find {
        text: "احمد".into(),
        ..Default::default()
    };
    let hits = s.find(&find);
    assert_eq!(hits.len(), 1);
    let b = s.read_only_area(&hits[0]).unwrap();
    assert!((b.x - 80.).abs() < 0.1 && (b.y - 90.).abs() < 0.1);
    assert_eq!(s.replace_all(&find, "new").unwrap(), 0);
    assert_eq!(s.find(&find), hits);
}

#[test]
fn embedded_preview_and_workbook_survive_an_edit_without_activation() {
    let object = samples::frame(
        2,
        "Workbook",
        [60, 50, 240, 160],
        "ole",
        r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice Requires="p"><p:oleObj r:id="rId2" progId="Excel.Sheet.12"><p:embed/><p:pic><p:blipFill><a:blip r:embed="missing"/></p:blipFill></p:pic></p:oleObj></mc:Choice><mc:Fallback><p:pic><p:blipFill><a:blip r:embed="rId3"/><a:stretch/></p:blipFill></p:pic></mc:Fallback></mc:AlternateContent>"#,
    );
    let mut parts = file(&[Page {
        objects: object,
        links: vec![
            ("package", "../embeddings/Sheet.xlsx".into(), false),
            ("image", "../media/image1.png".into(), false),
        ],
        ..Default::default()
    }]);
    let key = "ppt/embeddings/Sheet.xlsx";
    let bytes = zip_up(&Parts::from([(
        "xl/workbook.xml".into(),
        b"<workbook/>".to_vec(),
    )]));
    parts.insert(key.into(), bytes.clone());
    let types=text(&parts,"[Content_Types].xml").replace("</Types>",r#"<Default Extension="xlsx" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"/></Types>"#);
    parts.insert("[Content_Types].xml".into(), types.into_bytes());
    let deck = open(&zip_up(&parts)).unwrap();
    let page = deck.slide(0).unwrap();
    assert!(!page.skipped_object && page.page.links.is_empty());
    assert!(page.page.items.iter().any(|item|matches!(item,shara2e7_core::Item::Shape(s) if matches!(s.fill,Some(shara2e7_core::Fill::Image{..})))));
    let mut s = read(&parts);
    let el = &s.slides()[0].elements[0];
    let (name, contents) = el.embedded_file().unwrap();
    assert_eq!(contents.as_ref(), bytes.as_slice());
    assert_eq!(name, "attachment.xlsx");
    let id = el.id;
    s.move_element(0, id, 8., 8.).unwrap();
    let saved = save(&s);
    assert_eq!(saved[key], bytes);
    assert_eq!(
        read(&saved).slides()[0].elements[0]
            .embedded_file()
            .unwrap()
            .1,
        contents
    );
}

#[test]
fn native_math_can_be_edited_next_to_ordinary_text() {
    use shara2e7_core::edit::TextRun;
    let mut s = blank();
    let mut p = TextParagraph::plain("قيمة ", 24., true);
    p.runs
        .push(TextRun::equation(r"\frac{س^2}{\sqrt{٤}}", 24., true).unwrap());
    s.add_element(
        0,
        Box2::new(10., 10., 600., 200.),
        ElementKind::Shape {
            shape: ShapeKind::TextBox,
            fill: None,
            stroke: None,
            paragraphs: vec![p],
        },
    )
    .unwrap();
    let parts = save(&s);
    let path = "ppt/slides/slide1.xml";
    let xml = text(&parts, path);
    for tag in [
        "<a14:m ",
        "<m:oMathPara>",
        "<m:sSup>",
        "<m:f>",
        "<m:rad>",
        "<a:rtl ",
        "قيمة",
    ] {
        assert!(xml.contains(tag), "{tag}");
    }
    let mut reopened = read(&parts);
    assert_eq!(save(&reopened)[path], parts[path]);
    let el = &reopened.slides()[0].elements[0];
    let ElementKind::Shape { paragraphs, .. } = &el.kind else {
        panic!("missing math")
    };
    assert_eq!(paragraphs[0].runs[1].equation_rtl(), Some(true));
    let mut changed = paragraphs.clone();
    changed[0].runs[1] = TextRun::equation("س/٢", 24., true).unwrap();
    let id = el.id;
    reopened.set_shape_paragraphs(0, id, changed).unwrap();
    let xml = text(&save(&reopened), path);
    assert_eq!(xml.matches("<a14:m ").count(), 1);
    assert!(xml.contains("قيمة") && xml.contains("<m:t>٢</m:t>"));
    assert!(!xml.contains("<m:rad>"));
    assert!(TextRun::equation(r"\frac{", 22., false).is_none());
}

#[test]
fn ink_roundtrip_split_erase_convert_and_history() {
    use shara2e7_core::edit::InkStroke;
    let mut s = blank();
    let stroke = InkStroke::pen(vec![(300., 120.), (50., 120.)], true, 0, 960.);
    s.draw_ink(0, stroke).unwrap();
    let parts = save(&s);
    let path = "ppt/slides/slide1.xml";
    let ink = "ppt/ink/ink1.xml";
    assert!(text(&parts, path).contains("<p:contentPart "));
    assert!(text(&parts, ink).contains("<trace "));
    assert!(!text(&parts, path).contains("<p:pic>"));
    let mut reopened = read(&parts);
    assert_eq!(save(&reopened)[ink], parts[ink]);
    assert_eq!(
        reopened.slides()[0].elements[0].ink_strokes()[0].color[3],
        110
    );
    reopened
        .erase_ink(0, &[(170., 80.), (170., 160.)], false)
        .unwrap();
    assert_eq!(reopened.slides()[0].elements.len(), 2);
    assert!(reopened.undo());
    assert_eq!(reopened.slides()[0].elements.len(), 1);
    assert!(reopened.redo());
    reopened.erase_ink(0, &[(75., 120.)], true).unwrap();
    assert_eq!(reopened.slides()[0].elements.len(), 1);
    let id = reopened.slides()[0].elements[0].id;
    reopened.ink_to_shape(0, id).unwrap();
    assert!(text(&save(&reopened), path).contains(r#"prst="line""#));
    assert!(reopened.undo());
    assert_eq!(reopened.slides()[0].elements[0].ink_strokes().len(), 1);
}

#[test]
fn ink_and_equations_animate_like_other_objects() {
    use shara2e7_core::edit::{Effect, InkStroke, TextRun};
    let mut s = blank();
    let stroke = InkStroke::pen(vec![(300., 120.), (50., 120.)], false, 0, 960.);
    s.draw_ink(0, stroke).unwrap();
    let mut p = TextParagraph::plain("I ", 24., false);
    p.runs.push(TextRun::equation("a/2", 24., false).unwrap());
    s.add_element(
        0,
        Box2::new(10., 200., 600., 200.),
        ElementKind::Shape {
            shape: ShapeKind::TextBox,
            fill: None,
            stroke: Some(([0, 0, 0, 255], 2.)),
            paragraphs: vec![p],
        },
    )
    .unwrap();
    let effects = s.slides()[0]
        .elements
        .iter()
        .map(|el| Effect {
            target: el.id,
            kind: 1,
            ms: 400,
            ..Default::default()
        })
        .collect();
    s.set_effects(0, effects).unwrap();
    let deck = s.to_deck().unwrap();
    let page = deck.slide(0).unwrap();
    let motion = deck.motion(0);
    assert_eq!(motion.effects.len(), 2);
    for step in 0..=2 {
        let frame = motion.frame(&page, step);
        let shown = frame.shape_items.iter().filter(|v| !v.items.is_empty());
        assert_eq!((frame.shape_items.len(), shown.count()), (2, step));
    }
}
