// SPDX-License-Identifier: MPL-2.0
use shara2e7_core::{
    Box2, Item,
    chart::{Chart, Kind},
    edit::{DeckSession, ElementKind, SlideAspect},
    open,
    write::{write_odp_bytes, write_pptx_bytes},
};
use std::io::{Cursor, Read};

#[cfg(not(feature = "bundled-fonts"))]
mod common;

fn deck(chart: Chart) -> (DeckSession, u64) {
    // Both writers reopen and lay out every label before accepting a save.
    #[cfg(not(feature = "bundled-fonts"))]
    {
        static FONT: std::sync::Once = std::sync::Once::new();
        FONT.call_once(common::register_test_font);
    }
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let id = deck
        .add_element(
            0,
            Box2::new(100., 100., 640., 360.),
            ElementKind::Chart(chart),
        )
        .unwrap();
    (deck, id)
}
fn read(bytes: &[u8]) -> DeckSession {
    let file = open(bytes).unwrap();
    let page = file.slide(0).unwrap();
    assert!(!page.truncated);
    assert!(page.page.items.len() > 3);
    assert!(
        !page
            .page
            .items
            .iter()
            .any(|v| matches!(v, Item::Placeholder { .. }))
    );
    DeckSession::import(&file, |_| panic!("chart became a picture"))
        .unwrap()
        .0
}
fn data(d: &DeckSession) -> &Chart {
    let ElementKind::Chart(chart) = &d.slides()[0].elements[0].kind else {
        panic!("missing editable chart")
    };
    chart
}
#[test]
fn undo_and_redo_replace_the_whole_grid() {
    let original = Chart::starter(false);
    let (mut d, id) = deck(original.clone());
    let mut changed = original.clone();
    changed.kind = Kind::Area;
    changed.title = "Revenue".into();
    changed.legend = false;
    changed.categories[0] = "June".into();
    changed.series[0].name = "Net".into();
    changed.series[1].values[2] = -0.25;
    d.set_chart(0, id, changed.clone()).unwrap();
    assert!(d.undo());
    assert_eq!(data(&d), &original);
    let mut invalid = changed.clone();
    invalid.series[0].values[0] = f64::INFINITY;
    assert!(d.set_chart(0, id, invalid).is_err());
    assert!(d.redo());
    assert_eq!(data(&d), &changed);
    d.set_chart(0, id, changed).unwrap();
    assert!(d.undo());
    assert_eq!(data(&d), &original);
}
#[test]
fn every_family_survives_save_and_reopen() {
    for kind in [
        Kind::Column,
        Kind::Bar,
        Kind::Line,
        Kind::Area,
        Kind::Scatter,
        Kind::Pie,
        Kind::Doughnut,
    ] {
        let mut c = Chart::starter(true);
        c.kind = kind;
        c.labels = true;
        c.title = "صافي الربح & المبيعات".into();
        c.stacked = matches!(kind, Kind::Column | Kind::Bar | Kind::Area | Kind::Line);
        let (session, _) = deck(c.clone());
        let ppt = read(&write_pptx_bytes(&session).unwrap());
        let reopened = data(&ppt);
        assert_eq!(reopened.kind, kind);
        assert_eq!(reopened.title, c.title);
        assert_eq!(reopened.categories, c.categories);
        assert_eq!(reopened.series[1].values, c.series[1].values);
        assert!(reopened.rtl && reopened.labels && reopened.legend);
        assert_eq!(reopened.stacked, c.stacked);
        assert!(reopened.summary(true).contains("السنة الأولى"));
    }
}
fn part(bytes: &[u8], name: &str) -> Vec<u8> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let key = (0..archive.len())
        .find(|i| {
            archive
                .by_index(*i)
                .unwrap()
                .name()
                .unwrap()
                .ends_with(name)
        })
        .unwrap();
    let mut buf = vec![];
    archive
        .by_index(key)
        .unwrap()
        .read_to_end(&mut buf)
        .unwrap();
    buf
}
#[test]
fn chart_search_tracks_edits_and_undo() {
    let (session, _) = deck(Chart::starter(false));
    let query = |text: &str| shara2e7_core::find::Find {
        text: text.into(),
        ..Default::default()
    };
    assert_eq!(session.find(&query("Sales")).len(), 1);
    let bytes = write_pptx_bytes(&session).unwrap();
    assert!(part(&bytes, "ppt/slides/slide1.xml").ends_with(b"</p:cSld></p:sld>"));
    let mut imported = read(&bytes);
    let id = imported.slides()[0].elements[0].id;
    let mut changed = data(&imported).clone();
    changed.title = "Revenue".into();
    changed.labels = true;
    changed.series[0].values[0] = 9876.;
    imported.set_chart(0, id, changed).unwrap();
    assert!(imported.find(&query("Sales")).is_empty());
    assert_eq!(imported.find(&query("9876")).len(), 1);
    let hits = imported.find(&query("Revenue"));
    assert_eq!(hits.len(), 1);
    assert!(imported.read_only_area(&hits[0]).is_some());
    assert!(imported.undo());
    assert_eq!(imported.find(&query("Sales")).len(), 1);
    assert!(imported.find(&query("Revenue")).is_empty());
    assert!(imported.redo());
    assert_eq!(imported.find(&query("Revenue")).len(), 1);
}

#[test]
fn editing_imported_cache_also_replaces_the_workbook() {
    let (session, _) = deck(Chart::starter(false));
    let mut d = read(&write_pptx_bytes(&session).unwrap());
    let mut c = data(&d).clone();
    c.series[0].values[0] = -91.5;
    c.categories[0] = "A & B".into();
    c.legend = false;
    let id = d.slides()[0].elements[0].id;
    d.set_chart(0, id, c.clone()).unwrap();
    let bytes = write_pptx_bytes(&d).unwrap();
    assert_eq!(data(&read(&bytes)), &c);
    let workbook = part(&bytes, ".xlsx");
    let sheet = String::from_utf8(part(&workbook, "xl/worksheets/sheet1.xml")).unwrap();
    let doc = roxmltree::Document::parse(&sheet).unwrap();
    assert!(doc.descendants().any(|n| n.attribute("r") == Some("B2")
        && n.first_element_child().unwrap().text() == Some("-91.5")));
    assert!(sheet.contains("A &amp; B"));
    let types = String::from_utf8(part(&bytes, "[Content_Types].xml")).unwrap();
    assert!(types.contains("drawingml.chart+xml") && types.contains("spreadsheetml.sheet"));
}
#[test]
fn odp_local_table_is_editable() {
    let mut c = Chart::starter(false);
    c.kind = Kind::Line;
    c.categories[0] = "North".into();
    let (session, _) = deck(c.clone());
    let d = read(&write_odp_bytes(&session, None).unwrap());
    assert_eq!(data(&d), &c);
}
#[test]
fn reject_ragged_or_non_numeric_scatter_data() {
    let mut c = Chart::starter(false);
    c.kind = Kind::Scatter;
    c.categories[1] = "not a number".into();
    assert!(c.preview().is_err());
    c.categories[1] = "1.5".into();
    assert!(c.validate().is_ok());
    c.series[1].values.pop();
    assert!(c.validate().is_err());
}

#[test]
fn turn_slide_changes_chart_direction_without_reordering_data() {
    let original = Chart::starter(false);
    let (mut session, _) = deck(original.clone());
    session.turn_slides(&[0], true).unwrap();
    assert!(data(&session).rtl);
    assert!(session.undo());
    assert_eq!(data(&session), &original);
    assert!(session.redo());
    for bytes in [
        write_pptx_bytes(&session).unwrap(),
        write_odp_bytes(&session, None).unwrap(),
    ] {
        let mut reopened = read(&bytes);
        assert!(data(&reopened).rtl);
        assert_eq!(data(&reopened).categories, original.categories);
        assert_eq!(data(&reopened).series, original.series);
        assert_eq!(reopened.turn_slides(&[0], true).unwrap(), 0);
        reopened.turn_slides(&[0], false).unwrap();
        assert!(!data(&reopened).rtl);
        let el = &reopened.slides()[0].elements[0];
        assert!(el.flip.is_none());
        assert!((el.bounds.x - 100.).abs() < 0.01);
    }
}
