// SPDX-License-Identifier: MPL-2.0
//! Draws a slide as shapes and text instead of pixels, for printing and PDF
//! files. A host brings the paper, a [`Surface`], and gets the same slide the
//! raster shows, in slide pixels.
//!
//! Rosoom has the same walk over a page as `rosoom_render::draw_page`. It comes
//! with the way the later Rosoom draws lines and labels, so this one, which
//! draws them as the pinned one does, goes away when that pin moves.
use anyhow::{Result, ensure};
use rosoom_render::LocalText;
use shara2e7_core::{
    Arrow, Box2, Color, Fill, FillRule, Item, LineCap, LineJoin, Path, PathBuilder, Slide, Stroke,
    TextEngine, TextRun, Transform, outline_key, preset, usvg::tiny_skia_path::Rect,
};
use std::collections::HashMap;
use std::sync::Arc;

/// The colour of a shape. Gradients go on past their ends in the last colour.
#[derive(Clone, Debug, PartialEq)]
pub enum Ink {
    Solid(Color),
    Linear {
        start: (f32, f32),
        end: (f32, f32),
        stops: Vec<(f32, Color)>,
    },
    Radial {
        center: (f32, f32),
        radius: f32,
        stops: Vec<(f32, Color)>,
    },
}

/// How a line is drawn. An empty `dash` is a whole line.
#[derive(Clone, Debug, PartialEq)]
pub struct Pen {
    pub width: f32,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter: f32,
    pub dash: Vec<f32>,
    pub dash_offset: f32,
}

impl Pen {
    fn new(width: f32) -> Self {
        Self {
            width,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter: 4.,
            dash: vec![],
            dash_offset: 0.,
        }
    }
}

/// What a slide is drawn on. Every `push` is ended by one `pop`.
pub trait Surface {
    fn push_transform(&mut self, transform: Transform);
    fn push_clip(&mut self, path: &Path, even_odd: bool);
    /// What follows is drawn together and then as a whole this opaque.
    fn push_opacity(&mut self, opacity: f32);
    fn pop(&mut self);
    fn fill(&mut self, path: &Path, ink: &Ink, even_odd: bool);
    fn stroke(&mut self, path: &Path, ink: &Ink, pen: &Pen);
    /// Part of a line of text, in place of its outline.
    fn text(&mut self, run: &TextRun, color: Color);
    /// Keep shaped glyph paths on surfaces without font embedding.
    fn outline_text(&self) -> bool {
        false
    }
    /// Rows of premultiplied red, green, blue and opacity over a rectangle.
    fn pixels(&mut self, rgba: &Arc<[u8]>, size: (u32, u32), bounds: Box2);
}

/// Draw the slide without its paper, which is white. `true` when something
/// could not be drawn.
pub fn draw_slide(
    slide: &Slide,
    surface: &mut dyn Surface,
    cancel: &dyn Fn() -> bool,
) -> Result<bool> {
    let mut walker = Walker {
        on: surface,
        cancel,
        runs: slide.runs.iter().map(|r| (r.outline, r)).collect(),
        partial: slide.truncated,
    };
    walker.items(&slide.page.items, 0)?;
    Ok(walker.partial)
}

/// A pattern or a dash with more parts than this is not worth its file size.
const PARTS: f32 = 16384.;
/// The edge of the picture that a repeated picture is put together to.
const BLOCK: u32 = 1024;

struct Walker<'a> {
    on: &'a mut dyn Surface,
    cancel: &'a dyn Fn() -> bool,
    runs: HashMap<u64, &'a TextRun>,
    partial: bool,
}

impl Walker<'_> {
    fn items(&mut self, items: &[Item], depth: u8) -> Result<()> {
        ensure!(depth <= 64, "transform depth");
        for item in items {
            ensure!(!(self.cancel)(), "cancelled");
            self.item(item, depth)?;
        }
        Ok(())
    }

    fn item(&mut self, item: &Item, depth: u8) -> Result<()> {
        match item {
            Item::Shape(s) => {
                let even_odd = s.rule == FillRule::EvenOdd;
                if let (Some(Fill::Solid(color)), None) = (&s.fill, &s.stroke)
                    && !self.on.outline_text()
                    && let Some(run) = self.runs.get(&outline_key(&s.path))
                {
                    self.on.text(run, *color);
                } else {
                    self.shape(&s.path, s.fill.as_ref(), s.stroke.as_ref(), even_odd);
                }
            }
            Item::Connector { points, stroke } => {
                ensure!(points.len() >= 2, "connector endpoints");
                let mut path = PathBuilder::new();
                path.move_to(points[0].0, points[0].1);
                for &(x, y) in &points[1..] {
                    path.line_to(x, y);
                }
                if let Some(path) = path.finish() {
                    self.shape(&path, None, Some(stroke), false);
                }
            }
            Item::Text(t) => self.items(&LocalText.layout(t)?, depth + 1)?,
            // Slides hold their pictures as pixels.
            Item::Svg(_) => self.partial = true,
            // Hatching stands for a picture that is not in the file.
            Item::Placeholder { bounds, .. } => {
                self.partial = true;
                let hatch = Fill::Hatch {
                    foreground: [176, 185, 196, 255],
                    background: [240, 243, 247, 255],
                };
                for s in preset("rect", *bounds, &[])? {
                    self.shape(&s.path, Some(&hatch), s.stroke.as_ref(), false);
                }
            }
            Item::Group {
                opacity,
                transform,
                clip,
                items,
            } => {
                if *opacity <= 0. || items.is_empty() {
                    return Ok(());
                }
                self.on.push_transform(*transform);
                if *opacity < 1. {
                    self.on.push_opacity(*opacity);
                }
                if let Some(clip) = clip {
                    self.on.push_clip(clip, false);
                }
                let result = self.items(items, depth + 1);
                if clip.is_some() {
                    self.on.pop();
                }
                if *opacity < 1. {
                    self.on.pop();
                }
                self.on.pop();
                result?;
            }
        }
        Ok(())
    }

    fn shape(&mut self, path: &Path, fill: Option<&Fill>, stroke: Option<&Stroke>, even_odd: bool) {
        if let Some(fill) = fill {
            self.fill(path, fill, even_odd);
        }
        let Some(s) = stroke else { return };
        if !(s.width > 0.
            && s.width <= 512.
            && s.dash.len() <= 64
            && s.dash.iter().all(|v| *v >= 0.5 && v.is_finite()))
        {
            self.partial = true;
            return;
        }
        let points = path.points();
        let mut pen = Pen {
            cap: s.cap,
            join: s.join,
            miter: s.miter.clamp(1., 32.),
            ..Pen::new(s.width)
        };
        // Too many dashes become one line, as on the screen. So does a dash
        // without its gap.
        let length: f32 = points.windows(2).map(|p| p[0].distance(p[1])).sum();
        let count = length / s.dash.iter().sum::<f32>() * s.dash.len() as f32;
        let even = !s.dash.is_empty() && s.dash.len().is_multiple_of(2);
        if even && s.dash_offset.is_finite() && length < 100000. && count <= PARTS {
            pen.dash = s.dash.clone();
            pen.dash_offset = s.dash_offset;
        }
        let ink = Ink::Solid(s.color);
        self.on.stroke(path, &ink, &pen);
        self.arrows(path, s, &ink);
    }

    fn arrows(&mut self, path: &Path, s: &Stroke, ink: &Ink) {
        let points = path.points();
        let (Some(&first), Some(&last)) = (points.first(), points.last()) else {
            return;
        };
        for (draw, kind, tip, neighbor) in [
            (
                s.start_arrow,
                s.start_kind,
                first,
                points.iter().find(|&&p| p != first),
            ),
            (
                s.end_arrow,
                s.end_kind,
                last,
                points.iter().rev().find(|&&p| p != last),
            ),
        ] {
            let Some(from) = neighbor.filter(|_| draw) else {
                continue;
            };
            let (sin, cos) = (tip.y - from.y).atan2(tip.x - from.x).sin_cos();
            let size = s.arrow_size.clamp(0.5, 32.) * s.width;
            let at = |x: f32, y: f32| {
                (
                    tip.x + size * (x * cos - y * sin),
                    tip.y + size * (x * sin + y * cos),
                )
            };
            if kind == Arrow::Oval {
                let (x, y) = at(-0.5, 0.);
                if let Some(circle) = PathBuilder::from_circle(x, y, size / 2.) {
                    self.on.fill(&circle, ink, false);
                }
                continue;
            }
            let mut head = PathBuilder::new();
            let (back, side) = (-0.43f32.cos(), 0.43f32.sin());
            let (x, y) = at(back, side);
            head.move_to(x, y);
            head.line_to(tip.x, tip.y);
            let (x, y) = at(back, -side);
            head.line_to(x, y);
            if matches!(kind, Arrow::Diamond | Arrow::Stealth) {
                let (x, y) = at(if kind == Arrow::Diamond { -1.8 } else { -0.65 }, 0.);
                head.line_to(x, y);
            }
            if kind != Arrow::Open {
                head.close();
            }
            let Some(head) = head.finish() else { continue };
            if kind == Arrow::Open {
                self.on.stroke(&head, ink, &Pen::new(s.width));
            } else {
                self.on.fill(&head, ink, false);
            }
        }
    }

    fn fill(&mut self, path: &Path, fill: &Fill, even_odd: bool) {
        let b = path.bounds();
        // A straight line has no inside.
        if b.width() == 0. || b.height() == 0. {
            return;
        }
        match fill {
            Fill::Solid(c) => self.on.fill(path, &Ink::Solid(*c), even_odd),
            Fill::Linear { start, end, stops } => {
                let ink = Ink::Linear {
                    start: *start,
                    end: *end,
                    stops: stops.clone(),
                };
                self.on.fill(path, &ink, even_odd);
            }
            Fill::Radial {
                center,
                radius,
                stops,
            } => {
                let ink = Ink::Radial {
                    center: *center,
                    radius: *radius,
                    stops: stops.clone(),
                };
                self.on.fill(path, &ink, even_odd);
            }
            Fill::Hatch {
                foreground,
                background,
            } => {
                self.on.fill(path, &Ink::Solid(*background), even_odd);
                // The falling lines of an 8 pixel tile, one pixel thick.
                let from = ((b.left() - b.bottom()) / 8.).ceil();
                let to = ((b.right() - b.top()) / 8.).floor();
                if to - from > PARTS {
                    self.partial = true;
                    return;
                }
                let mut lines = PathBuilder::new();
                for i in from as i32..=to as i32 {
                    let x = i as f32 * 8.;
                    lines.move_to(x + b.top(), b.top());
                    lines.line_to(x + b.bottom(), b.bottom());
                }
                let Some(lines) = lines.finish() else { return };
                let pen = Pen::new(std::f32::consts::FRAC_1_SQRT_2);
                self.on.push_clip(path, even_odd);
                self.on.stroke(&lines, &Ink::Solid(*foreground), &pen);
                self.on.pop();
            }
            Fill::Image {
                width,
                height,
                rgba,
                repeat,
            } => {
                let size = (*width, *height);
                let bytes = u64::from(*width) * u64::from(*height) * 4;
                if bytes == 0 || bytes > 4 * 4194304 || rgba.len() as u64 != bytes {
                    self.partial = true;
                    return;
                }
                self.on.push_clip(path, even_odd);
                if *repeat {
                    self.repeat(rgba, size, b);
                } else {
                    let area = Box2::new(b.x(), b.y(), b.width(), b.height());
                    self.on.pixels(rgba, size, area);
                }
                self.on.pop();
            }
        }
    }

    /// Cover an area with a picture at its own size, laid from the origin.
    /// Small pictures are put together first, so that few are drawn.
    fn repeat(&mut self, rgba: &Arc<[u8]>, (w, h): (u32, u32), area: Rect) {
        let (across, down) = ((BLOCK / w).max(1), (BLOCK / h).max(1));
        let (bw, bh) = (w * across, h * down);
        let block: Arc<[u8]> = if across * down == 1 {
            rgba.clone()
        } else {
            let row = w as usize * 4;
            let mut out = Vec::with_capacity(bw as usize * bh as usize * 4);
            for y in 0..bh as usize {
                let from = y % h as usize * row;
                for _ in 0..across {
                    out.extend_from_slice(&rgba[from..from + row]);
                }
            }
            out.into()
        };
        let (fw, fh) = (bw as f32, bh as f32);
        let (x0, x1) = ((area.left() / fw).floor(), (area.right() / fw).ceil());
        let (y0, y1) = ((area.top() / fh).floor(), (area.bottom() / fh).ceil());
        if (x1 - x0) * (y1 - y0) > 1024. {
            self.partial = true;
            return;
        }
        for y in y0 as i32..y1 as i32 {
            for x in x0 as i32..x1 as i32 {
                let at = Box2::new(x as f32 * fw, y as f32 * fh, fw, fh);
                self.on.pixels(&block, (bw, bh), at);
            }
        }
    }
}
