use super::*;
pub fn hex(s: &str) -> Option<Color> {
    let s = s.trim_start_matches('#');
    if s.len() != 6 || !s.is_ascii() {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(s, 16).ok()?.to_be_bytes();
    Some([r, g, b, 255])
}
#[derive(Default)]
pub struct Theme {
    pub colors: HashMap<String, Color>,
    pub map: HashMap<String, String>,
    pub major: String,
    pub minor: String,
}
impl Theme {
    pub fn new(root: N) -> Self {
        let mut t = Self {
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
        let base = n
            .children()
            .find(|c| matches!(c.tag(), "srgbClr" | "schemeClr" | "sysClr"))?;
        let v = base.a("val");
        let mut c = match base.tag() {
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
            "sysClr" => hex(base.a("lastClr"))?,
            _ => hex(v)?,
        };
        for op in base.children().filter(Node::is_element) {
            let k = (op.num("val", 100000.) / 100000.).clamp(-10., 10.);
            let lo = *c[..3].iter().min()? as f32;
            let hi = *c[..3].iter().max()? as f32;
            let l = (hi + lo) * 0.5;
            let new = if op.tag() == "lumMod" {
                l * k
            } else {
                l + 255. * k
            }
            .clamp(0., 255.);
            for x in &mut c[..3] {
                let a = *x as f32;
                *x = match op.tag() {
                    "lumMod" | "lumOff" => {
                        new + (a - l) * new.min(255. - new) / l.min(255. - l).max(0.001)
                    }
                    "tint" => 255. - (255. - a) * k,
                    "shade" => a * k,
                    _ => a,
                }
                .round() as u8;
            }
            if op.tag() == "alpha" {
                c[3] = (255. * k).round() as u8
            }
        }
        Some(c)
    }
    pub fn fill(&self, n: N, b: Box2) -> Option<Fill> {
        let g = n.child("gradFill");
        if g.is_element() {
            let stops = g
                .child("gsLst")
                .children()
                .filter_map(|s| Some((s.num("pos", 0.) / 100000., self.color(s)?)))
                .take(64)
                .collect::<Vec<_>>();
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
            width: n.px("w").clamp(0.5, 256.),
            color: self.color(n.child("solidFill")).unwrap_or(INK),
            ..Default::default()
        })
    }
}
pub fn picture(data: &[u8], crop: [f32; 4], repeat: bool, budget: &mut Budget) -> Result<Fill> {
    budget.spend(data.len())?;
    let mut reader = image::ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * MIB as u64);
    reader.limits(limits);
    let decoder = reader.into_decoder()?;
    use image::ImageDecoder;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0 && h > 0 && u64::from(w) * u64::from(h) <= 8_388_608,
        "picture dimensions"
    );
    budget.pixels = budget
        .pixels
        .checked_sub((w * h) as usize)
        .context("pixel budget")?;
    let img = image::DynamicImage::from_decoder(decoder)?;
    let [l, t, r, b] = crop.map(|x| x.clamp(0., 1.));
    let x = (l * w as f32) as u32;
    let y = (t * h as f32) as u32;
    let width = ((1. - l - r) * w as f32).round() as u32;
    let height = ((1. - t - b) * h as f32).round() as u32;
    ensure!(
        width > 0 && height > 0 && x + width <= w && y + height <= h,
        "invalid crop"
    );
    // Rosoom bounds each pattern to 4096 per side and 4 Mi pixels.
    let img = img.crop_imm(x, y, width, height);
    let scale =
        (4096. / width.max(height) as f32).min((4_194_304. / (width * height) as f32).sqrt());
    let img = if scale < 1. {
        img.resize_exact(
            ((width as f32 * scale) as u32).max(1),
            ((height as f32 * scale) as u32).max(1),
            image::imageops::FilterType::Triangle,
        )
    } else {
        img
    };
    let (width, height) = (img.width(), img.height());
    let mut pixels = img.into_rgba8().into_raw();
    for p in pixels.chunks_exact_mut(4) {
        for i in 0..3 {
            p[i] = ((p[i] as u16 * p[3] as u16 + 127) / 255) as u8
        }
    }
    Ok(Fill::Image {
        width,
        height,
        rgba: pixels.into(),
        repeat,
    })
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
        s.fill = fill.clone();
        s.stroke = stroke.clone();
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
            pixels: 2,
            glyphs: 0,
        };
        let Fill::Image {
            width,
            height,
            rgba,
            repeat,
        } = picture(bytes.get_ref(), [0.5, 0., 0., 0.], true, &mut budget).unwrap()
        else {
            panic!()
        };
        assert_eq!((width, height, repeat), (1, 1, true));
        assert_eq!(&*rgba, &[0, 128, 0, 128]);
        assert!(picture(bytes.get_ref(), [0.; 4], false, &mut budget).is_err());
    }
}
