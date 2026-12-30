// SPDX-License-Identifier: MPL-2.0
//! Ink is kept in its own coordinate space. A move or resize changes the
//! contentPart transform, leaving the original traces and brush data intact.
use super::*;
use crate::{Element, N, write::px_to_emu};
use std::fmt::Write;

type Point = (f32, f32);
const PX_PER_CM: f32 = 96. / 2.54;
const LIMIT: usize = crate::MAX_SLIDE_POINTS;

#[derive(Clone, Debug, PartialEq)]
pub struct InkStroke {
    pub points: Vec<Point>,
    pub color: [u8; 4],
    pub width: f32,
}

fn distance((x, y): Point, (a, b): Point) -> f32 {
    (x - a).hypot(y - b)
}
fn along(a: Point, b: Point, t: f32) -> Point {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
}
fn frame(strokes: &[InkStroke]) -> Option<Box2> {
    let mut all = strokes.iter().flat_map(|s| s.points.iter().copied());
    let (mut l, mut t) = all.next()?;
    let (mut r, mut b) = (l, t);
    for (x, y) in all {
        l = l.min(x);
        t = t.min(y);
        r = r.max(x);
        b = b.max(y);
    }
    Some(Box2::new(l, t, (r - l).max(0.01), (b - t).max(0.01)))
}

impl InkStroke {
    /// Geometry for a live ink-to-shape preview.
    pub fn recognized(&self) -> Option<(ShapeKind, Box2, f32)> {
        recognize(&self.points)
    }

    pub fn pen(points: Vec<Point>, marker: bool, rgb: u32, slide_width: f32) -> Self {
        let [_, r, g, b] = rgb.to_be_bytes();
        Self {
            points,
            color: if marker {
                [255, 218, 0, 110]
            } else {
                [r, g, b, 255]
            },
            width: (slide_width * if marker { 0.022 } else { 0.0035 }).clamp(0.5, 128.),
        }
    }

    /// Clip each segment against the eraser disk, including sparse samples
    /// where both endpoints are outside. None means there was no intersection.
    pub fn erase(&self, center: Point, radius: f32, whole: bool) -> Option<Vec<Self>> {
        let r = radius + self.width * 0.5;
        if self.points.len() == 1 {
            return (distance(self.points[0], center) <= r).then(Vec::new);
        }
        let mut result = vec![];
        let mut points = vec![];
        let mut hit = false;
        let finish = |v: &mut Vec<Point>, result: &mut Vec<Self>| {
            if !v.is_empty() {
                result.push(Self {
                    points: std::mem::take(v),
                    color: self.color,
                    width: self.width,
                });
            }
        };
        for seg in self.points.windows(2) {
            let (a, b) = (seg[0], seg[1]);
            let len = distance(a, b);
            if len < f32::EPSILON {
                continue;
            }
            let t = ((center.0 - a.0) * (b.0 - a.0) + (center.1 - a.1) * (b.1 - a.1)) / (len * len);
            let away = distance(center, along(a, b, t));
            let span = (r * r - away * away).max(0.).sqrt() / len;
            let (enter, exit) = ((t - span).max(0.), (t + span).min(1.));
            if points.is_empty() && distance(center, a) > r {
                points.push(a);
            }
            if enter >= exit {
                points.push(b);
                continue;
            }
            if whole {
                return Some(vec![]);
            }
            hit = true;
            if enter > 0. {
                points.push(along(a, b, enter));
            }
            finish(&mut points, &mut result);
            if exit < 1. {
                points.push(along(a, b, exit));
                points.push(b);
            }
        }
        finish(&mut points, &mut result);
        hit.then_some(result)
    }

    pub(crate) fn inkml(&self) -> String {
        let [r, g, b, a] = self.color;
        let width = self.width / PX_PER_CM;
        let opacity = a as f32 / 255.;
        let marker = if a == 110 {
            r#"<brushProperty name="rasterOp" value="maskPen"/>"#
        } else {
            ""
        };
        let mut data = String::new();
        for (i, &(x, y)) in self.points.iter().enumerate() {
            if i != 0 {
                data.push(',');
            }
            let _ = write!(
                data,
                "{} {}",
                (x * 1000. / PX_PER_CM).round() as i32,
                (y * 1000. / PX_PER_CM).round() as i32
            );
        }
        format!(
            r##"<ink xmlns="http://www.w3.org/2003/InkML"><definitions><context xml:id="ctx"><inkSource xml:id="src"><traceFormat><channel name="X" type="integer" units="cm"/><channel name="Y" type="integer" units="cm"/></traceFormat><channelProperties><channelProperty channel="X" name="resolution" value="1000" units="1/cm"/><channelProperty channel="Y" name="resolution" value="1000" units="1/cm"/></channelProperties></inkSource></context><brush xml:id="pen"><brushProperty name="width" value="{width}" units="cm"/><brushProperty name="height" value="{width}" units="cm"/><brushProperty name="color" value="#{r:02X}{g:02X}{b:02X}"/><brushProperty name="opacity" value="{opacity}"/>{marker}</brush></definitions><trace contextRef="#ctx" brushRef="#pen">{data}</trace></ink>"##
        )
    }
}

// InkML permits compact signed numbers, first differences (') and second
// differences ("). Each channel retains its own mode until an explicit switch.
fn trace(text: &str, room: &mut usize) -> Option<Vec<Point>> {
    let mut last = [0.; 2];
    let mut delta = [0.; 2];
    let mut mode = [b'!'; 2];
    let mut points = vec![];
    for sample in text.split(',').filter(|s| !s.trim().is_empty()) {
        *room = room.checked_sub(1)?;
        let mut rest = sample.trim();
        for i in 0..2 {
            if let Some(sign @ (b'\'' | b'"' | b'!')) = rest.as_bytes().first().copied() {
                mode[i] = sign;
                rest = rest[1..].trim_start();
            }
            let end = rest
                .bytes()
                .enumerate()
                .take_while(|&(j, c)| {
                    c.is_ascii_digit() || c == b'.' || (j == 0 && matches!(c, b'+' | b'-'))
                })
                .count();
            let value = rest[..end].parse::<f32>().ok()?;
            rest = rest[end..].trim_start();
            delta[i] = match mode[i] {
                b'\'' => value,
                b'"' => delta[i] + value,
                _ => value - last[i],
            };
            last[i] += delta[i];
            if !last[i].is_finite() || last[i].abs() > 1e9 {
                return None;
            }
        }
        points.push((last[0], last[1]));
    }
    (!points.is_empty()).then_some(points)
}

pub(crate) fn read(root: N, room: &mut usize) -> Option<Arc<[InkStroke]>> {
    if root.tag() != "ink" {
        return None;
    }
    let mut brushes = HashMap::new();
    for brush in root.descendants().filter(|n| n.tag() == "brush") {
        let mut color = [0, 0, 0, 255];
        let mut width = 3.;
        for prop in brush.children().filter(|n| n.tag() == "brushProperty") {
            match prop.a("name") {
                "width" => {
                    width = prop.num("value", 0.08)
                        * match prop.a("units") {
                            "mm" => PX_PER_CM / 10.,
                            "px" => 1.,
                            "in" => 96.,
                            _ => PX_PER_CM,
                        }
                }
                "color" => color[..3].copy_from_slice(&crate::paint::hex(prop.a("value"))?[..3]),
                "opacity" => color[3] = (prop.num("value", 1.).clamp(0., 1.) * 255.).round() as u8,
                "rasterOp" if prop.a("value") == "maskPen" => color[3] = 110,
                _ => {}
            }
        }
        brushes.insert(brush.a("id"), (color, width.clamp(0.1, 256.)));
    }
    let mut strokes = vec![];
    for n in root.descendants().filter(|n| n.tag() == "trace") {
        let name = n
            .ancestors()
            .map(|c| c.a("brushRef"))
            .find(|s| !s.is_empty())
            .unwrap_or_default()
            .trim_start_matches('#');
        let (color, width) = brushes.get(name).copied().unwrap_or(([0, 0, 0, 255], 3.));
        let points = trace(n.text()?, room)?;
        strokes.push(InkStroke {
            points,
            color,
            width,
        });
    }
    frame(&strokes)?;
    Some(strokes.into())
}

pub(crate) fn placed(strokes: &[InkStroke], b: Box2, angle: f32, flip: Flip) -> Vec<InkStroke> {
    let Some(area) = frame(strokes) else {
        return vec![];
    };
    let (sin, cos) = angle.to_radians().sin_cos();
    let (cx, cy) = b.center();
    let mut result = strokes.to_vec();
    for stroke in &mut result {
        for (x, y) in &mut stroke.points {
            let u = ((*x - area.x) / area.w - 0.5) * b.w * if flip.across { -1. } else { 1. };
            let v = ((*y - area.y) / area.h - 0.5) * b.h * if flip.down { -1. } else { 1. };
            (*x, *y) = (cx + u * cos - v * sin, cy + v * cos + u * sin);
        }
    }
    result
}

impl SlideElement {
    pub fn ink_strokes(&self) -> Vec<InkStroke> {
        self.ink.as_deref().map_or_else(Vec::new, |s| {
            placed(s, self.bounds, self.rotation_deg, self.flip)
        })
    }
    pub(crate) fn ink_object(&self, id: u32, rel: &str) -> String {
        let b = self.bounds;
        let [x, y, w, h] = [b.x, b.y, b.w, b.h].map(px_to_emu);
        let rot = (self.rotation_deg * 60000.).round() as i64;
        let flip = crate::write::flip_attrs(self.flip);
        format!(
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" Requires="p14"><p:contentPart p14:bwMode="auto" r:id="{rel}"><p14:nvContentPartPr><p14:cNvPr id="{id}" name="Ink {id}" descr="Ink · حبر"/><p14:cNvContentPartPr/><p14:nvPr/></p14:nvContentPartPr><p14:xfrm rot="{rot}"{flip}><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></p14:xfrm></p:contentPart></mc:Choice><mc:Fallback/></mc:AlternateContent>"#
        )
    }
}

impl DeckSession {
    pub fn draw_ink(&mut self, index: usize, stroke: InkStroke) -> Result<u64> {
        let slide = self.slide(index).context("missing slide")?;
        let used: usize = slide
            .elements
            .iter()
            .filter_map(|e| e.ink.as_deref())
            .flatten()
            .map(|s| s.points.len())
            .sum();
        ensure!(
            used + stroke.points.len() <= LIMIT
                && (0.1..=256.).contains(&stroke.width)
                && stroke
                    .points
                    .iter()
                    .all(|(x, y)| x.is_finite() && y.is_finite()),
            "ink limit"
        );
        let bounds = frame(std::slice::from_ref(&stroke)).context("empty stroke")?;
        let mut el = SlideElement::fresh(
            bounds,
            ElementKind::Kept {
                what: KeptKind::Ink,
                name: "Ink · حبر".into(),
                hidden: false,
                stroke: None,
            },
        );
        el.ink = Some(Arc::from([stroke]));
        self.add(index, el)
    }

    // Replace a single member at its original stacking position. Ordinary
    // Delete deliberately removes the entire group, including non-ink art.
    fn replace_ink<T>(
        &mut self,
        index: usize,
        id: u64,
        add: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        let slide = &mut self.slides[index];
        let position = slide
            .elements
            .iter()
            .position(|e| e.id == id && e.ink.is_some())
            .context("missing ink")?;
        let old = slide.elements.remove(position);
        let first = slide.elements.len();
        let result = add(self)?;
        let slide = &mut self.slides[index];
        let mut new: Vec<SlideElement> = vec![];
        while slide.elements.len() > first {
            new.extend(slide.pop_element());
        }
        new.reverse();
        for el in &mut new {
            el.groups.clone_from(&old.groups);
            el.group_info.clone_from(&old.group_info);
        }
        slide.elements.splice(position..position, new);
        slide.fit_paint_order();
        slide.tidy_groups();
        Ok(result)
    }

    pub fn erase_ink(&mut self, index: usize, path: &[Point], whole: bool) -> Result<()> {
        let radius = (self.width * 0.012).max(3.);
        // A quick swipe can have successive samples on opposite sides of a stroke.
        let mut centers = Vec::new();
        for &q in path {
            if let Some(&a) = centers.last() {
                let count = (distance(a, q) / radius).ceil() as usize;
                ensure!(
                    count <= 4096 && centers.len() + count <= 8192,
                    "eraser path too long"
                );
                centers.extend((1..count).map(|i| along(a, q, i as f32 / count as f32)));
            }
            centers.push(q);
        }
        let mut edits = vec![];
        for el in &self.slide(index).context("missing slide")?.elements {
            if el.ink.is_none() || el.kind.is_hidden() {
                continue;
            }
            let mut strokes = el.ink_strokes();
            let mut changed = false;
            for &center in &centers {
                let mut next = vec![];
                for stroke in strokes {
                    if let Some(parts) = stroke.erase(center, radius, whole) {
                        changed = true;
                        next.extend(parts);
                    } else {
                        next.push(stroke);
                    }
                }
                strokes = next;
                if strokes.is_empty() {
                    break;
                }
            }
            if changed {
                edits.push((el.id, strokes));
            }
        }
        if edits.is_empty() {
            return Ok(());
        }
        self.together(|deck| {
            for (id, strokes) in edits {
                deck.replace_ink(index, id, |deck| {
                    for s in strokes {
                        deck.draw_ink(index, s)?;
                    }
                    Ok(())
                })?;
            }
            Ok(())
        })
    }

    pub fn ink_to_shape(&mut self, index: usize, id: u64) -> Result<u64> {
        let el = self
            .slide(index)
            .and_then(|s| s.element(id))
            .context("select ink")?;
        let strokes = el.ink_strokes();
        let [s] = strokes.as_slice() else {
            bail!("select one stroke")
        };
        let (shape, b, angle) = recognize(&s.points).context("unrecognized drawing")?;
        self.together(|deck| {
            deck.replace_ink(index, id, |deck| {
                let mut shape = SlideElement::fresh(
                    b,
                    ElementKind::Shape {
                        shape,
                        fill: None,
                        stroke: Some((s.color, s.width)),
                        paragraphs: vec![],
                    },
                );
                shape.rotation_deg = angle.rem_euclid(360.);
                deck.add(index, shape)
            })
        })
    }
}

fn recognize(p: &[Point]) -> Option<(ShapeKind, Box2, f32)> {
    let (&start, &end) = (p.first()?, p.last()?);
    let tip = p
        .iter()
        .copied()
        .max_by(|&a, &b| distance(a, start).total_cmp(&distance(b, start)))?;
    let length = distance(tip, start);
    if length < 6. {
        return None;
    }
    let (dx, dy) = (tip.0 - start.0, tip.1 - start.1);
    let axis = |q: Point| ((q.0 - start.0) * dx + (q.1 - start.1) * dy) / length;
    let side = |q: Point| ((q.0 - start.0) * dy - (q.1 - start.1) * dx) / length;
    if distance(start, end) > length * 0.35 {
        let line = p.iter().all(|&q| side(q).abs() < length * 0.055);
        let head = p
            .iter()
            .any(|&q| side(q).abs() > length * 0.055 && axis(q) > length * 0.55);
        if !line
            && (!head
                || p.iter()
                    .any(|&q| axis(q) < length * 0.55 && side(q).abs() > length * 0.09))
        {
            return None;
        }
        let height = if line {
            0.01
        } else {
            p.iter().map(|&q| side(q).abs() * 2.).fold(4., f32::max)
        };
        let b = Box2::new(
            (start.0 + tip.0 - length) * 0.5,
            (start.1 + tip.1 - height) * 0.5,
            length,
            height,
        );
        return Some((
            if line {
                ShapeKind::Line
            } else {
                ShapeKind::Arrow
            },
            b,
            dy.atan2(dx).to_degrees(),
        ));
    }
    let b = frame(&[InkStroke::pen(p.to_vec(), false, 0, 1.)])?;
    if b.w.min(b.h) < 4. {
        return None;
    }
    let corners = [
        (b.x, b.y),
        (b.x + b.w, b.y),
        (b.x, b.y + b.h),
        (b.x + b.w, b.y + b.h),
    ];
    let near = corners
        .iter()
        .filter(|&&c| p.iter().any(|&q| distance(q, c) < 0.12 * b.w.min(b.h)))
        .count();
    let (x, y) = b.center();
    let perimeter: f32 = p.windows(2).map(|w| distance(w[0], w[1])).sum();
    let area = p
        .iter()
        .zip(p.iter().cycle().skip(1))
        .map(|(a, b)| a.0 * b.1 - a.1 * b.0)
        .sum::<f32>()
        .abs()
        / (2. * b.w * b.h);
    let shape = if near == 4 && area > 0.76 {
        ShapeKind::Rect
    } else if (0.31..0.67).contains(&area) && perimeter > 2. * b.w.max(b.h) {
        ShapeKind::Ready(Ready::find("triangle")?)
    } else if p
        .iter()
        .all(|q| ((2. * (q.0 - x) / b.w).hypot(2. * (q.1 - y) / b.h) - 1.).abs() < 0.29)
    {
        ShapeKind::Ellipse
    } else {
        return None;
    };
    Some((shape, b, 0.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_traces_and_extra_channels() {
        let mut room = 4;
        let samples = trace(r#"10 20 0,'3'-4'1,"1"2"0,2-1-2"#, &mut room).unwrap();
        assert_eq!(samples, [(10., 20.), (13., 16.), (17., 14.), (23., 11.)]);
        assert_eq!(room, 0);
        assert!(trace("0 1", &mut room).is_none());
    }

    #[test]
    fn clean_presets_work_in_both_directions() {
        let ellipse = (0..=32)
            .map(|i| {
                let (sin, cos) = (i as f32 * std::f32::consts::TAU / 32.).sin_cos();
                (60. + 45. * cos, 40. + 30. * sin)
            })
            .collect::<Vec<_>>();
        for (mut points, kind) in [
            (
                vec![(0., 0.), (100., 0.), (100., 70.), (0., 70.), (0., 0.)],
                "rect",
            ),
            (
                vec![(50., 0.), (100., 70.), (0., 70.), (50., 0.)],
                "triangle",
            ),
            (ellipse, "ellipse"),
            (vec![(12., 45.), (85., 160.)], "line"),
        ] {
            for _ in 0..2 {
                assert_eq!(recognize(&points).unwrap().0.ready().unwrap().id(), kind);
                points.reverse();
            }
        }
        for sign in [1., -1.] {
            let points = [
                (0., 0.),
                (100. * sign, 0.),
                (80. * sign, -20.),
                (100. * sign, 0.),
                (80. * sign, 20.),
            ];
            assert_eq!(recognize(&points).unwrap().0, ShapeKind::Arrow);
        }
    }
}
