// SPDX-License-Identifier: MPL-2.0
use super::*;
use nosos_text::{
    Font, Options, Span, Style,
    ttf_parser::{GlyphId, OutlineBuilder},
};
#[derive(Debug, Clone)]
pub struct Paragraph {
    pub text: String,
    pub size: f32,
    pub rtl: bool,
    pub reduction: f32,
    pub level: usize,
    pub bullet_end: usize,
    pub margin: f32,
    pub indent: f32,
    pub before: f32,
    pub after: f32,
    pub spacing: Option<f32>,
    pub leading: f32,
    pub align: String,
    pub spans: Vec<Span>,
    pub colors: Vec<Color>,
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
            margin: 0.,
            indent: 0.,
            before: 0.,
            after: 0.,
            spacing: None,
            leading: 1.,
            align: String::new(),
            spans: vec![],
            colors: vec![],
        }
    }
    pub fn push(&mut self, s: &str, font: Font, size: f32, color: Color) {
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
                ..Default::default()
            },
        });
        self.colors.push(color);
    }
}
struct Pen<'a>(&'a mut PathBuilder, f32, f32, f32);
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
pub fn layout(
    s: &mut Slide,
    b: Box2,
    paras: Vec<Paragraph>,
    cols: usize,
    anchor: &str,
    budget: &mut Budget,
) -> Result<()> {
    let width = b.w / cols as f32;
    if width < 1. || b.h <= 0. {
        return Ok(());
    }
    let mut lines = vec![];
    let mut h = 0.;
    let mut col = 0;
    for (i, p) in paras.iter().enumerate() {
        h += p.before;
        let available = (width - p.margin).max(1.);
        let mut first = true;
        let text = &p.text;
        budget.spend(text.len() * 256 + 128)?;
        budget.shaped += text.chars().count();
        ensure!(budget.shaped <= 180_000, "deck shaping limit");
        if text.is_empty() {
            h += p.spacing.unwrap_or(p.size * p.leading) + p.after;
            continue;
        }
        let shaped = nosos_text::layout(
            text,
            &p.spans,
            Options {
                width: available,
                rtl: Some(p.rtl),
                justify: matches!(p.align.as_str(), "just" | "dist" | "justLow" | "justify"),
                ..Default::default()
            },
        );
        let Ok(shaped) = shaped else {
            s.truncated = true;
            continue;
        };
        for mut line in shaped {
            budget.total_glyphs += line.glyphs.len();
            if budget.exhausted() || budget.glyphs < line.glyphs.len() {
                s.truncated = true;
                break;
            }
            budget.glyphs -= line.glyphs.len();
            let (ascent, descent, gap) = (
                line.metrics.ascent,
                line.metrics.descent,
                line.metrics.line_gap,
            );
            if line.truncated {
                s.truncated = true;
            }
            let trim = text
                .get(line.range.clone())
                .map_or(text.trim_end().len(), |v| {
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
            let unused = available - line.width + trailing;
            let align = match p.align.as_str() {
                "ctr" | "center" => unused / 2.,
                "r" | "right" => unused,
                "l" | "left" => 0.,
                "end" if !p.rtl => unused,
                "end" => 0.,
                _ if p.rtl => unused,
                _ => 0.,
            };
            if first && p.bullet_end > 0 && p.indent < 0. {
                let advance = line
                    .glyphs
                    .iter()
                    .filter(|g| g.byte < p.bullet_end)
                    .map(|g| g.advance)
                    .sum::<f32>();
                for g in &mut line.glyphs {
                    if g.byte >= p.bullet_end {
                        g.x += (-p.indent - advance).max(0.) * if p.rtl { -1. } else { 1. }
                    }
                }
            }
            let indent = if first { p.indent } else { 0. };
            let x = b.x
                + col as f32 * width
                + align
                + if p.rtl {
                    -trailing - indent
                } else {
                    p.margin + indent
                };
            lines.push((i, x, h + ascent, line));
            h += advance;
            first = false;
        }
        h += p.after;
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
    for (i, x, y, line) in lines {
        let mut glyphs = line.glyphs.into_iter().peekable();
        while let Some(first) = glyphs.peek() {
            let span = first.span;
            let mut pb = PathBuilder::new();
            while let Some(g) = glyphs.next_if(|g| g.span == span) {
                let face = g.font.face();
                face.outline_glyph(
                    GlyphId(g.id),
                    &mut Pen(
                        &mut pb,
                        x + g.x,
                        b.y + dy + y + g.y,
                        g.size / face.units_per_em() as f32,
                    ),
                );
            }
            if let Some(path) = pb.finish() {
                s.page.items.push(Item::Shape(Shape {
                    role: PresetPathFill::Normal,
                    rule: FillRule::Winding,
                    path,
                    fill: Some(Fill::Solid(
                        paras[i]
                            .colors
                            .get(span.unwrap_or(0))
                            .copied()
                            .unwrap_or(INK),
                    )),
                    stroke: None,
                }))
            }
        }
    }
    s.paragraphs.extend(paras);
    Ok(())
}
