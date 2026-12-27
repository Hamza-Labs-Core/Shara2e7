// SPDX-License-Identifier: MPL-2.0
//! DrawingML effects are applied to finished outlines, never to Unicode characters.
use super::*;
use crate::edit::OriginalEffects;
use resvg::tiny_skia as sk;

pub(crate) fn portable(n: N) -> bool {
    n.descendants().filter(Node::is_element).all(|v| {
        v.attributes().all(|a| a.namespace().is_none())
            && v.tag_name().namespace()
                == Some("http://schemas.openxmlformats.org/drawingml/2006/main")
            && v.document().input_text()[v.range()].starts_with("<a:")
    })
}

// The independent importer has no source object to patch on save. Carry just
// DrawingML properties that don't need relationships to other package parts.
pub(super) fn original(n: N) -> Option<Arc<OriginalEffects>> {
    let body = n.child("txBody");
    let bp = body.child("bodyPr");
    let collect = |parent: N, tags: &[&str]| -> String {
        if !parent.is_element() {
            return String::new();
        }
        parent
            .children()
            .filter(|c| tags.contains(&c.tag()) && portable(*c))
            .map(|c| &n.document().input_text()[c.range()])
            .collect()
    };
    let shape = collect(n.child("spPr"), &["effectLst", "scene3d", "sp3d"]);
    let warp = collect(bp, &["prstTxWarp"]);
    let depth = collect(bp, &["scene3d", "sp3d"]);
    let mut runs = vec![];
    if body.is_element() {
        for run in body
            .descendants()
            .filter(|c| matches!(c.tag(), "r" | "fld"))
        {
            let r = run.child("rPr");
            let special = ["ln", "gradFill", "noFill", "effectLst"]
                .iter()
                .any(|tag| r.child(tag).is_element());
            runs.push(if special {
                collect(r, &["ln", "gradFill", "solidFill", "noFill", "effectLst"])
            } else {
                String::new()
            });
        }
    }
    if shape.is_empty() && warp.is_empty() && depth.is_empty() && runs.iter().all(String::is_empty)
    {
        return None;
    }
    Some(Arc::new(OriginalEffects {
        shape,
        body: warp,
        depth,
        runs,
        has_3d: n
            .descendants()
            .any(|c| matches!(c.tag(), "scene3d" | "sp3d")),
    }))
}

fn bounds(items: &[Item]) -> Option<Box2> {
    items
        .iter()
        .filter_map(|item| {
            let Item::Shape(s) = item else { return None };
            let r = s.path.bounds();
            let w = s.stroke.as_ref().map_or(0., |p| p.width * 0.5);
            Some([r.left() - w, r.top() - w, r.right() + w, r.bottom() + w])
        })
        .reduce(|a, b| {
            [
                a[0].min(b[0]),
                a[1].min(b[1]),
                a[2].max(b[2]),
                a[3].max(b[3]),
            ]
        })
        .map(|[l, t, r, b]| Box2::new(l, t, r - l, b - t))
}

// One continuous envelope across all spans, including mixed-direction titles.
fn warp(path: &Path, b: Box2, kind: &str) -> Option<Path> {
    use usvg::tiny_skia_path::{PathSegment::*, Point};
    let bend = |p: Point| {
        let t = (p.x - b.x) / b.w.max(1.);
        let factor = match kind {
            "textArchUp" | "textArchUpPour" | "textCurveUp" => -4. * t * (1. - t),
            "textArchDown" | "textArchDownPour" | "textCurveDown" => 4. * t * (1. - t),
            "textWave1" | "textWave2" | "textDoubleWave1" => {
                (t * std::f32::consts::TAU).sin() * 0.6
            }
            _ => 0.,
        };
        (p.x, p.y + factor * b.h.min(b.w * 0.5) * 0.38)
    };
    let mut out = PathBuilder::new();
    for seg in path.segments() {
        match seg {
            MoveTo(p) => {
                let (x, y) = bend(p);
                out.move_to(x, y);
            }
            LineTo(p) => {
                let (x, y) = bend(p);
                out.line_to(x, y);
            }
            QuadTo(a, p) => {
                let (x, y) = bend(p);
                let (u, v) = bend(a);
                out.quad_to(u, v, x, y);
            }
            CubicTo(a, c, p) => {
                let (x, y) = bend(p);
                let (u, v) = bend(a);
                let (m, n) = bend(c);
                out.cubic_to(u, v, m, n, x, y);
            }
            Close => out.close(),
        }
    }
    out.finish()
}

pub(super) fn letters(
    items: &mut Vec<Item>,
    start: usize,
    runs: &[TextRun],
    body: N,
    theme: &Theme,
    budget: &mut Budget,
) -> Result<()> {
    let kind = body.child("bodyPr").child("prstTxWarp").a("prst");
    let styles: HashMap<_, _> = body
        .descendants()
        .filter(|r| {
            matches!(r.tag(), "rPr" | "defRPr")
                && r.children()
                    .any(|c| matches!(c.tag(), "ln" | "gradFill" | "effectLst" | "noFill"))
        })
        .map(|r| (r.range().start, r))
        .collect();
    let bent = !matches!(kind, "" | "textNoShape" | "textPlain");
    if !bent && styles.is_empty() {
        return Ok(());
    }
    let Some(b) = bounds(&items[start..]) else {
        return Ok(());
    };
    let sources: HashMap<_, _> = runs.iter().map(|r| (r.outline, r.source_style)).collect();
    let mut active = None;
    let mut from = start;
    for mut item in items.split_off(start) {
        let mut effect = None;
        if let Item::Shape(s) = &mut item
            && let Some(key) = sources.get(&outline_key(&s.path))
        {
            if bent && let Some(path) = warp(&s.path, b, kind) {
                s.path = path;
            }
            if let Some(&r) = styles.get(key) {
                if r.child("noFill").is_element() {
                    s.fill = None;
                } else if r.child("gradFill").is_element() {
                    s.fill = theme.fill(r, b);
                }
                let ln = r.child("ln");
                if ln.is_element() {
                    s.stroke = theme
                        .line(&[ln], r.document().root())
                        .map(|line| line.stroke);
                }
                effect = Some(r.child("effectLst")).filter(Node::is_element);
            }
        }
        if active != effect {
            if let Some(previous) = active {
                draw(items, from, previous, theme, budget)?;
            }
            active = effect;
            from = items.len();
        }
        items.push(item);
    }
    if let Some(last) = active {
        draw(items, from, last, theme, budget)?;
    }
    Ok(())
}

fn layer(image: image::RgbaImage, x: f32, y: f32, scale: f32) -> Option<Item> {
    let (width, height) = image.dimensions();
    let rect = sk::Rect::from_xywh(x, y, width as f32 / scale, height as f32 / scale)?;
    Some(Item::Shape(Shape {
        role: PresetPathFill::None,
        rule: FillRule::Winding,
        path: PathBuilder::from_rect(rect),
        fill: Some(Fill::Image {
            width,
            height,
            rgba: image.into_raw().into(),
            repeat: false,
        }),
        stroke: None,
    }))
}

fn raster(items: &[Item], map: &mut sk::Pixmap, tr: Transform) {
    let stops = |colors: &[(f32, Color)]| {
        colors
            .iter()
            .map(|&(at, [r, g, b, a])| sk::GradientStop::new(at, sk::Color::from_rgba8(r, g, b, a)))
            .collect::<Vec<_>>()
    };
    for item in items {
        let Item::Shape(s) = item else { continue };
        let mut paint = sk::Paint::default();
        if let Some(fill) = &s.fill {
            let point = |(x, y)| sk::Point::from_xy(x, y);
            let id = Transform::identity();
            match fill {
                Fill::Solid([r, g, b, a]) => paint.set_color_rgba8(*r, *g, *b, *a),
                Fill::Linear {
                    start,
                    end,
                    stops: colors,
                } => {
                    if let Some(shader) = sk::LinearGradient::new(
                        point(*start),
                        point(*end),
                        stops(colors),
                        sk::SpreadMode::Pad,
                        id,
                    ) {
                        paint.shader = shader;
                    }
                }
                Fill::Radial {
                    center,
                    radius,
                    stops: colors,
                } => {
                    if let Some(shader) = sk::RadialGradient::new(
                        point(*center),
                        0.,
                        point(*center),
                        *radius,
                        stops(colors),
                        sk::SpreadMode::Pad,
                        id,
                    ) {
                        paint.shader = shader;
                    }
                }
                Fill::Image {
                    width,
                    height,
                    rgba,
                    repeat,
                } => {
                    if let Some(texture) = sk::PixmapRef::from_bytes(rgba, *width, *height) {
                        let b = s.path.bounds();
                        let (spread, matrix) = if *repeat {
                            (sk::SpreadMode::Repeat, id)
                        } else {
                            (
                                sk::SpreadMode::Pad,
                                Transform::from_row(
                                    b.width() / *width as f32,
                                    0.,
                                    0.,
                                    b.height() / *height as f32,
                                    b.left(),
                                    b.top(),
                                ),
                            )
                        };
                        paint.shader = sk::Pattern::new(
                            texture,
                            spread,
                            sk::FilterQuality::Bilinear,
                            1.,
                            matrix,
                        );
                    }
                }
                Fill::Hatch {
                    background: [r, g, b, a],
                    ..
                } => paint.set_color_rgba8(*r, *g, *b, *a),
            }
            let rule = if s.rule == FillRule::EvenOdd {
                sk::FillRule::EvenOdd
            } else {
                sk::FillRule::Winding
            };
            map.fill_path(&s.path, &paint, rule, tr, None);
        }
        if let Some(line) = &s.stroke {
            let [r, g, b, a] = line.color;
            paint.set_color_rgba8(r, g, b, a);
            map.stroke_path(
                &s.path,
                &paint,
                &sk::Stroke {
                    width: line.width,
                    ..Default::default()
                },
                tr,
                None,
            );
        }
    }
}

pub(super) fn draw(
    items: &mut Vec<Item>,
    start: usize,
    fx: N,
    theme: &Theme,
    budget: &mut Budget,
) -> Result<()> {
    if !fx.is_element() {
        return Ok(());
    }
    let shadow = ["outerShdw", "innerShdw", "prstShdw"]
        .into_iter()
        .map(|k| fx.child(k))
        .find(Node::is_element);
    let glow = fx.child("glow");
    let reflect = fx.child("reflection");
    let soft = fx.child("softEdge").px("rad").clamp(0., 64.);
    let radius = glow.px("rad").clamp(0., 64.);
    if shadow.is_none() && radius == 0. && soft == 0. && !reflect.is_element() {
        return Ok(());
    }
    let Some(b) = bounds(&items[start..]) else {
        return Ok(());
    };
    let padding = 2.
        + radius
            .max(soft)
            .max(shadow.map_or(0., |s| s.px("blurRad").clamp(0., 64.)))
            * 1.5;
    let (x, y) = (b.x - padding, b.y - padding);
    let (w, h) = (b.w + 2. * padding, b.h + 2. * padding);
    let scale = (1536. / w.max(h)).min(2.);
    if !scale.is_finite() || scale < 0.02 {
        return Ok(());
    }
    let (w, h) = ((w * scale).ceil() as u32, (h * scale).ceil() as u32);
    let layers = 1
        + usize::from(shadow.is_some())
        + usize::from(radius > 0.)
        + usize::from(reflect.is_element());
    let cost = w as usize * h as usize * layers;
    if cost > budget.pixels {
        return Ok(());
    }
    budget.pixels -= cost;
    let Some(mut map) = sk::Pixmap::new(w, h) else {
        return Ok(());
    };
    raster(
        &items[start..],
        &mut map,
        Transform::from_row(scale, 0., 0., scale, -x * scale, -y * scale),
    );
    let mut base = image::RgbaImage::from_raw(w, h, map.take()).context("effect layer")?;
    let blur = |src: &image::RgbaImage, r: f32| {
        image::imageops::fast_blur(src, (r * scale * 0.45).max(0.5))
    };
    let mut behind = vec![];
    let mut front = None;
    for (node, r) in [
        (
            shadow,
            shadow.map_or(0., |n| n.px("blurRad").clamp(0., 64.)),
        ),
        (Some(glow).filter(|_| radius > 0.), radius),
    ] {
        let Some(n) = node else { continue };
        let mut mask = if r > 0. { blur(&base, r) } else { base.clone() };
        let [red, green, blue, alpha] = theme.color(n).unwrap_or([0, 0, 0, 128]);
        let (dy, dx) = (n.num("dir", 0.) / 60000.).to_radians().sin_cos();
        let dist = n.px("dist").clamp(0., 1024.);
        if n.tag() == "innerShdw" {
            let mut inside = base.clone();
            let offset = |v: f32| (v * dist * scale).round() as i32;
            for (col, row, pixel) in inside.enumerate_pixels_mut() {
                let tx = (col as i32 - offset(dx)) as u32;
                let ty = (row as i32 - offset(dy)) as u32;
                let covered = mask.get_pixel_checked(tx, ty).map_or(0, |p| p[3]);
                let a = u32::from(pixel[3]) * u32::from(255 - covered) * u32::from(alpha) / 65025;
                pixel.0 = [red, green, blue, 255].map(|v| (u32::from(v) * a / 255) as u8);
            }
            front = layer(inside, x, y, scale);
            continue;
        }
        for pixel in mask.pixels_mut() {
            let a = u32::from(pixel[3]) * u32::from(alpha) / 255;
            pixel.0 = [red, green, blue, 255].map(|v| (u32::from(v) * a / 255) as u8);
        }
        behind.extend(layer(mask, x + dx * dist, y + dy * dist, scale));
    }
    if soft > 0. {
        let mask = blur(&base, soft.min(b.w.min(b.h) * 0.15));
        for (pixel, m) in base.pixels_mut().zip(mask.pixels()) {
            let weight = (f32::from(m[3]) / f32::from(pixel[3].max(1)))
                .clamp(0., 1.)
                .powi(2);
            pixel.0 = pixel.0.map(|v| (f32::from(v) * weight) as u8);
        }
    }
    if reflect.is_element() {
        let mut copy = image::imageops::flip_vertical(&base);
        let a = reflect.num("stA", 100000.) / 100000.;
        let end = reflect.num("endA", 0.) / 100000.;
        let length = b.h * (reflect.num("endPos", 100000.) / 100000.).clamp(0.01, 1.);
        for (_, row, p) in copy.enumerate_pixels_mut() {
            let t = ((row as f32 / scale - padding) / length.max(1.)).clamp(0., 1.);
            p.0 =
                p.0.map(|v| (f32::from(v) * (a + (end - a) * t).clamp(0., 1.)) as u8);
        }
        behind.extend(layer(copy, x, y + b.h + reflect.px("dist"), scale));
    }
    if soft > 0. {
        items.truncate(start);
        behind.extend(layer(base, x, y, scale));
    }
    items.splice(start..start, behind);
    items.extend(front);
    Ok(())
}
