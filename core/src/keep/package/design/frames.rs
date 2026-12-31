// SPDX-License-Identifier: MPL-2.0
//! Groups, tables, charts and drawn shapes of a design. The editor moves and
//! names them as a whole. OpenDocument has no place for all they are made of, so
//! such a file has them twice: drawn for any program, and as a small package
//! with their own XML and the parts it refers to.
use super::*;

const FRAME: &str = "frame.xml";
/// The parts one object can take along.
const MAX_FRAME_PARTS: usize = 256;

/// A group or a frame, which has no look of its own to edit.
pub(super) fn composed(n: N<'_>) -> bool {
    matches!(shown(n).tag(), "grpSp" | "graphicFrame")
}

/// Whether an OpenDocument file needs the XML of the object: it is composed, or
/// a shape or picture with more to it than the design editor can make.
pub(crate) fn carried(n: N<'_>) -> bool {
    composed(n) || matches!(n.tag(), "sp" | "pic") && !ph(n).is_element() && !plainly(n)
}

/// Whether the place, the kind and the colour of a shape, or the bytes of a picture, are all
/// there is to it.
fn plainly(n: N<'_>) -> bool {
    let look = n.child("spPr");
    let xf = look.child("xfrm");
    let kind = look.child("prstGeom");
    let upright = ["rot", "flipH", "flipV"]
        .iter()
        .all(|key| matches!(xf.a(key), "" | "0" | "false"));
    if !upright || kind.find("gd").is_element() || n.find("hlinkClick").is_element() {
        return false;
    }
    let mut looks = look.children().filter(Node::is_element);
    if n.tag() == "pic" {
        let fill = n.child("blipFill");
        let blip = fill.child("blip");
        let mut effects = blip.children().filter(Node::is_element);
        let all_of_it = |part: N| part.attributes().next().is_none();
        return kind.a("prst") == "rect"
            && blip.is_element()
            && effects.all(|part| part.tag() == "extLst")
            && fill.child("stretch").is_element()
            && all_of_it(fill.child("srcRect"))
            && all_of_it(fill.child("stretch").child("fillRect"))
            && looks.all(|part| match part.tag() {
                "xfrm" | "prstGeom" | "noFill" | "extLst" => true,
                "ln" => part.child("noFill").is_element(),
                _ => false,
            });
    }
    let color = look.child("solidFill").child("srgbClr");
    DRAWN.contains(&kind.a("prst"))
        && color.is_element()
        && color.first_element_child().is_none()
        && !n.child("style").is_element()
        && !n.child("txBody").find("t").is_element()
        && looks.all(|part| match part.tag() {
            "xfrm" | "prstGeom" | "solidFill" | "extLst" => true,
            "ln" => part.child("noFill").is_element(),
            _ => false,
        })
}

pub(super) fn kind<'a>(n: N<'a>) -> &'a str {
    let n = shown(n);
    if n.tag() == "grpSp" {
        return "group";
    }
    let data = n.child("graphic").child("graphicData");
    match data.a("uri").rsplit('/').next() {
        Some("table") => "table",
        Some("chart" | "chartex") => "chart",
        _ => "frame",
    }
}

/// Where the size and place of an object are.
pub(super) fn frame_of<'a>(n: N<'a>) -> N<'a> {
    let n = shown(n);
    match n.tag() {
        "graphicFrame" => n,
        "grpSp" => n.child("grpSpPr"),
        _ => n.child("spPr"),
    }
    .child("xfrm")
}

/// What the children of a group without a size of its own take.
pub(super) fn around(n: N<'_>) -> [f32; 4] {
    let mut edges: Option<[f32; 4]> = None;
    for child in n.children().filter(|c| listed(*c) || c.tag() == "cxnSp") {
        let [x, y, w, h] = bounds(child);
        if w <= 0. && h <= 0. {
            continue;
        }
        let (right, bottom) = (x + w, y + h);
        edges = Some(match edges {
            None => [x, y, right, bottom],
            Some([l, t, r, b]) => [l.min(x), t.min(y), r.max(right), b.max(bottom)],
        });
    }
    edges.map_or([0.; 4], |[l, t, r, b]| [l, t, r - l, b - t])
}

/// Give a group or a frame another place and size. The children of a group keep
/// their coordinates, for the group scales them.
pub(super) fn place(patch: &mut Patch, n: N, rect: [f32; 4]) -> Result<()> {
    transform(rect)?;
    let old = bounds(n);
    let emu = rect.map(px_to_emu);
    let group = n.tag() == "grpSp";
    let xf = frame_of(n);
    let (off, ext) = (xf.child("off"), xf.child("ext"));
    if off.is_element() && ext.is_element() {
        for (node, key, value) in [
            (off, "x", emu[0]),
            (off, "y", emu[1]),
            (ext, "cx", emu[2]),
            (ext, "cy", emu[3]),
        ] {
            patch.attr(node, key, Some(&value.to_string()));
        }
        if group && !(xf.child("chOff").is_element() && xf.child("chExt").is_element()) {
            for name in ["chOff", "chExt"] {
                if xf.child(name).is_element() {
                    patch.remove(xf.child(name));
                }
            }
            patch.append(xf, &inside(old));
        }
    } else {
        let [x, y, w, h] = emu;
        let prefix = if group { "a" } else { "p" };
        let children = if group { inside(old) } else { String::new() };
        let xml = format!(
            r#"<{prefix}:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/>{children}</{prefix}:xfrm>"#
        );
        if xf.is_element() {
            patch.replace(xf.range(), xml);
        } else if group {
            let look = n.child("grpSpPr");
            ensure!(look.is_element(), "missing properties");
            patch.insert(
                look,
                &[
                    "noFill",
                    "solidFill",
                    "gradFill",
                    "blipFill",
                    "pattFill",
                    "grpFill",
                    "effectLst",
                    "effectDag",
                    "scene3d",
                    "extLst",
                ],
                &xml,
            );
        } else {
            patch.insert(n, &["graphic", "extLst"], &xml);
        }
    }
    // A table is as large as its columns and rows, whatever its frame says.
    let table = n.child("graphic").child("graphicData").child("tbl");
    if table.is_element() && old[2] > 0. && old[3] > 0. {
        let grid = table.child("tblGrid").children();
        let sizes = grid
            .filter(|c| c.tag() == "gridCol")
            .map(|c| (c, "w", rect[2] / old[2]))
            .chain(
                table
                    .children()
                    .filter(|c| c.tag() == "tr")
                    .map(|c| (c, "h", rect[3] / old[3])),
            );
        for (node, key, by) in sizes {
            let size = node.a(key).parse::<f64>().unwrap_or_default();
            if (f64::from(by) - 1.).abs() > 1e-4 && size > 0. {
                let size = (size * f64::from(by)).round().clamp(1., 1e10);
                patch.attr(node, key, Some(&(size as i64).to_string()));
            }
        }
    }
    Ok(())
}

/// The coordinates the children of a group have now.
fn inside(rect: [f32; 4]) -> String {
    let [x, y, w, h] = rect.map(px_to_emu);
    format!(r#"<a:chOff x="{x}" y="{y}"/><a:chExt cx="{w}" cy="{h}"/>"#)
}

/// What an object of a design may lead to. Macros and other slides stay out.
fn follows(rel: &Rel) -> bool {
    if rel.external {
        return role(&rel.kind) == "hyperlink";
    }
    rel.part.is_some()
        && matches!(
            role(&rel.kind),
            "image"
                | "chart"
                | "chartEx"
                | "chartStyle"
                | "chartColorStyle"
                | "chartUserShapes"
                | "themeOverride"
                | "package"
                | "oleObject"
                | "diagramData"
                | "diagramLayout"
                | "diagramQuickStyle"
                | "diagramColors"
                | "diagramDrawing"
        )
}

fn artwork<'a>(root: N<'a>) -> N<'a> {
    root.child("cSld").child("spTree")
}

/// The links of a part that can go along with it, and whether that is all it needs. Its XML
/// names those that it does, also when no link has that name; what other parts need is not
/// known.
fn along(parts: &Parts, path: &str) -> Result<(Vec<Rel>, bool)> {
    let (kept, left): (Vec<_>, Vec<_>) = relations(parts, path)?.into_iter().partition(follows);
    let kind = path.rsplit_once('.').map_or("", |(_, kind)| kind);
    if !["xml", "vml"].iter().any(|k| kind.eq_ignore_ascii_case(k)) {
        return Ok((kept, left.is_empty()));
    }
    let whole = parse(parts, path).is_ok_and(|doc| {
        let mut used = doc.descendants().flat_map(rel_ids);
        used.all(|(_, id)| kept.iter().any(|rel| rel.id == id))
    });
    Ok((kept, whole))
}

/// The object `id` of the design at `path` as a package of its own. It is an error when a
/// part of it needs something that can't go along; `loose` leaves that out, for a package
/// that is only drawn.
pub(crate) fn detach(parts: &Parts, path: &str, id: u32, loose: bool) -> Result<Vec<u8>> {
    let doc = parse(parts, path)?;
    let n = shapes(artwork(doc.root_element()))
        .find(|n| number(*n) == id)
        .context("missing object")?;
    let used: HashSet<&str> = n
        .descendants()
        .flat_map(rel_ids)
        .map(|(_, id)| id)
        .collect();
    let mut kinds = Types::default();
    let mut out = Parts::new();
    let mut xml = String::from("<shr:frame xmlns:shr=\"urn:shara2e7:design:1\"");
    for ns in n.namespaces() {
        match ns.name() {
            Some("xml" | "shr") => {}
            Some(name) => write!(xml, r#" xmlns:{name}="{}""#, escape(ns.uri()))?,
            None => write!(xml, r#" xmlns="{}""#, escape(ns.uri()))?,
        }
    }
    write!(xml, ">{}</shr:frame>", &doc.input_text()[n.range()])?;
    out.insert(FRAME.into(), xml.into_bytes().into());
    kinds.set(FRAME, "application/xml");

    let mut rels = relations(parts, path)?;
    rels.retain(|rel| used.contains(rel.id.as_str()) && follows(rel));
    ensure!(
        rels.len() == used.len(),
        "an object leads outside of a design"
    );
    let open = rels.iter().filter_map(|rel| rel.part.clone()).collect();
    save_rels(&mut out, FRAME, &rels);
    gather(parts, open, loose, (&mut out, &mut kinds))?;
    out.insert(TYPES.into(), kinds.xml().into_bytes().into());
    crate::write::zip_parts(&out, zip::CompressionMethod::Deflated)
}

/// Copy these parts, and all they lead to. `loose` is the same as in [`detach`].
fn gather(
    parts: &Parts,
    mut open: Vec<String>,
    loose: bool,
    (out, kinds): (&mut Parts, &mut Types),
) -> Result<()> {
    let types = Types::read(parts)?;
    while let Some(part) = open.pop() {
        if out.contains_key(&part) {
            continue;
        }
        ensure!(out.len() < MAX_FRAME_PARTS, "part limit");
        out.insert(
            part.clone(),
            parts.get(&part).context("missing part")?.clone(),
        );
        if let Some(kind) = types.of(&part) {
            kinds.set(&part, kind);
        }
        let (rels, whole) = along(parts, &part)?;
        ensure!(whole || loose, "a part leads outside of a design");
        if !rels.is_empty() {
            open.extend(rels.iter().filter_map(|rel| rel.part.clone()));
            save_rels(out, &part, &rels);
        }
    }
    Ok(())
}

/// Whether a part is a theme at all.
fn is_theme(parts: &Parts, path: &str) -> Result<bool> {
    Ok(parse(parts, path)?.root_element().tag() == "theme")
}

/// The theme of a master as a package of its own, with its pictures. None if it has no theme,
/// and an error when a part of it needs something that can't go along.
pub(crate) fn theme(parts: &Parts, master: &str) -> Result<Option<Vec<u8>>> {
    let theme = super::super::super::lead(parts, master, "theme");
    let Some(path) = theme.filter(|path| parts.contains_key(path)) else {
        return Ok(None);
    };
    ensure!(is_theme(parts, &path)?, "not a theme");
    let mut out = Parts::new();
    let mut kinds = Types::default();
    let main = super::super::super::link("rId1".into(), "theme", path.clone());
    save_rels(&mut out, "", &[main]);
    gather(parts, vec![path], false, (&mut out, &mut kinds))?;
    out.insert(TYPES.into(), kinds.xml().into_bytes().into());
    crate::write::zip_parts(&out, zip::CompressionMethod::Deflated).map(Some)
}

/// The packages of themes that are here already, with the names the themes have now. Those
/// with the same print still have to be compared.
pub(super) type Themes = HashMap<crate::edit::Print, Vec<(Arc<[u8]>, String)>>;

/// Give a master the theme that [`theme`] made a package of. Masters that share one still do,
/// and it takes room once.
pub(super) fn dress(
    parts: &mut Parts,
    types: &mut Types,
    (master, themes): (&str, &mut Themes),
    bytes: &Arc<[u8]>,
    left: &mut Allowance,
) -> Result<()> {
    let known = themes.entry(crate::edit::fingerprint(bytes)).or_default();
    let path = if let Some((_, path)) = known.iter().find(|(package, _)| package == bytes) {
        path.clone()
    } else {
        let path = bring_theme(parts, types, bytes, left)?;
        known.push((bytes.clone(), path.clone()));
        path
    };
    let mut rels = relations(parts, master)?;
    rels.iter_mut()
        .find(|rel| role(&rel.kind) == "theme")
        .context("missing theme")?
        .part = Some(path);
    save_rels(parts, master, &rels);
    Ok(())
}

/// Put the theme of a package into the presentation, and say what it is called there.
fn bring_theme(
    parts: &mut Parts,
    types: &mut Types,
    bytes: &[u8],
    left: &mut Allowance,
) -> Result<String> {
    let from = left.unpack(bytes)?;
    let kinds = Types::read(&from)?;
    let path = super::super::super::lead(&from, "", "theme").context("missing theme")?;
    ensure!(is_theme(&from, &path)?, "not a theme");
    let package = (&from, &kinds, false);
    let path = bring(parts, types, package, &path, &mut HashMap::new())?;
    types.set(
        &path,
        "application/vnd.openxmlformats-officedocument.theme+xml",
    );
    Ok(path)
}

/// Bring a part, and all it leads to, under names that are free here. `from` is what
/// [`detach`] made, and `loose` the same as there.
fn bring(
    parts: &mut Parts,
    types: &mut Types,
    (from, kinds, loose): (&Parts, &Types, bool),
    path: &str,
    names: &mut HashMap<String, String>,
) -> Result<String> {
    if let Some(name) = names.get(path) {
        return Ok(name.clone());
    }
    ensure!(names.len() < MAX_FRAME_PARTS, "part limit");
    let bytes = from.get(path).context("missing part")?.clone();
    let (stem, extension) = path.rsplit_once('.').context("part name")?;
    let stem = stem
        .strip_prefix("ppt/")
        .unwrap_or(stem)
        .trim_end_matches(|c: char| c.is_ascii_digit());
    let to = fresh(parts, stem, extension)?;
    parts.insert(to.clone(), bytes);
    if let Some(kind) = kinds.of(path) {
        types.set(&to, kind);
    }
    names.insert(path.to_owned(), to.clone());
    let (mut rels, whole) = along(from, path)?;
    ensure!(whole || loose, "a part leads outside of a design");
    for rel in &mut rels {
        if let Some(part) = &rel.part {
            rel.part = Some(bring(parts, types, (from, kinds, loose), part, names)?);
        }
    }
    if !rels.is_empty() {
        save_rels(parts, &to, &rels);
    }
    Ok(to)
}

/// What the objects may still hold that are put into a presentation. A small file can name
/// the same package thousands of times.
pub(super) struct Allowance {
    bytes: usize,
    parts: usize,
    /// Whether an object can come without something that a part of it needs, to be drawn.
    loose: bool,
}

impl Allowance {
    /// What a file from anywhere may hold, without what is there.
    pub(super) fn beside(parts: &Parts) -> Self {
        let held = parts.iter().filter(|(path, _)| !crate::clip_part(path));
        let held = held.map(|(_, bytes)| bytes.len());
        Self {
            bytes: crate::USUAL
                .total
                .saturating_sub(held.fold(0, usize::saturating_add)),
            parts: crate::USUAL.entries.saturating_sub(parts.len()),
            loose: false,
        }
    }

    /// Open a package of the designs, and take what it holds off this.
    fn unpack(&mut self, bytes: &[u8]) -> Result<Parts> {
        let total = self.bytes.min(32 * crate::MIB);
        let room = crate::Room {
            bytes: crate::MAX_PLAIN_INPUT,
            plain: crate::MAX_PLAIN_INPUT,
            entries: self.parts.min(2 * MAX_FRAME_PARTS + 2),
            part: 16 * crate::MIB,
            total,
            // Long tables are the same few tags again and again.
            ratio: 1200,
            // A moving picture counts as a clip.
            clip: 16 * crate::MIB,
            clips: total,
        };
        let from = crate::unpack(bytes, None, &room)?;
        let size = from.values().map(|part| part.len());
        self.bytes = self
            .bytes
            .checked_sub(size.fold(0, usize::saturating_add))
            .context("too many design objects")?;
        self.parts = self
            .parts
            .checked_sub(from.len())
            .context("too many design objects")?;
        Ok(from)
    }
}

/// Put what [`detach`] made in front of the artwork of `path`.
pub(super) fn graft(
    parts: &mut Parts,
    types: &mut Types,
    path: &str,
    bytes: &[u8],
    left: &mut Allowance,
) -> Result<()> {
    let from = left.unpack(bytes)?;
    let kinds = Types::read(&from)?;
    let doc = parse(&from, FRAME)?;
    let root = doc.root_element();
    let mut objects = root.children().filter(Node::is_element);
    let n = objects.next().context("empty object")?;
    ensure!(objects.next().is_none() && carried(n), "not one object");

    let text = doc.input_text();
    let mut patch = Patch::new(text);
    let tag = text[n.range()].split('>').next().unwrap_or("").to_owned();
    for ns in root.namespaces() {
        let declared = match ns.name() {
            Some("xml" | "shr") => true,
            Some(name) => tag.contains(&format!("xmlns:{name}=")),
            None => tag.contains("xmlns="),
        };
        if !declared {
            patch.declare(n, ns.name(), ns.uri());
        }
    }

    let mut rels = relations(parts, path)?;
    let mut names = HashMap::new();
    let mut ids: HashMap<String, String> = HashMap::new();
    for mut rel in relations(&from, FRAME)?.into_iter().filter(follows) {
        if let Some(part) = &rel.part {
            let from = (&from, &kinds, left.loose);
            rel.part = Some(bring(parts, types, from, part, &mut names)?);
        }
        let id = format!("rId{}", next_id(&rels));
        ids.insert(std::mem::replace(&mut rel.id, id.clone()), id);
        rels.push(rel);
    }
    for (range, id) in n.descendants().flat_map(rel_ids) {
        let id = ids.get(id).context("missing relationship")?;
        patch.replace(range, id.as_str());
    }
    save_rels(parts, path, &rels);

    let mut last = parse(parts, path)?
        .descendants()
        .filter(|n| n.tag() == "cNvPr")
        .filter_map(|n| n.a("id").parse::<u32>().ok())
        .max()
        .unwrap_or(1);
    let mut numbers: HashMap<&str, String> = HashMap::new();
    for part in n.descendants().filter(|n| n.tag() == "cNvPr") {
        // Both forms of a chart are the same object.
        let same = part.ancestors().any(|a| a.tag() == "Fallback");
        if let Some(known) = numbers.get(plain(part, "id")).filter(|_| same) {
            patch.attr(part, "id", Some(known));
            continue;
        }
        last = last.checked_add(1).context("shape limit")?;
        patch.attr(part, "id", Some(&last.to_string()));
        numbers.insert(plain(part, "id"), last.to_string());
    }
    // A line goes on to join the same two shapes of its group.
    for end in n
        .descendants()
        .filter(|n| matches!(n.tag(), "stCxn" | "endCxn"))
    {
        match numbers.get(plain(end, "id")) {
            Some(id) => patch.attr(end, "id", Some(id)),
            None => patch.remove(end),
        }
    }
    let xml = patch.finish(n.range());
    change(parts, path, |patch, root| {
        let tree = artwork(root);
        ensure!(tree.is_element(), "missing shapes");
        patch.insert(tree, &["extLst"], &xml);
        Ok(())
    })
}

/// The presentation with its first slide alone, for [`on_page`]. Each object is opened on its
/// own, and the other slides would be read again for every one.
pub(crate) fn single(parts: &Parts) -> Result<Parts> {
    let mut sheet = parts.clone();
    let mut kept = None;
    let mut gone = HashSet::new();
    change(&mut sheet, PRESENTATION, |patch, root| {
        let all = root.child("sldIdLst").children();
        for page in all.filter(|n| n.tag() == "sldId") {
            let id = page.attribute((NS_R, "id")).unwrap_or("").to_owned();
            if kept.is_none() {
                kept = Some(id);
            } else {
                patch.remove(page);
                gone.insert(id);
            }
        }
        // These name the other slides.
        for list in ["custShowLst", "extLst"].map(|name| root.child(name)) {
            if list.is_element() {
                patch.remove(list);
            }
        }
        Ok(())
    })?;
    let mut rels = relations(&sheet, PRESENTATION)?;
    rels.retain(|rel| Some(&rel.id) == kept.as_ref() || !gone.contains(&rel.id));
    save_rels(&mut sheet, PRESENTATION, &rels);
    Ok(sheet)
}

/// The presentation with only this object on its first slide, to see what the
/// object is made of. `layout` gives it its theme.
pub(crate) fn on_page(parts: &Parts, layout: &str, bytes: &[u8]) -> Result<Parts> {
    let mut sheet = parts.clone();
    let mut types = Types::read(&sheet)?;
    let page = slides(&sheet)?
        .into_iter()
        .next()
        .context("missing slide")?;
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld></p:sld>"#
    );
    sheet.insert(page.clone(), xml.into_bytes().into());
    let layout = super::super::super::link("rId1".into(), "slideLayout", layout.into());
    save_rels(&mut sheet, &page, &[layout]);
    let mut left = Allowance {
        bytes: 32 * crate::MIB,
        parts: 2 * MAX_FRAME_PARTS + 2,
        loose: true,
    };
    graft(&mut sheet, &mut types, &page, bytes, &mut left)?;
    sheet.insert(TYPES.into(), types.xml().into_bytes().into());
    Ok(sheet)
}

/// Take an object out of a design, with the links only it has.
pub(super) fn drop_object(parts: &mut Parts, path: &str, id: u32) -> Result<()> {
    change(parts, path, |patch, root| {
        let n = shapes(artwork(root))
            .find(|n| number(*n) == id)
            .context("missing shape")?;
        patch.remove(n);
        Ok(())
    })?;
    let doc = parse(parts, path)?;
    let used: HashSet<String> = doc
        .descendants()
        .flat_map(rel_ids)
        .map(|(_, id)| id.to_owned())
        .collect();
    drop(doc);
    let mut rels = relations(parts, path)?;
    let before = rels.len();
    let (drawings, _) = drawn(parts, &rels);
    rels.retain(|rel| {
        used.contains(&rel.id) || !follows(rel) || role(&rel.kind) == "diagramDrawing"
    });
    keep_drawn(parts, &drawings, &mut rels);
    if rels.len() != before {
        save_rels(parts, path, &rels);
    }
    Ok(())
}

/// The presentation with one page that has the objects of a design as its own, to edit them
/// with every tool there is for a slide. The page has the layout, or the first one of the
/// master, and does not show its artwork twice.
pub(crate) fn sheet(parts: &Parts, path: &str) -> Result<Parts> {
    let designs = list(parts)?;
    let design = designs
        .iter()
        .find(|d| d.path == path)
        .context("unknown design")?;
    let layout = if design.master {
        let mut layouts = targets(parts, path, "slideLayout")?.into_iter();
        layouts.next().context("missing layout")?
    } else {
        path.to_owned()
    };
    let doc = parse(parts, path)?;
    let root = doc.root_element();
    let tree = artwork(root);
    ensure!(tree.is_element(), "missing shapes");
    let mut rels = relations(parts, path)?;
    let next = next_id(&rels);
    let used: HashSet<&str> = tree
        .descendants()
        .flat_map(rel_ids)
        .map(|(_, id)| id)
        .collect();
    ensure!(
        rels.iter()
            .all(|rel| follows(rel) || !used.contains(rel.id.as_str())),
        "an object leads outside of a design"
    );
    rels.retain(follows);
    rels.push(super::super::super::link(
        format!("rId{next}"),
        "slideLayout",
        layout.clone(),
    ));

    let mut names = String::new();
    for (prefix, uri) in [("a", NS_A), ("r", NS_R), ("p", NS_P)] {
        match tree.lookup_namespace_uri(Some(prefix)) {
            None => write!(names, r#" xmlns:{prefix}="{uri}""#)?,
            Some(known) => ensure!(known == uri, "conflicting namespace"),
        }
    }
    for ns in tree.namespaces() {
        match ns.name() {
            Some("xml") => {}
            Some(name) => write!(names, r#" xmlns:{name}="{}""#, escape(ns.uri()))?,
            None => write!(names, r#" xmlns="{}""#, escape(ns.uri()))?,
        }
    }
    let text = doc.input_text();
    let paper = root.child("cSld").child("bg");
    let (paper, hidden) = if design.master {
        let paper = if paper.is_element() {
            &text[paper.range()]
        } else {
            ""
        };
        (paper, r#" showMasterSp="0""#)
    } else {
        ("", "")
    };
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld{names}{hidden}><p:cSld>{paper}{}</p:cSld></p:sld>"#,
        &text[tree.range()]
    );
    let mut sheet = single(parts)?;
    let page = slides(&sheet)?
        .into_iter()
        .next()
        .context("missing slide")?;
    sheet.insert(page.clone(), xml.into_bytes().into());
    save_rels(&mut sheet, &page, &rels);
    // The page has them now. A placeholder stays, for the page takes its looks from there.
    change(&mut sheet, &layout, |patch, root| {
        // A layout can use the colours in its own way, which is not the way of its master.
        let own = root.child("clrMapOvr");
        if design.master && own.is_element() {
            patch.remove(own);
        }
        for n in artwork(root)
            .children()
            .filter(|n| n.is_element() && !matches!(n.tag(), "nvGrpSpPr" | "grpSpPr" | "extLst"))
        {
            if !ph(n).is_element() {
                patch.remove(n);
            }
        }
        Ok(())
    })?;
    Ok(sheet)
}

/// Whether two presentations have the same part, and the same behind it.
fn same_part(parts: &Parts, other: &Parts, path: &str, depth: usize) -> Result<bool> {
    if depth > 8 || parts.get(path) != other.get(path) || !parts.contains_key(path) {
        return Ok(false);
    }
    let sort = |parts: &Parts| -> Result<Vec<_>> {
        let mut all: Vec<_> = relations(parts, path)?
            .into_iter()
            .map(|rel| (rel.id, rel.kind, rel.target, rel.part))
            .collect();
        all.sort();
        Ok(all)
    };
    let (here, there) = (sort(parts)?, sort(other)?);
    if here != there {
        return Ok(false);
    }
    for (.., part) in here {
        if let Some(part) = part
            && !same_part(parts, other, &part, depth + 1)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Give a design the objects of the page that [`sheet`] made of it. False if they are the
/// ones it has.
pub(crate) fn from_sheet(parts: &mut Parts, path: &str, sheet: &Parts) -> Result<bool> {
    let page = slides(sheet)?.into_iter().next().context("missing slide")?;
    let doc = parse(sheet, &page)?;
    let tree = artwork(doc.root_element());
    ensure!(tree.is_element(), "missing shapes");
    let before = reach(parts);
    let mut types = Types::read(parts)?;
    let kinds = Types::read(sheet)?;

    // The numbers of the links are those of the design, and new ones come after all of them.
    let mut rels = relations(parts, path)?;
    let old: HashSet<String> = rels
        .iter()
        .filter(|rel| follows(rel))
        .filter_map(|rel| rel.part.clone())
        .collect();
    rels.retain(|rel| !follows(rel));
    let mut names = HashMap::new();
    for mut rel in relations(sheet, &page)?.into_iter().filter(follows) {
        if let Some(part) = &rel.part
            && !(old.contains(part) && same_part(parts, sheet, part, 0)?)
        {
            let from = (sheet, &kinds, true);
            rel.part = Some(bring(parts, &mut types, from, part, &mut names)?);
        }
        ensure!(
            rels.iter().all(|known| known.id != rel.id),
            "relationship number"
        );
        rels.push(rel);
    }

    let text = doc.input_text();
    let mut patch = Patch::new(text);
    {
        let design = parse(parts, path)?;
        let root = design.root_element();
        let tag = text[tree.range()].split('>').next().unwrap_or("");
        for ns in tree.namespaces() {
            let declared = match ns.name() {
                Some("xml") => true,
                Some(name) => tag.contains(&format!("xmlns:{name}=")),
                None => tag.contains("xmlns="),
            };
            if !declared && root.lookup_namespace_uri(ns.name()) != Some(ns.uri()) {
                patch.declare(tree, ns.name(), ns.uri());
            }
        }
    }
    let xml = patch.finish(tree.range());
    let was = parts.get(path).cloned();
    change(parts, path, |patch, root| {
        let tree = artwork(root);
        ensure!(tree.is_element(), "missing shapes");
        patch.replace(tree.range(), xml);
        Ok(())
    })?;
    if was == parts.get(path).cloned() && names.is_empty() {
        return Ok(false);
    }
    save_rels(parts, path, &rels);
    let after = reach(parts);
    for gone in before.difference(&after) {
        parts.remove(gone);
        parts.remove(&rels_path(gone));
        types.parts.remove(gone);
    }
    parts.insert(TYPES.into(), types.xml().into_bytes().into());
    Ok(true)
}
