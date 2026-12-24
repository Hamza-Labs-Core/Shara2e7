// SPDX-License-Identifier: MPL-2.0
//! The edits of one object, made in the XML it was opened with.
use super::{
    ElementOrigin,
    patch::{Patch, escape},
};
use crate::{
    Box2, Element, N,
    edit::{ElementKind, SlideElement, TableRow, TextAlign, TextParagraph, TextRun},
    loss::LossKind,
    write::{append_paragraphs_xml, append_srgb_clr, px_to_emu},
};
use anyhow::{Context, Result};
use roxmltree::Node;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    fmt::Write as _,
    ops::Range,
};

/// Stands for a new picture until its slide has a relationship to it.
pub(super) const NEW_PICTURE: &str = "#picture#";
const PAINTS: [&str; 6] = [
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
];

/// What has to be written out, although it was not edited, because the object
/// no longer has the group, the placeholder or the theme it came with.
#[derive(Clone, Copy, Default)]
pub(super) struct Spell {
    pub(super) place: bool,
    pub(super) text: bool,
    pub(super) paint: bool,
    /// It is no placeholder any more, but the same object.
    pub(super) free: bool,
}

pub(super) fn at<'a>(root: N<'a>, range: &Range<usize>) -> Result<N<'a>> {
    root.descendants()
        .find(|n| n.is_element() && n.range() == *range)
        .context("the object is not in its file")
}

fn color(c: [u8; 4]) -> String {
    let mut s = String::from("<a:solidFill>");
    append_srgb_clr(&mut s, c);
    s.push_str("</a:solidFill>");
    s
}

/// The elements with a place on the slide: the object itself, or its versions
/// for different apps.
pub(crate) fn placed<'a>(n: N<'a>, out: &mut Vec<N<'a>>) {
    match n.tag() {
        "AlternateContent" => {
            for version in n.children().filter(Node::is_element) {
                for object in version.children().filter(Node::is_element) {
                    placed(object, out);
                }
            }
        }
        "sp" | "pic" | "cxnSp" | "grpSp" | "graphicFrame" => out.push(n),
        _ => {}
    }
}

/// The element that has the place of an object, and its `xfrm`.
pub(crate) fn frame(n: N) -> (N, N) {
    let holder = match n.tag() {
        "graphicFrame" => n,
        "grpSp" => n.child("grpSpPr"),
        _ => n.child("spPr"),
    };
    (holder, holder.child("xfrm"))
}

/// Lines get a little height in the editor, and none in the file.
fn size(px: f32) -> i64 {
    if px <= 0.01 { 0 } else { px_to_emu(px) }
}

pub(super) fn set_place(patch: &mut Patch, n: N, was: Option<(Box2, f32)>, b: Box2, turn: f32) {
    let (holder, xf) = frame(n);
    if !holder.is_element() {
        return;
    }
    let turned = was.is_none_or(|(_, old)| old != turn);
    let turn = (turn.rem_euclid(360.) * 60000.).round() as i64;
    let (off, ext) = (xf.child("off"), xf.child("ext"));
    if !xf.is_element() || !off.is_element() || !ext.is_element() {
        let tag = if n.tag() == "graphicFrame" {
            "p:xfrm"
        } else {
            "a:xfrm"
        };
        let rot = if turn == 0 {
            String::new()
        } else {
            format!(r#" rot="{turn}""#)
        };
        let ([x, y], [w, h]) = ([b.x, b.y].map(px_to_emu), [b.w, b.h].map(size));
        let xml =
            format!(r#"<{tag}{rot}><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></{tag}>"#);
        if xf.is_element() {
            patch.replace(xf.range(), xml);
        } else {
            patch.insert(
                holder,
                &[
                    &["custGeom", "prstGeom", "ln", "effectLst", "effectDag"][..],
                    &["scene3d", "sp3d", "graphic", "extLst"][..],
                    &PAINTS[..],
                ]
                .concat(),
                &xml,
            );
        }
        return;
    }
    let old = was.map(|(b, _)| [b.x, b.y, b.w, b.h]);
    for (i, (n, name, value, emu)) in [
        (off, "x", b.x, px_to_emu(b.x)),
        (off, "y", b.y, px_to_emu(b.y)),
        (ext, "cx", b.w, size(b.w)),
        (ext, "cy", b.h, size(b.h)),
    ]
    .into_iter()
    .enumerate()
    {
        if old.is_none_or(|old| old[i] != value) {
            patch.attr(n, name, Some(&emu.to_string()));
        }
    }
    if turned {
        let value = turn.to_string();
        patch.attr(xf, "rot", (turn != 0).then_some(value.as_str()));
    }
}

/// Paragraphs and runs of an object, by where they start in it.
struct Texts<'a> {
    text: &'a str,
    nodes: HashMap<u32, N<'a>>,
    paragraphs: HashMap<u32, &'a TextParagraph>,
    runs: HashMap<u32, &'a TextRun>,
    /// Formulas and the like that are already written, by where they start.
    placed: RefCell<HashSet<usize>>,
    /// How many texts were a field, like the slide number, and are not now.
    fixed: Cell<usize>,
    /// How many links went with text that other text took the place of.
    unlinked: Cell<usize>,
    spell: bool,
}

impl<'a> Texts<'a> {
    fn new(text: &'a str, object: N<'a>, was: &'a ElementKind, spell: bool) -> Self {
        let base = object.range().start;
        let nodes = object
            .descendants()
            .filter(|n| matches!(n.tag(), "p" | "r" | "fld" | "br"))
            .map(|n| ((n.range().start - base) as u32, n))
            .collect();
        let old: Vec<&TextParagraph> = match was {
            ElementKind::Shape { paragraphs, .. } => paragraphs.iter().collect(),
            ElementKind::Table { rows, .. } => rows
                .iter()
                .flat_map(|row| &row.cells)
                .flat_map(|cell| &cell.paragraphs)
                .collect(),
            _ => vec![],
        };
        Self {
            text,
            nodes,
            runs: old
                .iter()
                .flat_map(|p| &p.runs)
                .filter_map(|r| Some((r.origin.at()?, r)))
                .collect(),
            paragraphs: old
                .into_iter()
                .filter_map(|p| Some((p.origin.at()?, p)))
                .collect(),
            placed: RefCell::default(),
            fixed: Cell::new(0),
            unlinked: Cell::new(0),
            spell,
        }
    }

    /// What else is in a paragraph before `end`: formulas, for example, which
    /// stay where they are while the text around them is edited.
    fn others(&self, out: &mut String, paragraph: N<'a>, end: usize) {
        let known = ["pPr", "r", "fld", "br", "endParaRPr"];
        for n in paragraph.children().filter(Node::is_element) {
            let at = n.range().start;
            if at < end && !known.contains(&n.tag()) && self.placed.borrow_mut().insert(at) {
                out.push_str(self.raw(n));
            }
        }
    }

    fn kept(&self, p: &TextParagraph) -> Option<(N<'a>, &'a TextParagraph)> {
        let at = p.origin.at()?;
        Some((*self.nodes.get(&at)?, *self.paragraphs.get(&at)?))
    }

    fn raw(&self, n: N) -> &'a str {
        &self.text[n.range()]
    }

    fn same(&self, new: &[TextParagraph], old: &[TextParagraph]) -> bool {
        !self.spell
            && new.len() == old.len()
            && new.iter().zip(old).all(|(new, old)| {
                new == old
                    && new.origin.at() == old.origin.at()
                    && new
                        .runs
                        .iter()
                        .map(|r| r.origin.at())
                        .eq(old.runs.iter().map(|r| r.origin.at()))
            })
    }

    fn write(&self, paragraphs: &[TextParagraph]) -> Result<String> {
        let mut out = String::new();
        // The last paragraph with something of an old one gets the rest of it.
        let mut last = HashMap::new();
        for (i, p) in paragraphs.iter().enumerate() {
            for parent in self.sources(p) {
                last.insert(parent.range().start, i);
            }
        }
        for (i, p) in paragraphs.iter().enumerate() {
            match self.kept(p) {
                Some((n, old)) if self.same(std::slice::from_ref(p), std::slice::from_ref(old)) => {
                    // Its formulas are in it.
                    self.others(&mut String::new(), n, usize::MAX);
                    out.push_str(self.raw(n));
                }
                Some((n, old)) => {
                    let mut rest = self.sources(p);
                    rest.retain(|parent| last[&parent.range().start] == i);
                    self.paragraph(&mut out, p, n, old, &rest);
                }
                None => {
                    for run in &p.runs {
                        self.fix(run);
                    }
                    append_paragraphs_xml(&mut out, &mut 0, std::slice::from_ref(p))?;
                }
            }
        }
        self.replaced(paragraphs);
        if out.is_empty() {
            out.push_str("<a:p/>");
        }
        Ok(out)
    }

    /// Count the fields and links that are gone because other text is in their
    /// place. Where text was only taken out, they went on purpose.
    fn replaced(&self, paragraphs: &[TextParagraph]) {
        let runs = paragraphs.iter().flat_map(|p| &p.runs);
        let runs = runs.filter(|run| !run.text.is_empty());
        let here: HashSet<u32> = runs.clone().filter_map(|run| run.origin.at()).collect();
        // Text in the look of a field is not the field.
        let fields: HashSet<u32> = runs
            .filter(|run| run.origin.is_field())
            .filter_map(|run| run.origin.at())
            .collect();
        let link = |at: &u32| {
            let pr = self.nodes.get(at)?.child("rPr");
            super::package::rel_ids(pr.child("hlinkClick")).next()
        };
        let mut gone = HashSet::new();
        for p in paragraphs {
            let Some((_, old)) = self.kept(p) else {
                continue;
            };
            let was = old.plain_text();
            let mut was = was.chars();
            if p.plain_text().chars().all(|c| was.any(|old| old == c)) {
                continue;
            }
            for run in old.runs.iter().filter(|run| !run.text.is_empty()) {
                let Some(at) = run.origin.at() else {
                    continue;
                };
                let field = run.origin.is_field() && !fields.contains(&at);
                if (here.contains(&at) && !field) || !gone.insert(at) {
                    continue;
                }
                if field {
                    self.fixed.set(self.fixed.get() + 1);
                }
                if here.contains(&at) {
                    continue;
                }
                // The rest of its words can still have the link.
                if let Some((_, id)) = link(&at)
                    && !here
                        .iter()
                        .any(|at| link(at).is_some_and(|(_, other)| other == id))
                {
                    self.unlinked.set(self.unlinked.get() + 1);
                }
            }
        }
    }

    /// The old paragraphs a new one has parts of.
    fn sources(&self, p: &TextParagraph) -> Vec<N<'a>> {
        let node = |at: u32| self.nodes.get(&at).copied();
        let runs = p.runs.iter().filter_map(|r| r.origin.at()).filter_map(node);
        let mut out: Vec<N<'a>> = vec![];
        for n in p.origin.at().and_then(node).into_iter().chain(runs) {
            let n = if n.tag() == "p" { Some(n) } else { n.parent() };
            if let Some(n) = n.filter(|n| !out.contains(n)) {
                out.push(n);
            }
        }
        out
    }

    fn paragraph(
        &self,
        out: &mut String,
        p: &TextParagraph,
        n: N<'a>,
        old: &TextParagraph,
        rest: &[N<'a>],
    ) {
        out.push_str("<a:p>");
        let align = match p.align {
            TextAlign::Left => "l",
            TextAlign::Center => "ctr",
            TextAlign::Right => "r",
            TextAlign::Justify => "just",
        };
        let align = (self.spell || p.align != old.align).then_some(align);
        let rtl = (self.spell || p.rtl != old.rtl).then_some(if p.rtl { "1" } else { "0" });
        let bullet = (self.spell || p.bullet != old.bullet).then_some(if p.bullet {
            r#"<a:buChar char="&#x2022;"/>"#
        } else {
            "<a:buNone/>"
        });
        let pr = n.child("pPr");
        if pr.is_element() {
            let mut patch = Patch::new(self.text);
            for (name, value) in [("algn", align), ("rtl", rtl)] {
                if value.is_some() {
                    patch.attr(pr, name, value);
                }
            }
            if let Some(bullet) = bullet {
                let kinds = ["buNone", "buAutoNum", "buChar", "buBlip"];
                let known = pr.children().find(|c| kinds.contains(&c.tag()));
                match known {
                    // Spelled out, its own bullet stays.
                    Some(known) if p.bullet != old.bullet => {
                        patch.replace(known.range(), bullet);
                    }
                    Some(_) => {}
                    None => patch.insert(pr, &["tabLst", "defRPr", "extLst"], bullet),
                }
            }
            out.push_str(&patch.finish(pr.range()));
        } else if align.is_some() || rtl.is_some() || bullet.is_some() {
            out.push_str("<a:pPr");
            for (name, value) in [("algn", align), ("rtl", rtl)] {
                if let Some(value) = value {
                    let _ = write!(out, r#" {name}="{value}""#);
                }
            }
            match bullet {
                Some(bullet) => {
                    let _ = write!(out, ">{bullet}</a:pPr>");
                }
                None => out.push_str("/>"),
            }
        }
        let blank = self.blank(p);
        let breaks = crate::write::breaks_fit(p);
        for run in &p.runs {
            let from = run.origin.at().and_then(|at| self.nodes.get(&at));
            if let Some(from) = from.filter(|n| n.tag() != "p")
                && let Some(parent) = from.parent()
            {
                self.others(out, parent, from.range().start);
            }
            if blank.is_none() {
                self.run(out, run, breaks);
            }
        }
        for parent in rest {
            self.others(out, *parent, usize::MAX);
        }
        let end = n.child("endParaRPr");
        if let Some(look) = blank {
            out.push_str(&look);
        } else if end.is_element() {
            out.push_str(self.raw(end));
        }
        out.push_str("</a:p>");
    }

    /// The look of a line without text, which is that of its end: PowerPoint
    /// drops a run without text. None for a line that has some, or that is
    /// left as it was.
    fn blank(&self, p: &TextParagraph) -> Option<String> {
        let run = p.runs.first()?;
        if p.runs.iter().any(|run| !run.text.is_empty()) {
            return None;
        }
        let known = |run: &TextRun| {
            let at = run.origin.at()?;
            Some((*self.nodes.get(&at)?, *self.runs.get(&at)?))
        };
        // A field without text fills itself in.
        let field = |run: &TextRun| known(run).is_some_and(|(n, _)| !matches!(n.tag(), "p" | "r"));
        if p.runs.iter().any(field) {
            return None;
        }
        let same = |run: &TextRun| known(run).is_some_and(|(n, old)| n.tag() == "r" && run == old);
        if !self.spell && p.runs.iter().all(same) {
            return None;
        }
        let known = known(run);
        let Some((n, old)) = known else {
            return Some(crate::write::run_style(run, "endParaRPr"));
        };
        let style = self.style(run, n, old);
        // Nothing is said about a line that looks like the others.
        let Some(rest) = style.strip_prefix("<a:rPr") else {
            return Some(String::new());
        };
        let rest = rest.strip_suffix("</a:rPr>").map_or_else(
            || rest.to_owned(),
            |inside| format!("{inside}</a:endParaRPr>"),
        );
        Some(format!("<a:endParaRPr{rest}"))
    }

    /// Text that was a field is written as it is.
    fn fix(&self, run: &TextRun) {
        let from = run.origin.at().and_then(|at| self.nodes.get(&at));
        if run.origin.is_field() && from.is_some_and(|n| n.tag() == "fld") && !run.text.is_empty() {
            self.fixed.set(self.fixed.get() + 1);
        }
    }

    fn run(&self, out: &mut String, run: &TextRun, breaks: bool) {
        let known = run
            .origin
            .at()
            .and_then(|at| Some((*self.nodes.get(&at)?, *self.runs.get(&at)?)));
        let Some((n, old)) = known else {
            crate::write::append_run_xml(out, run, &crate::write::run_style(run, "rPr"), breaks);
            return;
        };
        // Text that was typed beside a field is not one, even when it says the
        // same.
        let field = n.tag() == "fld";
        let itself = field == run.origin.is_field();
        if !self.spell && run == old && n.tag() != "p" && itself {
            out.push_str(self.raw(n));
            return;
        }
        let style = self.style(run, n, old);
        if field && itself && run.text == old.text {
            // It goes on to show the number of the slide, or the date.
            let mut patch = Patch::new(self.text);
            let pr = n.child("rPr");
            if pr.is_element() {
                patch.replace(pr.range(), style);
            } else if !style.is_empty() {
                patch.insert(n, &["pPr", "t"], &style);
            }
            out.push_str(&patch.finish(n.range()));
            return;
        }
        self.fix(run);
        crate::write::append_run_xml(out, run, &style, breaks);
    }

    /// The `rPr` of a run: what it had, with what was edited.
    fn style(&self, run: &TextRun, n: N<'a>, old: &TextRun) -> String {
        let empty = n.tag() == "p";
        let pr = n.child(if empty { "endParaRPr" } else { "rPr" });
        if !pr.is_element() {
            let mut bare = String::from("<a:rPr");
            for (name, value) in self.marks(run, old) {
                if let Some(value) = value {
                    let _ = write!(bare, r#" {name}="{value}""#);
                }
            }
            let mut inside = String::new();
            if self.spell || run.color != old.color {
                inside.push_str(&color(run.color));
            }
            if let Some(color) = run.highlight.filter(|_| run.highlight != old.highlight) {
                inside.push_str(&crate::write::highlight(color));
            }
            let was = old.font.elements();
            for ((tag, name), (_, was)) in run.font.elements().into_iter().zip(was) {
                if let Some(name) = name.filter(|name| self.spell || Some(*name) != was) {
                    inside.push_str(&crate::fonts::element(tag, name));
                }
            }
            if inside.is_empty() && bare == "<a:rPr" {
                return String::new();
            }
            return if inside.is_empty() {
                format!("{bare}/>")
            } else {
                format!("{bare}>{inside}</a:rPr>")
            };
        }
        let mut patch = Patch::new(self.text);
        for (name, value) in self.marks(run, old) {
            if value.is_some() {
                patch.attr(pr, name, value.as_deref());
            }
        }
        if self.spell || run.color != old.color {
            repaint(&mut patch, pr, &color(run.color), AFTER_TEXT_PAINT);
        }
        if run.highlight != old.highlight {
            let xml = run.highlight.map_or(String::new(), crate::write::highlight);
            let has = pr.child("highlight");
            if has.is_element() {
                patch.replace(has.range(), xml);
            } else if !xml.is_empty() {
                patch.insert(pr, AFTER_HIGHLIGHT, &xml);
            }
        }
        let was = old.font.elements();
        for (i, (tag, name)) in run.font.elements().into_iter().enumerate() {
            let has = pr.child(tag);
            if name == was[i].1 && (!self.spell || has.is_element()) {
                continue;
            }
            let xml = name.map_or(String::new(), |name| crate::fonts::element(tag, name));
            if has.is_element() {
                patch.replace(has.range(), xml);
            } else if !xml.is_empty() {
                // `latin`, `ea` and `cs` go in this order.
                patch.insert(pr, &AFTER_FONTS[i..], &xml);
            }
        }
        if empty {
            patch.rename(pr, "a:rPr");
        }
        patch.finish(pr.range())
    }

    fn marks(&self, run: &TextRun, old: &TextRun) -> [(&'static str, Option<String>); 7] {
        let all = self.spell;
        let on = |yes: bool| if yes { "1" } else { "0" }.to_owned();
        [
            (
                "sz",
                (all || run.font_size != old.font_size)
                    .then(|| ((run.font_size.clamp(4., 400.) * 100.).round() as u32).to_string()),
            ),
            ("b", (all || run.bold != old.bold).then(|| on(run.bold))),
            (
                "i",
                (all || run.italic != old.italic).then(|| on(run.italic)),
            ),
            (
                "u",
                (run.underline != old.underline)
                    .then(|| if run.underline { "sng" } else { "none" }.to_owned()),
            ),
            (
                "strike",
                (run.strike != old.strike)
                    .then(|| if run.strike { "sngStrike" } else { "noStrike" }.to_owned()),
            ),
            (
                "baseline",
                (run.baseline != old.baseline).then(|| run.baseline.to_string()),
            ),
            (
                "spc",
                (all || run.spacing != old.spacing).then(|| run.spacing.to_string()),
            ),
        ]
    }
}

/// What comes after the font for Latin letters, and from the second on after
/// the East Asian one, and so on.
const AFTER_FONTS: &[&str] = &[
    "ea",
    "cs",
    "sym",
    "hlinkClick",
    "hlinkMouseOver",
    "rtl",
    "extLst",
];

const AFTER_TEXT_PAINT: &[&str] = &[
    "effectLst",
    "effectDag",
    "highlight",
    "uLnTx",
    "uLn",
    "uFillTx",
    "uFill",
    "latin",
    "ea",
    "cs",
    "sym",
    "hlinkClick",
    "hlinkMouseOver",
    "rtl",
    "extLst",
];

const AFTER_HIGHLIGHT: &[&str] = &[
    "uLnTx",
    "uLn",
    "uFillTx",
    "uFill",
    "latin",
    "ea",
    "cs",
    "sym",
    "hlinkClick",
    "hlinkMouseOver",
    "rtl",
    "extLst",
];

/// Change how an element is filled. `later` comes after the paint.
fn repaint(patch: &mut Patch, holder: N, paint: &str, later: &[&str]) {
    let mut old = holder.children().filter(|c| PAINTS.contains(&c.tag()));
    match old.next() {
        Some(n) => patch.replace(n.range(), paint),
        None => patch.insert(holder, later, paint),
    }
}

/// The XML of an object with its edits, and how many fields and links its text
/// has lost to other text.
pub(super) fn write(
    text: &str,
    object: N,
    was: &ElementOrigin,
    el: &SlideElement,
    spell: Spell,
) -> Result<(String, [(LossKind, usize); 2])> {
    let mut patch = Patch::new(text);
    if spell.free {
        for n in object.descendants() {
            match n.tag() {
                "ph" => patch.remove(n),
                "spLocks" => patch.attr(n, "noGrp", None),
                _ => {}
            }
        }
    }
    if !matches!(&el.kind, ElementKind::Kept { hidden: true, .. })
        && (spell.place || (el.bounds, el.rotation_deg) != (was.bounds, was.rotation_deg))
    {
        let mut nodes = vec![];
        placed(object, &mut nodes);
        let old = (!spell.place).then_some((was.bounds, was.rotation_deg));
        for n in nodes {
            set_place(&mut patch, n, old, el.bounds, el.rotation_deg);
        }
    }
    let texts = Texts::new(text, object, &was.kind, spell.text);
    match (&el.kind, &was.kind) {
        (
            ElementKind::Shape {
                fill,
                stroke,
                paragraphs,
                ..
            },
            ElementKind::Shape {
                fill: old_fill,
                stroke: old_stroke,
                paragraphs: old,
                ..
            },
        ) => {
            let pr = object.child("spPr");
            let after_line = ["effectLst", "effectDag", "scene3d", "sp3d", "extLst"];
            if spell.paint || fill != old_fill {
                let paint = fill.map_or("<a:noFill/>".into(), color);
                let later = [&["ln"], &after_line[..]].concat();
                repaint(&mut patch, pr, &paint, &later);
            }
            if spell.paint || stroke != old_stroke {
                line(&mut patch, pr, *stroke, &after_line);
            }
            if !texts.same(paragraphs, old) {
                let body = object.child("txBody");
                if body.is_element() {
                    set_paragraphs(&mut patch, body, &texts.write(paragraphs)?);
                } else if !paragraphs.is_empty() {
                    patch.insert(
                        object,
                        &["extLst"],
                        &format!(
                            r#"<p:txBody><a:bodyPr wrap="square"/><a:lstStyle/>{}</p:txBody>"#,
                            texts.write(paragraphs)?
                        ),
                    );
                }
            }
        }
        (
            ElementKind::Table {
                col_widths, rows, ..
            },
            ElementKind::Table {
                col_widths: old_widths,
                rows: old_rows,
                ..
            },
        ) => {
            let table = object.find("tbl");
            let columns = table.child("tblGrid").children();
            let widths = col_widths.iter().zip(old_widths);
            for (n, (new, old)) in columns.filter(|n| n.tag() == "gridCol").zip(widths) {
                if new != old {
                    patch.attr(n, "w", Some(&px_to_emu(*new).to_string()));
                }
            }
            set_rows(&mut patch, &texts, table, object, rows, old_rows)?;
        }
        (
            ElementKind::Image {
                bytes,
                alt,
                crop,
                lock_ratio,
                ..
            },
            ElementKind::Image {
                bytes: old_bytes,
                alt: old_alt,
                crop: old_crop,
                lock_ratio: old_lock,
                ..
            },
        ) => {
            let name = object.child("nvPicPr");
            if alt != old_alt {
                patch.attr(name.child("cNvPr"), "descr", Some(alt));
            }
            if lock_ratio != old_lock {
                let pr = name.child("cNvPicPr");
                let locks = pr.child("picLocks");
                let value = if *lock_ratio { "1" } else { "0" };
                if locks.is_element() {
                    patch.attr(locks, "noChangeAspect", Some(value));
                } else {
                    patch.insert(
                        pr,
                        &["extLst"],
                        &format!(r#"<a:picLocks noChangeAspect="{value}"/>"#),
                    );
                }
            }
            let fill = object.child("blipFill");
            let blip = fill.child("blip");
            if !std::sync::Arc::ptr_eq(bytes, old_bytes) && bytes != old_bytes {
                // Another version of the old picture would be shown instead.
                let versions = blip.child("extLst");
                if versions.is_element() {
                    patch.remove(versions);
                }
                match super::package::rel_ids(blip).next() {
                    Some((range, _)) => patch.replace(range, NEW_PICTURE),
                    None => patch.replace(
                        blip.range(),
                        format!(r#"<a:blip r:embed="{NEW_PICTURE}"/>"#),
                    ),
                }
            }
            if crop != old_crop {
                let cuts = crate::write::crop_xml(crop);
                let old = fill.child("srcRect");
                if old.is_element() {
                    patch.replace(old.range(), cuts);
                } else {
                    patch.insert(fill, &["tile", "stretch"], &cuts);
                }
            }
        }
        _ => {}
    }
    let lost = [
        (LossKind::Fields, texts.fixed.get()),
        (LossKind::Links, texts.unlinked.get()),
    ];
    Ok((patch.finish(object.range()), lost))
}

fn line(patch: &mut Patch, pr: N, stroke: Option<([u8; 4], f32)>, later: &[&str]) {
    let old = pr.child("ln");
    let Some((ink, width)) = stroke else {
        let none = "<a:ln><a:noFill/></a:ln>";
        if old.is_element() {
            patch.replace(old.range(), none);
        } else {
            patch.insert(pr, later, none);
        }
        return;
    };
    let width = px_to_emu(width.max(0.5)).to_string();
    if old.is_element() {
        patch.attr(old, "w", Some(&width));
        let after = [
            "prstDash", "custDash", "round", "bevel", "miter", "headEnd", "tailEnd", "extLst",
        ];
        repaint(patch, old, &color(ink), &after);
    } else {
        patch.insert(
            pr,
            later,
            &format!(r#"<a:ln w="{width}">{}</a:ln>"#, color(ink)),
        );
    }
}

/// Put other paragraphs into a text body.
pub(super) fn set_paragraphs(patch: &mut Patch, body: N, xml: &str) {
    let mut old = body.children().filter(|n| n.tag() == "p");
    match old.next() {
        Some(first) => {
            let last = old.next_back().unwrap_or(first);
            patch.replace(first.range().start..last.range().end, xml);
        }
        None => patch.append(body, xml),
    }
}

fn set_rows(
    patch: &mut Patch,
    texts: &Texts,
    table: N,
    object: N,
    rows: &[TableRow],
    old: &[TableRow],
) -> Result<()> {
    let base = object.range().start;
    let nodes: Vec<N> = table.children().filter(|n| n.tag() == "tr").collect();
    let mut fresh = String::new();
    let mut kept = vec![];
    let mut last: Option<N> = None;
    for row in rows {
        let known = row.origin.at().and_then(|at| {
            let i = nodes
                .iter()
                .position(|n| (n.range().start - base) as u32 == at)?;
            Some((i, nodes[i], old.get(i)?))
        });
        let Some((i, n, was)) = known.filter(|(i, ..)| !kept.contains(i)) else {
            // A new row looks like the one above it.
            let _ = write!(fresh, r#"<a:tr h="{}">"#, px_to_emu(row.height));
            let above: Vec<N> = last.map_or(vec![], |row| {
                row.children().filter(|n| n.tag() == "tc").collect()
            });
            for (j, cell) in row.cells.iter().enumerate() {
                let look = above.get(j).map(|n| n.child("tcPr"));
                let look = look
                    .filter(Node::is_element)
                    .map_or("<a:tcPr/>", |n| &texts.text[n.range()]);
                let _ = write!(
                    fresh,
                    "<a:tc><a:txBody><a:bodyPr/><a:lstStyle/>{}</a:txBody>{look}</a:tc>",
                    texts.write(&cell.paragraphs)?
                );
            }
            fresh.push_str("</a:tr>");
            continue;
        };
        if !fresh.is_empty() {
            patch.before(n, &std::mem::take(&mut fresh));
        }
        kept.push(i);
        last = Some(n);
        if row.height != was.height {
            patch.attr(n, "h", Some(&px_to_emu(row.height).to_string()));
        }
        let nodes = n.children().filter(|n| n.tag() == "tc");
        for ((cell, was), n) in row.cells.iter().zip(&was.cells).zip(nodes) {
            if !texts.same(&cell.paragraphs, &was.paragraphs) {
                let xml = texts.write(&cell.paragraphs)?;
                let body = n.child("txBody");
                if body.is_element() {
                    set_paragraphs(patch, body, &xml);
                } else {
                    patch.insert(
                        n,
                        &["tcPr", "extLst"],
                        &format!("<a:txBody><a:bodyPr/><a:lstStyle/>{xml}</a:txBody>"),
                    );
                }
            }
            if cell.fill != was.fill {
                let paint = cell.fill.map_or("<a:noFill/>".into(), color);
                let pr = n.child("tcPr");
                if pr.is_element() {
                    repaint(patch, pr, &paint, &["headers", "extLst"]);
                } else {
                    patch.insert(n, &["extLst"], &format!("<a:tcPr>{paint}</a:tcPr>"));
                }
            }
        }
    }
    for (i, n) in nodes.iter().enumerate() {
        if !kept.contains(&i) {
            patch.remove(*n);
        }
    }
    if !fresh.is_empty() {
        match last {
            Some(n) => patch.after(n, &fresh),
            None => patch.insert(table, &[], &fresh),
        }
    }
    Ok(())
}

/// The notes of a slide with other text. Lines that stay keep their look.
pub(super) fn notes(text: &str, root: N, was: &str, notes: &str) -> Option<String> {
    let bodies: Vec<N> = root
        .descendants()
        .filter(|n| n.tag() == "sp" && matches!(n.find("ph").a("type"), "" | "body"))
        .map(|n| n.child("txBody"))
        .filter(Node::is_element)
        .collect();
    let first = *bodies.first()?;
    let paragraphs: Vec<N> = bodies
        .iter()
        .flat_map(|body| body.children().filter(|n| n.tag() == "p"))
        .collect();
    let old: Vec<&str> = was.split('\n').collect();
    let new: Vec<&str> = notes.split('\n').collect();
    let known = |i: usize| (old.len() == paragraphs.len()).then(|| paragraphs[i]);
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    let mut xml = String::new();
    for (i, line) in new.iter().enumerate() {
        let stays = if i < head {
            known(i)
        } else if i >= new.len() - tail {
            known(i + old.len() - new.len())
        } else {
            None
        };
        match stays {
            Some(n) => xml.push_str(&text[n.range()]),
            None => {
                let like = known(i.min(old.len() - 1));
                let look = |n: N, tag: &str| {
                    let n = n.child(tag);
                    n.is_element().then(|| text[n.range()].to_owned())
                };
                xml.push_str("<a:p>");
                xml.push_str(&like.and_then(|n| look(n, "pPr")).unwrap_or_default());
                if !line.is_empty() {
                    let _ = write!(xml, "<a:r><a:t>{}</a:t></a:r>", escape(line));
                }
                xml.push_str("</a:p>");
            }
        }
    }
    let mut patch = Patch::new(text);
    set_paragraphs(&mut patch, first, &xml);
    for other in &bodies[1..] {
        // Its lines are in the first one now.
        if let Some(object) = other.parent() {
            patch.remove(object);
        }
    }
    Some(patch.finish(0..text.len()))
}
