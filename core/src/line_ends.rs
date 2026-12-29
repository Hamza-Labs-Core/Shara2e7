// SPDX-License-Identifier: MPL-2.0
//! The dashes and the ends of lines, as PowerPoint draws them. Rosoom draws
//! the dashes. Its own arrowheads have one size where a file has a width and a
//! length, so the ends are shapes of their own here, and what they cover is
//! taken off the line.
use crate::{
    Arrow, Budget, Color, Element, Fill, FillRule, Item, LineCap, N, Path, PathBuilder,
    PresetPathFill, Shape, Stroke, Transform, max_scale, number,
    usvg::tiny_skia_path::{PathSegment, Stroke as Pen, StrokeDash},
};

type Point = (f32, f32);

/// Rosoom draws no more dashes and gaps in one pattern than twice this.
const MOST_PAIRS: usize = 32;
/// And none that are shorter, in pixels.
const SHORTEST: f32 = 0.5;
/// A line with more dashes is drawn whole.
const MOST_DASHES: f32 = 4096.;
/// How many times the slide the boxes around lines that are seen through can
/// fill. Of the lines after that, the ends are drawn on their own. Rosoom
/// counts 15 for each pixel in such a box, so this is less than half of the
/// 800 million that it has, also in its largest picture of 8 million pixels.
pub(crate) const GLASS: f32 = 3.;
/// What an end takes of the points of a slide.
const END_POINTS: usize = 8;
/// Dashes of a line thinner than one point are those of one point, and its
/// ends those of a line of two.
const DASH_BASE: f32 = 12700. / 9525.;
const END_BASE: f32 = 25400. / 9525.;
/// Where the back of a stealth arrow is, of its length.
const NOTCH: f32 = 0.6;

/// What the dashes of a slide can cost to draw, of the 800 million that
/// Rosoom has for all of it. Lines after that are drawn whole. A pixel of a
/// small slide is several rows of its picture, so it has less.
pub(crate) fn dash_work(edge: f32) -> f32 {
    1e8 * (edge / 1280.).min(1.)
}

/// How a line is drawn and what is at its start and its end.
#[derive(Clone)]
pub(crate) struct Line {
    pub stroke: Stroke,
    pub compound: u8,
    pub ends: [Option<End>; 2],
}

impl From<Stroke> for Line {
    fn from(stroke: Stroke) -> Self {
        Self {
            stroke,
            ends: [None; 2],
            compound: 0,
        }
    }
}

/// Dashes and the gaps after them, in widths of the line. None is a whole
/// line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Dashes {
    pairs: Vec<Point>,
    custom: bool,
}

impl Dashes {
    pub fn read(line: N) -> Option<Self> {
        line.children().find_map(|n| match n.tag() {
            "prstDash" => Some(Self {
                pairs: preset(n.a("val")).to_vec(),
                custom: false,
            }),
            "custDash" => Some(Self::custom(n)),
            _ => None,
        })
    }

    fn custom(list: N) -> Self {
        let share = |s: &str| {
            let share = match s.trim().strip_suffix('%') {
                Some(percent) => number(percent, 0.) / 100.,
                None => number(s, 0.) / 100_000.,
            };
            share.clamp(0., 1000.)
        };
        let mut pairs: Vec<Point> = vec![];
        let stops = list.children().filter(|n| n.tag() == "ds");
        for stop in stops.take(MOST_PAIRS) {
            let (dash, gap) = (share(stop.a("d")), share(stop.a("sp")));
            match pairs.last_mut() {
                // Without a gap, the next dash goes on where this one ends.
                Some(last) if last.1 <= 0. => *last = (last.0 + dash, gap),
                _ => pairs.push((dash, gap)),
            }
        }
        if let Some((dash, _)) = pairs.pop_if(|last| last.1 <= 0.)
            && let Some(first) = pairs.first_mut()
        {
            first.0 += dash;
        }
        Self {
            pairs,
            custom: true,
        }
    }

    /// The same in pixels. A cap is a part of its dash, not of the gap. Only
    /// the square ones of custom dashes go on into the gap.
    pub fn lengths(&self, width: f32, cap: LineCap) -> Vec<f32> {
        let base = width.max(DASH_BASE);
        let caps = match cap {
            LineCap::Butt => 0.,
            LineCap::Square if self.custom => 0.,
            _ => width,
        };
        let pairs = self.pairs.iter().flat_map(|(dash, gap)| {
            let (dash, gap) = (dash * base, gap * base);
            let inner = (dash - caps).max(SHORTEST);
            [inner, (dash + gap - inner).max(SHORTEST)]
        });
        pairs.collect()
    }
}

fn preset(name: &str) -> &'static [Point] {
    match name {
        "dot" => &[(1., 3.)],
        "dash" => &[(4., 3.)],
        "lgDash" => &[(8., 3.)],
        "dashDot" => &[(4., 3.), (1., 3.)],
        "lgDashDot" => &[(8., 3.), (1., 3.)],
        "lgDashDotDot" => &[(8., 3.), (1., 3.), (1., 3.)],
        "sysDash" => &[(3., 1.)],
        "sysDot" => &[(1., 1.)],
        "sysDashDot" => &[(3., 1.), (1., 1.)],
        "sysDashDotDot" => &[(3., 1.), (1., 1.), (1., 1.)],
        _ => &[],
    }
}

/// What is at an end of a line, with its size in widths of the line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct End {
    kind: Option<Arrow>,
    width: f32,
    length: f32,
}

impl End {
    /// `headEnd` is where a line starts and `tailEnd` where it goes to.
    pub fn read(line: N, tag: &str) -> Option<Self> {
        let n = line.child(tag);
        if !n.is_element() {
            return None;
        }
        let kind = match n.a("type") {
            "triangle" => Some(Arrow::Triangle),
            "stealth" => Some(Arrow::Stealth),
            "diamond" => Some(Arrow::Diamond),
            "oval" => Some(Arrow::Oval),
            "arrow" => Some(Arrow::Open),
            _ => None,
        };
        let more = if kind == Some(Arrow::Open) { 0.5 } else { 0. };
        let [width, length] = ["w", "len"].map(|key| {
            more + match n.a(key) {
                "sm" => 2.,
                "lg" => 5.,
                _ => 3.,
            }
        });
        Some(Self {
            kind,
            width,
            length,
        })
    }

    pub fn is_seen(&self) -> bool {
        self.kind.is_some()
    }

    /// Its length and width in pixels.
    fn size(&self, line: f32) -> (f32, f32) {
        let base = line.max(END_BASE);
        (self.length * base, self.width * base)
    }

    /// The end at the start of `way`.
    fn shape(&self, way: &[Piece], line: f32) -> Option<Path> {
        let kind = self.kind?;
        let (length, width) = self.size(line);
        let tip = way.first()?.at[0];
        let (long, half) = (length / 2., width / 2.);
        // Diamonds and ovals are around the end, arrows go up to it. Before a
        // corner, only the last piece says where it points.
        let around = matches!(kind, Arrow::Diamond | Arrow::Oval);
        let back = if around { long } else { length };
        let from = place(way, back.min(corner(way)));
        let far = distance(from, tip);
        if !(far.is_finite() && far > 0.) {
            return None;
        }
        let (cos, sin) = ((tip.0 - from.0) / far, (tip.1 - from.1) / far);
        let at = |back: f32, side: f32| {
            (
                tip.0 - back * cos - side * sin,
                tip.1 - back * sin + side * cos,
            )
        };
        let corners = match kind {
            Arrow::Oval => return oval(at, long, half),
            Arrow::Diamond => vec![(-long, 0.), (0., half), (long, 0.), (0., -half)],
            Arrow::Stealth => vec![
                (0., 0.),
                (length, half),
                (length * NOTCH, 0.),
                (length, -half),
            ],
            Arrow::Open => {
                // Two strokes as thick as the line, within the same box.
                let side = length.hypot(half);
                let (sin, cos) = (half / side, length / side);
                let (x, y) = (length + line * sin, half - line * cos);
                vec![
                    (0., 0.),
                    (length, half),
                    (x, y),
                    (line / sin, 0.),
                    (x, -y),
                    (length, -half),
                ]
            }
            _ => vec![(0., 0.), (length, half), (length, -half)],
        };
        let mut path = PathBuilder::new();
        for (i, (back, side)) in corners.into_iter().enumerate() {
            let (x, y) = at(back, side);
            if i == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        path.close();
        path.finish()
    }

    /// How much of the line it takes the place of. The line ends where the
    /// arrow is as wide as it, so that it does not stick out at the tip.
    fn covers(&self, stroke: &Stroke) -> f32 {
        if matches!(self.kind, Some(Arrow::Diamond | Arrow::Oval)) {
            return 0.;
        }
        let line = stroke.width;
        let (length, width) = self.size(line);
        let cap = if stroke.cap == LineCap::Butt {
            0.
        } else {
            line / 2.
        };
        1.1 * length * line / width + cap
    }
}

fn oval(at: impl Fn(f32, f32) -> Point, long: f32, wide: f32) -> Option<Path> {
    const ROUND: f32 = 0.552_284_8;
    let mut path = PathBuilder::new();
    let (x, y) = at(long, 0.);
    path.move_to(x, y);
    let (mut back, mut side) = (1f32, 0f32);
    for _ in 0..4 {
        let (next_back, next_side) = (-side, back);
        let a = at(
            long * (back + ROUND * next_back),
            wide * (side + ROUND * next_side),
        );
        let b = at(
            long * (next_back + ROUND * back),
            wide * (next_side + ROUND * side),
        );
        let to = at(long * next_back, wide * next_side);
        path.cubic_to(a.0, a.1, b.0, b.1, to.0, to.1);
        (back, side) = (next_back, next_side);
    }
    path.close();
    path.finish()
}

/// A straight line or a curve between its first point and the one at
/// `degree`.
#[derive(Clone, Copy)]
struct Piece {
    at: [Point; 4],
    degree: usize,
}

impl Piece {
    /// How many straight lines stand for a curve when it is measured.
    const STEPS: usize = 32;

    fn new(points: &[Point]) -> Self {
        let mut at = [Point::default(); 4];
        at[..points.len()].copy_from_slice(points);
        Self {
            at,
            degree: points.len() - 1,
        }
    }

    /// The parts before and after a place on it, which goes from 0 to 1.
    fn split(self, place: f32) -> (Self, Self) {
        let mix = |a: f32, b: f32| a + (b - a) * place;
        let (mut row, mut before, mut after) = (self.at, self, self);
        let starts = before.at.iter_mut().take(self.degree + 1);
        for (i, start) in starts.enumerate().skip(1) {
            row = std::array::from_fn(|j| {
                let (a, b) = (row[j], row[(j + 1).min(3)]);
                (mix(a.0, b.0), mix(a.1, b.1))
            });
            *start = row[0];
            let last = self.degree - i;
            after.at[last] = row[last];
        }
        (before, after)
    }

    /// The place this far along it, or how much further it is.
    fn reach(self, length: f32) -> Result<f32, f32> {
        let steps = if self.degree == 1 { 1 } else { Self::STEPS };
        let (mut left, mut from) = (length, self.at[0]);
        for i in 1..=steps {
            let to = self.split(i as f32 / steps as f32).0.at[self.degree];
            let step = distance(from, to);
            if step > 0. && step >= left {
                return Ok(((i - 1) as f32 + left / step) / steps as f32);
            }
            left -= step;
            from = to;
        }
        Err(left)
    }
}

fn distance(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The point this far along the way, or its last one.
fn place(way: &[Piece], length: f32) -> Point {
    let mut left = length;
    let mut last = Point::default();
    for piece in way {
        match piece.reach(left) {
            Ok(place) => return piece.split(place).0.at[piece.degree],
            Err(more) => left = more,
        }
        last = piece.at[piece.degree];
    }
    last
}

/// How far the way goes before it turns sharply, where one straight piece
/// meets another.
fn corner(way: &[Piece]) -> f32 {
    let direction = |piece: &Piece| {
        let (a, b) = (piece.at[0], piece.at[1]);
        let length = distance(a, b);
        ((b.0 - a.0) / length, (b.1 - a.1) / length, length)
    };
    let mut first = None;
    let mut length = 0.;
    for piece in way {
        if piece.degree > 1 {
            break;
        }
        let (x, y, far) = direction(piece);
        let (first_x, first_y) = *first.get_or_insert((x, y));
        if x * first_x + y * first_y < 0.5 {
            return length;
        }
        length += far;
    }
    f32::INFINITY
}

/// The way without this much of its start.
fn without(way: &[Piece], length: f32) -> Vec<Piece> {
    let mut left = length;
    for (i, piece) in way.iter().enumerate() {
        match piece.reach(left) {
            Ok(place) => {
                let mut rest = vec![piece.split(place).1];
                rest.extend_from_slice(&way[i + 1..]);
                return rest;
            }
            Err(more) => left = more,
        }
    }
    vec![]
}

fn turn(way: &mut [Piece]) {
    way.reverse();
    for piece in way {
        piece.at[..=piece.degree].reverse();
    }
}

#[derive(Default)]
struct Part {
    way: Vec<Piece>,
    closed: bool,
}

fn parts(path: &Path) -> Vec<Part> {
    let mut parts: Vec<Part> = vec![];
    let mut from = Point::default();
    for segment in path.segments() {
        let p = |p: rosoom_core::usvg::tiny_skia_path::Point| (p.x, p.y);
        let piece = match segment {
            PathSegment::MoveTo(to) => {
                parts.push(Part::default());
                from = p(to);
                continue;
            }
            PathSegment::Close => {
                if let Some(part) = parts.last_mut() {
                    part.closed = true;
                }
                continue;
            }
            PathSegment::LineTo(to) => Piece::new(&[from, p(to)]),
            PathSegment::QuadTo(a, to) => Piece::new(&[from, p(a), p(to)]),
            PathSegment::CubicTo(a, b, to) => Piece::new(&[from, p(a), p(b), p(to)]),
        };
        from = piece.at[piece.degree];
        // One without a length has no direction.
        if piece.at[1..=piece.degree].iter().any(|p| *p != piece.at[0])
            && let Some(part) = parts.last_mut()
        {
            part.way.push(piece);
        }
    }
    parts
}

/// The line without what its ends cover, and the ends. `None` when it has
/// none, because a shape that is closed has no ends.
fn cut(path: &Path, line: &Line, budget: &mut Budget) -> Option<(Option<Path>, Vec<Path>)> {
    if line.ends.iter().all(Option::is_none) {
        return None;
    }
    let mut parts = parts(path);
    let mut heads = vec![];
    for part in parts.iter_mut().filter(|part| !part.closed) {
        let mut whole = part.way.clone();
        // Once from its start and once from its end.
        for end in line.ends {
            if let Some(end) = end
                && budget.points >= END_POINTS
                && let Some(head) = end.shape(&whole, line.stroke.width)
            {
                budget.points -= END_POINTS;
                heads.push(head);
                // Around a corner, it would leave a gap instead.
                let covers = end.covers(&line.stroke).min(corner(&whole));
                if covers > 0. {
                    part.way = without(&part.way, covers);
                }
            }
            turn(&mut whole);
            turn(&mut part.way);
        }
    }
    if heads.is_empty() {
        return None;
    }
    let mut rest = PathBuilder::new();
    put(&mut rest, &parts);
    Some((rest.finish(), heads))
}

fn put(path: &mut PathBuilder, parts: &[Part]) {
    for part in parts {
        let Some(first) = part.way.first() else {
            continue;
        };
        path.move_to(first.at[0].0, first.at[0].1);
        for Piece { at, degree } in &part.way {
            let [_, a, b, c] = *at;
            match degree {
                1 => path.line_to(a.0, a.1),
                2 => path.quad_to(a.0, a.1, b.0, b.1),
                _ => path.cubic_to(a.0, a.1, b.0, b.1, c.0, c.1),
            }
        }
        if part.closed {
            path.close();
        }
    }
}

/// A line with too many dashes, or on a slide with too many, becomes whole.
fn limit(stroke: &mut Stroke, path: &Path, budget: &mut Budget) {
    if stroke.dash.is_empty() {
        return;
    }
    let points = path.points().windows(2);
    let length: f32 = points.map(|p| p[0].distance(p[1])).sum();
    let pairs = (stroke.dash.len() / 2) as f32;
    let count = (length / stroke.dash.iter().sum::<f32>() + 1.) * pairs;
    // Rosoom counts the edges in each row of pixels, and they are the most
    // when the dashes are beside each other.
    let bounds = path.bounds();
    let thick = stroke.width + 2.;
    let rows = bounds.width().min(bounds.height()) + thick;
    let edges = 2. * count * thick / rows;
    let scale = max_scale(budget.placed);
    let work = 1000. * count + scale * rows * (60. * edges + 0.17 * edges * edges);
    if count <= MOST_DASHES && work <= budget.dashes {
        budget.dashes -= work;
    } else {
        stroke.dash.clear();
    }
}

/// Whether a shape is the end of the line before it, which has its colour.
/// Like text it is no layer of a preset shape, and text is filled by winding.
/// So is a line that is seen through, which is one shape with its ends.
pub fn is_line_end(shape: &Shape) -> bool {
    shape.role == PresetPathFill::None
        && shape.rule == FillRule::EvenOdd
        && shape.stroke.is_none()
        && shape.fill.is_some()
}

/// Twice the area that a path goes around, below zero in the other direction.
fn area(path: &Path) -> f32 {
    let around = |part: &Part| {
        let points = part.way.iter().map(|piece| &piece.at[..=piece.degree]);
        let sides = points.flat_map(|points| points.windows(2));
        let middle = part.way.first().map_or((0., 0.), |piece| piece.at[0]);
        sides
            .map(|p| {
                (p[0].0 - middle.0) * (p[1].1 - middle.1)
                    - (p[1].0 - middle.0) * (p[0].1 - middle.1)
            })
            .sum::<f32>()
    };
    parts(path).iter().map(around).sum()
}

/// The line and its ends as one shape. All of it goes around in the same
/// direction, or it would have holes where two parts meet.
fn together(rest: Option<&Path>, stroke: &Stroke, heads: &[Path]) -> Option<Path> {
    // Curves are this many times as smooth as the slide needs them.
    const SMOOTH: f32 = 4.;
    let mut whole = PathBuilder::new();
    let mut add = |path: &Path| {
        let mut parts = parts(path);
        if area(path) < 0. {
            for part in &mut parts {
                turn(&mut part.way);
            }
        }
        put(&mut whole, &parts);
    };
    if let Some(rest) = rest {
        let dashed = StrokeDash::new(stroke.dash.clone(), stroke.dash_offset)
            .and_then(|dash| rest.dash(&dash, SMOOTH));
        let pen = Pen {
            width: stroke.width,
            miter_limit: stroke.miter,
            line_cap: stroke.cap,
            line_join: stroke.join,
            dash: None,
        };
        // Each part alone, because closed ones have a direction of their own.
        for part in parts(dashed.as_ref().unwrap_or(rest)) {
            let mut path = PathBuilder::new();
            put(&mut path, &[part]);
            if let Some(path) = path.finish() {
                add(&path.stroke(&pen, SMOOTH)?);
            }
        }
    }
    // Inside of a tight turn, a thick line goes around the other way, at most
    // once for each piece. With one more than that, a head has no hole there.
    let pieces = rest.map_or(0, |rest| rest.len());
    for _ in 0..=pieces.clamp(1, 7) {
        heads.iter().for_each(&mut add);
    }
    whole.finish()
}

fn filled(path: Path, color: Color, rule: FillRule) -> Item {
    Item::Shape(Shape {
        role: PresetPathFill::None,
        rule,
        path,
        fill: Some(Fill::Solid(color)),
        stroke: None,
    })
}

/// How many pixels of the slide the box around these has.
fn room<'a>(paths: impl Iterator<Item = &'a Path>, placed: Transform) -> Option<f32> {
    let boxes = paths.map(|path| path.bounds());
    let all = boxes.reduce(|a, b| a.join(&b).unwrap_or(a))?;
    let all = all.transform(placed)?;
    Some((all.width() + 2.) * (all.height() + 2.))
}

/// Puts what is left of a line on the slide, and its ends.
fn push(
    items: &mut Vec<Item>,
    (rest, heads): (Option<Path>, Vec<Path>),
    stroke: Stroke,
    straight: bool,
    budget: &mut Budget,
) {
    let color = stroke.color;
    // Where two parts of a line that is seen through meet, it would be darker.
    // The renderer counts all of the box around a shape, so there is a limit
    // to this as well. The first look is before all the work.
    if color[3] < 255
        && room(rest.iter().chain(&heads), budget.placed).is_some_and(|room| room <= budget.glass)
        && let Some(whole) = together(rest.as_ref(), &stroke, &heads)
        && let Some(room) = room(std::iter::once(&whole), budget.placed)
        && room <= budget.glass
    {
        budget.glass -= room;
        // Keep a bounded sample of the original path. Control points can
        // lie far outside a curve, so evaluate the pieces themselves.
        let mut samples = Vec::with_capacity(17);
        if let Some(path) = &rest {
            let pieces: Vec<_> = parts(path).into_iter().flat_map(|part| part.way).collect();
            if !pieces.is_empty() {
                for i in 0..=16 {
                    let t = i as f32 * pieces.len() as f32 / 16.;
                    let index = (t as usize).min(pieces.len() - 1);
                    let piece = pieces[index];
                    samples.push(piece.split(t - index as f32).0.at[piece.degree]);
                }
            }
        }
        if samples.is_empty() {
            samples.extend(heads.iter().take(16).map(|head| {
                let b = head.bounds();
                (b.left() + b.width() / 2., b.top() + b.height() / 2.)
            }));
        }
        tracing::trace!(points = samples.len(), "recording translucent line");
        budget
            .line_samples
            .insert(crate::outline_key(&whole), samples);
        items.push(filled(whole, color, FillRule::Winding));
        return;
    }
    if let Some(path) = rest {
        items.push(if straight {
            Item::Connector {
                points: path.points().iter().map(|p| (p.x, p.y)).collect(),
                stroke,
            }
        } else {
            Item::Shape(Shape {
                role: PresetPathFill::None,
                rule: FillRule::Winding,
                path,
                fill: None,
                stroke: Some(stroke),
            })
        });
    }
    let ends = heads.into_iter();
    items.extend(ends.map(|path| filled(path, color, FillRule::EvenOdd)));
}

/// Shift a gutter toward one side of the path for asymmetric double lines.
/// Adjacent pieces share a normal at their join so corners stay connected.
fn offset(path: &Path, by: f32) -> Option<Path> {
    let mut parts = parts(path);
    for part in &mut parts {
        let normals: Vec<_> = part
            .way
            .iter()
            .map(|piece| {
                let (x, y) = piece.at[0];
                let (u, v) = piece.at[piece.degree];
                let scale = by / (u - x).hypot(v - y).max(0.0001);
                ((y - v) * scale, (u - x) * scale)
            })
            .collect();
        let join = |a: Point, b: Point| {
            let dot = (a.0 * b.0 + a.1 * b.1) / (by * by);
            let scale = 1. / (1. + dot).max(0.5);
            ((a.0 + b.0) * scale, (a.1 + b.1) * scale)
        };
        for (i, piece) in part.way.iter_mut().enumerate() {
            let normal = normals[i];
            let start = if i > 0 {
                join(normals[i - 1], normal)
            } else {
                normal
            };
            let end = if i + 1 < normals.len() {
                join(normal, normals[i + 1])
            } else {
                normal
            };
            for j in 0..=piece.degree {
                let t = j as f32 / piece.degree as f32;
                piece.at[j].0 += start.0 * (1. - t) + end.0 * t;
                piece.at[j].1 += start.1 * (1. - t) + end.1 * t;
            }
        }
    }
    let mut shifted = PathBuilder::new();
    put(&mut shifted, &parts);
    shifted.finish()
}

/// Cut transparent gutters out of a stroke. Dash once so the parallel
/// bands start and stop together, even at corners.
fn compound(path: &Path, line: &Line, budget: &mut Budget) -> Option<Item> {
    let widths: &[f32] = match line.compound {
        1 => &[1., 1. / 3.],
        2 | 3 => &[1., 0.25],
        4 => &[1., 0.6, 0.2],
        _ => return None,
    };
    if path.len() > 4096 || budget.points < 16 {
        return None;
    }
    let stroke = &line.stroke;
    let dashed =
        StrokeDash::new(stroke.dash.clone(), stroke.dash_offset).and_then(|d| path.dash(&d, 2.));
    let path = dashed.as_ref().unwrap_or(path);
    let mut bands = PathBuilder::new();
    for scale in widths {
        let pen = Pen {
            width: stroke.width * scale,
            miter_limit: stroke.miter,
            line_cap: stroke.cap,
            line_join: stroke.join,
            dash: None,
        };
        let shifted = match (line.compound, *scale < 1.) {
            (2, true) => offset(path, stroke.width / 8.),
            (3, true) => offset(path, -stroke.width / 8.),
            _ => None,
        };
        let band = shifted.as_ref().unwrap_or(path).stroke(&pen, 2.)?;
        if band.len() > budget.points {
            return None;
        }
        budget.points -= band.len();
        bands.push_path(&band);
    }
    Some(filled(bands.finish()?, stroke.color, FillRule::EvenOdd))
}

/// Puts a shape with this outline on the slide.
pub(crate) fn draw(items: &mut Vec<Item>, mut shape: Shape, mut line: Line, budget: &mut Budget) {
    limit(&mut line.stroke, &shape.path, budget);
    let Some(parts) = cut(&shape.path, &line, budget) else {
        if let Some(bands) = compound(&shape.path, &line, budget) {
            if shape.fill.is_some() {
                shape.stroke = None;
                items.push(Item::Shape(shape));
            }
            items.push(bands);
            return;
        }
        shape.stroke = Some(line.stroke);
        items.push(Item::Shape(shape));
        return;
    };
    // The inside goes up to the ends, and the line does not.
    if shape.fill.is_some() {
        shape.stroke = None;
        items.push(Item::Shape(shape));
    }
    if let Some(bands) = parts.0.as_ref().and_then(|p| compound(p, &line, budget)) {
        items.push(bands);
        push(items, (None, parts.1), line.stroke, false, budget);
    } else {
        push(items, parts, line.stroke, false, budget);
    }
}

/// Puts a straight line on the slide.
pub(crate) fn connect(
    items: &mut Vec<Item>,
    [from, to]: [Point; 2],
    mut line: Line,
    budget: &mut Budget,
) {
    let mut path = PathBuilder::new();
    path.move_to(from.0, from.1);
    path.line_to(to.0, to.1);
    if let Some(path) = path.finish() {
        limit(&mut line.stroke, &path, budget);
        if let Some(parts) = cut(&path, &line, budget) {
            if let Some(bands) = parts.0.as_ref().and_then(|p| compound(p, &line, budget)) {
                items.push(bands);
                return push(items, (None, parts.1), line.stroke, true, budget);
            }
            return push(items, parts, line.stroke, true, budget);
        }
        if let Some(bands) = compound(&path, &line, budget) {
            items.push(bands);
            return;
        }
    }
    items.push(Item::Connector {
        points: vec![from, to],
        stroke: line.stroke,
    });
}
