// SPDX-License-Identifier: MPL-2.0
//! The ready shapes of the file format: their names, and the handles that
//! change their form. The formulas for the handles are those of the standard,
//! see THIRD-PARTY-NOTICES.txt.
use crate::{Box2, Element, N};
use roxmltree::Node;
use std::{collections::HashMap, fmt, sync::LazyLock};

/// No ready shape has more values.
const MOST_VALUES: usize = 8;
/// Values further out than this are not drawn.
const FARTHEST: f64 = 21_600_000.;
/// One and a half turns. A handle that goes further has no real limits.
const WIDE: f64 = 30_000_000.;

type Point = (f32, f32);
type Guides = HashMap<&'static str, f64>;

/// Which value a handle changes in one direction, and between which limits.
struct Pull {
    value: usize,
    least: &'static str,
    most: &'static str,
}

struct Handle {
    /// It goes around the middle, and to it and away from it, instead of
    /// across and down.
    turns: bool,
    pulls: [Option<Pull>; 2],
    at: [&'static str; 2],
}

struct Kind {
    id: &'static str,
    values: Vec<(&'static str, i32)>,
    guides: Vec<(&'static str, Vec<&'static str>)>,
    handles: Vec<Handle>,
}

impl Kind {
    fn read(line: &'static str) -> Option<Self> {
        let mut parts = line.split(';');
        let id = parts.next().filter(|id| !id.is_empty())?;
        let values: Vec<_> = parts
            .next()?
            .split(',')
            .filter_map(|value| {
                let (name, value) = value.split_once('=')?;
                Some((name, value.parse().ok()?))
            })
            .collect();
        let guides = parts.next()?.split('|');
        let guides = guides
            .filter_map(|guide| {
                let (name, formula) = guide.split_once('=')?;
                Some((name, formula.split(' ').collect()))
            })
            .collect();
        let handles = parts.next()?.split('|');
        let handles = handles
            .filter_map(|handle| {
                let words: Vec<_> = handle.split(' ').collect();
                let [kind, a, a0, a1, b, b0, b1, x, y] = words[..] else {
                    return None;
                };
                let pull = |name, least, most| {
                    let value = values.iter().position(|(value, _)| *value == name)?;
                    Some(Pull { value, least, most })
                };
                Some(Handle {
                    turns: kind == "turn",
                    pulls: [pull(a, a0, a1), pull(b, b0, b1)],
                    at: [x, y],
                })
            })
            .collect();
        Some(Self {
            id,
            values,
            guides,
            handles,
        })
    }

    fn guides(&self, (w, h): (f64, f64), values: &[f64; MOST_VALUES]) -> Guides {
        let mut g = HashMap::from([
            ("l", 0.),
            ("t", 0.),
            ("w", w),
            ("h", h),
            ("r", w),
            ("b", h),
            ("hc", w / 2.),
            ("vc", h / 2.),
            ("ss", w.min(h)),
            ("ls", w.max(h)),
        ]);
        g.extend(self.values.iter().zip(values).map(|((n, _), v)| (*n, *v)));
        for (name, formula) in &self.guides {
            let part = |i: usize| formula.get(i).map_or(0., |s| amount(&g, s));
            let (x, y, z) = (part(1), part(2), part(3));
            // Angles are in 60000ths of a degree.
            let turn = |angle: f64| (angle / 60_000.).to_radians();
            let value = match formula[0] {
                "val" => x,
                "+-" => x + y - z,
                "*/" => x * y / z,
                "+/" => (x + y) / z,
                "pin" => y.max(x).min(z),
                "min" => x.min(y),
                "max" => x.max(y),
                "abs" => x.abs(),
                "sqrt" => x.sqrt(),
                "mod" => x.hypot(y).hypot(z),
                "?:" if x > 0. => y,
                "?:" => z,
                "sin" => x * turn(y).sin(),
                "cos" => x * turn(y).cos(),
                "tan" => x * turn(y).tan(),
                "at2" => y.atan2(x).to_degrees() * 60_000.,
                "cat2" => x * z.atan2(y).cos(),
                "sat2" => x * z.atan2(y).sin(),
                _ => 0.,
            };
            g.insert(*name, if value.is_finite() { value } else { 0. });
        }
        g
    }
}

/// A name or a number in a formula.
fn amount(g: &Guides, s: &str) -> f64 {
    if let Some(value) = g.get(s) {
        return *value;
    }
    for (prefix, side) in [("ssd", "ss"), ("wd", "w"), ("hd", "h")] {
        if let Some(parts) = s.strip_prefix(prefix).and_then(|n| n.parse::<f64>().ok()) {
            return g[side] / parts;
        }
    }
    if let Some((turns, parts)) = s.split_once("cd")
        && let Ok(parts) = parts.parse::<f64>()
    {
        return 21_600_000. * turns.parse().unwrap_or(1.) / parts;
    }
    s.parse().unwrap_or(0.)
}

static KINDS: LazyLock<Vec<Kind>> = LazyLock::new(|| {
    include_str!("ready_shapes/ready.txt")
        .lines()
        .filter_map(Kind::read)
        .collect()
});

/// Shapes that belong together, in Arabic and in English.
pub struct Family {
    pub ar: &'static str,
    pub en: &'static str,
    pub shapes: Vec<Named>,
}

/// A shape people can choose.
pub struct Named {
    pub shape: Ready,
    pub ar: &'static str,
    pub en: &'static str,
}

static FAMILIES: LazyLock<Vec<Family>> = LazyLock::new(|| {
    let mut out: Vec<Family> = vec![];
    for line in include_str!("ready_shapes/names.txt").lines() {
        let words: Vec<_> = line.split('|').collect();
        match words[..] {
            [en, ar] => out.push(Family {
                en: en.trim_start_matches("# "),
                ar,
                shapes: vec![],
            }),
            [id, en, ar] => {
                if let (Some(family), Some(shape)) = (out.last_mut(), Ready::find(id)) {
                    family.shapes.push(Named { shape, ar, en });
                }
            }
            _ => {}
        }
    }
    out
});

/// The shapes to choose from. Lines and connectors are not among them.
pub fn families() -> &'static [Family] {
    &FAMILIES
}

/// A ready shape with the values its handles set.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Ready {
    kind: u8,
    /// In the order of the standard, and zero after the last one.
    values: [i32; MOST_VALUES],
}

impl fmt::Debug for Ready {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())?;
        self.values().try_for_each(|(_, v)| write!(f, " {v}"))
    }
}

impl Ready {
    /// The shape the file format calls `id`, as it is before it is changed.
    pub fn find(id: &str) -> Option<Self> {
        let at = KINDS.iter().position(|kind| kind.id == id)?;
        let mut values = [0; MOST_VALUES];
        for (value, (_, usual)) in values.iter_mut().zip(&KINDS[at].values) {
            *value = *usual;
        }
        let kind = at.try_into().ok()?;
        Some(Self { kind, values })
    }

    /// A `prstGeom`, with the values that are plain numbers.
    pub(crate) fn read(geometry: N) -> Option<Self> {
        let mut shape = Self::find(geometry.a("prst"))?;
        for guide in guides_of(geometry) {
            if let Some((name, value)) = stated(guide)
                && let Some(at) = shape.values().position(|(own, _)| own == name)
            {
                shape.values[at] = value;
            }
        }
        Some(shape)
    }

    /// Whether `read` understands all of a `prstGeom`.
    pub(crate) fn reads_all(geometry: N) -> bool {
        Self::find(geometry.a("prst")).is_some_and(|shape| {
            guides_of(geometry).all(|guide| {
                stated(guide).is_some_and(|(name, _)| shape.values().any(|(own, _)| own == name))
            })
        })
    }

    fn rules(&self) -> &'static Kind {
        &KINDS[usize::from(self.kind)]
    }

    pub fn id(&self) -> &'static str {
        self.rules().id
    }

    fn values(&self) -> impl Iterator<Item = (&'static str, i32)> + use<> {
        let names = self.rules().values.iter().map(|(name, _)| *name);
        names.zip(self.values)
    }

    /// The same shape before its handles were used.
    pub fn usual(self) -> Self {
        Self::find(self.id()).unwrap_or(self)
    }

    /// Lines have ends instead of an area.
    pub fn is_line(&self) -> bool {
        matches!(self.id(), "line" | "lineInv") || self.id().contains("Connector") && !self.flow()
    }

    fn flow(&self) -> bool {
        self.id().starts_with("flowChart")
    }

    pub(crate) fn xml(self) -> String {
        let id = self.id();
        if self == self.usual() {
            return format!(r#"<a:prstGeom prst="{id}"><a:avLst/></a:prstGeom>"#);
        }
        let guides: String = self
            .values()
            .map(|(name, value)| format!(r#"<a:gd name="{name}" fmla="val {value}"/>"#))
            .collect();
        format!(r#"<a:prstGeom prst="{id}"><a:avLst>{guides}</a:avLst></a:prstGeom>"#)
    }

    /// What it looks like in a box.
    pub fn outline(&self, b: Box2) -> anyhow::Result<Vec<rosoom_core::Shape>> {
        layers(self.id(), b, &self.numbers())
    }

    fn numbers(&self) -> Vec<(&'static str, f64)> {
        self.values()
            .map(|(name, value)| (name, f64::from(value)))
            .collect()
    }

    /// Where text goes in it.
    pub(crate) fn text_area(&self, b: Box2) -> Box2 {
        if self.is_line() || self.id() == "rect" {
            return b;
        }
        rosoom_core::preset_geometry(self.id(), b, &self.numbers())
            .map(|shape| shape.text_rect)
            .ok()
            .filter(|area| area.w >= 1. && area.h >= 1.)
            .unwrap_or(b)
    }

    /// Where connectors can hold on to it.
    pub(crate) fn joints(&self, b: Box2) -> Vec<Point> {
        let shape = rosoom_core::preset_geometry(self.id(), b, &self.numbers());
        let sites = shape.map(|shape| shape.sites).unwrap_or_default();
        sites.into_iter().map(|site| (site.x, site.y)).collect()
    }

    /// The joint of another shape that takes the place of one of this shape:
    /// the closest one, in a box that is as wide as it is high.
    pub(crate) fn joint_in(&self, joint: usize, other: &Self) -> Option<usize> {
        if self.kind == other.kind {
            return Some(joint);
        }
        let b = Box2::new(0., 0., 100., 100.);
        let joints = other.joints(b);
        let Some((x, y)) = self.joints(b).get(joint).copied() else {
            return Some(joint.min(joints.len().checked_sub(1)?));
        };
        let far = |at: &Point| (at.0 - x).hypot(at.1 - y);
        let far = joints.iter().map(far).enumerate();
        far.min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
    }

    /// Where its handles are in a box of this size.
    pub fn handles(&self, size: Point) -> Vec<Point> {
        let rules = self.rules();
        let g = rules.guides(wide(size), &self.values.map(f64::from));
        rules.handles.iter().map(|h| h.place(&g)).collect()
    }

    /// The shape after one of its handles was pulled to a place in the box,
    /// or as close to it as it goes.
    pub fn pulled(mut self, which: usize, size: Point, to: Point) -> Self {
        let rules = self.rules();
        let Some(handle) = rules.handles.get(which) else {
            return self;
        };
        if !(to.0.is_finite() && to.1.is_finite()) {
            return self;
        }
        let size = wide(size);
        let mut values = self.values.map(f64::from);
        // Two directions can depend on each other.
        let rounds = if handle.pulls.iter().all(Option::is_some) {
            3
        } else {
            1
        };
        for _ in 0..rounds {
            for (way, pull) in handle.pulls.iter().enumerate() {
                let Some(pull) = pull else { continue };
                let g = rules.guides(size, &values);
                let least = amount(&g, pull.least).max(-FARTHEST);
                let most = amount(&g, pull.most).min(FARTHEST);
                if least > most {
                    continue;
                }
                let off = |value: f64| {
                    let mut values = values;
                    values[pull.value] = value;
                    let at = handle.place(&rules.guides(size, &values));
                    handle.off(way, size, at, to)
                };
                let best = closest(off, least, most, values[pull.value]);
                values[pull.value] = best.round();
            }
        }
        self.values = values.map(|value| value as i32);
        self
    }
}

/// The layers of a ready shape. Rosoom turns some shapes with equal sides, or
/// leaves a part of their box empty. The standard has a joint at each of their
/// corners, one after the other.
pub(crate) fn layers(
    id: &str,
    b: Box2,
    values: &[(&str, f64)],
) -> anyhow::Result<Vec<rosoom_core::Shape>> {
    let mut layers = rosoom_core::preset(id, b, values)?;
    if matches!(id, "pentagon" | "heptagon" | "decagon" | "dodecagon") {
        let mut corners = rosoom_core::preset_geometry(id, b, values)?.sites;
        if id == "pentagon" && corners.len() == 6 {
            // The middle of the lower side.
            corners.remove(3);
        }
        let mut path = rosoom_core::PathBuilder::new();
        for (i, corner) in corners.iter().enumerate() {
            if i == 0 {
                path.move_to(corner.x, corner.y);
            } else {
                path.line_to(corner.x, corner.y);
            }
        }
        path.close();
        layers.truncate(1);
        if let (Some(layer), Some(path)) = (layers.first_mut(), path.finish()) {
            layer.path = path;
        }
    }
    Ok(layers)
}

fn wide((w, h): Point) -> (f64, f64) {
    (f64::from(w), f64::from(h))
}

fn guides_of<'a>(geometry: N<'a>) -> impl Iterator<Item = N<'a>> {
    // A child that is not there is the document.
    let list = Some(geometry.child("avLst")).filter(Node::is_element);
    let guides = list.into_iter().flat_map(|list| list.children());
    guides.filter(Node::is_element)
}

/// A value of the file: its name and its number.
fn stated<'a>(guide: N<'a>) -> Option<(&'a str, i32)> {
    let value = guide.a("fmla").strip_prefix("val ")?;
    Some((guide.a("name"), value.trim().parse().ok()?))
}

impl Handle {
    fn place(&self, g: &Guides) -> Point {
        let [x, y] = self.at.map(|name| amount(g, name) as f32);
        (x, y)
    }

    /// How far it is from where it is pulled to, with a sign where it moves
    /// along a straight line.
    fn off(&self, way: usize, (w, h): (f64, f64), at: Point, to: Point) -> f64 {
        let ((x, y), (to_x, to_y)) = (wide(at), wide(to));
        if !self.turns {
            return if way == 0 { x - to_x } else { y - to_y };
        }
        if way == 1 {
            return (x - to_x).hypot(y - to_y);
        }
        let turn = |x: f64, y: f64| (y - h / 2.).atan2(x - w / 2.);
        let off = turn(x, y) - turn(to_x, to_y);
        off.sin().atan2(off.cos()).abs()
    }
}

/// The value between two limits where `off` is closest to zero.
fn closest(off: impl Fn(f64) -> f64, least: f64, most: f64, now: f64) -> f64 {
    if most - least > WIDE {
        // Without real limits, the handle goes along a line.
        const STEP: f64 = 1000.;
        let mut value = now.clamp(least, most);
        for _ in 0..4 {
            let from = off(value);
            let slope = (off(value + STEP) - from) / STEP;
            if slope == 0. {
                break;
            }
            value = (value - from / slope).clamp(least, most);
        }
        return value;
    }
    const PARTS: usize = 64;
    let part = |i: usize| least + (most - least) * i as f64 / PARTS as f64;
    let mut best = (0, f64::INFINITY);
    for i in 0..=PARTS {
        let off = off(part(i)).abs();
        if off < best.1 {
            best = (i, off);
        }
    }
    let (mut from, mut to) = (
        part(best.0.saturating_sub(1)),
        part((best.0 + 1).min(PARTS)),
    );
    for _ in 0..24 {
        let third = (to - from) / 3.;
        if off(from + third).abs() <= off(to - third).abs() {
            to -= third;
        } else {
            from += third;
        }
    }
    (from + to) / 2.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_is_drawn_and_has_two_names() {
        assert_eq!(KINDS.len(), 187);
        let b = Box2::new(10., 20., 320., 180.);
        for kind in KINDS.iter() {
            let shape = Ready::find(kind.id).unwrap();
            assert!(!shape.outline(b).unwrap().is_empty(), "{}", kind.id);
            let area = shape.text_area(b);
            assert!(area.w >= 1. && area.h >= 1., "{} {area:?}", kind.id);
            let named = families().iter().flat_map(|f| &f.shapes);
            let named = named.filter(|named| named.shape == shape).count();
            assert_eq!(named, usize::from(!shape.is_line()), "{}", kind.id);
        }
    }

    /// They stand upright and fill their box.
    #[test]
    fn shapes_with_equal_sides_are_as_the_standard_draws_them() {
        let b = Box2::new(10., 20., 200., 100.);
        for (id, corners, x, y) in [
            ("pentagon", 5, 110., 20.),
            ("heptagon", 7, 110., 20.),
            ("decagon", 10, 10., 70.),
            ("dodecagon", 12, 10. + 200. * 7906. / 21600., 20.),
        ] {
            let layers = Ready::find(id).unwrap().outline(b).unwrap();
            assert_eq!(layers.len(), 1, "{id}");
            let points = layers[0].path.points();
            assert_eq!(points.len(), corners, "{id}");
            let there =
                |p: &rosoom_core::usvg::tiny_skia_path::Point| (p.x - x).hypot(p.y - y) < 0.1;
            assert!(points.iter().any(there), "{id} {points:?}");
            let all = layers[0].path.bounds();
            assert!((all.width() - 200.).abs() < 0.2, "{id} {all:?}");
            assert!((all.height() - 100.).abs() < 0.2, "{id} {all:?}");
        }
    }

    /// Each handle goes to places it can reach, and stays where it is when it
    /// is let go there.
    #[test]
    fn every_handle_goes_where_it_is_pulled() {
        let far = |a: Point, b: Point| (a.0 - b.0).hypot(a.1 - b.1);
        let mut handles = 0;
        for kind in KINDS.iter() {
            let shape = Ready::find(kind.id).unwrap();
            for size in [(200., 200.), (320., 180.), (120., 300.)] {
                let rest = shape.handles(size);
                handles += rest.len();
                for (i, at) in rest.iter().enumerate() {
                    let what = format!("{} {i} {size:?}", kind.id);
                    let same = shape.pulled(i, size, *at).handles(size)[i];
                    assert!(far(same, *at) < 0.6, "{what}: {at:?} {same:?}");
                    let mut moved = false;
                    for part in [0.1, 0.5, 0.9] {
                        let g = kind.guides(wide(size), &shape.values.map(f64::from));
                        let mut other = shape;
                        for pull in kind.handles[i].pulls.iter().flatten() {
                            let [least, most] = [pull.least, pull.most].map(|s| amount(&g, s));
                            let (least, most) = (least.max(-100_000.), most.min(FARTHEST));
                            let most = if most == FARTHEST { 100_000. } else { most };
                            other.values[pull.value] = (least + (most - least) * part) as i32;
                        }
                        let to = other.handles(size)[i];
                        let there = shape.pulled(i, size, to).handles(size)[i];
                        assert!(far(there, to) < 1., "{what}: {to:?} {there:?}");
                        moved |= far(to, *at) > 0.5;
                    }
                    assert!(moved, "{what} does not move");
                }
            }
        }
        assert_eq!(handles, 3 * 243);
    }

    #[test]
    fn places_a_handle_can_not_reach_are_safe() {
        for kind in KINDS.iter() {
            let shape = Ready::find(kind.id).unwrap();
            for size in [(0.5, 0.5), (1280., 1.), (300., 200.)] {
                for i in 0..kind.handles.len() {
                    for to in [(-5000., 9000.), (f32::NAN, 1.), (size.0 / 2., size.1 / 2.)] {
                        let there = shape.pulled(i, size, to);
                        let at = there.handles(size)[i];
                        assert!(at.0.is_finite() && at.1.is_finite(), "{there:?}");
                    }
                }
            }
        }
    }
}
