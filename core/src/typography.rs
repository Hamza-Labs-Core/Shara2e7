use super::*;
use nosos_text::{
    Font, Options, Span, Style,
    ttf_parser::{GlyphId, OutlineBuilder},
};
#[derive(Debug)]
pub struct Paragraph {
    pub text: String,
    pub size: f32,
    pub rtl: bool,
    pub reduction: f32,
    pub level: usize,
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
        ensure!(
            p.text.len() <= 4096 && p.spans.len() <= 256,
            "paragraph limit"
        );
        if p.text.is_empty() {
            h += p.size;
            continue;
        }
        budget.spend(p.text.len() * 32)?;
        let available = (width - p.level as f32 * p.size).max(1.);
        for line in nosos_text::layout(
            &p.text,
            &p.spans,
            Options {
                width: available,
                rtl: Some(p.rtl),
                justify: p.align == "just",
                ..Default::default()
            },
        )
        .map_err(anyhow::Error::msg)?
        {
            budget.glyphs = budget
                .glyphs
                .checked_sub(line.glyphs.len())
                .context("glyph limit")?;
            let size = line.glyphs.iter().fold(p.size, |s, g| s.max(g.size));
            let leading = size * 1.25 * (1. - p.reduction);
            if h + leading > b.h && col + 1 < cols {
                col += 1;
                h = 0.
            }
            let offset = match p.align.as_str() {
                "ctr" | "center" => (available - line.width) / 2.,
                "r" | "right" => available - line.width,
                "l" | "left" => 0.,
                _ if p.rtl => available - line.width,
                _ => 0.,
            };
            let x = b.x + col as f32 * width + offset + if p.rtl { 0. } else { width - available };
            lines.push((i, x, h + size, line));
            h += leading;
        }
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
                    path,
                    fill: Some(Fill::Solid(
                        paras[i].colors.get(span).copied().unwrap_or(INK),
                    )),
                    stroke: None,
                }))
            }
        }
    }
    s.paragraphs.extend(paras);
    Ok(())
}
