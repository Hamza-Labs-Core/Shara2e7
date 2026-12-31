// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! Groups, tables and charts on a master and on a layout. They can be found, moved,
//! named and removed as a whole, and both kinds of files keep all they are made of.
use samples::{Page, Parts, deck, frame, line, png, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{DeckSession, DesignEdit, DesignObject, MasterDesign, SlideAspect},
    open,
    write::{
        OdpFormat, odp_design_losses, write_odp_bytes, write_odp_format_bytes, write_pptx_bytes,
    },
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const MASTER: &str = "ppt/slideMasters/slideMaster1.xml";
const LAYOUT: &str = "ppt/slideLayouts/slideLayout2.xml";
const LAYOUT_RELS: &str = "ppt/slideLayouts/_rels/slideLayout2.xml.rels";
const URI: &str = "http://schemas.openxmlformats.org/drawingml/2006";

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
    assert_eq!(sources.len(), 3);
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
        let of = |folder: &str| -> String {
            parts
                .iter()
                .filter(|(path, _)| path.starts_with(folder) && path.ends_with(".xml"))
                .map(|(_, xml)| String::from_utf8_lossy(xml).into_owned())
                .collect()
        };
        let masters = of("ppt/slideMasters/");
        assert_eq!(masters.matches("<p:grpSp>").count(), 1, "{what}: {masters}");
        assert!(masters.contains("Harbour") && masters.contains("star5"));
        assert_eq!(masters.matches("<a:tbl>").count(), 1, "{what}: {masters}");
        let layouts = of("ppt/slideLayouts/");
        assert_eq!(layouts.matches("<c:chart ").count(), 1, "{what}: {layouts}");
        assert!(of("ppt/charts/").contains("barChart"), "{what}");
    }
}

#[test]
fn an_object_that_leads_outside_is_drawn_and_reported() {
    let whole = edited(&file());
    assert_eq!(odp_design_losses(&whole), 0);
    // The numbers of the chart are in a sheet on somebody's computer.
    let mut parts = file();
    let chart = "ppt/charts/chart1.xml";
    let xml = text(&parts, chart).replace(
        "</c:chartSpace>",
        r#"<c:externalData r:id="rId77"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>"#,
    );
    parts.insert(chart.into(), xml.into_bytes());
    parts.insert(
        "ppt/charts/_rels/chart1.xml.rels".into(),
        br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId77" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/oleObject" Target="file:///sheet.xlsx" TargetMode="External"/></Relationships>"#.to_vec(),
    );
    let s = edited(&parts);
    assert_eq!(odp_design_losses(&s), 1);
    let bytes = write_odp_bytes(&s, None).unwrap();
    let parts = unzip(&bytes);
    let styles = text(&parts, "styles.xml");
    let doc = roxmltree::Document::parse(&styles).unwrap();
    let only: Vec<_> = doc
        .descendants()
        .filter(|n| n.attribute(("urn:shara2e7:design:1", "drawn")) == Some("only"))
        .collect();
    assert_eq!(only.len(), 1, "{styles}");
    assert!(only[0].attributes().any(|a| a.value() == "Share"));
    assert!(only[0].has_children());
    // The two others are whole, and nothing leads to a part without all it needs.
    let sources = parts.keys().filter(|p| p.starts_with("Shara2e7/design"));
    assert_eq!(sources.count(), 2);
    for s in read_drawn(&bytes) {
        for name in ["Crest", "Legend", "Share"] {
            assert_eq!(on_slide(&s, name), 1, "{name}");
        }
    }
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
    // A program that reads the slides alone sees them too.
    assert_eq!(on_slide(&read_drawn(&bytes)[1], "Crest"), 1);
}

#[test]
fn one_package_named_many_times_does_not_fill_the_memory() {
    // A picture of 7 MiB that can't be made smaller.
    let mut noise = png(5);
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    while noise.len() < 7 << 20 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        noise.extend(state.to_le_bytes());
    }
    let mut parts = file();
    parts.insert("ppt/media/noise.png".into(), noise);
    let picture = r#"<p:pic><p:nvPicPr><p:cNvPr id="23" name="Noise"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId70"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="952500" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic></p:grpSp>"#;
    let master = text(&parts, MASTER).replacen("</p:grpSp>", picture, 1);
    parts.insert(MASTER.into(), master.into_bytes());
    let path = "ppt/slideMasters/_rels/slideMaster1.xml.rels";
    let rels = text(&parts, path).replace(
        "</Relationships>",
        r#"<Relationship Id="rId70" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/noise.png"/></Relationships>"#,
    );
    parts.insert(path.into(), rels.into_bytes());
    let bytes = write_odp_bytes(&edited(&parts), None).unwrap();
    let opened = read(&bytes);
    assert_eq!(object(&opened.designs().unwrap(), "Crest").1.kind, "group");

    let mut parts = unzip(&bytes);
    let styles = text(&parts, "styles.xml");
    let start = styles.find("<shr:design-source ").unwrap();
    let end = start + styles[start..].find("/>").unwrap() + 2;
    let again = styles[start..end].repeat(10);
    let styles = [&styles[..start], &again, &styles[end..]].concat();
    parts.insert("styles.xml".into(), styles.into_bytes());
    for s in read_drawn(&zip_up(&parts)) {
        assert_eq!(on_slide(&s, "Crest"), 1);
    }
}
