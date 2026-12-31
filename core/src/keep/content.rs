// SPDX-License-Identifier: MPL-2.0
//! The edits of one object, made in the XML it was opened with.
use super::{ElementOrigin, patch::Patch};
use crate::{
    Box2, Element, N,
    edit::{
        ElementKind, Flip, ShapeKind, SlideElement, TableRow, TextAlign, TextParagraph, TextRun,
    },
    lists,
    loss::LossKind,
    paragraph,
    write::{append_paragraphs_xml, append_srgb_clr, flip_attrs, px_to_emu},
};
use anyhow::{Context, Result, ensure};
use roxmltree::Node;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    fmt::Write as _,
    ops::Range,
};

mod table;

/// Stands for a new picture until its slide has a relationship to it.
pub(super) const NEW_PICTURE: &str = "<!--shara2e7-replace-blip-->";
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
    pub(super) local: Option<Place>,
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
        "sp" | "pic" | "cxnSp" | "grpSp" | "graphicFrame" | "contentPart" => out.push(n),
        _ => {}
    }
}

/// The element that has the place of an object, and its `xfrm`.
pub(crate) fn frame(n: N) -> (N, N) {
    let holder = match n.tag() {
        "graphicFrame" | "contentPart" => n,
        "grpSp" => n.child("grpSpPr"),
        _ => n.child("spPr"),
    };
    (holder, holder.child("xfrm"))
}

/// Lines get a little height in the editor, and none in the file.
fn size(px: f32) -> i64 {
    if px <= 0.01 { 0 } else { px_to_emu(px) }
}

/// Where an object is, its angle, and how it is mirrored.
type Place = (Box2, f32, Flip);

pub(super) fn set_place(patch: &mut Patch, n: N, was: Option<Place>, (b, turn, flip): Place) {
    let (holder, xf) = frame(n);
    if !holder.is_element() {
        return;
    }
    let turned = was.is_none_or(|(_, old, _)| old != turn);
    let turn = (turn.rem_euclid(360.) * 60000.).round() as i64;
    let (off, ext) = (xf.child("off"), xf.child("ext"));
    if !xf.is_element() || !off.is_element() || !ext.is_element() {
        let tag = if n.tag() == "graphicFrame" {
            "p:xfrm"
        } else {
            "a:xfrm"
        };
        let mut rot = if turn == 0 {
            String::new()
        } else {
            format!(r#" rot="{turn}""#)
        };
        rot.push_str(&flip_attrs(flip));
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
    let old = was.map(|(b, ..)| [b.x, b.y, b.w, b.h]);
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
    let old = was.map(|(.., old)| old);
    for (name, on, old) in [
        ("flipH", flip.across, old.map(|old| old.across)),
        ("flipV", flip.down, old.map(|old| old.down)),
    ] {
        if old != Some(on) {
            patch.attr(xf, name, on.then_some("1"));
        }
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
    /// These are the texts of a copy: it has the look, and no links, fields or
    /// formulas.
    copy: bool,
}

impl<'a> Texts<'a> {
    fn new(text: &'a str, object: N<'a>, was: &'a ElementKind, spell: bool) -> Self {
        let old = match was {
            ElementKind::Shape { paragraphs, .. } => paragraphs.iter().collect(),
            _ => vec![],
        };
        Self::of(text, object.range().start, object, old, spell)
    }

    /// The texts in a part of an object that starts at `base`.
    fn of(
        text: &'a str,
        base: usize,
        part: N<'a>,
        old: Vec<&'a TextParagraph>,
        spell: bool,
    ) -> Self {
        let nodes = part
            .descendants()
            .filter(|n| {
                matches!(n.tag(), "p" | "r" | "fld" | "br") || crate::equation::math(*n).is_some()
            })
            .map(|n| ((n.range().start - base) as u32, n))
            .collect();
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
            copy: false,
        }
    }

    /// What else is in a paragraph before `end`: formulas, for example, which
    /// stay where they are while the text around them is edited.
    fn others(&self, out: &mut String, paragraph: N<'a>, end: usize) {
        if self.copy {
            return;
        }
        let known = ["pPr", "r", "fld", "br", "endParaRPr"];
        for n in paragraph.children().filter(Node::is_element) {
            let at = n.range().start;
            if at < end
                && !known.contains(&n.tag())
                && crate::equation::math(n).is_none()
                && self.placed.borrow_mut().insert(at)
            {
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
            && !self.copy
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
            TextAlign::Distribute => "dist",
        };
        let align = (self.spell || p.align != old.align).then_some(align);
        let rtl = (self.spell || p.rtl != old.rtl).then_some(if p.rtl { "1" } else { "0" });
        let direction = (p.rtl, p.rtl != old.rtl);
        let tabs = (p.tabs != old.tabs || (self.spell && !p.tabs.is_empty()))
            .then(|| paragraph::tabs_xml(&p.tabs));
        let pr = n.child("pPr");
        if pr.is_element() {
            let mut patch = Patch::new(self.text);
            for (name, value) in [("algn", align), ("rtl", rtl)] {
                if value.is_some() {
                    patch.attr(pr, name, value);
                }
            }
            paragraph::patch(&mut patch, pr, p.space, old.space);
            lists::patch(&mut patch, pr, &p.list, &old.list, self.spell, direction);
            if let Some(xml) = tabs {
                let old = pr.child("tabLst");
                if old.is_element() {
                    patch.replace(old.range(), xml);
                } else {
                    patch.insert(pr, &["defRPr", "extLst"], &xml);
                }
            }
            out.push_str(&patch.finish(pr.range()));
        } else {
            let (mut attributes, mark) = lists::fresh(&p.list, &old.list, self.spell, direction);
            for (name, value) in [("algn", align), ("rtl", rtl)] {
                if let Some(value) = value {
                    let _ = write!(attributes, r#" {name}="{value}""#);
                }
            }
            let inside = paragraph::fresh(p.space, old.space) + &mark + &tabs.unwrap_or_default();
            if !inside.is_empty() {
                let _ = write!(out, "<a:pPr{attributes}>{inside}</a:pPr>");
            } else if !attributes.is_empty() {
                let _ = write!(out, "<a:pPr{attributes}/>");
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
        let field = |run: &TextRun| {
            !self.copy && known(run).is_some_and(|(n, _)| !matches!(n.tag(), "p" | "r"))
        };
        if p.runs.iter().any(field) {
            return None;
        }
        let same = |run: &TextRun| known(run).is_some_and(|(n, old)| n.tag() == "r" && run == old);
        if !self.spell && !self.copy && p.runs.iter().all(same) {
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
        if run.origin.live.is_none()
            && run.origin.is_field()
            && from.is_some_and(|n| n.tag() == "fld")
            && !run.text.is_empty()
        {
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
        if !self.spell && !self.copy && run == old && n.tag() != "p" && itself {
            out.push_str(self.raw(n));
            return;
        }
        let style = self.style(run, n, old);
        if field && itself && !self.copy && (run.text == old.text || run.origin.live.is_some()) {
            // Update only the cache. Keep the field ID, format and extensions.
            let mut patch = Patch::new(self.text);
            if run.text != old.text {
                let t = n.child("t");
                let xml = format!("<a:t>{}</a:t>", super::escape(&run.text));
                if t.is_element() {
                    patch.replace(t.range(), xml);
                } else {
                    patch.append(n, &xml);
                }
            }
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
            let marks = self.marks(run, old).into_iter();
            let language = self.language(run, old).flatten().map(str::to_owned);
            for (name, value) in marks.chain([("lang", language)]) {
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
            if self.spell || run.effects != old.effects {
                inside.push_str(&crate::write::underline_xml(run.effects));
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
        if let Some(language) = self.language(run, old) {
            patch.attr(pr, "lang", language);
        }
        if run.text != old.text || run.proofing != old.proofing {
            // What a check found in other words says nothing about these.
            patch.attr(pr, "dirty", None);
            patch.attr(pr, "err", None);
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
        let (e, was) = (run.effects, old.effects);
        if (e.line, e.width) != (was.line, was.width)
            || (self.spell
                && !pr.child("uLn").is_element()
                && (e.line.is_some() || e.width.is_some()))
        {
            for n in pr.children().filter(|n| matches!(n.tag(), "uLn" | "uLnTx")) {
                patch.remove(n);
            }
            let xml = crate::write::underline_xml(crate::edit::TextEffects { fill: None, ..e });
            patch.insert(
                pr,
                &AFTER_HIGHLIGHT[2..],
                if xml.is_empty() { "<a:uLnTx/>" } else { &xml },
            );
        }
        if e.fill != was.fill || (self.spell && !pr.child("uFill").is_element() && e.fill.is_some())
        {
            for n in pr
                .children()
                .filter(|n| matches!(n.tag(), "uFill" | "uFillTx"))
            {
                patch.remove(n);
            }
            let xml = crate::write::underline_xml(crate::edit::TextEffects {
                line: None,
                width: None,
                ..e
            });
            patch.insert(
                pr,
                &AFTER_HIGHLIGHT[4..],
                if xml.is_empty() { "<a:uFillTx/>" } else { &xml },
            );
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
        if self.copy {
            let links = ["hlinkClick", "hlinkMouseOver"];
            for link in pr.children().filter(|n| links.contains(&n.tag())) {
                patch.remove(link);
            }
        }
        if empty {
            patch.rename(pr, "a:rPr");
        }
        patch.finish(pr.range())
    }

    fn marks(&self, run: &TextRun, old: &TextRun) -> [(&'static str, Option<String>); 9] {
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
                (run.underline_name() != old.underline_name() || (all && run.underline))
                    .then(|| run.underline_name().to_owned()),
            ),
            (
                "strike",
                (run.strike_name() != old.strike_name() || (all && run.strike))
                    .then(|| run.strike_name().to_owned()),
            ),
            (
                "cap",
                (run.capitals() != old.capitals() || (all && run.capitals() != "none"))
                    .then(|| run.capitals().to_owned()),
            ),
            (
                "baseline",
                (run.baseline != old.baseline || (all && run.baseline != 0))
                    .then(|| run.baseline.to_string()),
            ),
            (
                "spc",
                (all || run.spacing != old.spacing).then(|| run.spacing.to_string()),
            ),
            (
                "noProof",
                (run.proofing.off != old.proofing.off).then(|| on(run.proofing.off)),
            ),
        ]
    }

    /// The language to say, or to say no more. None when it stays as it is: a
    /// text that nobody changed keeps what its file says.
    fn language<'r>(&self, run: &'r TextRun, old: &TextRun) -> Option<Option<&'r str>> {
        let own = &run.proofing;
        if !self.spell && run.text == old.text && own.language == old.proofing.language {
            return None;
        }
        let now = own.saved(&run.text);
        (self.spell || now != old.proofing.language.as_deref()).then_some(now)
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
    worn: Option<&super::Worn>,
    joints: [Option<usize>; 2],
) -> Result<(String, [(LossKind, usize); 2])> {
    let mut patch = Patch::new(text);
    el.object_info().patch(&mut patch, object);
    if let Some(link) = &el.connector
        && el.rerouted()
    {
        let pr = object.child("spPr");
        let old = pr
            .children()
            .find(|n| matches!(n.tag(), "prstGeom" | "custGeom"));
        let xml = link.preset.xml();
        if let Some(old) = old {
            patch.replace(old.range(), xml);
        } else {
            patch.insert(
                pr,
                &["noFill", "solidFill", "ln", "effectLst", "extLst"],
                &xml,
            );
        }
    }
    for (tag, joint) in ["stCxn", "endCxn"].into_iter().zip(joints) {
        if let Some(joint) = joint {
            for n in object.descendants().filter(|n| n.tag() == tag) {
                patch.attr(n, "idx", Some(&joint.to_string()));
            }
        }
    }
    if let Some(worn) = worn {
        let body = object.child("txBody");
        let parts = [
            ("bodyPr", &worn.frame, &["lstStyle", "p"][..]),
            ("lstStyle", &worn.levels, &["p"][..]),
        ];
        for (tag, xml, later) in parts {
            let old = body.child(tag);
            if old.is_element() {
                patch.replace(old.range(), xml.as_str());
            } else {
                patch.insert(body, later, xml);
            }
        }
    }
    let binding = el
        .binding
        .as_ref()
        .filter(|b| b.changed && !b.detached && el.groups.is_empty());
    if let Some(binding) = binding {
        let ph = object.find("ph");
        if ph.is_element() {
            patch.replace(ph.range(), binding.xml());
        }
    }
    if spell.free {
        for n in object.descendants() {
            match n.tag() {
                "ph" => patch.remove(n),
                "spLocks" => patch.attr(n, "noGrp", None),
                _ => {}
            }
        }
    }
    let place = spell.local.unwrap_or((el.bounds, el.rotation_deg, el.flip));
    let before = (was.bounds, was.rotation_deg, was.flip);
    if object.tag() == "sp" && binding.is_some_and(|b| b.inherits(el)) {
        let xf = frame(object).1;
        if xf.is_element() {
            patch.remove(xf);
        }
    } else if !matches!(&el.kind, ElementKind::Kept { hidden: true, .. })
        && (binding.is_some() || spell.place || place != before)
    {
        let mut nodes = vec![];
        placed(object, &mut nodes);
        let old = (!spell.place && binding.is_none()).then_some(before);
        for n in nodes {
            set_place(&mut patch, n, old, place);
        }
    }
    let texts = Texts::new(text, object, &was.kind, spell.text);
    match (&el.kind, &was.kind) {
        (ElementKind::Chart(a), ElementKind::Chart(b)) if a != b => {
            // A chart of the newer form stands beside a fallback. The new one
            // gets its own, so only the frame that was shown stays.
            let frame = object
                .descendants()
                .find(|n| n.tag() == "graphicFrame")
                .context("missing chart frame")?;
            let (all, kept) = (object.range(), frame.range());
            if all != kept {
                patch.replace(all.start..kept.start, "");
                patch.replace(kept.end..all.end, "");
            }
            let data = frame.child("graphic").child("graphicData");
            ensure!(data.is_element(), "missing chart data");
            patch.replace(data.range(), crate::chart::FRAME_DATA)
        }
        (ElementKind::SmartArt(a), ElementKind::SmartArt(b))
            if a != b || (el.bounds.w, el.bounds.h) != (was.bounds.w, was.bounds.h) =>
        {
            // The picture is made for one size, like in PowerPoint.
            let data = object.child("graphic").child("graphicData");
            ensure!(data.is_element(), "missing diagram data");
            patch.replace(data.range(), crate::chart::FRAME_DATA)
        }
        (
            ElementKind::Shape {
                shape,
                fill,
                stroke,
                paragraphs,
            },
            ElementKind::Shape {
                shape: old_shape,
                fill: old_fill,
                stroke: old_stroke,
                paragraphs: old,
            },
        ) => {
            let object = if object.tag() == "AlternateContent" {
                object.child("Choice").child("sp")
            } else {
                object
            };
            let pr = object.child("spPr");
            let own = pr
                .children()
                .find(|n| matches!(n.tag(), "custGeom" | "prstGeom"));
            let (ready, old_ready) = (shape.ready(), old_shape.ready());
            // What its layout gave it does not come along either.
            let given = spell.paint && own.is_none() && ready != ShapeKind::Rect.ready();
            if let ShapeKind::Custom(path) = shape
                && (shape != old_shape || own.is_none())
            {
                match own {
                    Some(n) => patch.replace(n.range(), path.xml()),
                    None => patch.insert(
                        pr,
                        &[&PAINTS[..], &["ln"], &AFTER_LINE[..]].concat(),
                        &path.xml(),
                    ),
                }
            } else if let Some(ready) = ready.filter(|_| given || ready != old_ready) {
                match own {
                    Some(n) => patch.replace(n.range(), ready.xml()),
                    None => {
                        let later = [&PAINTS[..], &["ln"], &AFTER_LINE[..]].concat();
                        patch.insert(pr, &later, &ready.xml());
                    }
                }
            }
            if (spell.paint && el.appearance.angle.is_none() && el.appearance.opacity.is_none())
                || fill != old_fill
            {
                let paint = fill.map_or("<a:noFill/>".into(), color);
                let later = [&["ln"], &AFTER_LINE[..]].concat();
                repaint(&mut patch, pr, &paint, &later);
            }
            if let Some(xml) = worn.and_then(|worn| worn.line.as_deref()) {
                match pr.child("ln") {
                    old if old.is_element() => patch.replace(old.range(), xml),
                    _ => patch.insert(pr, &AFTER_LINE, xml),
                }
            } else if spell.paint || stroke != old_stroke {
                let known = (!spell.paint).then_some(*old_stroke);
                line(&mut patch, pr, known, *stroke);
            }
            let body = object.child("txBody");
            let framed = el.text_frame != was.text_frame;
            if body.is_element() {
                if !texts.same(paragraphs, old) {
                    set_paragraphs(&mut patch, body, &texts.write(paragraphs)?);
                }
                if framed && worn.is_none() {
                    let frame = body.child("bodyPr");
                    if frame.is_element() {
                        el.text_frame.patch(&was.text_frame, &mut patch, frame);
                    } else {
                        let frame = if was.placeholder {
                            el.text_frame.xml_over(&was.text_frame)
                        } else {
                            el.text_frame.xml()
                        };
                        patch.insert(body, &["lstStyle", "p"], &frame);
                    }
                }
            } else if !(texts.same(paragraphs, old) || paragraphs.is_empty())
                || (framed && object.tag() == "sp")
            {
                let mut lines = texts.write(paragraphs)?;
                if lines.is_empty() {
                    lines.push_str("<a:p/>");
                }
                let frame = if was.placeholder && worn.is_none() {
                    el.text_frame.xml_over(&was.text_frame)
                } else {
                    el.text_frame.xml()
                };
                patch.insert(
                    object,
                    &["extLst"],
                    &format!("<p:txBody>{frame}<a:lstStyle/>{lines}</p:txBody>"),
                );
            }
        }
        (ElementKind::Kept { stroke, .. }, ElementKind::Kept { stroke: old, .. })
            if stroke != old =>
        {
            line(&mut patch, object.child("spPr"), Some(*old), *stroke);
        }
        (ElementKind::Table { .. }, ElementKind::Table { .. }) => {
            let (fixed, unlinked) =
                table::write(&mut patch, text, object, was, &el.kind, spell.text)?;
            texts.fixed.set(fixed);
            texts.unlinked.set(unlinked);
        }
        (
            ElementKind::Image {
                bytes,
                crop,
                effects,
                lock_ratio,
                ..
            },
            ElementKind::Image {
                bytes: old_bytes,
                crop: old_crop,
                effects: old_effects,
                lock_ratio: old_lock,
                ..
            },
        ) => {
            let name = object.child("nvPicPr");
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
                // A replacement must not keep the old vector source or its effects.
                patch.replace(blip.range(), NEW_PICTURE);
            }
            if effects != old_effects {
                use crate::write::{picture_fx, picture_geom, picture_line};
                let pr = object.child("spPr");
                if effects.mask != old_effects.mask {
                    // A shape of its own is a geometry too, and there can be only one.
                    let mut forms = pr
                        .children()
                        .filter(|n| matches!(n.tag(), "prstGeom" | "custGeom"));
                    let xml = picture_geom(*effects);
                    if let Some(form) = forms.next() {
                        patch.replace(form.range(), xml);
                        for more in forms {
                            patch.remove(more);
                        }
                    } else {
                        patch.insert(
                            pr,
                            &["noFill", "solidFill", "ln", "effectLst", "extLst"],
                            &xml,
                        );
                    }
                }
                if (effects.border, effects.border_color)
                    != (old_effects.border, old_effects.border_color)
                {
                    let line = pr.child("ln");
                    let xml = picture_line(*effects);
                    if line.is_element() {
                        patch.replace(line.range(), xml);
                    } else if !xml.is_empty() {
                        patch.insert(pr, &AFTER_LINE, &xml);
                    }
                }
                let xml = picture_fx(*effects);
                if bytes == old_bytes && xml != picture_fx(*old_effects) {
                    for child in blip.children().filter(|c| {
                        matches!(
                            c.tag(),
                            "lum" | "hsl" | "alphaModFix" | "grayscl" | "duotone" | "clrChange"
                        )
                    }) {
                        patch.remove(child);
                    }
                    if !xml.is_empty() {
                        patch.insert(blip, &["extLst"], &xml);
                    }
                }
            }
            if crop != old_crop {
                let cuts = if crop.is_none() {
                    String::new()
                } else {
                    crate::write::crop_xml(crop)
                };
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

/// What comes after the outline of a shape.
pub(super) const AFTER_LINE: [&str; 5] = ["effectLst", "effectDag", "scene3d", "sp3d", "extLst"];

/// The paint of an outline, or that there is none.
pub(super) fn line_paint(stroke: Option<Outline>) -> String {
    stroke.map_or("<a:noFill/>".into(), |(ink, _)| color(ink))
}

/// Change the outline of a shape or the line of a connector. Only what differs
/// from `known`, the outline it had, is written: a new width leaves a theme
/// colour or a gradient alone, a new colour the width, and both the dashes, the
/// corners and the arrowheads. So what comes from the style or the layout still
/// does. The rest stays without an outline too, for when it comes back.
/// Everything is written when it is not `known`.
fn line(patch: &mut Patch, pr: N, known: Option<Option<Outline>>, stroke: Option<Outline>) {
    let paint = line_paint(stroke);
    let width = stroke.map(|(_, width)| crate::write::line_width(width).to_string());
    let old = pr.child("ln");
    if !old.is_element() {
        let both = known.flatten().zip(stroke);
        let same_ink = both.is_some_and(|(was, now)| was.0 == now.0);
        let same_width = both.is_some_and(|(was, now)| was.1 == now.1);
        let width = width
            .filter(|_| !same_width)
            .map_or(String::new(), |w| format!(r#" w="{w}""#));
        let xml = if same_ink {
            format!("<a:ln{width}/>")
        } else {
            format!("<a:ln{width}>{paint}</a:ln>")
        };
        patch.insert(pr, &AFTER_LINE, &xml);
        return;
    }
    let ink = |line: Option<Outline>| line.map(|(ink, _)| ink);
    let size = |line: Option<Outline>| line.map(|(_, width)| width);
    if width.is_some() && known.map(size) != Some(size(stroke)) {
        patch.attr(old, "w", width.as_deref());
    }
    if known.map(ink) != Some(ink(stroke)) {
        let after = [
            "prstDash", "custDash", "round", "bevel", "miter", "headEnd", "tailEnd", "extLst",
        ];
        repaint(patch, old, &paint, &after);
    }
}

/// The colour and the width of an outline.
type Outline = ([u8; 4], f32);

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

/// Replace only the requested choices, leaving custom dashes, end sizes,
/// extensions and inherited properties alone on unrelated edits.
pub(super) fn decorate(
    text: &str,
    object: N,
    look: &crate::edit::Appearance,
    picture: Option<&str>,
) -> Result<String> {
    use crate::edit::{Brush, CAPS, COMPOUNDS, DASHES, ENDS, JOINS, PATTERNS};
    let mut patch = Patch::new(text);
    let pr = object.child("spPr");
    ensure!(pr.is_element(), "missing shape properties");
    if let Some(angle) = look.angle {
        let lin = pr.child("gradFill").child("lin");
        ensure!(lin.is_element(), "missing gradient");
        patch.attr(lin, "ang", Some(&(u32::from(angle) * 60000).to_string()));
    }
    if let Some(alpha) = look.opacity {
        let blip = pr.child("blipFill").child("blip");
        ensure!(blip.is_element(), "missing picture fill");
        let old = blip.child("alphaModFix");
        let value = (u32::from(alpha) * 100000 + 127) / 255;
        if old.is_element() {
            patch.attr(old, "amt", Some(&value.to_string()));
        } else {
            patch.insert(
                blip,
                &["extLst"],
                &format!(r#"<a:alphaModFix amt="{value}"/>"#),
            );
        }
    }
    let mut fill_ref = None;
    if let Some(fill) = &look.fill {
        let xml = match fill {
            Brush::Solid(None) => "<a:noFill/>".into(),
            Brush::Solid(Some(c)) => format!("<a:solidFill>{}</a:solidFill>", c.xml()),
            Brush::Linear(_, stops) | Brush::Radial(_, stops) => {
                let list = stops
                    .iter()
                    .map(|(pos, c)| format!(r#"<a:gs pos="{pos}">{}</a:gs>"#, c.xml()))
                    .collect::<String>();
                let way = match fill {
                    Brush::Linear(angle, _) => {
                        format!(r#"<a:lin ang="{}" scaled="0"/>"#, u32::from(*angle) * 60000)
                    }
                    Brush::Radial(radial, _) => radial.xml(),
                    _ => String::new(),
                };
                format!("<a:gradFill><a:gsLst>{list}</a:gsLst>{way}</a:gradFill>")
            }
            Brush::Pattern(i, a, b) => format!(
                r#"<a:pattFill prst="{}"><a:fgClr>{}</a:fgClr><a:bgClr>{}</a:bgClr></a:pattFill>"#,
                PATTERNS[*i],
                a.xml(),
                b.xml()
            ),
            Brush::Picture(_, _, _, tile) => {
                let mode = if *tile {
                    "<a:tile/>"
                } else {
                    "<a:stretch><a:fillRect/></a:stretch>"
                };
                let blip = picture.context("missing picture")?;
                format!("<a:blipFill>{blip}{mode}</a:blipFill>")
            }
            Brush::Style(i, c) => {
                fill_ref = Some((*i, *c));
                String::new()
            }
        };
        repaint(&mut patch, pr, &xml, &[&["ln"][..], &AFTER_LINE].concat());
    }
    let style = object.child("style");
    if fill_ref.is_some() || look.line_style.is_some() {
        let mut refs = String::new();
        for (tag, value) in [("lnRef", look.line_style), ("fillRef", fill_ref)] {
            let reference = value.map_or_else(
                || format!(r#"<a:{tag} idx="0"/>"#),
                |(i, c)| format!(r#"<a:{tag} idx="{i}">{}</a:{tag}>"#, c.xml()),
            );
            if style.is_element() {
                if value.is_some() {
                    let old = style.child(tag);
                    if old.is_element() {
                        patch.replace(old.range(), reference);
                    } else {
                        patch.insert(
                            style,
                            if tag == "lnRef" {
                                &["fillRef", "effectRef", "fontRef"]
                            } else {
                                &["effectRef", "fontRef"]
                            },
                            &reference,
                        );
                    }
                }
            } else {
                refs.push_str(&reference);
            }
        }
        if !style.is_element() {
            patch.insert(object,&["txBody","extLst"],&format!(r#"<p:style>{refs}<a:effectRef idx="0"/><a:fontRef idx="minor"><a:schemeClr val="tx1"/></a:fontRef></p:style>"#));
        }
    }
    let old = pr.child("ln");
    let blank = r#"<a:ln xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"/>"#;
    let doc = roxmltree::Document::parse(blank)?;
    let reset = look.line_style.is_some();
    let fresh = reset || !old.is_element();
    let ln = if fresh { doc.root_element() } else { old };
    let mut pen = Patch::new(if fresh { blank } else { text });
    if let Some(w) = look.width {
        pen.attr(ln, "w", Some(&crate::write::line_width(w).to_string()));
    }
    if let Some(i) = look.cap {
        pen.attr(ln, "cap", Some(CAPS[i]));
    }
    if let Some(i) = look.compound {
        pen.attr(ln, "cmpd", Some(COMPOUNDS[i]));
    }
    let order = [
        "prstDash", "custDash", "round", "bevel", "miter", "headEnd", "tailEnd", "extLst",
    ];
    if let Some(ink) = look.ink {
        let xml = ink.map_or_else(
            || "<a:noFill/>".into(),
            |c| format!("<a:solidFill>{}</a:solidFill>", c.xml()),
        );
        repaint(&mut pen, ln, &xml, &order);
    }
    for (range, xml) in [
        (
            0..2,
            look.dash
                .map(|i| format!(r#"<a:prstDash val="{}"/>"#, DASHES[i])),
        ),
        (2..5, look.join.map(|i| format!("<a:{}/>", JOINS[i]))),
    ] {
        if let Some(xml) = xml {
            if let Some(n) = ln
                .children()
                .find(|n| order[range.clone()].contains(&n.tag()))
            {
                pen.replace(n.range(), xml);
            } else {
                pen.insert(ln, &order[range.end..], &xml);
            }
        }
    }
    for (j, choice) in look.ends.iter().enumerate() {
        if let Some(i) = choice {
            let tag = order[5 + j];
            let end = ln.child(tag);
            if end.is_element() {
                pen.attr(end, "type", Some(ENDS[*i]));
            } else {
                pen.insert(
                    ln,
                    &order[6 + j..],
                    &format!(r#"<a:{tag} type="{}"/>"#, ENDS[*i]),
                );
            }
        }
    }
    if reset || !pen.is_empty() {
        let xml = if reset && pen.is_empty() {
            String::new()
        } else {
            pen.finish(ln.range())
        };
        if old.is_element() {
            patch.replace(old.range(), xml);
        } else {
            patch.insert(pr, &AFTER_LINE, &xml);
        }
    }
    effects(&mut patch, object, look.effects);
    Ok(patch.finish(object.range()))
}

const AFTER_WARP: &[&str] = &[
    "noAutofit",
    "normAutofit",
    "spAutoFit",
    "scene3d",
    "sp3d",
    "flatTx",
    "extLst",
];

pub(super) fn restore_effects(text: &str, object: N, fx: &crate::edit::OriginalEffects) -> String {
    let mut patch = Patch::new(text);
    let body = object.child("txBody");
    if !fx.shape.is_empty() {
        patch.insert(object.child("spPr"), &["extLst"], &fx.shape);
    }
    let bp = body.child("bodyPr");
    if bp.is_element() && !fx.body.is_empty() {
        patch.insert(bp, AFTER_WARP, &fx.body);
    }
    if bp.is_element() && !fx.depth.is_empty() {
        patch.insert(bp, &["extLst"], &fx.depth);
    }
    if body.is_element() {
        for (pr, xml) in body
            .descendants()
            .filter(|n| n.tag() == "rPr")
            .zip(&fx.runs)
        {
            if !xml.is_empty() {
                for child in pr.children().filter(|c| PAINTS.contains(&c.tag())) {
                    patch.remove(child);
                }
                patch.insert(pr, AFTER_TEXT_PAINT, xml);
            }
        }
    }
    patch.finish(object.range())
}

fn change_list(patch: &mut Patch, pr: N, choices: [Option<usize>; 6]) {
    let list = pr.child("effectLst");
    let mut added = String::new();
    // DrawingML orders the glow before shadows, reflection and soft edges.
    for (i, tag, later) in [
        (
            1,
            "glow",
            &[
                "innerShdw",
                "outerShdw",
                "prstShdw",
                "reflection",
                "softEdge",
            ][..],
        ),
        (0, "outerShdw", &["reflection", "softEdge"][..]),
        (2, "reflection", &["softEdge"][..]),
        (3, "softEdge", &[][..]),
    ] {
        let Some(value) = choices[i] else { continue };
        if list.is_element() {
            for old in list.children().filter(|c| {
                c.tag() == tag || (i == 0 && matches!(c.tag(), "innerShdw" | "prstShdw"))
            }) {
                patch.remove(old);
            }
        }
        if value == 0 {
            continue;
        }
        let radius = value * 50800;
        let xml = match i {
            0 => format!(
                r#"<a:outerShdw blurRad="{radius}" dist="{radius}" dir="2700000" rotWithShape="0"><a:srgbClr val="000000"><a:alpha val="42000"/></a:srgbClr></a:outerShdw>"#
            ),
            1 => format!(
                r#"<a:glow rad="{radius}"><a:srgbClr val="38BDF8"><a:alpha val="80000"/></a:srgbClr></a:glow>"#
            ),
            2 => format!(
                r#"<a:reflection stA="{}" endA="0" endPos="65000" dist="25400" dir="5400000" sy="-100000" algn="bl" rotWithShape="0"/>"#,
                value * 30000
            ),
            _ => format!(r#"<a:softEdge rad="{radius}"/>"#),
        };
        if list.is_element() {
            patch.insert(list, later, &xml);
        } else {
            added.push_str(&xml);
        }
    }
    if !list.is_element() && choices[..4].iter().any(Option::is_some) {
        let xml = format!("<a:effectLst>{added}</a:effectLst>");
        let dag = pr.child("effectDag");
        if dag.is_element() {
            patch.replace(dag.range(), xml);
        } else {
            patch.insert(pr, &["scene3d", "sp3d", "extLst"], &xml);
        }
    }
}

fn effects(patch: &mut Patch, object: N, choices: [Option<usize>; 6]) {
    let body = object.child("txBody");
    let pr = object.child("spPr");
    if choices[..4].iter().any(Option::is_some) {
        let mut targeted = false;
        if body.is_element() {
            for props in body.descendants().filter(|n| {
                matches!(n.tag(), "rPr" | "defRPr")
                    && n.child("effectLst").is_element()
                    && n.child("effectLst").children().any(|c| c.is_element())
            }) {
                change_list(patch, props, choices);
                targeted = true;
            }
        }
        if !targeted
            || (pr.child("effectLst").is_element()
                && pr.child("effectLst").children().any(|c| c.is_element()))
        {
            change_list(patch, pr, choices);
        }
    }
    if !body.is_element() {
        return;
    }
    if let Some(i) = choices[5] {
        let kind = ["textNoShape", "textArchUp", "textArchDown", "textWave1"][i];
        let bp = body.child("bodyPr");
        let xml = format!(r#"<a:prstTxWarp prst="{kind}"><a:avLst/></a:prstTxWarp>"#);
        let old = bp.child("prstTxWarp");
        if old.is_element() {
            patch.replace(old.range(), xml);
        } else if bp.is_element() {
            patch.insert(bp, AFTER_WARP, &xml);
        } else {
            patch.insert(
                body,
                &["lstStyle", "p"],
                &format!("<a:bodyPr>{xml}</a:bodyPr>"),
            );
        }
    }
    if let Some(i) = choices[4] {
        let (ink, edge) = [("202020", ""), ("38BDF8", "123A72"), ("FFCA45", "92400E")][i];
        let line = if edge.is_empty() {
            "<a:ln><a:noFill/></a:ln>".to_owned()
        } else {
            format!(r#"<a:ln w="9525"><a:solidFill><a:srgbClr val="{edge}"/></a:solidFill></a:ln>"#)
        };
        let paint = format!(r#"<a:solidFill><a:srgbClr val="{ink}"/></a:solidFill>"#);
        for run in body
            .descendants()
            .filter(|n| matches!(n.tag(), "r" | "fld"))
        {
            let props = run.child("rPr");
            if !props.is_element() {
                patch.insert(run, &["pPr", "t"], &format!("<a:rPr>{line}{paint}</a:rPr>"));
                continue;
            }
            for c in props
                .children()
                .filter(|c| c.tag() == "ln" || PAINTS.contains(&c.tag()))
            {
                patch.remove(c);
            }
            patch.insert(props, AFTER_TEXT_PAINT, &format!("{line}{paint}"));
        }
    }
}
