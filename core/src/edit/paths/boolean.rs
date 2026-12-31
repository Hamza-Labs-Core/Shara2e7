// SPDX-License-Identifier: MPL-2.0
//! Split boundaries into a planar graph, then trace the edges separating
//! different result regions. All operands participate in one arrangement.
use super::{MAX_PATH_POINTS, Merge, P};
use anyhow::{Context, Result, ensure};
use std::collections::{BTreeMap, BTreeSet};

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

struct Segment {
    edge: Edge,
    member: usize,
    sign: i32,
    /// The side it is a chord of, and where on it its two ends are.
    source: usize,
    places: (f64, f64),
}

impl Segment {
    /// Where on its side a point of the chord is.
    fn place(&self, v: V) -> f64 {
        let (a, b) = self.edge;
        let [d, e] = [sub(b, a), sub(v, a)].map(|v| v.map(|x| x as f64));
        let share = (d[0] * e[0] + d[1] * e[1]) / (d[0] * d[0] + d[1] * d[1]);
        let (s, t) = self.places;
        s + (t - s) * share.clamp(0., 1.)
    }
}

// Half-open ray crossings implement nonzero winding independently for
// each member. The bit mask also identifies every distinct fragment.
// Use twice the midpoint plus an infinitesimal step along the normal.
// Only exact ties need the step, so narrow faces need no epsilon tuning.
fn membership(edges: &[Segment], mid: V, normal: V) -> u128 {
    let above = |v: V| (2 * v[1], 0) > (mid[1], normal[1]);
    let mut winding = [0i32; 128];
    let mut mask = 0u128;
    for e in edges {
        let (a, b) = e.edge;
        if above(a) == above(b) {
            continue;
        }
        let direction = sub(b, a);
        let dy = direction[1];
        let side = cross(direction, sub(mid, [2 * a[0], 2 * a[1]]));
        let left = side > 0 || (side == 0 && cross(direction, normal) > 0);
        if left == (dy > 0) {
            winding[e.member] += if dy > 0 { e.sign } else { -e.sign };
            let bit = 1u128 << e.member;
            if winding[e.member] == 0 {
                mask &= !bit
            } else {
                mask |= bit
            }
        }
    }
    mask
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

/// How far a chord may be from its curve while the crossings are looked for.
const TOLERANCE: f64 = 0.02;
const MAX_STEPS: usize = 64;

impl Side {
    /// Into how many chords the curve goes.
    fn steps(&self, tolerance: f64) -> usize {
        let bend = |a: P, b: P, c: P| {
            let [x, y] = [0, 1].map(|i| f64::from(a[i]) - 2. * f64::from(b[i]) + f64::from(c[i]));
            x.hypot(y)
        };
        // The second derivative of a curve is largest at one of its ends.
        let most = match self.handles[..] {
            [] => return 1,
            [u] => 2. * bend(self.from, u, self.to),
            [u, v, ..] => 6. * bend(self.from, u, v).max(bend(u, v, self.to)),
        };
        ((most / (8. * tolerance)).sqrt().ceil() as usize).clamp(2, MAX_STEPS)
    }

    /// The polar form of the curve, with one place on it for each degree. With the same
    /// place each time it is the point there; with two different places it is a handle
    /// of the part between them.
    fn polar(&self, places: impl Iterator<Item = f64>) -> [f64; 2] {
        let mut points: Vec<[f64; 2]> = std::iter::once(&self.from)
            .chain(&self.handles)
            .chain([&self.to])
            .map(|p| p.map(f64::from))
            .collect();
        for t in places.take(self.degree()) {
            for i in 1..points.len() {
                let (a, b) = (points[i - 1], points[i]);
                points[i - 1] = [0, 1].map(|k| a[k] + (b[k] - a[k]) * t);
            }
            points.pop();
        }
        points[0]
    }

    fn degree(&self) -> usize {
        self.handles.len() + 1
    }

    /// The part from `s` to `t`, which can be the smaller one. Its ends go to `a` and `b`
    /// on the grid, and its handles go along.
    fn part(&self, (s, t): (f64, f64), a: V, b: V) -> (Vec<P>, P) {
        let degree = self.degree();
        let at = |j: usize| self.polar((0..degree).map(|i| if i < degree - j { s } else { t }));
        let [a, b] = [a, b].map(|v| v.map(|x| x as f64 / SCALE));
        let (start, end) = (at(0), at(degree));
        let handles = (1..degree)
            .map(|j| {
                let p = at(j);
                let along = j as f64 / degree as f64;
                [0, 1].map(|k| {
                    let shift = (a[k] - start[k]) * (1. - along) + (b[k] - end[k]) * along;
                    (p[k] + shift) as f32
                })
            })
            .collect();
        (handles, b.map(|x| x as f32))
    }
}

/// The operands of the members in `mask`.
fn owners(members: &[Member], mask: u128) -> u128 {
    members
        .iter()
        .enumerate()
        .filter(|(i, _)| (mask >> i) & 1 == 1)
        .fold(0, |all, (_, member)| all | (1 << member.operand))
}

/// The regions of the result, each a shell with its holes. The crossings come from
/// chords, but the sides between them are parts of the original curves.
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
    let mut tolerance = TOLERANCE;
    let chords = |tolerance: f64| -> usize { sides.iter().map(|s| s.1.steps(tolerance)).sum() };
    // Many curves together get fewer chords each, down to two.
    while chords(tolerance) > MAX_PATH_POINTS * 3 / 4 && tolerance < 1e4 {
        tolerance *= 2.;
    }

    let mut segments = vec![];
    for (source, (member, side)) in sides.iter().enumerate() {
        let steps = side.steps(tolerance);
        let (mut p, mut s) = (vertex(side.from), 0.);
        for i in 1..=steps {
            let t = i as f64 / steps as f64;
            let q = if i == steps {
                vertex(side.to)
            } else {
                snap(side.polar(std::iter::repeat(t)))
            };
            if p == q {
                continue;
            }
            segments.push(Segment {
                edge: (p.min(q), p.max(q)),
                member: *member,
                sign: if p < q { 1 } else { -1 },
                source,
                places: if p < q { (s, t) } else { (t, s) },
            });
            ensure!(segments.len() <= MAX_PATH_POINTS, "too many input edges");
            (p, s) = (q, t);
        }
    }
    let mut cuts: Vec<_> = segments
        .iter()
        .map(|s| BTreeSet::from([s.edge.0, s.edge.1]))
        .collect();
    let mut count = segments.len();
    for (i, a) in segments.iter().enumerate() {
        for (j, b) in segments.iter().enumerate().take(i) {
            split(a.edge, b.edge, |p| {
                count += usize::from(cuts[i].insert(p)) + usize::from(cuts[j].insert(p));
            });
            ensure!(count <= MAX_PATH_POINTS * 2, "too many intersections");
        }
    }
    let mut edges = Vec::with_capacity(count);
    // What each edge is a part of. Where sides lie on each other any of them does.
    let mut unique: BTreeMap<Edge, Origin> = BTreeMap::new();
    for (s, points) in segments.iter().zip(cuts) {
        for (&a, &b) in points.iter().zip(points.iter().skip(1)) {
            edges.push(Segment {
                edge: (a, b),
                places: (s.place(a), s.place(b)),
                ..*s
            });
            unique
                .entry((a, b))
                .or_insert((s.source, s.place(a), s.place(b)));
        }
    }
    // Probe either side of each unique edge. Shared edges disappear if
    // both sides have the same label, regardless of input direction.
    let mut borders: BTreeMap<u128, BTreeSet<Edge>> = BTreeMap::new();
    for &(a, b) in unique.keys() {
        let [dx, dy] = sub(b, a);
        let mid = [a[0] + b[0], a[1] + b[1]];
        let side = |normal| {
            let inside = owners(members, membership(&edges, mid, normal));
            label(inside, all, op)
        };
        let (left, right) = (side([-dy, dx]), side([dy, -dx]));
        if left != right {
            if left != 0 {
                borders.entry(left).or_default().insert((a, b));
            }
            if right != 0 {
                borders.entry(right).or_default().insert((b, a));
            }
        }
    }
    ensure!(
        borders.values().map(BTreeSet::len).sum::<usize>() <= MAX_PATH_POINTS,
        "too many result edges"
    );
    let mut result = vec![];
    for border in borders.into_values() {
        trace(border, &mut result)?
    }
    ensure!(result.len() <= 1024, "too many fragments");
    Ok(result
        .iter()
        .map(|region| {
            region
                .iter()
                .map(|ring| rebuild(ring, &unique, &sides))
                .collect()
        })
        .collect())
}

/// Which side an edge is a part of, and where on it the smaller and the larger end are.
type Origin = (usize, f64, f64);

/// Put the chords of one side together again, as a part of the side.
fn rebuild(ring: &[V], unique: &BTreeMap<Edge, Origin>, sides: &[(usize, &Side)]) -> Ring {
    let n = ring.len();
    let vertex_at = |i: usize| ring[i % n];
    let chords: Vec<Origin> = (0..n)
        .map(|i| {
            let (a, b) = (vertex_at(i), vertex_at(i + 1));
            let (source, s, t) = unique[&(a.min(b), a.max(b))];
            if a < b {
                (source, s, t)
            } else {
                (source, t, s)
            }
        })
        .collect();
    let goes_on = |i: usize| {
        let (before, after) = (chords[(i + n - 1) % n], chords[i % n]);
        before.0 == after.0
            && (before.2 - after.1).abs() < 1e-6
            && (before.2 - before.1) * (after.2 - after.1) > 0.
    };
    let first = (0..n).find(|i| !goes_on(*i)).unwrap_or(0);
    let mut out = Ring {
        start: point(vertex_at(first)),
        sides: vec![],
    };
    let mut i = 0;
    while i < n {
        let mut end = i + 1;
        while end < n && goes_on(first + end) {
            end += 1;
        }
        let (source, s, _) = chords[(first + i) % n];
        let t = chords[(first + end - 1) % n].2;
        let (a, b) = (vertex_at(first + i), vertex_at(first + end));
        out.sides.push(sides[source].1.part((s, t), a, b));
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
fn contains(ring: &[V], p: V) -> bool {
    let mut inside = false;
    for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        if (a[1] > p[1]) != (b[1] > p[1]) && (cross(sub(b, a), sub(p, a)) > 0) == (b[1] > a[1]) {
            inside = !inside;
        }
    }
    inside
}
fn trace(mut edges: BTreeSet<Edge>, result: &mut Vec<Vec<Vec<V>>>) -> Result<()> {
    let mut shells = vec![];
    let mut holes = vec![];
    while let Some((start, mut at)) = edges.pop_first() {
        let mut ring = vec![start];
        let mut prev = start;
        while at != start {
            ring.push(at);
            // With filled space on the left, turn clockwise from the
            // incoming twin. This separates faces touching at one vertex.
            let back = sub(prev, at);
            let angle = |v: V| (v[1] as f64).atan2(v[0] as f64);
            let turn = |v: V| (angle(back) - angle(sub(v, at))).rem_euclid(std::f64::consts::TAU);
            let &edge = edges
                .range((at, [i64::MIN; 2])..=(at, [i64::MAX; 2]))
                .min_by(|a, b| turn(a.1).total_cmp(&turn(b.1)))
                .context("open result boundary")?;
            edges.remove(&edge);
            (prev, at) = edge;
        }
        let size = area(&ring);
        if size > 0 {
            shells.push((size, ring))
        } else if size < 0 {
            holes.push(ring)
        }
    }
    shells.sort_by_key(|s| s.0);
    let base = result.len();
    for (_, ring) in &shells {
        result.push(vec![ring.clone()])
    }
    for hole in holes {
        let owner = shells
            .iter()
            .position(|(_, ring)| contains(ring, hole[0]))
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
    /// The area inside of a boundary of curves, by Green's theorem on many points.
    fn extent(ring: &Ring) -> f64 {
        let mut from = ring.start;
        let mut sum = 0.;
        for (handles, to) in &ring.sides {
            let side = Side {
                from,
                handles: handles.clone(),
                to: *to,
            };
            let mut p = from.map(f64::from);
            for i in 1..=2000 {
                let q = side.polar(std::iter::repeat(f64::from(i) / 2000.));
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
