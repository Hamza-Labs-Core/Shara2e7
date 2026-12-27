// SPDX-License-Identifier: MPL-2.0
use shara2e7_core::chart::{Chart, Kind};
use shara2e7_render::{render, thumbnail};

fn preview(c: &Chart) -> shara2e7_core::Slide {
    #[cfg(not(feature = "bundled-fonts"))]
    {
        static FONT: std::sync::Once = std::sync::Once::new();
        FONT.call_once(|| {
            let bytes = include_bytes!("../../core/tests/fixtures/test-ink.ttf");
            shara2e7_render::FontRegistry::default()
                .register("Carlito", 400, false, bytes, 0)
                .unwrap();
        });
    }
    let slide = c.preview().unwrap();
    assert!(!slide.truncated);
    slide
}

#[test]
fn chart_marks_survive_thumbnail_scaling_and_rtl_changes_order() {
    for kind in [
        Kind::Column,
        Kind::Bar,
        Kind::Area,
        Kind::Line,
        Kind::Pie,
        Kind::Doughnut,
        Kind::Scatter,
    ] {
        let mut c = Chart::starter(false);
        c.kind = kind;
        c.legend = false;
        c.title.clear();
        let slide = preview(&c);
        let pix = thumbnail(&slide).unwrap();
        assert!(
            pix.data()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[2].saturating_sub(p[0]) > 40),
            "{kind:?}"
        );
        if !matches!(kind, Kind::Pie | Kind::Doughnut) {
            let before = render(&slide, 640).unwrap();
            c.rtl = true;
            assert_ne!(before.data(), render(&preview(&c), 640).unwrap().data())
        }
    }
}
#[test]
fn arabic_title_and_labels_are_slide_text() {
    let mut c = Chart::starter(true);
    let page = preview(&c);
    assert!(
        page.paragraphs
            .iter()
            .any(|p| p.rtl && p.text == "المبيعات")
    );
    c.labels = true;
    let labelled = preview(&c);
    let added = labelled.paragraphs.len() - page.paragraphs.len();
    assert_eq!(added, c.categories.len() * c.series.len());
}

// The runtime test font has just one glyph, U+0049. Exercise Arabic
// outlines with the bundled faces and the runtime registration path with I.
#[test]
fn title_has_drawable_glyphs() {
    let mut c = Chart::starter(true);
    if !cfg!(feature = "bundled-fonts") {
        c.title = "I".into();
    }
    let page = preview(&c);
    assert!(
        page.runs
            .iter()
            .any(|run| run.line.text == c.title && !run.line.glyphs.is_empty())
    );
}
