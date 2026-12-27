// SPDX-License-Identifier: MPL-2.0
//! CPU rendering at the slide aspect ratio.
mod page;
use anyhow::{Result, ensure};
pub use page::{Ink, Pen, Surface, draw_slide};
pub use rosoom_render::{FontRegistry, sk::Pixmap};
use shara2e7_core::{Fill, Item, Page, Path, Slide, Stroke, Transform, max_scale};

const MAX_RENDER_WORK: f64 = 240_000_000.0;
const MAX_SINGLE_ITEM_WORK: f64 = 80_000_000.0;

pub fn render(slide: &Slide, long_edge: u32) -> Result<Pixmap> {
    render_cancellable(slide, long_edge, &|| false)
}

pub fn render_cancellable(
    slide: &Slide,
    long_edge: u32,
    cancel: &dyn Fn() -> bool,
) -> Result<Pixmap> {
    let p = &slide.page;
    let scale = long_edge as f32 / p.width.max(p.height);
    let dim = |v: f32| (v * scale).round().max(1.) as u32;
    let (w, h) = (dim(p.width), dim(p.height));
    let scale = (w as f32 / p.width).min(h as f32 / p.height);
    let tr = Transform::from_row(
        scale,
        0.,
        0.,
        scale,
        (w as f32 - scale * p.width) / 2.,
        (h as f32 - scale * p.height) / 2.,
    );
    preflight(p, w, h, tr, cancel)?;
    let preview = rosoom_render::viewport_report(p, w, h, tr, &rosoom_render::LocalText, cancel)?;
    ensure!(!preview.partial, "render work limit");
    Ok(preview.pixmap)
}

/// Render both endpoints at the same interpolated object geometry, then
/// mix premultiplied pixels. Unmatched objects and paper cross-fade.
pub fn morph(from: &Slide, to: &Slide, progress: f32, edge: u32) -> Result<Pixmap> {
    let p = progress.clamp(0., 1.);
    let mut left = render(&from.morph_towards(to, p), edge)?;
    let right = render(&to.morph_towards(from, 1. - p), edge)?;
    ensure!(
        left.width() == right.width() && left.height() == right.height(),
        "slide size changed"
    );
    for (a, b) in left.data_mut().iter_mut().zip(right.data()) {
        *a = (*a as f32 * (1. - p) + *b as f32 * p).round() as u8;
    }
    Ok(left)
}

pub fn thumbnail(slide: &Slide) -> Result<Pixmap> {
    render(slide, 192)
}

struct Preflight<'a> {
    w: f32,
    h: f32,
    remaining: f64,
    cancel: &'a dyn Fn() -> bool,
}

impl Preflight<'_> {
    fn charge(&mut self, cost: f64) -> Result<()> {
        ensure!(cost.is_finite(), "invalid render cost");
        self.remaining -= cost;
        ensure!(self.remaining >= 0.0, "render work limit");
        Ok(())
    }

    fn visible(
        &self,
        b: shara2e7_core::usvg::tiny_skia_path::Rect,
        pad: f32,
    ) -> Option<shara2e7_core::usvg::tiny_skia_path::Rect> {
        shara2e7_core::usvg::tiny_skia_path::Rect::from_ltrb(
            (b.left() - pad).max(0.0),
            (b.top() - pad).max(0.0),
            (b.right() + pad).min(self.w),
            (b.bottom() + pad).min(self.h),
        )
        .filter(|r| r.width() > 0.0 && r.height() > 0.0)
    }

    fn walk(&mut self, items: &[Item], tr: Transform, depth: u8) -> Result<()> {
        ensure!(depth <= 16 && tr.is_valid(), "transform depth");
        let canvas_area = f64::from(self.w) * f64::from(self.h);
        for item in items {
            ensure!(!(self.cancel)(), "cancelled");
            match item {
                Item::Group {
                    items,
                    transform,
                    clip,
                    opacity,
                } => {
                    if *opacity <= 0.0 {
                        continue;
                    }
                    if *opacity < 1.0 {
                        self.charge(canvas_area)?;
                    }
                    if clip.is_some() {
                        self.charge(canvas_area)?;
                    }
                    let next = tr.pre_concat(*transform);
                    self.walk(items, next, depth + 1)?;
                }
                Item::Placeholder { bounds, .. } => {
                    if let Some(rect) = shara2e7_core::usvg::tiny_skia_path::Rect::from_xywh(
                        bounds.x, bounds.y, bounds.w, bounds.h,
                    )
                    .and_then(|r| r.transform(tr))
                        && let Some(vis) = self.visible(rect, 0.0)
                    {
                        let area = f64::from(vis.width().ceil()) * f64::from(vis.height().ceil());
                        self.charge(area * 3.0)?;
                    }
                }
                Item::Shape(sh) => {
                    self.charge_path(&sh.path, sh.fill.as_ref(), sh.stroke.as_ref(), tr)?;
                }
                Item::Connector { points, stroke } => {
                    if points.len() < 2 {
                        continue;
                    }
                    let mut pb = shara2e7_core::PathBuilder::new();
                    pb.move_to(points[0].0, points[0].1);
                    for &(x, y) in &points[1..] {
                        pb.line_to(x, y);
                    }
                    if let Some(path) = pb.finish() {
                        self.charge_path(&path, None, Some(stroke), tr)?;
                    }
                }
                Item::Text(_) | Item::Svg(_) => {
                    self.charge(1000.0)?;
                }
            }
        }
        Ok(())
    }

    fn charge_path(
        &mut self,
        path: &Path,
        fill: Option<&Fill>,
        stroke: Option<&Stroke>,
        tr: Transform,
    ) -> Result<()> {
        let Some(bounds) = path.bounds().transform(tr) else {
            return Ok(());
        };
        let scale = max_scale(tr);
        let stroke_w = stroke.map_or(0.0, |s| (s.width * scale).max(1.0));
        let pad = stroke.map_or(0.0, |s| {
            let arrow = if s.start_arrow || s.end_arrow {
                stroke_w * s.arrow_size.clamp(0.5, 32.0)
            } else {
                stroke_w / 2.0
            };
            arrow.max(stroke_w * s.miter.clamp(1.0, 32.0) / 2.0)
        });
        let Some(vis) = self.visible(bounds, pad) else {
            return Ok(());
        };
        let vis_area = f64::from(vis.width().ceil()) * f64::from(vis.height().ceil());
        let vis_h = f64::from(vis.height().max(1.0));

        // 1. Charge shader cost (images and multi-stop gradients cost multiples of solid fills).
        let mut item_cost = 0.0;
        if let Some(f) = fill {
            let shader_mult = match f {
                Fill::Solid(_) => 1.0,
                Fill::Hatch { .. } => 3.0,
                Fill::Linear { stops, .. } | Fill::Radial { stops, .. } => {
                    2.0 + stops.len() as f64 * 0.25
                }
                Fill::Image { .. } => 12.0,
            };
            item_cost += vis_area * shader_mult;
        }

        // 2. Charge scanline edge complexity for filled and stroked paths.
        let mut sum_dy = 0.0f64;
        let mut sum_len = 0.0f64;
        let mut segs = 0u64;
        let mut start = shara2e7_core::usvg::tiny_skia_path::Point::default();
        let mut prev = start;
        let clamp_y = |y: f32| y.clamp(-stroke_w, self.h + stroke_w);
        let clamp_x = |x: f32| x.clamp(-stroke_w, self.w + stroke_w);

        use shara2e7_core::usvg::tiny_skia_path::PathSegment::*;
        for (idx, seg) in path.segments().enumerate() {
            if idx & 255 == 0 {
                ensure!(!(self.cancel)(), "cancelled");
            }
            let mut step = |p: shara2e7_core::usvg::tiny_skia_path::Point, curve_mult: f64| {
                let mut a = prev;
                let mut b = p;
                prev = p;
                tr.map_point(&mut a);
                tr.map_point(&mut b);
                let dy = f64::from((clamp_y(b.y) - clamp_y(a.y)).abs());
                let dx = f64::from((clamp_x(b.x) - clamp_x(a.x)).abs());
                sum_dy += dy * curve_mult;
                sum_len += dx.hypot(dy);
                segs += 1;
            };
            match seg {
                MoveTo(p) => {
                    start = p;
                    prev = p;
                }
                LineTo(p) => step(p, 1.0),
                QuadTo(a, b) => {
                    step(a, 1.5);
                    step(b, 1.5);
                }
                CubicTo(a, b, c) => {
                    step(a, 1.5);
                    step(b, 1.5);
                    step(c, 1.5);
                }
                Close => step(start, 1.0),
            }
        }

        if fill.is_some() && sum_dy > 0.0 {
            let avg_edges = sum_dy / vis_h;
            item_cost += sum_dy * (4.0 + avg_edges.sqrt());
        }
        if stroke.is_some() {
            let sw = f64::from(stroke_w);
            let stroke_dy = sum_dy * 2.0 + segs as f64 * sw * 2.0;
            let avg_stroke_edges = stroke_dy / vis_h;
            let outline_cost = sum_len * sw + segs as f64 * sw * sw;
            item_cost += outline_cost + stroke_dy * (4.0 + avg_stroke_edges.sqrt());
        }

        ensure!(
            item_cost <= MAX_SINGLE_ITEM_WORK,
            "single item render limit"
        );
        self.charge(item_cost)
    }
}

fn preflight(p: &Page, w: u32, h: u32, tr: Transform, cancel: &dyn Fn() -> bool) -> Result<()> {
    ensure!(!cancel(), "cancelled");
    let mut pf = Preflight {
        w: w as f32,
        h: h as f32,
        remaining: MAX_RENDER_WORK,
        cancel,
    };
    pf.walk(&p.items, tr, 0)
}
