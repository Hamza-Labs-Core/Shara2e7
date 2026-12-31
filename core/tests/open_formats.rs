// SPDX-License-Identifier: MPL-2.0
use shara2e7_core::{
    Box2, DeckFormat,
    chart::{Chart, Kind as ChartKind, Series},
    edit::{
        DeckSession, DesignEdit, DesignObject, ElementKind, Hyperlink, ImageFormat, Mark,
        ShapeKind, SlideAspect, SlideLayoutKind, TableCell, TableRow, TextAlign, TextParagraph,
    },
    open, open_markdown_deck,
    write::{
        write_deck_bytes, write_fodp_bytes, write_native_bytes, write_odp_bytes, write_otp_bytes,
    },
    write_markdown_deck,
};
use std::io::{Cursor, Read};

#[cfg(not(feature = "bundled-fonts"))]
mod common;

fn setup_fonts() {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
}

fn sample_png() -> Vec<u8> {
    let img = image::RgbImage::from_fn(4, 3, |x, y| {
        image::Rgb([(x * 40) as u8, (y * 60) as u8, 180])
    });
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn build_rich_session() -> (DeckSession, Vec<u8>) {
    setup_fonts();
    let mut session =
        DeckSession::new_with_layout(SlideAspect::Standard4x3, SlideLayoutKind::Title, true)
            .unwrap();
    session.apply_theme(2).unwrap();
    session.set_theme_font(1, "Noto Naskh Arabic").unwrap();

    let base_master = session.designs().unwrap()[0].path.clone();
    let master = session
        .edit_design(&base_master, DesignEdit::AddMaster("OpenMaster".into()))
        .unwrap();
    session
        .edit_design(&master, DesignEdit::Background("F3FAF4".into()))
        .unwrap();
    session
        .edit_design(
            &master,
            DesignEdit::Put(DesignObject {
                id: 0,
                kind: "rect".into(),
                name: "Banner".into(),
                bounds: [24.0, 18.0, 180.0, 28.0],
                color: "116344".into(),
                points: 18,
                rtl: true,
            }),
        )
        .unwrap();
    let layout = session
        .edit_design(&master, DesignEdit::AddLayout("OpenLayout".into()))
        .unwrap();
    session.edit_design(&layout, DesignEdit::Apply(0)).unwrap();

    let title_id = session.slides()[0].elements[0].id;
    session
        .set_shape_paragraphs(
            0,
            title_id,
            vec![TextParagraph::plain("عرض الوثائق المفتوحة", 36.0, true)],
        )
        .unwrap();

    let mut bullet_a = TextParagraph::plain("النقطة الأولى", 20.0, true);
    bullet_a.list.set(Mark::Sign('•'), 20.0);
    let mut bullet_b = TextParagraph::plain("تفصيل فرعي", 18.0, true);
    bullet_b.list.set_level(1);
    bullet_b.list.set(Mark::Sign('•'), 18.0);
    session
        .add_element(
            0,
            Box2::new(48.0, 220.0, 620.0, 180.0),
            ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: vec![bullet_a, bullet_b],
            },
        )
        .unwrap();
    session
        .set_slide_notes(0, "ملاحظات المتحدث\nSecond line".into())
        .unwrap();

    session
        .add_slide(Some(0), SlideLayoutKind::Blank, true)
        .unwrap();
    session
        .add_element(
            1,
            Box2::new(40.0, 36.0, 300.0, 100.0),
            ElementKind::Table {
                style: Default::default(),
                rtl: true,
                col_widths: vec![150.0, 150.0],
                rows: vec![
                    TableRow {
                        origin: Default::default(),
                        height: 50.0,
                        cells: vec![
                            TableCell::text("المدينة", true),
                            TableCell::text("العدد", true),
                        ],
                    },
                    TableRow {
                        origin: Default::default(),
                        height: 50.0,
                        cells: vec![
                            TableCell::text("القاهرة", true),
                            TableCell::text("42", true),
                        ],
                    },
                ],
            },
        )
        .unwrap();

    let chart = Chart {
        kind: ChartKind::Column,
        title: "المبيعات الفصلية".into(),
        categories: vec!["الربع 1".into(), "الربع 2".into()],
        series: vec![Series {
            name: "الإيرادات".into(),
            values: vec![12.5, 19.0],
            color: [17, 99, 68, 255],
            ..Default::default()
        }],
        legend: true,
        rtl: true,
        labels: false,
        stacked: false,
        percent: false,
        slices: vec![],
        axes: Default::default(),
        ..Default::default()
    };
    session
        .add_element(
            1,
            Box2::new(370.0, 36.0, 310.0, 200.0),
            ElementKind::Chart(chart),
        )
        .unwrap();

    session
        .add_element(
            1,
            Box2::new(40.0, 270.0, 160.0, 110.0),
            ElementKind::Shape {
                shape: ShapeKind::Diamond,
                fill: Some([17, 99, 68, 255]),
                stroke: Some(([16, 46, 36, 255], 2.0)),
                paragraphs: vec![TextParagraph::plain("هدف", 18.0, true)],
            },
        )
        .unwrap();

    let png = sample_png();
    session
        .add_element(
            1,
            Box2::new(240.0, 270.0, 140.0, 105.0),
            ElementKind::Image {
                format: ImageFormat::Png,
                bytes: png.clone().into(),
                alt: "Harbour diagram".into(),
                crop: Default::default(),
                effects: Default::default(),
                lock_ratio: true,
            },
        )
        .unwrap();

    (session, png)
}

#[test]
fn fodp_and_odp_round_trip_dimensions_masters_themes_rtl_lists_tables_charts_notes_shapes_images() {
    let (session, png) = build_rich_session();
    let expected_colors = session.theme_colors(0);
    let expected_fonts = session.theme_fonts();

    let fodp = write_fodp_bytes(&session, None).unwrap();
    assert!(!fodp.starts_with(b"PK"));
    let fodp_xml = std::str::from_utf8(&fodp).unwrap();
    assert!(fodp_xml.contains("<office:document"));
    assert!(
        fodp_xml.contains(r#"office:mimetype="application/vnd.oasis.opendocument.presentation""#)
    );
    assert!(fodp_xml.contains("<office:binary-data>"));

    let odp = write_odp_bytes(&session, None).unwrap();
    for (bytes, expected_fmt) in [(&fodp, DeckFormat::Fodp), (&odp, DeckFormat::Odp)] {
        let deck = open(bytes).unwrap();
        assert_eq!(deck.source_format(), Some(expected_fmt));
        assert_eq!(deck.len(), 2);

        let slide0 = deck.slide(0).unwrap();
        let slide1 = deck.slide(1).unwrap();
        assert!(!slide0.truncated && !slide1.truncated);
        assert!((slide0.page.width - 720.0).abs() < 0.5);
        assert!((slide0.page.height - 540.0).abs() < 0.5);
        assert_eq!(slide0.notes, "ملاحظات المتحدث\nSecond line");

        let (reopened, flattened) =
            DeckSession::import(&deck, |_| anyhow::bail!("unexpected raster fallback")).unwrap();
        assert!(!flattened);
        assert_eq!(reopened.source_format(), Some(expected_fmt));
        assert!((reopened.width() - 720.0).abs() < 0.5);
        assert!((reopened.height() - 540.0).abs() < 0.5);
        assert_eq!(reopened.theme_colors(0), expected_colors);
        assert_eq!(reopened.theme_fonts(), expected_fonts);

        let designs = reopened.designs().unwrap();
        let open_master = designs
            .iter()
            .find(|d| d.master && d.name == "OpenMaster")
            .unwrap();
        assert_eq!(open_master.background, "F3FAF4");
        assert!(designs.iter().any(|d| !d.master && d.name == "OpenLayout"));

        assert_eq!(reopened.slides()[0].notes, "ملاحظات المتحدث\nSecond line");
        let has_rtl_title = reopened.slides()[0].elements.iter().any(|el| {
            matches!(&el.kind, ElementKind::Shape { paragraphs, .. }
                if paragraphs.iter().any(|p| p.rtl && p.plain_text() == "عرض الوثائق المفتوحة"))
        });
        assert!(has_rtl_title);

        let has_nested_bullets = reopened.slides()[0].elements.iter().any(|el| {
            matches!(&el.kind, ElementKind::Shape { paragraphs, .. }
                if paragraphs.len() == 2
                    && paragraphs[0].rtl
                    && paragraphs[0].list.shows()
                    && paragraphs[0].list.level() == 0
                    && paragraphs[1].list.shows()
                    && paragraphs[1].list.level() == 1)
        });
        assert!(has_nested_bullets);

        let slide1_els = &reopened.slides()[1].elements;
        assert!(slide1_els.iter().any(|el| {
            matches!(&el.kind, ElementKind::Table { rtl: true, rows, .. }
                if rows.len() == 2
                    && rows[0].cells[0].paragraphs[0].plain_text() == "المدينة"
                    && rows[1].cells[1].paragraphs[0].plain_text() == "42")
        }));
        assert!(slide1_els.iter().any(|el| {
            matches!(&el.kind, ElementKind::Chart(c)
                if c.rtl && c.title == "المبيعات الفصلية" && c.series[0].values == vec![12.5, 19.0])
        }));
        assert!(slide1_els.iter().any(|el| {
            matches!(
                &el.kind,
                ElementKind::Shape {
                    shape: ShapeKind::Diamond,
                    fill: Some([17, 99, 68, 255]),
                    ..
                }
            )
        }));
        assert!(slide1_els.iter().any(|el| {
            matches!(&el.kind, ElementKind::Image { format: ImageFormat::Png, bytes: img, alt, .. }
                if img.as_ref() == png.as_slice() && alt == "Harbour diagram")
        }));
    }
}

#[test]
fn fodp_enforces_strict_xml_security_and_mimetype_limits() {
    setup_fonts();
    let dtd = br#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE office:document [<!ENTITY x "boom">]>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
  office:mimetype="application/vnd.oasis.opendocument.presentation">
  <office:body><office:presentation><draw:page draw:name="&x;"/></office:presentation></office:body>
</office:document>"#;
    assert!(open(dtd).is_err());

    let wrong_mime = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
  office:mimetype="application/vnd.oasis.opendocument.text">
  <office:body><office:presentation><draw:page draw:name="Slide 1"/></office:presentation></office:body>
</office:document>"#;
    assert!(open(wrong_mime).is_err());

    let deep = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" office:mimetype="application/vnd.oasis.opendocument.presentation"><office:body><office:presentation><draw:page>{}{}</draw:page></office:presentation></office:body></office:document>"#,
        "<draw:g>".repeat(70),
        "</draw:g>".repeat(70),
    );
    assert!(open(deep.as_bytes()).is_err());

    let huge_attr = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" office:mimetype="application/vnd.oasis.opendocument.presentation"><office:body><office:presentation><draw:page draw:name="{}"/></office:presentation></office:body></office:document>"#,
        "A".repeat(5000),
    );
    assert!(open(huge_attr.as_bytes()).is_err());

    let oversized = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" office:mimetype="application/vnd.oasis.opendocument.presentation"><office:body><office:presentation><draw:page>{}</draw:page></office:presentation></office:body></office:document>"#,
        " ".repeat(6 * 1024 * 1024 + 1024),
    );
    assert!(open(oversized.as_bytes()).is_err());

    let bad_b64 = br#"<?xml version="1.0" encoding="UTF-8"?>
<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0"
  xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"
  xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0"
  office:mimetype="application/vnd.oasis.opendocument.presentation">
  <office:body><office:presentation><draw:page draw:name="Slide 1">
    <draw:frame svg:width="4cm" svg:height="4cm"><draw:image><office:binary-data>A</office:binary-data></draw:image></draw:frame>
  </draw:page></office:presentation></office:body>
</office:document>"#;
    assert!(open(bad_b64).is_err());
}

#[test]
fn otp_template_reads_and_writes_with_template_mimetype_and_manifest() {
    setup_fonts();
    let mut session = DeckSession::new_with_layout(
        SlideAspect::Widescreen16x9,
        SlideLayoutKind::TitleAndContent,
        true,
    )
    .unwrap();
    session.set_slide_notes(0, "قالب عرض مفتوح".into()).unwrap();

    let otp = write_otp_bytes(&session, None).unwrap();
    let mut zip = zip::ZipArchive::new(Cursor::new(&otp)).unwrap();
    {
        let mut first = zip.by_index(0).unwrap();
        assert_eq!(first.name().unwrap(), "mimetype");
        assert_eq!(first.compression(), zip::CompressionMethod::Stored);
        let mut mime = String::new();
        first.read_to_string(&mut mime).unwrap();
        assert_eq!(
            mime,
            "application/vnd.oasis.opendocument.presentation-template"
        );
    }
    {
        let mut manifest_entry = zip.by_name("META-INF/manifest.xml").unwrap();
        let mut manifest = String::new();
        manifest_entry.read_to_string(&mut manifest).unwrap();
        assert!(manifest.contains(
            r#"manifest:media-type="application/vnd.oasis.opendocument.presentation-template""#
        ));
    }

    let deck = open(&otp).unwrap();
    assert_eq!(deck.source_format(), Some(DeckFormat::Otp));
    let (imported, flattened) =
        DeckSession::import(&deck, |_| anyhow::bail!("unexpected flatten")).unwrap();
    assert!(!flattened);
    assert_eq!(imported.source_format(), Some(DeckFormat::Otp));
    assert_eq!(imported.slides()[0].notes, "قالب عرض مفتوح");
}

#[test]
fn markdown_slide_deck_parses_auto_detects_and_round_trips_rich_slides() {
    setup_fonts();
    for plain in [
        &b"before"[..],
        &b"another program"[..],
        &b"a picture"[..],
        &b"x"[..],
    ] {
        assert!(open(plain).is_err());
    }

    let markdown = "\
---
theme: default
paginate: true
---

# عرض مفتوح المصدر
## العنوان الفرعي للعرض

<!-- notes: ملاحظة الشريحة الأولى -->

---

# Key Features

- First **bold** feature
  - Nested *italic* detail with `inline_code()`
- Visit [Shara2e7](https://example.org)

1. Step one
2. Step two

>Speaker notes line one
> Line two

---

# جدول البيانات

| المدينة | النسبة |
| --- | ---: |
| دمشق | 95% |
| القاهرة | 88% |
";

    let via_explicit = open_markdown_deck(markdown.as_bytes()).unwrap();
    let deck = open(markdown.as_bytes()).unwrap();
    assert_eq!(via_explicit.len(), 3);
    assert_eq!(deck.len(), 3);
    assert_eq!(deck.source_format(), Some(DeckFormat::Markdown));

    assert_eq!(deck.slide(0).unwrap().notes, "ملاحظة الشريحة الأولى");
    assert_eq!(
        deck.slide(1).unwrap().notes,
        "Speaker notes line one\nLine two"
    );

    let (session, flattened) =
        DeckSession::import(&deck, |_| anyhow::bail!("unexpected flatten")).unwrap();
    assert!(!flattened);
    assert_eq!(session.source_format(), Some(DeckFormat::Markdown));
    assert_eq!(session.slide_count(), 3);

    // Slide 1: Arabic RTL title + subtitle
    let s0 = &session.slides()[0];
    assert_eq!(s0.notes, "ملاحظة الشريحة الأولى");
    assert!(s0.elements.iter().any(|el| {
        matches!(&el.kind, ElementKind::Shape { paragraphs, .. }
            if paragraphs.iter().any(|p| p.rtl && p.plain_text() == "عرض مفتوح المصدر"))
    }));
    assert!(s0.elements.iter().any(|el| {
        matches!(&el.kind, ElementKind::Shape { paragraphs, .. }
            if paragraphs.iter().any(|p| p.rtl && p.plain_text() == "العنوان الفرعي للعرض"))
    }));

    // Slide 2: bullets, nested level, bold/italic/code/hyperlink runs, numbered list
    let s1 = &session.slides()[1];
    assert_eq!(s1.notes, "Speaker notes line one\nLine two");
    let body_paras: Vec<&TextParagraph> = s1
        .elements
        .iter()
        .filter_map(|el| match &el.kind {
            ElementKind::Shape { paragraphs, .. } => Some(paragraphs.iter()),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(body_paras.iter().any(|p| {
        p.list.shows()
            && p.list.level() == 0
            && p.runs.iter().any(|r| r.bold && r.text.contains("bold"))
    }));
    assert!(body_paras.iter().any(|p| {
        p.list.shows()
            && p.list.level() == 1
            && p.runs.iter().any(|r| r.italic && r.text.contains("italic"))
            && p.runs.iter().any(|r| {
                r.text.contains("inline_code()")
                    && r.font
                        .latin
                        .as_deref()
                        .is_some_and(|f| f.to_ascii_lowercase().contains("mono"))
            })
    }));
    assert!(body_paras.iter().any(|p| {
        p.runs.iter().any(|r| {
            r.text == "Shara2e7"
                && r.hyperlink == Some(Hyperlink::External("https://example.org".into()))
        })
    }));
    assert!(
        body_paras.iter().any(|p| {
            matches!(p.list.mark(), Mark::Number(_, _)) && p.plain_text() == "Step one"
        })
    );

    // Slide 3: GFM table with RTL Arabic cells and right-aligned second column
    let s2 = &session.slides()[2];
    assert!(s2.elements.iter().any(|el| {
        matches!(&el.kind, ElementKind::Table { rtl: true, rows, .. }
            if rows.len() == 3
                && rows[0].cells[0].paragraphs[0].plain_text() == "المدينة"
                && rows[1].cells[0].paragraphs[0].plain_text() == "دمشق"
                && rows[1].cells[1].paragraphs[0].plain_text() == "95%"
                && rows[1].cells[1].paragraphs[0].align == TextAlign::Right)
    }));

    // Serialize back to Markdown and verify lossless round-trip
    let written = write_markdown_deck(&session).unwrap();
    let written_text = std::str::from_utf8(&written).unwrap();
    assert!(written_text.contains("\n---\n"));
    assert!(written_text.contains("# عرض مفتوح المصدر"));
    assert!(written_text.contains("**bold**"));
    assert!(written_text.contains("*italic*"));
    assert!(written_text.contains("`inline_code()`"));
    assert!(written_text.contains("| المدينة | النسبة |"));

    let reopened_deck = open(&written).unwrap();
    assert_eq!(reopened_deck.source_format(), Some(DeckFormat::Markdown));
    assert_eq!(reopened_deck.len(), 3);
    let (reopened_session, _) =
        DeckSession::import(&reopened_deck, |_| anyhow::bail!("unexpected flatten")).unwrap();
    assert_eq!(reopened_session.slides()[0].notes, "ملاحظة الشريحة الأولى");
    assert_eq!(
        reopened_session.slides()[1].notes,
        "Speaker notes line one\nLine two"
    );

    // Plain paragraph followed by a list serializes with a CommonMark blank separator line
    // while consecutive list items remain tight; deeply nested inline formatting stays bounded.
    let para_then_list = "# Heading\n\nIntro paragraph\n\n- Item A\n- Item B\n";
    let ptl_deck = open_markdown_deck(para_then_list.as_bytes()).unwrap();
    let (ptl_session, _) =
        DeckSession::import(&ptl_deck, |_| anyhow::bail!("unexpected flatten")).unwrap();
    let ptl_out = String::from_utf8(write_markdown_deck(&ptl_session).unwrap()).unwrap();
    assert!(ptl_out.contains("Intro paragraph\n\n- Item A\n- Item B"));

    let deep_inline = format!(
        "# Nested\n\n{}**_~~core~~_**{}\n",
        "[".repeat(40),
        "](https://example.org)".repeat(40),
    );
    assert!(open_markdown_deck(deep_inline.as_bytes()).is_ok());

    let run_flood = format!(
        "# Run Budget\n\n{}core{}\n",
        "**_~~".repeat(200),
        "~~_**".repeat(200),
    );
    assert!(open_markdown_deck(run_flood.as_bytes()).is_err());
}

#[test]
fn deck_session_tracks_source_format_and_saves_natively_across_edits_and_undo() {
    setup_fonts();
    let mut base = DeckSession::new_with_layout(
        SlideAspect::Widescreen16x9,
        SlideLayoutKind::TitleAndContent,
        true,
    )
    .unwrap();
    base.set_slide_notes(0, "Initial note".into()).unwrap();

    for fmt in [
        DeckFormat::Markdown,
        DeckFormat::Odp,
        DeckFormat::Fodp,
        DeckFormat::Otp,
    ] {
        let initial = write_deck_bytes(&base, fmt, None).unwrap();
        let deck = open(&initial).unwrap();
        assert_eq!(deck.source_format(), Some(fmt));

        let (mut session, flattened) =
            DeckSession::import(&deck, |_| anyhow::bail!("unexpected flatten")).unwrap();
        assert!(!flattened);
        assert_eq!(session.source_format(), Some(fmt));

        session.set_slide_notes(0, "Edited note".into()).unwrap();
        assert_eq!(session.source_format(), Some(fmt));
        assert!(session.undo());
        assert_eq!(session.source_format(), Some(fmt));
        assert!(session.redo());
        assert_eq!(session.source_format(), Some(fmt));

        let native = write_native_bytes(&session, None).unwrap();
        let saved_deck = open(&native).unwrap();
        assert_eq!(saved_deck.source_format(), Some(fmt));
        assert_eq!(saved_deck.slide(0).unwrap().notes, "Edited note");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn diagnostics_rotating_file_logger_redacts_canary_strings_and_rotates() {
    use shara2e7_core::diagnostics::{
        self, Event as DiagnosticEvent, Format as DiagnosticFormat, RotatingLog,
    };
    setup_fonts();
    let dir = std::env::temp_dir().join(format!(
        "shara2e7-canary-log-dir-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();

    // Direct rotating logger unit check with strict byte cap.
    let direct_dir = dir.join("direct");
    let mut logger = RotatingLog::open(&direct_dir, 180).unwrap();
    for fmt in [
        DiagnosticFormat::Fodp,
        DiagnosticFormat::Otp,
        DiagnosticFormat::Markdown,
        DiagnosticFormat::Svg,
        DiagnosticFormat::Pdf,
    ] {
        logger.record_event(&DiagnosticEvent::OpenFormat {
            format: fmt,
            slides: 3,
        });
        logger.record_event(&DiagnosticEvent::SaveFormat {
            format: fmt,
            slides: 3,
        });
        logger.record_event(&DiagnosticEvent::ExportFormat {
            format: fmt,
            slides: 3,
        });
    }
    {
        use shara2e7_core::diagnostics::ClipStep;
        let kinds = dir.join("kinds");
        let mut logger = RotatingLog::open(&kinds, 4096).unwrap();
        for event in [
            DiagnosticEvent::ClipFallback {
                kind: "webm",
                step: ClipStep::Sound,
            },
            DiagnosticEvent::DesignObjects { whole: 3, lost: 1 },
            DiagnosticEvent::DesignsRestored { whole: false },
            DiagnosticEvent::ShapesMerged {
                operands: 2,
                curved: true,
                regions: 1,
            },
        ] {
            logger.record_event(&event);
        }
        let log = std::fs::read_to_string(logger.active_path()).unwrap();
        let lines: Vec<_> = log
            .lines()
            .map(|line| line.split_once(' ').unwrap().1)
            .collect();
        assert_eq!(
            lines,
            [
                r#"ClipFallback { kind: "webm", step: Sound }"#,
                "DesignObjects { whole: 3, lost: 1 }",
                "DesignsRestored { whole: false }",
                "ShapesMerged { operands: 2, curved: true, regions: 1 }",
            ]
        );
    }
    assert!(logger.active_path().exists());
    assert!(logger.rotated_path().exists());
    assert!(std::fs::metadata(logger.active_path()).unwrap().len() <= 180);

    // Global rotating logger hook during live open/save operations containing canary strings.
    // Use a 64 KiB cap so sibling test threads logging concurrently never evict Fodp/Otp/Markdown.
    let live_dir = dir.join("canary-folder-name");
    diagnostics::keep_logs_in_with_limit(Some(live_dir.clone()), 64 * 1024);

    let mut session =
        DeckSession::new_with_layout(SlideAspect::Widescreen16x9, SlideLayoutKind::Title, false)
            .unwrap();
    let title_id = session.slides()[0].elements[0].id;
    session
        .set_shape_paragraphs(
            0,
            title_id,
            vec![TextParagraph::plain("canary-slide-title", 32.0, false)],
        )
        .unwrap();
    session
        .set_slide_notes(0, "canary-speaker-notes".into())
        .unwrap();

    let fodp = write_fodp_bytes(&session, None).unwrap();
    let _ = open(&fodp).unwrap();
    let otp = write_otp_bytes(&session, None).unwrap();
    let _ = open(&otp).unwrap();
    let md = write_markdown_deck(&session).unwrap();
    let _ = open(&md).unwrap();

    diagnostics::keep_logs_in(None);

    let active = std::fs::read_to_string(live_dir.join("shara2e7.log")).unwrap_or_default();
    let rotated = std::fs::read_to_string(live_dir.join("shara2e7.log.1")).unwrap_or_default();
    let combined = format!("{active}\n{rotated}");
    assert!(combined.contains("OpenFormat"));
    assert!(combined.contains("Fodp"));
    assert!(combined.contains("Otp"));
    assert!(combined.contains("Markdown"));
    assert!(!combined.to_ascii_lowercase().contains("canary"));

    let _ = std::fs::remove_dir_all(dir);
}
