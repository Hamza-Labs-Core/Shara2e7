// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! Groups, tables and charts on a master and on a layout. They can be found, moved,
//! named and removed as a whole, and both kinds of files keep all they are made of.
use samples::{Page, Parts, deck, frame, line, png, shape, text, unzip, zip_up};
use shara2e7_core::{
    Fill, Item, Slide,
    edit::{DeckSession, DesignEdit, DesignObject, ElementKind, MasterDesign, SlideAspect},
    open,
    write::{
        OdpFormat, odp_design_losses, odp_rewrites, write_odp_bytes, write_odp_format_bytes,
        write_pptx_bytes,
    },
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const MASTER: &str = "ppt/slideMasters/slideMaster1.xml";
const LAYOUT: &str = "ppt/slideLayouts/slideLayout2.xml";
const LAYOUT_RELS: &str = "ppt/slideLayouts/_rels/slideLayout2.xml.rels";
const THEME: &str = "ppt/theme/theme1.xml";
const THEME_RELS: &str = "ppt/theme/_rels/theme1.xml.rels";
const CHART: &str = "ppt/charts/chart1.xml";
const CHART_RELS: &str = "ppt/charts/_rels/chart1.xml.rels";
const URI: &str = "http://schemas.openxmlformats.org/drawingml/2006";
const SLIDES: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn read(bytes: &[u8]) -> DeckSession {
    let deck = open(bytes).unwrap();
    DeckSession::import(&deck, |_| panic!("a slide became a picture"))
        .unwrap()
        .0
}

/// As above, but what only the viewer can draw becomes a picture.
fn read_drawn(bytes: &[u8]) -> [DeckSession; 2] {
    let deck = open(bytes).unwrap();
    [
        DeckSession::import(&deck, |_| Ok(png(3))).unwrap().0,
        DeckSession::import_apart(&deck, |_| Ok(png(3))).unwrap().0,
    ]
}

/// How many objects with this name are on the first slide itself.
fn on_slide(s: &DeckSession, name: &str) -> usize {
    let slide = &s.slides()[0];
    let info = slide
        .elements
        .iter()
        .filter_map(|el| slide.object_info(&[el.id]));
    info.filter(|info| info.name.as_deref() == Some(name))
        .count()
}

/// Move the group, for the designs to be part of an OpenDocument file.
fn edited(parts: &Parts) -> DeckSession {
    let mut s = read(&zip_up(parts));
    let designs = s.designs().unwrap();
    let (design, crest) = object(&designs, "Crest");
    let mut crest = crest.clone();
    crest.bounds = [100., 40., 400., 50.];
    s.edit_design(&design.path, DesignEdit::Put(crest)).unwrap();
    s
}

fn into_tree(parts: &mut Parts, path: &str, art: &str) {
    let xml = text(parts, path).replacen("</p:spTree>", &format!("{art}</p:spTree>"), 1);
    parts.insert(path.into(), xml.into_bytes());
}

/// How many elements with this name the XML parts of a folder have, whatever their prefix.
fn count(parts: &Parts, folder: &str, (uri, name): (&str, &str)) -> usize {
    let parts = parts.iter().filter(|(path, _)| path.starts_with(folder));
    let parts = parts.filter(|(path, _)| path.ends_with(".xml"));
    parts
        .map(|(_, xml)| {
            let doc = roxmltree::Document::parse(std::str::from_utf8(xml).unwrap()).unwrap();
            let all = doc.descendants();
            all.filter(|n| n.has_tag_name((uri, name))).count()
        })
        .sum()
}

/// The three objects of [`file`] are in the designs once each, and not on the slide.
fn has_whole(s: &DeckSession, what: &str) {
    let designs = s.designs().unwrap();
    for (name, kind) in [("Crest", "group"), ("Legend", "table"), ("Share", "chart")] {
        let all = designs.iter().flat_map(|d| &d.objects);
        let kinds: Vec<_> = all.filter(|o| o.name == name).map(|o| &o.kind).collect();
        assert_eq!(kinds, [kind], "{what}: {name}");
        assert_eq!(on_slide(s, name), 0, "{what}: {name}");
    }
}

/// The slide shows them as they are drawn, for the designs did not come back whole.
fn has_drawn(bytes: &[u8], what: &str) {
    for s in read_drawn(bytes) {
        for name in ["Crest", "Legend", "Share"] {
            assert_eq!(on_slide(&s, name), 1, "{what}: {name}");
        }
        // The chart is still one, and where the layout has it.
        let slide = &s.slides()[0];
        let named = |id| slide.object_info(&[id]).and_then(|info| info.name);
        let share = slide
            .elements
            .iter()
            .find(|el| named(el.id).as_deref() == Some("Share"))
            .unwrap();
        assert!(matches!(share.kind, ElementKind::Chart(_)), "{what}");
        let b = share.bounds;
        let off = [b.x - 500., b.y - 300., b.w - 200., b.h - 150.];
        assert!(off.iter().all(|v| v.abs() < 0.5), "{what}: {b:?}");
    }
}

fn sources(parts: &Parts) -> Vec<&String> {
    let all = parts.keys();
    all.filter(|path| path.starts_with("Shara2e7/design"))
        .collect()
}

/// A group and a table on the master, a chart on the layout of the only slide.
fn file() -> Parts {
    // The slide leads to a chart, for the file to have a part for it.
    let page = Page {
        name: "plain",
        objects: shape(2, [60, 60, 300, 200], "", &line("Riders")),
        links: vec![("chart", "../charts/chart1.xml".into(), false)],
        ..Default::default()
    };
    let mut parts = deck(&write_pptx_bytes(&blank()).unwrap(), &[page]);
    let fill = r#"<a:solidFill><a:schemeClr val="accent3"/></a:solidFill>"#;
    // The group shows its children at half their size.
    let group = format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="20" name="Crest"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="6667500" y="190500"/><a:ext cx="1905000" cy="952500"/><a:chOff x="0" y="0"/><a:chExt cx="3810000" cy="1905000"/></a:xfrm></p:grpSpPr>{}{}</p:grpSp>"#,
        shape(21, [0, 0, 200, 200], fill, &line("Harbour")),
        shape(
            22,
            [200, 0, 200, 200],
            r#"<a:prstGeom prst="star5"><a:avLst/></a:prstGeom>"#,
            ""
        ),
    );
    let cell = |text: &str| {
        format!(
            r#"<a:tc><a:txBody><a:bodyPr/><a:lstStyle/>{}</a:txBody><a:tcPr/></a:tc>"#,
            line(text)
        )
    };
    let table = format!(
        r#"<a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="952500"/><a:gridCol w="1905000"/></a:tblGrid><a:tr h="381000">{}{}</a:tr></a:tbl>"#,
        cell("Pier"),
        cell("North")
    );
    let table = frame(
        30,
        "Legend",
        [40, 480, 300, 40],
        &format!("{URI}/table"),
        &table,
    );
    into_tree(&mut parts, MASTER, &(group + &table));
    let share = frame(
        40,
        "Share",
        [500, 300, 200, 150],
        &format!("{URI}/chart"),
        &format!(r#"<c:chart xmlns:c="{URI}/chart" r:id="rId9"/>"#),
    );
    into_tree(&mut parts, LAYOUT, &share);
    let rels = text(&parts, LAYOUT_RELS).replace(
        "</Relationships>",
        r#"<Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/></Relationships>"#,
    );
    parts.insert(LAYOUT_RELS.into(), rels.into_bytes());
    parts
}

fn object<'a>(designs: &'a [MasterDesign], name: &str) -> (&'a MasterDesign, &'a DesignObject) {
    designs
        .iter()
        .find_map(|d| Some((d, d.objects.iter().find(|o| o.name == name)?)))
        .unwrap_or_else(|| panic!("no {name} in {designs:?}"))
}

fn close(got: [f32; 4], want: [f32; 4], what: &str) {
    for (a, b) in got.into_iter().zip(want) {
        assert!((a - b).abs() < 0.2, "{what}: {got:?}, not {want:?}");
    }
}

#[test]
fn composed_objects_are_listed_and_found_at_a_point() {
    let s = read(&zip_up(&file()));
    let designs = s.designs().unwrap();
    for (name, kind, bounds, master) in [
        ("Crest", "group", [700., 20., 200., 100.], true),
        ("Legend", "table", [40., 480., 300., 40.], true),
        ("Share", "chart", [500., 300., 200., 150.], false),
    ] {
        let (design, object) = object(&designs, name);
        assert_eq!(object.kind, kind);
        assert_eq!(design.master, master);
        close(object.bounds, bounds, name);
        let [x, y, w, h] = bounds;
        let hit = design.object_at(x + w / 2., y + h / 2.).unwrap();
        assert_eq!(hit.id, object.id);
        let beside = design.object_at(x + w + 5., y + h / 2.);
        assert!(beside.is_none_or(|other| other.id != object.id));
    }
    // What was drawn last is in front.
    let master = designs.iter().find(|d| d.master).unwrap();
    let title = master.objects.iter().find(|o| o.kind == "title").unwrap();
    let [x, y, ..] = title.bounds;
    assert_eq!(master.object_at(x + 1., y + 1.).unwrap().id, title.id);
    assert_eq!(master.object_at(701., 60.).unwrap().name, "Crest");
    assert!(master.object_at(-10., -10.).is_none());
}

#[test]
fn a_group_and_a_table_move_as_a_whole() {
    let mut s = read(&zip_up(&file()));
    let designs = s.designs().unwrap();
    let path = designs.iter().find(|d| d.master).unwrap().path.clone();
    let mut crest = object(&designs, "Crest").1.clone();
    crest.bounds = [100., 40., 400., 50.];
    crest.name = "شعار & crest".into();
    s.edit_design(&path, DesignEdit::Put(crest)).unwrap();
    let mut legend = object(&designs, "Legend").1.clone();
    legend.bounds = [60., 400., 600., 80.];
    s.edit_design(&path, DesignEdit::Put(legend)).unwrap();

    let parts = unzip(&write_pptx_bytes(&s).unwrap());
    let xml = text(&parts, MASTER);
    // The children keep their coordinates, the group scales them.
    assert!(
        xml.contains(r#"<a:chExt cx="3810000" cy="1905000"/>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<a:ext cx="3810000" cy="476250"/>"#),
        "{xml}"
    );
    assert!(xml.contains("Harbour") && xml.contains("star5"), "{xml}");
    for size in [r#"w="1905000""#, r#"w="3810000""#, r#"h="762000""#] {
        assert!(xml.contains(size), "{size}: {xml}");
    }
    let again = read(&zip_up(&parts));
    let designs = again.designs().unwrap();
    close(
        object(&designs, "شعار & crest").1.bounds,
        [100., 40., 400., 50.],
        "group",
    );
    close(
        object(&designs, "Legend").1.bounds,
        [60., 400., 600., 80.],
        "table",
    );
    // Both edits are steps of their own.
    assert!(s.undo() && s.undo());
    let designs = s.designs().unwrap();
    close(
        object(&designs, "Crest").1.bounds,
        [700., 20., 200., 100.],
        "undone",
    );
    let broken = DesignObject {
        bounds: [0., 0., f32::NAN, 10.],
        ..object(&designs, "Crest").1.clone()
    };
    assert!(s.edit_design(&path, DesignEdit::Put(broken)).is_err());
}

#[test]
fn a_removed_chart_takes_its_link_along() {
    let mut s = read(&zip_up(&file()));
    let designs = s.designs().unwrap();
    let (design, share) = object(&designs, "Share");
    s.edit_design(&design.path, DesignEdit::Remove(share.id))
        .unwrap();
    let parts = unzip(&write_pptx_bytes(&s).unwrap());
    assert!(!text(&parts, LAYOUT).contains("graphicFrame"));
    assert!(!text(&parts, LAYOUT_RELS).contains("chart"));
    // The slide still leads to the same chart.
    assert!(text(&parts, "ppt/slides/_rels/slide1.xml.rels").contains("charts/"));
    assert!(s.undo());
    let kept = s.designs().unwrap();
    assert_eq!(object(&kept, "Share").1.kind, "chart");
}

#[test]
fn opendocument_files_show_them_and_keep_them_whole() {
    let mut s = read(&zip_up(&file()));
    let designs = s.designs().unwrap();
    let path = designs.iter().find(|d| d.master).unwrap().path.clone();
    let mut crest = object(&designs, "Crest").1.clone();
    crest.bounds = [100., 40., 400., 50.];
    s.edit_design(&path, DesignEdit::Put(crest)).unwrap();

    let packed = write_odp_bytes(&s, None).unwrap();
    let parts = unzip(&packed);
    let styles = text(&parts, "styles.xml");
    // Any program shows the group, its words and the table.
    let doc = roxmltree::Document::parse(&styles).unwrap();
    let named = |name: &str| {
        doc.descendants()
            .find(|n| n.tag_name().name() == "g" && n.attributes().any(|a| a.value() == name))
            .unwrap_or_else(|| panic!("no {name}: {styles}"))
    };
    let words: String = named("Crest")
        .descendants()
        .filter_map(|n| n.text())
        .collect();
    assert!(words.contains("Harbour"), "{styles}");
    assert!(
        named("Legend")
            .descendants()
            .any(|n| n.tag_name().name() == "table-cell"),
        "{styles}"
    );
    let manifest = text(&parts, "META-INF/manifest.xml");
    let sources: Vec<_> = parts
        .keys()
        .filter(|path| path.starts_with("Shara2e7/design"))
        .collect();
    // The three, and a shape in a colour of the theme on the master and on the layout.
    assert_eq!(sources.len(), 5);
    assert!(sources.iter().all(|path| manifest.contains(*path)));

    let flat = write_odp_format_bytes(&s, OdpFormat::FlatXml, None).unwrap();
    for (what, bytes) in [("packed", packed), ("flat", flat)] {
        let opened = read(&bytes);
        let designs = opened.designs().unwrap();
        for (name, kind, bounds) in [
            ("Crest", "group", [100., 40., 400., 50.]),
            ("Legend", "table", [40., 480., 300., 40.]),
            ("Share", "chart", [500., 300., 200., 150.]),
        ] {
            let count = designs
                .iter()
                .flat_map(|d| &d.objects)
                .filter(|o| o.name == name)
                .count();
            assert_eq!(count, 1, "{what}: {name}");
            let object = object(&designs, name).1;
            assert_eq!(object.kind, kind, "{what}");
            close(object.bounds, bounds, what);
        }
        // And back to PowerPoint, with nothing flattened.
        let parts = unzip(&write_pptx_bytes(&opened).unwrap());
        let (masters, main) = ("ppt/slideMasters/", format!("{URI}/main"));
        let words: String = parts
            .iter()
            .filter(|(path, _)| path.starts_with(masters) && path.ends_with(".xml"))
            .map(|(_, xml)| String::from_utf8_lossy(xml).into_owned())
            .collect();
        assert!(words.contains("Harbour") && words.contains("star5"));
        assert_eq!(count(&parts, masters, (SLIDES, "grpSp")), 1, "{what}");
        assert_eq!(count(&parts, masters, (&main, "tbl")), 1, "{what}");
        let chart = format!("{URI}/chart");
        let layouts = count(&parts, "ppt/slideLayouts/", (&chart, "chart"));
        assert_eq!(layouts, 1, "{what}");
        let bars = count(&parts, "ppt/charts/", (&chart, "barChart"));
        assert!(bars >= 1, "{what}");
    }
}

#[test]
fn an_object_that_leads_outside_is_drawn_and_reported() {
    assert_eq!(odp_design_losses(&edited(&file())), 0);
    assert_eq!(odp_design_losses(&read(&zip_up(&file()))), 0);
    // The numbers of the chart are in a sheet on somebody's computer, or nothing says where.
    let mut parts = file();
    for (what, rels) in [
        ("a sheet elsewhere", Some(sheet("rId77"))),
        ("another name", Some(sheet("rId78"))),
        ("no links", None),
    ] {
        parts.insert(CHART.into(), with_numbers_elsewhere(&parts).into_bytes());
        parts.remove(CHART_RELS);
        if let Some(rels) = rels {
            parts.insert(CHART_RELS.into(), rels.into_bytes());
        }
        // Also when nobody edited the designs.
        for s in [edited(&parts), read(&zip_up(&parts))] {
            assert_eq!(odp_design_losses(&s), 1, "{what}");
            let bytes = write_odp_bytes(&s, None).unwrap();
            let parts = unzip(&bytes);
            let styles = text(&parts, "styles.xml");
            let doc = roxmltree::Document::parse(&styles).unwrap();
            let only: Vec<_> = doc
                .descendants()
                .filter(|n| n.attribute(("urn:shara2e7:design:1", "drawn")) == Some("only"))
                .collect();
            assert_eq!(only.len(), 1, "{what}: {styles}");
            assert!(only[0].attributes().any(|a| a.value() == "Share"));
            assert!(only[0].has_children());
            // The others are whole, and nothing leads to a part without all it needs.
            assert_eq!(sources(&parts).len(), 4, "{what}");
            has_drawn(&bytes, what);
        }
    }
}

/// The chart of [`file`], which now leads to a sheet by a link with the name rId77.
fn with_numbers_elsewhere(parts: &Parts) -> String {
    let xml = text(parts, CHART);
    if xml.contains("externalData") {
        return xml;
    }
    xml.replace(
        "</c:chartSpace>",
        r#"<c:externalData r:id="rId77"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>"#,
    )
}

fn sheet(id: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/oleObject" Target="file:///sheet.xlsx" TargetMode="External"/></Relationships>"#
    )
}

#[test]
fn a_presentation_nobody_edited_keeps_its_master_objects() {
    let mut parts = file();
    // A shape with words, in a colour of the theme: more than the design editor makes.
    let fill = r#"<a:solidFill><a:schemeClr val="accent2"/></a:solidFill>"#;
    let sign = shape(50, [20, 20, 200, 40], fill, &line("Quay"));
    into_tree(&mut parts, MASTER, &sign);
    let s = read(&zip_up(&parts));
    assert_eq!(odp_design_losses(&s), 0);
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        let what = format!("{format:?}");
        let first = write_odp_format_bytes(&s, format, None).unwrap();
        let mut opened = read(&first);
        has_whole(&opened, &what);
        let before = opened.slides().to_vec();
        opened.set_slide_notes(0, "Tide tables".into()).unwrap();
        // A save over the file has nothing of them to write again.
        let found = odp_rewrites(&opened, format, (&first, &before)).unwrap();
        assert_eq!(found.designs, 0, "{what}");
        assert!(found.elements.is_empty(), "{what}: {:?}", found.elements);
        let second = write_odp_format_bytes(&opened, format, Some((&first, &before))).unwrap();
        let again = read(&second);
        has_whole(&again, &what);
        assert_eq!(again.slides()[0].notes, "Tide tables", "{what}");
        if format == OdpFormat::Presentation {
            let (first, second) = (unzip(&first), unzip(&second));
            let styles = text(&first, "styles.xml");
            assert!(styles.contains("Quay") && styles.contains("Harbour"));
            assert_eq!(sources(&first).len(), 6);
            assert_eq!(sources(&first), sources(&second));
        }
        let back = unzip(&write_pptx_bytes(&again).unwrap());
        let masters = back
            .iter()
            .filter(|(path, _)| path.starts_with("ppt/slideMasters/slideMaster"));
        let masters: String = masters
            .map(|(_, xml)| String::from_utf8_lossy(xml).into_owned())
            .collect();
        assert_eq!(masters.matches("Quay").count(), 1, "{what}: {masters}");
        assert!(masters.contains(r#"<a:schemeClr val="accent2"/>"#));
    }
}

#[test]
fn another_layout_is_saved_over_an_opendocument_file() {
    let first = write_odp_bytes(&read(&zip_up(&file())), None).unwrap();
    let mut opened = read(&first);
    let before = opened.slides().to_vec();
    let names = opened.layout_names().unwrap();
    assert!(names.len() > 1);
    let mut used = std::collections::BTreeSet::new();
    for (i, name) in names.iter().enumerate() {
        opened.apply_from_layout(&[0], i, false).unwrap();
        let bytes = write_odp_bytes(&opened, Some((&first, &before))).unwrap();
        has_whole(&read(&bytes), name);
        let content = text(&unzip(&bytes), "content.xml");
        let (_, after) = content.split_once("draw:master-page-name=\"").unwrap();
        used.insert(after.split('"').next().unwrap().to_owned());
    }
    assert_eq!(used.len(), names.len(), "{used:?}");
}

#[test]
fn a_number_used_again_in_a_group_does_not_hide_an_object() {
    let mut parts = file();
    let master = text(&parts, MASTER).replace(r#"<p:cNvPr id="21""#, r#"<p:cNvPr id="30""#);
    parts.insert(MASTER.into(), master.into_bytes());
    let s = edited(&parts);
    assert_eq!(odp_design_losses(&s), 0);
    let opened = read(&write_odp_bytes(&s, None).unwrap());
    let designs = opened.designs().unwrap();
    assert_eq!(object(&designs, "Legend").1.kind, "table");
    assert_eq!(object(&designs, "Crest").1.kind, "group");
}

#[test]
fn a_damaged_object_leaves_the_drawing_of_it() {
    let bytes = write_odp_bytes(&edited(&file()), None).unwrap();
    // Whole, they are objects of the designs, and not of the slide.
    let deck = open(&bytes).unwrap();
    let good = DeckSession::import(&deck, |_| Ok(png(3))).unwrap().0;
    assert_eq!(on_slide(&good, "Crest"), 0);
    let parts = unzip(&bytes);
    for damaged in [&b"no package"[..], b""] {
        let mut parts = parts.clone();
        parts.insert("Shara2e7/design0.zip".into(), damaged.to_vec());
        for s in read_drawn(&zip_up(&parts)) {
            for name in ["Crest", "Legend", "Share"] {
                assert_eq!(on_slide(&s, name), 1, "{name}");
            }
        }
    }
    // A part of the chart leads to a sheet that did not come along.
    let chart = sources(&parts)
        .into_iter()
        .find(|path| unzip(&parts[*path]).contains_key(CHART))
        .unwrap();
    for (what, rels) in [("another name", Some(sheet("rId78"))), ("no links", None)] {
        let mut inside = unzip(&parts[chart]);
        inside.insert(CHART.into(), with_numbers_elsewhere(&inside).into_bytes());
        inside.remove(CHART_RELS);
        if let Some(rels) = rels {
            inside.insert(CHART_RELS.into(), rels.into_bytes());
        }
        let mut parts = parts.clone();
        parts.insert(chart.clone(), zip_up(&inside));
        has_drawn(&zip_up(&parts), what);
    }
    // A program that reads the slides alone sees them too.
    assert_eq!(on_slide(&read_drawn(&bytes)[1], "Crest"), 1);
}

#[test]
fn an_object_without_its_notes_leaves_the_drawing_of_it() {
    let bytes = write_odp_bytes(&read(&zip_up(&file())), None).unwrap();
    has_whole(&read(&bytes), "whole");
    let parts = unzip(&bytes);
    let styles = text(&parts, "styles.xml");
    let damaged = |what: &str, styles: String| {
        assert_ne!(styles, text(&parts, "styles.xml"), "{what}");
        let mut parts = parts.clone();
        parts.insert("styles.xml".into(), styles.into_bytes());
        has_drawn(&zip_up(&parts), what);
    };
    for owner in ["master", "layout"] {
        let start = format!(r#"<shr:design-source shr:owner="{owner}""#);
        let no_owner = styles.replacen(&start, "<shr:design-source", 1);
        damaged(&format!("no {owner}"), no_owner);
        let other = r#"<shr:design-source shr:owner="somebody""#;
        damaged("another owner", styles.replacen(&start, other, 1));
        // An owner that is no word of this app.
        let foreign = format!(r#"<shr:design-source owner="{owner}""#);
        damaged("a plain owner", styles.replacen(&start, &foreign, 1));
        let from = styles.find(&start).unwrap();
        let to = from + styles[from..].find("/>").unwrap() + 2;
        let gone = [&styles[..from], &styles[to..]].concat();
        damaged(&format!("no object of the {owner}"), gone);
    }
}

/// A picture of 7 MiB that can't be made smaller.
fn noise() -> Vec<u8> {
    let mut noise = png(5);
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    while noise.len() < 7 << 20 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        noise.extend(state.to_le_bytes());
    }
    noise
}

/// The file with a large picture in the group.
fn heavy() -> Parts {
    let mut parts = file();
    parts.insert("ppt/media/noise.png".into(), noise());
    let picture = r#"<p:pic><p:nvPicPr><p:cNvPr id="23" name="Noise"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId70"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:grpSp>"#;
    let master = text(&parts, MASTER).replacen("</p:grpSp>", picture, 1);
    parts.insert(MASTER.into(), master.into_bytes());
    let path = "ppt/slideMasters/_rels/slideMaster1.xml.rels";
    let rels = text(&parts, path).replace(
        "</Relationships>",
        r#"<Relationship Id="rId70" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/noise.png"/></Relationships>"#,
    );
    parts.insert(path.into(), rels.into_bytes());
    parts
}

/// The first element that leads to a whole object and has `what` in it.
fn marker(styles: &str, what: &str) -> std::ops::Range<usize> {
    let all = styles.match_indices("<shr:design-source");
    all.map(|(start, _)| start..start + styles[start..].find("/>").unwrap() + 2)
        .find(|range| styles[range.clone()].contains(what))
        .unwrap_or_else(|| panic!("no {what}: {styles}"))
}

#[test]
fn one_package_named_many_times_does_not_fill_the_memory() {
    let bytes = write_odp_bytes(&edited(&heavy()), None).unwrap();
    let opened = read(&bytes);
    assert_eq!(object(&opened.designs().unwrap(), "Crest").1.kind, "group");

    let mut parts = unzip(&bytes);
    let styles = text(&parts, "styles.xml");
    // The one with the picture, and not a shape in a colour of the theme.
    let crest = sources(&parts)
        .into_iter()
        .find(|path| parts[*path].len() > 6 << 20)
        .unwrap();
    let range = marker(&styles, &format!(r#"xlink:href="{crest}""#));
    let again = styles[range.clone()].repeat(10);
    let styles = [&styles[..range.start], &again, &styles[range.end..]].concat();
    parts.insert("styles.xml".into(), styles.into_bytes());
    for s in read_drawn(&zip_up(&parts)) {
        assert_eq!(on_slide(&s, "Crest"), 1);
    }
}

#[test]
fn designs_with_no_room_in_a_flat_file_are_not_left_out_in_silence() {
    let s = read(&zip_up(&heavy()));
    // Nothing says that something would be lost, so nothing may be.
    assert_eq!(odp_design_losses(&s), 0);
    has_whole(&read(&write_odp_bytes(&s, None).unwrap()), "packed");
    assert!(write_odp_format_bytes(&s, OdpFormat::FlatXml, None).is_err());
}

#[test]
fn an_object_that_nothing_brings_back_leaves_the_drawing_of_it() {
    let bytes = write_odp_bytes(&read(&zip_up(&file())), None).unwrap();
    has_whole(&read(&bytes), "whole");
    let parts = unzip(&bytes);
    let styles = text(&parts, "styles.xml");
    let chart = sources(&parts)
        .into_iter()
        .find(|path| unzip(&parts[*path]).contains_key(CHART))
        .unwrap();
    // The chart is on the second layout, where the objects of the master are named again.
    let share = marker(&styles, &format!(r#"xlink:href="{chart}""#));
    let again = &styles[marker(&styles, " shr:of=")];
    assert!(again.contains(r#"shr:owner="master""#), "{again}");
    for (what, other) in [
        ("nothing", "<shr:design-source/>"),
        ("no name", r#"<shr:design-source shr:owner="master"/>"#),
        (
            "an unknown name",
            r#"<shr:design-source shr:owner="master" shr:of="99"/>"#,
        ),
        ("a name twice", again),
    ] {
        let styles = [&styles[..share.start], other, &styles[share.end..]].concat();
        let mut parts = parts.clone();
        parts.insert("styles.xml".into(), styles.into_bytes());
        has_drawn(&zip_up(&parts), what);
    }
    // Each layout names all of them.
    let gone = styles.replacen(again, "", 1);
    let mut parts = parts.clone();
    parts.insert("styles.xml".into(), gone.into_bytes());
    has_drawn(&zip_up(&parts), "one name less");
}

/// The file, whose theme has a colour of its own, with another use of the colours on the
/// master, and a picture that the theme has for backgrounds.
fn themed() -> Parts {
    let mut parts = file();
    let paper = format!(
        r#"<a:blipFill xmlns:r="{}"><a:blip r:embed="rId1"/><a:stretch><a:fillRect/></a:stretch></a:blipFill></a:bgFillStyleLst>"#,
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
    );
    let theme = text(&parts, THEME);
    assert!(theme.contains("AA3366") && theme.contains("</a:bgFillStyleLst>"));
    let theme = theme.replace("</a:bgFillStyleLst>", &paper);
    parts.insert(THEME.into(), theme.into_bytes());
    parts.insert(
        THEME_RELS.into(),
        paper_rels(r#"Target="../media/paper.png""#),
    );
    parts.insert("ppt/media/paper.png".into(), png(7));
    let master = text(&parts, MASTER);
    let other = master
        .replacen(r#"bg2="lt2" tx2="dk2""#, r#"bg2="dk2" tx2="lt2""#, 1)
        .replacen(r#"accent2="accent2""#, r#"accent2="accent4""#, 1);
    assert_ne!(other, master);
    parts.insert(MASTER.into(), other.into_bytes());
    parts
}

fn paper_rels(target: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" {target}/></Relationships>"#
    )
    .into_bytes()
}

#[test]
fn a_master_keeps_the_colours_of_its_theme() {
    let s = read(&zip_up(&themed()));
    let colors = s.theme_colors(0);
    assert_eq!(colors[4], [0xaa, 0x33, 0x66, 255]);
    // The second accent of this master is the fourth of the theme.
    assert_eq!(colors[5], colors[7]);
    assert_eq!(odp_design_losses(&s), 0);
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        let what = format!("{format:?}");
        let first = write_odp_format_bytes(&s, format, None).unwrap();
        let mut opened = read(&first);
        has_whole(&opened, &what);
        assert_eq!(opened.theme_colors(0), colors, "{what}");
        // Also after a save over the file, and one that writes the designs again.
        let before = opened.slides().to_vec();
        opened.set_slide_notes(0, "Tide tables".into()).unwrap();
        let second = write_odp_format_bytes(&opened, format, Some((&first, &before))).unwrap();
        let mut opened = read(&second);
        assert_eq!(opened.theme_colors(0), colors, "{what}");
        let before = opened.slides().to_vec();
        let designs = opened.designs().unwrap();
        let (design, crest) = object(&designs, "Crest");
        let mut crest = crest.clone();
        crest.bounds = [100., 40., 400., 50.];
        opened
            .edit_design(&design.path, DesignEdit::Put(crest))
            .unwrap();
        let third = write_odp_format_bytes(&opened, format, Some((&second, &before))).unwrap();
        if format == OdpFormat::Presentation {
            let parts = unzip(&third);
            let manifest = text(&parts, "META-INF/manifest.xml");
            let themes: Vec<_> = parts
                .keys()
                .filter(|path| path.starts_with("Shara2e7/theme"))
                .collect();
            assert_eq!(themes.len(), 1);
            assert_eq!(manifest.matches(themes[0].as_str()).count(), 1);
        }
        let opened = read(&third);
        has_whole(&opened, &what);
        assert_eq!(opened.theme_colors(0), colors, "{what}");

        let bytes = write_pptx_bytes(&opened).unwrap();
        assert_eq!(read(&bytes).theme_colors(0), colors, "{what}");
        let parts = unzip(&bytes);
        let masters: Vec<_> = parts
            .keys()
            .filter_map(|path| path.strip_prefix("ppt/slideMasters/"))
            .filter(|name| name.ends_with(".xml"))
            .collect();
        assert!(!masters.is_empty(), "{what}");
        for name in masters {
            let xml = text(&parts, &format!("ppt/slideMasters/{name}"));
            assert!(xml.contains(r#"<a:schemeClr val="accent1"/>"#), "{xml}");
            assert!(xml.contains(r#"accent2="accent4""#), "{xml}");
            assert!(xml.contains(r#"bg2="dk2""#), "{xml}");
            let rels = text(&parts, &format!("ppt/slideMasters/_rels/{name}.rels"));
            let (_, theme) = rels.split_once("../theme/").unwrap();
            let theme = theme.split('"').next().unwrap();
            let xml = text(&parts, &format!("ppt/theme/{theme}"));
            assert!(xml.contains("AA3366") && !xml.contains("2563EB"), "{xml}");
            let rels = text(&parts, &format!("ppt/theme/_rels/{theme}.rels"));
            let (_, paper) = rels.split_once("../media/").unwrap();
            let paper = paper.split('"').next().unwrap();
            assert!(parts[&format!("ppt/media/{paper}")] == png(7), "{what}");
        }
    }
}

#[test]
fn a_theme_that_does_not_come_along_is_reported() {
    let mut parts = themed();
    let elsewhere = r#"Target="file:///paper.png" TargetMode="External""#;
    parts.insert(THEME_RELS.into(), paper_rels(elsewhere));
    let s = read(&zip_up(&parts));
    assert_eq!(odp_design_losses(&s), 1);
    has_drawn(&write_odp_bytes(&s, None).unwrap(), "a picture elsewhere");
    // A damaged one does not give the objects other colours.
    let bytes = write_odp_bytes(&read(&zip_up(&themed())), None).unwrap();
    has_whole(&read(&bytes), "whole");
    let parts = unzip(&bytes);
    let theme = parts
        .keys()
        .find(|path| path.starts_with("Shara2e7/theme"))
        .unwrap();
    let mut damaged = parts.clone();
    damaged.insert(theme.clone(), b"no package".to_vec());
    has_drawn(&zip_up(&damaged), "damaged");
    let mut damaged = parts.clone();
    damaged.remove(theme);
    has_drawn(&zip_up(&damaged), "missing");
}

#[test]
fn masters_that_share_a_theme_still_share_it() {
    let mut large = themed();
    large.insert("ppt/media/paper.png".into(), noise());
    // A flat file has the theme once for each master, so there it has to be small.
    for (format, parts) in [
        (OdpFormat::Presentation, large),
        (OdpFormat::FlatXml, themed()),
    ] {
        let what = format!("{format:?}");
        let mut s = read(&zip_up(&parts));
        let path = s.designs().unwrap()[0].path.clone();
        for i in 1..10 {
            s.edit_design(&path, DesignEdit::AddMaster(format!("Pier {i}")))
                .unwrap();
        }
        let colors = s.theme_colors(0);
        assert_eq!(odp_design_losses(&s), 0, "{what}");
        let opened = read(&write_odp_format_bytes(&s, format, None).unwrap());
        has_whole(&opened, &what);
        let designs = opened.designs().unwrap();
        assert_eq!(designs.iter().filter(|d| d.master).count(), 10, "{what}");
        assert_eq!(opened.theme_colors(0), colors, "{what}");
        let parts = unzip(&write_pptx_bytes(&opened).unwrap());
        let themes = parts
            .keys()
            .filter(|path| path.starts_with("ppt/theme/theme") && path.ends_with(".xml"));
        assert_eq!(themes.count(), 1, "{what}");
    }
}

/// The colours of the shape that the master has at the left edge, 12 by 540 pixels.
fn edge(slide: &Slide) -> Vec<[u8; 4]> {
    let of = |item: &Item| {
        let Item::Shape(shape) = item else {
            return None;
        };
        let size = shape.path.bounds();
        let there = (size.width() - 12.).abs() < 0.5 && (size.height() - 540.).abs() < 0.5;
        match &shape.fill {
            Some(Fill::Solid(color)) if there => Some(*color),
            _ => None,
        }
    };
    slide.page.items.iter().filter_map(of).collect()
}

/// What the viewer shows has this colour at the left edge.
fn is_edged(bytes: &[u8], color: [u8; 4], what: &str) {
    let deck = open(bytes).unwrap();
    assert_eq!(edge(&deck.slide(0).unwrap()), [color], "{what}");
}

/// The slide shows the objects as they are drawn, in the viewer and as the pictures that the
/// editor has of them.
fn has_drawn_in_color(bytes: &[u8], color: [u8; 4], what: &str) {
    has_drawn(bytes, what);
    is_edged(bytes, color, what);
    let deck = open(bytes).unwrap();
    for apart in [false, true] {
        let seen = std::cell::RefCell::new(vec![]);
        let picture = |slide: &Slide| {
            seen.borrow_mut().extend(edge(slide));
            anyhow::Ok(png(3))
        };
        if apart {
            DeckSession::import_apart(&deck, picture).unwrap();
        } else {
            DeckSession::import(&deck, picture).unwrap();
        }
        let seen = seen.borrow();
        assert!(!seen.is_empty(), "{what}");
        assert!(seen.iter().all(|c| *c == color), "{what}: {seen:?}");
    }
}

/// The first colour of the theme of [`themed`].
const ACCENT: [u8; 4] = [0xaa, 0x33, 0x66, 255];

#[test]
fn a_file_without_its_theme_keeps_the_colours_as_drawn() {
    let s = read(&zip_up(&themed()));
    let parts = unzip(&write_odp_bytes(&s, None).unwrap());
    let styles = text(&parts, "styles.xml");
    let start = styles.find("<shr:design-theme").unwrap();
    let end = start + styles[start..].find("/>").unwrap() + 2;
    let theme = &styles[start..end];
    let link = theme.find(" xlink:href=").unwrap();
    let no_link = format!("{}/>", &theme[..link]);
    for (what, other) in [("no theme", ""), ("no link", no_link.as_str())] {
        let mut parts = parts.clone();
        let styles = styles.replacen(theme, other, 1);
        parts.insert("styles.xml".into(), styles.into_bytes());
        has_drawn_in_color(&zip_up(&parts), ACCENT, what);
    }
    // A flat file has the theme in the element.
    let flat = write_odp_format_bytes(&s, OdpFormat::FlatXml, None).unwrap();
    let flat = String::from_utf8(flat).unwrap();
    let start = flat.find("<shr:design-theme").unwrap();
    let inside = start + flat[start..].find("<office:binary-data>").unwrap();
    let end = start + flat[start..].find("</shr:design-theme>").unwrap();
    let empty = [&flat[..inside], &flat[end..]].concat();
    has_drawn_in_color(empty.as_bytes(), ACCENT, "no data");
}

#[test]
fn designs_of_an_older_file_need_no_theme() {
    let mut s = blank();
    let path = s.designs().unwrap()[0].path.clone();
    let banner = DesignObject {
        id: 0,
        kind: "rect".into(),
        name: "Banner".into(),
        bounds: [24., 18., 180., 28.],
        color: "116344".into(),
        points: 18,
        rtl: false,
    };
    s.edit_design(&path, DesignEdit::Put(banner)).unwrap();
    let mut parts = unzip(&write_odp_bytes(&s, None).unwrap());
    let styles = text(&parts, "styles.xml");
    let start = styles.find("<shr:design-theme").unwrap();
    let end = start + styles[start..].find("/>").unwrap() + 2;
    let gone = [&styles[..start], &styles[end..]].concat();
    // This file says that it had one.
    parts.insert("styles.xml".into(), gone.clone().into_bytes());
    for s in read_drawn(&zip_up(&parts)) {
        assert_eq!(on_slide(&s, "Banner"), 1);
    }
    let old = gone
        .replace(r#" shr:themed="1""#, "")
        .replace(r#" shr:map="master""#, "");
    assert!(!old.contains("shr:map"));
    parts.insert("styles.xml".into(), old.into_bytes());
    let opened = read(&zip_up(&parts));
    assert_eq!(on_slide(&opened, "Banner"), 0);
    assert_eq!(object(&opened.designs().unwrap(), "Banner").1.kind, "rect");
}

/// The file of [`themed`], whose second layout uses the colours in its own way.
fn overridden(own: &str) -> Parts {
    let mut parts = themed();
    let layout = text(&parts, LAYOUT);
    assert!(layout.contains("<a:masterClrMapping/>"));
    let layout = layout.replace("<a:masterClrMapping/>", own);
    parts.insert(LAYOUT.into(), layout.into_bytes());
    parts
}

const OWN: &str = r#"<a:overrideClrMapping bg1="dk1" tx1="lt1" bg2="dk2" tx2="lt2" accent1="accent2" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>"#;

#[test]
fn a_layout_keeps_its_own_use_of_the_colours() {
    let s = read(&zip_up(&overridden(OWN)));
    let colors = s.theme_colors(0);
    assert_eq!(colors[0], read(&zip_up(&themed())).theme_colors(0)[1]);
    assert_eq!(colors[4], colors[5]);
    // The rest is as on the master.
    let part = read(&zip_up(&overridden(
        r#"<a:overrideClrMapping accent1="accent3"/>"#,
    )));
    let some = part.theme_colors(0);
    assert_eq!((some[4], some[5]), (some[6], some[7]));
    let filled = r#"<a:overrideClrMapping bg1="lt1" tx1="dk1" bg2="dk2" tx2="lt2" accent1="accent3" accent2="accent4" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>"#;
    for (s, colors, own) in [(&s, colors, OWN), (&part, some, filled)] {
        assert_ne!(colors[4], ACCENT);
        assert_eq!(odp_design_losses(s), 0);
        for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
            let what = format!("{format:?}: {own}");
            let odp = write_odp_format_bytes(s, format, None).unwrap();
            is_edged(&odp, colors[4], &what);
            let opened = read(&odp);
            has_whole(&opened, &what);
            assert_eq!(opened.theme_colors(0), colors, "{what}");
            let bytes = write_pptx_bytes(&opened).unwrap();
            assert_eq!(read(&bytes).theme_colors(0), colors, "{what}");
            // Only this layout has them, right after what is on it.
            let parts = unzip(&bytes);
            let layouts = parts
                .iter()
                .filter(|(path, _)| path.starts_with("ppt/slideLayouts/slideLayout"));
            let with: Vec<_> = layouts
                .map(|(_, xml)| std::str::from_utf8(xml).unwrap())
                .filter(|xml| xml.contains("overrideClrMapping"))
                .collect();
            assert_eq!(with.len(), 1, "{what}");
            let after = format!("</p:cSld><p:clrMapOvr>{own}</p:clrMapOvr>");
            assert!(with[0].contains(&after), "{}", with[0]);
        }
        let mut parts = unzip(&write_odp_bytes(s, None).unwrap());
        let first = sources(&parts)[0].clone();
        parts.insert(first, b"no package".to_vec());
        has_drawn_in_color(&zip_up(&parts), colors[4], own);
        // The same objects on the other layout have the colours of the master.
        let mut other = s.clone();
        other.apply_from_layout(&[0], 0, false).unwrap();
        is_edged(&write_odp_bytes(&other, None).unwrap(), ACCENT, own);
    }
}

#[test]
fn a_layout_without_its_use_of_the_colours_is_shown_as_drawn() {
    let s = read(&zip_up(&overridden(OWN)));
    let color = s.theme_colors(0)[4];
    let bytes = write_odp_bytes(&s, None).unwrap();
    has_whole(&read(&bytes), "whole");
    let parts = unzip(&bytes);
    let styles = text(&parts, "styles.xml");
    let start = styles.find(r#" shr:map="dk1 lt1 "#).unwrap();
    let value = start + r#" shr:map=""#.len();
    let end = value + styles[value..].find('"').unwrap() + 1;
    let own = &styles[start..end];
    let unknown = own.replace("dk1 lt1", "dk1 phClr");
    let short = own.replace("dk1 lt1", "dk1");
    let master = r#" shr:map="master""#;
    assert_eq!(styles.matches(master).count(), 1, "{styles}");
    for (what, old, new) in [
        ("an unknown colour", own, unknown.as_str()),
        ("a colour less", own, short.as_str()),
        ("nothing in it", own, r#" shr:map="""#),
        ("not there", own, ""),
        ("not there on the other", master, ""),
    ] {
        let mut parts = parts.clone();
        let styles = styles.replacen(old, new, 1);
        parts.insert("styles.xml".into(), styles.into_bytes());
        has_drawn_in_color(&zip_up(&parts), color, what);
    }
}
