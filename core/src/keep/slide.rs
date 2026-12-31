// SPDX-License-Identifier: MPL-2.0
//! One slide on its way into the file, with its objects and notes.
mod media;
use super::{
    Copies, ElementOrigin, GroupOrigin, Package, Rel,
    comments::{self, Remarks},
    content::{self, NEW_PICTURE, Spell},
    link,
    package::{NS_A, NS_P, NS_R, drawn, keep_drawn, next_id, plain, rel_ids, role},
    patch::{Patch, escape},
    relations,
    timing::{self, Moved},
};
use crate::{
    Box2, Deck, Element, N, Parts,
    diagram::Look,
    edit::{DeckSession, EditableSlide, ElementKind, SlideElement},
    loss::LossKind,
    ppt::Placement,
    write::px_to_emu,
};
use anyhow::{Context, Result, ensure};
use roxmltree::{Document, Node};
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    rc::Rc,
};

// PPTX has direction on paragraphs and tables but no per-slide flag.
fn direction_extension(rtl: bool) -> String {
    format!(
        r#"<p:ext uri="{{BF7578D9-BA6E-49CB-B277-1A6DB46B793B}}"><s:layoutDirection xmlns:s="{}" rtl="{}"/></p:ext>"#,
        super::DIRECTION_NS,
        u8::from(rtl)
    )
}

/// The relationships to the parts a diagram had: its layout, and its style and colors with
/// their names.
#[derive(Default)]
struct Looks {
    layout: Option<String>,
    style: Option<(String, Look)>,
    colors: Option<(String, Look)>,
}

const SLIDE_TYPE: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
const NOTES_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.notesSlide+xml";
/// Stands for the objects of a group while the group itself is written.
const MEMBERS: &str = "<!--members-->";

/// The layouts of a presentation, master by master.
pub(super) fn layouts(parts: &Parts, presentation: &[Rel]) -> Result<Vec<String>> {
    let mut out = vec![];
    for master in presentation {
        if role(&master.kind) != "slideMaster" {
            continue;
        }
        let Some(path) = master
            .part
            .as_ref()
            .filter(|path| parts.contains_key(*path))
        else {
            continue;
        };
        out.extend(
            relations(parts, path)?
                .into_iter()
                .filter(|rel| role(&rel.kind) == "slideLayout")
                .filter_map(|rel| rel.part)
                .filter(|path| parts.contains_key(path)),
        );
    }
    Ok(out)
}

/// The kind of a layout and its name.
pub(super) fn layout_name(parts: &Parts, path: &str) -> Result<(String, String)> {
    let doc = super::parse(parts, path)?;
    let root = doc.root_element();
    Ok((root.a("type").into(), root.child("cSld").a("name").into()))
}

/// The layout for slides that have none: a blank one, or the last.
pub(super) fn blank_layout(parts: &Parts, presentation: &[Rel]) -> Result<String> {
    let all = layouts(parts, presentation)?;
    for path in &all {
        if layout_name(parts, path)?.0 == "blank" {
            return Ok(path.clone());
        }
    }
    all.into_iter().last().context("no slide layout")
}

struct Writer<'a, 'p> {
    package: &'p mut Package<'a>,
    session: &'a DeckSession,
    slide: &'a EditableSlide,
    /// The slide of the file this one is, or is a copy of.
    own: Option<(usize, &'a str)>,
    rels: Vec<Rel>,
    next_rel: u32,
    next_shape: u32,
    numbers: HashMap<u64, String>,
    /// Objects of the file that are already on the slide.
    used: HashSet<usize>,
    /// The oldest object or group for each of the file. Others are copies.
    owners: HashMap<usize, u64>,
    /// The namespaces of the slide.
    names: HashMap<Option<String>, String>,
    copies: Copies,
    themes: HashMap<(usize, String), Rc<Themed>>,
    adopted: usize,
    /// The new numbers of adopted objects: which object, when, and its number.
    renumbered: HashMap<Joint, Vec<(usize, String)>>,
    /// What adopted connectors are tied to, and when they were adopted.
    ties: Vec<(Joint, usize)>,
    /// Where the paragraphs of edited objects went, by their number.
    moved: HashMap<String, Moved>,
    authored_timing: bool,
}

/// An object of a slide of a presentation, by its number there.
type Joint = (usize, String, String);

/// Stands for the number of an object a connector is tied to.
const TIE: &str = "#tie";

/// An object, or a group of them, ready to be written.
struct Piece {
    xml: String,
    /// Where it was on the slide, when it is still the same.
    same: Option<usize>,
}

pub(super) fn write<'a>(
    session: &'a DeckSession,
    slide: &'a EditableSlide,
    path: &str,
    in_place: bool,
    default_layout: &str,
    package: &mut Package<'a>,
    names: &[(String, bool)],
) -> Result<HashMap<u64, String>> {
    ensure!(
        slide.body_text_bytes() <= crate::edit::MAX_SLIDE_BODY_TEXT_BYTES,
        "slide text exceeds reader typography work budget"
    );
    ensure!(
        slide.body_glyph_count() <= crate::edit::MAX_SLIDE_GLYPHS,
        "slide text exceeds reader glyph budget"
    );
    let origin = slide.origin.get();
    let old = match origin {
        Some(o) => relations(o.deck.parts().context("no parts")?, &o.path)?,
        None => vec![],
    };
    let mut writer = Writer {
        package,
        session,
        slide,
        own: origin.map(|o| (o.deck.key(), o.path.as_str())),
        next_rel: next_id(&old),
        rels: vec![],
        next_shape: 2,
        numbers: HashMap::new(),
        used: HashSet::new(),
        owners: owners(session, slide),
        names: HashMap::new(),
        copies: Copies::new(),
        themes: HashMap::new(),
        adopted: 0,
        renumbered: HashMap::new(),
        ties: vec![],
        moved: HashMap::new(),
        authored_timing: origin.is_none(),
    };
    if let Some(o) = origin {
        writer.copies.insert(o.path.clone(), path.to_owned());
    }
    // What the slide of the file leads to. A link to a slide that is gone
    // is taken off.
    let mut dead = HashSet::new();
    let mut behind = HashSet::new();
    let layout = writer.layout(slide, default_layout)?;
    let mut has_layout = false;
    for mut rel in old {
        match role(&rel.kind) {
            "slideLayout" => {
                has_layout = true;
                rel.part = Some(layout.clone());
            }
            "notesSlide" => continue,
            "slide" if rel.part.is_some() => {
                let o = origin.context("no slide")?;
                match writer.package.place(&o.deck, &rel, &mut writer.copies)? {
                    Some(part) => rel.part = Some(part),
                    None => {
                        if writer.package.left_behind(&o.deck, &rel) {
                            behind.insert(rel.id.clone());
                        }
                        dead.insert(rel.id);
                        continue;
                    }
                }
            }
            // Comments stay in the presentation their writers are listed in.
            "comments" if origin.is_some_and(|o| !writer.package.is_base(&o.deck)) => {
                writer.package.lose(LossKind::Comments, "comments".into());
                dead.insert(rel.id);
                continue;
            }
            _ if in_place || rel.external || rel.part.is_none() => {}
            _ => {
                let o = origin.context("no slide")?;
                match writer.package.place(&o.deck, &rel, &mut writer.copies)? {
                    Some(part) => rel.part = Some(part),
                    None => {
                        dead.insert(rel.id);
                        continue;
                    }
                }
            }
        }
        writer.rels.push(rel);
    }
    if !has_layout {
        writer.relate("slideLayout", layout);
    }

    let mut apart = HashSet::new();
    let (raw, xml) = match origin {
        Some(o) => {
            let doc = writer.package.doc(&o.deck, &o.path)?;
            let raw = doc.input_text().to_owned();
            let xml = writer.slide(slide, &doc, o)?;
            let here = |n: N| writer.used.contains(&n.range().start);
            apart = doc
                .descendants()
                .filter(|n| n.tag() == "grpSp" && n.descendants().any(here))
                .map(|n| plain(n.child("nvGrpSpPr").child("cNvPr"), "id").to_owned())
                .collect();
            (Some(raw), xml)
        }
        None => (None, writer.new_slide(slide)?),
    };
    let xml = writer.attach(writer.tie(xml))?;
    if !behind.is_empty() && !behind.is_disjoint(&named(&xml)?) {
        writer.package.lose(LossKind::Links, "links".into());
    }
    writer.notes(slide, path, in_place)?;
    let xml = if raw.as_ref() != Some(&xml) || !dead.is_empty() {
        // Newly authored text ranges already use the edited paragraphs.
        if writer.authored_timing {
            writer.moved.clear();
        }
        let retimed = raw.is_some() && slide.motion.changed_effects && !writer.authored_timing;
        let (xml, lost) = clean(&xml, &dead, &writer.moved, &apart, retimed)?;
        for (kind, what) in lost {
            writer.package.lose(kind, what);
        }
        xml
    } else {
        xml
    };
    let xml = if in_place || raw.is_none() {
        xml
    } else {
        let doc = parse_text(&xml)?;
        let mut patch = Patch::new(&xml);
        comments::renew(doc.root_element(), path, &mut patch);
        patch.finish(0..xml.len())
    };
    let xml = writer.hyperlinks(xml, names)?;
    let xml = match &slide.recording {
        Some(take) => writer.recording(xml, take)?,
        None => xml,
    };
    let xml = writer.playback(xml)?;
    let xml = if writer.authored_timing {
        narrate(xml)?
    } else {
        xml
    };
    let changed = raw.as_ref() != Some(&xml);
    let mut rels = std::mem::take(&mut writer.rels);
    if changed && let Some(raw) = &raw {
        // Pictures and charts of deleted objects leave the file.
        let before = named(raw)?;
        let now = named(&xml)?;
        let (drawings, _) = drawn(&writer.package.parts, &rels);
        rels.retain(|rel| now.contains(&rel.id) || !before.contains(&rel.id));
        keep_drawn(&writer.package.parts, &drawings, &mut rels);
    }
    let remarks = rels.iter().filter(|rel| role(&rel.kind) == "comments");
    for part in remarks.filter_map(|rel| rel.part.clone()) {
        if changed || !in_place {
            let doc = parse_text(&xml)?;
            let objects = doc.descendants().filter(|n| n.tag() == "cNvPr");
            let retold = match &raw {
                Some(raw) => comments::retold(parse_text(raw)?.root_element(), doc.root_element()),
                None => HashMap::new(),
            };
            writer.package.remarks.push(Remarks {
                part,
                slide: path.to_owned(),
                copied: !in_place,
                shapes: objects.map(|n| plain(n, "id").to_owned()).collect(),
                retold,
            });
        }
    }
    if !in_place || changed {
        writer.package.write(path, xml, SLIDE_TYPE);
    }
    writer.package.set_relations(path, &rels)?;
    let zooms = slide
        .motion
        .zooms
        .iter()
        .filter_map(|z| Some((z.object, writer.numbers.get(&z.object)?.clone())))
        .collect();
    Ok(zooms)
}

/// Which object or group of a slide is the one of the file: of several, the
/// oldest, wherever it is now.
pub(super) fn owners(session: &DeckSession, slide: &EditableSlide) -> HashMap<usize, u64> {
    let mut owners = HashMap::new();
    let Some(own) = slide.origin.get() else {
        return owners;
    };
    let mut add = |deck: &Deck, path: &str, at: usize, id: u64| {
        if deck.key() == own.deck.key() && path == own.path {
            let oldest = owners.entry(at).or_insert(id);
            *oldest = id.min(*oldest);
        }
    };
    for el in &slide.elements {
        if let Some(o) = el.origin.get() {
            add(&o.deck, &o.path, o.range.start, el.id);
        }
        for id in &el.groups {
            if let Some(o) = session.group_origins.get(id) {
                add(&o.deck, &o.path, o.range.start, *id);
            }
        }
    }
    owners
}

/// Run recorded sound from the root timeline, independently of click effects.
/// After rebuilding timing, restore the autoplay of a reopened
/// narration that is no clip of its own, such as one over the clip size.
fn narrate(xml: String) -> Result<String> {
    if !xml.contains("Shara2e7 narration") {
        return Ok(xml);
    }
    let doc = parse_text(&xml)?;
    let root = doc.root_element();
    let mut patch = Patch::new(&xml);
    let id = root
        .descendants()
        .find(|n| n.tag() == "cNvPr" && n.a("name") == "Shara2e7 narration")
        .map_or("", |n| n.a("id"));
    let timed = root
        .descendants()
        .any(|n| n.tag() == "cMediaNode" && n.find("spTgt").a("spid") == id);
    if !timed && let Ok(id) = id.parse() {
        autoplay(&mut patch, root, id)?;
    }
    Ok(patch.finish(0..xml.len()))
}

fn autoplay(patch: &mut Patch, root: N, id: u32) -> Result<()> {
    let timing = root.child("timing");
    let tn = root
        .descendants()
        .filter(|n| n.tag() == "cTn")
        .filter_map(|n| n.a("id").parse::<u32>().ok())
        .max()
        .unwrap_or(1)
        .checked_add(1)
        .context("timing id overflow")?;
    let node = format!(
        r#"<p:audio isNarration="1"><p:cMediaNode vol="100000" showWhenStopped="0"><p:cTn id="{tn}" fill="hold" display="0"><p:stCondLst><p:cond delay="0"/></p:stCondLst></p:cTn><p:tgtEl><p:spTgt spid="{id}"/></p:tgtEl></p:cMediaNode></p:audio>"#
    );
    let list = timing.child("tnLst");
    let time_root = list
        .descendants()
        .find(|n| n.tag() == "cTn" && n.a("nodeType") == "tmRoot");
    if let Some(parent) = time_root {
        let children = parent.child("childTnLst");
        if children.is_element() {
            patch.append(children, &node);
        } else {
            patch.insert(
                parent,
                &["subTnLst"],
                &format!("<p:childTnLst>{node}</p:childTnLst>"),
            );
        }
    } else if list.is_element() {
        patch.append(list, &node);
    } else {
        let body = format!(
            r#"<p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst>{node}</p:childTnLst></p:cTn></p:par></p:tnLst>"#
        );
        if timing.is_element() {
            patch.insert(timing, &["bldLst", "extLst"], &body);
        } else {
            patch.insert(root, &["extLst"], &format!("<p:timing>{body}</p:timing>"));
        }
    }
    Ok(())
}

/// The relationships some XML names.
fn named(xml: &str) -> Result<HashSet<String>> {
    let doc = parse_text(xml)?;
    Ok(doc
        .descendants()
        .flat_map(|n| rel_ids(n).map(|(_, id)| id.to_owned()).collect::<Vec<_>>())
        .collect())
}

fn parse_text(xml: &str) -> Result<Document<'_>> {
    Ok(Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 100_000,
            ..Default::default()
        },
    )?)
}

/// Take away links to slides that are gone, and the animation of objects that
/// are no longer on the slide. Also tells which animations could not follow
/// their text.
fn clean(
    xml: &str,
    dead: &HashSet<String>,
    moved: &HashMap<String, Moved>,
    apart: &HashSet<String>,
    retimed: bool,
) -> Result<(String, Vec<(LossKind, String)>)> {
    let doc = parse_text(xml)?;
    let root = doc.root_element();
    let mut patch = Patch::new(xml);
    let present: HashSet<_> = root
        .descendants()
        .filter(|n| n.tag() == "cNvPr")
        .map(|n| plain(n, "id"))
        .collect();
    for n in root.descendants() {
        let lost = rel_ids(n).any(|(_, id)| dead.contains(id));
        if lost && n.tag() == "commentRel" {
            patch.remove(n.parent().filter(|n| n.tag() == "ext").unwrap_or(n));
        }
        let link = matches!(n.tag(), "hlinkClick" | "hlinkHover" | "hlinkMouseOver");
        // A connector lets go of objects that did not come along.
        let loose = matches!(n.tag(), "stCxn" | "endCxn") && !present.contains(plain(n, "id"));
        if lost && link || loose {
            patch.remove(n);
        }
    }
    let lost = timing::fit(root, moved, apart, retimed, &mut patch);
    Ok((patch.finish(0..xml.len()), lost))
}

use crate::edit::Hyperlink;

pub(crate) fn read_links(parts: &Parts, slides: &mut [EditableSlide]) -> Result<()> {
    let pres = super::parse(parts, super::PRESENTATION)?;
    let skip = matches!(
        pres.root_element().a("showSpecialPlsOnTitleSld"),
        "0" | "false"
    );
    let targets: HashMap<_, _> = slides
        .iter()
        .filter_map(|s| Some((s.origin.get()?.path.clone(), s.id)))
        .collect();
    for slide in slides {
        slide.skip_title = skip;
        let Some(o) = slide.origin.get() else {
            continue;
        };
        let doc = super::parse(parts, &o.path)?;
        let rels: HashMap<_, _> = relations(parts, &o.path)?
            .into_iter()
            .map(|r| (r.id.clone(), r))
            .collect();
        let read = |n: N| -> Option<Hyperlink> {
            let click = n.child("hlinkClick");
            if !click.is_element() {
                return None;
            }
            if let Some(jump) = click
                .a("action")
                .strip_prefix("ppaction://hlinkshowjump?jump=")
            {
                return match jump {
                    "firstslide" => Some(Hyperlink::First),
                    "lastslide" => Some(Hyperlink::Last),
                    "nextslide" => Some(Hyperlink::Next),
                    "previousslide" => Some(Hyperlink::Previous),
                    _ => None,
                };
            }
            let r = rels.get(click.a("id"))?;
            if r.external {
                Hyperlink::external(&r.target).ok()
            } else {
                targets.get(r.part.as_ref()?).copied().map(Hyperlink::Slide)
            }
        };
        let nodes: HashMap<_, _> = doc
            .descendants()
            .filter(Node::is_element)
            .map(|n| (n.range().start, n))
            .collect();
        for el in &mut slide.elements {
            let Some(origin) = el.origin.get() else {
                continue;
            };
            let Some(n) = nodes.get(&origin.range.start) else {
                continue;
            };
            if n.find("oleObj").is_element() {
                continue;
            }
            el.hyperlink = read(n.find("cNvPr"));
            if let ElementKind::Shape { paragraphs, .. } = &mut el.kind {
                for r in paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
                    if let Some(at) = r.origin.at()
                        && let Some(node) = nodes.get(&(origin.range.start + at as usize))
                    {
                        r.hyperlink = read(node.child("rPr"));
                    }
                }
                // Preserve the unedited XML fast path, including unsupported styles.
                if let Some(original) = el.origin.0.as_mut().and_then(std::sync::Arc::get_mut)
                    && let ElementKind::Shape {
                        paragraphs: old, ..
                    } = &mut original.kind
                {
                    for (was, now) in old
                        .iter_mut()
                        .flat_map(|p| &mut p.runs)
                        .zip(paragraphs.iter().flat_map(|p| &p.runs))
                    {
                        was.hyperlink.clone_from(&now.hyperlink);
                    }
                }
            }
        }
    }
    Ok(())
}

impl<'a> Writer<'a, '_> {
    fn hyperlinks(&mut self, xml: String, names: &[(String, bool)]) -> Result<String> {
        let mut objects = HashMap::new();
        for el in &self.slide.elements {
            let runs = match &el.kind {
                ElementKind::Shape { paragraphs, .. } => paragraphs
                    .iter()
                    .flat_map(|p| {
                        let breaks = crate::write::breaks_fit(p);
                        p.runs.iter().flat_map(move |r| {
                            let count = if breaks && r.origin.live.is_none() {
                                r.text.split('\n').filter(|line| !line.is_empty()).count()
                            } else {
                                usize::from(!r.text.is_empty())
                            };
                            std::iter::repeat_n(r, count)
                        })
                    })
                    .collect::<Vec<_>>(),
                _ => vec![],
            };
            if el.hyperlink.is_none() && runs.iter().all(|r| r.hyperlink.is_none()) {
                continue;
            }
            if let Some(id) = self
                .numbers
                .get(&el.id)
                .cloned()
                .or_else(|| el.origin.get().map(|o| o.number.clone()))
            {
                objects.insert(
                    id,
                    (
                        el.hyperlink.clone(),
                        runs.into_iter()
                            .map(|r| r.hyperlink.clone())
                            .collect::<Vec<_>>(),
                    ),
                );
            }
        }
        let edits: Vec<_> = self
            .slide
            .motion
            .zooms
            .iter()
            .filter(|z| z.changed)
            .filter_map(|z| Some((z, z.member?)))
            .collect();
        if objects.is_empty() && edits.is_empty() {
            return Ok(xml);
        }
        let doc = parse_text(&xml)?;
        for (tile, member) in edits {
            let Some(el) = self.slide.element(tile.object) else {
                continue;
            };
            let Some(id) = self
                .numbers
                .get(&tile.object)
                .or_else(|| el.origin.get().map(|o| &o.number))
            else {
                continue;
            };
            let Some(group) = doc.descendants().find(|n| {
                n.tag() == "grpSp" && plain(n.child("nvGrpSpPr").child("cNvPr"), "id") == id
            }) else {
                continue;
            };
            if let Some(pic) = group.descendants().filter(|n| n.tag() == "pic").nth(member) {
                objects.insert(
                    plain(pic.find("cNvPr"), "id").to_owned(),
                    (Some(Hyperlink::Slide(tile.destination)), vec![]),
                );
            }
        }
        let mut patch = Patch::new(&xml);
        let mut apply = |node: N, target: &Hyperlink, run: bool| {
            let pr = if run { node.child("rPr") } else { node };
            let old = pr.child("hlinkClick");
            let (id, action) = match target {
                Hyperlink::External(url) => {
                    if Hyperlink::external(url).is_err() {
                        return;
                    }
                    let id = if let Some(rel) = self.rels.iter().find(|r| {
                        r.external && r.target == url.as_ref() && role(&r.kind) == "hyperlink"
                    }) {
                        rel.id.clone()
                    } else {
                        let id = format!("rId{}", self.next_rel);
                        self.next_rel += 1;
                        self.rels.push(Rel {
                            id: id.clone(),
                            kind: super::package::office("hyperlink"),
                            target: url.to_string(),
                            external: true,
                            part: None,
                        });
                        id
                    };
                    (id, String::new())
                }
                Hyperlink::Slide(id) => {
                    let Some(index) = self.session.slides().iter().position(|s| s.id == *id) else {
                        if old.is_element() {
                            patch.remove(old)
                        }
                        return;
                    };
                    (
                        self.relate("slide", names[index].0.clone()),
                        "ppaction://hlinksldjump".into(),
                    )
                }
                Hyperlink::Removed => {
                    if old.is_element() {
                        patch.remove(old)
                    }
                    return;
                }
                jump => {
                    let what = match jump {
                        Hyperlink::Next => "nextslide",
                        Hyperlink::Previous => "previousslide",
                        Hyperlink::First => "firstslide",
                        _ => "lastslide",
                    };
                    (
                        String::new(),
                        format!("ppaction://hlinkshowjump?jump={what}"),
                    )
                }
            };
            if old.is_element() && old.a("id") == id && old.a("action") == action {
                return;
            }
            let action = if action.is_empty() {
                String::new()
            } else {
                format!(r#" action="{action}""#)
            };
            let tag = format!(
                r#"<a:hlinkClick xmlns:a="{NS_A}" xmlns:r="{NS_R}" r:id="{}"{action}/>"#,
                escape(&id)
            );
            if old.is_element() {
                patch.replace(old.range(), tag)
            } else if pr.is_element() {
                patch.insert(pr, &["hlinkMouseOver", "hlinkHover", "rtl", "extLst"], &tag)
            } else {
                patch.insert(
                    node,
                    &["t"],
                    &format!(r#"<a:rPr xmlns:a="{NS_A}">{tag}</a:rPr>"#),
                )
            }
        };
        for nv in doc.descendants().filter(|n| n.tag() == "cNvPr") {
            let Some((shape, runs)) = objects.get(plain(nv, "id")) else {
                continue;
            };
            if let Some(target) = shape {
                apply(nv, target, false)
            }
            if let Some(obj) = nv.parent().and_then(|n| n.parent()) {
                for (node, target) in obj
                    .child("txBody")
                    .descendants()
                    .filter(|n| {
                        matches!(n.tag(), "r" | "fld")
                            && !n.child("t").text().unwrap_or_default().is_empty()
                    })
                    .zip(runs)
                {
                    if let Some(target) = target {
                        apply(node, target, true)
                    }
                }
            }
        }
        Ok(patch.finish(0..xml.len()))
    }

    /// Tie connectors to the copies that came with them: of several copies of
    /// an object, the one that came nearest to the connector.
    fn tie(&self, mut xml: String) -> String {
        for (i, (to, when)) in self.ties.iter().enumerate() {
            let copies = self.renumbered.get(to).into_iter().flatten();
            if let Some((_, id)) = copies.min_by_key(|(at, _)| at.abs_diff(*when)) {
                xml = xml.replace(&format!("{TIE}{i}#"), id);
            }
        }
        xml
    }

    // Resolve session IDs only once all shapes (including copies and groups)
    // have their final numbers, independent of stacking order.
    fn attach(&self, xml: String) -> Result<String> {
        let links: HashMap<_, _> = self
            .slide
            .elements
            .iter()
            .filter(|el| el.origin.get().is_none())
            .filter_map(|el| Some((self.numbers.get(&el.id)?.as_str(), el.connector.as_ref()?)))
            .collect();
        if links.is_empty() {
            return Ok(xml);
        }
        let doc = parse_text(&xml)?;
        let mut patch = Patch::new(&xml);
        for nv in doc.descendants().filter(|n| n.tag() == "nvCxnSpPr") {
            let Some(link) = links.get(plain(nv.child("cNvPr"), "id")) else {
                continue;
            };
            let mut tags = String::new();
            for (tag, end) in ["stCxn", "endCxn"].into_iter().zip(link.ends) {
                let Some((id, idx)) = end else { continue };
                let Some(target) = self.slide.element(id) else {
                    continue;
                };
                let Some(number) = self
                    .numbers
                    .get(&id)
                    .map(String::as_str)
                    .or_else(|| target.origin.get().map(|o| o.number.as_str()))
                else {
                    continue;
                };
                let idx = target.joint(idx).unwrap_or(idx);
                tags.push_str(&format!(
                    r#"<a:{tag} id="{}" idx="{idx}"/>"#,
                    escape(number)
                ));
            }
            if !tags.is_empty() {
                patch.append(nv.child("cNvCxnSpPr"), &tags);
            }
        }
        Ok(patch.finish(0..xml.len()))
    }

    fn remember_copy(&mut self, el: &SlideElement) {
        if let Some(o) = el.origin.get()
            && let Some((_, number)) = self
                .renumbered
                .get(&(o.deck.key(), o.path.clone(), o.number.clone()))
                .and_then(|copies| copies.last())
        {
            self.numbers.insert(el.id, number.clone());
        }
    }

    fn relate(&mut self, what: &str, part: String) -> String {
        let known = self
            .rels
            .iter()
            .find(|rel| role(&rel.kind) == what && rel.part.as_ref() == Some(&part));
        if let Some(rel) = known {
            return rel.id.clone();
        }
        let id = format!("rId{}", self.next_rel);
        self.next_rel += 1;
        self.rels.push(link(id.clone(), what, part));
        id
    }

    fn layout(&mut self, slide: &'a EditableSlide, default: &str) -> Result<String> {
        let Some(layout) = slide.layout.get() else {
            return Ok(default.to_owned());
        };
        let rel = link(String::new(), "slideLayout", layout.path.clone());
        let placed = self
            .package
            .place(&layout.deck, &rel, &mut Copies::new())?
            .filter(|path| self.package.parts.contains_key(path));
        Ok(placed.unwrap_or_else(|| default.to_owned()))
    }

    fn recording(&mut self, xml: String, take: &crate::edit::Recording) -> Result<String> {
        let doc = parse_text(&xml)?;
        let root = doc.root_element();
        let tree = root.child("cSld").child("spTree");
        let mut patch = Patch::new(&xml);
        let mut replaced = HashSet::new();
        for pic in tree.children().filter(|n| n.tag() == "pic") {
            let nv = pic.child("nvPicPr").child("cNvPr");
            if matches!(nv.a("name"), "Shara2e7 narration" | "Shara2e7 audience") {
                replaced.insert(nv.a("id"));
                patch.remove(pic);
            }
        }
        for audio in root.descendants().filter(|n| n.tag() == "audio") {
            if replaced.contains(audio.find("spTgt").a("spid")) {
                patch.remove(audio);
            }
        }
        let path = self.package.recording(&take.wav);
        let audio = self.relate("audio", path.clone());
        let media = format!("rId{}", self.next_rel);
        self.next_rel += 1;
        let mut rel = link(media.clone(), "media", path);
        rel.kind = "http://schemas.microsoft.com/office/2007/relationships/media".into();
        self.rels.push(rel);
        let id = self.shape_id();
        let mut poster = Vec::new();
        use image::ImageEncoder;
        image::codecs::png::PngEncoder::new(&mut poster).write_image(
            &[0; 4],
            1,
            1,
            image::ExtendedColorType::Rgba8,
        )?;
        let poster = self.package.picture(&poster.into(), "png", "image/png");
        let poster = self.relate("image", poster);
        // Extension identifier for p14:media, [MS-PPTX] section 2.3.1.18.
        let mut pictures = format!(
            r#"<p:pic xmlns:a="{NS_A}" xmlns:r="{NS_R}"><p:nvPicPr><p:cNvPr id="{id}" name="Shara2e7 narration"><a:hlinkClick r:id="" action="ppaction://media"/></p:cNvPr><p:cNvPicPr/><p:nvPr><a:audioFile r:link="{audio}"/><p:extLst><p:ext uri="{{DAA4B4D4-6D71-4841-9C94-3DE7FCFB9230}}"><p14:media xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" r:embed="{media}"/></p:ext></p:extLst></p:nvPr></p:nvPicPr><p:blipFill><a:blip r:embed="{poster}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="-19050" y="0"/><a:ext cx="9525" cy="9525"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#
        );
        if let Some(screen) = &take.screen {
            let clip = self.package.picture(screen, "gif", "image/gif");
            let clip = self.relate("image", clip);
            let shape = self.shape_id();
            // The original objects remain editable beneath the recorded show.
            pictures.push_str(&format!(r#"<p:pic xmlns:a="{NS_A}" xmlns:r="{NS_R}"><p:nvPicPr><p:cNvPr id="{shape}" name="Shara2e7 audience" hidden="1"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{clip}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{}" cy="{}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,px_to_emu(self.session.width()),px_to_emu(self.session.height())));
        }
        patch.insert(tree, &["extLst"], &pictures);
        autoplay(&mut patch, root, id)?;
        Ok(patch.finish(0..xml.len()))
    }

    fn shape_id(&mut self) -> u32 {
        let id = self.next_shape;
        self.next_shape += 1;
        id
    }

    fn background(&mut self, slide: &EditableSlide) -> Result<String> {
        use crate::edit::{Background, Ink, PATTERNS, PictureMode};
        let fill = match &slide.background_fill {
            None | Some(Background::Solid(_)) => return Ok(background(slide.background)),
            Some(gradient @ (Background::Linear { .. } | Background::Radial { .. })) => {
                gradient.gradient_xml().context("missing gradient")?
            }
            Some(Background::Pattern {
                preset,
                foreground,
                background,
            }) => format!(
                r#"<a:pattFill prst="{}"><a:fgClr>{}</a:fgClr><a:bgClr>{}</a:bgClr></a:pattFill>"#,
                PATTERNS[*preset],
                Ink::Rgb(*foreground).xml(),
                Ink::Rgb(*background).xml()
            ),
            Some(Background::Picture {
                format,
                bytes,
                opacity,
                mode,
            }) => {
                let alpha = (u32::from(*opacity) * 100000 + 127) / 255;
                let blip = self.embedded_blip(
                    bytes,
                    *format,
                    format!(r#"<a:alphaModFix amt="{alpha}"/>"#),
                )?;
                let crop = match mode {
                    PictureMode::Fill([l, t, r, b]) => {
                        format!(r#"<a:srcRect l="{l}" t="{t}" r="{r}" b="{b}"/>"#)
                    }
                    _ => String::new(),
                };
                let fit = if *mode == PictureMode::Tile {
                    "<a:tile/>"
                } else {
                    "<a:stretch><a:fillRect/></a:stretch>"
                };
                format!("<a:blipFill>{blip}{crop}{fit}</a:blipFill>")
            }
        };
        Ok(format!(
            r#"<p:bg xmlns:a="{NS_A}" xmlns:r="{NS_R}"><p:bgPr>{fill}<a:effectLst/></p:bgPr></p:bg>"#
        ))
    }

    fn new_slide(&mut self, slide: &'a EditableSlide) -> Result<String> {
        self.names = [("a", NS_A), ("r", NS_R), ("p", NS_P)]
            .map(|(prefix, uri)| (Some(prefix.to_owned()), uri.to_owned()))
            .into();
        let master = if slide.hide_master_graphics {
            r#" showMasterSp="0""#
        } else {
            ""
        };
        let show = if slide.hidden { r#" show="0""# } else { "" };
        let mut s = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:sld xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"{show}{master}><p:cSld>"#
        );
        // A slide with the background of its layout follows the layout.
        let layout = slide.layout.get();
        if layout.is_none() || !slide.inherits_background {
            s.push_str(&self.background(slide)?);
        }
        s.push_str(
            r#"<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#,
        );
        for piece in self.level(&slide.elements, 0, &[])? {
            s.push_str(&piece.xml);
        }
        s.push_str("</p:spTree></p:cSld>");
        s.push_str(&super::show::transition_xml(slide));
        s.push_str(&super::show::effects_xml(slide, &self.numbers));
        // Paragraphs and tables already convey most slide directions.
        // A picture-only RTL slide, for example, needs the extension.
        if let Some(rtl) = slide.layout_rtl
            && rtl != slide.content_rtl()
        {
            s.push_str(&format!(
                "<p:extLst>{}</p:extLst>",
                direction_extension(rtl)
            ));
        }
        s.push_str("</p:sld>");
        Ok(s)
    }

    fn slide(
        &mut self,
        slide: &'a EditableSlide,
        doc: &Document<'a>,
        origin: &'a super::SlideOrigin,
    ) -> Result<String> {
        let text = doc.input_text();
        let root = doc.root_element();
        self.names = root
            .namespaces()
            .map(|ns| (ns.name().map(str::to_owned), ns.uri().to_owned()))
            .collect();
        self.next_shape = root
            .descendants()
            .filter(|n| n.tag() == "cNvPr")
            .filter_map(|n| plain(n, "id").parse::<u32>().ok())
            .filter(|id| *id < u32::MAX / 2)
            .max()
            .unwrap_or(1)
            + 1;
        let mut patch = Patch::new(text);
        let content = root.child("cSld");
        let tree = content.child("spTree");
        ensure!(tree.is_element(), "missing slide artwork");
        // Existing objects can use a different prefix. New objects and
        // edits to backgrounds or transitions use the standard one.
        if !self.names.contains_key(&Some("p".into())) {
            patch.declare(root, Some("p"), NS_P);
        }

        if slide.hidden != origin.hidden {
            patch.attr(root, "show", slide.hidden.then_some("0"));
        }
        if slide.hide_master_graphics != origin.hide_master_graphics {
            patch.attr(
                root,
                "showMasterSp",
                slide.hide_master_graphics.then_some("0"),
            );
            if content.attribute("showMasterSp").is_some() {
                patch.attr(content, "showMasterSp", None);
            }
        }
        if !slide.inherits_background
            && (slide.background != origin.background
                || slide.background_fill != origin.background_fill)
        {
            if !self.names.contains_key(&Some("a".into())) {
                patch.declare(root, Some("a"), NS_A);
            }
            let xml = self.background(slide)?;
            let old = content.child("bg");
            if old.is_element() {
                patch.replace(old.range(), xml);
            } else {
                patch.before(tree, &xml);
            }
        }
        let old: Vec<N> = tree
            .children()
            .filter(|n| n.is_element() && !matches!(n.tag(), "nvGrpSpPr" | "grpSpPr" | "extLst"))
            .collect();
        let pieces = self.level(&slide.elements, 0, &[])?;
        let same = pieces.len() == old.len()
            && pieces
                .iter()
                .zip(&old)
                .all(|(piece, n)| piece.same == Some(n.range().start));
        if !same {
            if pieces.len() == old.len() {
                // Leave comments and whitespace between objects in place.
                for (piece, node) in pieces.into_iter().zip(&old) {
                    if piece.same != Some(node.range().start) {
                        patch.replace(node.range(), piece.xml);
                    }
                }
            } else {
                let xml: String = pieces.into_iter().map(|piece| piece.xml).collect();
                match (old.first(), old.last()) {
                    (Some(first), Some(last)) => {
                        patch.replace(first.range().start..last.range().end, xml);
                    }
                    _ => patch.insert(tree, &["extLst"], &xml),
                }
            }
            if !self.names.contains_key(&Some("r".into())) {
                patch.declare(root, Some("r"), NS_R);
            }
            if !self.names.contains_key(&Some("a".into())) {
                patch.declare(root, Some("a"), NS_A);
            }
        }
        let change = super::show::patch_motion(&mut patch, root, slide, &self.numbers);
        self.authored_timing = change != super::show::TimingChange::Kept;
        if change == super::show::TimingChange::Rebuilt {
            self.package.lose(LossKind::Animations, "timing".into());
        }
        if let Some(rtl) = slide.layout_rtl
            && Some(rtl) != super::layout_direction(root)
        {
            let list = root.child("extLst");
            if let Some(marker) = list
                .children()
                .flat_map(|ext| ext.children())
                .find(|n| n.has_tag_name((super::DIRECTION_NS, "layoutDirection")))
            {
                if rtl != slide.content_rtl() {
                    patch.attr(marker, "rtl", Some(if rtl { "1" } else { "0" }));
                } else if list.children().filter(Node::is_element).count() == 1 {
                    patch.remove(list);
                } else if let Some(ext) = marker.parent() {
                    patch.remove(ext);
                }
            } else if rtl != slide.content_rtl() {
                if list.is_element() {
                    patch.append(list, &direction_extension(rtl));
                } else {
                    patch.append(
                        root,
                        &format!("<p:extLst>{}</p:extLst>", direction_extension(rtl)),
                    );
                }
            }
        }
        Ok(patch.finish(0..text.len()))
    }

    /// The objects of a slide or a group, groups in one piece.
    fn level(
        &mut self,
        elements: &'a [SlideElement],
        depth: usize,
        parents: &[Placement],
    ) -> Result<Vec<Piece>> {
        let mut pieces = vec![];
        let mut i = 0;
        while i < elements.len() {
            if self.slide.hide_master_graphics
                && elements[i].odp_node == Some(crate::odp::Object::Master)
            {
                i += 1;
                continue;
            }
            let Some(group) = elements[i].groups.get(depth) else {
                pieces.push(self.element(&elements[i], parents)?);
                i += 1;
                continue;
            };
            let count = elements[i..]
                .iter()
                .take_while(|el| el.groups.get(depth) == Some(group))
                .count();
            pieces.push(self.group(&elements[i..i + count], *group, depth, parents)?);
            i += count;
        }
        Ok(pieces)
    }

    fn is_own(&self, deck: &Deck, path: &str, range: &Range<usize>, id: u64) -> bool {
        self.own == Some((deck.key(), path))
            && self.owners.get(&range.start) == Some(&id)
            && !self.used.contains(&range.start)
    }

    fn group(
        &mut self,
        members: &'a [SlideElement],
        id: u64,
        depth: usize,
        parents: &[Placement],
    ) -> Result<Piece> {
        let session = self.session;
        let Some(origin) = session.group_origins.get(&id) else {
            let xml = self.group_shell(members, depth, parents);
            return self.fill_group(members, depth, xml, parents);
        };
        // Nothing in it was edited, added or taken away.
        let same = depth == 0
            && members.len() == origin.members.len()
            && members.iter().zip(&origin.members).all(|(el, (at, deep))| {
                el.origin.get().is_some_and(|o| {
                    o.deck.key() == origin.deck.key()
                        && o.path == origin.path
                        && o.range.start == *at
                        && el.groups.len() == depth + 1 + deep
                        && el.groups[depth + 1..].iter().all(|inner| {
                            let inner = session.group_origins.get(inner);
                            inner.is_some_and(|inner| {
                                inner.deck.key() == origin.deck.key() && inner.path == origin.path
                            })
                        })
                        && !el.group_info[depth..].iter().any(|info| info.edited)
                        && unchanged(el, o)
                        && el.new_joints(self.slide) == [None; 2]
                })
            });
        let deck = &origin.deck;
        let doc = self.package.doc(deck, &origin.path)?;
        let own = self.is_own(&origin.deck, &origin.path, &origin.range, id);
        // Copies among its objects need numbers of their own.
        let all_own = own
            && members.iter().all(|el| {
                let groups = el.groups[depth + 1..].iter();
                let mut groups = groups.filter_map(|id| Some((id, session.group_origins.get(id)?)));
                let object = el.origin.get();
                object.is_some_and(|o| self.is_own(&o.deck, &o.path, &o.range, el.id))
                    && groups.all(|(id, o)| self.is_own(&o.deck, &o.path, &o.range, *id))
            });
        if same && (all_own || !own) {
            let raw = doc.input_text()[origin.range.clone()].to_owned();
            if own {
                self.used.insert(origin.range.start);
                for (at, _) in &origin.members {
                    self.used.insert(*at);
                }
                return self.stay(raw, deck, origin.range.start);
            }
            let look = members.iter().any(|el| el.keep_look);
            let xml = self.adopt(&raw, &doc, deck, &origin.path, &origin.range, (look, false))?;
            for el in members {
                self.remember_copy(el);
            }
            return Ok(Piece { xml, same: None });
        }
        let node = content::at(doc.root(), &origin.range)?;
        let mut around = parents.to_vec();
        let mut offset = None;
        if let Some(mut transform) = Placement::of(node).flatten() {
            // Moving the entire group changes its origin, including the
            // selection frame PowerPoint draws around the children.
            if depth == 0
                && let Some((dx, dy)) = translation(members)
            {
                transform.translate(dx, dy);
                offset = Some((dx, dy));
            }
            around.push(transform);
        }
        let shell = regroup(&doc, origin, offset, &members[0].group_info[depth])?;
        let shell = if own {
            self.used.insert(origin.range.start);
            shell
        } else {
            self.adopt(
                &shell,
                &doc,
                deck,
                &origin.path,
                &origin.range,
                (false, false),
            )?
        };
        self.fill_group(members, depth, shell, &around)
    }

    fn fill_group(
        &mut self,
        members: &'a [SlideElement],
        depth: usize,
        shell: String,
        parents: &[Placement],
    ) -> Result<Piece> {
        let pieces = self.level(members, depth + 1, parents)?;
        let inside: String = pieces.into_iter().map(|piece| piece.xml).collect();
        Ok(Piece {
            xml: shell.replacen(MEMBERS, &inside, 1),
            same: None,
        })
    }

    fn group_shell(
        &mut self,
        members: &[SlideElement],
        depth: usize,
        parents: &[Placement],
    ) -> String {
        let nv = members[0].group_info[depth].xml(self.shape_id(), "Group");
        let [x, y, w, h] = if parents.is_empty() {
            frame(members)
        } else {
            let mut local = members.to_vec();
            for el in &mut local {
                (el.bounds, el.rotation_deg, el.flip) = local_place(el, parents);
            }
            frame(&local)
        };
        format!(
            r#"<p:grpSp><p:nvGrpSpPr>{nv}<p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/><a:chOff x="{x}" y="{y}"/><a:chExt cx="{w}" cy="{h}"/></a:xfrm></p:grpSpPr>{MEMBERS}</p:grpSp>"#
        )
    }

    /// An object on its own, or in a group that was edited.
    fn element(&mut self, el: &'a SlideElement, parents: &[Placement]) -> Result<Piece> {
        let Some(origin) = el.origin.get() else {
            if parents.is_empty() {
                return self.new_element(el);
            }
            let mut local = el.clone();
            (local.bounds, local.rotation_deg, local.flip) = local_place(el, parents);
            return self.new_element(&local);
        };
        let doc = self.package.doc(&origin.deck, &origin.path)?;
        let text = doc.input_text();
        // A title or list that was put into a group is an ordinary text box.
        let replaced_number = origin.number_slot && el.footer.is_none();
        let applied = el.binding.as_ref().filter(|b| b.changed);
        let detached = applied.is_some_and(|b| b.detached)
            || replaced_number
            || (origin.placeholder && !origin.inside && !el.groups.is_empty());
        let own = self.is_own(&origin.deck, &origin.path, &origin.range, el.id);
        let loose = origin.placeholder && (detached || (!own && applied.is_none()));
        let object = content::at(doc.root(), &origin.range)?;
        // Avoid an inverse transform and EMU rounding for a text or paint
        // change when the child still has its original coordinate system.
        let original_frame = object
            .ancestors()
            .skip(1)
            .filter(|n| n.tag() == "grpSp")
            .filter_map(|n| Placement::of(n).flatten())
            .eq(parents.iter().rev().copied());
        let place = loose
            || !original_frame
            || (!parents.is_empty()
                && (el.bounds, el.rotation_deg, el.flip)
                    != (origin.bounds, origin.rotation_deg, origin.flip));
        // On its own slide, it has the look of the slide anyway.
        let joints = el.new_joints(self.slide);
        if own && !place && unchanged(el, origin) && joints == [None; 2] {
            self.used.insert(origin.range.start);
            let xml = text[origin.range.clone()].to_owned();
            return self.stay(xml, &origin.deck, origin.range.start);
        }
        let spell = Spell {
            local: (place && !parents.is_empty()).then(|| local_place(el, parents)),
            place,
            // Preserve list levels and paragraph direction inherited from the old master.
            text: loose
                || (own && applied.is_some() && matches!(el.kind, ElementKind::Shape { .. }))
                || (!own && el.keep_look),
            paint: loose,
            free: replaced_number || (own && detached),
        };
        let size = spell.local.map_or(el.bounds, |(bounds, ..)| bounds);
        let worn = if loose && object.child("txBody").is_element() {
            let parts = origin.deck.parts().context("no parts")?;
            Some(crate::ppt::worn(parts, &origin.path, object, el, origin)?)
        } else {
            None
        };
        for kind in worn.iter().flat_map(|worn| &worn.lost) {
            self.package.lose(*kind, format!("style {}", el.id));
        }
        let (mut xml, lost) =
            content::write(text, object, origin, el, spell, worn.as_ref(), joints)?;
        for (kind, count) in lost.into_iter().filter(|(_, count)| *count > 0) {
            let what = format!("text {} {count}", el.id);
            self.package.lose(kind, what);
        }
        if own {
            self.used.insert(origin.range.start);
            if let (
                ElementKind::Shape { paragraphs, .. },
                ElementKind::Shape {
                    paragraphs: old, ..
                },
            ) = (&el.kind, &origin.kind)
            {
                let id = plain(object.child("nvSpPr").child("cNvPr"), "id");
                self.moved
                    .insert(id.to_owned(), Moved::between(old, paragraphs));
            }
            xml = self.package.dress_tables(xml, &origin.deck, None)?;
        } else {
            xml = self.adopt(
                &xml,
                &doc,
                &origin.deck,
                &origin.path,
                &origin.range,
                (el.keep_look, applied.is_some() && !detached),
            )?;
            self.remember_copy(el);
        }
        if let ElementKind::Chart(chart) = &el.kind
            && el.kind != origin.kind
        {
            xml = self.chart(chart, &xml)?;
        }
        if let ElementKind::SmartArt(art) = &el.kind
            && xml.contains(crate::chart::FRAME_DATA)
        {
            let keep = match &origin.kind {
                ElementKind::SmartArt(old) => self.old_looks(art, old, object, origin, own)?,
                _ => Default::default(),
            };
            xml = self.smart_art(art, &xml, size, keep)?;
        }
        if xml.contains(NEW_PICTURE)
            && let ElementKind::Image { bytes, format, .. } = &el.kind
        {
            let blip = self.blip(el, bytes, *format)?;
            xml = xml.replace(NEW_PICTURE, &blip);
        }
        self.decorate_xml(&mut xml, el, Some(object))?;
        Ok(Piece { xml, same: None })
    }

    /// An object nobody changed, on its own slide.
    fn stay(&mut self, raw: String, deck: &'a Deck, at: usize) -> Result<Piece> {
        let xml = self.package.dress_tables(raw.clone(), deck, None)?;
        let same = (xml == raw).then_some(at);
        Ok(Piece { xml, same })
    }

    fn picture(
        &mut self,
        bytes: &std::sync::Arc<[u8]>,
        format: crate::edit::ImageFormat,
    ) -> String {
        let part = self
            .package
            .picture(bytes, format.extension(), format.media_type());
        self.relate("image", part)
    }

    // Run after adoption so a replacement picture belongs to this slide,
    // and after geometry/text edits so their patches cannot overlap ours.
    fn decorate_xml(
        &mut self,
        xml: &mut String,
        el: &SlideElement,
        source: Option<N>,
    ) -> Result<()> {
        let look = &el.appearance;
        if *look == Default::default() {
            return Ok(());
        }
        let mut wrapper = format!(r#"<x xmlns:a="{NS_A}" xmlns:p="{NS_P}" xmlns:r="{NS_R}""#);
        if let Some(parent) = source.and_then(|s| s.parent()) {
            for ns in parent.namespaces() {
                if let Some(prefix) = ns.name().filter(|p| !matches!(*p, "xml" | "a" | "p" | "r")) {
                    wrapper.push_str(&format!(r#" xmlns:{prefix}="{}""#, escape(ns.uri())));
                }
            }
        }
        if let Some(fx) = &look.original_fx {
            let wrapped = format!("{wrapper}>{xml}</x>");
            let doc = parse_text(&wrapped)?;
            let object = doc
                .root_element()
                .children()
                .find(Node::is_element)
                .context("missing object")?;
            *xml = content::restore_effects(&wrapped, object, fx);
        }
        let wrapped = format!("{wrapper}>{xml}</x>");
        let doc = parse_text(&wrapped)?;
        let object = doc
            .root_element()
            .children()
            .find(Node::is_element)
            .context("missing shape")?;
        let picture = match &look.fill {
            Some(crate::edit::Brush::Picture(format, bytes, opacity, _)) => {
                let alpha = (u32::from(*opacity) * 100000 + 127) / 255;
                let fx = format!(r#"<a:alphaModFix amt="{alpha}"/>"#);
                Some(self.embedded_blip(bytes, *format, fx)?)
            }
            _ => None,
        };
        *xml = content::decorate(&wrapped, object, look, picture.as_deref())?;
        Ok(())
    }

    fn blip(
        &mut self,
        el: &SlideElement,
        bytes: &std::sync::Arc<[u8]>,
        format: crate::edit::ImageFormat,
    ) -> Result<String> {
        let ElementKind::Image { effects, .. } = el.kind else {
            anyhow::bail!("not a picture")
        };
        self.embedded_blip(bytes, format, crate::write::picture_fx(effects))
    }

    /// Keep the source and provide a PNG for applications without this decoder.
    fn embedded_blip(
        &mut self,
        bytes: &std::sync::Arc<[u8]>,
        format: crate::edit::ImageFormat,
        mut fx: String,
    ) -> Result<String> {
        use crate::edit::ImageFormat;
        let original = self.picture(bytes, format);
        let rid = if matches!(format, ImageFormat::Svg | ImageFormat::WebP) {
            let img = format.decode(bytes)?;
            let mut png = std::io::Cursor::new(Vec::new());
            let preview = if img.width().max(img.height()) > 1400 {
                img.thumbnail(1400, 1400)
            } else {
                img
            };
            preview.write_to(&mut png, image::ImageFormat::Png)?;
            if format == ImageFormat::Svg {
                fx.push_str(&format!(r#"<a:extLst><a:ext uri="{{96DAC541-7B7A-43D3-8B79-37D633B846F1}}"><asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="{original}"/></a:ext></a:extLst>"#));
            } else {
                fx.push_str(&format!(r#"<a:extLst><a:ext uri="{{E1846719-3865-45D4-B217-01D672CD95EC}}"><s:webpBlip xmlns:s="urn:shara2e7:image" r:embed="{original}"/></a:ext></a:extLst>"#));
            }
            self.picture(&png.into_inner().into(), ImageFormat::Png)
        } else {
            original
        };
        Ok(if fx.is_empty() {
            format!(r#"<a:blip r:embed="{rid}"/>"#)
        } else {
            format!(r#"<a:blip r:embed="{rid}">{fx}</a:blip>"#)
        })
    }

    /// The layout, style and colors a diagram had, for as long as it has the
    /// same layout. The old picture goes.
    fn old_looks(
        &mut self,
        art: &crate::diagram::SmartArt,
        old: &crate::diagram::SmartArt,
        object: N,
        origin: &'a super::ElementOrigin,
        own: bool,
    ) -> Result<Looks> {
        let parts = origin.deck.parts().context("no parts")?;
        let rels = relations(parts, &origin.path)?;
        let ids = object.find("relIds");
        let find = |key: &str| rels.iter().find(|rel| rel.id == ids.a(key));
        if own
            && let Some(data) = find("dm").and_then(|rel| rel.part.as_deref())
            && let Some(text) = parts.get(data).and_then(|b| std::str::from_utf8(b).ok())
        {
            let doc = parse_text(text)?;
            let id = crate::diagram::drawing_id(doc.root_element());
            self.rels
                .retain(|rel| rel.id != id || role(&rel.kind) != "diagramDrawing");
        }
        if art.layout != old.layout {
            return Ok(Default::default());
        }
        let mut bring = |rel: &Rel| {
            anyhow::Ok(if own {
                Some(rel.id.clone())
            } else {
                self.bring(&origin.deck, rel, &mut Copies::new())?
            })
        };
        let mut looks = Looks::default();
        if let Some(rel) = find("lo") {
            looks.layout = bring(rel)?;
        }
        for (look, key) in [(&mut looks.style, "qs"), (&mut looks.colors, "cs")] {
            // The outline has to name what is in the part, which can be anybody's own.
            let Some(rel) = find(key) else { continue };
            let part = rel.part.as_ref().and_then(|part| parts.get(part));
            if let Some(name) = part.and_then(|xml| Look::read(xml)) {
                *look = bring(rel)?.map(|id| (id, name));
            }
        }
        Ok(looks)
    }

    /// The frame of a diagram with the parts it needs: its outline, how it is
    /// laid out, and a picture for programs that can't do that.
    fn smart_art(
        &mut self,
        art: &crate::diagram::SmartArt,
        frame: &str,
        size: crate::Box2,
        looks: Looks,
    ) -> Result<String> {
        use crate::diagram::{colors_xml, style_xml};
        art.validate()?;
        const OFFICE: &str = "application/vnd.openxmlformats-officedocument.drawingml";
        let mut part = |name: &str, xml: String, content: &str, role: &str| {
            let path = self.package.free(&format!("ppt/diagrams/{name}1.xml"));
            self.package.write(&path, xml, content);
            self.relate(role, path)
        };
        let drawing = part(
            "drawing",
            art.drawing_xml(size.w, size.h),
            "application/vnd.ms-office.drawingml.diagramDrawing+xml",
            "diagramDrawing",
        );
        let layout = looks.layout.unwrap_or_else(|| {
            let content = format!("{OFFICE}.diagramLayout+xml");
            part("layout", art.layout_xml(), &content, "diagramLayout")
        });
        let (style, style_name) = looks.style.unwrap_or_else(|| {
            let content = format!("{OFFICE}.diagramStyle+xml");
            let id = part("quickStyle", style_xml(), &content, "diagramQuickStyle");
            (id, Look::style())
        });
        let (colors, colors_name) = looks.colors.unwrap_or_else(|| {
            let content = format!("{OFFICE}.diagramColors+xml");
            let id = part("colors", colors_xml(), &content, "diagramColors");
            (id, Look::colors())
        });
        let data = part(
            "data",
            art.data_xml(&drawing, &style_name, &colors_name),
            &format!("{OFFICE}.diagramData+xml"),
            "diagramData",
        );
        let ids = format!(
            r#"<a:graphicData uri="{uri}"><dgm:relIds xmlns:dgm="{uri}" xmlns:r="{NS_R}" r:dm="{data}" r:lo="{layout}" r:qs="{style}" r:cs="{colors}"/></a:graphicData>"#,
            uri = crate::diagram::NS
        );
        Ok(frame.replacen(crate::chart::FRAME_DATA, &ids, 1))
    }

    /// The slide has the relationship to the picture of a diagram, but only
    /// the outline says which one it is. A copy needs both.
    fn bring_drawing(
        &mut self,
        deck: &'a Deck,
        rels: &[Rel],
        outline: &str,
        copies: &mut Copies,
    ) -> Result<()> {
        let parts = deck.parts().context("no parts")?;
        let Some(data) = rels
            .iter()
            .find(|rel| rel.id == outline)
            .and_then(|rel| rel.part.as_deref())
        else {
            return Ok(());
        };
        let Some(text) = parts.get(data).and_then(|b| std::str::from_utf8(b).ok()) else {
            return Ok(());
        };
        let Ok(doc) = parse_text(text) else {
            return Ok(());
        };
        let Some(node) = doc.descendants().find(|n| n.tag() == "dataModelExt") else {
            return Ok(());
        };
        let id = node.a("relId");
        let Some(rel) = rels
            .iter()
            .find(|rel| rel.id == id && role(&rel.kind) == "diagramDrawing")
        else {
            return Ok(());
        };
        if let Some(new) = self.bring(deck, rel, copies)?
            && new != id
            && let Some(copy) = copies.get(data)
        {
            let mut patch = Patch::new(text);
            patch.attr(node, "relId", Some(&new));
            let xml = patch.finish(0..text.len());
            self.package
                .parts
                .insert(copy.clone(), xml.into_bytes().into());
        }
        Ok(())
    }

    /// The frame of a chart with the parts it needs. The newer families also
    /// get a chart that every program can show.
    fn chart(&mut self, chart: &crate::chart::Chart, frame: &str) -> Result<String> {
        use crate::chart::{CONTENT, Chart, FRAME_DATA};
        chart.validate()?;
        let sheet = self.package.workbook(chart.workbook()?);
        let mut part = |name: &str, xml: String, content: &str, role: &str| {
            let path = self.package.free(name);
            self.package.write(&path, xml, content);
            self.package
                .set_relations(&path, &[link("rId1".into(), "package", sheet.clone())])?;
            let id = self.relate(role, path);
            anyhow::Ok(id)
        };
        let modern = chart.kind.modern();
        let older = if modern {
            chart.older().office_xml()
        } else {
            chart.office_xml()
        };
        let id = part(
            "ppt/charts/chart1.xml",
            older,
            "application/vnd.openxmlformats-officedocument.drawingml.chart+xml",
            "chart",
        )?;
        let older = Chart::reference(&id, false);
        if !modern {
            let data = Chart::graphic(&older, false);
            return Ok(frame.replacen(FRAME_DATA, &data, 1));
        }
        let id = part(
            "ppt/charts/chartEx1.xml",
            chart.modern_xml(),
            CONTENT,
            "chartEx",
        )?;
        let newer = Chart::reference(&id, true);
        Ok(Chart::choice(chart.kind, frame, &newer, &older))
    }
    fn new_element(&mut self, el: &SlideElement) -> Result<Piece> {
        let picture = match &el.kind {
            ElementKind::Image { bytes, format, .. } => Some(self.blip(el, bytes, *format)?),
            _ => None,
        };
        let id = self.shape_id();
        self.numbers.insert(el.id, id.to_string());
        if let Some([stroke]) = el.ink.as_deref() {
            let path = self.package.free("ppt/ink/ink1.xml");
            self.package
                .write(&path, stroke.inkml(), "application/inkml+xml");
            let rel = self.relate("customXml", path);
            return Ok(Piece {
                xml: el.ink_object(id, &rel),
                same: None,
            });
        }
        let mut xml = String::new();
        crate::write::append_element_xml(&mut xml, &mut 0, id as usize, el, picture.as_deref())?;
        match &el.kind {
            ElementKind::Chart(chart) => xml = self.chart(chart, &xml)?,
            ElementKind::SmartArt(art) => {
                xml = self.smart_art(art, &xml, el.bounds, Default::default())?;
            }
            _ => {}
        }
        self.decorate_xml(&mut xml, el, None)?;
        Ok(Piece { xml, same: None })
    }

    /// Make an object of another slide one of this slide: with numbers that
    /// are free here, and with the pictures and charts it leads to.
    fn adopt(
        &mut self,
        xml: &str,
        from: &Document<'a>,
        deck: &'a Deck,
        path: &str,
        range: &Range<usize>,
        (look, keep_slot): (bool, bool),
    ) -> Result<String> {
        let place = content::at(from.root(), range)?;
        let around = place.parent().context("no slide")?;
        let mut open = String::from("<x");
        for ns in around.namespaces() {
            match ns.name() {
                Some("xml") => {}
                Some(name) => open.push_str(&format!(r#" xmlns:{name}="{}""#, escape(ns.uri()))),
                None => open.push_str(&format!(r#" xmlns="{}""#, escape(ns.uri()))),
            }
        }
        open.push('>');
        let wrapped = format!("{open}{xml}</x>");
        let doc = parse_text(&wrapped)?;
        let object = doc
            .root_element()
            .children()
            .find(Node::is_element)
            .context("empty object")?;
        let mut patch = Patch::new(&wrapped);

        for ns in around.namespaces() {
            let name = ns.name().map(str::to_owned);
            let here = self.names.get(&name).map(String::as_str);
            let known = here == Some(ns.uri()) || name.as_deref() == Some("xml");
            let used = match &name {
                Some(name) => {
                    xml.contains(&format!("{name}:"))
                        || xml.contains("Requires=") && xml.contains(name.as_str())
                }
                None => true,
            };
            let declared =
                wrapped[object.range()]
                    .split('>')
                    .next()
                    .is_some_and(|tag| match &name {
                        Some(name) => tag.contains(&format!("xmlns:{name}=")),
                        None => tag.contains("xmlns="),
                    });
            if !known && used && !declared {
                patch.declare(object, name.as_deref(), ns.uri());
            }
        }

        let mut ids: HashMap<&str, String> = HashMap::new();
        for n in object.descendants().filter(|n| n.tag() == "cNvPr") {
            let id = ids
                .entry(plain(n, "id"))
                .or_insert_with(|| self.shape_id().to_string());
            patch.attr(n, "id", Some(id));
        }
        for n in object.descendants() {
            match n.tag() {
                "stCxn" | "endCxn" => {
                    let tie = format!("{TIE}{}#", self.ties.len());
                    patch.attr(n, "id", Some(&tie));
                    let to = (deck.key(), path.to_owned(), plain(n, "id").to_owned());
                    self.ties.push((to, self.adopted));
                }
                "ph" if !keep_slot && crate::edit::footer::Slot::read(n.a("type")).is_none() => {
                    patch.remove(n)
                }
                _ => {}
            }
        }
        // On another slide it comes without its animation. A copy beside the
        // original takes nothing away from it.
        if self.own != Some((deck.key(), path)) && timing::animated(from.root_element(), &ids) {
            self.package
                .lose(LossKind::Animations, format!("object {}", self.adopted));
        }
        for (old, new) in ids {
            self.renumbered
                .entry((deck.key(), path.to_owned(), old.to_owned()))
                .or_default()
                .push((self.adopted, new));
        }
        self.adopted += 1;

        let rels = relations(deck.parts().context("no parts")?, path)?;
        // Each copy has its own chart. A link to its slide leads to this one.
        let mut copies = Copies::new();
        if self.own == Some((deck.key(), path))
            && let Some(here) = self.copies.get(path)
        {
            copies.insert(path.to_owned(), here.clone());
        }
        for n in object.descendants() {
            for (range, id) in rel_ids(n) {
                let Some(rel) = rels.iter().find(|rel| rel.id == id) else {
                    continue;
                };
                match self.bring(deck, rel, &mut copies)? {
                    Some(id) => patch.replace(range, id),
                    None if n.tag().starts_with("hlink") => patch.remove(n),
                    None => {}
                }
            }
        }
        if let Some(ids) = object.descendants().find(|n| n.tag() == "relIds") {
            self.bring_drawing(deck, &rels, ids.a("dm"), &mut copies)?;
        }
        if look {
            let themed = self.theme(deck, path)?;
            recolor(&mut patch, object, &themed.theme);
            super::worn::keep_theme_lines(&mut patch, object, &themed.lines, &themed.theme)?;
            let xml = patch.finish(object.range());
            let theme = Some((path, &themed.theme));
            return self.package.dress_tables(xml, deck, theme);
        }
        let xml = patch.finish(object.range());
        self.package.dress_tables(xml, deck, None)
    }

    fn bring(&mut self, deck: &'a Deck, rel: &Rel, copies: &mut Copies) -> Result<Option<String>> {
        let part = if rel.part.is_some() {
            match self.package.place(deck, rel, copies)? {
                Some(part) => Some(part),
                None => {
                    if self.package.left_behind(deck, rel) {
                        self.package.lose(LossKind::Links, "links".into());
                    }
                    return Ok(None);
                }
            }
        } else {
            None
        };
        let known = self.rels.iter().find(|known| {
            known.kind == rel.kind
                && known.external == rel.external
                && known.part == part
                && (part.is_some() || known.target == rel.target)
        });
        if let Some(known) = known {
            return Ok(Some(known.id.clone()));
        }
        let id = format!("rId{}", self.next_rel);
        self.next_rel += 1;
        self.rels.push(Rel {
            id: id.clone(),
            part,
            ..rel.clone()
        });
        Ok(Some(id))
    }

    fn theme(&mut self, deck: &Deck, path: &str) -> Result<Rc<Themed>> {
        let key = (deck.key(), path.to_owned());
        if let Some(themed) = self.themes.get(&key) {
            return Ok(themed.clone());
        }
        let parts = deck.parts().context("no parts")?;
        let themed = Rc::new(Themed {
            theme: crate::ppt::theme_of(parts, path)?,
            lines: crate::ppt::theme_lines(parts, path)?,
        });
        self.themes.insert(key, themed.clone());
        Ok(themed)
    }

    fn notes(&mut self, slide: &'a EditableSlide, path: &str, in_place: bool) -> Result<()> {
        let old = match slide.origin.get() {
            Some(o) => {
                let parts = o.deck.parts().context("no parts")?;
                relations(parts, &o.path)?
                    .into_iter()
                    .find(|rel| role(&rel.kind) == "notesSlide")
                    .map(|rel| {
                        let there = rel.part.as_ref().is_some_and(|p| parts.contains_key(p));
                        (o, rel, there)
                    })
            }
            None => None,
        };
        let (origin, mut rel) = match old {
            Some((origin, rel, true)) => (origin, rel),
            _ if !slide.notes.is_empty() => return self.new_notes(slide, path),
            // The file never had the notes this leads to: leave it as it was.
            Some((_, rel, false)) if in_place => {
                self.rels.push(rel);
                return Ok(());
            }
            _ => return Ok(()),
        };
        let from = rel.part.clone().context("no notes")?;
        let xml = if slide.notes == origin.notes && slide.formatted_notes.is_none() {
            None
        } else {
            match slide.note_xml()? {
                Some((xml, lost)) => {
                    for (kind, count) in [
                        (LossKind::Fields, lost.fields),
                        (LossKind::Links, lost.links),
                    ] {
                        if count > 0 {
                            self.package.lose(kind, format!("notes {count}"));
                        }
                    }
                    Some(xml)
                }
                None => return self.new_notes(slide, path),
            }
        };
        let part = if in_place {
            from
        } else {
            self.package
                .place(&origin.deck, &rel, &mut self.copies)?
                .context("no notes")?
        };
        if let Some(xml) = xml {
            self.package.write(&part, xml, NOTES_TYPE);
        }
        rel.part = Some(part);
        self.rels.push(rel);
        Ok(())
    }

    fn new_notes(&mut self, source: &EditableSlide, slide: &str) -> Result<()> {
        let path = self.package.free("ppt/notesSlides/notesSlide1.xml");
        let master = self.package.notes_master()?;
        self.package.write(&path, source.note_page()?.0, NOTES_TYPE);
        self.package.set_relations(
            &path,
            &[
                link("rId1".into(), "notesMaster", master),
                link("rId2".into(), "slide", slide.to_owned()),
            ],
        )?;
        self.relate("notesSlide", path);
        Ok(())
    }
}

fn unchanged(el: &SlideElement, was: &ElementOrigin) -> bool {
    !el.binding.as_ref().is_some_and(|b| b.changed)
        && (el.bounds, el.rotation_deg, el.flip) == (was.bounds, was.rotation_deg, was.flip)
        && !el.info.edited
        && el.text_frame == was.text_frame
        && !el.rerouted()
        && el.appearance == Default::default()
        && el.kind == was.kind
        && same_sources(&el.kind, &was.kind)
}

/// Whether the texts of a slide are still the ones they were.
pub(crate) fn same_texts(a: &EditableSlide, b: &EditableSlide) -> bool {
    a.elements.len() == b.elements.len()
        && a.elements
            .iter()
            .zip(&b.elements)
            .all(|(a, b)| same_sources(&a.kind, &b.kind))
}

/// Equal text can still be other text: a link can be gone from it.
fn same_sources(a: &ElementKind, b: &ElementKind) -> bool {
    let sources = |kind: &ElementKind| -> Vec<Option<u32>> {
        let paragraphs: Vec<_> = match kind {
            ElementKind::Shape { paragraphs, .. } => paragraphs.iter().collect(),
            ElementKind::Table { rows, .. } => rows
                .iter()
                .flat_map(|row| &row.cells)
                .flat_map(|cell| &cell.paragraphs)
                .collect(),
            _ => vec![],
        };
        paragraphs
            .into_iter()
            .flat_map(|p| {
                std::iter::once(p.origin.at()).chain(p.runs.iter().map(|r| r.origin.at()))
            })
            .collect()
    };
    sources(a) == sources(b)
}

fn background(color: [u8; 4]) -> String {
    let mut s = String::from("<p:bg><p:bgPr><a:solidFill>");
    crate::write::append_srgb_clr(&mut s, color);
    s.push_str("</a:solidFill><a:effectLst/></p:bgPr></p:bg>");
    s
}

fn frame(members: &[SlideElement]) -> [i64; 4] {
    let b = crate::edit::frame_of(members).unwrap_or(Box2::new(0., 0., 1., 1.));
    [b.x, b.y, b.w, b.h].map(px_to_emu)
}

/// What the theme of a slide says about its objects.
struct Themed {
    theme: crate::paint::Theme,
    /// Its lines, as [`crate::ppt::theme_lines`] gives them.
    lines: Vec<String>,
}

fn local_place(el: &SlideElement, parents: &[Placement]) -> (Box2, f32, crate::edit::Flip) {
    parents
        .iter()
        .fold((el.bounds, el.rotation_deg, el.flip), |place, parent| {
            parent.local(place)
        })
}

fn translation(members: &[SlideElement]) -> Option<(f32, f32)> {
    let mut steps = members.iter().filter(|el| !el.kind.is_hidden()).map(|el| {
        let old = el.origin.get()?;
        Some((el.bounds.x - old.bounds.x, el.bounds.y - old.bounds.y))
    });
    let (dx, dy) = steps.next()??;
    ((dx != 0. || dy != 0.)
        && steps.all(|step| {
            step.is_some_and(|(x, y)| (x - dx).abs() < 0.001 && (y - dy).abs() < 0.001)
        }))
    .then_some((dx, dy))
}

/// Keep the original group coordinate system. Each edited descendant
/// is mapped back through the enclosing transforms before serialization.
fn regroup(
    doc: &Document,
    origin: &GroupOrigin,
    offset: Option<(f32, f32)>,
    info: &crate::edit::ObjectInfo,
) -> Result<String> {
    let text = doc.input_text();
    let group = content::at(doc.root(), &origin.range)?;
    let mut patch = Patch::new(text);
    info.patch(&mut patch, group);
    if let Some((dx, dy)) = offset {
        let off = group.child("grpSpPr").child("xfrm").child("off");
        for (name, delta) in [("x", dx), ("y", dy)] {
            if delta != 0. && off.is_element() {
                let value = off
                    .a(name)
                    .parse::<i64>()
                    .unwrap_or_default()
                    .saturating_add(px_to_emu(delta));
                patch.attr(off, name, Some(&value.to_string()));
            }
        }
    }
    let objects: Vec<N> = group
        .children()
        .filter(|n| n.is_element() && !matches!(n.tag(), "nvGrpSpPr" | "grpSpPr" | "extLst"))
        .collect();
    if let (Some(first), Some(last)) = (objects.first(), objects.last()) {
        patch.replace(first.range().start..last.range().end, MEMBERS);
    }
    Ok(patch.finish(origin.range.clone()))
}

/// Colours and fonts by name become those of the theme they had.
pub(super) fn recolor(patch: &mut Patch, object: N, theme: &crate::paint::Theme) {
    for n in object.descendants() {
        match n.tag() {
            "schemeClr" if plain(n, "val") != "phClr" => {
                let [r, g, b, _] = theme.scheme(plain(n, "val"));
                let prefix = n
                    .tag_name()
                    .namespace()
                    .and_then(|ns| n.lookup_prefix(ns))
                    .map_or(String::new(), |prefix| format!("{prefix}:"));
                patch.rename(n, &format!("{prefix}srgbClr"));
                patch.attr(n, "val", Some(&format!("{r:02X}{g:02X}{b:02X}")));
            }
            "latin" | "ea" | "cs" => {
                let name = theme.typeface(plain(n, "typeface"));
                if !name.is_empty() && name != plain(n, "typeface") {
                    patch.attr(n, "typeface", Some(name));
                }
            }
            _ => {}
        }
    }
}
