// SPDX-License-Identifier: MPL-2.0
use shara2e7_core::chart::{Chart, Kind};
use shara2e7_render::{render, thumbnail};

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
        let slide = c.preview().unwrap();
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
            assert_ne!(
                before.data(),
                render(&c.preview().unwrap(), 640).unwrap().data()
            )
        }
    }
}
#[test]
fn arabic_is_shaped_and_data_labels_are_text() {
    let mut c = Chart::starter(true);
    let page = c.preview().unwrap();
    assert!(
        page.runs
            .iter()
            .any(|run| run.line.text.contains("المبيعات") && !run.line.glyphs.is_empty())
    );
    c.labels = true;
    assert!(c.preview().unwrap().runs.len() > page.runs.len());
}
