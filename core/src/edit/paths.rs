// SPDX-License-Identifier: MPL-2.0
//! A draft uses slide coordinates. Committed outlines use fractions of the
//! object's box, so resizing and undo never resample a curve.
use super::*;
use crate::usvg::tiny_skia_path::PathSegment;
use crate::{Element, N, paint::MAX_PATH_POINTS};
mod boolean;
use boolean::{Member, Ring, Side};
use std::fmt::Write;

type P = [f32; 2];
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outline(Vec<Contour>);
#[derive(Debug, Clone, Default, PartialEq)]
struct Contour {
    nodes: Vec<Knot>,
    closed: bool,
}
#[derive(Debug, Clone, PartialEq)]
struct Knot {
    at: P,
    incoming: Vec<P>,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Merge {
    Union,
    Xor,
    Fragment,
    Intersect,
    Subtract,
}

fn mix(a: P, b: P, t: f32) -> P {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}
impl Outline {
    fn count(&self) -> usize {
        self.0
            .iter()
            .flat_map(|c| &c.nodes)
            .map(|k| 1 + k.incoming.len())
            .sum()
    }
    pub(crate) fn len(&self) -> usize {
        self.0.iter().map(|c| c.nodes.len()).sum()
    }
    pub(super) fn valid(&self) -> bool {
        !self.0.is_empty()
            && self.count() <= MAX_PATH_POINTS
            && self.0.iter().all(|c| {
                c.nodes.len() >= 2
                    && c.nodes.iter().all(|k| {
                        k.incoming
                            .iter()
                            .chain([&k.at])
                            .flatten()
                            .all(|v| v.is_finite() && v.abs() < 1e6)
                    })
            })
    }
    fn map(&mut self, f: impl Fn(P) -> P) {
        for k in self.0.iter_mut().flat_map(|c| &mut c.nodes) {
            k.at = f(k.at);
            for p in &mut k.incoming {
                *p = f(*p)
            }
        }
    }
    fn start(&mut self) {
        self.0.push(Contour::default())
    }
    fn push(&mut self, at: P, incoming: Vec<P>) -> Option<()> {
        let c = self.0.last_mut()?;
        if c.closed {
            return None;
        }
        c.nodes.push(Knot { at, incoming });
        Some(())
    }
    fn append(&mut self, path: &crate::Path) -> Option<()> {
        use PathSegment::*;
        let p = |v: crate::usvg::tiny_skia_path::Point| [v.x, v.y];
        for seg in path.segments() {
            match seg {
                MoveTo(a) => {
                    self.start();
                    self.push(p(a), vec![])?
                }
                LineTo(a) => self.push(p(a), vec![])?,
                QuadTo(a, b) => self.push(p(b), vec![p(a)])?,
                CubicTo(a, b, c) => self.push(p(c), vec![p(a), p(b)])?,
                Close => self.0.last_mut()?.closed = true,
            }
        }
        Some(())
    }
    pub fn anchors(&self) -> impl Iterator<Item = P> + '_ {
        self.0.iter().flat_map(|c| &c.nodes).map(|k| k.at)
    }
    /// The control handles on the two segments meeting at an anchor.
    pub fn controls(&self, mut index: usize) -> [Option<P>; 2] {
        for c in &self.0 {
            if let Some(node) = c.nodes.get(index) {
                return [
                    node.incoming.last().copied(),
                    c.nodes
                        .get(index + 1)
                        .and_then(|k| k.incoming.first().copied()),
                ];
            }
            index -= c.nodes.len();
        }
        [None, None]
    }
    fn locate(&mut self, mut i: usize) -> Option<(&mut Contour, usize)> {
        for c in &mut self.0 {
            if i < c.nodes.len() {
                return Some((c, i));
            }
            i -= c.nodes.len()
        }
        None
    }
    pub fn add(&mut self, p: P) -> bool {
        if self.count() >= MAX_PATH_POINTS {
            return false;
        }
        if self.0.is_empty() {
            self.start()
        }
        self.push(p, vec![]).is_some()
    }
    pub fn edit(&mut self, index: usize, action: &str, p: P) -> bool {
        if self.count() + 4 > MAX_PATH_POINTS && matches!(action, "insert" | "smooth" | "corner") {
            return false;
        }
        let Some((c, i)) = self.locate(index) else {
            return false;
        };
        let n = c.nodes.len();
        let a = c.nodes[i].at;
        let next = (i + 1) % n;
        match action {
            "in" | "out" => {
                let control = if action == "in" {
                    c.nodes[i].incoming.last_mut()
                } else {
                    c.nodes[next].incoming.first_mut()
                };
                let Some(control) = control else { return false };
                *control = p;
            }
            "move" => {
                let shift = |v: &mut P| {
                    v[0] += p[0] - a[0];
                    v[1] += p[1] - a[1]
                };
                if let Some(v) = c.nodes[i].incoming.last_mut() {
                    shift(v)
                }
                if let Some(v) = c.nodes[next].incoming.first_mut() {
                    shift(v)
                }
                c.nodes[i].at = p
            }
            "delete" if n > 2 => {
                c.nodes.remove(i);
                c.nodes[0].incoming.clear()
            }
            "close" => c.closed = !c.closed,
            "insert" if next == 0 && !c.closed && n > 1 => {
                let prev = c.nodes[n - 2].at;
                c.nodes.push(Knot {
                    at: mix(prev, a, 1.5),
                    incoming: vec![],
                });
            }
            "insert" => {
                let mut points = vec![a];
                if next != 0 {
                    points.extend_from_slice(&c.nodes[next].incoming)
                }
                points.push(c.nodes[next].at);
                let mut left = vec![];
                let mut right = vec![];
                while points.len() > 1 {
                    points = points.windows(2).map(|w| mix(w[0], w[1], 0.5)).collect();
                    if points.len() > 1 {
                        left.push(points[0]);
                        right.insert(0, points[points.len() - 1])
                    }
                }
                if next != 0 {
                    c.nodes[next].incoming = right
                }
                c.nodes.insert(
                    i + 1,
                    Knot {
                        at: points[0],
                        incoming: left,
                    },
                )
            }
            "straight" => {
                c.nodes[i].incoming.clear();
                c.nodes[next].incoming.clear()
            }
            "smooth" | "corner" if n >= 2 => {
                let prev = c.nodes[(i + n - 1) % n].at;
                let b = c.nodes[next].at;
                let (l, r) = if action == "smooth" && (c.closed || (i > 0 && next != 0)) {
                    let d = [(b[0] - prev[0]) / 6., (b[1] - prev[1]) / 6.];
                    ([a[0] - d[0], a[1] - d[1]], [a[0] + d[0], a[1] + d[1]])
                } else {
                    (mix(a, prev, 0.33), mix(a, b, 0.33))
                };
                if i > 0 {
                    let other = c.nodes[i]
                        .incoming
                        .first()
                        .copied()
                        .unwrap_or(mix(prev, a, 0.33));
                    c.nodes[i].incoming = vec![other, l]
                }
                if next != 0 {
                    let other = c.nodes[next]
                        .incoming
                        .last()
                        .copied()
                        .unwrap_or(mix(b, a, 0.33));
                    c.nodes[next].incoming = vec![r, other]
                }
            }
            _ => return false,
        }
        true
    }
    pub fn svg(&self, scale: f32) -> String {
        self.svg_with_flip(scale, Flip::default())
    }
    // ODP paths carry the reflection in the points, unlike PPTX transforms.
    pub(crate) fn svg_with_flip(&self, scale: f32, flip: Flip) -> String {
        self.encode(false, scale, flip)
    }
    pub(crate) fn xml(&self) -> String {
        format!(
            r#"<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="l" t="t" r="r" b="b"/><a:pathLst><a:path w="100000" h="100000">{}</a:path></a:pathLst></a:custGeom>"#,
            self.encode(true, 100000., Flip::default())
        )
    }
    fn encode(&self, xml: bool, scale: f32, flip: Flip) -> String {
        let mut out = String::new();
        for c in &self.0 {
            for (i, k) in c.nodes.iter().enumerate() {
                let (tag, key) = match (i, k.incoming.len()) {
                    (0, _) => ("moveTo", "M"),
                    (_, 0) => ("lnTo", "L"),
                    (_, 1) => ("quadBezTo", "Q"),
                    _ => ("cubicBezTo", "C"),
                };
                if xml {
                    let _ = write!(out, "<a:{tag}>");
                } else {
                    out.push_str(key)
                }
                for [x, y] in k.incoming.iter().chain([&k.at]) {
                    let x = if flip.across { 1. - x } else { *x } * scale;
                    let y = if flip.down { 1. - y } else { *y } * scale;
                    if xml {
                        let _ = write!(out, r#"<a:pt x="{x:.0}" y="{y:.0}"/>"#);
                    } else {
                        let _ = write!(out, "{x} {y} ");
                    }
                }
                if xml {
                    let _ = write!(out, "</a:{tag}>");
                }
            }
            if c.closed {
                out.push_str(if xml { "<a:close/>" } else { "Z" })
            }
        }
        out
    }
}

impl ShapeKind {
    pub(super) fn path_cost(&self) -> usize {
        if let Self::Custom(p) = self {
            p.count() * 64
        } else {
            0
        }
    }
    pub(crate) fn from_path(path: &crate::Path, b: Box2) -> Option<Self> {
        let mut draft = Outline::default();
        draft.append(path)?;
        draft.map(|[x, y]| [(x - b.x) / b.w, (y - b.y) / b.h]);
        draft.valid().then(|| Self::Custom(Arc::new(draft)))
    }
    pub(crate) fn custom(g: N, w: f32, h: f32) -> Option<Self> {
        let mut result = Outline::default();
        let mut count = 0;
        for path in g.child("pathLst").children().filter(|p| p.tag() == "path") {
            let dim = |key, default| {
                if path.a(key).is_empty() {
                    Some(default)
                } else {
                    path.a(key).parse::<f32>().ok()
                }
            };
            let (w, h) = (dim("w", w * 9525.)?, dim("h", h * 9525.)?);
            if w <= 0. || h <= 0. || !w.is_finite() || !h.is_finite() {
                return None;
            }
            for cmd in path.children().filter(|n| n.is_element()) {
                let mut pts = cmd
                    .children()
                    .filter(|p| p.tag() == "pt")
                    .take(4)
                    .map(|p| {
                        Some([
                            p.a("x").parse::<f32>().ok()? / w,
                            p.a("y").parse::<f32>().ok()? / h,
                        ])
                    })
                    .collect::<Option<Vec<_>>>()?;
                count += pts.len();
                if count > MAX_PATH_POINTS {
                    return None;
                }
                match (cmd.tag(), pts.len()) {
                    ("close", 0) => result.0.last_mut()?.closed = true,
                    ("moveTo", 1) => {
                        result.start();
                        result.push(pts[0], vec![])?
                    }
                    ("lnTo", 1) | ("quadBezTo", 2) | ("cubicBezTo", 3) => {
                        result.push(pts.pop()?, pts)?
                    }
                    _ => return None,
                }
            }
        }
        result.valid().then(|| Self::Custom(Arc::new(result)))
    }
}

impl SlideElement {
    pub fn points(&self) -> Result<Outline> {
        let ElementKind::Shape { shape, .. } = &self.kind else {
            bail!("choose a shape")
        };
        let b = self.bounds;
        let mut path = Outline::default();
        if let ShapeKind::Custom(p) = shape {
            path = (**p).clone();
            path.map(|[x, y]| [x * b.w, y * b.h])
        } else {
            for layer in shape
                .ready()
                .context("unknown outline")?
                .outline(Box2::new(0., 0., b.w, b.h))?
            {
                path.append(&layer.path).context("invalid path")?
            }
        }
        path.map(|[x, y]| {
            let (x, y) = self.turned((x, y), false);
            [x, y]
        });
        ensure!(path.valid(), "invalid path");
        Ok(path)
    }
}

impl Outline {
    /// The boundaries for the operations with shapes. One that is open gets a line back
    /// to its start, as when it is filled.
    fn sides(&self) -> Result<Vec<Vec<Side>>> {
        self.0
            .iter()
            .map(|c| {
                let curved = c.nodes[1..].iter().any(|k| !k.incoming.is_empty());
                ensure!(curved || c.nodes.len() >= 3, "need an area");
                let mut ring: Vec<_> = c
                    .nodes
                    .windows(2)
                    .map(|pair| Side {
                        from: pair[0].at,
                        handles: pair[1].incoming.clone(),
                        to: pair[1].at,
                    })
                    .collect();
                ring.push(Side {
                    from: c.nodes[c.nodes.len() - 1].at,
                    handles: vec![],
                    to: c.nodes[0].at,
                });
                Ok(ring)
            })
            .collect()
    }

    fn close(&mut self, ring: Ring) -> Option<()> {
        self.start();
        self.push(ring.start, vec![])?;
        let last = ring.sides.len().checked_sub(1)?;
        for (i, (handles, at)) in ring.sides.into_iter().enumerate() {
            // A line back to the start is what closing makes.
            if i < last || !handles.is_empty() {
                self.push(at, handles)?;
            }
        }
        self.0.last_mut()?.closed = true;
        Some(())
    }

    /// The smallest and largest coordinates the curves reach. Their handles can be
    /// farther out.
    fn reach(&self) -> [P; 2] {
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        let mut add = |axis: usize, v: f32| {
            lo[axis] = lo[axis].min(v);
            hi[axis] = hi[axis].max(v);
        };
        for c in &self.0 {
            for k in &c.nodes {
                add(0, k.at[0]);
                add(1, k.at[1]);
            }
            for pair in c.nodes.windows(2) {
                for axis in 0..2 {
                    let [a, b] = [pair[0].at[axis], pair[1].at[axis]];
                    // Where the curve turns back, its derivative is 0.
                    let (turns, handles) = match pair[1].incoming[..] {
                        [] => continue,
                        [u] => (
                            [(a - u[axis]) / (a - 2. * u[axis] + b), f32::NAN],
                            [u[axis]; 2],
                        ),
                        [u, v, ..] => {
                            let (u, v) = (u[axis], v[axis]);
                            let (p, q, r) = (b - a + 3. * (u - v), 2. * (a - 2. * u + v), u - a);
                            let root = (q * q - 4. * p * r).sqrt();
                            let turns = if p.abs() < 1e-6 * (q.abs() + r.abs()) {
                                [-r / q, f32::NAN]
                            } else {
                                [(-q + root) / (2. * p), (-q - root) / (2. * p)]
                            };
                            (turns, [u, v])
                        }
                    };
                    for t in turns.into_iter().filter(|t| *t > 0. && *t < 1.) {
                        let s = 1. - t;
                        let [u, v] = handles;
                        add(
                            axis,
                            if pair[1].incoming.len() == 1 {
                                s * s * a + 2. * s * t * u + t * t * b
                            } else {
                                s * s * s * a
                                    + 3. * s * s * t * u
                                    + 3. * s * t * t * v
                                    + t * t * t * b
                            },
                        );
                    }
                }
            }
        }
        [lo, hi]
    }

    fn fitted(mut self) -> Result<(Box2, ShapeKind)> {
        ensure!(self.valid(), "invalid path");
        let [lo, hi] = self.reach();
        let b = Box2::new(
            lo[0],
            lo[1],
            (hi[0] - lo[0]).max(0.01),
            (hi[1] - lo[1]).max(0.01),
        );
        validate_bounds(b)?;
        self.map(|[x, y]| [(x - b.x) / b.w, (y - b.y) / b.h]);
        Ok((b, ShapeKind::Custom(Arc::new(self))))
    }
}
impl DeckSession {
    pub fn draw_path(&mut self, index: usize, path: Outline, rtl: bool) -> Result<u64> {
        let closed = path.0.iter().any(|c| c.closed);
        let (b, shape) = path.fitted()?;
        self.add_element(
            index,
            b,
            ElementKind::Shape {
                shape,
                stroke: Some(([38, 134, 235, 255], 2.)),
                fill: closed.then_some([231, 240, 253, 255]),
                paragraphs: vec![TextParagraph::plain("", 22., rtl)],
            },
        )
    }

    pub fn set_points(&mut self, index: usize, id: u64, mut path: Outline) -> Result<()> {
        let el = self
            .slide(index)
            .and_then(|s| s.element(id))
            .context("missing shape")?;
        ensure!(
            matches!(el.kind, ElementKind::Shape { .. }),
            "choose a shape"
        );
        path.map(|[x, y]| {
            let (x, y) = el.turned((x, y), true);
            [x / el.bounds.w, y / el.bounds.h]
        });
        ensure!(path.valid(), "invalid outline");
        self.push_undo();
        if let ElementKind::Shape { shape, .. } = &mut self.slides[index].element_mut(id)?.kind {
            *shape = ShapeKind::Custom(Arc::new(path))
        }
        Ok(())
    }

    /// Make new shapes from the areas of others. A group counts as one of them, with all
    /// its shapes together; a group that is chosen alone gives its parts. The result has
    /// the look of the first one of `ids`, and stays in the group that all are part of.
    pub fn merge_paths(&mut self, index: usize, ids: &[u64], op: Merge) -> Result<Vec<u64>> {
        let slide = self.slide(index).context("missing slide")?;
        let first = ids.first().context("select two or more shapes")?;
        let first = slide.element(*first).context("missing shape")?;
        for id in ids {
            slide.element(*id).context("missing shape")?;
        }
        let scope = slide.scope(ids).to_vec();
        let mut units = slide.units(ids);
        for depth in scope.len() + 1..=MAX_GROUP_DEPTH {
            if units.len() > 1 {
                break;
            }
            let group = units.concat();
            units = slide.units_of(depth, |el| group.contains(&el.id));
        }
        ensure!(
            units.len() >= 2 && units.len() <= 128,
            "select two or more shapes"
        );
        // The first one that was chosen is what others are taken from.
        units.sort_by_key(|unit| {
            let chosen = ids.iter().position(|id| unit.contains(id));
            chosen.unwrap_or(usize::MAX)
        });
        let mut members = vec![];
        for (operand, unit) in units.iter().enumerate() {
            for id in unit {
                let el = slide.element(*id).context("missing shape")?;
                let rings = el.points()?.sides()?;
                members.push(Member { operand, rings });
            }
        }
        let result = boolean::combine(&members, op)?;
        ensure!(!result.is_empty(), "empty result");
        let mut sides = members.iter().flat_map(|m| m.rings.iter().flatten());
        crate::diagnostics::Event::ShapesMerged {
            operands: units.len(),
            curved: sides.any(|side| !side.handles.is_empty()),
            regions: result.len(),
        }
        .record();
        let mut drafts = vec![];
        for region in result {
            if drafts.is_empty() || op == Merge::Fragment {
                drafts.push(Outline::default())
            }
            let path = drafts.last_mut().context("no region")?;
            for ring in region {
                path.close(ring).context("invalid ring")?;
            }
        }
        let ElementKind::Shape { fill, stroke, .. } = &first.kind else {
            bail!("choose shapes")
        };
        let (fill, stroke) = (*fill, *stroke);
        let mut look = first.sampled_appearance();
        if let Some(fx) = &mut look.original_fx {
            // The new shapes have no text of the first one.
            let fx = Arc::make_mut(fx);
            fx.runs.clear();
            fx.body.clear();
        }
        let around = first.group_info[..scope.len()].to_vec();
        let whole = units.concat();
        self.together(|s| {
            let made = drafts
                .into_iter()
                .map(|draft| {
                    let (bounds, shape) = draft.fitted()?;
                    let kind = ElementKind::Shape {
                        shape,
                        fill,
                        stroke,
                        paragraphs: vec![TextParagraph::plain("", 22., false)],
                    };
                    let mut el = SlideElement::fresh(bounds, kind);
                    el.appearance = look.clone();
                    el.groups.clone_from(&scope);
                    el.group_info.clone_from(&around);
                    s.add(index, el)
                })
                .collect::<Result<Vec<_>>>()?;
            // While they are in the group, it can't lose its last object.
            s.slides[index].settle(&scope, &made);
            s.delete_elements(index, &whole)?;
            Ok(made)
        })
    }
}
