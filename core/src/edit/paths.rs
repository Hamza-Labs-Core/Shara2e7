// SPDX-License-Identifier: MPL-2.0
//! A draft uses slide coordinates. Committed outlines use fractions of the
//! object's box, so resizing and undo never resample a curve.
use super::*;
use crate::usvg::tiny_skia_path::PathSegment;
use crate::{Element, N, paint::MAX_PATH_POINTS};
use i_overlay::{
    core::{fill_rule::FillRule, overlay_rule::OverlayRule},
    float::single::SingleFloatOverlay,
};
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
        self.encode(false, scale)
    }
    pub(crate) fn xml(&self) -> String {
        format!(
            r#"<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="l" t="t" r="r" b="b"/><a:pathLst><a:path w="100000" h="100000">{}</a:path></a:pathLst></a:custGeom>"#,
            self.encode(true, 100000.)
        )
    }
    fn encode(&self, xml: bool, scale: f32) -> String {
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
                    let (x, y) = (x * scale, y * scale);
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

type Polygons = Vec<Vec<Vec<P>>>;
impl Outline {
    fn polygons(&self) -> Result<Polygons> {
        let mut paths = vec![];
        for c in &self.0 {
            let mut ring = vec![c.nodes[0].at];
            for pair in c.nodes.windows(2) {
                let (a, k) = (pair[0].at, &pair[1]);
                let b = k.at;
                if k.incoming.is_empty() {
                    ring.push(b);
                    continue;
                }
                for i in 1..=24 {
                    let t = i as f32 / 24.;
                    let u = k.incoming[0];
                    let x = mix(a, u, t);
                    ring.push(if k.incoming.len() == 1 {
                        mix(x, mix(u, b, t), t)
                    } else {
                        let v = k.incoming[1];
                        let y = mix(u, v, t);
                        mix(mix(x, y, t), mix(y, mix(v, b, t), t), t)
                    });
                }
            }
            ensure!(ring.len() >= 3, "need an area");
            paths.push(ring)
        }
        Ok(vec![paths])
    }

    fn fitted(mut self) -> Result<(Box2, ShapeKind)> {
        ensure!(self.valid(), "invalid path");
        let mut lo = [f32::INFINITY; 2];
        let mut hi = [f32::NEG_INFINITY; 2];
        for p in self
            .0
            .iter()
            .flat_map(|c| &c.nodes)
            .flat_map(|k| k.incoming.iter().chain([&k.at]))
        {
            for i in 0..2 {
                lo[i] = lo[i].min(p[i]);
                hi[i] = hi[i].max(p[i]);
            }
        }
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

    pub fn merge_paths(&mut self, index: usize, ids: &[u64], op: Merge) -> Result<Vec<u64>> {
        use OverlayRule::*;
        ensure!(
            ids.len() >= 2 && ids.len() <= 128,
            "select two or more shapes"
        );
        let slide = self.slide(index).context("missing slide")?;
        let mut inputs = ids.iter().map(|id| {
            let el = slide.element(*id).context("missing shape")?;
            ensure!(el.groups.is_empty(), "ungroup first");
            el.points()?.polygons()
        });
        let mut result = inputs.next().context("missing operand")??;
        for input in inputs {
            let clip = input?;
            result = match op {
                Merge::Fragment => {
                    let mut pieces = clip.clone();
                    let mut parts = vec![];
                    for region in &result {
                        parts.extend(region.overlay(&clip, Difference, FillRule::NonZero));
                        parts.extend(region.overlay(&clip, Intersect, FillRule::NonZero));
                        pieces = pieces.overlay(region, Difference, FillRule::NonZero);
                    }
                    parts.extend(pieces);
                    parts
                }
                _ => result.overlay(
                    &clip,
                    match op {
                        Merge::Union => Union,
                        Merge::Xor => Xor,
                        Merge::Intersect => Intersect,
                        _ => Difference,
                    },
                    FillRule::NonZero,
                ),
            };
            ensure!(
                result.len() <= 1024
                    && result.iter().flatten().map(Vec::len).sum::<usize>() <= MAX_PATH_POINTS,
                "too many points"
            );
        }
        ensure!(!result.is_empty(), "empty result");
        let mut drafts = vec![];
        for region in result {
            if drafts.is_empty() || op == Merge::Fragment {
                drafts.push(Outline::default())
            }
            let path = drafts.last_mut().context("no region")?;
            for ring in region {
                path.start();
                for p in ring {
                    path.push(p, vec![]).context("invalid ring")?
                }
                path.0.last_mut().context("no ring")?.closed = true;
            }
        }
        let ElementKind::Shape { fill, stroke, .. } =
            &slide.element(ids[0]).context("missing shape")?.kind
        else {
            bail!("choose shapes")
        };
        let (fill, stroke) = (*fill, *stroke);
        self.together(|s| {
            s.delete_elements(index, ids)?;
            drafts
                .into_iter()
                .map(|draft| {
                    let (bounds, outline) = draft.fitted()?;
                    s.add_element(
                        index,
                        bounds,
                        ElementKind::Shape {
                            shape: outline,
                            fill,
                            stroke,
                            paragraphs: vec![TextParagraph::plain("", 22., false)],
                        },
                    )
                })
                .collect()
        })
    }
}
