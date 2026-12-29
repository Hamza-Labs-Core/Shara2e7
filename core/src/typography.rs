// SPDX-License-Identifier: MPL-2.0
use super::*;
use nosos_text::{
    Font, Options, Span, Style,
    ttf_parser::{GlyphId, OutlineBuilder},
};
/// A line as it was shaped: `byte` of a glyph is its place in `text`.
#[derive(Debug)]
pub struct ShapedLine {
    pub text: String,
    pub glyphs: Vec<nosos_text::Glyph>,
}

/// The text behind a shape. The slide holds text as outlines; printing and PDF
/// files write these glyphs in their place, so the text can still be read.
#[derive(Debug, Clone)]
pub struct TextRun {
    /// [`outline_key`] of the path of the shape.
    pub outline: u64,
    pub(crate) paragraph: usize,
    pub(crate) offset: usize,
    pub(crate) source_style: usize,
    pub line: Arc<ShapedLine>,
    pub glyphs: std::ops::Range<usize>,
    /// Where the line starts, on its baseline.
    pub x: f32,
    pub y: f32,
}

impl TextRun {
    // Reuse shaping, joining and bidi positions. A split across style runs
    // must still reveal every glyph of the same logical word together.
    pub(crate) fn partial(&self, visible: impl Fn(usize) -> bool) -> Option<Path> {
        let mut pb = PathBuilder::new();
        for g in &self.line.glyphs[self.glyphs.clone()] {
            if visible(self.offset + g.byte) {
                let face = g.font.try_face()?;
                face.outline_glyph(
                    GlyphId(g.id),
                    &mut Pen(
                        &mut pb,
                        self.x + g.x,
                        self.y + g.y,
                        g.size / face.units_per_em() as f32,
                    ),
                );
            }
        }
        pb.finish()
    }
}

/// Tells the outlines on a slide apart by where they lie and how they run.
pub fn outline_key(path: &Path) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut hash = DefaultHasher::new();
    let points = path.points();
    hash.write_usize(points.len());
    let b = path.bounds();
    for v in [b.left(), b.top(), b.right(), b.bottom()] {
        hash.write_u32(v.to_bits());
    }
    for p in points.iter().step_by(8) {
        hash.write_u32(p.x.to_bits());
        hash.write_u32(p.y.to_bits());
    }
    hash.finish()
}

#[derive(Debug, Clone)]
pub struct Paragraph {
    pub text: String,
    pub size: f32,
    pub rtl: bool,
    pub reduction: f32,
    pub level: usize,
    pub bullet_end: usize,
    /// Displayed field ranges in body bytes, excluding any bullet.
    pub(crate) fields: Vec<std::ops::Range<usize>>,
    pub margin: f32,
    pub margin_right: f32,
    pub indent: f32,
    pub before: f32,
    pub after: f32,
    pub spacing: Option<f32>,
    pub leading: f32,
    pub align: String,
    pub tabs: Arc<[crate::edit::TabStop]>,
    pub spans: Vec<Span>,
    pub colors: Vec<Color>,
    /// The lines and the colour behind each of the spans.
    #[doc(hidden)]
    pub marks: Vec<Marks>,
    pub(crate) equations: HashMap<usize, Arc<crate::equation::Equation>>,
}
/// What is drawn with the letters of a text besides them.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Marks {
    pub(crate) source_style: usize,
    pub effects: crate::edit::TextEffects,
    pub line_width: Option<f32>,
    pub underline: bool,
    pub strike: bool,
    pub highlight: Option<Color>,
    /// How far the letters are above the line.
    pub raised: f32,
}

/// The size of letters that are above or below the line, and how far they are,
/// from their size and `baseline` in thousandths of a percent of it.
pub(crate) fn raised(size: f32, baseline: i32) -> (f32, f32) {
    if baseline == 0 {
        return (size, 0.);
    }
    (size * 2. / 3., size * baseline as f32 / 100_000.)
}
impl Paragraph {
    pub fn new(size: f32, rtl: bool) -> Self {
        Self {
            text: String::new(),
            size,
            rtl,
            reduction: 0.,
            level: 0,
            bullet_end: 0,
            fields: vec![],
            margin: 0.,
            margin_right: 0.,
            indent: 0.,
            before: 0.,
            after: 0.,
            spacing: None,
            leading: 1.,
            align: String::new(),
            tabs: Default::default(),
            spans: vec![],
            colors: vec![],
            marks: vec![],
            equations: Default::default(),
        }
    }
    /// Screen-reader descriptions of inline math in logical reading order.
    pub fn equation_descriptions(&self, arabic: bool) -> impl Iterator<Item = &str> {
        (0..self.spans.len())
            .filter_map(move |i| self.equations.get(&i).map(|eq| eq.speech(arabic)))
    }

    /// Add text. The parts of one run of the file have its number in `run`, so
    /// that marks for the direction work across them; 0 is a run by itself.
    pub fn push(&mut self, s: &str, font: Font, size: f32, color: Color, run: u32) {
        if s.is_empty() {
            return;
        }
        let start = self.text.len();
        self.text.push_str(s);
        self.spans.push(Span {
            range: start..self.text.len(),
            style: Style {
                font,
                size,
                run,
                ..Default::default()
            },
        });
        self.colors.push(color);
        self.marks.push(Marks::default());
    }

    /// Mark the text that was added last.
    pub fn mark(&mut self, marks: Marks) {
        if let Some(last) = self.marks.last_mut() {
            *last = marks;
        }
    }

    /// Move the letters of the text that was added last apart.
    pub fn space(&mut self, gap: f32) {
        if let Some(last) = self.spans.last_mut() {
            last.style.letter_spacing = gap;
        }
    }
}
pub(crate) struct Pen<'a>(
    pub(crate) &'a mut PathBuilder,
    pub(crate) f32,
    pub(crate) f32,
    pub(crate) f32,
);
impl OutlineBuilder for Pen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(self.1 + x * self.3, self.2 - y * self.3)
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(self.1 + x * self.3, self.2 - y * self.3)
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0.quad_to(
            self.1 + a * self.3,
            self.2 - b * self.3,
            self.1 + x * self.3,
            self.2 - y * self.3,
        )
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.cubic_to(
            self.1 + a * self.3,
            self.2 - b * self.3,
            self.1 + c * self.3,
            self.2 - d * self.3,
            self.1 + x * self.3,
            self.2 - y * self.3,
        )
    }
    fn close(&mut self) {
        self.0.close()
    }
}

/// A line of a paragraph where it was drawn.
#[derive(Debug, Clone)]
pub struct TextLine {
    /// Its paragraph on the slide, and where the text starts in it after the
    /// bullet or number.
    pub paragraph: usize,
    pub start: usize,
    pub(crate) x: f32,
    pub(crate) top: f32,
    pub(crate) height: f32,
    pub(crate) line: nosos_text::Line,
    pub(crate) turned: Transform,
    /// The left side of its column, and how wide that is.
    pub(crate) column: (f32, f32),
}
impl TextLine {
    /// A box on the slide, from its distance to the left of the line.
    pub(crate) fn placed(&self, x: f32, top: f32, w: f32, h: f32) -> Box2 {
        let mut ends = [(x, top), (x + w, top + h)]
            .map(|(x, y)| usvg::tiny_skia_path::Point::from_xy(self.x + x, y));
        self.turned.map_points(&mut ends);
        let [a, b] = ends;
        let (left, top) = (a.x.min(b.x), a.y.min(b.y));
        Box2::new(left, top, a.x.max(b.x) - left, a.y.max(b.y) - top)
    }

    /// A point of the slide from the left of the line, before it was turned.
    pub(crate) fn inside(&self, x: f32, y: f32) -> Option<(f32, f32)> {
        let mut at = usvg::tiny_skia_path::Point::from_xy(x, y);
        self.turned.invert()?.map_point(&mut at);
        Some((at.x - self.x, at.y))
    }

    /// Where a part of the text is on the slide. Turned text gets the upright
    /// box around it.
    pub fn areas(&self, part: std::ops::Range<usize>) -> impl Iterator<Item = Box2> {
        self.line.selection(part).into_iter().filter_map(|x| {
            let area = usvg::tiny_skia_path::Rect::from_ltrb(
                self.x + x.start,
                self.top,
                self.x + x.end,
                self.top + self.height,
            )?;
            let area = area.transform(self.turned)?;
            Some(Box2::new(
                area.left(),
                area.top(),
                area.width(),
                area.height(),
            ))
        })
    }

    /// The two ends of the line under a part of the text, a little below where
    /// its letters stand, and the size of the letters. They turn with the text.
    pub(crate) fn under(
        &self,
        part: std::ops::Range<usize>,
    ) -> impl Iterator<Item = ((f32, f32), (f32, f32), f32)> {
        let size = self.line.metrics.ascent + self.line.metrics.descent;
        let y = self.top + self.line.metrics.ascent + self.line.metrics.descent * 0.6;
        self.line.selection(part).into_iter().map(move |x| {
            let mut ends =
                [x.start, x.end].map(|x| usvg::tiny_skia_path::Point::from_xy(self.x + x, y));
            self.turned.map_points(&mut ends);
            let [a, b] = ends;
            ((a.x, a.y), (b.x, b.y), size)
        })
    }

    pub fn turn(&mut self, by: Transform) {
        self.turned = self.turned.post_concat(by);
    }

    pub fn bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.line.carets.len() * std::mem::size_of::<nosos_text::Caret>()
    }
}

/// As wide as a line can get that does not end at the side of its box.
const ENDLESS: f32 = 100_000.;

/// The columns of a text.
#[derive(Debug, Clone, Copy)]
pub struct Columns {
    pub count: usize,
    pub gap: f32,
    /// The first one is on the right.
    pub rtl: bool,
    /// Lines end at the side of their column.
    pub wrap: bool,
    /// The text as a whole is in the middle, wherever its lines start.
    pub centered: bool,
}

impl From<usize> for Columns {
    fn from(count: usize) -> Self {
        Self {
            count,
            gap: 0.,
            rtl: false,
            wrap: true,
            centered: false,
        }
    }
}

impl Columns {
    pub(crate) fn of(frame: &crate::text_frame::TextFrame) -> Self {
        Self {
            count: frame.columns.into(),
            gap: frame.gap as f32 / 9525.,
            rtl: frame.columns_rtl,
            wrap: frame.wrap,
            centered: false,
        }
    }

    /// The room between two columns in a box this wide. Where there is none
    /// left for the text, the columns touch.
    fn gap(&self, all: f32) -> f32 {
        let gaps = self.count.max(1) as f32 - 1.;
        if (all - self.gap * gaps) / (gaps + 1.) < 1. {
            0.
        } else {
            self.gap
        }
    }

    /// How wide each of them is in a box this wide.
    pub(crate) fn width(&self, all: f32) -> f32 {
        let count = self.count.max(1) as f32;
        (all - self.gap(all) * (count - 1.)) / count
    }

    /// The left side of a column.
    fn left(&self, b: &Box2, col: usize) -> f32 {
        let at = if self.rtl {
            self.count.max(1) - 1 - col
        } else {
            col
        };
        b.x + at as f32 * (self.width(b.w) + self.gap(b.w))
    }
}

struct PlacedLine {
    /// Where the text starts in its paragraph; none for a bullet.
    start: Option<usize>,
    para: usize,
    col: usize,
    x: f32,
    y: f32,
    span_offset: usize,
    line: nosos_text::Line,
}

/// A filled box from left, top, right and bottom.
fn block(role: PresetPathFill, paint: Color, [l, t, r, b]: [f32; 4]) -> Option<Item> {
    let area = usvg::tiny_skia_path::Rect::from_ltrb(l, t, r, b)?;
    Some(Item::Shape(Shape {
        role,
        rule: FillRule::Winding,
        path: PathBuilder::from_rect(area),
        fill: Some(Fill::Solid(paint)),
        stroke: None,
    }))
}

/// One path per decoration, even for a densely dotted line.
fn underline_path(
    x: &std::ops::Range<f32>,
    y: f32,
    w: f32,
    kind: &str,
    ink: Color,
) -> Option<Item> {
    let pattern: &[f32] = if kind.starts_with("dotted") {
        &[1.]
    } else if kind.starts_with("dashLong") {
        &[8.]
    } else if kind.starts_with("dash") {
        &[4.]
    } else if kind.starts_with("dotDotDash") {
        &[1., 1., 4.]
    } else if kind.starts_with("dotDash") {
        &[1., 4.]
    } else {
        &[]
    };
    let wave = kind.starts_with("wavy");
    if !wave && pattern.is_empty() {
        return block(
            PresetPathFill::None,
            ink,
            [x.start, y - w / 2., x.end, y + w / 2.],
        );
    }
    let mut path = PathBuilder::new();
    let mut left = x.start;
    let unit = w.max((x.end - x.start) / 4096.);
    for i in 0..4096 {
        if left >= x.end {
            break;
        }
        let (len, a, b) = if wave {
            let h = if i % 2 == 0 { w } else { -w };
            (3., y - h, y + h)
        } else {
            (pattern[i % pattern.len()], y, y)
        };
        let right = (left + len * unit).min(x.end);
        path.move_to(left, a - w / 2.);
        path.line_to(right, b - w / 2.);
        path.line_to(right, b + w / 2.);
        path.line_to(left, a + w / 2.);
        path.close();
        left = if wave { right } else { right + 2. * unit };
    }
    Some(Item::Shape(Shape {
        role: PresetPathFill::None,
        rule: FillRule::Winding,
        path: path.finish()?,
        fill: Some(Fill::Solid(ink)),
        stroke: None,
    }))
}

impl PlacedLine {
    /// The marked spans on this line, with their colour and where they are.
    fn marked<'a>(
        &'a self,
        p: &'a Paragraph,
        words: bool,
    ) -> impl Iterator<Item = (Marks, Color, Style, std::ops::Range<f32>)> + 'a {
        let start = self.start.unwrap_or(p.text.len());
        let line = self.line.range.clone();
        let text = p.text.get(start + line.start..start + line.end);
        // The space a line breaks at is not part of it.
        let end = line.start + text.map_or(0, |text| text.trim_end().len());
        p.spans
            .iter()
            .zip(&p.marks)
            .zip(&p.colors)
            .filter(|((_, marks), _)| **marks != Marks::default())
            .flat_map(move |((span, marks), color)| {
                let from = span.range.start.max(start) - start;
                let to = span.range.end.max(start) - start;
                let part = from.max(line.start)..to.min(end);
                let areas = if part.is_empty() {
                    vec![]
                } else if words && marks.underline && marks.effects.underline == "words" {
                    let mut offset = part.start;
                    let mut areas = Vec::new();
                    for word in p.text[start + part.start..start + part.end]
                        .split_inclusive(char::is_whitespace)
                    {
                        let end = offset + word.trim_end().len();
                        if end > offset {
                            areas.extend(self.line.selection(offset..end));
                        }
                        offset += word.len();
                    }
                    areas
                } else {
                    self.line.selection(part)
                };
                let shift = self.x;
                areas
                    .into_iter()
                    .map(move |x| (*marks, *color, span.style, shift + x.start..shift + x.end))
            })
    }

    /// The colours behind the text. `y` is where its letters stand.
    fn behind(&self, p: &Paragraph, y: f32) -> Vec<Item> {
        let (top, bottom) = (y - self.line.metrics.ascent, y + self.line.metrics.descent);
        let mut areas: Vec<_> = self
            .marked(p, false)
            .filter_map(|(marks, _, _, x)| Some((marks.highlight?, x)))
            .collect();
        areas.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
        // Neighbours of one colour are one box, so that no seam shows.
        areas.dedup_by(|next, last| {
            let one = next.0 == last.0 && next.1.start <= last.1.end + 0.1;
            if one {
                last.1.end = last.1.end.max(next.1.end);
            }
            one
        });
        areas
            .into_iter()
            // For the dark page this is a shape and no text.
            .filter_map(|(paint, x)| {
                let area = [x.start, top, x.end, bottom];
                block(PresetPathFill::Normal, paint, area)
            })
            .collect()
    }

    /// The lines under the text and through it. Letters of several fonts, such
    /// as Latin and Arabic ones, share a line without a step in it.
    fn strokes(&self, p: &Paragraph, y: f32) -> Vec<Item> {
        let marked: Vec<_> = self.marked(p, false).collect();
        let (mut under, mut thick) = (0_f32, 0_f32);
        for (_, _, style, _) in marked.iter().filter(|(marks, ..)| marks.underline) {
            let metrics = style.font.metrics(style.size);
            thick = thick.max(metrics.underline_thickness.max(style.size / 40.));
            // Some fonts have it on the feet of the letters.
            under = under.max(metrics.underline.max(style.size * 0.1));
        }
        let through = |size: f32| {
            marked
                .iter()
                .filter(|(marks, _, style, _)| marks.strike && style.size == size)
                .filter_map(|(_, _, style, _)| {
                    let face = style.font.try_face()?;
                    let at = f32::from(face.strikeout_metrics()?.position);
                    Some(at * size / f32::from(face.units_per_em()))
                })
                .fold(0., f32::max)
        };
        let mut out = vec![];
        for (marks, color, _, x) in self.marked(p, true) {
            if marks.underline {
                let e = marks.effects;
                let ink = e.fill.or(e.line).unwrap_or(color);
                let kind = e.underline;
                let heavy = kind == "heavy" || kind.ends_with("Heavy");
                let w = marks.line_width.filter(|w| *w > 0.).unwrap_or(if heavy {
                    thick * 2.
                } else {
                    thick
                });
                let at = y + under - marks.raised;
                out.extend(underline_path(&x, at, w, kind, ink));
                if matches!(kind, "dbl" | "wavyDbl") {
                    out.extend(underline_path(&x, at + 3. * w, w, kind, ink));
                }
            }
        }
        for (marks, color, style, x) in &marked {
            if marks.strike {
                // Some fonts have a zero there, which is no place for it.
                let up = through(style.size);
                let up = if up > 0. { up } else { style.size * 0.28 };
                let at = y - marks.raised - up;
                let w = style.size / 20.;
                let mut draw = |mid: f32| {
                    out.extend(block(
                        PresetPathFill::None,
                        *color,
                        [x.start, mid - w / 2., x.end, mid + w / 2.],
                    ))
                };
                if marks.effects.double_strike {
                    draw(at - w);
                    draw(at + w);
                } else {
                    draw(at);
                }
            }
        }
        out
    }
}

fn has_arabic(text: &str) -> bool {
    text.chars().any(|c| matches!(c, '\u{0600}'..='\u{08ff}'))
}

/// Fill the remaining width, including on the last line. Never split a
/// shaped cluster, a joining Arabic word, or a field positioned by a tab.
fn distribute(line: &mut nosos_text::Line, text: &str, trim: usize, width: f32) {
    let extra = width - line.width;
    let Some(body) = text.get(line.range.clone()) else {
        return;
    };
    if extra <= 0. || body.contains('\t') {
        return;
    }
    let joining = has_arabic(body);
    let mut edges = Vec::new();
    let mut previous = None;
    for g in &line.glyphs {
        if g.byte >= trim || g.advance <= 0. || previous == Some(g.byte) {
            continue;
        }
        if previous.is_some()
            && (!joining
                || text
                    .get(g.byte..)
                    .is_some_and(|s| s.starts_with(char::is_whitespace)))
        {
            edges.push(g.x);
        }
        previous = Some(g.byte);
    }
    if edges.is_empty() {
        return;
    }
    edges.sort_by(f32::total_cmp);
    let step = extra / edges.len() as f32;
    let shift = |x: f32| edges.partition_point(|edge| *edge <= x + 0.01) as f32 * step;
    let mut cluster = None;
    let mut offset = 0.;
    for g in &mut line.glyphs {
        if cluster != Some(g.byte) {
            offset = shift(g.x);
            cluster = Some(g.byte);
        }
        g.x += offset;
    }
    for caret in &mut line.carets {
        caret.x += shift(caret.x);
    }
    line.width = width;
}

/// Where a line without letters is, for the caret in it.
fn blank_line(size: f32, rtl: bool) -> nosos_text::Line {
    nosos_text::Line {
        metrics: nosos_text::Metrics {
            ascent: size * 0.9,
            descent: size * 0.25,
            ..Default::default()
        },
        rtl,
        ..Default::default()
    }
}

fn space_advance(style: Style) -> f32 {
    let Some(face) = style.font.try_face() else {
        return style.size * 0.28;
    };
    face.glyph_index(' ')
        .and_then(|id| face.glyph_hor_advance(id))
        .map_or(style.size * 0.28, |adv| {
            adv as f32 * style.size / face.units_per_em() as f32
        })
}

/// How high the lines of a text are, to find out how high its box has to be.
#[derive(Debug, Default)]
pub(crate) struct Heights {
    /// The space before each line, and how high it is.
    lines: Vec<(f32, f32)>,
    /// The space that comes next.
    space: f32,
}

impl Heights {
    fn line(&mut self, high: f32) {
        self.lines.push((std::mem::take(&mut self.space), high));
    }

    /// How high the last column is, when they are as high as this. It goes on
    /// where [`layout`] does.
    fn last(&self, count: usize, room: f32) -> f32 {
        let (mut h, mut col) = (0_f32, 0);
        for (space, high) in &self.lines {
            h += space;
            if h + high > room && col + 1 < count {
                col += 1;
                h = 0.;
            }
            h += high;
        }
        h + self.space
    }

    /// The highest line, which no column can be lower than.
    fn highest(&self) -> f32 {
        self.lines.iter().map(|line| line.1).fold(0., f32::max)
    }

    pub(crate) fn fit(&self, count: usize, room: f32) -> bool {
        self.last(count, room).max(self.highest()) <= room + 0.5
    }

    /// How high the columns have to be.
    pub(crate) fn needed(&self, count: usize) -> f32 {
        let all = self.last(1, 0.);
        if count < 2 {
            return all;
        }
        // The text starts in the first column.
        let first = self.lines.first().map_or(0., |(space, high)| space + high);
        let (mut low, mut high) = (self.highest().max(first), all);
        // Each round halves what is left to look at.
        for _ in 0..24 {
            if high - low < 0.05 {
                break;
            }
            let middle = (low + high) / 2.;
            if self.last(count, middle) <= middle {
                high = middle;
            } else {
                low = middle;
            }
        }
        // The last line must not go on because a number was rounded.
        high + 0.05
    }
}

/// Lay out and draw a text. Tells how high it is in its last column.
pub fn layout(
    s: &mut Slide,
    b: Box2,
    paras: Vec<Paragraph>,
    columns: impl Into<Columns>,
    anchor: &str,
    budget: &mut Budget,
) -> Result<f32> {
    let columns = columns.into();
    lay_out(
        s,
        b,
        paras,
        columns,
        anchor,
        budget,
        &mut Heights::default(),
    )
}

/// The same, which also tells how high each line is.
pub(crate) fn lay_out(
    s: &mut Slide,
    b: Box2,
    paras: Vec<Paragraph>,
    columns: Columns,
    anchor: &str,
    budget: &mut Budget,
    heights: &mut Heights,
) -> Result<f32> {
    let cols = columns.count.max(1);
    let width = columns.width(b.w);
    if b.h <= 0. {
        return Ok(0.);
    }
    // Keep the same minimum measure as an indented paragraph. Even a
    // single cluster may extend beyond the margins of a very narrow box.
    if width < 1. {
        tracing::trace!("using minimum text column width");
    }
    let width = width.max(1.);
    let mut lines: Vec<PlacedLine> = vec![];
    let mut h = 0.;
    let mut col = 0;
    for (i, p) in paras.iter().enumerate() {
        h += p.before;
        heights.space += p.before;
        let available = (width - p.margin - p.margin_right).max(1.);
        let mut first = true;
        let text = &p.text;
        budget.spend(text.len() * 256 + 128)?;
        if text.is_empty() {
            let line = blank_line(p.size, p.rtl);
            // It is a first line, too.
            let available = (available - p.indent).max(1.);
            let indent = if p.rtl { 0. } else { p.indent };
            let side = match p.align.as_str() {
                "ctr" | "center" => 0.5,
                "r" | "right" => 1.,
                "l" | "left" => 0.,
                "end" if !p.rtl => 1.,
                "end" => 0.,
                _ if p.rtl => 1.,
                _ => 0.,
            };
            let advance = p.spacing.unwrap_or(p.size * p.leading);
            if h + advance > b.h && col + 1 < cols {
                col += 1;
                h = 0.;
            }
            heights.line(advance);
            heights.space += p.after;
            lines.push(PlacedLine {
                para: i,
                col,
                x: columns.left(&b, col) + p.margin + indent + available * side,
                y: h + line.metrics.ascent,
                span_offset: 0,
                start: Some(0),
                line,
            });
            h += advance + p.after;
            continue;
        }
        // Lay out bullets independently from body text so bidirectional resolution
        // cannot merge an LTR bullet (e.g. "a)" or "I.") with Latin body text in an
        // RTL paragraph.
        let mut bullet_shaped: Option<(nosos_text::Line, f32, f32)> = None;
        let mut body_span_offset = 0usize;
        let (body_text, body_spans): (&str, Vec<Span>) = if p.bullet_end > 0
            && p.bullet_end <= text.len()
            && text.is_char_boundary(p.bullet_end)
        {
            let bullet_raw = &text[..p.bullet_end];
            let bullet_trimmed = bullet_raw.trim_end();
            let bullet_spans: Vec<Span> = p
                .spans
                .iter()
                .filter(|sp| sp.range.end <= p.bullet_end)
                .map(|sp| Span {
                    range: sp.range.start..sp.range.end.min(bullet_trimmed.len()),
                    style: sp.style,
                })
                .filter(|sp| !sp.range.is_empty())
                .collect();
            body_span_offset = p
                .spans
                .iter()
                .take_while(|sp| sp.range.end <= p.bullet_end)
                .count();
            if !bullet_trimmed.is_empty() {
                let b_style = bullet_spans
                    .first()
                    .map(|sp| sp.style)
                    .unwrap_or_else(|| Style {
                        size: p.size,
                        ..Default::default()
                    });
                let bullet_lines = nosos_text::layout(
                    bullet_trimmed,
                    &bullet_spans,
                    Options {
                        width: available.max(p.size * 8.).max(128.),
                        rtl: Some(p.rtl),
                        ..Default::default()
                    },
                );
                if matches!(bullet_lines, Err(nosos_text::Error::Font)) {
                    s.truncated = true;
                }
                if let Ok(b_lines) = bullet_lines
                    && let Some(b_line) = b_lines.into_iter().next()
                {
                    let trailing_space = if bullet_raw.len() > bullet_trimmed.len() {
                        space_advance(b_style)
                    } else {
                        0.
                    };
                    let visible_w = b_line.width;
                    let total_w = visible_w + trailing_space;
                    bullet_shaped = Some((b_line, visible_w, total_w));
                }
            }
            let rest = &text[p.bullet_end..];
            let rest_spans = p
                .spans
                .iter()
                .skip(body_span_offset)
                .filter(|sp| sp.range.start >= p.bullet_end)
                .map(|sp| Span {
                    range: (sp.range.start - p.bullet_end)..(sp.range.end - p.bullet_end),
                    style: sp.style,
                })
                .collect();
            (rest, rest_spans)
        } else {
            (text.as_str(), p.spans.clone())
        };

        let body_first_indent = if let Some((_, _, bullet_total_w)) = &bullet_shaped {
            if p.indent < 0. {
                let gap = (-p.indent).max(*bullet_total_w);
                (gap + p.indent).max(0.)
            } else {
                p.indent + *bullet_total_w
            }
        } else {
            // One that hangs out has more room than the others.
            p.indent
        };

        let shaped = if body_text.is_empty() {
            Ok(vec![])
        } else {
            use crate::edit::TabAlignment;
            let mut stops: Vec<_> = p
                .tabs
                .iter()
                .map(|tab| nosos_text::TabStop {
                    position: tab.position as f32 / 9525.,
                    alignment: match tab.alignment {
                        TabAlignment::Left => nosos_text::TabAlignment::Left,
                        TabAlignment::Center => nosos_text::TabAlignment::Center,
                        TabAlignment::Right => nosos_text::TabAlignment::Right,
                        TabAlignment::Decimal => nosos_text::TabAlignment::Decimal,
                    },
                    leader: None,
                })
                .collect();
            stops.sort_by(|a, b| a.position.total_cmp(&b.position));
            nosos_text::layout_with_stops(
                body_text,
                &body_spans,
                Options {
                    // Without an end, a line breaks only where the text does.
                    width: if columns.wrap { available } else { ENDLESS },
                    first_line_indent: body_first_indent,
                    rtl: Some(p.rtl),
                    justify: columns.wrap
                        && (matches!(p.align.as_str(), "just" | "justLow" | "justify")
                            || (p.align == "dist" && has_arabic(body_text))),
                    ..Default::default()
                },
                &stops,
            )
        };
        let Ok(shaped) = shaped else {
            s.truncated = true;
            continue;
        };

        if shaped.is_empty() {
            if let Some((b_line, visible_w, _)) = bullet_shaped.take() {
                if budget.glyphs < b_line.glyphs.len() {
                    s.truncated = true;
                    continue;
                }
                budget.glyphs -= b_line.glyphs.len();
                let ascent = b_line.metrics.ascent;
                let descent = b_line.metrics.descent;
                let gap = b_line.metrics.line_gap;
                let advance = p
                    .spacing
                    .unwrap_or((ascent + descent + gap).max(1.) * p.leading)
                    * (1. - p.reduction);
                if h + advance > b.h && col + 1 < cols {
                    col += 1;
                    h = 0.;
                }
                let col_left = columns.left(&b, col);
                let bx = if p.rtl {
                    col_left + width - p.margin_right - p.indent - visible_w
                } else {
                    col_left + p.margin + p.indent
                };
                let end = if p.rtl { bx } else { bx + visible_w };
                lines.push(PlacedLine {
                    para: i,
                    col,
                    x: bx,
                    y: h + ascent,
                    span_offset: 0,
                    start: None,
                    line: b_line,
                });
                // What is typed beside the bullet starts there.
                let gap = space_advance(Style {
                    size: p.size,
                    ..Default::default()
                });
                lines.push(PlacedLine {
                    para: i,
                    col,
                    x: if p.rtl { end - gap } else { end + gap },
                    y: h + ascent,
                    span_offset: 0,
                    start: Some(p.bullet_end),
                    line: blank_line(p.size, p.rtl),
                });
                h += advance;
                heights.line(advance);
            }
            h += p.after;
            heights.space += p.after;
            continue;
        }

        for mut line in shaped {
            let extra_bullet_glyphs = if first {
                bullet_shaped
                    .as_ref()
                    .map_or(0, |(bl, _, _)| bl.glyphs.len())
            } else {
                0
            };
            if budget.glyphs < line.glyphs.len() + extra_bullet_glyphs {
                s.truncated = true;
                break;
            }
            budget.glyphs -= line.glyphs.len() + extra_bullet_glyphs;
            let (mut ascent, mut descent, mut gap) = (
                line.metrics.ascent,
                line.metrics.descent,
                line.metrics.line_gap,
            );
            // Nosos caps inline objects at 4096 px. Account for any wider formula here.
            let mut shift = 0.;
            for g in &mut line.glyphs {
                g.x += shift;
                let span = body_span_offset + g.span.unwrap_or(0);
                if let Some(eq) = p.equations.get(&span) {
                    let up = eq.axis + g.size * 0.25;
                    ascent = ascent.max(up);
                    descent = descent.max(eq.height - up);
                    shift += eq.width - g.advance;
                    g.advance = eq.width;
                }
            }
            line.width += shift;
            if first && let Some((bl, _, _)) = &bullet_shaped {
                ascent = ascent.max(bl.metrics.ascent);
                descent = descent.max(bl.metrics.descent);
                gap = gap.max(bl.metrics.line_gap);
            }
            if line.truncated {
                s.truncated = true;
            }
            let trim = body_text
                .get(line.range.clone())
                .map_or(body_text.trim_end().len(), |v| {
                    line.range.start + v.trim_end().len()
                });
            let mut trailing = 0.;
            for g in &mut line.glyphs {
                if g.byte >= trim {
                    trailing += g.advance;
                }
            }
            let advance = p
                .spacing
                .unwrap_or((ascent + descent + gap).max(1.) * p.leading)
                * (1. - p.reduction);
            if h + advance > b.h && col + 1 < cols {
                col += 1;
                h = 0.
            }
            let line_available = if first {
                (available - body_first_indent).max(1.)
            } else {
                available
            };
            if p.align == "dist" {
                distribute(&mut line, body_text, trim, line_available + trailing);
            }
            let unused = line_available - line.width + trailing;
            let align = match p.align.as_str() {
                "ctr" | "center" => unused / 2.,
                "r" | "right" => unused,
                "l" | "left" => 0.,
                "end" if !p.rtl => unused,
                "end" => 0.,
                _ if p.rtl => unused,
                _ => 0.,
            };
            let col_left = columns.left(&b, col);
            let x = col_left
                + p.margin
                + align
                + if p.rtl {
                    -trailing
                } else if first {
                    body_first_indent
                } else {
                    0.
                };
            if first && let Some((b_line, visible_w, total_w)) = bullet_shaped.take() {
                let gap_w = if p.indent < 0. {
                    (-p.indent).max(total_w)
                } else {
                    total_w
                };
                let bx = if p.rtl {
                    // Bullet sits to the right of the body text on line 0.
                    x + line.width + gap_w - visible_w
                } else {
                    // Bullet sits to the left of the body text on line 0.
                    x - gap_w
                };
                lines.push(PlacedLine {
                    para: i,
                    col,
                    x: bx,
                    y: h + ascent,
                    span_offset: 0,
                    start: None,
                    line: b_line,
                });
            }
            lines.push(PlacedLine {
                para: i,
                col,
                x,
                y: h + ascent,
                span_offset: body_span_offset,
                start: Some(text.len() - body_text.len()),
                line,
            });
            h += advance;
            heights.line(advance);
            first = false;
        }
        h += p.after;
        heights.space += p.after;
    }
    let dy = if col > 0 {
        0.
    } else {
        (b.h - h).max(0.)
            * match anchor {
                "ctr" | "middle" => 0.5,
                "b" | "bottom" => 1.,
                _ => 0.,
            }
    };
    if columns.centered && cols == 1 {
        let ends = lines
            .iter()
            .map(|line| (line.x, line.x + line.line.width))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        if let Some((left, right)) = ends {
            let dx = b.x + (b.w - left - right) / 2.;
            for line in &mut lines {
                line.x += dx;
            }
        }
    }
    // Behind all of the text: a colour must not cover the line above.
    for placed in &lines {
        let y = b.y + dy + placed.y;
        s.page.items.extend(placed.behind(&paras[placed.para], y));
    }
    for mut placed in lines {
        let paragraph = &paras[placed.para];
        let range = placed.line.range.clone();
        let from = placed.start.unwrap_or(0);
        let text = paragraph
            .text
            .get(from + range.start..from + range.end)
            .unwrap_or_default();
        let mut glyphs = std::mem::take(&mut placed.line.glyphs);
        for g in &mut glyphs {
            g.byte = g.byte.wrapping_sub(range.start).min(text.len());
        }
        let line = Arc::new(ShapedLine {
            text: text.into(),
            glyphs,
        });
        let strokes = placed.strokes(&paras[placed.para], b.y + dy + placed.y);
        if let Some(start) = placed.start {
            let (ascent, descent) = (placed.line.metrics.ascent, placed.line.metrics.descent);
            s.lines.push(TextLine {
                paragraph: s.paragraphs.len() + placed.para,
                start,
                x: placed.x,
                top: b.y + dy + placed.y - ascent,
                height: ascent + descent,
                line: placed.line,
                turned: Transform::identity(),
                column: (columns.left(&b, placed.col), width),
            });
        }
        let mut end = 0;
        for run in line.glyphs.chunk_by(|a, b| a.span == b.span) {
            let start = end;
            end += run.len();
            let span = run[0].span;
            let color_idx = placed.span_offset + span.unwrap_or(0);
            if let Some(eq) = paragraph.equations.get(&color_idx) {
                eq.draw(
                    &mut s.page.items,
                    placed.x + run[0].x,
                    b.y + dy + placed.y,
                    run[0].size,
                    paragraph.colors[color_idx],
                );
                continue;
            }
            let marks = paras[placed.para].marks.get(color_idx);
            let raised = marks.map_or(0., |marks| marks.raised);
            let mut pb = PathBuilder::new();
            for g in run {
                let face = g.font.try_face().context("missing glyph font")?;
                face.outline_glyph(
                    GlyphId(g.id),
                    &mut Pen(
                        &mut pb,
                        placed.x + g.x,
                        b.y + dy + placed.y + g.y - raised,
                        g.size / face.units_per_em() as f32,
                    ),
                );
            }
            if let Some(path) = pb.finish() {
                s.runs.push(TextRun {
                    outline: outline_key(&path),
                    paragraph: s.paragraphs.len() + placed.para,
                    offset: from + range.start,
                    source_style: marks.map_or(0, |m| m.source_style),
                    line: line.clone(),
                    glyphs: start..end,
                    x: placed.x,
                    y: b.y + dy + placed.y - raised,
                });
                s.page.items.push(Item::Shape(Shape {
                    // Text is no layer of a preset shape. The dark page of
                    // the editor tells it apart by this.
                    role: PresetPathFill::None,
                    rule: FillRule::Winding,
                    path,
                    fill: Some(Fill::Solid(
                        paragraph.colors.get(color_idx).copied().unwrap_or(INK),
                    )),
                    stroke: None,
                }))
            }
        }
        s.page.items.extend(strokes);
    }
    s.paragraphs.extend(paras);
    Ok(h)
}

/// A line of plain text. `run` lies in the width asked for, from the top of
/// the line.
pub struct PlainLine {
    pub run: TextRun,
    pub height: f32,
}

/// Sets plain text, such as notes, in lines of this width. Each paragraph
/// starts on the side its letters start on. False when some could not be set.
pub fn plain_lines(text: &str, size: f32, width: f32) -> (Vec<PlainLine>, bool) {
    let mut out = vec![];
    let mut whole = true;
    let empty = Arc::new(ShapedLine {
        text: String::new(),
        glyphs: vec![],
    });
    for paragraph in text.lines() {
        let spans = [Span {
            range: 0..paragraph.len(),
            style: Style {
                size,
                ..Default::default()
            },
        }];
        let options = Options {
            width,
            ..Default::default()
        };
        let lines = if paragraph.trim().is_empty() {
            Ok(vec![])
        } else {
            nosos_text::layout(paragraph, &spans, options)
        };
        whole &= lines.is_ok();
        let lines = lines.unwrap_or_default();
        if lines.is_empty() {
            let run = TextRun {
                outline: 0,
                paragraph: 0,
                offset: 0,
                source_style: 0,
                line: empty.clone(),
                glyphs: 0..0,
                x: 0.,
                y: size,
            };
            let height = size * 1.3;
            out.push(PlainLine { run, height });
        }
        for line in lines {
            let m = line.metrics;
            let text = paragraph.get(line.range.clone()).unwrap_or_default();
            let mut glyphs = line.glyphs;
            for g in &mut glyphs {
                g.byte = g.byte.wrapping_sub(line.range.start).min(text.len());
            }
            let run = TextRun {
                outline: 0,
                paragraph: 0,
                offset: 0,
                source_style: 0,
                glyphs: 0..glyphs.len(),
                line: Arc::new(ShapedLine {
                    text: text.into(),
                    glyphs,
                }),
                x: if line.rtl { width - line.width } else { 0. },
                y: m.ascent,
            };
            let height = (m.ascent + m.descent + m.line_gap).max(size);
            out.push(PlainLine { run, height });
        }
    }
    (out, whole)
}

impl Slide {
    /// Explicit caption cues only. Other speaker notes stay private.
    pub fn subtitle(&self) -> Option<&str> {
        self.notes.lines().find_map(|line| {
            let text = line
                .strip_prefix("CC:")
                .or_else(|| line.strip_prefix("ترجمة:"))?
                .trim();
            (!text.is_empty() && text.len() <= 1024).then_some(text)
        })
    }

    /// Shape captions through the same bidi and font pipeline as the slides.
    pub fn draw_subtitle(&mut self) -> Result<()> {
        let Some(text) = self.subtitle() else {
            return Ok(());
        };
        let (w, h) = (self.page.width, self.page.height);
        let (lines, _) = plain_lines(text, h / 22., w * 0.9);
        let mut y = h * 0.975 - lines.iter().take(2).map(|l| l.height).sum::<f32>();
        self.page.items.extend(block(
            PresetPathFill::None,
            [0, 0, 0, 215],
            [0., y - h * 0.015, w, h],
        ));
        let mut pb = PathBuilder::new();
        for line in lines.iter().take(2) {
            for g in &line.run.line.glyphs {
                let face = g.font.try_face().context("missing subtitle font")?;
                face.outline_glyph(
                    GlyphId(g.id),
                    &mut Pen(
                        &mut pb,
                        w * 0.05 + line.run.x + g.x,
                        y + line.run.y + g.y,
                        g.size / face.units_per_em() as f32,
                    ),
                );
            }
            y += line.height;
        }
        if let Some(path) = pb.finish() {
            self.page.items.push(Item::Shape(Shape {
                role: PresetPathFill::None,
                rule: FillRule::Winding,
                path,
                fill: Some(Fill::Solid([255; 4])),
                stroke: None,
            }));
        }
        Ok(())
    }
}

#[test]
fn rtl_columns_start_on_the_right_and_keep_the_gap() {
    let frame = crate::text_frame::TextFrame {
        columns: 3,
        columns_rtl: true,
        gap: 95250,
        ..Default::default()
    };
    let columns = Columns::of(&frame);
    let b = Box2::new(5., 0., 320., 100.);
    assert_eq!([0, 1, 2].map(|i| columns.left(&b, i)), [225., 115., 5.]);
}
