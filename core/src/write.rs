// SPDX-License-Identifier: MPL-2.0
//! Deterministic OOXML `.pptx` serializer with strict XML escaping and atomic saving.

use crate::edit::{
    DeckSession, EditableSlide, ElementKind, ImageFormat, ShapeKind, SlideElement, TextAlign,
    TextParagraph,
};
use anyhow::{Context, Result, ensure};
use std::fmt::Write as _;
use std::fs;
use std::io::{Cursor, Write};
use std::path::Path;
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

const EMU_PER_PX: f64 = 9525.0;
const NS_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const NS_CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

const REL_OFFICE_DOC: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const REL_SLIDE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide";
const REL_LAYOUT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout";
const REL_MASTER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster";
const REL_THEME: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme";
const REL_NOTES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/notesSlide";
const REL_IMAGE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";

/// Serialize a `DeckSession` to deterministic `.pptx` archive bytes.
pub fn write_pptx_bytes(session: &DeckSession) -> Result<Vec<u8>> {
    ensure!(!session.slides().is_empty(), "cannot export empty deck");
    let opts = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    let mut zip = ZipWriter::new(Cursor::new(Vec::with_capacity(16 * 1024)));

    let mut media_parts: Vec<(String, Vec<u8>)> = Vec::new();
    let mut slide_parts: Vec<(String, String, String, Option<(String, String)>)> = Vec::new();
    let mut next_img = 1usize;

    for (idx, slide) in session.slides().iter().enumerate() {
        let num = idx + 1;
        let slide_path = format!("ppt/slides/slide{num}.xml");
        let rels_path = format!("ppt/slides/_rels/slide{num}.xml.rels");
        let mut slide_rels: Vec<(String, &str, String)> = vec![(
            "rId1".into(),
            REL_LAYOUT,
            "../slideLayouts/slideLayout1.xml".into(),
        )];
        let mut next_rid = 2usize;

        let notes_entry = if slide.notes.is_empty() {
            None
        } else {
            let notes_path = format!("ppt/notesSlides/notesSlide{num}.xml");
            let rid = format!("rId{next_rid}");
            next_rid += 1;
            slide_rels.push((
                rid,
                REL_NOTES,
                format!("../notesSlides/notesSlide{num}.xml"),
            ));
            Some((notes_path, build_notes_xml(&slide.notes)))
        };

        let mut img_rids: Vec<(usize, String)> = Vec::new();
        for (el_idx, el) in slide.elements.iter().enumerate() {
            if let ElementKind::Image { format, bytes, .. } = &el.kind {
                let ext = match format {
                    ImageFormat::Png => "png",
                    ImageFormat::Jpeg => "jpg",
                };
                let filename = format!("image{next_img}.{ext}");
                next_img += 1;
                let rid = format!("rId{next_rid}");
                next_rid += 1;
                slide_rels.push((rid.clone(), REL_IMAGE, format!("../media/{filename}")));
                media_parts.push((format!("ppt/media/{filename}"), bytes.clone()));
                img_rids.push((el_idx, rid));
            }
        }

        let slide_xml = build_slide_xml(slide, &img_rids);
        let rels_xml = build_rels_xml(&slide_rels);
        slide_parts.push((slide_path, slide_xml, rels_path, notes_entry));
        // Store rels XML via a parallel pass below; keep exact ordering deterministic.
        let _ = rels_xml;
    }

    // Re-collect slide rels cleanly in deterministic order.
    let mut all_slide_rels: Vec<(String, String)> = Vec::with_capacity(session.slide_count());
    let mut img_counter = 1usize;
    for (idx, slide) in session.slides().iter().enumerate() {
        let num = idx + 1;
        let mut rels: Vec<(String, &str, String)> = vec![(
            "rId1".into(),
            REL_LAYOUT,
            "../slideLayouts/slideLayout1.xml".into(),
        )];
        let mut rid_n = 2usize;
        if !slide.notes.is_empty() {
            rels.push((
                format!("rId{rid_n}"),
                REL_NOTES,
                format!("../notesSlides/notesSlide{num}.xml"),
            ));
            rid_n += 1;
        }
        for el in &slide.elements {
            if let ElementKind::Image { format, .. } = &el.kind {
                let ext = match format {
                    ImageFormat::Png => "png",
                    ImageFormat::Jpeg => "jpg",
                };
                rels.push((
                    format!("rId{rid_n}"),
                    REL_IMAGE,
                    format!("../media/image{img_counter}.{ext}"),
                ));
                img_counter += 1;
                rid_n += 1;
            }
        }
        all_slide_rels.push((
            format!("ppt/slides/_rels/slide{num}.xml.rels"),
            build_rels_xml(&rels),
        ));
    }

    let ct_xml = build_content_types(session.slides());
    write_str_part(&mut zip, opts, "[Content_Types].xml", &ct_xml)?;

    let root_rels =
        build_rels_xml(&[("rId1".into(), REL_OFFICE_DOC, "ppt/presentation.xml".into())]);
    write_str_part(&mut zip, opts, "_rels/.rels", &root_rels)?;

    let pres_xml = build_presentation_xml(session.width(), session.height(), session.slide_count());
    write_str_part(&mut zip, opts, "ppt/presentation.xml", &pres_xml)?;

    let mut pres_rels: Vec<(String, &str, String)> = vec![(
        "rId1".into(),
        REL_MASTER,
        "slideMasters/slideMaster1.xml".into(),
    )];
    for i in 1..=session.slide_count() {
        pres_rels.push((
            format!("rId{}", i + 1),
            REL_SLIDE,
            format!("slides/slide{i}.xml"),
        ));
    }
    write_str_part(
        &mut zip,
        opts,
        "ppt/_rels/presentation.xml.rels",
        &build_rels_xml(&pres_rels),
    )?;

    write_str_part(
        &mut zip,
        opts,
        "ppt/slideMasters/slideMaster1.xml",
        &build_master_xml(),
    )?;
    write_str_part(
        &mut zip,
        opts,
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        &build_rels_xml(&[
            (
                "rId1".into(),
                REL_LAYOUT,
                "../slideLayouts/slideLayout1.xml".into(),
            ),
            ("rId2".into(), REL_THEME, "../theme/theme1.xml".into()),
        ]),
    )?;

    write_str_part(
        &mut zip,
        opts,
        "ppt/slideLayouts/slideLayout1.xml",
        &build_layout_xml(),
    )?;
    write_str_part(
        &mut zip,
        opts,
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        &build_rels_xml(&[(
            "rId1".into(),
            REL_MASTER,
            "../slideMasters/slideMaster1.xml".into(),
        )]),
    )?;

    write_str_part(&mut zip, opts, "ppt/theme/theme1.xml", &build_theme_xml())?;
    write_str_part(
        &mut zip,
        opts,
        "ppt/tableStyles.xml",
        &format!(r#"<?xml version="1.0" encoding="UTF-8"?><a:tblStyleLst xmlns:a="{NS_A}"/>"#),
    )?;

    for ((slide_path, slide_xml, _, notes_entry), (rels_path, rels_xml)) in
        slide_parts.into_iter().zip(all_slide_rels.into_iter())
    {
        write_str_part(&mut zip, opts, &slide_path, &slide_xml)?;
        write_str_part(&mut zip, opts, &rels_path, &rels_xml)?;
        if let Some((notes_path, notes_xml)) = notes_entry {
            write_str_part(&mut zip, opts, &notes_path, &notes_xml)?;
        }
    }

    for (path, bytes) in media_parts {
        zip.start_file(path, opts)?;
        zip.write_all(&bytes)?;
    }

    let cursor = zip.finish()?;
    Ok(cursor.into_inner())
}

/// Atomically save a `DeckSession` to `target` via a sibling temporary file + rename.
pub fn save_pptx_atomic(session: &DeckSession, target: &Path) -> Result<()> {
    let bytes = write_pptx_bytes(session)?;
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let stem = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("deck.pptx");
    let pid = std::process::id();
    let mut temp = parent.join(format!(".{stem}.tmp.{pid}"));
    let mut attempt = 0u32;
    while temp.exists() && attempt < 64 {
        attempt += 1;
        temp = parent.join(format!(".{stem}.tmp.{pid}.{attempt}"));
    }
    fs::write(&temp, &bytes).context("write temporary presentation")?;
    if let Err(err) = fs::rename(&temp, target) {
        let _ = fs::remove_file(&temp);
        return Err(err).context("commit presentation file");
    }
    Ok(())
}

fn write_str_part(
    zip: &mut ZipWriter<Cursor<Vec<u8>>>,
    opts: SimpleFileOptions,
    path: &str,
    content: &str,
) -> Result<()> {
    zip.start_file(path, opts)?;
    zip.write_all(content.as_bytes())?;
    Ok(())
}

fn px_to_emu(px: f32) -> i64 {
    (px as f64 * EMU_PER_PX).round() as i64
}

fn hex_rgb(c: [u8; 4]) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(ch),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

fn build_rels_xml(entries: &[(String, &str, String)]) -> String {
    let mut s =
        format!(r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="{NS_REL}">"#);
    for (id, kind, target) in entries {
        let _ = write!(
            s,
            r#"<Relationship Id="{}" Type="{}" Target="{}"/>"#,
            xml_escape(id),
            xml_escape(kind),
            xml_escape(target)
        );
    }
    s.push_str("</Relationships>");
    s
}

fn build_content_types(slides: &[EditableSlide]) -> String {
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="{NS_CT}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="jpg" ContentType="image/jpeg"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>"#
    );
    for (idx, slide) in slides.iter().enumerate() {
        let n = idx + 1;
        let _ = write!(
            s,
            r#"<Override PartName="/ppt/slides/slide{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>"#
        );
        if !slide.notes.is_empty() {
            let _ = write!(
                s,
                r#"<Override PartName="/ppt/notesSlides/notesSlide{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml"/>"#
            );
        }
    }
    s.push_str("</Types>");
    s
}

fn build_presentation_xml(width: f32, height: f32, slide_count: usize) -> String {
    let cx = px_to_emu(width);
    let cy = px_to_emu(height);
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:presentation xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>"#
    );
    for i in 1..=slide_count {
        let _ = write!(s, r#"<p:sldId id="{}" r:id="rId{}"/>"#, 255 + i, i + 1);
    }
    let _ = write!(
        s,
        r#"</p:sldIdLst><p:sldSz cx="{cx}" cy="{cy}"/><p:notesSz cx="{cy}" cy="{cx}"/></p:presentation>"#
    );
    s
}

fn build_master_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:sldMaster xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#
    )
}

fn build_layout_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:sldLayout xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}" type="blank"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld></p:sldLayout>"#
    )
}

fn build_theme_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><a:theme xmlns:a="{NS_A}" name="Shara2e7"><a:themeElements><a:clrScheme name="Default"><a:dk1><a:srgbClr val="1C2026"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="334155"/></a:dk2><a:lt2><a:srgbClr val="F1F5F9"/></a:lt2><a:accent1><a:srgbClr val="2563EB"/></a:accent1><a:accent2><a:srgbClr val="059669"/></a:accent2><a:accent3><a:srgbClr val="D97706"/></a:accent3><a:accent4><a:srgbClr val="DC2626"/></a:accent4><a:accent5><a:srgbClr val="7C3AED"/></a:accent5><a:accent6><a:srgbClr val="0891B2"/></a:accent6><a:hlink><a:srgbClr val="1D4ED8"/></a:hlink><a:folHlink><a:srgbClr val="6D28D9"/></a:folHlink></a:clrScheme><a:fontScheme name="Default"><a:majorFont><a:latin typeface="DejaVu Sans"/></a:majorFont><a:minorFont><a:latin typeface="DejaVu Sans"/></a:minorFont></a:fontScheme><a:fmtScheme name="Default"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
    )
}

fn build_notes_xml(notes: &str) -> String {
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:notes xmlns:a="{NS_A}" xmlns:p="{NS_P}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Notes"/><p:cNvSpPr/><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>"#
    );
    for line in notes.split('\n') {
        let _ = write!(
            s,
            r#"<a:p><a:r><a:t>{}</a:t></a:r></a:p>"#,
            xml_escape(line)
        );
    }
    s.push_str("</p:txBody></p:sp></p:spTree></p:cSld></p:notes>");
    s
}

fn build_slide_xml(slide: &EditableSlide, img_rids: &[(usize, String)]) -> String {
    let show_attr = if slide.hidden { r#" show="0""# } else { "" };
    let bg_hex = hex_rgb(slide.background);
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"{show_attr}><p:cSld><p:bg><p:bgPr><a:solidFill><a:srgbClr val="{bg_hex}"/></a:solidFill></p:bgPr></p:bg><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#
    );

    for (el_idx, el) in slide.elements.iter().enumerate() {
        let shape_id = el_idx + 2;
        let rid = img_rids
            .iter()
            .find(|(idx, _)| *idx == el_idx)
            .map(|(_, r)| r.as_str());
        append_element_xml(&mut s, shape_id, el, rid);
    }

    s.push_str("</p:spTree></p:cSld></p:sld>");
    s
}

fn append_element_xml(out: &mut String, shape_id: usize, el: &SlideElement, img_rid: Option<&str>) {
    let x = px_to_emu(el.bounds.x);
    let y = px_to_emu(el.bounds.y);
    let cx = px_to_emu(el.bounds.w);
    let cy = px_to_emu(el.bounds.h);
    let rot_attr = if el.rotation_deg.abs() > 1e-3 {
        format!(r#" rot="{}""#, (el.rotation_deg * 60000.0).round() as i64)
    } else {
        String::new()
    };

    match &el.kind {
        ElementKind::Shape {
            shape,
            fill,
            stroke,
            paragraphs,
        } => {
            let prst = match shape {
                ShapeKind::TextBox | ShapeKind::Rect => "rect",
                ShapeKind::RoundRect => "roundRect",
                ShapeKind::Ellipse => "ellipse",
                ShapeKind::Line => "line",
                ShapeKind::Arrow => "rightArrow",
            };
            let _ = write!(
                out,
                r#"<p:sp><p:nvSpPr><p:cNvPr id="{shape_id}" name="Shape {shape_id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm{rot_attr}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="{prst}"><a:avLst/></a:prstGeom>"#
            );
            if let Some(c) = fill {
                let _ = write!(
                    out,
                    r#"<a:solidFill><a:srgbClr val="{}"/></a:solidFill>"#,
                    hex_rgb(*c)
                );
            } else {
                out.push_str("<a:noFill/>");
            }
            if let Some((sc, sw)) = stroke {
                let w_emu = px_to_emu(sw.max(0.5));
                let _ = write!(
                    out,
                    r#"<a:ln w="{w_emu}"><a:solidFill><a:srgbClr val="{}"/></a:solidFill></a:ln>"#,
                    hex_rgb(*sc)
                );
            } else {
                out.push_str("<a:ln><a:noFill/></a:ln>");
            }
            out.push_str("</p:spPr>");
            if !paragraphs.is_empty() {
                out.push_str("<p:txBody><a:bodyPr wrap=\"square\"/><a:lstStyle/>");
                append_paragraphs_xml(out, paragraphs);
                out.push_str("</p:txBody>");
            }
            out.push_str("</p:sp>");
        }
        ElementKind::Table { col_widths, rows } => {
            let _ = write!(
                out,
                r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{shape_id}" name="Table {shape_id}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm{rot_attr}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr firstRow="1" bandRow="1"/><a:tblGrid>"#
            );
            for &cw in col_widths {
                let _ = write!(out, r#"<a:gridCol w="{}"/>"#, px_to_emu(cw));
            }
            out.push_str("</a:tblGrid>");
            for row in rows {
                let _ = write!(out, r#"<a:tr h="{}">"#, px_to_emu(row.height));
                for cell in &row.cells {
                    out.push_str("<a:tc><a:txBody><a:bodyPr/><a:lstStyle/>");
                    if cell.paragraphs.is_empty() {
                        out.push_str("<a:p/>");
                    } else {
                        append_paragraphs_xml(out, &cell.paragraphs);
                    }
                    out.push_str("</a:txBody><a:tcPr>");
                    if let Some(fill) = cell.fill {
                        let _ = write!(
                            out,
                            r#"<a:solidFill><a:srgbClr val="{}"/></a:solidFill>"#,
                            hex_rgb(fill)
                        );
                    }
                    out.push_str("</a:tcPr></a:tc>");
                }
                out.push_str("</a:tr>");
            }
            out.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
        }
        ElementKind::Image { alt, .. } => {
            if let Some(rid) = img_rid {
                let descr = xml_escape(alt);
                let _ = write!(
                    out,
                    r#"<p:pic><p:nvPicPr><p:cNvPr id="{shape_id}" name="Image {shape_id}" descr="{descr}"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm{rot_attr}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#
                );
            }
        }
    }
}

fn append_paragraphs_xml(out: &mut String, paragraphs: &[TextParagraph]) {
    for p in paragraphs {
        let algn = match p.align {
            TextAlign::Left => "l",
            TextAlign::Center => "ctr",
            TextAlign::Right => "r",
            TextAlign::Justify => "just",
        };
        let rtl_attr = if p.rtl { r#" rtl="1""# } else { "" };
        let _ = write!(out, r#"<a:p><a:pPr algn="{algn}"{rtl_attr}>"#);
        if p.bullet {
            out.push_str(r#"<a:buChar char="&#x2022;"/>"#);
        } else {
            out.push_str("<a:buNone/>");
        }
        out.push_str("</a:pPr>");
        for run in &p.runs {
            let sz = (run.font_size.clamp(4.0, 400.0) * 100.0).round() as u32;
            let b_attr = if run.bold { r#" b="1""# } else { "" };
            let i_attr = if run.italic { r#" i="1""# } else { "" };
            let u_attr = if run.underline { r#" u="sng""# } else { "" };
            let hex = hex_rgb(run.color);
            let _ = write!(
                out,
                r#"<a:r><a:rPr sz="{sz}"{b_attr}{i_attr}{u_attr}><a:solidFill><a:srgbClr val="{hex}"/></a:solidFill></a:rPr><a:t>{}</a:t></a:r>"#,
                xml_escape(&run.text)
            );
        }
        out.push_str("</a:p>");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{SlideAspect, SlideLayoutKind, TableCell, TableRow};
    use rosoom_core::Box2;

    #[test]
    fn pptx_roundtrip_preserves_slides_hidden_notes_rtl_shapes_and_tables() {
        let mut s = DeckSession::new_with_layout(
            SlideAspect::Widescreen16x9,
            SlideLayoutKind::Title,
            false,
        )
        .unwrap();
        s.set_slide_notes(0, "Opening remarks & <summary>".into())
            .unwrap();
        let s2 = s
            .add_slide(Some(0), SlideLayoutKind::TitleAndContent, true)
            .unwrap();
        s.set_slide_hidden(s2, true).unwrap();
        s.set_slide_notes(s2, "ملاحظة عربية".into()).unwrap();
        s.add_element(
            s2,
            Box2::new(60.0, 320.0, 420.0, 140.0),
            ElementKind::Table {
                col_widths: vec![210.0, 210.0],
                rows: vec![TableRow {
                    height: 45.0,
                    cells: vec![
                        TableCell::text("البند", true),
                        TableCell::text("القيمة", true),
                    ],
                }],
            },
        )
        .unwrap();

        let bytes = write_pptx_bytes(&s).unwrap();
        // Deterministic output: two consecutive writes must match byte-for-byte.
        assert_eq!(bytes, write_pptx_bytes(&s).unwrap());

        let deck = crate::open(&bytes).unwrap();
        assert_eq!(deck.len(), 2);
        assert!(deck.external.is_empty());
        assert!(!deck.any_truncated());
        assert!(!deck.is_hidden(0));
        assert!(deck.is_hidden(1));

        let slide0 = deck.slide(0).unwrap();
        assert_eq!(slide0.page.width, 960.0);
        assert_eq!(slide0.page.height, 540.0);
        assert_eq!(slide0.notes, "Opening remarks & <summary>");
        assert!(!slide0.page.items.is_empty());

        let slide1 = deck.slide(1).unwrap();
        assert!(slide1.hidden);
        assert_eq!(slide1.notes, "ملاحظة عربية");
        assert!(slide1.paragraphs.iter().any(|p| p.rtl));
        assert!(!slide1.truncated);
    }

    #[test]
    fn xml_escape_neutralizes_injection_and_control_chars() {
        let mut s = DeckSession::new_blank(SlideAspect::Standard4x3).unwrap();
        s.set_slide_notes(0, "a < b & \"c\" \x00\x07 end".into())
            .unwrap();
        let deck = s.to_deck().unwrap();
        let slide = deck.slide(0).unwrap();
        assert_eq!(slide.notes, "a < b & \"c\"  end");
        assert!(deck.external.is_empty());
    }
}
