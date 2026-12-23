// SPDX-License-Identifier: MPL-2.0
//! Deterministic OOXML `.pptx` serializer with schema compliance, reader-budget validation,
//! strict XML escaping, and atomic exclusive-creation saving.

use crate::edit::{
    DeckSession, EditableSlide, ElementKind, ShapeKind, SlideElement, TextAlign, TextParagraph,
};
#[cfg(not(target_arch = "wasm32"))]
use anyhow::bail;
use anyhow::{Context, Result, ensure};
use std::fmt::Write as _;
#[cfg(not(target_arch = "wasm32"))]
use std::fs::{self, OpenOptions};
use std::io::{Cursor, Write};
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

/// Say on the slide's own element whether the show skips it.
fn with_visibility(xml: &str, hidden: bool) -> Option<String> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let root = doc.root_element();
    let mut out = xml.to_owned();
    if let Some(show) = root.attributes().find(|a| a.name() == "show") {
        out.replace_range(show.range_value(), if hidden { "0" } else { "1" });
    } else if hidden {
        let name = xml[root.range().start..].find([' ', '\t', '\r', '\n', '>', '/'])?;
        out.insert_str(root.range().start + name, " show=\"0\"");
    }
    Some(out)
}

/// Carry original shapes, media, masters and relationships across an edit of
/// a slide's background or visibility. A flattened preview is never substituted for the source slide here.
pub fn with_original_slides(
    input: &[u8],
    baseline: &[EditableSlide],
    edited: &DeckSession,
) -> Option<Vec<u8>> {
    use std::io::Read;
    if baseline.len() != edited.slides().len() {
        return None;
    }
    let deck = crate::open(input).ok()?;
    let crate::DeckSource::Pptx(source) = &deck.inner.source else {
        return None;
    };
    let mut changed = std::collections::HashMap::new();
    for (index, (old, new)) in baseline.iter().zip(edited.slides()).enumerate() {
        if old == new {
            continue;
        }
        if old.id != new.id
            || old.notes != new.notes
            || old.fade != new.fade
            || old.elements != new.elements
            || new.background[3] != 255
        {
            return None;
        }
        let part = source.slides.get(index)?.as_deref()?;
        if source
            .slides
            .iter()
            .filter(|p| p.as_deref() == Some(part))
            .count()
            != 1
        {
            return None;
        }
        changed.insert(
            part,
            (
                (old.background != new.background).then_some(new.background),
                (old.hidden != new.hidden).then_some(new.hidden),
            ),
        );
    }
    if changed.is_empty() {
        return Some(input.to_vec());
    }
    let mut src = ZipArchive::new(Cursor::new(input)).ok()?;
    let mut dst = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..src.len() {
        let mut entry = src.by_index(index).ok()?;
        let name = entry.name().ok()?.into_owned();
        if name.starts_with("_xmlsignatures/") || name.ends_with("vbaProject.bin") {
            return None;
        }
        if let Some((background, hidden)) = changed.remove(name.as_str()) {
            let mut xml = String::new();
            entry.read_to_string(&mut xml).ok()?;
            if let Some([r, g, b, _]) = background {
                let doc = roxmltree::Document::parse(&xml).ok()?;
                let common = doc
                    .root_element()
                    .children()
                    .find(|n| n.has_tag_name("cSld"))?;
                let span = if let Some(bg) = common.children().find(|n| n.has_tag_name("bg")) {
                    // Do not silently consume an extension, image or style reference.
                    if bg.descendants().any(|n| {
                        n.is_element()
                            && (!matches!(
                                n.tag_name().name(),
                                "bg" | "bgPr" | "solidFill" | "srgbClr" | "effectLst"
                            ) || n.attributes().any(|a| a.name() != "val"))
                    }) {
                        return None;
                    }
                    bg.range()
                } else {
                    let start = common.first_element_child()?.range().start;
                    start..start
                };
                let fill = format!(
                    r#"<p:bg xmlns:p="{NS_P}" xmlns:a="{NS_A}"><p:bgPr><a:solidFill><a:srgbClr val="{r:02X}{g:02X}{b:02X}"/></a:solidFill></p:bgPr></p:bg>"#
                );
                xml.replace_range(span, &fill);
            }
            if let Some(hidden) = hidden {
                xml = with_visibility(&xml, hidden)?;
            }
            dst.start_file(name, SimpleFileOptions::default()).ok()?;
            dst.write_all(xml.as_bytes()).ok()?;
        } else {
            dst.raw_copy_file(entry).ok()?;
        }
    }
    if !changed.is_empty() {
        return None;
    }
    let bytes = dst.finish().ok()?.into_inner();
    crate::open(&bytes).ok()?;
    Some(bytes)
}

const EMU_PER_PX: f64 = 9525.0;
const MAX_XML_PART_BYTES: usize = 6 * 1024 * 1024;
const MAX_XML_NODES: usize = 95_000;
const MAX_ARCHIVE_ENTRIES: usize = 4096;
const MAX_ARCHIVE_UNCOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_SAFE_RATIO: u64 = 180;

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
const REL_TABLE_STYLES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/tableStyles";

/// Serialize a `DeckSession` to deterministic, reader-compatible `.pptx` archive bytes.
pub fn write_pptx_bytes(session: &DeckSession) -> Result<Vec<u8>> {
    ensure!(!session.slides().is_empty(), "cannot export empty deck");
    let candidate = build_pptx_archive(session, CompressionMethod::Deflated)?;
    let mut needs_store = false;
    {
        let mut archive = ZipArchive::new(Cursor::new(&candidate))
            .context("verify generated archive compression ratios")?;
        for i in 0..archive.len() {
            let entry = archive
                .by_index(i)
                .context("inspect generated archive entry")?;
            let comp = entry.compressed_size().max(1);
            if entry.size() > comp.saturating_mul(MAX_SAFE_RATIO) {
                needs_store = true;
                break;
            }
        }
    }
    let final_bytes = if needs_store {
        build_pptx_archive(session, CompressionMethod::Stored)?
    } else {
        candidate
    };
    ensure!(
        final_bytes.len() <= crate::MAX_INPUT,
        "serialized presentation exceeds reader 32 MiB input limit"
    );
    // Validate full materialized reload compatibility (glyphs, layout work, and image pixels).
    let reopened =
        crate::open(&final_bytes).context("serialized presentation failed reader validation")?;
    for idx in 0..reopened.len() {
        let slide = reopened
            .slide(idx)
            .context("serialized slide failed reader materialization")?;
        ensure!(
            !slide.truncated,
            "serialized slide exceeds reader rendering budgets"
        );
    }
    Ok(final_bytes)
}

fn build_pptx_archive(session: &DeckSession, method: CompressionMethod) -> Result<Vec<u8>> {
    let opts = SimpleFileOptions::default()
        .compression_method(method)
        .last_modified_time(zip::DateTime::default());
    let mut zip = ZipWriter::new(Cursor::new(Vec::with_capacity(16 * 1024)));
    let mut entries = 0usize;
    let mut total_uncompressed = 0usize;

    let mut write_part = |z: &mut ZipWriter<Cursor<Vec<u8>>>,
                          path: &str,
                          bytes: &[u8],
                          is_xml: bool|
     -> Result<()> {
        if is_xml {
            ensure!(
                bytes.len() <= MAX_XML_PART_BYTES,
                "XML part exceeds 6 MiB reader limit"
            );
            let xml_str = std::str::from_utf8(bytes).context("invalid UTF-8 XML part")?;
            roxmltree::Document::parse_with_options(
                xml_str,
                roxmltree::ParsingOptions {
                    allow_dtd: false,
                    nodes_limit: 100_000,
                    ..Default::default()
                },
            )
            .context("XML part exceeds reader 100k node cap")?;
        }
        entries += 1;
        ensure!(
            entries <= MAX_ARCHIVE_ENTRIES,
            "archive entry count exceeds reader limit"
        );
        total_uncompressed = total_uncompressed.saturating_add(bytes.len());
        ensure!(
            total_uncompressed <= MAX_ARCHIVE_UNCOMPRESSED_BYTES,
            "archive expanded size exceeds 64 MiB reader limit"
        );
        z.start_file(path, opts)?;
        z.write_all(bytes)?;
        Ok(())
    };

    write_part(
        &mut zip,
        "[Content_Types].xml",
        build_content_types(session.slides()).as_bytes(),
        true,
    )?;
    write_part(
        &mut zip,
        "_rels/.rels",
        build_rels_xml(&[("rId1".into(), REL_OFFICE_DOC, "ppt/presentation.xml".into())])
            .as_bytes(),
        true,
    )?;
    write_part(
        &mut zip,
        "ppt/presentation.xml",
        build_presentation_xml(session.width(), session.height(), session.slide_count()).as_bytes(),
        true,
    )?;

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
    pres_rels.push((
        format!("rId{}", session.slide_count() + 2),
        REL_TABLE_STYLES,
        "tableStyles.xml".into(),
    ));
    write_part(
        &mut zip,
        "ppt/_rels/presentation.xml.rels",
        build_rels_xml(&pres_rels).as_bytes(),
        true,
    )?;
    write_part(
        &mut zip,
        "ppt/slideMasters/slideMaster1.xml",
        build_master_xml().as_bytes(),
        true,
    )?;
    write_part(
        &mut zip,
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        build_rels_xml(&[
            (
                "rId1".into(),
                REL_LAYOUT,
                "../slideLayouts/slideLayout1.xml".into(),
            ),
            ("rId2".into(), REL_THEME, "../theme/theme1.xml".into()),
        ])
        .as_bytes(),
        true,
    )?;
    write_part(
        &mut zip,
        "ppt/slideLayouts/slideLayout1.xml",
        build_layout_xml().as_bytes(),
        true,
    )?;
    write_part(
        &mut zip,
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        build_rels_xml(&[(
            "rId1".into(),
            REL_MASTER,
            "../slideMasters/slideMaster1.xml".into(),
        )])
        .as_bytes(),
        true,
    )?;
    write_part(
        &mut zip,
        "ppt/theme/theme1.xml",
        build_theme_xml().as_bytes(),
        true,
    )?;
    let tbl_styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><a:tblStyleLst xmlns:a="{NS_A}" def="{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}"/>"#
    );
    write_part(&mut zip, "ppt/tableStyles.xml", tbl_styles.as_bytes(), true)?;

    // Single deterministic streaming pass over slides, notes, rels, and media.
    let mut next_img = 1usize;
    let mut stored: Vec<(&std::sync::Arc<[u8]>, String)> = Vec::new();
    for (idx, slide) in session.slides().iter().enumerate() {
        let num = idx + 1;
        let mut slide_rels: Vec<(String, &str, String)> = vec![(
            "rId1".into(),
            REL_LAYOUT,
            "../slideLayouts/slideLayout1.xml".into(),
        )];
        let mut next_rid = 2usize;

        if !slide.notes.is_empty() {
            let rid = format!("rId{next_rid}");
            next_rid += 1;
            slide_rels.push((
                rid,
                REL_NOTES,
                format!("../notesSlides/notesSlide{num}.xml"),
            ));
            let notes_xml = build_notes_xml(&slide.notes)?;
            write_part(
                &mut zip,
                &format!("ppt/notesSlides/notesSlide{num}.xml"),
                notes_xml.as_bytes(),
                true,
            )?;
        }

        let mut img_rids: Vec<(usize, String)> = Vec::new();
        for (el_idx, el) in slide.elements.iter().enumerate() {
            if let ElementKind::Image { format, bytes, .. } = &el.kind {
                // A picture used again is stored once.
                let known = stored
                    .iter()
                    .find(|(kept, _)| std::sync::Arc::ptr_eq(kept, bytes))
                    .map(|(_, name)| name.clone());
                let filename = match known {
                    Some(name) => name,
                    None => {
                        let name = format!("image{next_img}.{}", format.extension());
                        next_img += 1;
                        write_part(&mut zip, &format!("ppt/media/{name}"), bytes, false)?;
                        stored.push((bytes, name.clone()));
                        name
                    }
                };
                let rid = format!("rId{next_rid}");
                next_rid += 1;
                slide_rels.push((rid.clone(), REL_IMAGE, format!("../media/{filename}")));
                img_rids.push((el_idx, rid));
            }
        }

        let slide_xml = build_slide_xml(slide, &img_rids)?;
        let rels_xml = build_rels_xml(&slide_rels);
        write_part(
            &mut zip,
            &format!("ppt/slides/slide{num}.xml"),
            slide_xml.as_bytes(),
            true,
        )?;
        write_part(
            &mut zip,
            &format!("ppt/slides/_rels/slide{num}.xml.rels"),
            rels_xml.as_bytes(),
            true,
        )?;
    }

    let cursor = zip.finish()?;
    Ok(cursor.into_inner())
}

/// Atomically write raw bytes to `target` using exclusive temporary-file creation (`create_new`),
/// fsync, rename, and contributing-input identity protection.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_bytes_atomic(
    bytes: &[u8],
    target: &Path,
    protected_input: Option<&Path>,
    allow_overwrite: bool,
) -> Result<()> {
    ensure!(
        !protected_input.is_some_and(|src| same_file_identity(src, target)),
        "refusing to overwrite protected input file"
    );
    ensure!(
        allow_overwrite || !target.exists(),
        "destination file already exists (pass --force to overwrite)"
    );
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = target
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("deck.pptx");
    let pid = std::process::id();
    let existing_perms = if allow_overwrite {
        fs::metadata(target).ok().map(|m| m.permissions())
    } else {
        None
    };
    let mut created: Option<(PathBuf, fs::File)> = None;
    for attempt in 0u32..64 {
        let candidate = parent.join(format!(".{stem}.tmp.{pid}.{attempt}"));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&candidate) {
            Ok(file) => {
                created = Some((candidate, file));
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err).context("create temporary file"),
        }
    }
    let Some((temp, mut file)) = created else {
        bail!("failed to allocate unique temporary file");
    };
    let write_res = file
        .write_all(bytes)
        .and_then(|_| {
            if let Some(perms) = existing_perms {
                file.set_permissions(perms)?;
            }
            Ok(())
        })
        .and_then(|_| file.sync_all());
    if let Err(err) = write_res {
        drop(file);
        let _ = fs::remove_file(&temp);
        return Err(err).context("write temporary file");
    }
    drop(file);
    if allow_overwrite {
        if let Err(err) = fs::rename(&temp, target) {
            let _ = fs::remove_file(&temp);
            return Err(err).context("commit saved file");
        }
    } else {
        // Atomic no-replace publication: hard_link fails atomically with AlreadyExists on races.
        let link_res = fs::hard_link(&temp, target);
        let _ = fs::remove_file(&temp);
        match link_res {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                bail!("destination file already exists (pass --force to overwrite)");
            }
            Err(err) => return Err(err).context("commit saved file without overwrite"),
        }
    }
    #[cfg(unix)]
    {
        fs::File::open(parent)
            .and_then(|dir| dir.sync_all())
            .context("sync parent directory")?;
    }
    Ok(())
}

/// Atomically save a `DeckSession` to `target` with exclusive temp-file creation and optional
/// overwrite / contributing-input protection.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_pptx_atomic(
    session: &DeckSession,
    target: &Path,
    protected_input: Option<&Path>,
    allow_overwrite: bool,
) -> Result<()> {
    let bytes = write_pptx_bytes(session)?;
    write_bytes_atomic(&bytes, target, protected_input, allow_overwrite)
}

/// Return `true` if `a` and `b` denote the same file (direct equality, canonical path, or inode).
#[cfg(not(target_arch = "wasm32"))]
pub fn same_file_identity(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    if fs::canonicalize(a)
        .ok()
        .zip(fs::canonicalize(b).ok())
        .is_some_and(|(ca, cb)| ca == cb)
    {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if fs::metadata(a)
            .ok()
            .zip(fs::metadata(b).ok())
            .is_some_and(|(ma, mb)| ma.dev() == mb.dev() && ma.ino() == mb.ino())
        {
            return true;
        }
    }
    false
}

fn px_to_emu(px: f32) -> i64 {
    (px as f64 * EMU_PER_PX).round() as i64
}

fn append_srgb_clr(out: &mut String, c: [u8; 4]) {
    let hex = format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
    if c[3] == 255 {
        let _ = write!(out, r#"<a:srgbClr val="{hex}"/>"#);
    } else {
        let alpha = ((c[3] as f64 / 255.0) * 100_000.0).round() as u32;
        let _ = write!(
            out,
            r#"<a:srgbClr val="{hex}"><a:alpha val="{alpha}"/></a:srgbClr>"#
        );
    }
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
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="{NS_CT}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="jpg" ContentType="image/jpeg"/><Default Extension="gif" ContentType="image/gif"/><Default Extension="bmp" ContentType="image/bmp"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/><Override PartName="/ppt/tableStyles.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml"/>"#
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
    // ECMA-376 DrawingML compliant: majorFont/minorFont include latin/ea/cs, and each style list
    // in fmtScheme contains the schema-required minimum of 3 entries.
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><a:theme xmlns:a="{NS_A}" name="Shara2e7"><a:themeElements><a:clrScheme name="Default"><a:dk1><a:srgbClr val="1C2026"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="334155"/></a:dk2><a:lt2><a:srgbClr val="F1F5F9"/></a:lt2><a:accent1><a:srgbClr val="2563EB"/></a:accent1><a:accent2><a:srgbClr val="059669"/></a:accent2><a:accent3><a:srgbClr val="D97706"/></a:accent3><a:accent4><a:srgbClr val="DC2626"/></a:accent4><a:accent5><a:srgbClr val="7C3AED"/></a:accent5><a:accent6><a:srgbClr val="0891B2"/></a:accent6><a:hlink><a:srgbClr val="1D4ED8"/></a:hlink><a:folHlink><a:srgbClr val="6D28D9"/></a:folHlink></a:clrScheme><a:fontScheme name="Default"><a:majorFont><a:latin typeface="DejaVu Sans"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="DejaVu Sans"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme><a:fmtScheme name="Default"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="19050"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="28575"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
    )
}

/// Whether a master, layout or theme is the one this writer puts in each file.
pub(crate) fn is_own_design(part: &[u8]) -> bool {
    [build_master_xml(), build_layout_xml(), build_theme_xml()]
        .iter()
        .any(|own| own.as_bytes() == part)
}

fn check_xml_budget(out: &str, nodes: usize) -> Result<()> {
    ensure!(
        out.len() <= MAX_XML_PART_BYTES,
        "XML part exceeds 6 MiB reader limit"
    );
    ensure!(nodes <= MAX_XML_NODES, "XML part exceeds reader node cap");
    Ok(())
}

fn append_xml_escaped(out: &mut String, input: &str, nodes: usize) -> Result<()> {
    check_xml_budget(out, nodes)?;
    for ch in input.chars() {
        let piece: &str = match ch {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            '\'' => "&apos;",
            '\t' | '\n' | '\r' => {
                let len = ch.len_utf8();
                ensure!(
                    out.len().saturating_add(len) <= MAX_XML_PART_BYTES,
                    "XML part exceeds 6 MiB reader limit"
                );
                out.push(ch);
                continue;
            }
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => continue,
            c => {
                let len = c.len_utf8();
                ensure!(
                    out.len().saturating_add(len) <= MAX_XML_PART_BYTES,
                    "XML part exceeds 6 MiB reader limit"
                );
                out.push(c);
                continue;
            }
        };
        ensure!(
            out.len().saturating_add(piece.len()) <= MAX_XML_PART_BYTES,
            "XML part exceeds 6 MiB reader limit"
        );
        out.push_str(piece);
    }
    Ok(())
}

fn build_notes_xml(notes: &str) -> Result<String> {
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:notes xmlns:a="{NS_A}" xmlns:p="{NS_P}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Notes"/><p:cNvSpPr/><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>"#
    );
    let mut nodes = 20usize;
    for line in notes.split('\n') {
        nodes = nodes.saturating_add(4);
        s.push_str("<a:p><a:r><a:t>");
        append_xml_escaped(&mut s, line, nodes)?;
        s.push_str("</a:t></a:r></a:p>");
        check_xml_budget(&s, nodes)?;
    }
    s.push_str("</p:txBody></p:sp></p:spTree></p:cSld></p:notes>");
    check_xml_budget(&s, nodes)?;
    Ok(s)
}

fn build_slide_xml(slide: &EditableSlide, img_rids: &[(usize, String)]) -> Result<String> {
    ensure!(
        slide.body_text_bytes() <= crate::edit::MAX_SLIDE_BODY_TEXT_BYTES,
        "slide text exceeds reader typography work budget"
    );
    ensure!(
        slide.body_glyph_count() <= crate::edit::MAX_SLIDE_GLYPHS,
        "slide text exceeds reader glyph budget"
    );
    let show_attr = if slide.hidden { r#" show="0""# } else { "" };
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:sld xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"{show_attr}><p:cSld><p:bg><p:bgPr><a:solidFill>"#
    );
    append_srgb_clr(&mut s, slide.background);
    s.push_str(
        r#"</a:solidFill></p:bgPr></p:bg><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#,
    );
    let mut nodes = 16usize;

    let mut open: &[u64] = &[];
    let mut group_id = slide.elements.len() + 2;
    for (el_idx, el) in slide.elements.iter().enumerate() {
        let shape_id = el_idx + 2;
        let shared = open
            .iter()
            .zip(&el.groups)
            .take_while(|(a, b)| a == b)
            .count();
        for _ in shared..open.len() {
            s.push_str("</p:grpSp>");
        }
        for depth in shared..el.groups.len() {
            let around = &el.groups[..=depth];
            let members = slide.elements[el_idx..]
                .iter()
                .take_while(|el| el.groups.starts_with(around));
            nodes = nodes.saturating_add(10);
            append_group_xml(&mut s, group_id, members);
            group_id += 1;
        }
        open = &el.groups;
        let rid = img_rids
            .iter()
            .find(|(idx, _)| *idx == el_idx)
            .map(|(_, r)| r.as_str());
        append_element_xml(&mut s, &mut nodes, shape_id, el, rid)?;
    }

    for _ in open {
        s.push_str("</p:grpSp>");
    }
    s.push_str("</p:spTree></p:cSld>");
    if slide.fade {
        s.push_str("<p:transition><p:fade/></p:transition>");
    }
    s.push_str("</p:sld>");
    check_xml_budget(&s, nodes)?;
    Ok(s)
}

/// Objects in a group keep the coordinates of the slide.
fn append_group_xml<'a>(
    out: &mut String,
    id: usize,
    members: impl Iterator<Item = &'a SlideElement>,
) {
    let b = crate::edit::frame_of(members).unwrap_or(rosoom_core::Box2::new(0., 0., 1., 1.));
    let [x, y, cx, cy] = [b.x, b.y, b.w, b.h].map(px_to_emu);
    let _ = write!(
        out,
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{id}" name="Group {id}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/><a:chOff x="{x}" y="{y}"/><a:chExt cx="{cx}" cy="{cy}"/></a:xfrm></p:grpSpPr>"#
    );
}

fn append_element_xml(
    out: &mut String,
    nodes: &mut usize,
    shape_id: usize,
    el: &SlideElement,
    img_rid: Option<&str>,
) -> Result<()> {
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
            *nodes = nodes.saturating_add(24);
            let prst = match shape {
                ShapeKind::TextBox | ShapeKind::Rect => "rect",
                ShapeKind::RoundRect => "roundRect",
                ShapeKind::Ellipse => "ellipse",
                ShapeKind::Diamond => "diamond",
                ShapeKind::Line => "line",
                ShapeKind::Arrow => "rightArrow",
            };
            let _ = write!(
                out,
                r#"<p:sp><p:nvSpPr><p:cNvPr id="{shape_id}" name="Shape {shape_id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm{rot_attr}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="{prst}"><a:avLst/></a:prstGeom>"#
            );
            if let Some(c) = fill {
                out.push_str("<a:solidFill>");
                append_srgb_clr(out, *c);
                out.push_str("</a:solidFill>");
            } else {
                out.push_str("<a:noFill/>");
            }
            if let Some((sc, sw)) = stroke {
                let w_emu = px_to_emu(sw.max(0.5));
                let _ = write!(out, r#"<a:ln w="{w_emu}"><a:solidFill>"#);
                append_srgb_clr(out, *sc);
                out.push_str("</a:solidFill></a:ln>");
            } else {
                out.push_str("<a:ln><a:noFill/></a:ln>");
            }
            out.push_str("</p:spPr>");
            check_xml_budget(out, *nodes)?;
            if !paragraphs.is_empty() {
                out.push_str("<p:txBody><a:bodyPr wrap=\"square\"/><a:lstStyle/>");
                append_paragraphs_xml(out, nodes, paragraphs)?;
                out.push_str("</p:txBody>");
            }
            out.push_str("</p:sp>");
        }
        ElementKind::Table {
            rtl,
            col_widths,
            rows,
        } => {
            *nodes = nodes.saturating_add(16 + col_widths.len());
            let rtl_attr = if *rtl { r#" rtl="1""# } else { "" };
            let _ = write!(
                out,
                r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{shape_id}" name="Table {shape_id}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm{rot_attr}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr firstRow="1" bandRow="1"{rtl_attr}/><a:tblGrid>"#
            );
            for &cw in col_widths {
                let _ = write!(out, r#"<a:gridCol w="{}"/>"#, px_to_emu(cw));
            }
            out.push_str("</a:tblGrid>");
            check_xml_budget(out, *nodes)?;
            for row in rows {
                *nodes = nodes.saturating_add(1);
                let _ = write!(out, r#"<a:tr h="{}">"#, px_to_emu(row.height));
                for cell in &row.cells {
                    *nodes = nodes.saturating_add(8);
                    out.push_str("<a:tc><a:txBody><a:bodyPr/><a:lstStyle/>");
                    if cell.paragraphs.is_empty() {
                        *nodes = nodes.saturating_add(1);
                        out.push_str("<a:p/>");
                    } else {
                        append_paragraphs_xml(out, nodes, &cell.paragraphs)?;
                    }
                    out.push_str("</a:txBody><a:tcPr>");
                    if let Some(fill) = cell.fill {
                        out.push_str("<a:solidFill>");
                        append_srgb_clr(out, fill);
                        out.push_str("</a:solidFill>");
                    }
                    out.push_str("</a:tcPr></a:tc>");
                    check_xml_budget(out, *nodes)?;
                }
                out.push_str("</a:tr>");
            }
            out.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
        }
        ElementKind::Image {
            alt,
            crop,
            lock_ratio,
            ..
        } => {
            if let Some(rid) = img_rid {
                *nodes = nodes.saturating_add(18);
                let _ = write!(
                    out,
                    r#"<p:pic><p:nvPicPr><p:cNvPr id="{shape_id}" name="Image {shape_id}" descr=""#
                );
                append_xml_escaped(out, alt, *nodes)?;
                let locks = if *lock_ratio {
                    r#"<p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr>"#
                } else {
                    "<p:cNvPicPr/>"
                };
                let mut cuts = String::new();
                if !crop.is_none() {
                    cuts.push_str("<a:srcRect");
                    for (side, cut) in [
                        ("l", crop.left),
                        ("t", crop.top),
                        ("r", crop.right),
                        ("b", crop.bottom),
                    ] {
                        let cut = (cut * 100_000.).round() as i32;
                        if cut != 0 {
                            let _ = write!(cuts, r#" {side}="{cut}""#);
                        }
                    }
                    cuts.push_str("/>");
                }
                let _ = write!(
                    out,
                    r#""/>{locks}<p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{rid}"/>{cuts}<a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm{rot_attr}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#
                );
            }
        }
    }
    check_xml_budget(out, *nodes)
}

fn append_paragraphs_xml(
    out: &mut String,
    nodes: &mut usize,
    paragraphs: &[TextParagraph],
) -> Result<()> {
    for p in paragraphs {
        *nodes = nodes.saturating_add(3);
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
            *nodes = nodes.saturating_add(7);
            let sz = (run.font_size.clamp(4.0, 400.0) * 100.0).round() as u32;
            let b_attr = if run.bold { r#" b="1""# } else { "" };
            let i_attr = if run.italic { r#" i="1""# } else { "" };
            let u_attr = if run.underline { r#" u="sng""# } else { "" };
            let _ = write!(
                out,
                r#"<a:r><a:rPr sz="{sz}"{b_attr}{i_attr}{u_attr}><a:solidFill>"#
            );
            append_srgb_clr(out, run.color);
            out.push_str("</a:solidFill>");
            if let Some(family) = run.font.name() {
                *nodes = nodes.saturating_add(2);
                let _ = write!(
                    out,
                    r#"<a:latin typeface="{family}"/><a:cs typeface="{family}"/>"#
                );
            }
            out.push_str("</a:rPr><a:t>");
            append_xml_escaped(out, &run.text, *nodes)?;
            out.push_str("</a:t></a:r>");
            check_xml_budget(out, *nodes)?;
        }
        out.push_str("</a:p>");
        check_xml_budget(out, *nodes)?;
    }
    Ok(())
}

#[cfg(all(test, not(feature = "bundled-fonts"), not(target_arch = "wasm32")))]
#[path = "../tests/common/mod.rs"]
mod common;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{ImageFormat, SlideAspect};
    #[cfg(any(feature = "bundled-fonts", not(target_arch = "wasm32")))]
    use crate::edit::{SlideLayoutKind, TableCell, TableRow};
    use rosoom_core::Box2;
    use std::sync::Arc;

    fn tiny_png() -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut buf, 2, 2);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            let pixels = [
                255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
            ];
            writer.write_image_data(&pixels).unwrap();
        }
        buf
    }

    #[cfg(any(feature = "bundled-fonts", not(target_arch = "wasm32")))]
    #[test]
    fn pptx_roundtrip_preserves_slides_hidden_notes_rtl_alpha_images_and_tables() {
        #[cfg(not(feature = "bundled-fonts"))]
        common::register_test_font();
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
        s.set_slide_background(s2, [240, 244, 250, 128]).unwrap();
        s.set_slide_notes(s2, "ملاحظة عربية".into()).unwrap();
        s.add_element(
            s2,
            Box2::new(60.0, 320.0, 420.0, 140.0),
            ElementKind::Table {
                rtl: true,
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
        s.add_element(
            s2,
            Box2::new(520.0, 320.0, 80.0, 80.0),
            ElementKind::Image {
                format: ImageFormat::Png,
                bytes: Arc::from(tiny_png()),
                alt: "Sample PNG".into(),
                crop: Default::default(),
                lock_ratio: true,
            },
        )
        .unwrap();

        let bytes = write_pptx_bytes(&s).unwrap();
        assert_eq!(bytes, write_pptx_bytes(&s).unwrap());

        // Verify schema-required theme font and style list elements + tableStyles def attr.
        let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut theme_xml = String::new();
        std::io::Read::read_to_string(
            &mut zip.by_name("ppt/theme/theme1.xml").unwrap(),
            &mut theme_xml,
        )
        .unwrap();
        assert!(theme_xml.contains("<a:ea "));
        assert!(theme_xml.contains("<a:cs "));
        let mut tbl_styles = String::new();
        std::io::Read::read_to_string(
            &mut zip.by_name("ppt/tableStyles.xml").unwrap(),
            &mut tbl_styles,
        )
        .unwrap();
        assert!(tbl_styles.contains("def=\""));
        let mut slide2_xml = String::new();
        std::io::Read::read_to_string(
            &mut zip.by_name("ppt/slides/slide2.xml").unwrap(),
            &mut slide2_xml,
        )
        .unwrap();
        assert!(slide2_xml.contains("a:alpha"));
        assert!(slide2_xml.contains("rtl=\"1\""));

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
    fn xml_escape() {
        let mut s = DeckSession::new_blank(SlideAspect::Standard4x3).unwrap();
        s.set_slide_notes(0, "a < b & \"c\" \x00\x07 end".into())
            .unwrap();
        let deck = s.to_deck().unwrap();
        let slide = deck.slide(0).unwrap();
        assert_eq!(slide.notes, "a < b & \"c\"  end");
        assert!(deck.external.is_empty());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn atomic_save_guards() {
        let s = DeckSession::new_blank(SlideAspect::Standard4x3).unwrap();
        let dir = std::env::temp_dir().join(format!("shara2e7-save-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let p = dir.join("deck.pptx");
        let _ = fs::remove_file(&p);
        save_pptx_atomic(&s, &p, None, false).unwrap();
        assert!(save_pptx_atomic(&s, &p, None, false).is_err());
        assert!(save_pptx_atomic(&s, &p, Some(&p), true).is_err());
        save_pptx_atomic(&s, &p, None, true).unwrap();
        let _ = fs::remove_file(&p);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn round3_regressions_opc_table_styles_corrupt_image_notes_cap_and_history_media() {
        // 1. tableStyles.xml is wired in both presentation.xml.rels and [Content_Types].xml.
        let s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let bytes = write_pptx_bytes(&s).unwrap();
        let mut zip = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut ct = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("[Content_Types].xml").unwrap(), &mut ct)
            .unwrap();
        assert!(ct.contains("/ppt/tableStyles.xml"));
        let mut rels = String::new();
        std::io::Read::read_to_string(
            &mut zip.by_name("ppt/_rels/presentation.xml.rels").unwrap(),
            &mut rels,
        )
        .unwrap();
        assert!(rels.contains("relationships/tableStyles"));

        // 2. Corrupted PNG payload with valid header is rejected at admission time.
        let mut bad_png = tiny_png();
        bad_png.truncate(bad_png.len() - 6);
        let mut ms = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let bad_res = ms.add_element(
            0,
            Box2::new(10.0, 10.0, 100.0, 100.0),
            ElementKind::Image {
                format: ImageFormat::Png,
                bytes: Arc::from(bad_png),
                alt: "corrupt".into(),
                crop: Default::default(),
                lock_ratio: true,
            },
        );
        assert!(bad_res.is_err());

        // 3. Notes with 40,000 newlines are rejected before producing >100k XML nodes.
        assert!(ms.set_slide_notes(0, "\n".repeat(40_000)).is_err());

        // 4. Retained unique image payloads across history stay bounded within MAX_RETAINED_MEDIA_BYTES.
        let png_bytes = tiny_png();
        let id = ms
            .add_element(
                0,
                Box2::new(10.0, 10.0, 50.0, 50.0),
                ElementKind::Image {
                    format: ImageFormat::Png,
                    bytes: Arc::from(png_bytes.clone()),
                    alt: "ok".into(),
                    crop: Default::default(),
                    lock_ratio: true,
                },
            )
            .unwrap();
        ms.delete_element(0, id).unwrap();
        assert!(ms.retained_media_bytes() <= crate::edit::MAX_RETAINED_MEDIA_BYTES);
    }

    #[cfg(any(feature = "bundled-fonts", not(target_arch = "wasm32")))]
    #[test]
    fn bulleted_run_and_slide_glyph_limits_roundtrip() {
        #[cfg(not(feature = "bundled-fonts"))]
        common::register_test_font();
        // Bulleted paragraph enforces 255-run cap (256 runs rejected; 255 + bullet reloads cleanly).
        let mut rs = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let make_bulleted = |count: usize| TextParagraph {
            runs: (0..count)
                .map(|_| crate::edit::TextRun {
                    font: Default::default(),
                    text: "a".into(),
                    font_size: 12.0,
                    bold: false,
                    italic: false,
                    underline: false,
                    color: [0, 0, 0, 255],
                })
                .collect(),
            rtl: false,
            bullet: true,
            align: TextAlign::Left,
        };
        let too_many_runs = rs.add_element(
            0,
            Box2::new(20.0, 20.0, 400.0, 100.0),
            ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: vec![make_bulleted(256)],
            },
        );
        assert!(too_many_runs.is_err());
        rs.add_element(
            0,
            Box2::new(20.0, 20.0, 400.0, 100.0),
            ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: vec![make_bulleted(255)],
            },
        )
        .unwrap();
        let reloaded_runs = rs.to_deck().unwrap();
        let reloaded_slide0 = reloaded_runs.slide(0).unwrap();
        assert!(!reloaded_slide0.truncated);

        // Slide glyph cap (30,000) rejects 40 x 1,000 ASCII chars while 29,000 glyphs reload cleanly.
        let mut ts = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let forty_k: Vec<TextParagraph> = (0..40)
            .map(|_| TextParagraph::plain("x".repeat(1000), 12.0, false))
            .collect();
        let too_many_glyphs = ts.add_element(
            0,
            Box2::new(20.0, 20.0, 600.0, 300.0),
            ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: forty_k,
            },
        );
        assert!(too_many_glyphs.is_err());

        let twenty_nine_k: Vec<TextParagraph> = (0..29)
            .map(|_| TextParagraph::plain("x".repeat(1000), 12.0, false))
            .collect();
        ts.add_element(
            0,
            Box2::new(20.0, 20.0, 600.0, 300.0),
            ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: twenty_nine_k,
            },
        )
        .unwrap();
        let reloaded_ok = ts.to_deck().unwrap();
        let ok_slide0 = reloaded_ok.slide(0).unwrap();
        assert!(!ok_slide0.truncated);
    }
}

#[cfg(test)]
#[test]
fn preserve_slide_package_when_changing_background() {
    use crate::edit::SlideAspect;
    use std::io::Read;
    let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let baseline = session.slides().to_vec();
    let bytes = write_pptx_bytes(&session).unwrap();
    let mut writer = ZipWriter::new_append(Cursor::new(bytes)).unwrap();
    for name in ["ppt/charts/chart1.xml", "ppt/media/movie.mp4"] {
        writer
            .start_file(name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(b"opaque payload").unwrap();
    }
    let original = writer.finish().unwrap().into_inner();
    session.set_slide_background(0, [12, 34, 56, 255]).unwrap();
    session.set_slide_hidden(0, true).unwrap();
    let saved = with_original_slides(&original, &baseline, &session).unwrap();
    assert!(crate::open(&saved).unwrap().is_hidden(0));
    // Shown again, the slide loses nothing either.
    let hidden = session.slides().to_vec();
    session.set_slide_hidden(0, false).unwrap();
    let shown = with_original_slides(&saved, &hidden, &session).unwrap();
    assert!(!crate::open(&shown).unwrap().is_hidden(0));
    let mut before = ZipArchive::new(Cursor::new(original)).unwrap();
    let mut after = ZipArchive::new(Cursor::new(saved)).unwrap();
    assert_eq!(before.len(), after.len());
    for i in 0..before.len() {
        let mut part = before.by_index(i).unwrap();
        let name = part.name().unwrap().into_owned();
        let mut a = vec![];
        let mut b = vec![];
        part.read_to_end(&mut a).unwrap();
        after.by_name(&name).unwrap().read_to_end(&mut b).unwrap();
        if name == "ppt/slides/slide1.xml" {
            assert!(String::from_utf8(b).unwrap().contains("0C2238"));
        } else {
            assert_eq!(a, b, "{name}");
        }
    }
}
