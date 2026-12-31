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

/// How many pixels of the drawing are painted like this.
fn painted(pix: &shara2e7_render::Pixmap, [r, g, b]: [u8; 3]) -> usize {
    let near = |a: u8, b: u8| a.abs_diff(b) <= 3;
    let pixels = pix.data().as_chunks::<4>().0.iter();
    pixels
        .filter(|p| near(p[0], r) && near(p[1], g) && near(p[2], b))
        .count()
}

/// Columns of two axes with the same proportions would be the same rectangles.
#[test]
fn columns_and_bars_of_two_axes_stand_side_by_side() {
    const RED: [u8; 3] = [200, 20, 30];
    const BLUE: [u8; 3] = [20, 40, 210];
    const GREEN: [u8; 3] = [10, 140, 60];
    let opaque = |[r, g, b]: [u8; 3]| [r, g, b, 255];
    for kind in [Kind::Column, Kind::Bar] {
        for (stacked, rtl) in [(false, false), (false, true), (true, false)] {
            let mut c = Chart::starter(rtl);
            c.kind = kind;
            c.stacked = stacked;
            c.legend = false;
            c.title.clear();
            c.series[0].values = vec![10., 20., 30., 40.];
            c.series[0].color = opaque(RED);
            c.series[1].values = vec![1000., 2000., 3000., 4000.];
            c.series[1].color = opaque(BLUE);
            c.series[1].secondary = true;
            assert!(c.on_second(1));
            let pix = render(&preview(&c), 640).unwrap();
            let (red, blue) = (painted(&pix, RED), painted(&pix, BLUE));
            let what = format!("{kind:?} stacked: {stacked} rtl: {rtl}");
            assert!(red > 500, "{what}: {red} red pixels");
            // They have the same heights, so as much is seen of each.
            let apart = red.abs_diff(blue) as f32 / red as f32;
            assert!(apart < 0.1, "{what}: {red} and {blue}");

            // A third one on the first axis has its own place too.
            if !stacked {
                let mut third = c.series[0].clone();
                third.color = opaque(GREEN);
                c.series.push(third);
                let pix = render(&preview(&c), 640).unwrap();
                let seen = [RED, BLUE, GREEN].map(|ink| painted(&pix, ink));
                let least = *seen.iter().min().unwrap();
                let most = *seen.iter().max().unwrap();
                assert!(least > 300 && least * 10 > most * 8, "{what}: {seen:?}");
            }
        }
    }
}

/// An area of the second axis is behind the columns and lines of the first.
#[test]
fn an_area_hides_no_columns_or_lines_of_the_other_axis() {
    const RED: [u8; 3] = [200, 20, 30];
    const GREEN: [u8; 3] = [10, 140, 60];
    let opaque = |[r, g, b]: [u8; 3]| [r, g, b, 255];
    for (area_second, rtl) in [(true, false), (true, true), (false, false)] {
        let mut c = Chart::starter(rtl);
        c.kind = Kind::Column;
        c.legend = false;
        c.title.clear();
        let mut line = c.series[0].clone();
        c.series[0].values = vec![0., 1., 0., 1.];
        c.series[0].color = opaque(RED);
        c.series[0].secondary = !area_second;
        c.series[1].values = vec![100.; 4];
        c.series[1].kind = Some(Kind::Area);
        c.series[1].secondary = area_second;
        line.values = vec![0.8, 0.3, 0.6, 0.4];
        line.kind = Some(Kind::Line);
        line.color = opaque(GREEN);
        line.secondary = !area_second;
        c.series.push(line);
        assert_ne!(c.on_second(0), c.on_second(1));
        let mut seen = |alpha: u8| {
            c.series[1].color = [20, 40, 210, alpha];
            let pix = render(&preview(&c), 1280).unwrap();
            [RED, GREEN].map(|ink| painted(&pix, ink))
        };
        // As much is seen of them as with an area that is clear.
        let (clear, covered) = (seen(0), seen(255));
        for (clear, covered) in clear.into_iter().zip(covered) {
            let what = format!("second: {area_second} rtl: {rtl} {clear} {covered}");
            assert!(clear > 60, "{what}");
            assert!(covered * 10 >= clear * 9, "{what}");
        }
    }
}
