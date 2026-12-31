// SPDX-License-Identifier: MPL-2.0
//! SmartArt that can be edited: an outline of labels, and a family that says
//! how the labels are laid out. Where every box goes follows from the outline
//! alone, so the same outline always gives the same picture.
use crate::Box2;
use anyhow::{Result, ensure};
use std::sync::Arc;

mod layout;
mod office;
use layout::{Mark, Part};
pub(crate) use office::{DRAWING_RELATION, Look, NS, colors_xml, drawing_id, style_xml};

/// More than this many boxes can't be read on a slide.
pub const MAX_NODES: usize = 64;
/// How many steps a label can stand below the first ones.
pub const MAX_LEVEL: usize = 6;
const MAX_LABEL_BYTES: usize = 2048;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Hierarchy,
    List,
    Process,
    Cycle,
}

impl Family {
    pub const ALL: [Self; 4] = [Self::Hierarchy, Self::List, Self::Process, Self::Cycle];

    pub fn id(self) -> &'static str {
        match self {
            Self::Hierarchy => "hierarchy",
            Self::List => "list",
            Self::Process => "process",
            Self::Cycle => "cycle",
        }
    }
    pub fn name(self, ar: bool) -> &'static str {
        let (arabic, english) = match self {
            Self::Hierarchy => ("هرمي", "Hierarchy"),
            Self::List => ("قائمة", "List"),
            Self::Process => ("خطوات", "Process"),
            Self::Cycle => ("دورة", "Cycle"),
        };
        if ar { arabic } else { english }
    }
}

/// One label and how far below the first ones it stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node {
    pub text: String,
    pub level: usize,
    /// An assistant in an organization chart.
    pub(crate) assistant: bool,
    /// The formatted text of the opened file, for as long as its words stay.
    pub(crate) kept: Option<Arc<Kept>>,
}
#[derive(Debug, PartialEq)]
pub(crate) struct Kept {
    pub text: String,
    pub xml: String,
}
impl Node {
    pub fn new(text: impl Into<String>, level: usize) -> Self {
        Self {
            text: text.into(),
            level,
            ..Default::default()
        }
    }
}

/// A diagram as an outline, with every label after the one it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct SmartArt {
    family: Family,
    pub(crate) nodes: Vec<Node>,
    pub rtl: bool,
    /// The layout the file names, which can be one of many in a family.
    pub(crate) layout: String,
    /// What that layout calls the diagram as a whole.
    pub(crate) whole: String,
}
/// What our own layouts call it.
const WHOLE: &str = "diagram";

impl SmartArt {
    pub fn new(family: Family, nodes: Vec<Node>, rtl: bool) -> Result<Self> {
        let art = Self {
            family,
            nodes,
            rtl,
            layout: office::layout_id(family).into(),
            whole: WHOLE.into(),
        };
        art.validate()?;
        Ok(art)
    }

    /// Three labels to begin with.
    pub fn starter(family: Family, rtl: bool) -> Self {
        let name = if rtl { "عنصر" } else { "Item" };
        let nodes = (1..=3)
            .map(|i| {
                let level = usize::from(family == Family::Hierarchy && i > 1);
                Node::new(format!("{name} {i}"), level)
            })
            .collect();
        Self {
            family,
            nodes,
            rtl,
            layout: office::layout_id(family).into(),
            whole: WHOLE.into(),
        }
    }

    pub fn family(&self) -> Family {
        self.family
    }
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// The first label of an outline stands at the edge, and no label is more
    /// than one step below the one before it.
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=MAX_NODES).contains(&self.nodes.len()),
            "diagram item limit"
        );
        ensure!(
            self.nodes.iter().all(|n| n.text.len() <= MAX_LABEL_BYTES),
            "diagram label too long"
        );
        let mut above = None;
        for node in &self.nodes {
            let most = above.map_or(0, |level: usize| level + 1);
            ensure!(
                node.level <= most.min(MAX_LEVEL),
                "a diagram label has nothing to belong to"
            );
            above = Some(node.level);
        }
        Ok(())
    }

    /// The label at a place and everything that belongs to it.
    fn branch(&self, at: usize) -> std::ops::Range<usize> {
        let level = self.nodes[at].level;
        let end = self.nodes[at + 1..]
            .iter()
            .position(|n| n.level <= level)
            .map_or(self.nodes.len(), |i| at + 1 + i);
        at..end
    }

    fn has(&self, at: usize) -> Result<()> {
        ensure!(at < self.nodes.len(), "missing diagram item");
        Ok(())
    }

    /// Change the outline, or leave it as it was when the change can't be made.
    fn change<R>(&mut self, edit: impl FnOnce(&mut Vec<Node>) -> R) -> Result<R> {
        let before = self.nodes.clone();
        let done = edit(&mut self.nodes);
        if let Err(error) = self.validate() {
            self.nodes = before;
            return Err(error);
        }
        Ok(done)
    }

    /// Lay the same outline out another way.
    pub fn set_family(&mut self, family: Family) {
        if self.family != family {
            self.family = family;
            self.layout = office::layout_id(family).into();
            self.whole = WHOLE.into();
        }
    }

    /// A new label beside one and after all that belongs to it. Returns where
    /// it is.
    pub fn add(&mut self, after: usize, text: impl Into<String>) -> Result<usize> {
        self.has(after)?;
        let (at, level) = (self.branch(after).end, self.nodes[after].level);
        let node = Node::new(text, level);
        self.change(|nodes| nodes.insert(at, node))?;
        Ok(at)
    }

    /// A new last label below one.
    pub fn add_below(&mut self, parent: usize, text: impl Into<String>) -> Result<usize> {
        self.has(parent)?;
        let (at, level) = (self.branch(parent).end, self.nodes[parent].level + 1);
        let node = Node::new(text, level);
        self.change(|nodes| nodes.insert(at, node))?;
        Ok(at)
    }

    /// Take a label out. What belonged to it moves up to its place.
    pub fn remove(&mut self, at: usize) -> Result<()> {
        self.has(at)?;
        let branch = self.branch(at);
        self.change(|nodes| {
            for node in &mut nodes[branch.start + 1..branch.end] {
                node.level -= 1;
            }
            nodes.remove(at);
        })
    }

    pub fn relabel(&mut self, at: usize, text: impl Into<String>) -> Result<()> {
        self.has(at)?;
        let text = text.into();
        self.change(|nodes| nodes[at].text = text)
    }

    /// Whether [`Self::shift`] would do something.
    pub fn can_shift(&self, at: usize, down: bool) -> bool {
        self.neighbour(at, down).is_some()
    }

    /// The label beside this one that belongs to the same one.
    fn neighbour(&self, at: usize, down: bool) -> Option<usize> {
        let level = self.nodes.get(at)?.level;
        if down {
            let next = self.branch(at).end;
            (self.nodes.get(next)?.level == level).then_some(next)
        } else {
            self.nodes[..at]
                .iter()
                .rposition(|n| n.level <= level)
                .filter(|i| self.nodes[*i].level == level)
        }
    }

    /// Change places with the one before or after it, together with all that
    /// belongs to each. Returns where the label is now.
    pub fn shift(&mut self, at: usize, down: bool) -> Result<usize> {
        self.has(at)?;
        let Some(other) = self.neighbour(at, down) else {
            return Ok(at);
        };
        let (first, second) = (self.branch(at.min(other)), self.branch(at.max(other)));
        let (before, after) = (first.len(), second.len());
        self.change(|nodes| nodes[first.start..second.end].rotate_left(before))?;
        Ok(if down { at + after } else { other })
    }

    pub fn can_promote(&self, at: usize) -> bool {
        self.nodes.get(at).is_some_and(|n| n.level > 0)
    }

    /// One step up, with all that belongs to it.
    pub fn promote(&mut self, at: usize) -> Result<()> {
        ensure!(self.can_promote(at), "already a first label");
        let branch = self.branch(at);
        self.change(|nodes| {
            for node in &mut nodes[branch] {
                node.level -= 1;
            }
        })
    }

    pub fn can_demote(&self, at: usize) -> bool {
        self.neighbour(at, false).is_some()
            && self.nodes[self.branch(at)]
                .iter()
                .all(|n| n.level < MAX_LEVEL)
    }

    /// One step down, below the one before it, with all that belongs to it.
    pub fn demote(&mut self, at: usize) -> Result<()> {
        ensure!(self.can_demote(at), "no label to belong to");
        let branch = self.branch(at);
        self.change(|nodes| {
            for node in &mut nodes[branch] {
                node.level += 1;
            }
        })
    }

    pub fn depth(&self) -> usize {
        1 + self.nodes.iter().map(|n| n.level).max().unwrap_or(0)
    }

    pub(crate) fn bytes(&self) -> usize {
        self.nodes.iter().map(|n| n.text.len()).sum()
    }

    /// The outline as lines of text, for people who can't see it.
    pub fn summary(&self, ar: bool) -> String {
        let labels = self
            .nodes
            .iter()
            .map(|n| n.text.replace('\n', " "))
            .collect::<Vec<_>>();
        let (name, count) = (self.family.name(ar), labels.len());
        if ar {
            format!(
                "رسم SmartArt {name}، عدد العناصر {count}: {}",
                labels.join("، ")
            )
        } else {
            format!("{name} SmartArt, {count} items: {}", labels.join(", "))
        }
    }

    pub(crate) fn search_regions(&self) -> Arc<[crate::find::Region]> {
        self.nodes
            .iter()
            .filter(|n| !n.text.trim().is_empty())
            .map(|n| crate::find::Region {
                source: crate::find::Source::SmartArt,
                relative: Box2::new(0., 0., 1., 1.),
                text: n.text.clone(),
            })
            .collect()
    }

    /// What changed, for the logs: counts and kinds only.
    pub(crate) fn event(&self) -> crate::diagnostics::Event {
        crate::diagnostics::Event::DiagramEdit {
            diagram_layout: self.family.id(),
            node_count: self.nodes.len(),
            depth: self.depth(),
            rtl: self.rtl,
        }
    }
}

impl SmartArt {
    /// The picture as ordinary shapes, for a format without diagrams. The
    /// colors are the accent and the light and dark ones of the design.
    pub(crate) fn shapes(
        &self,
        frame: Box2,
        [accent, light, dark]: [crate::Color; 3],
    ) -> Vec<crate::edit::SlideElement> {
        use crate::edit::{Anchor, ElementKind, Ready, ShapeKind, SlideElement, TextAlign};
        let tint = |share: f32| {
            let mut color = accent;
            for channel in &mut color[..3] {
                *channel = (255. - (255. - f32::from(*channel)) * share).round() as u8;
            }
            color
        };
        self.parts(frame.w, frame.h)
            .into_iter()
            .map(|part| {
                let b = part.bounds;
                let bounds = Box2::new(frame.x + b.x, frame.y + b.y, b.w, b.h);
                let (fill, stroke, ink) = match part.mark {
                    Mark::Node => (Some(accent), Some((light, 1.33)), light),
                    Mark::Detail => (Some(tint(0.2)), None, dark),
                    Mark::Arrow => (Some(tint(0.6)), None, dark),
                    Mark::Line => (None, Some((accent, 2.)), dark),
                };
                let mut paragraphs = vec![];
                for (node, _) in &part.lines {
                    for line in self.nodes[*node].text.split('\n') {
                        let rtl = self.rtl || crate::chart::arabic(line);
                        let mut p =
                            crate::edit::TextParagraph::plain(line.to_owned(), part.size, rtl);
                        p.align = match (part.mark, rtl) {
                            (Mark::Detail, true) => TextAlign::Right,
                            (Mark::Detail, false) => TextAlign::Left,
                            _ => TextAlign::Center,
                        };
                        for run in &mut p.runs {
                            run.color = ink;
                        }
                        paragraphs.push(p);
                    }
                }
                let shape = match part.shape {
                    "line" => ShapeKind::Line,
                    name => Ready::find(name)
                        .map_or(ShapeKind::Rect, |shape| ShapeKind::of(shape, false)),
                };
                let mut el = SlideElement::fresh(
                    bounds,
                    ElementKind::Shape {
                        shape,
                        fill,
                        stroke,
                        paragraphs,
                    },
                );
                el.rotation_deg = part.turn;
                el.text_frame.anchor = Anchor::Middle;
                el
            })
            .collect()
    }
}
