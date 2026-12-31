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

/// Words on a chart, laid out when all of its marks are there.
#[derive(Default)]
struct Labels(Vec<(Box2, f32, String, Color)>);
impl Labels {
    fn add(&mut self, x: f32, y: f32, w: f32, size: f32, text: &str) {
        self.tinted(x, y, w, size, text, INK)
    }
    fn tinted(&mut self, x: f32, y: f32, w: f32, size: f32, text: &str, color: Color) {
        if !text.is_empty() && self.0.len() < 256 {
            self.0.push((
                Box2::new(x - w / 2., y - size, w, size * 2.),
                size,
                text.chars().take(128).collect::<String>(),
                color,
            ))
        }
    }
}

/// The part of a chart between its title and its legend.
#[derive(Clone, Copy)]
struct Plot {
    b: Box2,
    top: f32,
    bottom: f32,
    font: f32,
}

/// The lowest and the highest value of an axis, which always has zero on it.
#[derive(Clone, Copy)]
struct Range {
    low: f64,
    high: f64,
}
impl Range {
    fn of(values: impl IntoIterator<Item = f64>) -> Self {
        let (mut low, mut high) = (0f64, 0f64);
        for v in values {
            low = low.min(v);
            high = high.max(v);
        }
        if low == high {
            high = 1.
        }
        Self { low, high }
    }
    fn at(self, v: f64) -> f32 {
        ((v - self.low) / (self.high - self.low)) as f32
    }
    fn tick(self, i: usize) -> f64 {
        self.low + (self.high - self.low) * i as f64 / 4.
    }
}

/// Dark or light words, whichever can be read on this color.
fn readable([r, g, b, _]: Color) -> Color {
    let light = |v: u8| {
        let v = f32::from(v) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let level = |[r, g, b]: [u8; 3]| 0.2126 * light(r) + 0.7152 * light(g) + 0.0722 * light(b);
    let (under, ink) = (level([r, g, b]), level([INK[0], INK[1], INK[2]]));
    let dark = (under + 0.05) / (ink + 0.05);
    if dark >= 1.05 / (under + 0.05) {
        INK
    } else {
        [255; 4]
    }
}

/// Share an area out in tiles that are as square as they can be. The tiles
/// come back with the numbers of their values.
fn tiles(values: &[f64], area: Box2) -> Vec<(usize, Box2)> {
    let total: f64 = values.iter().map(|v| v.abs()).sum();
    if !total.is_finite() || total <= 0. || area.w <= 0. || area.h <= 0. {
        return vec![];
    }
    let mut items: Vec<(usize, f32)> = values
        .iter()
        .enumerate()
        .map(|(i, v)| (i, (v.abs() / total) as f32 * area.w * area.h))
        .filter(|(_, size)| *size > 0.)
        .collect();
    items.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut out = Vec::with_capacity(items.len());
    let mut left = area;
    let mut from = 0;
    while from < items.len() && left.w > 0. && left.h > 0. {
        let short = left.w.min(left.h);
        // The longest side of a tile against its shortest one, at worst.
        let worst = |sum: f32, largest: f32, smallest: f32| {
            let depth = sum / short;
            (largest / depth / depth).max(depth * depth / smallest)
        };
        let largest = items[from].1;
        let mut sum = largest;
        let mut to = from + 1;
        let mut ratio = worst(sum, largest, largest);
        while let Some(&(_, next)) = items.get(to) {
            let with = worst(sum + next, largest, next);
            if with > ratio {
                break;
            }
            (sum, ratio) = (sum + next, with);
            to += 1;
        }
        let wide = left.w >= left.h;
        let depth = sum / short;
        // What is left is too small to see beside the others.
        if !depth.is_finite() || depth <= 0. {
            break;
        }
        let mut along = 0.;
        for &(i, size) in &items[from..to] {
            let length = (size / depth).min(short);
            out.push((
                i,
                if wide {
                    Box2::new(left.x, left.y + along, depth, length)
                } else {
                    Box2::new(left.x + along, left.y, length, depth)
                },
            ));
            along += length;
        }
        left = if wide {
            Box2::new(left.x + depth, left.y, left.w - depth, left.h)
        } else {
            Box2::new(left.x, left.y + depth, left.w, left.h - depth)
        };
        from = to;
    }
    out
}

impl Chart {
    pub(crate) fn draw(&self, s: &mut Slide, b: Box2, budget: &mut Budget) -> Result<()> {
        budget.spend(self.bytes() + self.categories.len() * self.series.len() * 512)?;
        let font = (b.h / 24.).min(b.w / 35.).clamp(1., 36.);
        let mut labels = Labels::default();
        rect(s, b.x, b.y, b.w, b.h, [255; 4]);
        labels.add(
            b.x + b.w / 2.,
            b.y + font * 1.4,
            b.w * 0.95,
            font * 1.4,
            &self.title,
        );
        let plot = Plot {
            b,
            top: b.y + font * 3.,
            bottom: b.y + b.h - font * if self.legend { 5. } else { 3. },
            font,
        };
        if plot.bottom <= plot.top {
            return Ok(());
        }
        if self.legend {
            self.legend(s, &mut labels, plot);
        }
        match self.kind {
            Kind::Pie | Kind::Doughnut => self.rings(s, &mut labels, plot),
            Kind::Waterfall => self.waterfall(s, &mut labels, plot),
            Kind::Funnel => self.funnel(s, &mut labels, plot),
            Kind::Treemap => self.treemap(s, &mut labels, plot),
            _ => self.graph(s, &mut labels, plot),
        }
        for (bounds, size, text, color) in labels.0 {
            let mut p = Paragraph::new(size, self.rtl || arabic(&text));
            p.align = "center".into();
            p.push(
                &text,
                fonts::resolve("Arial", size > font, false),
                size,
                color,
                0,
            );
            typography::layout(s, bounds, vec![p], 1usize, "middle", budget)?;
        }
        Ok(())
    }

    fn place(&self, i: usize, len: usize) -> usize {
        if self.rtl { len - 1 - i } else { i }
    }

    fn legend(&self, s: &mut Slide, labels: &mut Labels, Plot { b, font, .. }: Plot) {
        let entries: Vec<(&str, Color)> = match self.kind {
            Kind::Pie | Kind::Doughnut | Kind::Treemap => self
                .categories
                .iter()
                .enumerate()
                .map(|(i, name)| (name.as_str(), self.slice(i)))
                .collect(),
            Kind::Waterfall => {
                let names = if self.rtl {
                    ["زيادة", "نقصان", "الإجمالي"]
                } else {
                    ["Increase", "Decrease", "Total"]
                };
                let colors = [self.series[0].color, modern::FALL, modern::TOTAL];
                let shown = if self.totals.is_empty() { 2 } else { 3 };
                names.into_iter().zip(colors).take(shown).collect()
            }
            Kind::Funnel => vec![(self.series[0].name.as_str(), self.series[0].color)],
            _ => self
                .series
                .iter()
                .map(|s| (s.name.as_str(), s.color))
                .collect(),
        };
        let len = entries.len().min(12);
        let slot = b.w / len as f32;
        for (i, (name, color)) in entries.into_iter().take(len).enumerate() {
            let x = b.x + slot * self.place(i, len) as f32;
            let y = b.y + b.h - font * 1.2;
            rect(
                s,
                x + if self.rtl { slot - font } else { font * 0.3 },
                y - font * 0.35,
                font * 0.7,
                font * 0.7,
                color,
            );
            labels.add(x + slot / 2., y, (slot - font * 2.).max(1.), font, name)
        }
    }

    fn rings(&self, s: &mut Slide, labels: &mut Labels, plot: Plot) {
        let Plot {
            b,
            top,
            bottom,
            font,
        } = plot;
        let (h, center) = (bottom - top, b.x + b.w / 2.);
        let rings = if self.kind == Kind::Pie {
            1
        } else {
            self.series.len()
        };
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
                polygon(s, &points, self.slice(i));
                if self.labels {
                    let (x, y) = point(outer - width * 0.4, angle + span / 2.);
                    labels.add(x, y, font * 5., font, &number_label(*v))
                }
                angle += span;
            }
        }
    }

    /// Columns, bars, lines, areas and points, alone or beside each other,
    /// on one pair of axes or on two.
    fn graph(&self, s: &mut Slide, labels: &mut Labels, plot: Plot) {
        let Plot {
            b,
            mut top,
            bottom,
            font,
        } = plot;
        let n = self.categories.len();
        let mut groups = self.groups();
        // An area of the second axis would hide the columns and lines of the first.
        groups.sort_by_key(|g| g.depth());
        let lies = |second: bool| {
            groups
                .iter()
                .any(|g| g.second == second && g.kind == Kind::Bar)
        };
        let second = groups.iter().any(|g| g.second);
        // Bars beside something that stands: the categories run both ways.
        let across = second && lies(false) != lies(true);
        if second && (across || lies(true)) {
            top += font * 2.4;
        }
        let h = bottom - top;
        if h <= 0. {
            return;
        }
        let scatter = self.kind == Kind::Scatter;
        let left = b.x + b.w * if self.rtl && !second { 0.05 } else { 0.17 };
        let w = b.w * if second { 0.66 } else { 0.78 };
        // The first value axis is where reading begins, the second opposite.
        let side = |second: bool| {
            if self.rtl != second {
                left + w + b.w * 0.08
            } else {
                left - b.w * 0.08
            }
        };
        let totals: Vec<Vec<f64>> = groups
            .iter()
            .map(|g| {
                (0..n)
                    .map(|i| {
                        g.series
                            .iter()
                            .map(|j| self.series[*j].values[i].abs())
                            .sum()
                    })
                    .collect()
            })
            .collect();
        let value = |v: f64, i: usize, g: usize| {
            let total = totals[g][i];
            if self.percent && total > 0. && self.stacks(groups[g].kind) {
                100. * v / total
            } else {
                v
            }
        };
        let ranges = [false, true].map(|second| {
            let mut ends = vec![];
            for (at, group) in groups
                .iter()
                .enumerate()
                .filter(|(_, g)| g.second == second)
            {
                let stacked = self.stacks(group.kind);
                for (i, _) in self.categories.iter().enumerate() {
                    let mut signs = [0.; 2];
                    for j in &group.series {
                        let v = value(self.series[*j].values[i], i, at);
                        let sum = &mut signs[usize::from(v >= 0.)];
                        *sum = if stacked { *sum + v } else { v };
                        ends.push(*sum);
                    }
                }
            }
            Range::of(ends)
        });
        let x = |u: f32| left + w * if self.rtl { 1. - u } else { u };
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
        for own in [false, true].into_iter().take(1 + usize::from(second)) {
            let (bar, range) = (lies(own), ranges[usize::from(own)]);
            let level = if own { top - font } else { bottom + font };
            for i in 0..=4 {
                let u = i as f32 / 4.;
                let text = number_label(range.tick(i));
                let grid = [216, 223, 233, 255];
                if bar {
                    if !own {
                        line(s, (x(u), top), (x(u), bottom), 1., grid);
                    }
                    labels.add(x(u), level, font * 5., font, &text)
                } else {
                    let y = bottom - u * h;
                    if !own {
                        line(s, (left, y), (left + w, y), 1., grid);
                    }
                    labels.add(side(own), y, b.w * 0.15, font, &text)
                }
            }
            if !own || across {
                let step = (if bar { h } else { w }) / n as f32;
                for i in (0..n).step_by(n.div_ceil(10)) {
                    let name = &self.categories[i];
                    if bar {
                        labels.add(side(own), top + h * pos(i), b.w * 0.15, font, name)
                    } else {
                        labels.add(x(pos(i)), level, step.max(w / 10.), font, name)
                    }
                }
            }
            let center = b.x + b.w / 2.;
            let [across_title, up_title] = match (own, bar) {
                (false, false) => [&self.axes[0], &self.axes[1]],
                (false, true) => [&self.axes[1], &self.axes[0]],
                (true, false) => [&self.axes[0], &self.second_axis],
                (true, true) => [&self.second_axis, &self.axes[0]],
            };
            if !own {
                labels.add(center, bottom + 2.2 * font, w, font, across_title);
                labels.add(side(own), top - font, b.w * 0.2, font, up_title);
            } else if bar {
                labels.add(center, top - 2.2 * font, w, font, across_title);
            } else {
                labels.add(side(own), top - font, b.w * 0.2, font, up_title);
            }
        }
        for (at, group) in groups.iter().enumerate() {
            let range = ranges[usize::from(group.second)];
            let y = |v: f64| bottom - h * range.at(v);
            let stacked = self.stacks(group.kind);
            // Bars of both axes stand side by side, for one could hide the other. A stack
            // is as one bar.
            let cluster: Vec<usize> = if stacked {
                let same = |i: &usize| groups[*i].kind == group.kind;
                (0..groups.len()).filter(same).collect()
            } else {
                let same = |i: &usize| self.kind_of(*i) == group.kind;
                (0..self.series.len()).filter(same).collect()
            };
            let count = cluster.len().max(1);
            let step = (if group.kind == Kind::Bar { h } else { w }) / n as f32;
            let width = step * 0.74 / count as f32;
            let mut bases = vec![[0.; 2]; n];
            for (j, r) in group.series.iter().map(|i| (*i, &self.series[*i])) {
                let bar = if stacked { at } else { j };
                let slot = cluster.iter().position(|i| *i == bar).unwrap_or(0);
                let shift = (self.place(slot, count) as f32 + 0.5 - count as f32 / 2.) * width;
                let mut previous: Option<(Point, Point)> = None;
                for (i, &raw) in r.values.iter().enumerate() {
                    let v = value(raw, i, at);
                    let base = &mut bases[i][usize::from(v >= 0.)];
                    let end = *base + v;
                    let mut point = (x(pos(i)), y(end));
                    match group.kind {
                        Kind::Bar => {
                            point = (x(range.at(end)), top + pos(i) * h + shift);
                            let origin = x(range.at(*base));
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
                        labels.add(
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
    }

    fn waterfall(&self, s: &mut Slide, labels: &mut Labels, plot: Plot) {
        let Plot {
            b,
            top,
            bottom,
            font,
        } = plot;
        let series = &self.series[0];
        let n = self.categories.len();
        let steps = modern::steps(&series.values, &self.totals);
        let range = Range::of(steps.iter().flat_map(|(from, to)| [*from, *to]));
        let (h, w) = (bottom - top, b.w * 0.78);
        let left = b.x + b.w * if self.rtl { 0.05 } else { 0.17 };
        let side = if self.rtl {
            left + w + b.w * 0.08
        } else {
            left - b.w * 0.08
        };
        let y = |v: f64| bottom - h * range.at(v);
        for i in 0..=4 {
            let v = range.tick(i);
            line(s, (left, y(v)), (left + w, y(v)), 1., [216, 223, 233, 255]);
            labels.add(side, y(v), b.w * 0.15, font, &number_label(v));
        }
        let step = w / n as f32;
        let width = step * 0.68;
        let start = |i: usize| left + step * (self.place(i, n) as f32 + 0.5) - width / 2.;
        for (i, &(from, to)) in steps.iter().enumerate() {
            let (above, below) = (y(from.max(to)), y(from.min(to)));
            let color = if self.totals.contains(&i) {
                modern::TOTAL
            } else if series.values[i] < 0. {
                modern::FALL
            } else {
                series.color
            };
            // A value of nothing still leaves a mark to connect.
            rect(s, start(i), above, width, (below - above).max(1.), color);
            if self.connectors && i + 1 < n {
                let (here, next) = (start(i), start(i + 1));
                let ends = if here < next {
                    (here + width, next)
                } else {
                    (here, next + width)
                };
                line(
                    s,
                    (ends.0, y(to)),
                    (ends.1, y(to)),
                    (font * 0.08).max(1.),
                    [120, 132, 150, 255],
                );
            }
            if i.is_multiple_of(n.div_ceil(10)) {
                labels.add(
                    start(i) + width / 2.,
                    bottom + font,
                    step.max(w / 10.),
                    font,
                    &self.categories[i],
                );
            }
            if self.labels {
                labels.add(
                    start(i) + width / 2.,
                    above - font * 0.7,
                    font * 5.,
                    font * 0.84,
                    &number_label(series.values[i]),
                );
            }
        }
        labels.add(b.x + b.w / 2., bottom + 2.2 * font, w, font, &self.axes[0]);
        labels.add(side, top - font, b.w * 0.2, font, &self.axes[1]);
    }

    fn funnel(&self, s: &mut Slide, labels: &mut Labels, plot: Plot) {
        let Plot {
            b,
            top,
            bottom,
            font,
        } = plot;
        let series = &self.series[0];
        let n = self.categories.len();
        let widest = series.values.iter().fold(0f64, |a, v| a.max(v.abs()));
        let w = b.w * 0.76;
        let left = b.x + b.w * if self.rtl { 0.04 } else { 0.2 };
        let side = if self.rtl {
            left + w + b.w * 0.1
        } else {
            left - b.w * 0.1
        };
        let step = (bottom - top) / n as f32;
        for (i, v) in series.values.iter().enumerate() {
            let share = if widest > 0. {
                (v.abs() / widest) as f32
            } else {
                0.
            };
            let width = (w * share).max(1.);
            let y = top + step * (i as f32 + 0.5);
            let height = step * 0.94;
            rect(
                s,
                left + (w - width) / 2.,
                y - height / 2.,
                width,
                height,
                series.color,
            );
            if i.is_multiple_of(n.div_ceil(20)) {
                labels.add(side, y, b.w * 0.18, font, &self.categories[i]);
                if self.labels {
                    // Words that do not fit on a bar stand on the page.
                    let inside = width > font * 3.;
                    let color = if inside { readable(series.color) } else { INK };
                    let x = left + w / 2. + if inside { 0. } else { font * 3. };
                    labels.tinted(x, y, font * 5., font, &number_label(*v), color);
                }
            }
        }
        labels.add(side, top - font, b.w * 0.2, font, &self.axes[0]);
    }

    fn treemap(&self, s: &mut Slide, labels: &mut Labels, plot: Plot) {
        let Plot {
            b,
            top,
            bottom,
            font,
        } = plot;
        let area = Box2::new(b.x + b.w * 0.03, top, b.w * 0.94, bottom - top);
        let values = &self.series[0].values;
        for (i, tile) in tiles(values, area) {
            let x = if self.rtl {
                area.x + area.w - (tile.x - area.x) - tile.w
            } else {
                tile.x
            };
            let gap = 1f32.min(tile.w / 4.).min(tile.h / 4.);
            let color = self.slice(i);
            rect(
                s,
                x + gap,
                tile.y + gap,
                tile.w - 2. * gap,
                tile.h - 2. * gap,
                color,
            );
            let lines = if self.labels { 2. } else { 1. };
            if tile.w < font * 2.5 || tile.h < font * 2. * lines {
                continue;
            }
            let (cx, cy) = (x + tile.w / 2., tile.y + tile.h / 2.);
            let (wide, ink) = (tile.w - 4. * gap, readable(color));
            let lift = if self.labels { font * 0.8 } else { 0. };
            labels.tinted(cx, cy - lift, wide, font, &self.categories[i], ink);
            if self.labels {
                labels.tinted(cx, cy + lift, wide, font, &number_label(values[i]), ink);
            }
        }
    }
}
