// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::f32::consts::{FRAC_PI_2, TAU};
type Point = (f32, f32);
const INK: Color = [38, 52, 72, 255];

fn polygon(slide: &mut Slide, points: &[Point], color: Color) {
    let mut p = PathBuilder::new();
    for (i, &(x, y)) in points.iter().enumerate() {
        if i == 0 {
            p.move_to(x, y)
        } else {
            p.line_to(x, y)
        }
    }
    p.close();
    if let Some(path) = p.finish() {
        slide.page.items.push(Item::Shape(Shape {
            path,
            role: PresetPathFill::Normal,
            rule: FillRule::Winding,
            fill: Some(Fill::Solid(color)),
            stroke: None,
        }))
    }
}
fn rect(s: &mut Slide, x: f32, y: f32, w: f32, h: f32, color: Color) {
    polygon(s, &[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], color)
}
fn line(s: &mut Slide, a: Point, b: Point, width: f32, color: Color) {
    s.page.items.push(Item::Connector {
        points: vec![a, b],
        stroke: Stroke {
            width,
            color,
            ..Default::default()
        },
    })
}
fn number_label(v: f64) -> String {
    if v.abs() >= 1e6 || v != 0. && v.abs() < 0.01 {
        format!("{v:.1e}")
    } else {
        format!("{v:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .to_owned()
    }
}

impl Chart {
    pub(crate) fn draw(&self, s: &mut Slide, b: Box2, budget: &mut Budget) -> Result<()> {
        let n = self.categories.len();
        let count = self.series.len();
        budget.spend(self.bytes() + n * count * 512)?;
        let font = (b.h / 24.).min(b.w / 35.).clamp(1., 36.);
        let mut labels = Vec::new();
        let mut label = |x: f32, y: f32, w: f32, size: f32, text: &str| {
            if !text.is_empty() && labels.len() < 256 {
                labels.push((
                    Box2::new(x - w / 2., y - size, w, size * 2.),
                    size,
                    text.chars().take(128).collect::<String>(),
                ))
            }
        };
        rect(s, b.x, b.y, b.w, b.h, [255; 4]);
        let center = b.x + b.w / 2.;
        label(
            center,
            b.y + font * 1.4,
            b.w * 0.95,
            font * 1.4,
            &self.title,
        );
        let top = b.y + font * 3.;
        let bottom = b.y + b.h - font * if self.legend { 5. } else { 3. };
        let h = bottom - top;
        if h <= 0. {
            return Ok(());
        }
        let pie = matches!(self.kind, Kind::Pie | Kind::Doughnut);
        let slice = |i| self.slices.get(i).copied().unwrap_or_else(|| accent(i));
        let order = |i: usize, len: usize| if self.rtl { len - 1 - i } else { i };
        if self.legend {
            let len = (if pie { n } else { count }).min(12);
            let slot = b.w / len as f32;
            for i in 0..len {
                let x = b.x + slot * order(i, len) as f32;
                let y = b.y + b.h - font * 1.2;
                let (name, color) = if pie {
                    (&self.categories[i], slice(i))
                } else {
                    (&self.series[i].name, self.series[i].color)
                };
                rect(
                    s,
                    x + if self.rtl { slot - font } else { font * 0.3 },
                    y - font * 0.35,
                    font * 0.7,
                    font * 0.7,
                    color,
                );
                label(x + slot / 2., y, (slot - font * 2.).max(1.), font, name)
            }
        }
        if pie {
            let rings = if self.kind == Kind::Pie { 1 } else { count };
            let radius = (b.w * 0.45).min(h / 2.);
            let cy = top + h / 2.;
            for (j, series) in self.series.iter().take(rings).enumerate() {
                let total = series.values.iter().map(|v| v.abs()).sum::<f64>();
                if total == 0. {
                    continue;
                }
                let mut angle = -FRAC_PI_2;
                let width = if self.kind == Kind::Pie {
                    radius
                } else {
                    radius * 0.5 / rings as f32
                };
                let outer = radius - j as f32 * width;
                for (i, v) in series.values.iter().enumerate() {
                    if *v == 0. {
                        continue;
                    }
                    let span = TAU * (v.abs() / total) as f32;
                    let steps = ((span * 30.).ceil() as usize).max(1);
                    let point = |r: f32, a: f32| (center + r * a.cos(), cy + r * a.sin());
                    let arc = |k: usize| angle + span * k as f32 / steps as f32;
                    let points = (0..=steps)
                        .map(|k| point(outer, arc(k)))
                        .chain((0..=steps).rev().map(|k| point(outer - width, arc(k))))
                        .collect::<Vec<_>>();
                    polygon(s, &points, slice(i));
                    if self.labels {
                        let (x, y) = point(outer - width * 0.4, angle + span / 2.);
                        label(x, y, font * 5., font, &number_label(*v))
                    }
                    angle += span;
                }
            }
        } else {
            let bar = self.kind == Kind::Bar;
            let scatter = self.kind == Kind::Scatter;
            let stacked = self.stacked && !scatter;
            let left = b.x + b.w * if self.rtl { 0.05 } else { 0.17 };
            let w = b.w * 0.78;
            let side = if self.rtl {
                left + w + b.w * 0.08
            } else {
                left - b.w * 0.08
            };
            let totals: Vec<f64> = (0..n)
                .map(|i| self.series.iter().map(|r| r.values[i].abs()).sum())
                .collect();
            let value = |v: f64, i: usize| {
                if stacked && self.percent && totals[i] > 0. {
                    100. * v / totals[i]
                } else {
                    v
                }
            };
            let mut low = 0f64;
            let mut high = 0f64;
            for i in 0..n {
                let mut signs = [0.; 2];
                for r in &self.series {
                    let v = value(r.values[i], i);
                    let sum = &mut signs[usize::from(v >= 0.)];
                    *sum = if stacked { *sum + v } else { v };
                    low = low.min(*sum);
                    high = high.max(*sum)
                }
            }
            if low == high {
                high = 1.
            }
            let scale = |v: f64| ((v - low) / (high - low)) as f32;
            let x = |u: f32| left + w * if self.rtl { 1. - u } else { u };
            let y = |v: f64| bottom - h * scale(v);
            let nums: Vec<f64> = self
                .categories
                .iter()
                .map(|c| c.parse().unwrap_or(0.))
                .collect();
            let min = nums.iter().copied().fold(f64::INFINITY, f64::min);
            let max = nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let pos = |i: usize| {
                if scatter && min < max {
                    0.04 + 0.92 * ((nums[i] - min) / (max - min)) as f32
                } else {
                    (i as f32 + 0.5) / n as f32
                }
            };
            for i in 0..=4 {
                let u = i as f32 / 4.;
                let text = number_label(low + (high - low) * f64::from(u));
                let grid = [216, 223, 233, 255];
                if bar {
                    line(s, (x(u), top), (x(u), bottom), 1., grid);
                    label(x(u), bottom + font, font * 5., font, &text)
                } else {
                    let y = bottom - u * h;
                    line(s, (left, y), (left + w, y), 1., grid);
                    label(side, y, b.w * 0.15, font, &text)
                }
            }
            let step = (if bar { h } else { w }) / n as f32;
            for i in (0..n).step_by(n.div_ceil(10)) {
                if bar {
                    label(
                        side,
                        top + h * pos(i),
                        b.w * 0.15,
                        font,
                        &self.categories[i],
                    )
                } else {
                    label(
                        x(pos(i)),
                        bottom + font,
                        step.max(w / 10.),
                        font,
                        &self.categories[i],
                    )
                }
            }
            label(
                center,
                bottom + 2.2 * font,
                w,
                font,
                &self.axes[usize::from(bar)],
            );
            label(
                side,
                top - font,
                b.w * 0.2,
                font,
                &self.axes[usize::from(!bar)],
            );
            let mut bases = vec![[0.; 2]; n];
            for (j, r) in self.series.iter().enumerate() {
                let mut previous: Option<(Point, Point)> = None;
                for (i, &raw) in r.values.iter().enumerate() {
                    let v = value(raw, i);
                    let base = &mut bases[i][usize::from(v >= 0.)];
                    let end = *base + v;
                    let mut point = (x(pos(i)), y(end));
                    let width = step * 0.74 / if stacked { 1. } else { count as f32 };
                    let shift = if stacked {
                        0.
                    } else {
                        (order(j, count) as f32 + 0.5 - count as f32 / 2.) * width
                    };
                    match self.kind {
                        Kind::Bar => {
                            point = (x(scale(end)), top + pos(i) * h + shift);
                            let origin = x(scale(*base));
                            rect(
                                s,
                                origin,
                                point.1 - width / 2.,
                                point.0 - origin,
                                width,
                                r.color,
                            )
                        }
                        Kind::Column => {
                            point.0 += shift;
                            rect(
                                s,
                                point.0 - width / 2.,
                                point.1,
                                width,
                                y(*base) - point.1,
                                r.color,
                            )
                        }
                        Kind::Area => {
                            if let Some((start, under)) = previous {
                                polygon(s, &[under, start, point, (point.0, y(*base))], r.color)
                            }
                        }
                        _ => {
                            if !scatter && let Some((start, _)) = previous {
                                line(s, start, point, font * 0.16, r.color)
                            }
                            let d = font * 0.38;
                            rect(s, point.0 - d / 2., point.1 - d / 2., d, d, r.color)
                        }
                    }
                    previous = Some((point, (point.0, y(*base))));
                    if stacked {
                        *base = end
                    }
                    if self.labels {
                        label(
                            point.0,
                            point.1 - font * 0.7,
                            font * 5.,
                            font * 0.84,
                            &number_label(raw),
                        )
                    }
                }
            }
        }
        for (bounds, size, text) in labels {
            let mut p = Paragraph::new(size, self.rtl || arabic(&text));
            p.align = "center".into();
            p.push(
                &text,
                fonts::resolve("Arial", size > font, false),
                size,
                INK,
                0,
            );
            typography::layout(s, bounds, vec![p], 1usize, "middle", budget)?;
        }
        Ok(())
    }
}
