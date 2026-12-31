// SPDX-License-Identifier: MPL-2.0
//! Deterministic OOXML `.pptx` serializer with schema compliance, reader-budget validation,
//! strict XML escaping, and atomic exclusive-creation saving.

use crate::{
    Parts,
    edit::{
        Crop, DeckSession, EditableSlide, ElementKind, Flip, Ready, SlideElement, TextAlign,
        TextParagraph, TextRun,
    },
    keep::{NS_A, NS_P, NS_R, assemble, escape},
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
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

mod odp;
pub use crate::markdown::write_markdown_deck;
pub use odp::{
    OdpFormat, OdpRewrites, odp_design_losses, odp_rewrites, write_fodp_bytes, write_odp_bytes,
    write_odp_format_bytes, write_otp_bytes,
};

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
    patch_original(input, baseline, edited, false)
}

/// An in-place save can retain the macro-enabled package, including its
/// signature when no bytes change. A .pptx copy must always convert it.
pub fn patch_original(
    input: &[u8],
    baseline: &[EditableSlide],
    edited: &DeckSession,
    pptm: bool,
) -> Option<Vec<u8>> {
    patch_powerpoint(
        input,
        baseline,
        edited,
        if pptm {
            PowerPointFormat::MacroEnabled
        } else {
            PowerPointFormat::Presentation
        },
    )
}

/// The package type of the PowerPoint main part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerPointFormat {
    Presentation,
    Show,
    Template,
    MacroEnabled,
}

/// Preserve unchanged parts when saving simple edits or changing file type.
pub fn patch_powerpoint(
    input: &[u8],
    baseline: &[EditableSlide],
    edited: &DeckSession,
    format: PowerPointFormat,
) -> Option<Vec<u8>> {
    use std::io::Read;
    // Binary presentations and encrypted containers are never ZIP patches.
    if !input.starts_with(b"PK") {
        return None;
    }
    let pptm = format == PowerPointFormat::MacroEnabled;
    if edited.designs_edited || edited.sections.edited || baseline.len() != edited.slides().len() {
        return None;
    }
    let deck = crate::open(input).ok()?;
    // Only the full writer updates presentation properties and transition times.
    if edited.theme.is_some()
        || &deck.show_settings() != edited.show_settings()
        || deck.custom_shows() != edited.custom_shows()
    {
        return None;
    }
    let crate::DeckSource::Pptx(source) = &deck.inner.source else {
        return None;
    };
    // Even an empty slide can change size without changing its elements.
    if source.dimensions() != (edited.width(), edited.height())
        || crate::keep::macro_enabled(source.parts()) != pptm
        || crate::keep::guides(source.parts()) != edited.guides
        || (!pptm && source.parts().contains_key("ppt/vbaProject.bin"))
    {
        return None;
    }
    let mut changed = std::collections::HashMap::new();
    for (index, (old, new)) in baseline.iter().zip(edited.slides()).enumerate() {
        // Text that lost its link still compares equal.
        if !crate::keep::same_texts(old, new) {
            return None;
        }
        // Origin equality deliberately ignores package references. A layout
        // change can affect only the slide relationship (e.g. two blank designs).
        match (old.layout.get(), new.layout.get()) {
            (None, None) => {}
            (Some(a), Some(b)) if a.deck.key() == b.deck.key() && a.path == b.path => {}
            _ => return None,
        }
        if old == new {
            continue;
        }
        if old.id != new.id
            || old.skip_title != new.skip_title
            || old.comments != new.comments
            || old.notes != new.notes
            || old.formatted_notes != new.formatted_notes
            || old.fade != new.fade
            || old.motion != new.motion
            || old.advance_ms != new.advance_ms
            || old.recording != new.recording
            || old.elements != new.elements
            || (old.background_fill != new.background_fill
                && !matches!(new.background_fill, Some(crate::edit::Background::Solid(_))))
            || old.hide_master_graphics != new.hide_master_graphics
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
                (old.background != new.background || old.background_fill != new.background_fill)
                    .then_some(new.background),
                (old.hidden != new.hidden).then_some(new.hidden),
            ),
        );
    }
    let manifest = crate::keep::manifest_for(source.parts(), format).ok()?;
    if changed.is_empty() && manifest.is_none() {
        return Some(input.to_vec());
    }
    let mut src = ZipArchive::new(Cursor::new(input)).ok()?;
    let mut dst = ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..src.len() {
        let mut entry = src.by_index(index).ok()?;
        let name = entry.name().ok()?.into_owned();
        if name.starts_with("_xmlsignatures/") || (!pptm && name.ends_with("vbaProject.bin")) {
            return None;
        }
        if name == "[Content_Types].xml"
            && let Some(xml) = &manifest
        {
            dst.start_file(name, SimpleFileOptions::default()).ok()?;
            dst.write_all(xml.as_bytes()).ok()?;
        } else if let Some((background, hidden)) = changed.remove(name.as_str()) {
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
    // Read back: a file without all slides is none.
    let again = crate::open(&bytes).ok()?;
    (again.len() == edited.slides().len()).then_some(bytes)
}

const EMU_PER_PX: f64 = 9525.0;
const MAX_XML_PART_BYTES: usize = 6 * 1024 * 1024;
const MAX_XML_NODES: usize = 95_000;
const MAX_ARCHIVE_UNCOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const MAX_SAFE_RATIO: u64 = 180;
/// A longer sound is stored as it is, for the reader refuses one that is packed far.
const MAX_SHORT_CLIP_BYTES: usize = 16 * 1024 * 1024;

const NS_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const NS_CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

const REL_OFFICE_DOC: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const REL_LAYOUT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout";
const REL_MASTER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster";
const REL_THEME: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme";
const REL_TABLE_STYLES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/tableStyles";

/// Serialize a `DeckSession` to deterministic, reader-compatible `.pptx` archive bytes.
/// A presentation that was opened from a file keeps the rest of that file.
pub fn write_pptx_bytes(session: &DeckSession) -> Result<Vec<u8>> {
    ensure!(!session.slides().is_empty(), "cannot export empty deck");
    let bytes = pack(session, &assemble(session)?)?;
    crate::diagnostics::Event::SaveFormat {
        format: crate::diagnostics::Format::Pptx,
        slides: session.slide_count(),
    }
    .record();
    Ok(bytes)
}

/// Write a show, template or presentation. Only an existing macro-enabled
/// package can supply a VBA project.
pub fn write_powerpoint_bytes(session: &DeckSession, format: PowerPointFormat) -> Result<Vec<u8>> {
    let diag_format = match format {
        PowerPointFormat::Presentation => return write_pptx_bytes(session),
        PowerPointFormat::MacroEnabled => return write_pptm_bytes(session),
        PowerPointFormat::Show => crate::diagnostics::Format::Ppsx,
        PowerPointFormat::Template => crate::diagnostics::Format::Potx,
    };
    ensure!(!session.slides().is_empty(), "cannot export empty deck");
    let mut parts = assemble(session)?;
    if let Some(xml) = crate::keep::manifest_for(&parts, format)? {
        parts.insert("[Content_Types].xml".into(), xml.into_bytes().into());
    }
    let bytes = pack(session, &parts)?;
    crate::diagnostics::Event::SaveFormat {
        format: diag_format,
        slides: session.slide_count(),
    }
    .record();
    Ok(bytes)
}

/// Save an opened macro-enabled presentation without changing its format.
pub fn write_pptm_bytes(session: &DeckSession) -> Result<Vec<u8>> {
    ensure!(
        session.can_rewrite_original(),
        "a preview would replace a slide"
    );
    let (parts, _) = crate::keep::build_for(session, &crate::keep::Places::new(), true)?;
    let bytes = pack(session, &parts)?;
    crate::diagnostics::Event::SaveFormat {
        format: crate::diagnostics::Format::Pptm,
        slides: session.slide_count(),
    }
    .record();
    Ok(bytes)
}

/// Serialize a [`DeckSession`] into the requested [`crate::DeckFormat`].
pub fn write_deck_bytes(
    session: &DeckSession,
    format: crate::DeckFormat,
    original: Option<(&[u8], &[EditableSlide])>,
) -> Result<Vec<u8>> {
    match format {
        crate::DeckFormat::Pptx | crate::DeckFormat::Ppt => {
            if let Some((bytes, baseline)) = original
                && let Some(patched) = patch_original(bytes, baseline, session, false)
            {
                crate::diagnostics::Event::SaveFormat {
                    format: crate::diagnostics::Format::Pptx,
                    slides: session.slide_count(),
                }
                .record();
                return Ok(patched);
            }
            write_pptx_bytes(session)
        }
        crate::DeckFormat::Ppsx => {
            if let Some((bytes, baseline)) = original
                && let Some(patched) =
                    patch_powerpoint(bytes, baseline, session, PowerPointFormat::Show)
            {
                crate::diagnostics::Event::SaveFormat {
                    format: crate::diagnostics::Format::Ppsx,
                    slides: session.slide_count(),
                }
                .record();
                return Ok(patched);
            }
            write_powerpoint_bytes(session, PowerPointFormat::Show)
        }
        crate::DeckFormat::Potx => {
            if let Some((bytes, baseline)) = original
                && let Some(patched) =
                    patch_powerpoint(bytes, baseline, session, PowerPointFormat::Template)
            {
                crate::diagnostics::Event::SaveFormat {
                    format: crate::diagnostics::Format::Potx,
                    slides: session.slide_count(),
                }
                .record();
                return Ok(patched);
            }
            write_powerpoint_bytes(session, PowerPointFormat::Template)
        }
        crate::DeckFormat::Pptm => {
            if let Some((bytes, baseline)) = original
                && let Some(patched) = patch_original(bytes, baseline, session, true)
            {
                crate::diagnostics::Event::SaveFormat {
                    format: crate::diagnostics::Format::Pptm,
                    slides: session.slide_count(),
                }
                .record();
                return Ok(patched);
            }
            write_pptm_bytes(session)
        }
        crate::DeckFormat::Odp => write_odp_bytes(session, original),
        crate::DeckFormat::Otp => write_otp_bytes(session, original),
        crate::DeckFormat::Fodp => write_fodp_bytes(session, original),
        crate::DeckFormat::Markdown => write_markdown_deck(session),
    }
}

/// Serialize a [`DeckSession`] back into its tracked open source format
/// (falling back to `.pptx` for newly created sessions without a source format).
pub fn write_native_bytes(
    session: &DeckSession,
    original: Option<(&[u8], &[EditableSlide])>,
) -> Result<Vec<u8>> {
    let format = session.source_format().unwrap_or(crate::DeckFormat::Pptx);
    write_deck_bytes(session, format, original)
}

/// The presentation for a recovery copy: put together like a save, whatever its size.
pub(crate) fn write_roomy(session: &DeckSession) -> Result<Vec<u8>> {
    zip_parts(&assemble(session)?, CompressionMethod::Deflated)
}

/// Whether the slides of a session can be saved and drawn, by the limits for
/// each part. It is asked for one slide at a time: the limit for the size of
/// the whole file is only looked at in a save.
pub(crate) fn check_size(session: &DeckSession) -> Result<()> {
    let parts = assemble(session)?;
    let opened = session.origin.as_ref();
    check_parts(&parts, opened.and_then(crate::Deck::parts))?;
    // What could not be drawn when it was opened can't be drawn now either.
    if opened.is_some_and(crate::Deck::any_truncated) {
        return Ok(());
    }
    let deck = crate::from_parts(parts)?;
    for idx in 0..deck.len() {
        let slide = deck.slide(idx).context("the slide can't be read")?;
        ensure!(!slide.truncated, "the slide is more than can be drawn");
    }
    Ok(())
}

/// The presentation for the clipboard: without the properties of the file,
/// which are nobody else's business. Also tells what does not come along when
/// the slides at `away` are not in it.
pub(crate) fn write_fragment(
    session: &DeckSession,
    away: &crate::keep::Places,
) -> Result<(Vec<u8>, Vec<crate::keep::Lost>)> {
    let (mut parts, lost) = crate::keep::build(session, away)?;
    parts.retain(|path, _| !path.starts_with("docProps/") && !path.starts_with("customXml/"));
    let rels = build_rels_xml(&[("rId1", REL_OFFICE_DOC, "ppt/presentation.xml")]);
    parts.insert("_rels/.rels".into(), rels.into_bytes().into());
    Ok((pack(session, &parts)?, lost))
}

fn pack(session: &DeckSession, parts: &Parts) -> Result<Vec<u8>> {
    let opened = session.origin.as_ref();
    check_parts(parts, opened.and_then(crate::Deck::parts))?;
    let candidate = zip_parts(parts, CompressionMethod::Deflated)?;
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
        zip_parts(parts, CompressionMethod::Stored)?
    } else {
        candidate
    };
    ensure!(
        final_bytes.len() <= crate::MAX_INPUT,
        "serialized presentation exceeds the input limit of the reader"
    );
    // Validate full materialized reload compatibility (glyphs, layout work, and image pixels).
    let reopened =
        crate::open(&final_bytes).context("serialized presentation failed reader validation")?;
    // What could not be drawn when it was opened can't be drawn now either.
    let partial = opened.is_some_and(crate::Deck::any_truncated);
    for idx in 0..reopened.len() {
        let slide = reopened
            .slide(idx)
            .context("serialized slide failed reader materialization")?;
        ensure!(
            partial || !slide.truncated,
            "serialized slide exceeds reader rendering budgets"
        );
    }
    Ok(final_bytes)
}

/// Check the limits of the reader for all parts that are not as they were.
fn check_parts(parts: &Parts, opened: Option<&Parts>) -> Result<()> {
    ensure!(
        parts.len() <= crate::MAX_ENTRIES,
        "archive entry count exceeds reader limit"
    );
    let (mut size, mut clips) = (0usize, 0usize);
    for (path, bytes) in parts {
        if crate::clip_part(path) {
            ensure!(
                bytes.len() <= crate::edit::media::MAX_CLIP_BYTES,
                "clip exceeds reader limit"
            );
            clips = clips.saturating_add(bytes.len());
        } else {
            size = size.saturating_add(bytes.len());
        }
    }
    ensure!(
        size <= MAX_ARCHIVE_UNCOMPRESSED_BYTES,
        "archive expanded size exceeds 64 MiB reader limit"
    );
    ensure!(
        clips <= crate::edit::MAX_DECK_MEDIA_BYTES,
        "clips exceed reader limit"
    );
    for (path, bytes) in parts {
        let same = opened
            .and_then(|opened| opened.get(path))
            .is_some_and(|known| Arc::ptr_eq(known, bytes));
        if same || !(path.ends_with(".xml") || path.ends_with(".rels")) {
            continue;
        }
        ensure!(
            bytes.len() <= MAX_XML_PART_BYTES,
            "XML part exceeds 6 MiB reader limit"
        );
        roxmltree::Document::parse_with_options(
            std::str::from_utf8(bytes).context("invalid UTF-8 XML part")?,
            roxmltree::ParsingOptions {
                allow_dtd: false,
                nodes_limit: 100_000,
                ..Default::default()
            },
        )
        .with_context(|| format!("invalid XML part {path}"))?;
    }
    Ok(())
}

pub(crate) fn zip_parts(parts: &Parts, method: CompressionMethod) -> Result<Vec<u8>> {
    let opts = SimpleFileOptions::default()
        .compression_method(method)
        .last_modified_time(zip::DateTime::default());
    let mut zip = ZipWriter::new(Cursor::new(Vec::with_capacity(16 * 1024)));
    let mut paths: Vec<_> = parts.keys().collect();
    // The two parts that say what the others are come first.
    paths.sort_by_key(|path| match path.as_str() {
        "[Content_Types].xml" => (0, path.as_str()),
        "_rels/.rels" => (1, path.as_str()),
        _ => (2, path.as_str()),
    });
    // Clips are packed by their own formats already. Only a short WAV gains.
    let stored = opts.compression_method(CompressionMethod::Stored);
    for path in paths {
        let bytes = &parts[path];
        let packed = crate::clip_part(path)
            && (bytes.len() > MAX_SHORT_CLIP_BYTES || !path.ends_with(".wav"));
        zip.start_file(path.as_str(), if packed { stored } else { opts })?;
        zip.write_all(bytes)?;
    }
    Ok(zip.finish()?.into_inner())
}

/// A list of table styles without any.
pub(crate) fn no_table_styles() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><a:tblStyleLst xmlns:a="{NS_A}" def="{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}"/>"#
    )
}

/// A presentation of this app before it has slides.
pub(crate) fn blank_parts(width: f32, height: f32) -> Parts {
    let styles = no_table_styles();
    [
        ("[Content_Types].xml", build_content_types()),
        (
            "_rels/.rels",
            build_rels_xml(&[("rId1", REL_OFFICE_DOC, "ppt/presentation.xml")]),
        ),
        (
            "ppt/presentation.xml",
            build_presentation_xml(width, height),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            build_rels_xml(&[
                ("rId1", REL_MASTER, "slideMasters/slideMaster1.xml"),
                ("rId2", REL_TABLE_STYLES, "tableStyles.xml"),
            ]),
        ),
        ("ppt/slideMasters/slideMaster1.xml", build_master_xml()),
        (
            "ppt/slideMasters/_rels/slideMaster1.xml.rels",
            build_rels_xml(&[
                ("rId1", REL_LAYOUT, "../slideLayouts/slideLayout1.xml"),
                ("rId2", REL_THEME, "../theme/theme1.xml"),
            ]),
        ),
        ("ppt/slideLayouts/slideLayout1.xml", build_layout_xml()),
        (
            "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
            build_rels_xml(&[("rId1", REL_MASTER, "../slideMasters/slideMaster1.xml")]),
        ),
        ("ppt/theme/theme1.xml", build_theme_xml()),
        ("ppt/tableStyles.xml", styles),
    ]
    .into_iter()
    .map(|(path, xml)| (path.to_owned(), xml.into_bytes().into()))
    .collect()
}

/// Move a file over another one. On Windows a virus scanner or the search index
/// can hold either of them for a moment, so this tries again for that long, and
/// once when it is nothing. It does not look whether the other one has changed
/// since.
#[cfg(not(target_arch = "wasm32"))]
fn move_over(from: &Path, to: &Path, patience: Duration) -> std::io::Result<()> {
    let start = Instant::now();
    loop {
        let Err(error) = fs::rename(from, to) else {
            return Ok(());
        };
        // Access denied, a sharing violation and a lock violation.
        let held = cfg!(windows) && matches!(error.raw_os_error(), Some(5 | 32 | 33));
        let left = patience.saturating_sub(start.elapsed());
        if !held || left.is_zero() {
            return Err(error);
        }
        std::thread::sleep(left.min(Duration::from_millis(20)));
    }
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
    write_atomic(
        bytes,
        target,
        protected_input,
        allow_overwrite,
        Duration::ZERO,
    )
}

/// Put `bytes` in the place of the file at `target`, all of them or none. Waits
/// this long for another program that holds the file. What that program writes
/// meanwhile is lost, so this is only for a file whose writers take turns, and
/// not for a document. The error of the system is
/// in the one it gives, so that the caller can tell whether trying again helps.
#[cfg(not(target_arch = "wasm32"))]
pub fn replace_file(bytes: &[u8], target: &Path, patience: Duration) -> Result<()> {
    write_atomic(bytes, target, None, true, patience)
}

#[cfg(not(target_arch = "wasm32"))]
fn write_atomic(
    bytes: &[u8],
    target: &Path,
    protected_input: Option<&Path>,
    allow_overwrite: bool,
    patience: Duration,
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
        if let Err(err) = move_over(&temp, target, patience) {
            let _ = fs::remove_file(&temp);
            return Err(err).context("commit saved file");
        }
    } else {
        let published = crate::new_name::publish(&temp, target);
        if published.is_err() {
            let _ = fs::remove_file(&temp);
        }
        match published {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                bail!("destination file already exists (pass --force to overwrite)");
            }
            Err(err) => return Err(err).context("commit saved file without overwrite"),
        }
    }
    #[cfg(unix)]
    {
        // The file is there, also on a drive that cannot flush a folder.
        let _ = fs::File::open(parent).and_then(|dir| dir.sync_all());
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

/// Atomically save a `DeckSession` in `format` to `target` with exclusive temp-file creation
/// and optional overwrite / contributing-input protection.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_deck_atomic(
    session: &DeckSession,
    format: crate::DeckFormat,
    target: &Path,
    protected_input: Option<&Path>,
    allow_overwrite: bool,
) -> Result<()> {
    let bytes = write_deck_bytes(session, format, None)?;
    write_bytes_atomic(&bytes, target, protected_input, allow_overwrite)
}

/// Return `true` if `a` and `b` are the same path, also when written another way.
#[cfg(not(target_arch = "wasm32"))]
pub fn same_path(a: &Path, b: &Path) -> bool {
    a == b
        || fs::canonicalize(a)
            .ok()
            .zip(fs::canonicalize(b).ok())
            .is_some_and(|(ca, cb)| ca == cb)
}

/// Return `true` if `a` and `b` denote the same file: hard links are one file. Only to refuse
/// something. Two files can share a number on some drives, so it must never permit a write.
#[cfg(not(target_arch = "wasm32"))]
pub fn same_file_identity(a: &Path, b: &Path) -> bool {
    if same_path(a, b) {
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
    #[cfg(windows)]
    if same_file::is_same_file(a, b).unwrap_or(false) {
        return true;
    }
    false
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn two_names_of_one_file_are_the_same_file() {
    let dir = std::env::temp_dir().join(format!("shara2e7-names-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let [one, link, other, none] = ["one", "link", "other", "none"].map(|n| dir.join(n));
    fs::write(&one, "x").unwrap();
    fs::write(&other, "x").unwrap();
    fs::hard_link(&one, &link).unwrap();
    assert!(same_file_identity(&one, &link) && !same_path(&one, &link));
    assert!(same_path(&one, &dir.join(".").join("one")));
    assert!(!same_file_identity(&one, &other) && !same_file_identity(&one, &none));
    fs::remove_dir_all(dir).unwrap();
}

pub(crate) fn px_to_emu(px: f32) -> i64 {
    (px as f64 * EMU_PER_PX).round() as i64
}

/// The width of a line in the file. A thin one stays thin, but is never 0.
pub(crate) fn line_width(px: f32) -> i64 {
    px_to_emu(px).max(1)
}

pub(crate) fn append_srgb_clr(out: &mut String, c: [u8; 4]) {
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

fn build_rels_xml(entries: &[(&str, &str, &str)]) -> String {
    let mut s =
        format!(r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="{NS_REL}">"#);
    for (id, kind, target) in entries {
        let _ = write!(
            s,
            r#"<Relationship Id="{id}" Type="{kind}" Target="{target}"/>"#
        );
    }
    s.push_str("</Relationships>");
    s
}

fn build_content_types() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="{NS_CT}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/><Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/><Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/><Override PartName="/ppt/tableStyles.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml"/></Types>"#
    )
}

fn build_presentation_xml(width: f32, height: f32) -> String {
    let cx = px_to_emu(width);
    let cy = px_to_emu(height);
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:presentation xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst/><p:sldSz cx="{cx}" cy="{cy}"/><p:notesSz cx="{cy}" cy="{cx}"/></p:presentation>"#
    )
}

pub(crate) fn build_master_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:sldMaster xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#
    )
}

pub(crate) fn build_layout_xml() -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:sldLayout xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}" type="blank"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld></p:sldLayout>"#
    )
}

pub(crate) fn build_theme_xml() -> String {
    // ECMA-376 DrawingML compliant: majorFont/minorFont include latin/ea/cs, and each style list
    // in fmtScheme contains the schema-required minimum of 3 entries.
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><a:theme xmlns:a="{NS_A}" name="Shara2e7"><a:themeElements><a:clrScheme name="Default"><a:dk1><a:srgbClr val="1C2026"/></a:dk1><a:lt1><a:srgbClr val="FFFFFF"/></a:lt1><a:dk2><a:srgbClr val="334155"/></a:dk2><a:lt2><a:srgbClr val="F1F5F9"/></a:lt2><a:accent1><a:srgbClr val="2563EB"/></a:accent1><a:accent2><a:srgbClr val="059669"/></a:accent2><a:accent3><a:srgbClr val="D97706"/></a:accent3><a:accent4><a:srgbClr val="DC2626"/></a:accent4><a:accent5><a:srgbClr val="7C3AED"/></a:accent5><a:accent6><a:srgbClr val="0891B2"/></a:accent6><a:hlink><a:srgbClr val="1D4ED8"/></a:hlink><a:folHlink><a:srgbClr val="6D28D9"/></a:folHlink></a:clrScheme><a:fontScheme name="Default"><a:majorFont><a:latin typeface="DejaVu Sans"/><a:ea typeface=""/><a:cs typeface=""/></a:majorFont><a:minorFont><a:latin typeface="DejaVu Sans"/><a:ea typeface=""/><a:cs typeface=""/></a:minorFont></a:fontScheme><a:fmtScheme name="Default"><a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst><a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="19050"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="28575"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst><a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst><a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#
    )
}

/// Whether a master, layout or theme, also of the notes, is the one this writer puts in each file.
pub(crate) fn is_own_design(part: &[u8]) -> bool {
    [build_master_xml(), build_layout_xml(), build_theme_xml()]
        .iter()
        .any(|own| own.as_bytes() == part)
        || crate::keep::is_own_notes_master(part)
}

pub(crate) fn check_xml_budget(out: &str, nodes: usize) -> Result<()> {
    ensure!(
        out.len() <= MAX_XML_PART_BYTES,
        "XML part exceeds 6 MiB reader limit"
    );
    ensure!(nodes <= MAX_XML_NODES, "XML part exceeds reader node cap");
    Ok(())
}

pub(crate) fn build_notes_xml(notes: &str) -> Result<String> {
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><p:notes xmlns:a="{NS_A}" xmlns:p="{NS_P}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="Notes"/><p:cNvSpPr/><p:nvPr><p:ph type="body"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>"#
    );
    let mut nodes = 20usize;
    for line in notes.split('\n') {
        let direction = crate::keep::direction(line);
        nodes = nodes.saturating_add(if direction.is_empty() { 4 } else { 5 });
        s.push_str("<a:p>");
        s.push_str(direction);
        s.push_str("<a:r><a:t>");
        s.push_str(&escape(line));
        s.push_str("</a:t></a:r></a:p>");
        check_xml_budget(&s, nodes)?;
    }
    s.push_str("</p:txBody></p:sp></p:spTree></p:cSld></p:notes>");
    check_xml_budget(&s, nodes)?;
    Ok(s)
}

/// The attributes of a mirrored object.
pub(crate) fn flip_attrs(flip: Flip) -> String {
    let mut s = String::new();
    if flip.across {
        s.push_str(r#" flipH="1""#);
    }
    if flip.down {
        s.push_str(r#" flipV="1""#);
    }
    s
}

pub(crate) fn append_element_xml(
    out: &mut String,
    nodes: &mut usize,
    shape_id: usize,
    el: &SlideElement,
    image_blip: Option<&str>,
) -> Result<()> {
    let x = px_to_emu(el.bounds.x);
    let y = px_to_emu(el.bounds.y);
    let cx = px_to_emu(el.bounds.w);
    let cy = px_to_emu(el.bounds.h);
    check_xml_budget(out, *nodes)?;
    let mut rot_attr = if el.rotation_deg.abs() > 1e-3 {
        format!(r#" rot="{}""#, (el.rotation_deg * 60000.0).round() as i64)
    } else {
        String::new()
    };
    rot_attr.push_str(&flip_attrs(el.flip));

    let info = el.object_info();
    let nv = info.xml(
        shape_id as u32,
        match &el.kind {
            ElementKind::Shape { .. } => "Shape",
            ElementKind::Image { .. } => "Image",
            ElementKind::Chart(_) => "Chart",
            ElementKind::Table { .. } => "Table",
            ElementKind::Kept { .. } => "Connector",
        },
    );
    if info.decorative {
        *nodes += 3;
    }
    let slot = el.slot().filter(|b| !b.detached);
    let placeholder = if let Some(footer) = el.footer {
        format!(r#"<p:nvPr><p:ph type="{}"/></p:nvPr>"#, footer.xml())
    } else if let Some(binding) = &slot {
        format!("<p:nvPr>{}</p:nvPr>", binding.xml())
    } else {
        "<p:nvPr/>".to_owned()
    };
    match &el.kind {
        ElementKind::Chart(_) => {
            let reference = image_blip.context("missing chart relationship")?;
            write!(
                out,
                r#"<p:graphicFrame><p:nvGraphicFramePr>{nv}<p:cNvGraphicFramePr/>{placeholder}</p:nvGraphicFramePr><p:xfrm{rot_attr}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart">{reference}</a:graphicData></a:graphic></p:graphicFrame>"#
            )?;
        }
        ElementKind::Shape {
            shape,
            fill,
            stroke,
            paragraphs,
        } => {
            *nodes = nodes.saturating_add(24);
            let ready = shape.ready().or_else(|| Ready::find("rect"));
            let outline = if let crate::edit::ShapeKind::Custom(path) = shape {
                *nodes = nodes.saturating_add(path.len() * 4 + 8);
                path.xml()
            } else {
                ready.context("unknown shape")?.xml()
            };
            let _ = write!(
                out,
                r#"<p:sp><p:nvSpPr>{nv}<p:cNvSpPr/>{placeholder}</p:nvSpPr><p:spPr>"#
            );
            if !slot.as_ref().is_some_and(|b| b.inherits(el)) {
                let _ = write!(
                    out,
                    r#"<a:xfrm{rot_attr}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>"#
                );
            }
            out.push_str(&outline);
            if let Some(c) = fill {
                out.push_str("<a:solidFill>");
                append_srgb_clr(out, *c);
                out.push_str("</a:solidFill>");
            } else {
                out.push_str("<a:noFill/>");
            }
            if let Some((sc, sw)) = stroke {
                let w_emu = line_width(*sw);
                let _ = write!(out, r#"<a:ln w="{w_emu}"><a:solidFill>"#);
                append_srgb_clr(out, *sc);
                out.push_str("</a:solidFill></a:ln>");
            } else {
                out.push_str("<a:ln><a:noFill/></a:ln>");
            }
            out.push_str("</p:spPr>");
            check_xml_budget(out, *nodes)?;
            if !paragraphs.is_empty() || el.text_frame != Default::default() {
                out.push_str("<p:txBody>");
                out.push_str(&el.text_frame.xml());
                out.push_str("<a:lstStyle/>");
                if paragraphs.is_empty() {
                    out.push_str("<a:p/>");
                } else {
                    append_paragraphs_xml(out, nodes, paragraphs)?;
                }
                out.push_str("</p:txBody>");
            }
            out.push_str("</p:sp>");
        }
        ElementKind::Table {
            style,
            rtl,
            col_widths,
            rows,
        } => {
            *nodes = nodes.saturating_add(16 + col_widths.len());
            let props = table_properties(style, *rtl);
            let _ = write!(
                out,
                r#"<p:graphicFrame><p:nvGraphicFramePr>{nv}<p:cNvGraphicFramePr/>{placeholder}</p:nvGraphicFramePr><p:xfrm{rot_attr}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl>{props}<a:tblGrid>"#
            );
            for &cw in col_widths {
                let _ = write!(out, r#"<a:gridCol w="{}"/>"#, px_to_emu(cw));
            }
            out.push_str("</a:tblGrid>");
            check_xml_budget(out, *nodes)?;
            for (r, row) in rows.iter().enumerate() {
                *nodes = nodes.saturating_add(1);
                let _ = write!(out, r#"<a:tr h="{}">"#, px_to_emu(row.height));
                for (c, cell) in row.cells.iter().enumerate() {
                    *nodes =
                        nodes.saturating_add(8 + 3 * cell.format.borders.iter().flatten().count());
                    out.push_str("<a:tc");
                    for (name, value) in el.kind.spans((r, c)) {
                        if let Some(value) = value {
                            let _ = write!(out, r#" {name}="{value}""#);
                        }
                    }
                    out.push_str("><a:txBody><a:bodyPr/><a:lstStyle/>");
                    if cell.paragraphs.is_empty() {
                        *nodes = nodes.saturating_add(1);
                        out.push_str("<a:p/>");
                    } else {
                        append_paragraphs_xml(out, nodes, &cell.paragraphs)?;
                    }
                    out.push_str("</a:txBody>");
                    out.push_str(&cell_properties(cell));
                    out.push_str("</a:tc>");
                    check_xml_budget(out, *nodes)?;
                }
                out.push_str("</a:tr>");
            }
            out.push_str("</a:tbl></a:graphicData></a:graphic></p:graphicFrame>");
        }
        ElementKind::Image {
            crop,
            effects,
            lock_ratio,
            ..
        } => {
            if let Some(blip) = image_blip {
                *nodes = nodes.saturating_add(18);
                let locks = if *lock_ratio {
                    r#"<p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr>"#
                } else {
                    "<p:cNvPicPr/>"
                };

                let geom = picture_geom(*effects);
                let line = picture_line(*effects);
                *nodes += blip.matches('<').count() + line.matches('<').count();
                let cuts = if crop.is_none() {
                    String::new()
                } else {
                    crop_xml(crop)
                };
                let _ = write!(
                    out,
                    r#"<p:pic><p:nvPicPr>{nv}{locks}{placeholder}</p:nvPicPr><p:blipFill>{blip}{cuts}<a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm{rot_attr}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>{geom}{line}</p:spPr></p:pic>"#
                );
            }
        }
        ElementKind::Kept { stroke, .. } if el.connector.is_some() => {
            *nodes = nodes.saturating_add(20);
            let outline = el
                .connector
                .as_ref()
                .context("missing connector")?
                .preset
                .xml();
            let _ = write!(
                out,
                r#"<p:cxnSp><p:nvCxnSpPr>{nv}<p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm{rot_attr}><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>{outline}"#
            );
            if let Some((color, width)) = stroke {
                let _ = write!(out, r#"<a:ln w="{}"><a:solidFill>"#, line_width(*width));
                append_srgb_clr(out, *color);
                out.push_str(r#"</a:solidFill><a:tailEnd type="triangle"/></a:ln>"#);
            } else {
                out.push_str("<a:ln><a:noFill/></a:ln>");
            }
            out.push_str("</p:spPr></p:cxnSp>");
        }
        ElementKind::Kept { .. } => anyhow::bail!("an object without its file"),
    }
    check_xml_budget(out, *nodes)
}

pub(crate) fn picture_geom(e: crate::edit::PictureEffects) -> String {
    let shape = if e.oval { "ellipse" } else { "rect" };
    format!(r#"<a:prstGeom prst="{shape}"><a:avLst/></a:prstGeom>"#)
}

fn rgb_hex([r, g, b]: [u8; 3]) -> String {
    format!("{r:02X}{g:02X}{b:02X}")
}

pub(crate) fn picture_line(e: crate::edit::PictureEffects) -> String {
    if e.border == 0 {
        return String::new();
    }
    format!(
        r#"<a:ln w="{}"><a:solidFill><a:srgbClr val="{}"/></a:solidFill></a:ln>"#,
        line_width(e.border.into()),
        rgb_hex(e.border_color)
    )
}

pub(crate) fn picture_fx(e: crate::edit::PictureEffects) -> String {
    use crate::edit::Recolor;
    let mut xml = String::new();
    if let Some(rgb) = e.background {
        let c = rgb_hex(rgb);
        let _ = write!(
            xml,
            r#"<a:clrChange useA="0"><a:clrFrom><a:srgbClr val="{c}"/></a:clrFrom><a:clrTo><a:srgbClr val="{c}"><a:alpha val="0"/></a:srgbClr></a:clrTo></a:clrChange>"#
        );
    }
    if e.brightness != 0 || e.contrast != 0 {
        let _ = write!(
            xml,
            r#"<a:lum bright="{}" contrast="{}"/>"#,
            i32::from(e.brightness) * 1000,
            i32::from(e.contrast) * 1000
        );
    }
    if e.saturation != 0 {
        let _ = write!(xml, r#"<a:hsl sat="{}"/>"#, i32::from(e.saturation) * 1000);
    }
    match e.recolor {
        Recolor::Original => {}
        Recolor::Grayscale => xml.push_str("<a:grayscl/>"),
        Recolor::Duotone(a, b) => {
            let _ = write!(
                xml,
                r#"<a:duotone><a:srgbClr val="{}"/><a:srgbClr val="{}"/></a:duotone>"#,
                rgb_hex(a),
                rgb_hex(b)
            );
        }
    }
    if e.transparency != 0 {
        let _ = write!(
            xml,
            r#"<a:alphaModFix amt="{}"/>"#,
            100000 - u32::from(e.transparency) * 1000
        );
    }
    xml
}

pub(crate) fn crop_xml(crop: &Crop) -> String {
    let mut xml = String::from("<a:srcRect");
    for (side, cut) in [
        ("l", crop.left),
        ("t", crop.top),
        ("r", crop.right),
        ("b", crop.bottom),
    ] {
        let cut = (cut * 100_000.).round() as i32;
        if cut != 0 {
            let _ = write!(xml, r#" {side}="{cut}""#);
        }
    }
    xml.push_str("/>");
    xml
}

/// Whether the paragraph can have its line breaks written out, which makes
/// more pieces of it than it has runs.
pub(crate) fn breaks_fit(p: &TextParagraph) -> bool {
    let pieces = p
        .runs
        .iter()
        .map(|run| 2 * run.text.matches('\n').count() + 1);
    pieces.sum::<usize>() <= crate::edit::MAX_RUNS_PER_PARAGRAPH
}

/// The colour behind a run.
pub(crate) fn highlight(color: [u8; 4]) -> String {
    let mut out = String::from("<a:highlight>");
    append_srgb_clr(&mut out, color);
    out.push_str("</a:highlight>");
    out
}

pub(crate) fn underline_xml(e: crate::edit::TextEffects) -> String {
    let mut out = String::new();
    if e.line.is_some() || e.width.is_some() {
        out.push_str("<a:uLn");
        if let Some(w) = e.width {
            let _ = write!(out, r#" w="{w}""#);
        }
        out.push('>');
        if let Some(c) = e.line {
            out.push_str("<a:solidFill>");
            append_srgb_clr(&mut out, c);
            out.push_str("</a:solidFill>");
        }
        out.push_str("</a:uLn>");
    }
    if let Some(c) = e.fill {
        out.push_str("<a:uFill><a:solidFill>");
        append_srgb_clr(&mut out, c);
        out.push_str("</a:solidFill></a:uFill>");
    }
    out
}

/// The look of a run, as an element with this name.
pub(crate) fn run_style(run: &TextRun, tag: &str) -> String {
    let sz = (run.font_size.clamp(4.0, 400.0) * 100.0).round() as u32;
    let mut out = format!(r#"<a:{tag} sz="{sz}""#);
    for (on, mark) in [(run.bold, r#" b="1""#), (run.italic, r#" i="1""#)] {
        if on {
            out.push_str(mark);
        }
    }
    if run.underline || !run.effects.underline.is_empty() {
        let _ = write!(out, r#" u="{}""#, run.underline_name());
    }
    if run.strike || run.effects.explicit_strike {
        let _ = write!(out, r#" strike="{}""#, run.strike_name());
    }
    if !run.effects.cap.is_empty() {
        let _ = write!(out, r#" cap="{}""#, run.capitals());
    }
    if run.baseline != 0 {
        let _ = write!(out, r#" baseline="{}""#, run.baseline);
    }
    if run.spacing != 0 {
        let _ = write!(out, r#" spc="{}""#, run.spacing);
    }
    out.push_str(&run.proofing.attributes(&run.text));
    out.push_str("><a:solidFill>");
    append_srgb_clr(&mut out, run.color);
    out.push_str("</a:solidFill>");
    if let Some(color) = run.highlight {
        out.push_str(&highlight(color));
    }
    out.push_str(&underline_xml(run.effects));
    for (tag, name) in run.font.elements() {
        if let Some(name) = name {
            out.push_str(&crate::fonts::element(tag, name));
        }
    }
    let _ = write!(out, "</a:{tag}>");
    out
}

/// A run with `style`, its `rPr`. With `breaks`, lines end with real breaks.
pub(crate) fn append_run_xml(out: &mut String, run: &TextRun, style: &str, breaks: bool) {
    if let Some(rtl) = run.equation_rtl() {
        out.push_str(&crate::equation::write(run, rtl));
        return;
    }
    if let Some(field) = run.origin.live {
        let id = out.len();
        let _ = write!(
            out,
            r#"<a:fld id="{{88C28A7B-4B86-42DB-8BA7-{id:012X}}}" type="{}">{style}<a:t>{}</a:t></a:fld>"#,
            field.name(),
            escape(&run.text)
        );
        return;
    }
    if !breaks || !run.text.contains('\n') {
        let _ = write!(out, "<a:r>{style}<a:t>{}</a:t></a:r>", escape(&run.text));
        return;
    }
    for (i, line) in run.text.split('\n').enumerate() {
        if i > 0 {
            let _ = write!(out, "<a:br>{style}</a:br>");
        }
        if !line.is_empty() {
            let _ = write!(out, "<a:r>{style}<a:t>{}</a:t></a:r>", escape(line));
        }
    }
}

pub(crate) fn append_paragraphs_xml(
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
            TextAlign::Distribute => "dist",
        };
        let rtl_attr = if p.rtl { r#" rtl="1""# } else { "" };
        let _ = write!(
            out,
            r#"<a:p><a:pPr algn="{algn}"{rtl_attr}{}>"#,
            crate::lists::whole_attributes(&p.list, p.rtl)
        );
        let space = crate::paragraph::fresh(p.space, Default::default());
        *nodes = nodes.saturating_add(space.matches("<a:").count());
        out.push_str(&space);
        out.push_str(&crate::lists::whole_mark(&p.list));
        if !p.tabs.is_empty() {
            *nodes = nodes.saturating_add(1 + p.tabs.len());
            out.push_str(&crate::paragraph::tabs_xml(&p.tabs));
        }
        out.push_str("</a:pPr>");
        let breaks = breaks_fit(p);
        if let Some(run) = p.runs.first()
            && p.runs.iter().all(|run| run.text.is_empty())
        {
            // PowerPoint drops a run without text, and its look with it.
            *nodes = nodes.saturating_add(12);
            out.push_str(&run_style(run, "endParaRPr"));
            out.push_str("</a:p>");
            check_xml_budget(out, *nodes)?;
            continue;
        }
        for run in &p.runs {
            *nodes = nodes.saturating_add(
                9 + usize::from(run.font.asian.is_some())
                    + 3 * usize::from(run.highlight.is_some()),
            );
            append_run_xml(out, run, &run_style(run, "rPr"), breaks);
            check_xml_budget(out, *nodes)?;
        }
        out.push_str("</a:p>");
        check_xml_budget(out, *nodes)?;
    }
    Ok(())
}

#[cfg(all(test, not(feature = "bundled-fonts"), not(target_arch = "wasm32")))]
#[path = "../tests/common/mod.rs"]
pub(crate) mod common;

pub(crate) fn table_properties(style: &crate::edit::TableStyle, rtl: bool) -> String {
    let mut out = String::from("<a:tblPr");
    for (flag, on) in crate::edit::FLAGS.into_iter().zip(style.flags) {
        if on {
            let _ = write!(out, r#" {flag}="1""#);
        }
    }
    if rtl {
        out.push_str(r#" rtl="1""#);
    }
    if style.id.is_empty() {
        out.push_str("/>");
    } else {
        let _ = write!(
            out,
            "><a:tableStyleId>{}</a:tableStyleId></a:tblPr>",
            escape(&style.id)
        );
    }
    out
}

pub(crate) fn border_xml(edge: &str, (width, color): (u32, [u8; 4])) -> String {
    let mut out = format!(r#"<a:{edge} w="{width}">"#);
    if width == 0 {
        out.push_str("<a:noFill/>");
    } else {
        out.push_str("<a:solidFill>");
        append_srgb_clr(&mut out, color);
        out.push_str("</a:solidFill>");
    }
    let _ = write!(out, "</a:{edge}>");
    out
}

pub(crate) fn cell_properties(cell: &crate::edit::TableCell) -> String {
    let mut out = String::from("<a:tcPr");
    for (name, value) in crate::edit::SIDES.into_iter().zip(cell.format.margins) {
        if let Some(px) = value {
            let _ = write!(out, r#" {name}="{}""#, px_to_emu(px));
        }
    }
    if let Some(anchor) = cell.format.anchor {
        let _ = write!(out, r#" anchor="{}""#, escape(anchor));
    }
    out.push('>');
    for (edge, line) in crate::edit::EDGES.into_iter().zip(cell.format.borders) {
        if let Some(line) = line {
            out.push_str(&border_xml(edge, line));
        }
    }
    if let Some(fill) = cell.fill {
        out.push_str("<a:solidFill>");
        append_srgb_clr(&mut out, fill);
        out.push_str("</a:solidFill>");
    } else if cell.format.no_fill {
        out.push_str("<a:noFill/>");
    }
    out.push_str("</a:tcPr>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{ImageFormat, SlideAspect};
    #[cfg(any(feature = "bundled-fonts", not(target_arch = "wasm32")))]
    use crate::edit::{ShapeKind, SlideLayoutKind, TableCell, TableRow};
    use rosoom_core::Box2;

    /// A program that looks at a file for a moment, as a virus scanner does, does
    /// not stop it from being saved. One that keeps it does, and nothing is left.
    #[cfg(windows)]
    #[test]
    fn a_file_that_is_held_for_a_moment_is_saved() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let folder = std::env::temp_dir().join(format!("shara2e7-held-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("deck.pptx");
        fs::write(&file, "one").unwrap();
        let mut options = OpenOptions::new();
        options.read(true).share_mode(FILE_SHARE_READ);
        let held = options.open(&file).unwrap();
        let error = replace_file(b"two", &file, Duration::ZERO).unwrap_err();
        let error = error.downcast_ref::<std::io::Error>().unwrap();
        assert!(matches!(error.raw_os_error(), Some(5 | 32 | 33)));
        assert_eq!(fs::read(&file).unwrap(), b"one");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(100));
                drop(held);
            });
            replace_file(b"two", &file, Duration::from_secs(60)).unwrap();
        });
        assert_eq!(fs::read(&file).unwrap(), b"two");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn backgrounds_are_one_edit_and_reject_invalid_fills() {
        use crate::edit::{Background, PictureMode};
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        deck.duplicate_slide(0).unwrap();
        let initial = deck.slides().to_vec();
        let bytes: Arc<[u8]> = tiny_png().into();
        let picture = Background::Picture {
            format: ImageFormat::Png,
            bytes: bytes.clone(),
            opacity: 128,
            mode: PictureMode::Tile,
        };
        deck.set_background(0, picture.clone(), true).unwrap();
        assert!(
            deck.slides()
                .iter()
                .all(|s| s.background_fill.as_ref() == Some(&picture))
        );
        assert_eq!(deck.retained_media_bytes(), bytes.len());
        assert!(deck.undo());
        assert_eq!(deck.slides(), initial);
        assert!(deck.redo());
        deck.hide_background_graphics(1, true, false).unwrap();
        assert!(!deck.slides()[0].hide_master_graphics && deck.slides()[1].hide_master_graphics);
        assert!(
            deck.set_background(
                0,
                Background::Linear {
                    angle: 0,
                    stops: vec![]
                },
                true
            )
            .is_err()
        );
        assert!(deck.undo());
        assert!(!deck.slides()[1].hide_master_graphics);
        assert!(deck.redo());
        assert!(deck.slides()[1].hide_master_graphics);
        deck.set_slide_background(1, [0; 4]).unwrap();
        assert_eq!(
            deck.slides()[1].background_fill,
            Some(Background::Solid([0; 4]))
        );
        assert_eq!(deck.slides()[0].background_fill, Some(picture));
    }

    #[test]
    fn native_backgrounds_render_and_reopen_in_both_formats() {
        use crate::edit::{Background, PictureMode, SlideLayoutKind};
        use crate::{Fill, Item};
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        let mut deck =
            DeckSession::new_with_layout(SlideAspect::Widescreen16x9, SlideLayoutKind::Blank, true)
                .unwrap();
        let bytes: Arc<[u8]> = tiny_png().into();
        let picture = |mode| Background::Picture {
            format: ImageFormat::Png,
            bytes: bytes.clone(),
            opacity: 128,
            mode,
        };
        let fills = [
            Background::Solid(red),
            Background::Linear {
                angle: 5400000,
                stops: vec![(0, red), (100000, blue)],
            },
            Background::Pattern {
                preset: 5,
                foreground: red,
                background: blue,
            },
            picture(PictureMode::Tile),
            picture(PictureMode::Stretch),
        ];
        for (i, fill) in fills.iter().enumerate() {
            if i > 0 {
                deck.duplicate_slide(i - 1).unwrap();
            }
            deck.set_background(i, fill.clone(), false).unwrap();
        }
        deck.hide_background_graphics(2, true, false).unwrap();
        for data in [
            write_pptx_bytes(&deck).unwrap(),
            write_odp_bytes(&deck, None).unwrap(),
        ] {
            let opened = crate::open(&data).unwrap();
            let (mut again, flat) =
                DeckSession::import(&opened, |_| panic!("unexpected raster")).unwrap();
            assert!(!flat);
            for (i, fill) in fills.iter().enumerate() {
                let slide = opened.slide(i).unwrap();
                assert!(!slide.truncated);
                let Item::Shape(shape) = &slide.page.items[0] else {
                    panic!("missing background")
                };
                match (i, shape.fill.as_ref().unwrap()) {
                    (0, Fill::Solid(c)) => assert_eq!(*c, red),
                    (1, Fill::Linear { start, end, stops }) => {
                        assert!(start.1 < end.1);
                        assert_eq!(stops[1].1, blue);
                    }
                    (2, Fill::Image { repeat, rgba, .. }) => {
                        assert!(*repeat);
                        assert!(rgba.as_chunks::<4>().0.iter().any(|p| p[2] == 255));
                    }
                    (3 | 4, Fill::Image { repeat, rgba, .. }) => {
                        assert_eq!(*repeat, i == 3);
                        assert_eq!(&rgba[..4], &[128, 0, 0, 128]);
                        assert_eq!(&rgba[4..8], &[0, 128, 0, 128]);
                    }
                    _ => panic!("wrong fill on slide {i}"),
                }
                let page = &again.slides()[i];
                assert_eq!(page.background_fill.as_ref(), Some(fill));
                assert_eq!(page.hide_master_graphics, i == 2);
                assert!(page.elements.is_empty());
            }
            again.hide_background_graphics(2, false, false).unwrap();
            again
                .set_background(0, picture(PictureMode::Tile), false)
                .unwrap();
            let changed = crate::open(&write_pptx_bytes(&again).unwrap()).unwrap();
            let (changed, _) =
                DeckSession::import(&changed, |_| panic!("unexpected raster")).unwrap();
            assert_eq!(
                changed.slides()[0].background_fill,
                Some(picture(PictureMode::Tile))
            );
            assert!(!changed.slides()[2].hide_master_graphics);
        }
    }

    #[test]
    fn cover_crops_the_physical_edges_and_preserves_the_picture() {
        use crate::edit::{Background, PictureMode};
        let mode = PictureMode::cover((2, 2), (1280., 720.));
        assert_eq!(mode, PictureMode::Fill([0, 21875, 0, 21875]));
        assert_eq!(
            PictureMode::cover((4, 1), (2., 1.)),
            PictureMode::Fill([25000, 0, 25000, 0])
        );
        let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let fill = Background::Picture {
            format: ImageFormat::Png,
            bytes: tiny_png().into(),
            opacity: 255,
            mode,
        };
        session.set_background(0, fill.clone(), false).unwrap();
        let opened = crate::open(&write_pptx_bytes(&session).unwrap()).unwrap();
        let (again, _) = DeckSession::import(&opened, |_| panic!("unexpected raster")).unwrap();
        assert_eq!(again.slides()[0].background_fill, Some(fill));
    }

    pub(super) fn tiny_png() -> Vec<u8> {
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
                style: Default::default(),
                rtl: true,
                col_widths: vec![210.0, 210.0],
                rows: vec![TableRow {
                    origin: Default::default(),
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
                effects: Default::default(),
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

    /// USB sticks with exFAT or FAT32 refuse every hard link.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_new_file_is_saved_without_hard_links() {
        use crate::new_name::{publish, stick};
        let folder = std::env::temp_dir().join(format!("shara2e7-stick-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).unwrap();
        let deck = DeckSession::new_blank(SlideAspect::Standard4x3).unwrap();
        let file = folder.join("عرض.pptx");
        stick::pretend(|| save_pptx_atomic(&deck, &file, None, false)).unwrap();
        let saved = fs::read(&file).unwrap();
        crate::open(&saved).unwrap();
        // One that is there stays, and nothing is left beside it.
        assert!(save_pptx_atomic(&deck, &file, None, false).is_err());
        // Not even one that came after the look at the name.
        let late = folder.join("late");
        fs::write(&late, b"late").unwrap();
        assert!(stick::pretend(|| publish(&late, &file)).is_err());
        fs::remove_file(&late).unwrap();
        assert_eq!(fs::read(&file).unwrap(), saved);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn a_new_file_is_saved_in_a_folder_with_a_long_path() {
        let root = std::env::temp_dir().join(format!("shara2e7-long-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let folder = (0..6).fold(root.clone(), |path, _| {
            path.join("long name ".repeat(5) + "x")
        });
        assert!(folder.as_os_str().len() > 300);
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("new.pptx");
        write_bytes_atomic(b"whole", &file, None, false).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"whole");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(&root).unwrap();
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
                effects: Default::default(),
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
                    effects: Default::default(),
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
            origin: Default::default(),
            runs: (0..count)
                .map(|_| crate::edit::TextRun {
                    hyperlink: None,
                    origin: Default::default(),
                    font: Default::default(),
                    text: "a".into(),
                    font_size: 12.0,
                    bold: false,
                    italic: false,
                    underline: false,
                    strike: false,
                    effects: Default::default(),
                    baseline: 0,
                    spacing: 0,
                    highlight: None,
                    proofing: Default::default(),
                    color: [0, 0, 0, 255],
                })
                .collect(),
            rtl: false,
            list: crate::edit::ListItem::bullet(18.),
            bullet_font: None,
            align: TextAlign::Left,
            space: Default::default(),
            tabs: Default::default(),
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

#[cfg(all(test, any(feature = "bundled-fonts", not(target_arch = "wasm32"))))]
mod odp_tests {
    use super::*;
    use crate::edit::{ShapeKind, SlideAspect};
    use std::io::Read;

    #[test]
    fn editing_a_list_keeps_the_neighbouring_odp_object() {
        #[cfg(not(feature = "bundled-fonts"))]
        common::register_test_font();
        let mut z = ZipWriter::new(Cursor::new(Vec::new()));
        for (key, xml) in [
            (
                "styles.xml",
                r#"<styles><style name="base" family="paragraph"><paragraph-properties writing-mode="rl-tb"/></style></styles>"#,
            ),
            (
                "content.xml",
                r#"<doc><automatic-styles><style name="p" family="paragraph" parent-style-name="base"/>
            <list-style name="num"><list-level-style-number level="1" num-suffix="."/></list-style></automatic-styles>
            <body><presentation><page><frame name="Title" x="10" y="20" width="300" height="100"><text-box>
            <list style-name="num"><list-item><p style-name="p">ABC</p></list-item></list>
            </text-box></frame><frame x="450" y="90" width="120" height="80"><object href="Object1"><p>ABC</p></object></frame>
            </page></presentation></body></doc>"#,
            ),
        ] {
            z.start_file(key, SimpleFileOptions::default()).unwrap();
            z.write_all(xml.as_bytes()).unwrap();
        }
        let input = z.finish().unwrap().into_inner();
        let (mut deck, flat) = DeckSession::import(&crate::open(&input).unwrap(), |s| {
            assert_eq!(s.page.width, 120.);
            Ok(tests::tiny_png())
        })
        .unwrap();
        assert!(!flat);
        let old = deck.slides().to_vec();
        let elements = &old[0].elements;
        assert_eq!(elements[1].bounds.x, 450.);
        assert!(matches!(elements[1].kind, ElementKind::Image { .. }));
        let ElementKind::Shape {
            shape: ShapeKind::TextBox,
            paragraphs,
            ..
        } = &elements[0].kind
        else {
            panic!()
        };
        assert!(
            paragraphs[0].rtl && matches!(paragraphs[0].list.mark(), crate::edit::Mark::Number(..))
        );
        let find = crate::find::Find {
            text: "ABC".into(),
            ..Default::default()
        };
        let hits = deck.find(&find);
        assert_eq!(hits.len(), 2);
        assert_eq!(deck.read_only_area(&hits[1]).unwrap().x, 450.);
        assert_eq!(deck.replace_all(&find, "جديد").unwrap(), 1);
        let data = write_odp_bytes(&deck, Some((&input, &old))).unwrap();
        let mut zip = ZipArchive::new(Cursor::new(data)).unwrap();
        let mut xml = String::new();
        zip.by_name("content.xml")
            .unwrap()
            .read_to_string(&mut xml)
            .unwrap();
        assert!(
            xml.contains("جديد") && xml.contains(r#"<object href="Object1"><p>ABC</p></object>"#)
        );
    }

    #[test]
    fn odp_round_trip_and_preservation() {
        #[cfg(not(feature = "bundled-fonts"))]
        common::register_test_font();
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        deck.add_element(
            0,
            crate::Box2::new(20., 30., 400., 100.),
            ElementKind::Shape {
                shape: ShapeKind::Rect,
                fill: Some([20, 40, 80, 255]),
                stroke: None,
                paragraphs: vec![TextParagraph::plain("مرحبا & أهلا", 32., true)],
            },
        )
        .unwrap();
        use crate::edit::{ImageFormat, TableCell, TableRow};
        deck.add_element(
            0,
            crate::Box2::new(40., 180., 400., 50.),
            ElementKind::Table {
                rtl: true,
                col_widths: vec![200., 200.],
                style: Default::default(),
                rows: vec![TableRow {
                    origin: Default::default(),
                    height: 50.,
                    cells: vec![
                        TableCell::text("القيمة", true),
                        TableCell::text("10", false),
                    ],
                }],
            },
        )
        .unwrap();
        deck.add_element(
            0,
            crate::Box2::new(520., 320., 80., 80.),
            ElementKind::Image {
                format: ImageFormat::Png,
                bytes: tests::tiny_png().into(),
                alt: "sample".into(),
                crop: Default::default(),
                effects: Default::default(),
                lock_ratio: true,
            },
        )
        .unwrap();
        deck.set_slide_notes(0, "one & two".into()).unwrap();
        let bytes = write_odp_bytes(&deck, None).unwrap();
        let mut z = ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut first = z.by_index(0).unwrap();
        assert_eq!(first.name().unwrap().as_ref(), "mimetype");
        assert_eq!(first.compression(), CompressionMethod::Stored);
        let mut mime = String::new();
        first.read_to_string(&mut mime).unwrap();
        assert_eq!(mime, "application/vnd.oasis.opendocument.presentation");
        drop(first);
        for part in [
            "content.xml",
            "styles.xml",
            "meta.xml",
            "META-INF/manifest.xml",
        ] {
            let mut xml = String::new();
            z.by_name(part).unwrap().read_to_string(&mut xml).unwrap();
            roxmltree::Document::parse(&xml).unwrap();
            if part == "content.xml" {
                assert!(xml.contains("مرحبا &amp; أهلا") && xml.contains("القيمة"));
                assert!(xml.contains("<draw:image") && xml.contains("<table:table "));
                assert!(xml.matches("style:writing-mode=\"rl-tb\"").count() >= 2);
            }
        }
        let slide = crate::open(&bytes).unwrap().slide(0).unwrap();
        assert_eq!(slide.notes, "one & two");
        assert!(!slide.truncated && !slide.page.items.is_empty());
        let (mut imported, flat) = DeckSession::import(&crate::open(&bytes).unwrap(), |_| {
            panic!("unexpected raster")
        })
        .unwrap();
        assert!(!flat);
        let elements = &imported.slides()[0].elements;
        assert_eq!(elements.len(), 3);
        let ElementKind::Shape { paragraphs, .. } = &elements[0].kind else {
            panic!()
        };
        let id = elements[0].id;
        let mut edited = paragraphs.clone();
        assert!(edited[0].rtl);
        edited[0].runs[0].text = "تعديل".into();
        edited[0].list.set(crate::edit::Mark::Sign('•'), 32.);
        imported.set_shape_paragraphs(0, id, edited).unwrap();
        imported.set_slide_background(0, [10, 20, 30, 255]).unwrap();
        for data in [
            write_pptx_bytes(&imported).unwrap(),
            write_odp_bytes(&imported, None).unwrap(),
        ] {
            let (again, flat) = DeckSession::import(&crate::open(&data).unwrap(), |_| {
                panic!("unexpected raster")
            })
            .unwrap();
            assert!(!flat);
            let page = &again.slides()[0];
            assert_eq!(page.notes, "one & two");
            assert_eq!(page.background, [10, 20, 30, 255]);
            let ElementKind::Shape {
                paragraphs,
                shape: ShapeKind::Rect,
                ..
            } = &page.elements[0].kind
            else {
                panic!()
            };
            assert_eq!(paragraphs[0].plain_text(), "تعديل");
            assert!(paragraphs[0].rtl && paragraphs[0].list.shows());
            let ElementKind::Table {
                rows, rtl: true, ..
            } = &page.elements[1].kind
            else {
                panic!()
            };
            assert_eq!(rows[0].cells[0].paragraphs[0].plain_text(), "القيمة");
            assert!(matches!(&page.elements[2].kind,ElementKind::Image{alt,..} if alt=="sample"));
        }
        let mut z = ZipWriter::new_append(Cursor::new(bytes)).unwrap();
        z.start_file("custom/opaque", SimpleFileOptions::default())
            .unwrap();
        z.write_all(b"opaque").unwrap();
        let input = z.finish().unwrap().into_inner();
        let old = deck.slides().to_vec();
        deck.set_slide_notes(0, "changed".into()).unwrap();
        let saved = write_odp_bytes(&deck, Some((&input, &old))).unwrap();
        assert_eq!(
            crate::open(&saved).unwrap().slide(0).unwrap().notes,
            "changed"
        );
        let mut z = ZipArchive::new(Cursor::new(saved)).unwrap();
        let mut data = Vec::new();
        z.by_name("custom/opaque")
            .unwrap()
            .read_to_end(&mut data)
            .unwrap();
        assert_eq!(data, b"opaque");
    }
}
