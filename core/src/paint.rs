// SPDX-License-Identifier: MPL-2.0
use super::*;
pub fn hex(s: &str) -> Option<Color> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(s, 16).ok()?.to_be_bytes();
    Some([r, g, b, 255])
}
fn linear(x: f32) -> f32 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}
fn srgb(x: f32) -> f32 {
    if x <= 0.0031308 {
        x * 12.92
    } else {
        1.055 * x.powf(1. / 2.4) - 0.055
    }
}
fn hsl([r, g, b]: [f32; 3]) -> [f32; 3] {
    let hi = r.max(g).max(b);
    let lo = r.min(g).min(b);
    let l = (hi + lo) / 2.;
    let d = hi - lo;
    if d <= f32::EPSILON {
        return [0., 0., l];
    }
    let h = if hi == r {
        (g - b) / d
    } else if hi == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    [h.rem_euclid(6.) * 60., d / (1. - (2. * l - 1.).abs()), l]
}
fn rgb([h, s, l]: [f32; 3]) -> [f32; 3] {
    let a = s.clamp(0., 1.) * l.min(1. - l);
    [0., 8., 4.].map(|n| {
        let k = (n + h / 30.).rem_euclid(12.);
        l - a * (k - 3.).min(9. - k).clamp(-1., 1.)
    })
}
#[derive(Default, Clone)]
pub struct Theme {
    pub colors: HashMap<String, Color>,
    pub map: HashMap<String, String>,
    pub major: String,
    pub major_cs: String,
    pub minor_cs: String,
    pub minor: String,
}
impl Theme {
    pub fn new(root: N) -> Self {
        let mut t = Self {
            major_cs: root.find("majorFont").child("cs").a("typeface").into(),
            minor_cs: root.find("minorFont").child("cs").a("typeface").into(),
            major: root.find("majorFont").child("latin").a("typeface").into(),
            minor: root.find("minorFont").child("latin").a("typeface").into(),
            ..Default::default()
        };
        for n in root.find("clrScheme").children().filter(Node::is_element) {
            if let Some(c) = t.color(n) {
                t.colors.insert(n.tag().into(), c);
            }
        }
        t
    }
    pub fn color(&self, n: N) -> Option<Color> {
        let base = n.children().find(|c| {
            matches!(
                c.tag(),
                "srgbClr" | "schemeClr" | "sysClr" | "scrgbClr" | "prstClr"
            )
        })?;
        let v = base.a("val");
        let c = match base.tag() {
            "schemeClr" => {
                let key = self.map.get(v).map(String::as_str).unwrap_or(match v {
                    "tx1" => "dk1",
                    "bg1" => "lt1",
                    "tx2" => "dk2",
                    "bg2" => "lt2",
                    _ => v,
                });
                self.colors.get(key).copied().unwrap_or(if key == "lt1" {
                    [255; 4]
                } else {
                    [0, 0, 0, 255]
                })
            }
            "sysClr" => hex(base.a("lastClr")).unwrap_or(match v {
                "window" | "btnHighlight" | "highlightText" | "menu" => [255; 4],
                "highlight" => [0, 120, 215, 255],
                "btnFace" => [240, 240, 240, 255],
                _ => [0, 0, 0, 255],
            }),
            "prstClr" => {
                let css = v
                    .replacen("dk", "dark", 1)
                    .replacen("lt", "light", 1)
                    .replacen("med", "medium", 1)
                    .replace("AqMarine", "aquamarine");
                let col = css.parse::<svgtypes::Color>().ok()?;
                [col.red, col.green, col.blue, col.alpha]
            }
            "scrgbClr" => [0; 4],
            _ => hex(v)?,
        };
        let mut a = c[3] as f32 / 255.;
        let mut channels = [c[0], c[1], c[2]].map(|x| x as f32 / 255.);
        if base.tag() == "scrgbClr" {
            a = 1.;
            channels = ["r", "g", "b"].map(|k| srgb((base.num(k, 0.) / 100000.).clamp(0., 1.)))
        }
        for op in base.children().filter(Node::is_element).take(64) {
            let k = op.num("val", 100000.) / 100000.;
            match op.tag() {
                "alpha" => a = k,
                "alphaMod" => a *= k,
                "alphaOff" => a += k,
                "tint" | "shade" => {
                    channels = channels.map(|x| {
                        srgb(
                            (linear(x) * k + if op.tag() == "tint" { 1. - k } else { 0. })
                                .clamp(0., 1.),
                        )
                    })
                }
                "lumMod" | "lumOff" | "satMod" | "satOff" | "hueMod" | "hueOff" => {
                    let mut v = hsl(channels);
                    let i = match &op.tag()[..3] {
                        "lum" => 2,
                        "sat" => 1,
                        _ => 0,
                    };
                    if op.tag().ends_with("Mod") {
                        v[i] *= k
                    } else if i == 0 {
                        v[i] += op.num("val", 0.) / 60000.
                    } else {
                        v[i] += k
                    }
                    v[2] = v[2].clamp(0., 1.);
                    channels = rgb(v);
                }
                _ => {}
            }
            a = a.clamp(0., 1.);
        }
        Some([channels[0], channels[1], channels[2], a].map(|x| (x * 255.).round() as u8))
    }
    pub fn fill(&self, n: N, b: Box2) -> Option<Fill> {
        let g = n.child("gradFill");
        if g.is_element() {
            let mut stops = g
                .child("gsLst")
                .children()
                .filter_map(|s| Some((s.num("pos", 0.) / 100000., self.color(s)?)))
                .take(64)
                .collect::<Vec<_>>();
            stops.sort_by(|a, b| a.0.total_cmp(&b.0));
            if stops.len() > 1 {
                let angle = (g.child("lin").num("ang", 0.) / 60000.).to_radians();
                let (dy, dx) = angle.sin_cos();
                let radius = (dx.abs() * b.w + dy.abs() * b.h) / 2.;
                let (x, y) = b.center();
                return Some(Fill::Linear {
                    start: (x - dx * radius, y - dy * radius),
                    end: (x + dx * radius, y + dy * radius),
                    stops,
                });
            }
        }
        self.color(n.child("solidFill")).map(Fill::Solid)
    }
    pub fn line(&self, n: N) -> Option<Stroke> {
        if !n.is_element() || n.child("noFill").is_element() {
            return None;
        }
        Some(Stroke {
            cap: match n.a("cap") {
                "rnd" => LineCap::Round,
                "sq" => LineCap::Square,
                _ => LineCap::Butt,
            },
            join: if n.child("round").is_element() {
                LineJoin::Round
            } else if n.child("bevel").is_element() {
                LineJoin::Bevel
            } else {
                LineJoin::Miter
            },
            width: n.num("w", 9525.).clamp(4762.5, 2438400.) / 9525.,
            color: self.color(n.child("solidFill")).unwrap_or(INK),
            ..Default::default()
        })
    }
}
#[derive(Default)]
pub struct Pictures {
    variants: HashMap<(String, [i32; 9], bool), Fill>,
    pixels: usize,
}
pub fn picture(
    key: &str,
    data: &[u8],
    crop: [f32; 4],
    target: [f32; 4],
    alpha: f32,
    repeat: bool,
    budget: &mut Budget,
) -> Result<Fill> {
    let [l, t, r, b] = crop.map(|x| x.clamp(-8., 1.));
    let [dl, dt, dr, db] = target.map(|x| x.clamp(-8., 1.));
    let id = (
        key.to_owned(),
        [l, t, r, b, dl, dt, dr, db, alpha].map(|x| (x * 100000.).round() as i32),
        repeat,
    );
    if let Some(fill) = budget.pictures.variants.get(&id) {
        return Ok(fill.clone());
    }
    budget.spend(data.len())?;
    let mut reader = image::ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let format = reader.format();
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * MIB as u64);
    reader.limits(limits);
    use image::ImageDecoder;
    let decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0 && h > 0 && w <= 8192 && h <= 8192 && u64::from(w) * u64::from(h) <= 16_777_216,
        "picture dimensions"
    );
    let (cw, ch, tw, th) = (1. - l - r, 1. - t - b, 1. - dl - dr, 1. - dt - db);
    ensure!(cw > 0. && ch > 0. && tw > 0. && th > 0., "empty picture");
    let (ow, oh) = (w as f32 * cw / tw, h as f32 * ch / th);
    // Leave room for at least ten full-slide photos in the 32 Mi-pixel cache.
    let scale = (4096. / ow.max(oh))
        .min(((3 * MIB) as f32 / (ow * oh)).sqrt())
        .min(1.);
    let width = (ow * scale).floor().max(1.) as u32;
    let height = (oh * scale).floor().max(1.) as u32;
    let area = (width * height) as usize;
    ensure!(
        area <= 4194304 && budget.pictures.pixels + area <= 32 * MIB,
        "picture memory"
    );
    budget.pixels = budget.pixels.checked_sub(area).context("output pixels")?;
    let mut pixels = vec![0; area * 4];
    // Map the output coordinates once. Padding outside the source stays transparent.
    let sample = |x: u32, size: u32, offset: f32, extent: f32, start: f32, span: f32, src: u32| {
        let u = ((x as f32 + 0.5) / size as f32 - offset) / extent;
        let s = start + u * span;
        ((0.0..1.).contains(&u) && (0.0..1.).contains(&s))
            .then(|| ((s * src as f32) as u32).min(src - 1))
    };
    let mut draw = |sw: u32,
                    sh: u32,
                    channels: usize,
                    row: &mut dyn FnMut(u32, &mut [u8]) -> Result<()>|
     -> Result<()> {
        let xs = (0..width)
            .map(|x| sample(x, width, dl, tw, l, cw, sw))
            .collect::<Vec<_>>();
        let mut line = vec![0; sw as usize * channels];
        for y in 0..height {
            if y % 64 == 0 {
                budget.spend(1)?;
            }
            let Some(sy) = sample(y, height, dt, th, t, ch, sh) else {
                continue;
            };
            row(sy, &mut line)?;
            let offset = (y * width * 4) as usize;
            let output = pixels[offset..].chunks_exact_mut(4).zip(&xs);
            if channels == 3 && alpha == 1. {
                for (dst, sx) in output {
                    if let Some(x) = sx {
                        let i = *x as usize * 3;
                        dst.copy_from_slice(&[line[i], line[i + 1], line[i + 2], 255]);
                    }
                }
                continue;
            }
            for (dst, sx) in output {
                let Some(x) = sx else { continue };
                let i = *x as usize * channels;
                let p = &line[i..i + channels];
                if channels <= 2 {
                    dst[..3].fill(p[0])
                } else {
                    dst[..3].copy_from_slice(&p[..3])
                }
                let a = if channels == 2 || channels == 4 {
                    p[channels - 1]
                } else {
                    255
                };
                let opacity = (a as f32 * alpha).round() as u8;
                dst[3] = opacity;
                if opacity < 255 {
                    for value in &mut dst[..3] {
                        *value = ((*value as u16 * opacity as u16 + 127) / 255) as u8;
                    }
                }
            }
        }
        Ok(())
    };
    if format == Some(image::ImageFormat::Png) && data.get(28) == Some(&0) {
        // Stream ordinary non-interlaced PNGs, retaining only one source row.
        let mut png = png::Decoder::new(Cursor::new(data));
        png.set_transformations(png::Transformations::normalize_to_color8());
        let mut png = png.read_info()?;
        let channels = png.output_color_type().0.samples();
        let mut next = 0;
        draw(w, h, channels, &mut |sy, line| {
            while next <= sy {
                let row = png.next_row()?.context("short PNG")?;
                if next == sy {
                    ensure!(row.data().len() == line.len(), "row size");
                    line.copy_from_slice(row.data());
                }
                next += 1;
            }
            Ok(())
        })?;
    } else if format == Some(image::ImageFormat::Jpeg) && w * h > 4194304 {
        let mut jpg = jpeg_decoder::Decoder::new(data);
        jpg.set_max_decoding_buffer_size(64 * MIB);
        let (sw, sh) = jpg.scale((w / 2) as u16, (h / 2) as u16)?;
        let raw = jpg.decode()?;
        let channels = jpg
            .info()
            .context("jpeg metadata")?
            .pixel_format
            .pixel_bytes();
        ensure!(matches!(channels, 1 | 3), "jpeg color");
        draw(sw.into(), sh.into(), channels, &mut |sy, line| {
            let n = line.len();
            let i = sy as usize * n;
            line.copy_from_slice(raw.get(i..i + n).context("jpeg row")?);
            Ok(())
        })?;
    } else {
        let img = image::DynamicImage::from_decoder(decoder)?.into_rgba8();
        draw(w, h, 4, &mut |sy, line| {
            let n = line.len();
            let i = sy as usize * n;
            line.copy_from_slice(img.get(i..i + n).context("image row")?);
            Ok(())
        })?;
    }
    budget.pictures.pixels += area;
    let fill = Fill::Image {
        width,
        height,
        rgba: pixels.into(),
        repeat,
    };
    budget.pictures.variants.insert(id, fill.clone());
    Ok(fill)
}
pub fn shape(
    items: &mut Vec<Item>,
    b: Box2,
    name: &str,
    fill: Option<Fill>,
    stroke: Option<Stroke>,
    geom: Option<N>,
) -> Result<()> {
    if b.w <= 0. || b.h <= 0. {
        return Ok(());
    }
    if let Some(g) = geom.filter(|g| g.tag() == "custGeom") {
        for path in g.child("pathLst").children().filter(|n| n.tag() == "path") {
            let mut pb = PathBuilder::new();
            let sx = b.w / path.num("w", b.w * 9525.).max(1.);
            let sy = b.h / path.num("h", b.h * 9525.).max(1.);
            for cmd in path.children().filter(Node::is_element) {
                let pts = cmd
                    .children()
                    .filter(|n| n.tag() == "pt")
                    .map(|p| (b.x + sx * p.num("x", 0.), b.y + sy * p.num("y", 0.)))
                    .take(3)
                    .collect::<Vec<_>>();
                match (cmd.tag(), pts.as_slice()) {
                    ("moveTo", [(x, y)]) => pb.move_to(*x, *y),
                    ("lnTo", [(x, y)]) => pb.line_to(*x, *y),
                    ("quadBezTo", [(a, b), (x, y)]) => pb.quad_to(*a, *b, *x, *y),
                    ("cubicBezTo", [(a, b), (c, d), (x, y)]) => pb.cubic_to(*a, *b, *c, *d, *x, *y),
                    ("close", _) => pb.close(),
                    _ => {}
                }
            }
            if let Some(path) = pb.finish() {
                items.push(Item::Shape(Shape {
                    role: PresetPathFill::Normal,
                    rule: FillRule::Winding,
                    path,
                    fill: fill.clone(),
                    stroke: stroke.clone(),
                }))
            }
        }
        return Ok(());
    }
    let adj = geom
        .into_iter()
        .flat_map(|g| g.child("avLst").children())
        .filter_map(|n| Some((n.a("name"), n.a("fmla").strip_prefix("val ")?.parse().ok()?)))
        .take(32)
        .collect::<Vec<_>>();
    for mut s in preset(if name.is_empty() { "rect" } else { name }, b, &adj)
        .or_else(|_| preset("rect", b, &[]))?
    {
        if let Some(Fill::Solid(c)) = fill {
            s.recolor(c)
        } else if s.role != PresetPathFill::None {
            s.fill = fill.clone()
        }
        if s.stroke.is_some() {
            s.stroke = stroke.clone();
        }
        items.push(Item::Shape(s));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn picture_crop_alpha_and_repeat() {
        let mut bytes = Cursor::new(Vec::new());
        image::write_buffer_with_format(
            &mut bytes,
            &[255, 0, 0, 255, 0, 255, 0, 128],
            2,
            1,
            image::ColorType::Rgba8,
            image::ImageFormat::Png,
        )
        .unwrap();
        let mut budget = Budget {
            work: 1024,
            pixels: 1,
            ..Default::default()
        };
        let Fill::Image {
            width,
            height,
            rgba,
            repeat,
        } = picture(
            "a",
            bytes.get_ref(),
            [0.5, 0., 0., 0.],
            [0.; 4],
            1.,
            true,
            &mut budget,
        )
        .unwrap()
        else {
            panic!()
        };
        assert_eq!((width, height, repeat), (1, 1, true));
        assert_eq!(&*rgba, &[0, 128, 0, 128]);
        assert!(
            picture(
                "a",
                bytes.get_ref(),
                [0.; 4],
                [0.; 4],
                1.,
                false,
                &mut budget
            )
            .is_err()
        );
    }
}
