// SPDX-License-Identifier: MPL-2.0
//! The dashes and the ends of lines, as PowerPoint draws them. Rosoom draws
//! the dashes. Its own arrowheads have one size where a file has a width and a
//! length, so the ends are shapes of their own here, and what they cover is
//! taken off the line.
use crate::{
    Arrow, Budget, Color, Element, Fill, FillRule, Item, LineCap, N, Path, PathBuilder,
    PresetPathFill, Shape, Stroke, number, usvg::tiny_skia_path::PathSegment,
};

type Point = (f32, f32);

/// Rosoom draws no more dashes and gaps in one pattern than twice this.
const MOST_PAIRS: usize = 32;
/// And none that are shorter, in pixels.
const SHORTEST: f32 = 0.5;
/// A line with more dashes is drawn whole.
const MOST_DASHES: f32 = 4096.;
/// What the dashes of a slide can cost to draw, of the 800 million that
/// Rosoom has for all of it. Lines after that are drawn whole.
pub(crate) const DASH_WORK: f32 = 1e8;
/// What an end takes of the points of a slide.
const END_POINTS: usize = 8;
/// Dashes of a line thinner than one point are those of one point, and its
/// ends those of a line of two.
const DASH_BASE: f32 = 12700. / 9525.;
const END_BASE: f32 = 25400. / 9525.;
/// Where the back of a stealth arrow is, of its length.
const NOTCH: f32 = 0.6;

/// How a line is drawn and what is at its start and its end.
#[derive(Clone)]
pub(crate) struct Line {
    pub stroke: Stroke,
    pub ends: [Option<End>; 2],
}

impl From<Stroke> for Line {
    fn from(stroke: Stroke) -> Self {
        Self {
            stroke,
            ends: [None; 2],
        }
    }
}

/// Dashes and the gaps after them, in widths of the line. None is a whole
/// line.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Dashes(Vec<Point>);

impl Dashes {
    pub fn read(line: N) -> Option<Self> {
        line.children().find_map(|n| match n.tag() {
            "prstDash" => Some(Self(preset(n.a("val")).to_vec())),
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
        Self(pairs)
    }

    /// The same in pixels. A cap is a part of its dash, not of the gap.
    pub fn lengths(&self, width: f32, cap: LineCap) -> Vec<f32> {
        let base = width.max(DASH_BASE);
        let caps = if cap == LineCap::Butt { 0. } else { width };
        let pairs = self.0.iter().flat_map(|(dash, gap)| {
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

    /// How far behind the tip it is as narrow as the line again, or for an
    /// arrow, where the line leaves it.
    fn joint(&self, line: f32) -> f32 {
        let (length, width) = self.size(line);
        let share = line / width;
        match self.kind {
            Some(Arrow::Diamond) => length / 2. * (1. - share),
            Some(Arrow::Oval) => length / 2. * (1. - share * share).sqrt(),
            Some(Arrow::Stealth) => length * (NOTCH + (1. - NOTCH) * share),
            Some(Arrow::Open) => {
                let (sin, cos) = self.slope();
                if line / 2. < width / 2. - line * cos {
                    line * (1. + cos / 2.) / sin
                } else {
                    length + (width - line) / 2. * sin / cos
                }
            }
            _ => length,
        }
    }

    /// The sine and cosine of half the angle at its tip.
    fn slope(&self) -> (f32, f32) {
        let side = self.length.hypot(self.width / 2.);
        (self.width / 2. / side, self.length / side)
    }

    /// The end at the start of `way`. One that is seen through closes up with
    /// the line, because what is drawn twice would be darker there.
    fn shape(&self, way: &[Piece], stroke: &Stroke) -> Option<Path> {
        let kind = self.kind?;
        let line = stroke.width;
        let (length, width) = self.size(line);
        let first = way.first()?;
        let tip = first.at[0];
        // Diamonds and ovals are around the end, arrows go up to it.
        let around = matches!(kind, Arrow::Diamond | Arrow::Oval);
        let from = if first.degree == 1 {
            first.at[1]
        } else {
            place(way, if around { length / 2. } else { length })
        };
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
        let (long, half) = (length / 2., width / 2.);
        let joined = stroke.color[3] < 255;
        let joint = self.joint(line);
        // One side from the front to the back. The other is its mirror image.
        let mut side: Vec<Point> = match kind {
            Arrow::Oval if !joined => return oval(at, long, half),
            Arrow::Oval => {
                const PARTS: u16 = 24;
                let last = joint.atan2(long * line / width);
                let from = -std::f32::consts::FRAC_PI_2;
                let turn = |i: u16| from + (last - from) * f32::from(i) / f32::from(PARTS);
                (0..=PARTS)
                    .map(|i| (long * turn(i).sin(), half * turn(i).cos()))
                    .collect()
            }
            Arrow::Diamond => vec![(-long, 0.), (0., half), (long, 0.)],
            Arrow::Stealth => vec![(0., 0.), (length, half), (length * NOTCH, 0.)],
            Arrow::Open => {
                // Two strokes as thick as the line, within the same box.
                let (sin, cos) = self.slope();
                let inner = (length + line * sin, half - line * cos);
                let mut side = vec![(0., 0.), (length, half)];
                if !joined || inner.1 > line / 2. {
                    side.push(inner);
                }
                side.push((line / sin, 0.));
                side
            }
            _ => vec![(0., 0.), (length, half), (length, 0.)],
        };
        if joined && !matches!(kind, Arrow::Triangle | Arrow::Oval) {
            side.pop();
            side.push((joint, line / 2.));
        }
        let mut path = PathBuilder::new();
        for (i, (back, side)) in side.iter().enumerate() {
            let (x, y) = at(*back, *side);
            if i == 0 {
                path.move_to(x, y);
            } else {
                path.line_to(x, y);
            }
        }
        for (back, side) in side.iter().rev().filter(|(_, side)| *side > 0.) {
            let (x, y) = at(*back, -*side);
            path.line_to(x, y);
        }
        path.close();
        path.finish()
    }

    /// How much of the line it takes the place of. The line ends where the
    /// arrow is as wide as it, so that it does not stick out at the tip.
    fn covers(&self, stroke: &Stroke) -> f32 {
        let line = stroke.width;
        let (length, width) = self.size(line);
        let covers = if stroke.color[3] < 255 {
            self.joint(line)
        } else if matches!(self.kind, Some(Arrow::Diamond | Arrow::Oval)) {
            return 0.;
        } else {
            1.1 * length * line / width
        };
        let cap = if stroke.cap == LineCap::Butt {
            0.
        } else {
            line / 2.
        };
        covers + cap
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
        for i in 0..=self.degree {
            let last = self.degree - i;
            before.at[i] = row[0];
            after.at[last] = row[last];
            for j in 0..last {
                row[j] = (mix(row[j].0, row[j + 1].0), mix(row[j].1, row[j + 1].1));
            }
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
                && let Some(head) = end.shape(&whole, &line.stroke)
            {
                budget.points -= END_POINTS;
                heads.push(head);
                let covers = end.covers(&line.stroke);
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
    for part in parts {
        let Some(first) = part.way.first() else {
            continue;
        };
        rest.move_to(first.at[0].0, first.at[0].1);
        for Piece { at, degree } in part.way {
            let [_, a, b, c] = at;
            match degree {
                1 => rest.line_to(a.0, a.1),
                2 => rest.quad_to(a.0, a.1, b.0, b.1),
                _ => rest.cubic_to(a.0, a.1, b.0, b.1, c.0, c.1),
            }
        }
        if part.closed {
            rest.close();
        }
    }
    Some((rest.finish(), heads))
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
    let work = 1000. * count + rows * (60. * edges + 0.17 * edges * edges);
    if count <= MOST_DASHES && work <= budget.dashes {
        budget.dashes -= work;
    } else {
        stroke.dash.clear();
    }
}

/// Whether a shape is the end of the line before it, which has its colour.
/// Like text it is no layer of a preset shape, and text is filled by winding.
pub fn is_line_end(shape: &Shape) -> bool {
    shape.role == PresetPathFill::None
        && shape.rule == FillRule::EvenOdd
        && shape.stroke.is_none()
        && shape.fill.is_some()
}

fn head(path: Path, color: Color) -> Item {
    Item::Shape(Shape {
        role: PresetPathFill::None,
        rule: FillRule::EvenOdd,
        path,
        fill: Some(Fill::Solid(color)),
        stroke: None,
    })
}

/// Puts a shape with this outline on the slide.
pub(crate) fn draw(items: &mut Vec<Item>, mut shape: Shape, mut line: Line, budget: &mut Budget) {
    limit(&mut line.stroke, &shape.path, budget);
    let Some((rest, heads)) = cut(&shape.path, &line, budget) else {
        shape.stroke = Some(line.stroke);
        items.push(Item::Shape(shape));
        return;
    };
    // The inside goes up to the ends, and the line does not.
    if let Some(fill) = shape.fill.take() {
        items.push(Item::Shape(Shape {
            fill: Some(fill),
            stroke: None,
            ..shape.clone()
        }));
    }
    let color = line.stroke.color;
    if let Some(path) = rest {
        items.push(Item::Shape(Shape {
            role: PresetPathFill::None,
            rule: shape.rule,
            path,
            fill: None,
            stroke: Some(line.stroke),
        }));
    }
    items.extend(heads.into_iter().map(|path| head(path, color)));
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
    let mut points = vec![from, to];
    let mut ends = vec![];
    if let Some(path) = path.finish() {
        limit(&mut line.stroke, &path, budget);
        if let Some((rest, heads)) = cut(&path, &line, budget) {
            let rest = rest.iter().flat_map(|path| path.points());
            points = rest.map(|p| (p.x, p.y)).collect();
            ends = heads;
        }
    }
    let color = line.stroke.color;
    if !points.is_empty() {
        items.push(Item::Connector {
            points,
            stroke: line.stroke,
        });
    }
    items.extend(ends.into_iter().map(|path| head(path, color)));
}
