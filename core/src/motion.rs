// SPDX-License-Identifier: MPL-2.0
//! Show-only transformations. Work on whole display-list ranges, before rasterization.
use crate::{
    Box2, Item, PathBuilder, Slide, Transform,
    edit::{Effect, Motion},
    outline_key,
};
use std::{collections::HashMap, ops::Range};

#[derive(Clone, Debug)]
pub struct ShapeItems {
    pub id: u64,
    pub name: String,
    pub creation: Option<String>,
    pub bounds: Box2,
    pub angle: f32,
    pub items: Range<usize>,
    pub paragraphs: Range<usize>,
    pub runs: Range<usize>,
}

type Point = (f32, f32);
fn mix(a: f32, b: f32, p: f32) -> f32 {
    a + (b - a) * p
}

impl Effect {
    pub const PATHS: [&'static str; 4] = [
        "M 0 0 L 0.25 0 E",
        "M 0 0 C 0.05 -0.25 0.2 -0.25 0.25 0 E",
        "M 0 0 L 0.2 0 L 0.2 0.2 E",
        "M 0 0 C 0 -0.25 0.25 -0.25 0.25 0 C 0.25 0.25 0 0.25 0 0 Z E",
    ];
    /// Straight paths to the left, right, top and bottom.
    pub const LINES: [&'static str; 4] = [
        "M 0 0 L -0.25 0 E",
        Self::PATHS[0],
        "M 0 0 L 0 -0.25 E",
        "M 0 0 L 0 0.25 E",
    ];
    pub fn points(&self) -> Option<Vec<Point>> {
        use svgtypes::SimplePathSegment::*;
        if self.path.len() > 4096 {
            return None;
        }
        let path = self.path.trim().trim_end_matches('E').trim();
        let mut pts: Vec<Point> = vec![];
        for seg in svgtypes::SimplifyingPathParser::from(path) {
            if pts.len() > 1024 {
                return None;
            }
            match seg.ok()? {
                MoveTo { x, y } if pts.is_empty() => pts.push((x as f32, y as f32)),
                LineTo { x, y } => pts.push((x as f32, y as f32)),
                CurveTo {
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                } => {
                    let (a, b) = *pts.last()?;
                    for i in 1..=24 {
                        let t = i as f32 / 24.;
                        let s = 1. - t;
                        let cubic = |v: f32, c: f64, d: f64, end: f64| {
                            s * s * s * v
                                + 3. * s * t * (s * c as f32 + t * d as f32)
                                + t * t * t * end as f32
                        };
                        pts.push((cubic(a, x1, x2, x), cubic(b, y1, y2, y)));
                    }
                }
                ClosePath => pts.push(*pts.first()?),
                _ => return None,
            }
        }
        (pts.len() > 1 && pts.iter().all(|(x, y)| x.abs() <= 16. && y.abs() <= 16.)).then_some(pts)
    }
    /// The same path with left and right exchanged.
    pub(crate) fn mirrored(path: &str) -> Option<String> {
        use std::fmt::Write;
        use svgtypes::SimplePathSegment::*;
        let path = path.trim();
        if path.is_empty() || path.len() > 4096 {
            return None;
        }
        let mut out = String::new();
        for seg in svgtypes::SimplifyingPathParser::from(path.trim_end_matches('E').trim()) {
            match seg.ok()? {
                MoveTo { x, y } => write!(out, "M {} {y} ", 0. - x),
                LineTo { x, y } => write!(out, "L {} {y} ", 0. - x),
                CurveTo {
                    x1,
                    y1,
                    x2,
                    y2,
                    x,
                    y,
                } => write!(out, "C {} {y1} {} {y2} {} {y} ", 0. - x1, 0. - x2, 0. - x),
                Quadratic { x1, y1, x, y } => write!(out, "Q {} {y1} {} {y} ", 0. - x1, 0. - x),
                ClosePath => write!(out, "Z "),
            }
            .ok()?;
        }
        out.push('E');
        Some(out)
    }
    pub fn displacement(&self, p: f32, w: f32, h: f32) -> Point {
        let Some(points) = self.points() else {
            return (0., 0.);
        };
        let distance =
            |pair: &[Point]| ((pair[1].0 - pair[0].0) * w).hypot((pair[1].1 - pair[0].1) * h);
        if p >= 1. {
            let (x, y) = points[points.len() - 1];
            return (x * w, y * h);
        }
        let mut left = p.max(0.) * points.windows(2).map(distance).sum::<f32>();
        for pair in points.windows(2) {
            let d = distance(pair);
            if d > 0. && left < d {
                let [(a, b), (x, y)] = [pair[0], pair[1]];
                return (mix(a, x, left / d) * w, mix(b, y, left / d) * h);
            }
            left -= d;
        }
        let (x, y) = points[points.len() - 1];
        (x * w, y * h)
    }
}

// Return logical byte offsets. Cluster positions from the bidi shaper may
// run in either direction. Never count glyphs, letters or style spans.
fn units(text: &str) -> Vec<usize> {
    let mut start = true;
    let mut out = vec![];
    for (offset, c) in text.char_indices() {
        if start && !c.is_whitespace() {
            out.push(offset);
        }
        start = c.is_whitespace();
    }
    out
}
fn text_build(
    items: &mut Vec<Item>,
    shape: &ShapeItems,
    page: &Slide,
    delivery: u8,
    progress: f32,
    exit: bool,
) {
    let mut borders = Vec::new();
    for i in shape.paragraphs.clone() {
        if delivery == 1 {
            borders.push((i, 0));
        } else {
            borders.extend(
                units(&page.paragraphs[i].text)
                    .into_iter()
                    .map(|at| (i, at)),
            );
        }
    }
    let done = (progress * borders.len() as f32).ceil() as usize;
    let runs: HashMap<_, _> = page.runs[shape.runs.clone()]
        .iter()
        .map(|r| (r.outline, r))
        .collect();
    fn select(
        items: &mut Vec<Item>,
        runs: &HashMap<u64, &crate::TextRun>,
        visible: &impl Fn(usize, usize) -> bool,
    ) {
        items.retain_mut(|item| {
            match item {
                Item::Group { items, .. } => select(items, runs, visible),
                Item::Shape(s) => {
                    let Some(run) = runs.get(&outline_key(&s.path)) else {
                        return true;
                    };
                    let Some(path) = run.partial(|offset| visible(run.paragraph, offset)) else {
                        return false;
                    };
                    s.path = path;
                }
                _ => {}
            }
            true
        });
    }
    select(items, &runs, &|para, offset| {
        (borders.partition_point(|v| *v <= (para, offset)) <= done) != exit
    });
}

impl Slide {
    fn transform_objects(
        &self,
        mut f: impl FnMut(&ShapeItems, &mut Vec<Item>) -> (Transform, f32, Option<crate::Path>),
    ) -> Slide {
        let mut frame = self.clone();
        let mut source = std::mem::take(&mut frame.page.items).into_iter();
        let mut cursor = 0;
        for shape in &mut frame.shape_items {
            frame
                .page
                .items
                .extend(source.by_ref().take(shape.items.start - cursor));
            let mut items = source.by_ref().take(shape.items.len()).collect::<Vec<_>>();
            cursor = shape.items.end;
            let (transform, opacity, clip) = f(shape, &mut items);
            let start = frame.page.items.len();
            if opacity > 0. && !items.is_empty() {
                if transform.is_identity() && opacity == 1. && clip.is_none() {
                    frame.page.items.extend(items);
                } else {
                    frame.page.items.push(Item::Group {
                        items,
                        transform,
                        opacity,
                        clip,
                    });
                }
            }
            shape.items = start..frame.page.items.len();
        }
        frame.page.items.extend(source);
        frame
    }

    /// Align a pair of endpoint slides to the same intermediate geometry.
    /// Mixing the two rasters then interpolates colour, alpha and content,
    /// including gradients, pictures and shapes without a partner.
    pub fn morph_towards(&self, other: &Slide, p: f32) -> Slide {
        let own: std::collections::HashSet<_> = self
            .shape_items
            .iter()
            .filter_map(|s| s.creation.as_deref())
            .collect();
        let shared: std::collections::HashSet<_> = other
            .shape_items
            .iter()
            .filter_map(|s| s.creation.as_deref())
            .filter(|id| own.contains(id))
            .collect();
        let key = |s: &ShapeItems| {
            if s.name.starts_with("!!") {
                (0, s.name.clone())
            } else if let Some(id) = s.creation.as_ref().filter(|v| shared.contains(v.as_str())) {
                (0, id.clone())
            } else {
                (s.id, String::new())
            }
        };
        let mut partners: HashMap<_, Vec<_>> = HashMap::new();
        for s in &other.shape_items {
            partners.entry(key(s)).or_default().push(s);
        }
        for entries in partners.values_mut() {
            entries.reverse();
        }
        self.transform_objects(|s, _| {
            let Some(to) = partners.get_mut(&key(s)).and_then(Vec::pop) else {
                return (Transform::identity(), 1., None);
            };
            let (x, y) = s.bounds.center();
            let (u, v) = to.bounds.center();
            let mut angle = (to.angle - s.angle) % 360.;
            if angle.abs() > 180. {
                angle -= angle.signum() * 360.;
            }
            let scale = |a: f32, b: f32| if a > 0. { mix(1., b / a, p) } else { 1. };
            let transform = Transform::from_translate(mix(x, u, p), mix(y, v, p))
                .pre_concat(Transform::from_rotate(s.angle + angle * p))
                .pre_scale(
                    scale(s.bounds.w, to.bounds.w),
                    scale(s.bounds.h, to.bounds.h),
                )
                .pre_concat(Transform::from_rotate(-s.angle))
                .pre_translate(-x, -y);
            (transform, 1., None)
        })
    }
}

/// What a wipe or a split shows of an object so far.
fn curtain(e: &Effect, b: Box2, shown: f32) -> Option<crate::Path> {
    let (w, h) = (b.w * shown, b.h * shown);
    let rect = |x, y, w, h| crate::usvg::tiny_skia_path::Rect::from_xywh(x, y, w, h);
    let mut path = PathBuilder::new();
    let parts = match (e.kind == Effect::SPLIT, e.direction) {
        (false, 1) => [rect(b.x + b.w - w, b.y, w, b.h), None],
        (false, 2) => [rect(b.x, b.y, b.w, h), None],
        (false, 3) => [rect(b.x, b.y + b.h - h, b.w, h), None],
        (false, _) => [rect(b.x, b.y, w, b.h), None],
        // From both sides to the middle, or from the middle out.
        (true, 1) => [rect(b.x + (b.w - w) / 2., b.y, w, b.h), None],
        (true, 2) => [
            rect(b.x, b.y, b.w, h / 2.),
            rect(b.x, b.y + b.h - h / 2., b.w, h / 2.),
        ],
        (true, 3) => [rect(b.x, b.y + (b.h - h) / 2., b.w, h), None],
        (true, _) => [
            rect(b.x, b.y, w / 2., b.h),
            rect(b.x + b.w - w / 2., b.y, w / 2., b.h),
        ],
    };
    parts.into_iter().flatten().for_each(|r| path.push_rect(r));
    path.finish()
}

impl Motion {
    /// One progress value per pane entry. None means its click hasn't happened.
    pub fn sample(&self, page: &Slide, progress: &[Option<f32>]) -> Slide {
        let mut active: HashMap<_, Vec<_>> = HashMap::new();
        for (i, e) in self.effects.iter().enumerate() {
            active
                .entry(e.target)
                .or_default()
                .push((e, progress.get(i).copied().flatten()));
        }
        page.transform_objects(|shape, items| {
            if self.hidden_posters.contains(&shape.id) {
                return (Transform::identity(), 0., None);
            }
            let mut transform = Transform::identity();
            let mut opacity = 1.;
            let mut clip = None;
            let mut initialized = false;
            let b = shape.bounds;
            let (cx, cy) = b.center();
            for &(e, at) in active.get(&shape.id).into_iter().flatten() {
                if e.phase != 1 && !initialized {
                    opacity = if e.phase == 0 { 0. } else { 1. };
                    initialized = true;
                }
                let Some(p) = at.filter(|p| *p > 0.) else {
                    continue;
                };
                let p = p.clamp(0., 1.);
                if e.kind == 5 {
                    let (dx, dy) = e.displacement(p, page.page.width, page.page.height);
                    transform = transform.pre_translate(dx, dy);
                } else if e.delivery != 0 && !shape.runs.is_empty() && p < 1. {
                    opacity = 1.;
                    text_build(items, shape, page, e.delivery, p, e.phase == 2);
                } else if e.phase == 1 {
                    use std::f32::consts::PI;
                    let (scale, turn) = match e.kind {
                        Effect::SPIN => (1., 360. * p),
                        Effect::GROW => (1. + 0.5 * p, 0.),
                        // Twice to each side.
                        Effect::TEETER if p < 1. => (1., 2. * (4. * PI * p).sin()),
                        Effect::TEETER => (1., 0.),
                        _ => (1. + 0.15 * (PI * p).sin(), 0.),
                    };
                    transform = transform
                        .pre_translate(cx, cy)
                        .pre_concat(Transform::from_rotate(turn))
                        .pre_scale(scale, scale)
                        .pre_translate(-cx, -cy);
                } else {
                    let fraction = if e.phase == 2 { 1. - p } else { p };
                    opacity = if e.kind == 1 {
                        fraction
                    } else if fraction > 0. {
                        1.
                    } else {
                        0.
                    };
                    if fraction > 0. && fraction < 1. {
                        match e.kind {
                            2 => {
                                let away = 1. - fraction;
                                let (dx, dy) = match e.direction {
                                    1 => (page.page.width - b.x, 0.),
                                    2 => (0., -(b.y + b.h)),
                                    3 => (0., page.page.height - b.y),
                                    _ => (-(b.x + b.w), 0.),
                                };
                                transform = transform.pre_translate(dx * away, dy * away)
                            }
                            3 | Effect::SPLIT => clip = curtain(e, b, fraction),
                            4 => {
                                transform = transform
                                    .pre_translate(cx, cy)
                                    .pre_scale(fraction, fraction)
                                    .pre_translate(-cx, -cy)
                            }
                            _ => {}
                        }
                    }
                }
            }
            (transform, opacity, clip)
        })
    }
}

#[test]
fn words_are_logical_and_paths_are_relative() {
    let text = "السَّلام عليكم  يا عالم";
    let words: Vec<_> = units(text)
        .into_iter()
        .map(|i| text[i..].split_whitespace().next().unwrap())
        .collect();
    assert_eq!(words, ["السَّلام", "عليكم", "يا", "عالم"]);
    let mut e = Effect::default();
    for path in Effect::PATHS {
        e.path = path.into();
        assert!(e.points().is_some());
    }
    assert_eq!(e.displacement(1., 100., 100.), (0., 0.));
    for path in Effect::PATHS {
        let other = Effect::mirrored(path).unwrap();
        assert_ne!(other, path);
        assert_eq!(Effect::mirrored(&other).as_deref(), Some(path));
    }
    assert_eq!(
        Effect::mirrored("m0,0 l.25,0 0,.1").as_deref(),
        Some("M 0 0 L -0.25 0 L -0.25 0.1 E")
    );
    assert_eq!(Effect::mirrored("M 0 0 L nowhere"), None);
    e.path = Effect::PATHS[0].into();
    assert_eq!(e.displacement(0.5, 800., 600.), (100., 0.));
    e.path = Effect::PATHS[1].into();
    assert!(e.displacement(0.5, 800., 600.).1 < -100.);
    e.path = "M 0 0 L 1e23 0".into();
    assert!(e.points().is_none());
}
