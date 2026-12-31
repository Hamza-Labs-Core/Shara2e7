// SPDX-License-Identifier: MPL-2.0
//! Split boundaries into a planar graph, then trace the edges separating
//! different result regions. All operands participate in one arrangement.
//!
//! The edges are parts of the lines and curves themselves. Lines alone are cut on a
//! grid, without any rounding but that of their crossings. With curves, what is nearer
//! than a thousandth of a pixel counts as one point or as one curve.
use super::{MAX_PATH_POINTS, Merge, P};
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeMap, BTreeSet, HashMap};

// Snap only for topology. At the slide coordinate limit (1e6), even the
// cubic intermediate in intersection rounding fits in an i128.
const SCALE: f64 = 65536.;
type V = [i64; 2];
type Edge = (V, V);
fn snap(p: [f64; 2]) -> V {
    p.map(|x| (x * SCALE).round() as i64)
}
fn vertex(p: P) -> V {
    snap(p.map(f64::from))
}
fn point(v: V) -> P {
    v.map(|x| (x as f64 / SCALE) as f32)
}
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1]]
}
fn cross(a: V, b: V) -> i128 {
    i128::from(a[0]) * i128::from(b[1]) - i128::from(a[1]) * i128::from(b[0])
}

// Segments are in lexicographic order, so an overlap's endpoints are
// simply the larger start and smaller end, even on a vertical line.
fn split((a, b): Edge, (c, d): Edge, mut add: impl FnMut(V)) {
    if b < c || d < a || a[1].max(b[1]) < c[1].min(d[1]) || c[1].max(d[1]) < a[1].min(b[1]) {
        return;
    }
    let (r, s, q) = (sub(b, a), sub(d, c), sub(c, a));
    let den = cross(r, s);
    let u = cross(q, r);
    if den == 0 {
        if u == 0 {
            add(a.max(c));
            add(b.min(d))
        }
        return;
    }
    let t = cross(q, s) * den.signum();
    let u = u * den.signum();
    let den = den.abs();
    if (0..=den).contains(&t) && (0..=den).contains(&u) {
        let coord = |i: usize| a[i] + (i128::from(r[i]) * t + den / 2).div_euclid(den) as i64;
        add([coord(0), coord(1)])
    }
}

/// A point on the grid that need not be on one of its corners.
type Q = [f64; 2];

/// Closer than this, points and curves are the same. A point that was cut out of a curve
/// in single precision is off by less.
const NEAR: f64 = SCALE / 1000.;
/// How close two curves come where they meet.
const TOUCH: f64 = SCALE / 10_000.;
/// A part of a curve this close to its chord counts as the chord.
const FLAT: f64 = SCALE / 100_000.;
/// How far a point on a part may be from it.
const REACH: f64 = 1.6 * NEAR;
/// The steps the search for the crossings of all sides may take.
const WORK: usize = 1 << 21;

fn float(v: V) -> Q {
    v.map(|x| x as f64)
}
fn grid(p: Q) -> V {
    p.map(|x| x.round() as i64)
}
fn less(a: Q, b: Q) -> Q {
    [a[0] - b[0], a[1] - b[1]]
}
fn outer(a: Q, b: Q) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}
fn inner(a: Q, b: Q) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}
fn length(a: Q) -> f64 {
    a[0].hypot(a[1])
}
fn between(a: Q, b: Q, t: f64) -> Q {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

/// A line, or a Bézier curve of the second or third degree, on the grid.
#[derive(Clone, Copy)]
struct Curve {
    points: [Q; 4],
    degree: usize,
}

impl Curve {
    fn line(a: V, b: V) -> Self {
        let (a, b) = (float(a), float(b));
        Self {
            points: [a, b, b, b],
            degree: 1,
        }
    }

    fn of(side: &Side) -> Self {
        let handles = &side.handles[..side.handles.len().min(2)];
        let mut points = [side.to; 4];
        points[0] = side.from;
        points[1..=handles.len()].copy_from_slice(handles);
        Self {
            points: points.map(|p| p.map(|x| f64::from(x) * SCALE)),
            degree: handles.len() + 1,
        }
    }

    fn straight(&self) -> bool {
        self.degree == 1
    }

    fn ends(&self) -> (Q, Q) {
        (self.points[0], self.points[self.degree])
    }

    /// The curve is inside of what these span.
    fn hull(&self) -> &[Q] {
        &self.points[..=self.degree]
    }

    /// The polar form, with one place on the curve for each degree. With the same place
    /// each time it is the point there; with two places it is a handle of the part
    /// between them.
    fn polar(&self, places: [f64; 3]) -> Q {
        let mut points = self.points;
        for (i, t) in places.into_iter().take(self.degree).enumerate() {
            for k in 0..self.degree - i {
                points[k] = between(points[k], points[k + 1], t);
            }
        }
        points[0]
    }

    fn at(&self, t: f64) -> Q {
        self.polar([t; 3])
    }

    /// The part from `s` to `t`, which can be the smaller one.
    fn part(&self, s: f64, t: f64) -> Self {
        let mut points = [self.at(t); 4];
        for (j, point) in points.iter_mut().enumerate().take(self.degree) {
            *point = self.polar([0, 1, 2].map(|i| if i < self.degree - j { s } else { t }));
        }
        Self { points, ..*self }
    }

    /// The same curve with its ends at `a` and `b`, which are close to them.
    fn moved(mut self, a: V, b: V) -> Self {
        let (from, to) = self.ends();
        let (a, b) = (less(float(a), from), less(float(b), to));
        let degree = self.degree as f64;
        for (j, point) in self.points.iter_mut().enumerate() {
            let [x, y] = between(a, b, (j as f64 / degree).min(1.));
            point[0] += x;
            point[1] += y;
        }
        self
    }

    /// How far it is at most from its chord, at the same place on both.
    fn bend(&self) -> f64 {
        let degree = self.degree as f64;
        // The second derivative is largest at one of the ends.
        let most = self
            .hull()
            .windows(3)
            .map(|p| length([0, 1].map(|k| p[0][k] - 2. * p[1][k] + p[2][k])))
            .fold(0., f64::max);
        most * degree * (degree - 1.) / 8.
    }

    /// The places where it turns back from left to right or from top to bottom. The
    /// parts between them never cross themselves, nor the same line across or down twice.
    fn turns(&self) -> Vec<f64> {
        let mut turns: Vec<f64> = vec![];
        for k in [0, 1] {
            let step = |i: usize| self.points[i + 1][k] - self.points[i][k];
            let roots = match self.degree {
                2 => [step(0) / (step(0) - step(1)), f64::NAN],
                3 => {
                    let (a, half) = (step(0) - 2. * step(1) + step(2), step(1) - step(0));
                    let root = (half * half - a * step(0)).sqrt();
                    let sum = -(half + root.copysign(half));
                    [sum / a, step(0) / sum]
                }
                _ => continue,
            };
            turns.extend(roots.into_iter().filter(|t| (1e-9..1. - 1e-9).contains(t)));
        }
        turns.sort_by(f64::total_cmp);
        turns
    }

    /// Where `f`, which only rises along the curve, gets to 0.
    fn rise(&self, f: impl Fn(Q) -> f64) -> f64 {
        let (mut low, mut high) = (0., 1.);
        for _ in 0..48 {
            let t = (low + high) / 2.;
            if f(self.at(t)) < 0. {
                low = t;
            } else {
                high = t;
            }
        }
        (low + high) / 2.
    }

    /// Of a curve without turns: the place that is next to a point, and how far they are
    /// from each other. For a point beside the curve that is up to 1.5 times too much.
    fn near(&self, p: Q) -> (f64, f64) {
        let (a, b) = self.ends();
        let way = less(b, a);
        let t = if self.straight() {
            (inner(less(p, a), way) / inner(way, way)).clamp(0., 1.)
        } else {
            let way = way.map(f64::signum);
            self.rise(|q| inner(less(q, p), way))
        };
        (t, length(less(self.at(t), p)))
    }

    /// Twice the area between the curve and its chord. Three points of Gauss are exact
    /// for all degrees here.
    fn bulge(&self) -> f64 {
        if self.straight() {
            return 0.;
        }
        let off = 0.15f64.sqrt();
        let share = |t: f64| {
            // The first handle of a part is on its tangent.
            let [p, q, ..] = self.part(t, t + 1.).points;
            let slope = less(q, p).map(|x| x * self.degree as f64);
            outer(less(p, self.points[0]), slope)
        };
        (5. * share(0.5 - off) + 8. * share(0.5) + 5. * share(0.5 + off)) / 18.
    }
}

/// Whether a line goes between them, so they don't come near each other.
fn apart(a: &Curve, b: &Curve) -> bool {
    let normal = |c: &Curve| {
        let (from, to) = c.ends();
        let [x, y] = less(to, from);
        let long = x.hypot(y);
        if long > 0. {
            [-y / long, x / long]
        } else {
            [1., 0.]
        }
    };
    [[1., 0.], [0., 1.], normal(a), normal(b)]
        .into_iter()
        .any(|axis| {
            let [a, b] = [a, b].map(|c| {
                c.hull()
                    .iter()
                    .map(|p| inner(*p, axis))
                    .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], x| {
                        [low.min(x), high.max(x)]
                    })
            });
            a[0] > b[1] + TOUCH || b[0] > a[1] + TOUCH
        })
}

/// Where on two chords they cross, or else are nearest, if that is close enough.
fn touch((a, b): (Q, Q), (c, d): (Q, Q)) -> Option<(f64, f64)> {
    let (r, s, w) = (less(b, a), less(d, c), less(c, a));
    let gap = |t: f64, u: f64| length(less(between(a, b, t), between(c, d, u)));
    let den = outer(r, s);
    let (t, u) = (outer(w, s) / den, outer(w, r) / den);
    let on = 0.0..=1.0;
    if on.contains(&t) && on.contains(&u) && gap(t, u) <= TOUCH {
        return Some((t, u));
    }
    let onto = |p: Q, from: Q, way: Q| {
        let long = inner(way, way);
        if long > 0. {
            (inner(less(p, from), way) / long).clamp(0., 1.)
        } else {
            0.
        }
    };
    [
        (0., onto(a, c, s)),
        (1., onto(b, c, s)),
        (onto(c, a, r), 0.),
        (onto(d, a, r), 1.),
    ]
    .into_iter()
    .map(|(t, u)| (gap(t, u), t, u))
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .filter(|(gap, ..)| *gap <= TOUCH)
    .map(|(_, t, u)| (t, u))
}

/// Where two curves without turns meet, as places on both. They are halved until what
/// is left has no room for a crossing or is as good as straight. Each half bends a
/// quarter as much, so that ends soon.
fn meet(a: &Curve, b: &Curve, work: &mut usize) -> Result<Vec<(f64, f64)>> {
    // Of one that lies on the other only the ends count, and those are known.
    let lies = |a: &Curve, b: &Curve| {
        [0., 0.25, 0.5, 0.75, 1.]
            .into_iter()
            .all(|t| b.near(a.at(t)).1 <= NEAR)
    };
    if lies(a, b) || lies(b, a) {
        return Ok(vec![]);
    }
    let mut hits: Vec<(f64, f64)> = vec![];
    let mut open = vec![((*a, 0., 1.), (*b, 0., 1.))];
    while let Some((one, two)) = open.pop() {
        *work = work.checked_sub(1).context("too many intersections")?;
        if apart(&one.0, &two.0) {
            continue;
        }
        let bends = (one.0.bend(), two.0.bend());
        if bends.0 <= FLAT && bends.1 <= FLAT {
            hits.extend(touch(one.0.ends(), two.0.ends()).map(|(t, u)| {
                let place = |(_, from, to): (Curve, f64, f64), t: f64| from + (to - from) * t;
                (place(one, t), place(two, u))
            }));
            continue;
        }
        let halves = |(curve, from, to): (Curve, f64, f64)| {
            let mid = (from + to) / 2.;
            [
                (curve.part(0., 0.5), from, mid),
                (curve.part(0.5, 1.), mid, to),
            ]
        };
        if bends.0 >= bends.1 {
            open.extend(halves(one).map(|half| (half, two)));
        } else {
            open.extend(halves(two).map(|half| (one, half)));
        }
    }
    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    // Where they go together for a while, only the two ends of that count.
    let together: Vec<bool> = hits
        .windows(2)
        .map(|pair| b.near(a.at((pair[0].0 + pair[1].0) / 2.)).1 <= NEAR)
        .collect();
    let within = |i: usize| i > 0 && i < together.len() && together[i - 1] && together[i];
    Ok(hits
        .into_iter()
        .enumerate()
        .filter(|(i, _)| !within(*i))
        .map(|(_, hit)| hit)
        .collect())
}

/// The corners of the graph. With curves, one that is found close to another is that one.
#[derive(Default)]
struct Vertices {
    cells: HashMap<V, Vec<V>>,
    all: Vec<V>,
}

impl Vertices {
    /// More than [`NEAR`], so what is near is in a cell around.
    const CELL: i64 = 66;

    fn add(&mut self, v: V) {
        let cell = self
            .cells
            .entry(v.map(|x| x.div_euclid(Self::CELL)))
            .or_default();
        if !cell.contains(&v) {
            cell.push(v);
            self.all.push(v);
        }
    }

    fn weld(&mut self, v: V) -> V {
        let [x, y] = v.map(|x| x.div_euclid(Self::CELL));
        let known = (x - 1..=x + 1)
            .flat_map(|x| (y - 1..=y + 1).map(move |y| [x, y]))
            .filter_map(|cell| self.cells.get(&cell))
            .flatten()
            .map(|known| (length(float(sub(*known, v))), *known))
            .filter(|(far, _)| *far <= NEAR)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        if let Some((_, known)) = known {
            return known;
        }
        self.add(v);
        v
    }
}

/// A part of a side without turns, in the direction of its ring.
struct Piece {
    curve: Curve,
    ends: [V; 2],
    member: usize,
    source: usize,
    /// Where on the side it starts and ends.
    places: (f64, f64),
}

impl Piece {
    fn edge(&self) -> Edge {
        let [a, b] = self.ends;
        (a.min(b), a.max(b))
    }
}

/// Where a piece is cut, with both of its ends, along the piece.
type Cuts = Vec<(f64, V)>;

fn pieces(sides: &[(usize, &Side)]) -> Result<Vec<Piece>> {
    let mut pieces = vec![];
    for (source, (member, side)) in sides.iter().enumerate() {
        let curve = Curve::of(side);
        let (mut a, mut s) = (vertex(side.from), 0.);
        for t in curve.turns().into_iter().chain([1.]) {
            let b = if t == 1. {
                vertex(side.to)
            } else {
                grid(curve.at(t))
            };
            if a == b {
                continue;
            }
            let part = if curve.straight() {
                Curve::line(a, b)
            } else {
                curve.part(s, t).moved(a, b)
            };
            pieces.push(Piece {
                curve: part,
                ends: [a, b],
                member: *member,
                source,
                places: (s, t),
            });
            ensure!(pieces.len() <= MAX_PATH_POINTS, "too many input edges");
            (a, s) = (b, t);
        }
    }
    Ok(pieces)
}

fn cut_lines(pieces: &[Piece]) -> Result<Vec<Cuts>> {
    let mut cuts: Vec<_> = pieces.iter().map(|p| BTreeSet::from(p.ends)).collect();
    let mut count = pieces.len();
    for (i, a) in pieces.iter().enumerate() {
        for (j, b) in pieces.iter().enumerate().take(i) {
            split(a.edge(), b.edge(), |p| {
                count += usize::from(cuts[i].insert(p)) + usize::from(cuts[j].insert(p));
            });
            ensure!(count <= MAX_PATH_POINTS * 2, "too many intersections");
        }
    }
    let along = |(piece, points): (&Piece, BTreeSet<V>)| {
        let places = points
            .into_iter()
            .map(|v| (piece.curve.near(float(v)).0, v));
        let mut cuts: Cuts = places.collect();
        if piece.ends[0] > piece.ends[1] {
            cuts.reverse();
        }
        cuts
    };
    Ok(pieces.iter().zip(cuts).map(along).collect())
}

/// Find all corners first, then cut each piece at those that are on it. So a corner is
/// on all that goes through it, however it was found.
fn cut_curves(pieces: &mut Vec<Piece>) -> Result<Vec<Cuts>> {
    let mut vertices = Vertices::default();
    for v in pieces
        .iter()
        .filter(|p| p.curve.straight())
        .flat_map(|p| p.ends)
    {
        vertices.add(v);
    }
    let mut names = HashMap::new();
    for piece in pieces.iter_mut().filter(|p| !p.curve.straight()) {
        piece.ends = piece
            .ends
            .map(|v| *names.entry(v).or_insert_with(|| vertices.weld(v)));
        piece.curve = piece.curve.moved(piece.ends[0], piece.ends[1]);
    }
    pieces.retain(|p| p.ends[0] != p.ends[1]);
    let boxes: Vec<[Q; 2]> = pieces
        .iter()
        .map(|p| {
            let start = [[f64::INFINITY; 2], [f64::NEG_INFINITY; 2]];
            p.curve.hull().iter().fold(start, |[low, high], p| {
                [
                    [low[0].min(p[0] - REACH), low[1].min(p[1] - REACH)],
                    [high[0].max(p[0] + REACH), high[1].max(p[1] + REACH)],
                ]
            })
        })
        .collect();
    let shared = |[a, b]: [Q; 2], [c, d]: [Q; 2]| {
        a[0] <= d[0] && c[0] <= b[0] && a[1] <= d[1] && c[1] <= b[1]
    };
    let mut work = WORK;
    for (i, a) in pieces.iter().enumerate() {
        for (j, b) in pieces.iter().enumerate().take(i) {
            if !shared(boxes[i], boxes[j]) {
                continue;
            }
            if a.curve.straight() && b.curve.straight() {
                split(a.edge(), b.edge(), |v| vertices.add(v));
            } else {
                for (t, u) in meet(&a.curve, &b.curve, &mut work)? {
                    vertices.weld(grid(between(a.curve.at(t), b.curve.at(u), 0.5)));
                }
            }
            ensure!(
                vertices.all.len() <= MAX_PATH_POINTS * 2,
                "too many intersections"
            );
        }
    }
    let mut count = 0;
    pieces
        .iter()
        .zip(&boxes)
        .map(|(piece, bounds)| {
            let mut cuts: Cuts = vec![(0., piece.ends[0])];
            for &v in &vertices.all {
                let p = float(v);
                if piece.ends.contains(&v) || !shared(*bounds, [p, p]) {
                    continue;
                }
                work = work.checked_sub(1).context("too many intersections")?;
                let (t, far) = piece.curve.near(p);
                if far <= REACH && (1e-9..1. - 1e-9).contains(&t) {
                    cuts.push((t, v));
                }
            }
            cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
            cuts.push((1., piece.ends[1]));
            count += cuts.len();
            ensure!(count <= MAX_PATH_POINTS * 3, "too many intersections");
            Ok(cuts)
        })
        .collect()
}

/// An edge of the graph, from its smaller end to the larger one. Pieces that lie on each
/// other have the same.
struct Span {
    ends: Edge,
    curve: Curve,
    /// The side it is a part of, and where on it its two ends are.
    source: usize,
    places: (f64, f64),
}

/// A piece of a member goes along a span: 1 from its smaller end on, or -1.
struct Use {
    span: usize,
    member: usize,
    sign: i32,
}

fn spans(pieces: &[Piece], cuts: &[Cuts]) -> (Vec<Span>, Vec<Use>) {
    let mut spans: Vec<Span> = vec![];
    let mut uses = vec![];
    let mut known: HashMap<Edge, Vec<usize>> = HashMap::new();
    for (piece, cuts) in pieces.iter().zip(cuts) {
        for pair in cuts.windows(2) {
            let ((s, p), (t, q)) = (pair[0], pair[1]);
            if p == q {
                continue;
            }
            let (ends, s, t, sign) = if p < q {
                ((p, q), s, t, 1)
            } else {
                ((q, p), t, s, -1)
            };
            let [w, h] = float(sub(q, p)).map(f64::abs);
            let curve = if piece.curve.straight() || w.max(h) < 4. * NEAR {
                Curve::line(ends.0, ends.1)
            } else {
                piece.curve.part(s, t).moved(ends.0, ends.1)
            };
            let same = known.entry(ends).or_default();
            let on = |old: &Curve| {
                old.straight() && curve.straight() || old.near(curve.at(0.5)).1 <= 2. * NEAR
            };
            let old = same.iter().copied().find(|&i| on(&spans[i].curve));
            let span = old.unwrap_or_else(|| {
                let (from, to) = piece.places;
                let place = |t: f64| from + (to - from) * t;
                spans.push(Span {
                    ends,
                    curve,
                    source: piece.source,
                    places: (place(s), place(t)),
                });
                same.push(spans.len() - 1);
                spans.len() - 1
            });
            uses.push(Use {
                span,
                member: piece.member,
                sign,
            });
        }
    }
    (spans, uses)
}

impl Span {
    /// Where it goes across a line that is at `twice` / 2: a level one, or with `swap` an
    /// upright one.
    fn across(&self, twice: i64, swap: bool) -> f64 {
        let main = usize::from(!swap);
        let level = twice as f64 / 2.;
        let (a, b) = self.curve.ends();
        let way = b[main] - a[main];
        if self.curve.straight() {
            return a[1 - main] + (b[1 - main] - a[1 - main]) * (level - a[main]) / way;
        }
        let t = self.curve.rise(|p| (p[main] - level) * way.signum());
        self.curve.at(t)[1 - main]
    }

    /// The angle at which it goes away from its end `from`, as it is `room` farther on.
    /// Parts that start in the same direction are apart there.
    fn leaves(&self, from: V, room: f64) -> f64 {
        let start = float(from);
        let forward = from == self.ends.0;
        let p = if self.curve.straight() {
            float(if forward { self.ends.1 } else { self.ends.0 })
        } else {
            let far = |p: Q| length(less(p, start)) - room;
            let t = if forward {
                self.curve.rise(far)
            } else {
                self.curve.rise(|p| -far(p))
            };
            self.curve.at(t)
        };
        let [x, y] = less(p, start);
        y.atan2(x)
    }
}

fn turned([x, y]: V, swap: bool) -> V {
    if swap { [y, x] } else { [x, y] }
}

/// The middle of a span, from where a ray goes to the right. A span that is more level
/// than upright has its x and y the other way around, so the ray always goes across it.
struct Probe {
    span: usize,
    swap: bool,
    /// Twice the point between the two ends.
    mid: V,
    /// Where on that level the span is.
    across: f64,
}

impl Probe {
    fn new(spans: &[Span], span: usize) -> Self {
        let (a, b) = spans[span].ends;
        let [w, h] = sub(b, a);
        let swap = w.abs() > h.abs();
        let mid = turned([a[0] + b[0], a[1] + b[1]], swap);
        Self {
            span,
            swap,
            mid,
            across: spans[span].across(mid[1], swap),
        }
    }

    /// Whether the ray goes through another span: 1 if that rises there, -1 if it falls
    /// and else 0. The ray starts an infinitesimal step along `normal`. Only exact ties
    /// need the step, so narrow faces need no epsilon tuning.
    fn crosses(&self, spans: &[Span], other: usize, normal: V) -> i32 {
        let span = &spans[other];
        let [a, b] = [span.ends.0, span.ends.1].map(|v| turned(v, self.swap));
        let above = |v: V| (2 * v[1], 0) > (self.mid[1], normal[1]);
        if above(a) == above(b) {
            return 0;
        }
        let direction = sub(b, a);
        let beyond = if other == self.span {
            normal[0] < 0
        } else if span.curve.straight() && spans[self.span].curve.straight() {
            let side = cross(direction, sub(self.mid, [2 * a[0], 2 * a[1]]));
            let left = side > 0 || (side == 0 && cross(direction, normal) > 0);
            left == (direction[1] > 0)
        } else {
            let (low, high) = (a[0].min(b[0]) as f64, a[0].max(b[0]) as f64);
            let at = if low > self.across + NEAR {
                low
            } else if high < self.across - NEAR {
                high
            } else {
                span.across(self.mid[1], self.swap)
            };
            at > self.across || (at == self.across && normal[0] < 0)
        };
        match (beyond, direction[1] > 0) {
            (false, _) => 0,
            (true, true) => 1,
            (true, false) => -1,
        }
    }

    /// The members around the point: nonzero winding, for each on its own. The bit mask
    /// also identifies every distinct fragment.
    fn members(&self, spans: &[Span], uses: &[Use], normal: V) -> u128 {
        let mut winding = [0i32; 128];
        let mut mask = 0u128;
        for u in uses {
            let crosses = self.crosses(spans, u.span, normal);
            if crosses == 0 {
                continue;
            }
            winding[u.member] += crosses * u.sign;
            let bit = 1u128 << u.member;
            if winding[u.member] == 0 {
                mask &= !bit;
            } else {
                mask |= bit;
            }
        }
        mask
    }
}

fn label(mask: u128, all: u128, op: Merge) -> u128 {
    match op {
        Merge::Fragment => mask,
        Merge::Union => u128::from(mask != 0),
        Merge::Xor => u128::from(mask.count_ones() % 2 == 1),
        Merge::Intersect => u128::from(mask == all),
        Merge::Subtract => u128::from(mask == 1),
    }
}

/// A side of an operand: a line, or a curve with one or two handles.
#[derive(Clone)]
pub(super) struct Side {
    pub from: P,
    pub handles: Vec<P>,
    pub to: P,
}

/// A shape, and which operand it is part of. A group has many.
pub(super) struct Member {
    pub operand: usize,
    pub rings: Vec<Vec<Side>>,
}

/// A closed boundary: where it starts, and the handles and the end of each side.
pub(super) struct Ring {
    pub start: P,
    pub sides: Vec<(Vec<P>, P)>,
}

/// The operands of the members in `mask`.
fn owners(members: &[Member], mask: u128) -> u128 {
    members
        .iter()
        .enumerate()
        .filter(|(i, _)| (mask >> i) & 1 == 1)
        .fold(0, |all, (_, member)| all | (1 << member.operand))
}

/// The regions of the result, each a shell with its holes. All sides are parts of the
/// original ones.
pub(super) fn combine(members: &[Member], op: Merge) -> Result<Vec<Vec<Ring>>> {
    ensure!(members.len() <= 128, "too many shapes");
    let mut all = 0u128;
    for member in members {
        ensure!(member.operand < 128, "too many shapes");
        all |= 1 << member.operand;
    }
    let sides: Vec<(usize, &Side)> = members
        .iter()
        .enumerate()
        .flat_map(|(i, member)| member.rings.iter().flatten().map(move |side| (i, side)))
        .collect();
    let mut pieces = pieces(&sides)?;
    // Without curves nothing is moved, and no face is too thin.
    let (cuts, thin) = if pieces.iter().all(|p| p.curve.straight()) {
        (cut_lines(&pieces)?, 0.)
    } else {
        (cut_curves(&mut pieces)?, NEAR)
    };
    let (spans, uses) = spans(&pieces, &cuts);

    // Probe either side of each span. Shared ones disappear if both sides have the same
    // label, regardless of input direction.
    let mut borders: BTreeMap<u128, BTreeSet<Step>> = BTreeMap::new();
    for (id, span) in spans.iter().enumerate() {
        let probe = Probe::new(&spans, id);
        let (a, b) = span.ends;
        let [dx, dy] = turned(sub(b, a), probe.swap);
        let side = |normal| {
            let inside = owners(members, probe.members(&spans, &uses, normal));
            label(inside, all, op)
        };
        let (mut left, mut right) = (side([-dy, dx]), side([dy, -dx]));
        if probe.swap {
            // As in a mirror.
            std::mem::swap(&mut left, &mut right);
        }
        if left != right {
            if left != 0 {
                borders.entry(left).or_default().insert((a, b, id));
            }
            if right != 0 {
                borders.entry(right).or_default().insert((b, a, id));
            }
        }
    }
    ensure!(
        borders.values().map(BTreeSet::len).sum::<usize>() <= MAX_PATH_POINTS,
        "too many result edges"
    );
    let mut result = vec![];
    for border in borders.into_values() {
        trace(border, &spans, thin, &mut result)?
    }
    ensure!(result.len() <= 1024, "too many fragments");
    Ok(result
        .iter()
        .map(|region| {
            region
                .iter()
                .map(|ring| rebuild(ring, &spans, &sides))
                .collect()
        })
        .collect())
}

/// Along a span from one of its ends to the other.
type Step = (V, V, usize);
/// The corners of a closed boundary, each with the span after it.
type Loop = Vec<(V, usize)>;

/// Put the spans of one side together again, as a part of the side.
fn rebuild(ring: &[(V, usize)], spans: &[Span], sides: &[(usize, &Side)]) -> Ring {
    let n = ring.len();
    let parts: Vec<(usize, f64, f64)> = ring
        .iter()
        .map(|&(from, id)| {
            let span = &spans[id];
            let (s, t) = span.places;
            if from == span.ends.0 {
                (span.source, s, t)
            } else {
                (span.source, t, s)
            }
        })
        .collect();
    let goes_on = |i: usize| {
        let (before, after) = (parts[(i + n - 1) % n], parts[i % n]);
        before.0 == after.0
            && (before.2 - after.1).abs() < 1e-6
            && (before.2 - before.1) * (after.2 - after.1) > 0.
    };
    let first = (0..n).find(|i| !goes_on(*i)).unwrap_or(0);
    let mut out = Ring {
        start: point(ring[first].0),
        sides: vec![],
    };
    let mut i = 0;
    while i < n {
        let mut end = i + 1;
        while end < n && goes_on(first + end) {
            end += 1;
        }
        let (source, s, _) = parts[(first + i) % n];
        let t = parts[(first + end - 1) % n].2;
        let (a, b) = (ring[(first + i) % n].0, ring[(first + end) % n].0);
        let part = Curve::of(sides[source].1).part(s, t).moved(a, b);
        let handles = &part.points[1..part.degree];
        out.sides.push((
            handles
                .iter()
                .map(|p| p.map(|x| (x / SCALE) as f32))
                .collect(),
            point(b),
        ));
        i = end;
    }
    out
}

fn area(ring: &[V]) -> i128 {
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(&a, &b)| cross(a, b))
        .sum()
}

/// Twice the area of a loop, with what its curves add to it.
fn size(ring: &[(V, usize)], spans: &[Span]) -> f64 {
    let corners: Vec<V> = ring.iter().map(|(v, _)| *v).collect();
    let bulges = ring.iter().map(|&(from, id)| {
        let span = &spans[id];
        let bulge = span.curve.bulge();
        if from == span.ends.0 { bulge } else { -bulge }
    });
    area(&corners) as f64 + bulges.sum::<f64>()
}

fn trace(
    mut edges: BTreeSet<Step>,
    spans: &[Span],
    thin: f64,
    result: &mut Vec<Vec<Loop>>,
) -> Result<()> {
    let mut shells = vec![];
    let mut holes = vec![];
    while let Some((start, mut at, mut id)) = edges.pop_first() {
        let mut ring = vec![(start, id)];
        let mut prev = start;
        while at != start {
            // With filled space on the left, turn clockwise from the
            // incoming twin. This separates faces touching at one vertex.
            let next: Vec<Step> = edges
                .range((at, [i64::MIN; 2], 0)..=(at, [i64::MAX; 2], usize::MAX))
                .copied()
                .collect();
            let room = next
                .iter()
                .map(|step| step.1)
                .chain([prev])
                .map(|v| length(float(sub(v, at))))
                .fold(f64::INFINITY, f64::min)
                / 2.;
            let back = spans[id].leaves(at, room);
            let turn =
                |id: usize| (back - spans[id].leaves(at, room)).rem_euclid(std::f64::consts::TAU);
            let step = next
                .into_iter()
                .min_by(|a, b| turn(a.2).total_cmp(&turn(b.2)))
                .context("open result boundary")?;
            edges.remove(&step);
            ring.push((at, step.2));
            (prev, at, id) = step;
        }
        let size = size(&ring, spans);
        let around: f64 = ring
            .iter()
            .map(|&(_, id)| length(float(sub(spans[id].ends.1, spans[id].ends.0))))
            .sum();
        if size.abs() <= thin * around {
            continue;
        }
        if size > 0. {
            shells.push((size, ring))
        } else {
            holes.push(ring)
        }
    }
    shells.sort_by(|a, b| a.0.total_cmp(&b.0));
    let base = result.len();
    for (_, ring) in &shells {
        result.push(vec![ring.clone()])
    }
    for hole in holes {
        // The middle of a side is on no other boundary, while a corner can be.
        let probe = Probe::new(spans, hole[0].1);
        let owner = shells
            .iter()
            .position(|(_, ring)| {
                let through = ring.iter().map(|s| probe.crosses(spans, s.1, [1, 0]));
                through.filter(|crosses| *crosses != 0).count() % 2 == 1
            })
            .context("hole outside shape")?;
        result[base + owner].push(hole);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use Merge::*;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Vec<P> {
        vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
    }
    type Polygons = Vec<Vec<Vec<P>>>;

    fn straight(operand: usize, rings: &[Vec<P>]) -> Member {
        let side = |ring: &[P], i: usize| Side {
            from: ring[i],
            handles: vec![],
            to: ring[(i + 1) % ring.len()],
        };
        let rings = rings
            .iter()
            .map(|ring| (0..ring.len()).map(|i| side(ring, i)).collect())
            .collect();
        Member { operand, rings }
    }
    fn corners(parts: Vec<Vec<Ring>>) -> Polygons {
        let ring = |ring: Ring| {
            assert!(ring.sides.iter().all(|(handles, _)| handles.is_empty()));
            ring.sides.into_iter().map(|(_, end)| end).collect()
        };
        parts
            .into_iter()
            .map(|region| region.into_iter().map(ring).collect())
            .collect()
    }
    fn run(op: Merge, rings: Vec<Vec<P>>) -> Polygons {
        let members: Vec<_> = rings
            .into_iter()
            .enumerate()
            .map(|(i, ring)| straight(i, &[ring]))
            .collect();
        corners(combine(&members, op).unwrap())
    }
    fn coverage(parts: &Polygons) -> f64 {
        parts
            .iter()
            .flatten()
            .map(|r| {
                area(&r.iter().copied().map(vertex).collect::<Vec<_>>()) as f64
                    / (2. * SCALE * SCALE)
            })
            .sum()
    }
    #[test]
    fn shared_edges_and_touching_vertices() {
        let square = rect(0., 0., 10., 10.);
        let adjacent = rect(10., 2., 5., 4.);
        let joined = run(Union, vec![square.clone(), adjacent.clone()]);
        assert_eq!(joined.len(), 1);
        assert_eq!(coverage(&joined), 120.);
        assert!(run(Intersect, vec![square.clone(), adjacent]).is_empty());
        let corners = run(Union, vec![square.clone(), rect(10., 10., 10., 10.)]);
        assert_eq!(corners.len(), 2);
        let reversed = square.iter().copied().rev().collect::<Vec<_>>();
        for op in [Subtract, Xor] {
            assert!(run(op, vec![square.clone(), reversed.clone()]).is_empty());
        }
        assert_eq!(coverage(&run(Intersect, vec![square, reversed])), 100.);
    }
    #[test]
    fn holes_belong_to_their_shell() {
        let pair = vec![rect(-5., -5., 10., 10.), rect(-2., -2., 4., 4.)];
        let cut = run(Subtract, pair.clone());
        assert_eq!(cut.len(), 1);
        assert_eq!(cut[0].len(), 2);
        assert_eq!(coverage(&cut), 84.);
        let pieces = run(Fragment, pair);
        assert_eq!(pieces.len(), 2);
        assert_eq!(coverage(&pieces), 100.);
        let members = [straight(0, &cut[0]), straight(1, &[rect(-1., -1., 2., 2.)])];
        assert!(combine(&members, Intersect).unwrap().is_empty());
    }
    #[test]
    fn members_of_one_operand_act_together() {
        let members = [
            straight(0, &[rect(0., 0., 30., 10.)]),
            straight(1, &[rect(5., 2., 5., 5.)]),
            straight(1, &[rect(8., 2., 5., 5.)]),
        ];
        let run = |op| corners(combine(&members, op).unwrap());
        assert_eq!(coverage(&run(Subtract)), 260.);
        assert_eq!(coverage(&run(Intersect)), 40.);
        assert_eq!(coverage(&run(Xor)), 260.);
        assert_eq!(run(Fragment).len(), 2);
    }
    /// Four arcs around `x`, 0.
    fn circle(operand: usize, x: f32, r: f32) -> Member {
        let k = r * 0.552_284_8;
        let at = [[r, 0.], [0., r], [-r, 0.], [0., -r]];
        let handles = [
            [[r, k], [k, r]],
            [[-k, r], [-r, k]],
            [[-r, -k], [-k, -r]],
            [[k, -r], [r, -k]],
        ];
        let go = |p: P| [p[0] + x, p[1]];
        let ring = (0..4)
            .map(|i| Side {
                from: go(at[i]),
                handles: handles[i].map(go).to_vec(),
                to: go(at[(i + 1) % 4]),
            })
            .collect();
        Member {
            operand,
            rings: vec![ring],
        }
    }
    /// The point at `t` of a curve with these ends and handles.
    fn on_curve(points: &[P], t: f64) -> [f64; 2] {
        let mut left: Vec<[f64; 2]> = points.iter().map(|p| p.map(f64::from)).collect();
        while left.len() > 1 {
            left = left
                .windows(2)
                .map(|w| [0, 1].map(|k| w[0][k] + (w[1][k] - w[0][k]) * t))
                .collect();
        }
        left[0]
    }
    /// The area inside of a boundary of curves, by Green's theorem on many points.
    fn extent(ring: &Ring) -> f64 {
        let mut from = ring.start;
        let mut sum = 0.;
        for (handles, to) in &ring.sides {
            let points: Vec<P> = [&[from][..], handles, &[*to]].concat();
            let mut p = from.map(f64::from);
            for i in 1..=2000 {
                let q = on_curve(&points, f64::from(i) / 2000.);
                sum += p[0] * q[1] - p[1] * q[0];
                p = q;
            }
            from = *to;
        }
        assert_eq!(from, ring.start);
        sum / 2.
    }
    #[test]
    fn parts_of_curves_are_curves_with_the_same_area() {
        let members = [circle(0, 0., 100.), circle(1, 100., 100.)];
        // Two circles through the centre of each other.
        let lens = 1e4 * (2. * std::f64::consts::PI / 3. - 3f64.sqrt() / 2.);
        let disc = 1e4 * std::f64::consts::PI;
        for (op, count, want) in [
            (Union, 1, 2. * disc - lens),
            (Intersect, 1, lens),
            (Subtract, 1, disc - lens),
            (Xor, 2, 2. * (disc - lens)),
            (Fragment, 3, 2. * disc - lens),
        ] {
            let parts = combine(&members, op).unwrap();
            assert_eq!(parts.len(), count, "{op:?}");
            let sides = parts.iter().flatten().flat_map(|ring| &ring.sides);
            assert!(sides.clone().all(|(handles, _)| handles.len() == 2));
            // An arc is cut at most once by the other circle.
            assert!(sides.count() <= 20, "{op:?}");
            let got: f64 = parts.iter().flatten().map(extent).sum();
            // The arcs themselves are 0.03 % larger than a circle.
            assert!((got / want - 1.).abs() < 1e-3, "{op:?}: {got}, not {want}");
        }
    }
    fn side(points: &[P]) -> Side {
        Side {
            from: points[0],
            handles: points[1..points.len() - 1].to_vec(),
            to: points[points.len() - 1],
        }
    }
    fn whole(parts: &[Vec<Ring>]) -> f64 {
        parts.iter().flatten().map(extent).sum()
    }
    #[test]
    fn a_narrow_crossing_far_below_any_chord_is_found() {
        // Between 507 and 508 the curve is 0.196 to 0.256 above its lowest point.
        let bowl = Member {
            operand: 0,
            rings: vec![vec![
                side(&[[0., 1000.], [500., -1000.], [1000., 1000.]]),
                side(&[[1000., 1000.], [0., 1000.]]),
            ]],
        };
        let members = [bowl, straight(1, &[rect(507., 0., 1., 0.4)])];
        let both = combine(&members, Intersect).unwrap();
        assert_eq!(both.len(), 1);
        assert!((whole(&both) - 0.174_667).abs() < 1e-3, "{}", whole(&both));
        let ring = &both[0][0];
        // The bottom is still a part of the curve, and its ends are on it.
        let mut from = ring.start;
        let mut curves = 0;
        for (handles, to) in &ring.sides {
            if !handles.is_empty() {
                curves += 1;
                for [x, y] in [from, *to].map(|p| p.map(f64::from)) {
                    let want = 1000. * (1. - x / 500.).powi(2);
                    assert!((y - want).abs() < 2e-3, "{x} {y}, not {want}");
                }
            }
            from = *to;
        }
        assert_eq!(curves, 1);
    }
    #[test]
    fn curves_that_only_touch_keep_their_areas() {
        let disc = |r: f64| std::f64::consts::PI * r * r;
        let turned = |mut member: Member| {
            let (sin, cos) = 0.7f32.sin_cos();
            let turn = |[x, y]: P| [x * cos - y * sin, x * sin + y * cos];
            for side in member.rings.iter_mut().flatten() {
                side.from = turn(side.from);
                side.to = turn(side.to);
                side.handles.iter_mut().for_each(|p| *p = turn(*p));
            }
            member
        };
        for tilt in [false, true] {
            let place = |member: Member| if tilt { turned(member) } else { member };
            // Beside each other, and one inside of the other.
            for (x, r, op, want) in [
                (200., 100., Union, 2. * disc(100.)),
                (200., 100., Intersect, 0.),
                (200., 100., Subtract, disc(100.)),
                (50., 50., Union, disc(100.)),
                (50., 50., Intersect, disc(50.)),
                (50., 50., Subtract, disc(100.) - disc(50.)),
                (50., 50., Xor, disc(100.) - disc(50.)),
            ] {
                let members = [place(circle(0, 0., 100.)), place(circle(1, x, r))];
                let got = whole(&combine(&members, op).unwrap());
                assert!(
                    (got - want).abs() < 1e-3 * disc(100.),
                    "{op:?} {x} {tilt}: {got}, not {want}"
                );
            }
        }
        // A line along the highest point of a circle.
        let members = [
            circle(0, 0., 100.),
            straight(1, &[rect(-150., 100., 300., 50.)]),
        ];
        let got = whole(&combine(&members, Fragment).unwrap());
        assert!((got - disc(100.) - 15_000.).abs() < 40., "{got}");
    }
    #[test]
    fn the_same_curve_in_other_parts_is_the_same_boundary() {
        let arch: [P; 4] = [[0., 0.], [30., 100.], [70., 80.], [100., 0.]];
        // The handles of the part from `s` to `t`.
        let cut = |s: f64, t: f64| -> Vec<P> {
            let at = |t: f64| on_curve(&arch, t);
            let slope = |t: f64| {
                let steps: Vec<P> = arch
                    .windows(2)
                    .map(|w| [0, 1].map(|k| (w[1][k] - w[0][k]) * 3.))
                    .collect();
                on_curve(&steps, t)
            };
            let along = |p: [f64; 2], d: [f64; 2], by: f64| [0, 1].map(|k| p[k] + d[k] * by / 3.);
            let points = [
                at(s),
                along(at(s), slope(s), t - s),
                along(at(t), slope(t), s - t),
                at(t),
            ];
            points.map(|p| p.map(|x| x as f32)).to_vec()
        };
        let floor = || side(&[[100., 0.], [0., 0.]]);
        let one = Member {
            operand: 0,
            rings: vec![vec![side(&arch), floor()]],
        };
        let area = whole(&combine(&[one], Union).unwrap());
        for places in [&[0., 0.3, 1.][..], &[0., 0.21, 0.5, 0.83, 1.]] {
            let member = |operand: usize| {
                let mut ring: Vec<Side> =
                    places.windows(2).map(|w| side(&cut(w[0], w[1]))).collect();
                ring.push(floor());
                Member {
                    operand,
                    rings: vec![ring],
                }
            };
            let members = || {
                [
                    Member {
                        operand: 0,
                        rings: vec![vec![side(&arch), floor()]],
                    },
                    member(1),
                ]
            };
            for op in [Xor, Subtract] {
                assert!(combine(&members(), op).unwrap().is_empty(), "{op:?}");
            }
            for op in [Union, Intersect, Fragment] {
                let same = combine(&members(), op).unwrap();
                assert_eq!(same.len(), 1, "{op:?}");
                assert!((whole(&same) - area).abs() < 0.05, "{op:?}");
            }
        }
    }
    #[test]
    fn a_curve_that_crosses_itself_is_cut_there() {
        let ribbon = |operand| Member {
            operand,
            rings: vec![vec![
                side(&[[0., 0.], [300., 200.], [-200., 200.], [100., 0.]]),
                side(&[[100., 0.], [0., 0.]]),
            ]],
        };
        let pieces = combine(
            &[ribbon(0), straight(1, &[rect(-500., -500., 1., 1.)])],
            Union,
        );
        // Both the loop and what is below the crossing are inside.
        let area = whole(&pieces.unwrap());
        assert!((area - 9_589.45).abs() < 1., "{area}");
        let both = combine(&[ribbon(0), ribbon(1)], Intersect).unwrap();
        assert!((whole(&both) - 9_588.45).abs() < 1., "{}", whole(&both));
    }
    #[test]
    fn a_curve_cut_and_joined_again_is_the_same_curve() {
        let whole = circle(0, 0., 100.);
        let cover = straight(1, &[rect(-200., -200., 400., 400.)]);
        let same = combine(&[whole, cover], Intersect).unwrap();
        assert_eq!(same.len(), 1);
        assert_eq!(same[0][0].sides.len(), 4);
        for (handles, _) in &same[0][0].sides {
            for p in handles {
                let far = p[0].abs().max(p[1].abs());
                assert!((far - 100.).abs() < 1e-3, "{p:?}");
            }
        }
    }
    #[test]
    fn crossing_diagonals_and_three_operands() {
        let triangle = vec![[0., 0.], [10., 0.], [5., 10.]];
        let clipped = run(Intersect, vec![triangle, rect(0., 5., 10., 10.)]);
        assert_eq!(coverage(&clipped), 12.5);
        let layers = vec![
            rect(0., 0., 10., 5.),
            rect(2., 0., 10., 5.),
            rect(4., 0., 10., 5.),
        ];
        for (op, expected) in [
            (Union, 70.),
            (Intersect, 30.),
            (Xor, 50.),
            (Subtract, 10.),
            (Fragment, 70.),
        ] {
            let pieces = run(op, layers.clone());
            assert_eq!(coverage(&pieces), expected);
            if op == Fragment {
                assert_eq!(pieces.len(), 5);
            }
        }
    }
}
