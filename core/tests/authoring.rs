// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! What the studio dialogs make: SmartArt, transitions and animations, combined
//! and modern charts, objects of masters, radial gradients and crop shapes. All
//! of it can be undone and is the same after a save and a reopen.
use samples::{Parts, text, unzip};
use shara2e7_core::{
    Box2, Fill, Item,
    chart::{Chart, Kind},
    diagram::{Family, Node, SmartArt},
    edit::{
        Background, Brush, DeckSession, Decoration, DesignEdit, Effect, ElementKind, Focus, Ink,
        Mask, Picture, Radial, Rings, ShapeKind, SlideAspect, Transition,
    },
    open,
    write::{write_odp_bytes, write_pptx_bytes},
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const FRAME: Box2 = Box2 {
    x: 100.,
    y: 80.,
    w: 640.,
    h: 360.,
};

/// With `PPTX_OUT` set, CI checks it with the Open XML SDK.
fn publish(name: &str, bytes: &[u8]) {
    if let Some(dir) = std::env::var_os("PPTX_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(name), bytes).unwrap();
    }
}

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    {
        static FONT: std::sync::Once = std::sync::Once::new();
        FONT.call_once(common::register_test_font);
    }
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn read(bytes: &[u8]) -> DeckSession {
    let deck = open(bytes).unwrap();
    DeckSession::import(&deck, |_| panic!("a slide became a picture"))
        .unwrap()
        .0
}

fn both(s: &DeckSession) -> [(&'static str, Vec<u8>); 2] {
    [
        ("pptx", write_pptx_bytes(s).unwrap()),
        ("odp", write_odp_bytes(s, None).unwrap()),
    ]
}

/// All text of the package whose path starts and ends like this.
fn all_text(parts: &Parts, start: &str, end: &str) -> String {
    let found = parts
        .iter()
        .filter(|(path, _)| path.starts_with(start) && path.ends_with(end));
    found
        .map(|(_, data)| String::from_utf8_lossy(data).into_owned())
        .collect()
}

fn with(kind: ElementKind) -> (DeckSession, u64) {
    let mut s = blank();
    let id = s.add_element(0, FRAME, kind).unwrap();
    (s, id)
}

fn shape(paint: [u8; 4]) -> ElementKind {
    ElementKind::Shape {
        shape: ShapeKind::Rect,
        fill: Some(paint),
        stroke: None,
        paragraphs: vec![],
    }
}

fn outline(art: &SmartArt) -> Vec<(String, usize)> {
    let nodes = art.nodes().iter();
    nodes.map(|n| (n.text.clone(), n.level)).collect()
}

// SmartArt

#[test]
fn every_diagram_family_is_smartart_for_powerpoint_and_editable_again() {
    for family in Family::ALL {
        for rtl in [false, true] {
            let labels = if rtl {
                ["المدير", "المبيعات", "الدعم & الصيانة"]
            } else {
                ["Director", "Sales", "Support & repair"]
            };
            let below = usize::from(family == Family::Hierarchy);
            let nodes = labels
                .iter()
                .enumerate()
                .map(|(i, text)| Node::new(*text, if i == 0 { 0 } else { below }))
                .collect();
            let art = SmartArt::new(family, nodes, rtl).unwrap();
            let (s, _) = with(ElementKind::SmartArt(art.clone()));
            let bytes = write_pptx_bytes(&s).unwrap();
            publish(&format!("smartart-{}-{rtl}.pptx", family.id()), &bytes);

            // The five parts of a diagram, and the drawing for other programs.
            let parts = unzip(&bytes);
            let data = all_text(&parts, "ppt/diagrams/data", ".xml");
            assert!(data.contains("ptLst") && data.contains("cxnLst"));
            for label in labels {
                let xml = label.replace('&', "&amp;");
                assert!(data.contains(&xml), "{label}");
                assert!(all_text(&parts, "ppt/diagrams/drawing", ".xml").contains(&xml));
            }
            for part in ["layout", "quickStyle", "colors"] {
                assert!(
                    !all_text(&parts, &format!("ppt/diagrams/{part}"), ".xml").is_empty(),
                    "{part}"
                );
            }

            let again = read(&bytes);
            let el = &again.slides()[0].elements[0];
            let opened = again.smart_art(0, el.id).expect("not editable any more");
            assert_eq!(opened.family(), family);
            assert_eq!(opened.rtl, rtl);
            assert_eq!(outline(opened), outline(&art));
            // Every label is drawn on the slide.
            let page = open(&bytes).unwrap().slide(0).unwrap();
            for label in labels {
                let drawn = page.paragraphs.iter().any(|p| p.text.contains(label));
                assert!(drawn, "{family:?} {label}");
            }
        }
    }
}

#[test]
fn the_outline_of_a_diagram_can_be_changed_and_undone() {
    let (mut s, id) = with(ElementKind::SmartArt(SmartArt::starter(
        Family::Hierarchy,
        false,
    )));
    let first = s.smart_art(0, id).unwrap().clone();
    let mut art = first.clone();
    // Item 1 has Item 2 and Item 3 below it.
    let at = art.add(1, "Finance").unwrap();
    assert_eq!(at, 2);
    art.demote(at).unwrap();
    assert_eq!(art.nodes()[at].level, 2);
    art.relabel(0, "Board").unwrap();
    let moved = art.shift(3, false).unwrap();
    assert_eq!(moved, 1);
    assert_eq!(
        outline(&art),
        [
            ("Board".to_owned(), 0),
            ("Item 3".into(), 1),
            ("Item 2".into(), 1),
            ("Finance".into(), 2),
        ]
    );
    art.promote(3).unwrap();
    art.remove(1).unwrap();
    assert_eq!(art.nodes().len(), 3);
    assert!(art.promote(0).is_err() && art.demote(0).is_err());
    s.set_smart_art(0, id, art.clone()).unwrap();
    assert!(s.undo());
    assert_eq!(s.smart_art(0, id), Some(&first));
    assert!(s.redo());
    assert_eq!(s.smart_art(0, id), Some(&art));

    // Another layout keeps the outline.
    let mut cycle = art.clone();
    for family in [Family::Cycle, Family::List, Family::Process] {
        cycle.set_family(family);
        assert_eq!(outline(&cycle), outline(&art));
        s.set_smart_art(0, id, cycle.clone()).unwrap();
    }
    // The last label cannot go, and what fails changes nothing.
    let mut one = SmartArt::new(Family::List, vec![Node::new("Alone", 0)], false).unwrap();
    assert!(one.remove(0).is_err());
    assert_eq!(outline(&one), [("Alone".to_owned(), 0)]);
}

#[test]
fn an_edited_diagram_keeps_its_place_in_the_file() {
    let (s, _) = with(ElementKind::SmartArt(SmartArt::starter(
        Family::Process,
        false,
    )));
    let bytes = write_pptx_bytes(&s).unwrap();
    let mut again = read(&bytes);
    let id = again.slides()[0].elements[0].id;
    let mut art = again.smart_art(0, id).unwrap().clone();
    art.relabel(1, "Review twice").unwrap();
    again.set_smart_art(0, id, art).unwrap();
    let edited = write_pptx_bytes(&again).unwrap();
    publish("smartart-edited.pptx", &edited);
    let parts = unzip(&edited);
    let drawing = all_text(&parts, "ppt/diagrams/drawing", ".xml");
    let data = all_text(&parts, "ppt/diagrams/data", ".xml");
    assert!(drawing.contains("Review twice") && data.contains("Review twice"));
    assert!(!drawing.contains("Item 2") && !data.contains("Item 2"));
    let slides = text(&parts, "ppt/slides/slide1.xml");
    assert_eq!(slides.matches("<p:graphicFrame>").count(), 1);
}

/// OpenDocument has no diagrams, so the boxes are shapes with the same words.
#[test]
fn a_diagram_in_opendocument_is_a_group_of_shapes() {
    let art = SmartArt::starter(Family::Cycle, true);
    let (s, _) = with(ElementKind::SmartArt(art.clone()));
    let bytes = write_odp_bytes(&s, None).unwrap();
    let content = text(&unzip(&bytes), "content.xml");
    assert!(content.contains("<draw:g"));
    let page = open(&bytes).unwrap().slide(0).unwrap();
    for node in art.nodes() {
        assert!(page.paragraphs.iter().any(|p| p.text.contains(&node.text)));
    }
}

// Transitions and animations

fn transition(kind: u8, direction: u8) -> Transition {
    Transition {
        kind,
        direction,
        ms: 1000,
    }
}

#[test]
fn push_cover_and_uncover_stay_apart_with_every_direction() {
    let ways = ["l", "r", "u", "d", "lu", "ru", "ld", "rd"];
    for (kind, tag) in [(2, "push"), (9, "cover"), (10, "pull")] {
        for direction in 0..Transition::directions(kind) {
            let now = transition(kind, direction);
            let mut s = blank();
            s.set_transition(0, now, false).unwrap();
            for (name, bytes) in both(&s) {
                let again = read(&bytes);
                assert_eq!(
                    again.slides()[0].motion.transition,
                    now,
                    "{name} {tag} {direction}"
                );
            }
            let saved = write_pptx_bytes(&s).unwrap();
            publish(&format!("transition-{tag}-{direction}.pptx"), &saved);
            let xml = text(&unzip(&saved), "ppt/slides/slide1.xml");
            let way = ways[direction as usize];
            assert!(xml.contains(&format!(r#"<p:{tag} dir="{way}""#)), "{xml}");
            assert!(xml.contains(&format!("<p:{tag}")), "{xml}");
        }
    }
    // A push has no corners.
    assert_eq!(Transition::directions(2), 4);
    assert!(blank().set_transition(0, transition(2, 4), false).is_err());
}

#[test]
fn a_cover_moves_the_new_slide_and_an_uncover_the_old_one() {
    // To the left: the new slide comes from the right edge.
    let push = transition(2, 0).travel(0.25).unwrap();
    assert_eq!((push.old, push.new), ([-0.25, 0.], [0.75, 0.]));
    let cover = transition(9, 0).travel(0.25).unwrap();
    assert_eq!((cover.old, cover.new), ([0., 0.], [0.75, 0.]));
    assert!(!cover.old_above);
    let uncover = transition(10, 7).travel(0.25).unwrap();
    assert_eq!((uncover.old, uncover.new), ([0.25, 0.25], [0., 0.]));
    assert!(uncover.old_above);
    assert_eq!(transition(1, 0).travel(0.5), None);
}

#[test]
fn every_animation_preset_survives_powerpoint() {
    let mut presets = vec![];
    for phase in [0, 2] {
        for kind in 0..=4 {
            let sides = if matches!(kind, 2 | 3) { 4 } else { 1 };
            presets.extend((0..sides).map(|direction| (phase, kind, direction)));
        }
        presets.push((phase, Effect::SPLIT, 1));
    }
    for kind in [4, Effect::SPIN, Effect::GROW, Effect::TEETER] {
        presets.push((1, kind, 0));
    }
    let (mut s, target) = with(shape([52, 108, 180, 255]));
    let mut effects: Vec<_> = presets
        .iter()
        .map(|&(phase, kind, direction)| Effect {
            target,
            kind,
            phase,
            direction,
            ms: 700,
            ..Default::default()
        })
        .collect();
    effects.extend(Effect::LINES.iter().map(|path| Effect {
        target,
        kind: Effect::PATH,
        phase: 1,
        ms: 700,
        path: (*path).into(),
        ..Default::default()
    }));
    s.set_effects(0, effects.clone()).unwrap();
    let bytes = write_pptx_bytes(&s).unwrap();
    publish("animation-presets.pptx", &bytes);
    let again = read(&bytes);
    let known = |all: &[Effect]| -> Vec<_> {
        all.iter()
            .map(|e| {
                (
                    e.phase,
                    e.name(),
                    if e.has_side() { e.direction } else { 0 },
                )
            })
            .collect()
    };
    assert_eq!(
        known(&again.slides()[0].motion.effects),
        known(&s.slides()[0].motion.effects)
    );
    // All these names are different.
    let names: std::collections::BTreeSet<_> = effects.iter().map(Effect::name).collect();
    assert_eq!(names.len(), 6 + 6 + 4 + 1);
    // A split that emphasises, and a spin that brings in, are no effects.
    for (kind, phase) in [(Effect::SPLIT, 1), (Effect::SPIN, 0)] {
        let wrong = Effect {
            target,
            kind,
            phase,
            ms: 500,
            ..Default::default()
        };
        assert!(s.set_effects(0, vec![wrong]).is_err());
    }
}

// Charts

fn chart(s: &DeckSession) -> &Chart {
    match &s.slides()[0].elements[0].kind {
        ElementKind::Chart(chart) => chart,
        _ => panic!("no editable chart"),
    }
}

#[test]
fn a_combined_chart_has_two_plots_two_axes_and_its_workbook() {
    for (kind, secondary) in [
        (Kind::Line, true),
        (Kind::Line, false),
        (Kind::Area, true),
        (Kind::Bar, true),
    ] {
        let mut c = Chart::starter(false);
        c.series[1].kind = Some(kind);
        c.series[1].secondary = secondary;
        c.series[1].values = vec![0.1, 0.2, 0.15, 0.4];
        if secondary {
            c.second_axis = "Share".into();
        }
        assert!(c.combined());
        assert_eq!(c.on_second(1), secondary);
        assert!(!c.on_second(0));
        let (s, _) = with(ElementKind::Chart(c.clone()));
        let bytes = write_pptx_bytes(&s).unwrap();
        publish(&format!("combo-{}-{secondary}.pptx", kind.id()), &bytes);
        let parts = unzip(&bytes);
        let xml = all_text(&parts, "ppt/charts/chart", ".xml");
        assert!(xml.contains("<c:barChart>"));
        assert_eq!(xml.matches("<c:valAx>").count(), 1 + usize::from(secondary));
        assert_eq!(xml.matches("<c:catAx>").count(), 1 + usize::from(secondary));
        // The workbook has the numbers of both.
        let book = parts.iter().find(|(path, _)| path.ends_with(".xlsx"));
        let sheet = text(&unzip(book.unwrap().1), "xl/worksheets/sheet1.xml");
        assert!(sheet.contains("0.15") && sheet.contains("Year 2"));
        for (name, bytes) in both(&s) {
            let again = read(&bytes);
            let got = chart(&again);
            assert_eq!(got.kind_of(0), Kind::Column, "{name}");
            assert_eq!(got.kind_of(1), kind, "{name}");
            assert_eq!(got.on_second(1), secondary, "{name}");
            assert_eq!(got.second_axis, c.second_axis, "{name}");
            assert_eq!(got.series[1].values, c.series[1].values, "{name}");
        }
    }
}

#[test]
fn a_series_on_its_own_axis_fills_the_height_of_the_chart() {
    // Beside values of thousands a share would lie on the floor.
    let mut c = Chart::starter(false);
    c.series[0].values = vec![4000., 7000., 5000., 8000.];
    c.series[1].values = vec![0.1, 0.9, 0.5, 0.7];
    c.series[1].kind = Some(Kind::Line);
    let flat = c.preview().unwrap();
    c.series[1].secondary = true;
    let tall = c.preview().unwrap();
    let words = |slide: &shara2e7_core::Slide| slide.paragraphs.len();
    // The second axis has labels of its own.
    assert!(words(&tall) > words(&flat));
}

#[test]
fn modern_charts_are_drawn_edited_and_saved_as_such() {
    for kind in [Kind::Waterfall, Kind::Funnel, Kind::Treemap] {
        let mut c = Chart::starter(false);
        c.kind = kind;
        c.series.truncate(1);
        c.series[0].values = vec![120., 60., 30., 210.];
        c.labels = true;
        if kind == Kind::Waterfall {
            c.totals = vec![3];
        }
        assert!(kind.modern() && !kind.combines());
        let preview = c.preview().unwrap();
        assert!(preview.page.items.len() > 4, "{kind:?}");
        let (s, _) = with(ElementKind::Chart(c.clone()));
        let bytes = write_pptx_bytes(&s).unwrap();
        publish(&format!("modern-{}.pptx", kind.id()), &bytes);
        let parts = unzip(&bytes);
        let modern = parts
            .values()
            .filter(|data| String::from_utf8_lossy(data).contains("<cx:chartSpace"))
            .count();
        assert_eq!(modern, 1, "{kind:?}");
        // Programs that do not know these charts show the fallback.
        let slide = text(&parts, "ppt/slides/slide1.xml");
        assert!(slide.contains("AlternateContent") && slide.contains("Fallback"));
        for (name, bytes) in both(&s) {
            let again = read(&bytes);
            let got = chart(&again);
            assert_eq!(got.kind, kind, "{name}");
            assert_eq!(got.categories, c.categories, "{name}");
            assert_eq!(got.series[0].values, c.series[0].values, "{name}");
            assert_eq!(got.totals, c.totals, "{name}");
            // It is edited like any other chart.
            let mut again = read(&bytes);
            let id = again.slides()[0].elements[0].id;
            let mut next = chart(&again).clone();
            next.add_category("5").unwrap();
            next.remove_category(0).unwrap();
            next.connectors = false;
            again.set_chart(0, id, next.clone()).unwrap();
            let saved = read(&write_pptx_bytes(&again).unwrap());
            assert_eq!(chart(&saved).categories, next.categories, "{name}");
            assert_eq!(chart(&saved).totals, next.totals, "{name}");
        }
    }
}

#[test]
fn rows_and_series_of_a_chart_come_and_go_with_what_belongs_to_them() {
    let mut c = Chart::starter(false);
    c.kind = Kind::Waterfall;
    c.totals = vec![1, 3];
    c.remove_category(0).unwrap();
    assert_eq!(c.totals, [0, 2]);
    c.remove_category(0).unwrap();
    assert_eq!(c.totals, [1]);
    c.add_series("Year 3").unwrap();
    assert_eq!(c.series[2].values, vec![0.; 2]);
    c.remove_series(0).unwrap();
    c.remove_series(0).unwrap();
    assert!(c.remove_series(0).is_err(), "a chart needs a series");
    assert!(c.remove_series(9).is_err());
    c.series[0].kind = Some(Kind::Pie);
    assert!(c.validate().is_err(), "a pie beside columns");
}

// Masters

#[test]
fn objects_made_on_a_master_show_on_its_slides_and_can_be_undone() {
    let mut s = blank();
    let designs = s.designs().unwrap();
    let master = designs.iter().find(|d| d.master).unwrap().path.clone();
    let shown = |s: &DeckSession| s.to_deck().unwrap().slide(0).unwrap().page.items.len();
    let empty = shown(&s);

    let mut sheet = s.design_sheet(&master).unwrap();
    assert_eq!(sheet.slide_count(), 1);
    let a = sheet
        .add_element(0, Box2::new(20., 20., 80., 40.), shape([200, 30, 30, 255]))
        .unwrap();
    let b = sheet
        .add_element(0, Box2::new(120., 20., 80., 40.), shape([30, 30, 200, 255]))
        .unwrap();
    sheet.group_elements(0, &[a, b]).unwrap();
    let mut chart = Chart::starter(false);
    chart.title = "Footer chart".into();
    sheet
        .add_element(
            0,
            Box2::new(600., 380., 300., 140.),
            ElementKind::Chart(chart),
        )
        .unwrap();
    s.set_design_sheet(&master, &sheet).unwrap();
    assert!(shown(&s) > empty);
    let kinds = |s: &DeckSession| -> Vec<String> {
        let all = s.designs().unwrap();
        let design = all.iter().find(|d| d.path == master).unwrap();
        design.objects.iter().map(|o| o.kind.clone()).collect()
    };
    let made = kinds(&s);
    assert!(made.iter().any(|k| k == "group") && made.iter().any(|k| k == "chart"));
    // None of it is on the slide itself.
    assert!(s.slides()[0].elements.is_empty());

    // Move the group as a whole.
    let mut sheet = s.design_sheet(&master).unwrap();
    let group: Vec<_> = sheet.slides()[0]
        .elements
        .iter()
        .filter(|el| !el.groups.is_empty())
        .map(|el| el.id)
        .collect();
    assert_eq!(group.len(), 2);
    sheet.move_elements(0, &group, 30., 10.).unwrap();
    s.set_design_sheet(&master, &sheet).unwrap();
    let moved = s.design_sheet(&master).unwrap();
    let slide = &moved.slides()[0];
    let group: Vec<_> = slide
        .elements
        .iter()
        .filter(|el| !el.groups.is_empty())
        .map(|el| el.id)
        .collect();
    let frame = slide.frame(&group).unwrap();
    assert!((frame.x - 50.).abs() < 0.1 && (frame.y - 30.).abs() < 0.1);

    let bytes = write_pptx_bytes(&s).unwrap();
    publish("master-objects.pptx", &bytes);
    assert_eq!(kinds(&read(&bytes)), made);
    assert!(s.undo());
    assert!(s.undo());
    assert_eq!(shown(&s), empty);
    assert!(s.redo());
    assert_eq!(kinds(&s), made);
}

#[test]
fn a_design_without_changes_is_no_step_to_undo() {
    let mut s = blank();
    let path = s.designs().unwrap()[0].path.clone();
    let sheet = s.design_sheet(&path).unwrap();
    s.set_design_sheet(&path, &sheet).unwrap();
    assert!(!s.can_undo());
    assert!(s.design_sheet("ppt/slideMasters/none.xml").is_err());
}

#[test]
fn a_layout_paints_its_objects_with_its_own_use_of_the_colours() {
    const LAYOUT: &str = "ppt/slideLayouts/slideLayout1.xml";
    // There accent 1 is what accent 2 is on the master.
    let map = r#"</p:cSld><p:clrMapOvr><a:overrideClrMapping bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent2" accent2="accent1" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/></p:clrMapOvr>"#;
    let mut parts = unzip(&write_pptx_bytes(&blank()).unwrap());
    let layout = text(&parts, LAYOUT);
    assert!(!layout.contains("clrMapOvr"));
    let layout = layout.replace("</p:cSld>", map);
    parts.insert(LAYOUT.into(), layout.into_bytes());
    let mut s = read(&samples::zip_up(&parts));
    let designs = s.designs().unwrap();
    let master = designs.iter().find(|d| d.master).unwrap().path.clone();
    let layout = designs.iter().find(|d| !d.master).unwrap().path.clone();

    let usual = s.design_sheet(&master).unwrap().theme_colors(0);
    let mut sheet = s.design_sheet(&layout).unwrap();
    let own = sheet.theme_colors(0);
    assert_ne!(usual[4], usual[5]);
    assert_eq!((own[4], own[5]), (usual[5], usual[4]));
    for (path, color) in [(&layout, usual[5]), (&master, usual[4])] {
        if *path == master {
            sheet = s.design_sheet(path).unwrap();
        }
        let id = sheet
            .add_element(0, Box2::new(20., 20., 80., 40.), shape([1, 2, 3, 255]))
            .unwrap();
        let accent = Decoration::Fill(Brush::Solid(Some(Ink::Theme(4, 255))));
        sheet.decorate(0, id, accent).unwrap();
        // The page to edit it on shows the colour it has there.
        let page = sheet.to_deck().unwrap().slide(0).unwrap();
        let painted = page.page.items.iter().any(|item| match item {
            Item::Shape(shape) => matches!(&shape.fill, Some(Fill::Solid(c)) if *c == color),
            _ => false,
        });
        assert!(painted, "{path}");
        s.set_design_sheet(path, &sheet).unwrap();
    }
    let xml = text(&unzip(&write_pptx_bytes(&s).unwrap()), &layout);
    assert!(xml.contains("overrideClrMapping") && xml.contains(r#"schemeClr val="accent1""#));
}

// Radial gradients

fn stops() -> Vec<(u32, Ink)> {
    vec![
        (0, Ink::Rgb([255, 255, 255, 255])),
        (40000, Ink::Rgb([255, 170, 0, 128])),
        (100000, Ink::Rgb([20, 40, 90, 255])),
    ]
}

#[test]
fn radial_fills_keep_their_focus_rings_and_colours() {
    for (rings, name) in Rings::ALL.into_iter().zip(["circle", "rect", "shape"]) {
        for focus in Focus::ALL {
            let (mut s, id) = with(shape([255; 4]));
            let radial = Radial { focus, rings };
            let brush = Brush::Radial(radial, stops());
            s.decorate(0, id, Decoration::Fill(brush)).unwrap();
            let bytes = write_pptx_bytes(&s).unwrap();
            publish(&format!("radial-{name}-{focus:?}.pptx"), &bytes);
            let xml = text(&unzip(&bytes), "ppt/slides/slide1.xml");
            assert!(xml.contains(&format!(r#"<a:path path="{name}""#)), "{xml}");
            assert_eq!(xml.matches("<a:gs pos=").count(), 3);
            assert!(xml.contains("FFAA00") && xml.contains("<a:alpha"));
            // A saved file says the same after it is opened and saved again.
            let mut again = read(&bytes);
            let id = again.slides()[0].elements[0].id;
            again.move_element(0, id, 5., 0.).unwrap();
            let twice = text(
                &unzip(&write_pptx_bytes(&again).unwrap()),
                "ppt/slides/slide1.xml",
            );
            let path = |xml: &str| xml.split("<a:path").nth(1).map(|v| v[..60].to_owned());
            assert_eq!(path(&twice), path(&xml));
        }
    }
}

#[test]
fn radial_fills_are_radial_in_opendocument() {
    let (mut s, id) = with(shape([255; 4]));
    let radial = Radial {
        focus: Focus::BottomRight,
        rings: Rings::Circle,
    };
    s.decorate(0, id, Decoration::Fill(Brush::Radial(radial, stops())))
        .unwrap();
    let bytes = write_odp_bytes(&s, None).unwrap();
    let parts = unzip(&bytes);
    let xml = text(&parts, "content.xml") + &text(&parts, "styles.xml");
    let gradient = xml.split("<draw:gradient").nth(1).expect("no gradient");
    let gradient = gradient.split('>').next().unwrap();
    assert!(gradient.contains(r#"draw:style="radial""#), "{gradient}");
    assert!(gradient.contains(r#"draw:cx="100%""#) && gradient.contains(r#"draw:cy="100%""#));
    // Back in PowerPoint it is the same gradient.
    let pptx = write_pptx_bytes(&read(&bytes)).unwrap();
    let xml = text(&unzip(&pptx), "ppt/slides/slide1.xml");
    assert!(xml.contains(r#"<a:path path="circle"><a:fillToRect l="100000" t="100000""#));
    assert_eq!(xml.matches("<a:gs pos=").count(), 3);
}

#[test]
fn slides_and_masters_can_have_a_radial_background() {
    let colours = vec![(0, [255; 4]), (100000, [20, 40, 90, 255])];
    let back = Background::Radial {
        radial: Radial {
            focus: Focus::TopLeft,
            rings: Rings::Rect,
        },
        stops: colours,
    };
    let mut s = blank();
    s.set_background(0, back.clone(), false).unwrap();
    for (name, bytes) in both(&s) {
        let again = read(&bytes);
        assert_eq!(
            again.slides()[0].background_fill.as_ref(),
            Some(&back),
            "{name}"
        );
    }

    let words = back.design().unwrap();
    let mut s = blank();
    let master = |s: &DeckSession| {
        let all = s.designs().unwrap();
        all.into_iter().find(|d| d.master).unwrap()
    };
    let path = master(&s).path;
    s.edit_design(&path, DesignEdit::Background(words.clone()))
        .unwrap();
    assert_eq!(master(&s).background, words);
    let bytes = write_pptx_bytes(&s).unwrap();
    publish("master-radial.pptx", &bytes);
    assert_eq!(master(&read(&bytes)).background, words);
    let odp = write_odp_bytes(&s, None).unwrap();
    assert_eq!(master(&read(&odp)).background, words);
    assert!(s.undo());
    assert_ne!(master(&s).background, words);
    // Words that are no gradient change nothing.
    for wrong in ["radial 9 0|0 FFFFFFFF|100000 000000FF", "radial 0 0", "red"] {
        let edit = DesignEdit::Background(wrong.into());
        assert!(s.edit_design(&path, edit).is_err(), "{wrong}");
    }
}

// Crop shapes

#[test]
fn a_picture_is_cut_to_every_shape_in_both_formats() {
    let names: std::collections::BTreeSet<_> = Mask::ALL
        .iter()
        .flat_map(|m| [m.name(false), m.name(true)])
        .collect();
    assert_eq!(names.len(), 24);
    for mask in Mask::ALL {
        assert_eq!(Mask::find(mask.id()), Some(mask));
        let mut s = blank();
        let pixels = [200, 60, 30, 255].repeat(16);
        let id = s
            .insert_picture(0, Picture::from_rgba(4, 4, pixels).unwrap())
            .unwrap();
        let effects = |s: &DeckSession| match &s.slides()[0].elements[0].kind {
            ElementKind::Image { effects, .. } => *effects,
            _ => panic!("no picture"),
        };
        let mut now = effects(&s);
        now.mask = mask;
        s.set_picture_effects(0, id, now).unwrap();
        for (name, bytes) in both(&s) {
            assert_eq!(effects(&read(&bytes)).mask, mask, "{name} {mask:?}");
        }
        let bytes = write_pptx_bytes(&s).unwrap();
        publish(&format!("mask-{}.pptx", mask.id()), &bytes);
        let xml = text(&unzip(&bytes), "ppt/slides/slide1.xml");
        assert!(xml.contains(&format!(r#"prst="{}""#, mask.id())), "{xml}");
        if mask != Mask::Rectangle {
            assert!(s.undo());
            assert_eq!(effects(&s).mask, Mask::Rectangle);
        }
    }
}
