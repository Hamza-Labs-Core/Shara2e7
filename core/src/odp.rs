// SPDX-License-Identifier: MPL-2.0
use super::*;
mod annotations;
mod editable;
mod fields;
mod index;
pub(crate) use editable::page_objects;
pub(crate) use index::pages;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Object {
    Master,
    Page(usize),
    /// On the page too, but the editor has only a picture that it drew of it.
    Rasterized(usize),
}
use crate::edit::{Background, PictureMode};
use anyhow::bail;
use base64::Engine as _;
use nosos_text::Font;
use paint::{hex, picture, shape};
use std::fmt::Write as _;

pub(crate) const MIME_ODP: &str = "application/vnd.oasis.opendocument.presentation";
pub(crate) const MIME_OTP: &str = "application/vnd.oasis.opendocument.presentation-template";
const FODP_NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:chart="urn:oasis:names:tc:opendocument:xmlns:chart:1.0" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:meta="urn:oasis:names:tc:opendocument:xmlns:meta:1.0""#;

/// All slides are in one XML part, and in a flat file everything is. These are the limits
/// of such a part. Each slide keeps to those of any other one.
pub(crate) const MAX_PAGES_BYTES: usize = 16 * MIB;
const MAX_PAGES_NODES: u32 = 500_000;
const MAX_PAGES_ATTRIBUTES: usize = 1_000_000;

/// The XML of a flat file, or of all slides.
pub(crate) fn parse_large(text: &str) -> Result<Xml<'_>> {
    ensure!(text.len() <= MAX_PAGES_BYTES, "XML size");
    // The parser reserves room for an attribute per sign before it reads the first one.
    let signs = text.bytes().filter(|byte| *byte == b'=').count();
    ensure!(signs <= MAX_PAGES_ATTRIBUTES, "attribute count");
    let doc = Xml::parse_with_options(
        text,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_PAGES_NODES,
            ..Default::default()
        },
    )?;
    crate::check_nodes(&doc)?;
    Ok(doc)
}

/// The part with all slides. What is around them is read again with each slide, so it has
/// the limits of a slide too. The automatic styles don't: a slide comes with its own only.
fn pages_xml<'a>(parts: &'a Parts, budget: &mut Budget) -> Result<Xml<'a>> {
    let bytes = parts
        .get("content.xml")
        .map_or(&b"<empty/>"[..], |bytes| bytes);
    budget.spend(bytes.len())?;
    let doc = parse_large(std::str::from_utf8(bytes)?)?;
    let size = |n: N| (n.range().len(), n.descendants().count());
    let fits = |(bytes, nodes): (usize, usize)| {
        bytes <= crate::MAX_XML_BYTES && nodes <= crate::MAX_XML_NODES
    };
    let mut around = size(doc.root());
    let mut without = |(bytes, nodes): (usize, usize)| {
        around.0 = around.0.saturating_sub(bytes);
        around.1 = around.1.saturating_sub(nodes);
    };
    for page in index::pages(&doc) {
        ensure!(fits(size(page)), "slide size");
        without(size(page));
    }
    for styles in doc.root_element().children() {
        if styles.tag() == "automatic-styles" {
            without(size(styles));
        }
    }
    ensure!(fits(around), "XML size");
    Ok(doc)
}

/// The number in the painting order that an object asks for.
fn z_index(n: N) -> Option<usize> {
    let object = if n.tag() == "a" {
        n.children().find(Node::is_element).unwrap_or(n)
    } else {
        n
    };
    object.a("z-index").parse().ok()
}

/// Whether this child of a page is drawn, so not a comment, a note, or a part of how the
/// page is made or animated.
pub(crate) fn is_drawing(n: N<'_>) -> bool {
    !matches!(
        n.tag(),
        "notes" | "annotation" | "title" | "desc" | "layer-set" | "forms" | "animations"
    ) && !n
        .tag_name()
        .namespace()
        .is_some_and(|uri| uri.contains("animation"))
}

/// The elements in a page, a master or a group from the back to the front, each with its
/// place in the XML. That is their order in the file, except for those with a number:
/// they have so many objects behind them, and the others fill the gaps.
pub(crate) fn painted(layer: N<'_>) -> Vec<(usize, N<'_>)> {
    let mut numbered = vec![];
    let mut others = vec![];
    for (i, n) in layer.children().filter(Node::is_element).enumerate() {
        match z_index(n).filter(|_| is_drawing(n)) {
            Some(z) => numbered.push((z, i, n)),
            None => others.push((i, n)),
        }
    }
    if numbered.is_empty() {
        return others;
    }
    numbered.sort_by_key(|(z, ..)| *z);
    let mut others = others.into_iter();
    let mut out = vec![];
    let mut objects = 0;
    for (z, i, n) in numbered {
        while objects < z
            && let Some((i, n)) = others.next()
        {
            objects += usize::from(is_drawing(n));
            out.push((i, n));
        }
        objects += 1;
        out.push((i, n));
    }
    out.extend(others);
    out
}

/// The same without the places.
fn in_order(layer: N<'_>) -> std::vec::IntoIter<N<'_>> {
    let nodes: Vec<_> = painted(layer).into_iter().map(|(_, n)| n).collect();
    nodes.into_iter()
}

pub(super) struct OdpSource {
    pub(crate) parts: Parts,
    pub(super) slide_count: usize,
    page_names: HashMap<String, usize>,
    index: index::Index,
}

impl OdpSource {
    pub(super) fn build_slide(&self, index: usize, cache: &mut DeckCache) -> Slide {
        let mut s = Slide::new(1280., 720., false).unwrap();
        if index >= self.slide_count {
            s.truncated = true;
            return s;
        }
        let mut budget = Budget::for_slide(&mut cache.pictures);
        let result = (|| -> Result<()> {
            let page_xml = self.index.page(&self.parts, index)?;
            let doc = parse_xml(page_xml.as_bytes(), &mut budget)?;
            let styles = xml(&self.parts, "styles.xml", &mut budget)?;
            let mut lookup = build_styles(&doc, &styles);
            let page = index::pages(&doc).next().context("missing ODP slide")?;
            lookup.3 = fields::Fields::of(&lookup, page, index);

            let master = lookup
                .lookup(styles.root(), "master-page", page.a("master-page-name"))
                .or_else(|| lookup.lookup(page, "master-page", page.a("master-page-name")))
                .unwrap_or(doc.root());
            let layout = lookup
                .lookup(master, "page-layout", master.a("page-layout-name"))
                .unwrap_or(doc.root());
            let w = dim(lookup.get(layout, "page-width"));
            let h = dim(lookup.get(layout, "page-height"));
            s = Slide::new(
                if w > 0. { w } else { 1280. },
                if h > 0. { h } else { 720. },
                lookup.get(page, "visibility") == "hidden",
            )?;
            s.page.name = page.a("name").into();
            s.annotations = annotations::read(page, &mut budget)?;
            if page.child("notes").is_element() {
                s.notes = page
                    .child("notes")
                    .descendants()
                    .filter(|p| p.tag() == "p")
                    .map(content)
                    .collect::<Vec<_>>()
                    .join("\n");
            }
            let background = lookup.background_of(page, master);
            let b = s.canvas();
            if let Some(fill) = lookup
                .background(background, &self.parts, None)
                .and_then(|bg| page_fill(bg, b, &mut budget))
                && shape(
                    &mut s.page.items,
                    b,
                    "rect",
                    Some(fill),
                    None,
                    None,
                    &mut budget,
                    &mut s.truncated,
                )
                .is_err()
            {
                s.truncated = true;
            }
            let mut ext_discard = vec![];
            for layer in [master, page].into_iter().filter(Node::is_element) {
                if layer == master && lookup.hides_master(page) {
                    continue;
                }
                if layer == master {
                    let key = format!(
                        "{}:{}:{}",
                        std::ptr::eq(master.document(), doc.root().document()),
                        master.a("name"),
                        lookup.3.key(master)
                    );
                    let cached = if let Some(hit) = cache.odp_masters.get(&key) {
                        hit
                    } else {
                        let prev_dropped = std::mem::replace(&mut budget.dropped_picture, false);
                        let mut art = Slide::new(s.page.width, s.page.height, false)?;
                        if budget.spend(layer.range().len()).is_err()
                            || lookup
                                .draw(
                                    layer,
                                    in_order(layer),
                                    &mut art,
                                    &self.parts,
                                    &mut ext_discard,
                                    &mut budget,
                                    0,
                                    Transform::identity(),
                                )
                                .is_err()
                        {
                            art.truncated = true;
                        }
                        budget.finalize(&mut art);
                        budget.dropped_picture = prev_dropped;
                        let arc = Arc::new(art);
                        cache.odp_masters.insert(key, arc.clone());
                        arc
                    };
                    s.append_layer(&cached);
                    continue;
                }
                if budget.spend(layer.range().len()).is_err()
                    || lookup
                        .draw(
                            layer,
                            in_order(layer),
                            &mut s,
                            &self.parts,
                            &mut ext_discard,
                            &mut budget,
                            0,
                            Transform::identity(),
                        )
                        .is_err()
                {
                    s.truncated = true;
                }
            }
            s.page.links.retain(|(bounds, url)| {
                if let Some(name) = url.strip_prefix('#') {
                    if let Some(&target_idx) = self.page_names.get(name) {
                        s.jumps.push((*bounds, target_idx));
                    }
                    false
                } else {
                    true
                }
            });
            Ok(())
        })();
        if result.is_err() {
            s.truncated = true;
        }
        // Only the pages of editable presentations are searched.
        s.lines.clear();
        budget.finalize(&mut s);
        s
    }
}

fn build_styles<'a>(doc: &'a Xml<'a>, styles: &'a Xml<'a>) -> Styles<'a> {
    let mut lookup = Styles(HashMap::new(), doc.root(), None, Default::default());
    for (local, d) in [(false, styles), (true, doc)] {
        for n in d.descendants().filter(|n| {
            matches!(
                n.tag(),
                "gradient"
                    | "opacity"
                    | "hatch"
                    | "fill-image"
                    | "style"
                    | "master-page"
                    | "page-layout"
                    | "presentation-page-layout"
                    | "list-style"
            )
        }) {
            let family = if n.tag() == "style" {
                n.a("family")
            } else {
                n.tag()
            };
            lookup.0.insert((local, family, n.a("name")), n);
        }
    }
    lookup
}

fn scan_external_links(root: N, parts: &Parts, external: &mut Vec<String>) {
    for n in root.descendants().filter(Node::is_element) {
        if n.ancestors()
            .any(|p| p.tag() == "notes" || p.yes("placeholder"))
        {
            continue;
        }
        match n.tag() {
            "a" => {
                let url = n.a("href");
                if !url.trim().is_empty() && !url.starts_with('#') {
                    external.push(url.into());
                }
            }
            "image" | "plugin" | "object" | "applet" => {
                let href = n.a("href");
                if !href.is_empty()
                    && resolve("content.xml", href)
                        .filter(|k| parts.contains_key(k))
                        .is_none()
                {
                    external.push(href.into());
                }
            }
            _ => {}
        }
    }
}

pub fn open_deck(parts: Parts) -> Result<Deck> {
    let mut format = DeckFormat::Odp;
    if let Some(raw_mime) = parts.get("mimetype") {
        let mime = std::str::from_utf8(raw_mime).unwrap_or("").trim();
        match mime {
            MIME_ODP | "" => format = DeckFormat::Odp,
            MIME_OTP => format = DeckFormat::Otp,
            _ => bail!("unsupported OpenDocument media type"),
        }
    } else if let Some(manifest_bytes) = parts.get("META-INF/manifest.xml")
        && let Ok(manifest_str) = std::str::from_utf8(manifest_bytes)
        && let Ok(manifest_doc) = Xml::parse_with_options(
            manifest_str,
            roxmltree::ParsingOptions {
                allow_dtd: false,
                nodes_limit: 100_000,
                ..Default::default()
            },
        )
    {
        for entry in manifest_doc
            .root_element()
            .children()
            .filter(|n| n.tag() == "file-entry")
        {
            if entry.a("full-path") == "/" {
                match entry.a("media-type").trim() {
                    MIME_OTP => format = DeckFormat::Otp,
                    MIME_ODP | "" => {}
                    _ => bail!("unsupported OpenDocument media type"),
                }
            }
        }
    }

    let mut dummy_pics = paint::Pictures::default();
    let mut budget = Budget::for_open(&mut dummy_pics);
    let doc = pages_xml(&parts, &mut budget)?;
    let styles = xml(&parts, "styles.xml", &mut budget)?;
    let lookup = build_styles(&doc, &styles);

    let mut hidden = vec![];
    let mut page_names = HashMap::new();
    let mut external = vec![];
    let mut scanned_masters = HashSet::new();

    for (idx, page) in index::pages(&doc).enumerate() {
        ensure!(hidden.len() < crate::edit::MAX_EDIT_SLIDES, "slide limit");
        let master = lookup
            .lookup(styles.root(), "master-page", page.a("master-page-name"))
            .or_else(|| lookup.lookup(page, "master-page", page.a("master-page-name")))
            .unwrap_or(doc.root());
        let layout = lookup
            .lookup(master, "page-layout", master.a("page-layout-name"))
            .unwrap_or(doc.root());
        let w = dim(lookup.get(layout, "page-width"));
        let h = dim(lookup.get(layout, "page-height"));
        let _ = Slide::new(
            if w > 0. { w } else { 1280. },
            if h > 0. { h } else { 720. },
            false,
        )?;
        hidden.push(lookup.get(page, "visibility") == "hidden");
        let name = page.a("name");
        if !name.is_empty() {
            page_names.entry(name.to_owned()).or_insert(idx);
        }
        if master.is_element()
            && !lookup.hides_master(page)
            && scanned_masters.insert((
                std::ptr::eq(master.document(), doc.root().document()),
                master.id(),
            ))
        {
            scan_external_links(master, &parts, &mut external);
        }
        scan_external_links(page, &parts, &mut external);
    }

    let slide_count = hidden.len();
    let index = index::Index::new(&doc);
    drop(doc);
    drop(styles);
    Ok(Deck::from_source(
        external,
        hidden,
        false,
        HashSet::new(),
        DeckSource::Odp(OdpSource {
            parts,
            slide_count,
            page_names,
            index,
        }),
        Some(format),
    ))
}

pub(crate) fn looks_like_fodp(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.contains(&0) {
        return false;
    }
    let mut end = bytes.len().min(4096);
    while end > 0 && std::str::from_utf8(&bytes[..end]).is_err() {
        end -= 1;
    }
    let Ok(head) = std::str::from_utf8(&bytes[..end]) else {
        return false;
    };
    let trimmed = head.strip_prefix('\u{feff}').unwrap_or(head).trim_start();
    trimmed.starts_with("<office:document")
        || ((trimmed.starts_with("<?xml")
            || trimmed.starts_with("<!DOCTYPE")
            || trimmed.starts_with("<!doctype")
            || trimmed.starts_with("<!--"))
            && trimmed.contains("office:document"))
}

pub(crate) fn unpack_any(bytes: &[u8]) -> Result<Parts> {
    if looks_like_fodp(bytes) {
        unpack_fodp(bytes)
    } else {
        crate::unpack(bytes, None, &crate::USUAL)
    }
}

pub(crate) fn decode_bounded_binary_data(bin: N<'_>, max_decoded_bytes: usize) -> Result<Vec<u8>> {
    // Upper bound on base64 symbols (including up to 2 '=' padding bytes) that
    // can decode to at most `max_decoded_bytes` raw bytes.
    let max_b64_bytes = (max_decoded_bytes / 3).saturating_add(1).saturating_mul(4);
    let mut b64 = Vec::new();
    for chunk in bin
        .descendants()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
    {
        for byte in chunk.bytes().filter(|b| !b.is_ascii_whitespace()) {
            ensure!(b64.len() < max_b64_bytes, "part limit");
            b64.push(byte);
        }
    }
    let pad = b64.iter().rev().take(2).take_while(|&&b| b == b'=').count();
    let non_pad = b64.len().saturating_sub(pad);
    let rem_bytes = match non_pad % 4 {
        0 => 0,
        2 => 1,
        3 => 2,
        _ => bail!("invalid base64 office:binary-data"),
    };
    let exact_decoded_len = (non_pad / 4).saturating_mul(3).saturating_add(rem_bytes);
    ensure!(exact_decoded_len <= max_decoded_bytes, "part limit");
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(&b64)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&b64))
        .context("invalid base64 office:binary-data")?;
    ensure!(decoded.len() <= max_decoded_bytes, "part limit");
    Ok(decoded)
}

pub(crate) fn unpack_fodp(bytes: &[u8]) -> Result<Parts> {
    ensure!(bytes.len() <= MAX_PAGES_BYTES, "XML size");
    let raw = std::str::from_utf8(bytes)?;
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let doc = parse_large(text)?;
    let root = doc.root_element();
    ensure!(root.tag() == "document", "expected office:document root");
    let mime = root.a("mimetype").trim();
    ensure!(
        matches!(mime, MIME_ODP | MIME_OTP),
        "unsupported OpenDocument media type"
    );

    let mut patch = crate::keep::Patch::new(text);
    let mut parts = Parts::new();
    let mut remaining = crate::edit::MAX_DECK_PICTURE_BYTES.min(crate::USUAL.total);
    let part_cap = crate::edit::MAX_IMAGE_BYTES.min(crate::USUAL.part);
    let mut manifest_entries = String::new();
    let mut bin_idx = 0usize;

    for n in root.descendants().filter(|n| {
        matches!(
            n.tag(),
            "image" | "fill-image" | "design-source" | "design-theme"
        )
    }) {
        let Some(bin) = n.children().find(|c| c.tag() == "binary-data") else {
            continue;
        };
        ensure!(bin_idx < crate::USUAL.entries, "too many entries");
        let limit = remaining.min(part_cap);
        let decoded = decode_bounded_binary_data(bin, limit)?;
        remaining -= decoded.len();

        let (ext, media_type) = match crate::edit::ImageFormat::of(&decoded) {
            Some(fmt) => (fmt.extension(), fmt.media_type()),
            None => ("bin", "application/octet-stream"),
        };
        let path = format!("Pictures/fodp_{bin_idx}.{ext}");
        bin_idx += 1;
        parts.insert(path.clone(), decoded.into());
        let _ = write!(
            manifest_entries,
            r#"<manifest:file-entry manifest:full-path="{path}" manifest:media-type="{media_type}"/>"#
        );

        patch.remove(bin);
        if let Some(old_href) = n.attributes().find(|a| a.name() == "href") {
            patch.replace(old_href.range_value(), crate::keep::escape_attr(&path));
        } else {
            let start = n.range().start + 1;
            let name_end = start
                + text[start..]
                    .find([' ', '\t', '\r', '\n', '/', '>'])
                    .unwrap_or(0);
            patch.replace(
                name_end..name_end,
                format!(
                    r#" xlink:href="{}" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad""#,
                    crate::keep::escape_attr(&path)
                ),
            );
        }
    }

    let patched = patch.finish(0..text.len());
    let doc = parse_large(&patched)?;
    let root = doc.root_element();

    let mut extra_ns = String::new();
    for ns in root.namespaces() {
        if let Some(name) = ns.name()
            && !FODP_NS.contains(&format!("xmlns:{name}="))
        {
            let _ = write!(
                extra_ns,
                r#" xmlns:{name}="{}""#,
                crate::keep::escape_attr(ns.uri())
            );
        }
    }
    let mut extra_attrs = String::new();
    for a in root.attributes() {
        if matches!(a.name(), "mimetype" | "version") {
            continue;
        }
        let prefix = a.namespace().and_then(|uri| {
            root.namespaces()
                .find(|ns| ns.uri() == uri)
                .and_then(|ns| ns.name())
        });
        match prefix {
            Some(p) => {
                let _ = write!(
                    extra_attrs,
                    r#" {p}:{}="{}""#,
                    a.name(),
                    crate::keep::escape_attr(a.value())
                );
            }
            None => {
                let _ = write!(
                    extra_attrs,
                    r#" {}="{}""#,
                    a.name(),
                    crate::keep::escape_attr(a.value())
                );
            }
        }
    }

    // The styles that the masters use are in the other part.
    let named: HashSet<&str> = root
        .children()
        .filter(|n| n.tag() == "master-styles")
        .flat_map(|n| n.descendants())
        .flat_map(|n| n.attributes())
        .flat_map(|a| a.value().split_whitespace())
        .collect();

    let mut fonts_xml = String::new();
    let mut styles_xml = String::new();
    let mut styles_auto = String::new();
    let mut content_auto = String::new();
    let mut master_styles_xml = String::new();
    let mut body_xml = String::new();
    let mut meta_xml = String::new();

    for child in root.children().filter(Node::is_element) {
        match child.tag() {
            "font-face-decls" => fonts_xml.push_str(&patched[child.range()]),
            "styles" => styles_xml.push_str(&patched[child.range()]),
            "automatic-styles" => {
                for style_node in child.children().filter(Node::is_element) {
                    let sname = style_node.a("name");
                    let piece = &patched[style_node.range()];
                    if style_node.tag() == "page-layout" || named.contains(sname) {
                        styles_auto.push_str(piece);
                    } else {
                        content_auto.push_str(piece);
                    }
                }
            }
            "master-styles" => master_styles_xml.push_str(&patched[child.range()]),
            "body" => body_xml.push_str(&patched[child.range()]),
            "meta" => meta_xml.push_str(&patched[child.range()]),
            _ => {}
        }
    }

    ensure!(!body_xml.is_empty(), "missing office:body in Flat ODF");
    if styles_xml.is_empty() {
        styles_xml.push_str("<office:styles/>");
    }
    if master_styles_xml.is_empty() {
        master_styles_xml.push_str("<office:master-styles/>");
    }
    if meta_xml.is_empty() {
        meta_xml.push_str("<office:meta/>");
    }

    let content_doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-content {FODP_NS}{extra_ns}{extra_attrs} office:version="1.3">{fonts_xml}<office:automatic-styles>{content_auto}</office:automatic-styles>{body_xml}</office:document-content>"#
    );
    let styles_doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-styles {FODP_NS}{extra_ns} office:version="1.3">{fonts_xml}{styles_xml}<office:automatic-styles>{styles_auto}</office:automatic-styles>{master_styles_xml}</office:document-styles>"#
    );
    let meta_doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document-meta {FODP_NS} office:version="1.3">{meta_xml}</office:document-meta>"#
    );
    let manifest_doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3"><manifest:file-entry manifest:full-path="/" manifest:version="1.3" manifest:media-type="{mime}"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/><manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/><manifest:file-entry manifest:full-path="meta.xml" manifest:media-type="text/xml"/>{manifest_entries}</manifest:manifest>"#
    );

    ensure!(
        content_doc.len() <= MAX_PAGES_BYTES && styles_doc.len() <= crate::MAX_XML_BYTES,
        "XML size"
    );
    parts.insert("mimetype".into(), mime.as_bytes().into());
    parts.insert("content.xml".into(), content_doc.into_bytes().into());
    parts.insert("styles.xml".into(), styles_doc.into_bytes().into());
    parts.insert("meta.xml".into(), meta_doc.into_bytes().into());
    parts.insert(
        "META-INF/manifest.xml".into(),
        manifest_doc.into_bytes().into(),
    );
    Ok(parts)
}

pub(crate) fn open_fodp(bytes: &[u8]) -> Result<Deck> {
    let parts = unpack_fodp(bytes)?;
    let mut deck = open_deck(parts)?;
    ensure!(!deck.is_empty(), "empty presentation");
    deck.external.sort();
    deck.external.dedup();
    deck.set_source_format(DeckFormat::Fodp);
    crate::diagnostics::Event::OpenFormat {
        format: crate::diagnostics::Format::Fodp,
        slides: deck.len(),
    }
    .record();
    Ok(deck)
}

pub(crate) fn dim(s: &str) -> f32 {
    for (unit, m) in [
        ("cm", 96. / 2.54),
        ("mm", 96. / 25.4),
        ("in", 96.),
        ("pt", 96. / 72.),
        ("px", 1.),
    ] {
        if let Some(v) = s.strip_suffix(unit) {
            return number(v, 0.) * m;
        }
    }
    number(s, 0.)
}
// ODF style names are only unique within a part and family. The third field has the slides
// by their names, for links, and the last what the slide being read says on its master.
struct Styles<'a>(
    HashMap<(bool, &'a str, &'a str), N<'a>>,
    N<'a>,
    Option<&'a HashMap<String, usize>>,
    fields::Fields,
);
fn page_fill(bg: Background, b: Box2, budget: &mut Budget) -> Option<Fill> {
    Some(match bg {
        Background::Solid(c) => Fill::Solid(c),
        Background::Pattern {
            preset,
            foreground,
            background,
        } => paint::tile(crate::edit::PATTERNS[preset], foreground, background),
        Background::Linear { angle, stops } => {
            let (dy, dx) = (angle as f32 / 60000.).to_radians().sin_cos();
            let radius = (dx.abs() * b.w + dy.abs() * b.h) / 2.;
            let (x, y) = b.center();
            Fill::Linear {
                start: (x - dx * radius, y - dy * radius),
                end: (x + dx * radius, y + dy * radius),
                stops: stops
                    .into_iter()
                    .map(|(pos, c)| (pos as f32 / 100000., c))
                    .collect(),
            }
        }
        Background::Radial { radial, stops } => {
            let stops = stops
                .into_iter()
                .map(|(pos, c)| (pos as f32 / 100000., c))
                .collect();
            let focus = radial.focus.place();
            match radial.rings {
                crate::edit::Rings::Circle => paint::radial(b, focus, stops),
                _ => paint::rings(b, false, focus, stops),
            }
        }
        Background::Picture {
            bytes,
            mode,
            opacity,
            ..
        } => {
            let key = format!("odp-background:{:p}", bytes.as_ptr());
            return picture(
                &key,
                &bytes,
                [0.; 4],
                [0.; 4],
                f32::from(opacity) / 255.,
                mode == PictureMode::Tile,
                budget,
            )
            .inspect_err(|_| budget.dropped_picture = true)
            .ok();
        }
    })
}

/// The colours of a gradient from its start to its end. Newer files name all of them, and
/// the other two are for older programs.
fn gradient_stops(g: N) -> Option<Vec<(u32, [u8; 4])>> {
    let mut stops: Vec<_> = g
        .children()
        .filter(|n| n.tag() == "gradient-stop")
        .take(64)
        .filter_map(|n| Some((stop_place(n), hex(n.a("color-value"))?)))
        .collect();
    stops.sort_by_key(|stop| stop.0);
    if stops.len() < 2 {
        stops = vec![
            (0, hex(g.a("start-color"))?),
            (100000, hex(g.a("end-color"))?),
        ];
    }
    Some(stops)
}
fn stop_place(n: N) -> u32 {
    (n.num("offset", 0.).clamp(0., 1.) * 100000.).round() as u32
}
/// Give the colours the opacity that a gradient of its own has at their places.
fn veiled(stops: &mut [(u32, [u8; 4])], veil: N) {
    let whole = |key| number(veil.a(key).trim_end_matches('%'), 100.) / 100.;
    let mut marks: Vec<(u32, f32)> = veil
        .children()
        .filter(|n| n.tag() == "opacity-stop")
        .take(64)
        .map(|n| (stop_place(n), n.num("stop-opacity", 1.)))
        .collect();
    marks.sort_by_key(|mark| mark.0);
    if marks.len() < 2 {
        marks = vec![(0, whole("start")), (100000, whole("end"))];
    }
    // Two at one place are a sharp edge: the first is before it and the second after it.
    let mut last = None;
    let mut turn = 0;
    for (at, color) in stops {
        turn = if last == Some(*at) { turn + 1 } else { 0 };
        last = Some(*at);
        let after = marks.partition_point(|mark| mark.0 < *at);
        let here = marks.partition_point(|mark| mark.0 <= *at) - after;
        if here > 0 {
            let shown = marks[after + turn.min(here - 1)].1;
            color[3] = (shown.clamp(0., 1.) * 255.).round() as u8;
            continue;
        }
        let to = marks[after.min(marks.len() - 1)];
        let from = marks[after.saturating_sub(1)];
        let part = if to.0 > from.0 {
            ((*at).max(from.0) - from.0) as f32 / (to.0 - from.0) as f32
        } else {
            1.
        };
        let shown = from.1 + (to.1 - from.1) * part.clamp(0., 1.);
        color[3] = (shown.clamp(0., 1.) * 255.).round() as u8;
    }
}

impl<'a> Styles<'a> {
    fn background(
        &self,
        n: N<'a>,
        parts: &Parts,
        media: Option<&mut ppt::Media>,
    ) -> Option<Background> {
        let get = |k| self.get(n, k);
        let opacity = get("opacity")
            .trim_end_matches('%')
            .parse::<f32>()
            .map_or(255, |v| (v * 255. / 100.).round() as u8);
        match get("fill") {
            "none" => None,
            "gradient" => {
                let g = self.lookup(n, "gradient", get("fill-gradient-name"))?;
                let mut stops = gradient_stops(g)?;
                match self.lookup(n, "opacity", get("opacity-name")) {
                    Some(veil) => veiled(&mut stops, veil),
                    None => stops.iter_mut().for_each(|stop| stop.1[3] = opacity),
                }
                if matches!(
                    g.a("style"),
                    "radial" | "ellipsoid" | "square" | "rectangular"
                ) {
                    // There the first colour is at the edge.
                    stops.reverse();
                    stops.iter_mut().for_each(|stop| stop.0 = 100000 - stop.0);
                    let place = |key| {
                        let word = g.a(key).trim_end_matches('%');
                        number(word, 50.) / 100.
                    };
                    return Some(Background::Radial {
                        radial: crate::edit::Radial {
                            focus: crate::edit::Focus::near(place("cx"), place("cy")),
                            rings: match g.a("style") {
                                "square" | "rectangular" => crate::edit::Rings::Rect,
                                _ => crate::edit::Rings::Circle,
                            },
                        },
                        stops,
                    });
                }
                let angle = ((90. - g.num("angle", 0.) / 10.).rem_euclid(360.) * 60000.).round()
                    as u32
                    % 21600000;
                Some(Background::Linear { angle, stops })
            }
            "hatch" => {
                let h = self.lookup(n, "hatch", get("fill-hatch-name"))?;
                let rotation = h.num("rotation", 0.) as i32;
                let preset = match (h.a("style"), rotation.rem_euclid(1800)) {
                    ("double", 450 | 1350) => 5,
                    ("double", _) => 2,
                    (_, 900) => 1,
                    (_, 450) => 4,
                    (_, 1350) => 3,
                    _ => 0,
                };
                Some(Background::Pattern {
                    preset,
                    foreground: hex(h.a("color"))?,
                    background: hex(get("fill-color")).unwrap_or([255; 4]),
                })
            }
            "bitmap" => {
                let image = self.lookup(n, "fill-image", get("fill-image-name"))?;
                let path = image.a("href").trim_start_matches("./");
                let (format, bytes) = if let Some(media) = media {
                    media.picture(parts, path)?
                } else {
                    let bytes = parts.get(path)?;
                    (crate::edit::ImageFormat::of(bytes)?, bytes.clone())
                };
                let mode = if get("repeat") == "stretch" {
                    PictureMode::Stretch
                } else {
                    PictureMode::Tile
                };
                Some(Background::Picture {
                    format,
                    bytes,
                    mode,
                    opacity,
                })
            }
            _ => {
                let mut c = hex(get("fill-color"))?;
                c[3] = opacity;
                Some(Background::Solid(c))
            }
        }
    }

    fn lookup(&self, n: N, family: &str, name: &str) -> Option<N<'a>> {
        if name.is_empty() {
            return None;
        }
        let local = std::ptr::eq(n.document(), self.1.document());
        for part in [local, false] {
            for key in [family, ""] {
                if let Some(node) = self.0.get(&(part, key, name)) {
                    return Some(*node);
                }
            }
        }
        None
    }
    fn get(&self, n: N<'a>, key: &str) -> &'a str {
        self.property(n, key, 0)
    }
    /// Whether a page does not show what is on its master.
    fn hides_master(&self, page: N<'a>) -> bool {
        matches!(self.get(page, "background-objects-visible"), "false" | "0")
    }
    /// The one that says how the page is filled: itself or its master.
    fn background_of(&self, page: N<'a>, master: N<'a>) -> N<'a> {
        let own = ["fill", "fill-color"]
            .iter()
            .any(|key| !self.get(page, key).is_empty());
        if own || matches!(self.get(page, "background-visible"), "false" | "0") {
            page
        } else {
            master
        }
    }
    fn property(&self, n: N<'a>, key: &str, depth: usize) -> &'a str {
        if depth >= 10 {
            return "";
        }
        if !n.a(key).is_empty() {
            return n.a(key);
        }
        if matches!(n.tag(), "style" | "page-layout") {
            for c in n.children().filter(Node::is_element).take(32) {
                if !c.a(key).is_empty() {
                    return c.a(key);
                }
            }
            return self
                .lookup(n, n.a("family"), n.a("parent-style-name"))
                .map_or("", |p| self.property(p, key, depth + 1));
        }
        for a in n.attributes().filter(|a| a.name() == "style-name") {
            let family = match n.tag() {
                "page" | "master-page" => "drawing-page",
                "p" => "paragraph",
                "span" => "text",
                "table" | "table-row" | "table-column" | "table-cell" => n.tag(),
                _ if a.namespace().is_some_and(|ns| ns.contains("presentation")) => "presentation",
                _ => "graphic",
            };
            if let Some(style) = self.lookup(n, family, a.value()) {
                let value = self.property(style, key, depth + 1);
                if !value.is_empty() {
                    return value;
                }
            }
        }
        ""
    }
    fn bounds(&self, n: N, root: N) -> Box2 {
        let layout = self.lookup(
            root,
            "presentation-page-layout",
            root.a("presentation-page-layout-name"),
        );
        let placeholder = layout.and_then(|l| {
            l.children()
                .take(64)
                .find(|p| p.tag() == "placeholder" && p.a("object") == n.a("class"))
        });
        let value = |key: &str| {
            if n.a(key).is_empty() {
                placeholder.map_or(0., |p| dim(p.a(key)))
            } else {
                dim(n.a(key))
            }
        };
        Box2::new(value("x"), value("y"), value("width"), value("height"))
    }
    fn text(&self, n: N<'a>, b: Box2, s: &mut Slide, budget: &mut Budget) -> Result<()> {
        let mut paras = vec![];
        let mut numbered = HashMap::new();
        for p in n.descendants().filter(|p| p.tag() == "p") {
            budget.spend(512)?;
            let prop = |k: &str| {
                [p, n]
                    .into_iter()
                    .map(|node| self.get(node, k))
                    .find(|v| !v.is_empty())
                    .unwrap_or("")
            };
            let sz = dim(prop("font-size"));
            let size = if sz > 0. { sz.min(512.) } else { 24. };
            let mut para = Paragraph::new(
                size,
                prop("writing-mode").starts_with("rl")
                    || prop("direction") == "rtl"
                    || prop("writing-mode").is_empty()
                        && prop("direction").is_empty()
                        && self
                            .3
                            .content(p)
                            .chars()
                            .any(|c| ('\u{600}'..='\u{8ff}').contains(&c)),
            );
            budget.spend(prop("text-align").len())?;
            para.align = prop("text-align").into();
            if let Some(item) = p.ancestors().find(|v| v.tag() == "list-item") {
                let list = item.parent().unwrap_or(item);
                let def = self.lookup(list, "list-style", list.a("style-name"));
                let level = item.ancestors().filter(|v| v.tag() == "list").count();
                let num = def.and_then(|d| {
                    d.children().find(|v| {
                        v.tag() == "list-level-style-number" && v.num("level", 1.) as usize == level
                    })
                });
                let label = if let Some(fmt) = num {
                    let count = numbered
                        .entry(list.id())
                        .or_insert(fmt.num("start-value", 1.) as u32);
                    if !item.a("start-value").is_empty() {
                        *count = item.num("start-value", 1.) as u32
                    }
                    let label = format!("{}{count}{} ", fmt.a("num-prefix"), fmt.a("num-suffix"));
                    *count = count.saturating_add(1);
                    label
                } else {
                    "• ".into()
                };
                budget.spend(label.len())?;
                para.push(&label, Font::resolve("Arial", false, false), size, INK, 0);
                para.bullet_end = label.len();
            }
            for t in p.descendants().filter(|t| self.3.says(*t)) {
                let rtl = para.rtl;
                let spaces;
                let text = match t.tag() {
                    "s" => {
                        spaces = " ".repeat(t.num("c", 1.).clamp(1., 1024.) as usize);
                        &spaces
                    }
                    "line-break" => "\n",
                    "tab" => "\t",
                    _ => match self.3.text(t) {
                        Some(text) => {
                            budget.spend(text.len())?;
                            text
                        }
                        None => t.text().unwrap_or(""),
                    },
                };
                let parent = t.parent().unwrap_or(p);
                let style = |k: &str| {
                    let v = self.get(parent, k);
                    if v.is_empty() { prop(k) } else { v }
                };
                let font = style("font-name");
                ensure!(font.len() < 256, "font name");
                let sz = dim(style("font-size"));
                let spacing = crate::spacing::read(self.inherited(parent, "letter-spacing"))
                    .unwrap_or_default();
                let mut push = |part: &str| -> Result<()> {
                    ensure!(para.spans.len() < 256, "span limit");
                    para.push(
                        part,
                        crate::fonts::resolve(
                            font,
                            style("font-weight") == "bold",
                            style("font-style") == "italic",
                        ),
                        if sz > 0. { sz.min(512.) } else { size },
                        hex(style("color")).unwrap_or([0, 0, 0, 255]),
                        0,
                    );
                    para.space(crate::spacing::drawn(part, spacing, 1.));
                    Ok(())
                };
                if spacing == 0 {
                    push(text)?;
                } else {
                    for (range, _) in crate::spacing::parts(text, rtl, spacing) {
                        push(&text[range])?;
                    }
                }
            }
            paras.push(para);
        }
        typography::layout(
            s,
            b,
            paras,
            1usize,
            self.get(n, "textarea-vertical-align"),
            budget,
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &self,
        root: N<'a>,
        nodes: impl Iterator<Item = N<'a>>,
        s: &mut Slide,
        parts: &Parts,
        external: &mut Vec<String>,
        budget: &mut Budget,
        depth: usize,
        parent: Transform,
    ) -> Result<()> {
        if depth > 10 {
            s.truncated = true;
            return Ok(());
        }
        for n in nodes {
            budget.spend(2048)?;
            if matches!(n.tag(), "notes" | "annotation") || n.yes("placeholder") || self.3.hides(n)
            {
                continue;
            }
            let start = s.page.items.len();
            let links = s.page.links.len();
            let transform = transform(n.a("transform"));
            let composed = parent.pre_concat(transform);
            if !ppt::valid(transform) || !ppt::valid(composed) {
                s.truncated = true;
                continue;
            }
            if matches!(n.tag(), "g" | "a") {
                self.draw(
                    n,
                    in_order(n),
                    s,
                    parts,
                    external,
                    budget,
                    depth + 1,
                    composed,
                )?;
                apply(s, start, links, transform);
                continue;
            }
            if matches!(n.tag(), "line" | "connector") {
                if self.get(n, "stroke") != "none" {
                    let points = [("x1", "y1"), ("x2", "y2")]
                        .map(|(x, y)| (dim(n.a(x)), dim(n.a(y))))
                        .to_vec();
                    s.page.items.push(Item::Connector {
                        points,
                        stroke: Stroke {
                            color: hex(self.get(n, "stroke-color")).unwrap_or(INK),
                            width: dim(self.get(n, "stroke-width")).clamp(1., 256.),
                            ..Default::default()
                        },
                    });
                    apply(s, start, links, transform);
                }
                continue;
            }
            let b = self.bounds(n, root);
            if b.w <= 0. || b.h <= 0. {
                continue;
            }
            for a in n
                .descendants()
                .filter(|a| a.tag() == "a")
                .chain(n.parent().filter(|v| v.tag() == "a"))
            {
                let url = a.a("href");
                budget.spend(256 + url.len() * 2)?;
                if url.trim().is_empty() {
                    continue;
                }
                s.page.links.push((b, url.into()));
                if !url.starts_with('#') {
                    external.push(url.into())
                }
            }
            let mut fill = if self.get(n, "fill") == "none" {
                None
            } else {
                matches!(self.get(n, "fill"), "gradient" | "bitmap")
                    .then(|| self.background(n, parts, None))
                    .flatten()
                    .map(|mut look| {
                        // Only circles stay what they are when the shape is turned.
                        if let Background::Radial { radial, .. } = &mut look
                            && (transform.kx != 0. || transform.ky != 0.)
                        {
                            radial.rings = crate::edit::Rings::Circle;
                        }
                        look
                    })
                    .and_then(|look| page_fill(look, b, budget))
                    .or_else(|| hex(self.get(n, "fill-color")).map(Fill::Solid))
            };
            if let Some(data) = crate::chart::Chart::odp(n, parts) {
                data.draw(s, b, budget)?;
                apply(s, start, links, transform);
                continue;
            }
            let image = n.child("image");
            let object = n
                .children()
                .find(|v| matches!(v.tag(), "object" | "plugin" | "applet"));
            if image.is_element() || object.is_some() {
                fill = None;
                for source in n
                    .children()
                    .filter(|v| matches!(v.tag(), "image" | "plugin" | "object" | "applet"))
                {
                    let href = source.a("href");
                    budget.spend(128 + href.len())?;
                    let Some(key) = resolve("content.xml", href).filter(|k| parts.contains_key(k))
                    else {
                        if !href.is_empty() {
                            external.push(href.into())
                        }
                        continue;
                    };
                    if source.tag() == "image" && fill.is_none() {
                        fill =
                            picture(&key, &parts[&key], [0.; 4], [0.; 4], 1., false, budget).ok();
                    }
                }
                if fill.is_none() {
                    let in_package = |n: N| {
                        resolve("content.xml", n.a("href"))
                            .is_some_and(|key| parts.contains_key(&key))
                    };
                    // Nothing of a clip is missing without its picture. It gets another one.
                    let clip = object.is_some_and(|n| n.tag() == "plugin" && in_package(n));
                    if !clip && n.children().any(|n| n.tag() == "image" && in_package(n)) {
                        s.truncated = true;
                    }
                    s.page.items.push(Item::Placeholder {
                        bounds: b,
                        reference: object.unwrap_or(image).a("href").into(),
                    });
                    apply(s, start, links, transform);
                    continue;
                }
            }
            let stroke = hex(self.get(n, "stroke-color"))
                .filter(|_| self.get(n, "stroke") != "none")
                .map(|color| Stroke {
                    color,
                    width: dim(self.get(n, "stroke-width")).clamp(1., 256.),
                    ..Default::default()
                });
            let preset = match n.tag() {
                "ellipse" => "ellipse",
                "custom-shape" => n
                    .child("enhanced-geometry")
                    .a("type")
                    .trim_start_matches("ooxml-"),
                _ => "rect",
            };
            if let Some(n) = path_node(n) {
                if let Some(path) = geometry(n, b, budget, &mut s.truncated) {
                    s.page.items.push(Item::Shape(Shape {
                        path,
                        role: PresetPathFill::Normal,
                        rule: FillRule::Winding,
                        fill,
                        stroke,
                    }))
                }
            } else if fill.is_some() || stroke.is_some() {
                let preset = match preset {
                    "rectangle" => "rect",
                    "round-rectangle" => "roundRect",
                    "right-arrow" => "rightArrow",
                    "left-arrow" => "leftArrow",
                    "isosceles-triangle" => "triangle",
                    "circle" => "ellipse",
                    "star5" => "star5",
                    v => v,
                };
                if shape(
                    &mut s.page.items,
                    b,
                    preset,
                    fill,
                    stroke.map(Into::into),
                    None,
                    budget,
                    &mut s.truncated,
                )
                .is_err()
                {
                    s.truncated = true;
                    continue;
                }
            }
            let geometry = n.child("enhanced-geometry");
            let across = geometry.yes("mirror-horizontal");
            let down = geometry.yes("mirror-vertical");
            if across || down {
                // Only the outline reflects. Text added below remains readable.
                let mirror = Transform::from_row(
                    if across { -1. } else { 1. },
                    0.,
                    0.,
                    if down { -1. } else { 1. },
                    if across { 2. * b.x + b.w } else { 0. },
                    if down { 2. * b.y + b.h } else { 0. },
                );
                let end = s.page.links.len();
                apply(s, start, end, mirror);
            }
            let table = n.child("table");
            if table.is_element() {
                let rtl = self.get(table, "writing-mode").starts_with("rl");
                let rows = table
                    .children()
                    .filter(|v| v.tag() == "table-row")
                    .collect::<Vec<_>>();
                let rh = b.h / rows.len().max(1) as f32;
                for (i, r) in rows.iter().enumerate() {
                    let cells = r
                        .children()
                        .filter(|v| matches!(v.tag(), "table-cell" | "covered-table-cell"))
                        .collect::<Vec<_>>();
                    let cw = b.w / cells.len().max(1) as f32;
                    for (j, c) in cells.iter().copied().enumerate() {
                        budget.spend(1024)?;
                        if c.tag() == "covered-table-cell" {
                            continue;
                        }
                        let mut frame = Box2::new(
                            b.x + j as f32 * cw,
                            b.y + i as f32 * rh,
                            cw * c
                                .num("number-columns-spanned", 1.)
                                .floor()
                                .clamp(1., (cells.len() - j) as f32),
                            rh * c
                                .num("number-rows-spanned", 1.)
                                .floor()
                                .clamp(1., (rows.len() - i) as f32),
                        );
                        if rtl {
                            frame.x = b.x + b.w - j as f32 * cw - frame.w;
                        }
                        let fill = hex(self.get(c, "background-color")).map(Fill::Solid);
                        if shape(
                            &mut s.page.items,
                            frame,
                            "rect",
                            fill,
                            Some(Stroke::default().into()),
                            None,
                            budget,
                            &mut s.truncated,
                        )
                        .is_err()
                        {
                            s.truncated = true;
                            continue;
                        }
                        self.text(c, frame, s, budget)?;
                    }
                }
            } else {
                self.text(n, b, s, budget)?
            }
            apply(s, start, links, transform);
        }
        Ok(())
    }
}

fn numbers(s: &str) -> impl Iterator<Item = f32> + '_ {
    s.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|x| !x.is_empty())
        .map(dim)
}
fn transform(spec: &str) -> Transform {
    let mut tr = Transform::identity();
    for op in spec.split(')').take(16) {
        let Some((name, args)) = op.split_once('(') else {
            continue;
        };
        let mut vals = numbers(args);
        let x = vals.next().unwrap_or(0.);
        let t = match name.trim() {
            "translate" => Transform::from_translate(x, vals.next().unwrap_or(0.)),
            "rotate" => Transform::from_rotate(-x.to_degrees()),
            "skewX" => Transform::from_row(1., 0., x.tan(), 1., 0., 0.),
            "skewY" => Transform::from_row(1., x.tan(), 0., 1., 0., 0.),
            "scale" => Transform::from_scale(x, vals.next().unwrap_or(x)),
            "matrix" => Transform::from_row(
                x,
                vals.next().unwrap_or(0.),
                vals.next().unwrap_or(0.),
                vals.next().unwrap_or(1.),
                vals.next().unwrap_or(0.),
                vals.next().unwrap_or(0.),
            ),
            _ => continue,
        };
        tr = t.pre_concat(tr);
    }
    tr
}
fn apply(s: &mut Slide, start: usize, links: usize, t: Transform) {
    if t.is_identity() {
        return;
    }
    for (r, _) in &mut s.page.links[links..] {
        if let Some(rect) =
            usvg::tiny_skia_path::Rect::from_xywh(r.x, r.y, r.w, r.h).and_then(|r| r.transform(t))
        {
            *r = Box2::new(rect.left(), rect.top(), rect.width(), rect.height())
        }
    }
    for item in &mut s.page.items[start..] {
        match item {
            Item::Shape(sh) => {
                if let Some(path) = sh.path.clone().transform(t) {
                    sh.path = path
                }
                match &mut sh.fill {
                    Some(Fill::Linear { start, end, .. }) => {
                        *start = point(t, *start);
                        *end = point(t, *end)
                    }
                    Some(Fill::Radial { center, radius, .. }) => {
                        *center = point(t, *center);
                        *radius *= (t.sx * t.sy - t.kx * t.ky).abs().sqrt();
                    }
                    _ => {}
                }
            }
            Item::Connector { points, .. } => {
                for p in points {
                    *p = point(t, *p)
                }
            }
            Item::Placeholder { bounds, .. } => {
                (bounds.x, bounds.y) = point(t, (bounds.x, bounds.y))
            }
            _ => {}
        }
    }
}
fn point(t: Transform, (x, y): (f32, f32)) -> (f32, f32) {
    (t.sx * x + t.kx * y + t.tx, t.ky * x + t.sy * y + t.ty)
}
// The numeric subset of enhanced paths shares SVG command syntax.
// Leave formula-based presets with the preset renderer.
fn path_node(n: N) -> Option<N> {
    match n.tag() {
        "polygon" | "polyline" | "path" => Some(n),
        "custom-shape" => {
            let g = n.child("enhanced-geometry");
            let data = g.a("enhanced-path").trim().trim_end_matches('N');
            (data.starts_with('M')
                && data.chars().all(|c| {
                    c.is_ascii_digit() || c.is_ascii_whitespace() || "MLCQZ.,-+".contains(c)
                }))
            .then_some(g)
        }
        _ => None,
    }
}

fn geometry(n: N, b: Box2, budget: &mut Budget, truncated: &mut bool) -> Option<Path> {
    let mut v = numbers(n.a("viewBox"));
    let x = v.next().unwrap_or(0.);
    let y = v.next().unwrap_or(0.);
    let sx = b.w / v.next().unwrap_or(b.w).max(0.001);
    let sy = b.h / v.next().unwrap_or(b.h).max(0.001);
    let mut p = PathBuilder::new();
    let mut path_pts = 0usize;
    if matches!(n.tag(), "path" | "enhanced-geometry") {
        let data = if n.tag() == "path" {
            n.a("d")
        } else {
            n.a("enhanced-path").trim().trim_end_matches('N')
        };
        use svgtypes::SimplePathSegment::*;
        for seg in svgtypes::SimplifyingPathParser::from(data) {
            let seg = seg.ok()?;
            let add = match seg {
                MoveTo { .. } | LineTo { .. } => 1,
                Quadratic { .. } => 2,
                CurveTo { .. } => 3,
                ClosePath => 0,
            };
            if path_pts + add > paint::MAX_PATH_POINTS || budget.points < add {
                *truncated = true;
                break;
            }
            path_pts += add;
            budget.points -= add;
            match seg {
                MoveTo { x, y } => p.move_to(x as f32, y as f32),
                LineTo { x, y } => p.line_to(x as f32, y as f32),
                CurveTo {
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                } => p.cubic_to(
                    x1 as f32, y1 as f32, x2 as f32, y2 as f32, x as f32, y as f32,
                ),
                Quadratic { x1, y1, x, y } => p.quad_to(x1 as f32, y1 as f32, x as f32, y as f32),
                ClosePath => p.close(),
            }
        }
    } else {
        let mut points = numbers(n.a("points"));
        let (x0, y0) = (points.next()?, points.next()?);
        if budget.points == 0 {
            *truncated = true;
            return None;
        }
        path_pts += 1;
        budget.points -= 1;
        p.move_to(x0, y0);
        while let (Some(x), Some(y)) = (points.next(), points.next()) {
            if path_pts + 1 > paint::MAX_PATH_POINTS || budget.points == 0 {
                *truncated = true;
                break;
            }
            path_pts += 1;
            budget.points -= 1;
            p.line_to(x, y)
        }
        if n.tag() == "polygon" {
            p.close()
        }
    }
    p.finish()?.transform(Transform::from_row(
        sx,
        0.,
        0.,
        sy,
        b.x - sx * x,
        b.y - sy * y,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_xml_bin(b64_payload: &str, max_decoded_bytes: usize) -> Result<Vec<u8>> {
        let xml = format!(
            r#"<office:binary-data xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0">{b64_payload}</office:binary-data>"#
        );
        let doc = Xml::parse(&xml)?;
        decode_bounded_binary_data(doc.root_element(), max_decoded_bytes)
    }

    #[test]
    fn fodp_binary_data_enforces_pre_decode_byte_budget() {
        for cap in 0..=8 {
            let exact: Vec<u8> = (0..cap).map(|i| (i as u8).wrapping_add(b'a')).collect();
            let encoded = base64::engine::general_purpose::STANDARD.encode(&exact);
            let spaced = format!("  {encoded}\n  ");
            assert_eq!(decode_xml_bin(&spaced, cap).unwrap(), exact);

            let one_over: Vec<u8> = (0..=cap).map(|i| (i as u8).wrapping_add(b'a')).collect();
            let over_encoded = base64::engine::general_purpose::STANDARD.encode(&one_over);
            assert!(decode_xml_bin(&over_encoded, cap).is_err());
        }

        // Streaming check aborts well before collecting a large base64 payload.
        let large_stream = "QUJD".repeat(2048);
        assert!(decode_xml_bin(&large_stream, 16).is_err());
    }
}
