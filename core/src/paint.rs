// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::edit::Rings;
use crate::line_ends::{Dashes, End, Line, connect, draw};
pub const MAX_PATH_POINTS: usize = 4096;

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
pub(crate) fn hsl([r, g, b]: [f32; 3]) -> [f32; 3] {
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
pub(crate) fn rgb([h, s, l]: [f32; 3]) -> [f32; 3] {
    let a = s.clamp(0., 1.) * l.min(1. - l);
    [0., 8., 4.].map(|n| {
        let k = (n + h / 30.).rem_euclid(12.);
        l - a * (k - 3.).min(9. - k).clamp(-1., 1.)
    })
}
/// What the parts of a file say about a line apart from its colour. What one
/// of them leaves out, the next one says.
#[derive(Default, Clone)]
struct Pen {
    no_fill: bool,
    /// In EMU.
    width: Option<f32>,
    cap: Option<LineCap>,
    join: Option<LineJoin>,
    compound: Option<u8>,
    dashes: Option<Dashes>,
    ends: [Option<End>; 2],
}
impl Pen {
    fn read(line: N) -> Self {
        Self {
            no_fill: line.child("noFill").is_element(),
            width: (!line.a("w").is_empty()).then(|| line.num("w", 9525.)),
            compound: match line.a("cmpd") {
                "" => None,
                "dbl" => Some(1),
                "thickThin" => Some(2),
                "thinThick" => Some(3),
                "tri" => Some(4),
                _ => Some(0),
            },
            cap: match line.a("cap") {
                "" => None,
                "rnd" => Some(LineCap::Round),
                "sq" => Some(LineCap::Square),
                _ => Some(LineCap::Butt),
            },
            join: line.children().find_map(|n| match n.tag() {
                "round" => Some(LineJoin::Round),
                "bevel" => Some(LineJoin::Bevel),
                "miter" => Some(LineJoin::Miter),
                _ => None,
            }),
            dashes: Dashes::read(line),
            ends: ["headEnd", "tailEnd"].map(|tag| End::read(line, tag)),
        }
    }
    fn or(self, next: Self) -> Self {
        Self {
            no_fill: self.no_fill || next.no_fill,
            width: self.width.or(next.width),
            compound: self.compound.or(next.compound),
            cap: self.cap.or(next.cap),
            join: self.join.or(next.join),
            dashes: self.dashes.or(next.dashes),
            ends: [self.ends[0].or(next.ends[0]), self.ends[1].or(next.ends[1])],
        }
    }
    /// In pixels, and at least `thinnest` EMU.
    fn width(&self, thinnest: f32) -> f32 {
        self.width.unwrap_or(9525.).clamp(thinnest, 2438400.) / 9525.
    }
}
#[derive(Default, Clone)]
pub struct Theme {
    pub colors: HashMap<String, Color>,
    pub map: HashMap<String, String>,
    pub major: String,
    pub major_cs: String,
    pub minor_cs: String,
    pub minor: String,
    pub major_ea: String,
    pub minor_ea: String,
    /// The lines that the style of a shape chooses from.
    lines: Vec<Pen>,
    fills: Vec<String>,
    backgrounds: Vec<String>,
}
impl Theme {
    pub fn new(root: N) -> Self {
        let [major, minor] = ["majorFont", "minorFont"].map(|set| root.find(set));
        let face = |set: N, tag| set.child(tag).a("typeface").to_owned();
        // Without a font for all of them, Arabic has one among those that
        // Office names for each script.
        let complex = |set: N| match set.child("cs").a("typeface") {
            "" => set
                .children()
                .find(|n| n.tag() == "font" && n.a("script") == "Arab")
                .map_or("", |n| n.a("typeface"))
                .to_owned(),
            name => name.to_owned(),
        };
        // The one font of a presentation made here stands for "no choice".
        let latin = |set: N| {
            let name = face(set, "latin");
            let own = root.find("theme").a("name") == "Shara2e7" && name == "DejaVu Sans";
            if own { String::new() } else { name }
        };
        // Keep small style fragments so phClr is evaluated per shape, after
        // the master and slide colour maps have been applied.
        let styles = |tag| {
            root.find(tag)
                .children()
                .filter(Node::is_element)
                .take(32)
                .map(|n| {
                    let raw = &n.document().input_text()[n.range()];
                    if raw.len() > 32768 {
                        return String::new();
                    }
                    let mut xml = String::from("<x");
                    for ns in n.namespaces().take(32) {
                        if let Some(name) = ns.name().filter(|name| *name != "xml") {
                            xml.push_str(&format!(
                                r#" xmlns:{name}="{}""#,
                                crate::keep::escape(ns.uri())
                            ));
                        }
                    }
                    format!("{xml}>{raw}</x>")
                })
                .collect()
        };
        let mut t = Self {
            fills: styles("fillStyleLst"),
            backgrounds: styles("bgFillStyleLst"),
            major_cs: complex(major),
            minor_cs: complex(minor),
            major: latin(major),
            minor: latin(minor),
            major_ea: face(major, "ea"),
            minor_ea: face(minor, "ea"),
            lines: root
                .find("lnStyleLst")
                .children()
                .filter(|n| n.tag() == "ln")
                .map(Pen::read)
                .collect(),
            ..Default::default()
        };
        for n in root.find("clrScheme").children().filter(Node::is_element) {
            if let Some(c) = t.color(n) {
                t.colors.insert(n.tag().into(), c);
            }
        }
        t
    }
    /// The font behind a name, which can stand for one of the theme.
    pub fn typeface<'a>(&'a self, name: &'a str) -> &'a str {
        match name {
            "+mj-lt" => &self.major,
            "+mn-lt" => &self.minor,
            "+mj-cs" => &self.major_cs,
            "+mn-cs" => &self.minor_cs,
            "+mj-ea" => &self.major_ea,
            "+mn-ea" => &self.minor_ea,
            _ => name,
        }
    }
    /// A colour of the theme by its name.
    pub fn scheme(&self, name: &str) -> Color {
        let key = self
            .map
            .get(name)
            .map(String::as_str)
            .unwrap_or(match name {
                "tx1" => "dk1",
                "bg1" => "lt1",
                "tx2" => "dk2",
                "bg2" => "lt2",
                _ => name,
            });
        self.colors.get(key).copied().unwrap_or(if key == "lt1" {
            [255; 4]
        } else {
            [0, 0, 0, 255]
        })
    }
    pub fn color(&self, n: N) -> Option<Color> {
        let base = n.children().find(|c| {
            matches!(
                c.tag(),
                "srgbClr" | "schemeClr" | "sysClr" | "scrgbClr" | "prstClr"
            )
        })?;
        self.color_value(base)
    }

    pub(crate) fn color_value(&self, base: N) -> Option<Color> {
        let v = base.a("val");
        let c = match base.tag() {
            "schemeClr" => self.scheme(v),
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
            channels = ["r", "g", "b"].map(|k| srgb((base.pct(k, 0.) / 100000.).clamp(0., 1.)))
        }
        for op in base.children().filter(Node::is_element).take(64) {
            let k = op.pct("val", 100000.) / 100000.;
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
    pub fn styled_fill(&self, reference: N, b: Box2) -> Option<Fill> {
        let idx = reference.num("idx", 0.) as usize;
        if idx == 0 || idx == 1000 {
            return None;
        }
        let color = self.color(reference)?;
        let xml = if idx > 1000 {
            self.backgrounds.get(idx - 1001)
        } else {
            self.fills.get(idx - 1)
        };
        if let Some(xml) = xml
            && let Ok(doc) = roxmltree::Document::parse(xml)
        {
            let root = doc.root_element();
            if root.child("noFill").is_element() {
                return None;
            }
            let mut local = Theme {
                map: self.map.clone(),
                colors: self.colors.clone(),
                ..Default::default()
            };
            local.colors.insert("phClr".into(), color);
            if let Some(fill) = local.fill(root, b) {
                return Some(fill);
            }
        }
        Some(Fill::Solid(color))
    }
    pub fn fill(&self, n: N, b: Box2) -> Option<Fill> {
        self.filled(n, b, true)
    }
    /// The fill of letters. Each has a small part of the box, so a gradient with rings is
    /// one of circles.
    pub(crate) fn letters(&self, n: N, b: Box2) -> Option<Fill> {
        self.filled(n, b, false)
    }
    fn filled(&self, n: N, b: Box2, whole: bool) -> Option<Fill> {
        let pattern = n.child("pattFill");
        if pattern.is_element() {
            let fg = self.color(pattern.child("fgClr")).unwrap_or(INK);
            let bg = self.color(pattern.child("bgClr")).unwrap_or([255; 4]);
            return Some(tile(pattern.a("prst"), fg, bg));
        }
        let g = n.child("gradFill");
        if g.is_element() {
            let mut stops = g
                .child("gsLst")
                .children()
                .filter_map(|s| Some((s.pct("pos", 0.) / 100000., self.color(s)?)))
                .take(64)
                .collect::<Vec<_>>();
            stops.sort_by(|a, b| a.0.total_cmp(&b.0));
            if stops.len() > 1 && g.child("path").is_element() {
                let path = g.child("path");
                let focus = crate::edit::Radial::place(path);
                let oval = n.child("prstGeom").a("prst") == "ellipse";
                return Some(match crate::edit::Radial::read(path).rings {
                    Rings::Shape if whole && oval => rings(b, true, focus, stops),
                    Rings::Rect | Rings::Shape if whole => rings(b, false, focus, stops),
                    _ => radial(b, focus, stops),
                });
            }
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
    /// The colour of a line and how it is drawn. `lines` are the ones of the
    /// object, its layout and its master, and `style` is what its style says
    /// about lines. The first that says something about a thing decides.
    fn pen(&self, lines: &[N], style: N) -> Option<(Color, Pen)> {
        let lines = lines.iter().filter(|n| n.is_element());
        let index = style.num("idx", 0.);
        let styled = index >= 1.;
        let ink = lines.clone().next().map(|_| INK);
        if !styled && ink.is_none() {
            return None;
        }
        let paint = lines
            .clone()
            .flat_map(|n| n.children())
            .find(|n| matches!(n.tag(), "noFill" | "solidFill" | "gradFill" | "pattFill"));
        let named = styled.then(|| self.lines.get(index as usize - 1)).flatten();
        let color = match paint.map(|n| (n, n.tag())) {
            Some((_, "noFill")) => None,
            Some((n, "solidFill")) => self.color(n).or(ink),
            None if !styled || named.is_some_and(|pen| pen.no_fill) => {
                crate::diagnostics::Event::NoOutline.record();
                None
            }
            None => self.color(style).or(ink),
            _ => ink,
        }?;
        let pen = lines
            .map(|n| Pen::read(*n))
            .fold(Pen::default(), Pen::or)
            .or(named.cloned().unwrap_or_default());
        Some((color, pen))
    }
    /// The colour and the width of a line as the file has them, from the same
    /// as [`Self::pen`]. [`Self::line`] draws a very thin one wider, so that
    /// it is seen.
    pub fn outline(&self, lines: &[N], style: N) -> Option<([u8; 4], f32)> {
        let (color, pen) = self.pen(lines, style)?;
        Some((color, pen.width(1.)))
    }
    pub fn line(&self, lines: &[N], style: N) -> Option<Line> {
        let (color, pen) = self.pen(lines, style)?;
        let (width, cap) = (pen.width(4762.5), pen.cap.unwrap_or(LineCap::Butt));
        let dashes = pen.dashes.as_ref();
        Some(Line {
            stroke: Stroke {
                cap,
                join: pen.join.unwrap_or(LineJoin::Miter),
                width,
                color,
                dash: dashes.map_or(vec![], |dashes| dashes.lengths(width, cap)),
                ..Default::default()
            },
            compound: pen.compound.unwrap_or_default(),
            ends: pen.ends.map(|end| end.filter(End::is_seen)),
        })
    }
}

/// Circles around a place in the box, given in parts of it. The last colour is at the
/// farthest corner.
pub(crate) fn radial(b: Box2, (fx, fy): (f32, f32), stops: Vec<(f32, Color)>) -> Fill {
    let (x, y) = (b.x + b.w * fx, b.y + b.h * fy);
    let far = |at: f32, from: f32, size: f32| (at - from).abs().max((from + size - at).abs());
    Fill::Radial {
        center: (x, y),
        radius: far(x, b.x, b.w).hypot(far(y, b.y, b.h)).max(0.01),
        stops,
    }
}

/// Rings of the form of the box around a place in it: rectangles, or ovals. The first colour
/// is at that place and the last one at the sides. A fill has no such gradient, so this is a
/// small picture, which is stretched over the box and is smooth.
pub(crate) fn rings(b: Box2, oval: bool, (fx, fy): (f32, f32), stops: Vec<(f32, Color)>) -> Fill {
    let side = |size: f32| (size / 4.).clamp(16., 128.) as u32;
    let (width, height) = (side(b.w), side(b.h));
    // How far a place is on the way from the focus to the side behind it.
    let way = |at: f32, from: f32| {
        let room = if at < from { from } else { 1. - from };
        (at - from).abs() / room.abs().max(1e-4)
    };
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let down = way((y as f32 + 0.5) / height as f32, fy);
        for x in 0..width {
            let across = way((x as f32 + 0.5) / width as f32, fx);
            let at = if oval {
                across.hypot(down)
            } else {
                across.max(down)
            };
            rgba.extend_from_slice(&shade(&stops, at));
        }
    }
    Fill::Image {
        width,
        height,
        rgba: rgba.into(),
        repeat: false,
    }
}

/// The colour of a gradient at a place from 0 to 1, premultiplied.
fn shade(stops: &[(f32, Color)], at: f32) -> Color {
    let next = stops.iter().position(|stop| stop.0 >= at);
    let next = next.unwrap_or(stops.len().saturating_sub(1));
    let (Some(from), Some(to)) = (stops.get(next.saturating_sub(1)), stops.get(next)) else {
        return [0; 4];
    };
    let part = ((at - from.0) / (to.0 - from.0).max(1e-6)).clamp(0., 1.);
    let mix = |i: usize| {
        let (from, to) = (f32::from(from.1[i]), f32::from(to.1[i]));
        from + (to - from) * part
    };
    let alpha = mix(3);
    let ink = |i: usize| (mix(i) * alpha / 255.).round() as u8;
    [ink(0), ink(1), ink(2), alpha.round() as u8]
}

type PicKey = (String, [i32; 9], bool);
const PICTURE_CACHE_PIXELS: usize = 32 * MIB;

/// Bounded LRU cache of decoded picture fills. Evicts oldest entries rather than
/// rejecting new pictures so long photo decks keep every slide's artwork.
pub struct Pictures {
    variants: HashMap<PicKey, (u64, usize, Fill)>,
    pixels: usize,
    tick: u64,
    limit: usize,
}
impl Default for Pictures {
    fn default() -> Self {
        Self {
            variants: HashMap::new(),
            pixels: 0,
            tick: 0,
            limit: PICTURE_CACHE_PIXELS,
        }
    }
}
impl Pictures {
    fn get(&mut self, id: &PicKey) -> Option<Fill> {
        let entry = self.variants.get_mut(id)?;
        self.tick = self.tick.wrapping_add(1);
        entry.0 = self.tick;
        Some(entry.2.clone())
    }
    fn insert(&mut self, id: PicKey, area: usize, fill: Fill) {
        if let Some((_, old_area, _)) = self.variants.remove(&id) {
            self.pixels = self.pixels.saturating_sub(old_area);
        }
        if area > self.limit {
            return;
        }
        while !self.variants.is_empty() && self.pixels + area > self.limit {
            if let Some(oldest) = self
                .variants
                .iter()
                .min_by_key(|(_, (t, _, _))| *t)
                .map(|(k, _)| k.clone())
            {
                if let Some((_, old_area, _)) = self.variants.remove(&oldest) {
                    self.pixels = self.pixels.saturating_sub(old_area);
                }
            } else {
                break;
            }
        }
        self.tick = self.tick.wrapping_add(1);
        self.pixels += area;
        self.variants.insert(id, (self.tick, area, fill));
    }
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
    adjusted_picture(
        key,
        data,
        crop,
        target,
        alpha,
        repeat,
        budget,
        Default::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn adjusted_picture(
    key: &str,
    data: &[u8],
    crop: [f32; 4],
    target: [f32; 4],
    alpha: f32,
    repeat: bool,
    budget: &mut Budget,
    effects: crate::edit::PictureEffects,
) -> Result<Fill> {
    let [l, t, r, b] = crop.map(|x| x.clamp(-8., 1.));
    let [dl, dt, dr, db] = target.map(|x| x.clamp(-8., 1.));
    let id = (
        format!("{key}:{effects:?}"),
        [l, t, r, b, dl, dt, dr, db, alpha].map(|x| (x * 100000.).round() as i32),
        repeat,
    );
    if let Some(fill) = budget.pictures.get(&id) {
        return Ok(fill);
    }
    budget.spend(data.len())?;
    let vector = crate::edit::ImageFormat::of(data)
        .filter(|f| f.vector())
        .map(|f| f.rasterize(data))
        .transpose()?;
    let mut reader = image::ImageReader::new(Cursor::new(data)).with_guessed_format()?;
    let format = reader.format();
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * MIB as u64);
    reader.limits(limits);
    use image::ImageDecoder;
    let decoder = if vector.is_none() {
        Some(reader.into_decoder()?)
    } else {
        None
    };
    let (w, h) = if let Some(img) = &vector {
        (img.width(), img.height())
    } else {
        decoder.as_ref().context("image decoder")?.dimensions()
    };
    ensure!(
        w > 0 && h > 0 && w <= 8192 && h <= 8192 && u64::from(w) * u64::from(h) <= 16_777_216,
        "picture dimensions"
    );
    let (cw, ch, tw, th) = (1. - l - r, 1. - t - b, 1. - dl - dr, 1. - dt - db);
    ensure!(cw > 0. && ch > 0. && tw > 0. && th > 0., "empty picture");
    let (ow, oh) = (w as f32 * cw / tw, h as f32 * ch / th);
    let scale = (4096. / ow.max(oh))
        .min(((3 * MIB) as f32 / (ow * oh)).sqrt())
        .min(1.);
    let width = (ow * scale).floor().max(1.) as u32;
    let height = (oh * scale).floor().max(1.) as u32;
    let area = (width * height) as usize;
    ensure!(area <= 4_194_304, "picture memory");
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
            let output = pixels[offset..].as_chunks_mut::<4>().0.iter_mut().zip(&xs);
            if channels == 3 && alpha == 1. && effects == crate::edit::PictureEffects::default() {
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
                dst[3] = a;
                effects.adjust(dst);
                let opacity = (dst[3] as f32 * alpha).round() as u8;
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
    } else if format == Some(image::ImageFormat::Jpeg) && w * h > 4_194_304 {
        let mut jpg = jpeg_decoder::Decoder::new(data);
        jpg.set_max_decoding_buffer_size(64 * MIB);
        let (sw, sh) = jpg.scale((w / 2) as u16, (h / 2) as u16)?;
        let raw = jpg.decode()?;
        let fmt = jpg.info().context("jpeg metadata")?.pixel_format;
        match fmt {
            jpeg_decoder::PixelFormat::L8 => {
                draw(sw.into(), sh.into(), 1, &mut |sy, line| {
                    let n = line.len();
                    let i = sy as usize * n;
                    line.copy_from_slice(raw.get(i..i + n).context("jpeg row")?);
                    Ok(())
                })?;
            }
            jpeg_decoder::PixelFormat::RGB24 => {
                draw(sw.into(), sh.into(), 3, &mut |sy, line| {
                    let n = line.len();
                    let i = sy as usize * n;
                    line.copy_from_slice(raw.get(i..i + n).context("jpeg row")?);
                    Ok(())
                })?;
            }
            jpeg_decoder::PixelFormat::CMYK32 => {
                // jpeg-decoder emits [C, M, Y, K] ink values for both Adobe CMYK and YCCK.
                draw(sw.into(), sh.into(), 3, &mut |sy, line| {
                    let row_bytes = sw as usize * 4;
                    let i = sy as usize * row_bytes;
                    let src = raw.get(i..i + row_bytes).context("jpeg row")?;
                    for (dst, px) in line
                        .as_chunks_mut::<3>()
                        .0
                        .iter_mut()
                        .zip(src.as_chunks::<4>().0)
                    {
                        let k = 255 - u16::from(px[3]);
                        dst[0] = (((255 - u16::from(px[0])) * k + 127) / 255) as u8;
                        dst[1] = (((255 - u16::from(px[1])) * k + 127) / 255) as u8;
                        dst[2] = (((255 - u16::from(px[2])) * k + 127) / 255) as u8;
                    }
                    Ok(())
                })?;
            }
            jpeg_decoder::PixelFormat::L16 => {
                draw(sw.into(), sh.into(), 1, &mut |sy, line| {
                    let row_bytes = sw as usize * 2;
                    let i = sy as usize * row_bytes;
                    let src = raw.get(i..i + row_bytes).context("jpeg row")?;
                    for (dst, px) in line.iter_mut().zip(src.as_chunks::<2>().0) {
                        *dst = px[0];
                    }
                    Ok(())
                })?;
            }
        }
    } else {
        let img = match vector {
            Some(img) => img,
            None => image::DynamicImage::from_decoder(decoder.context("image decoder")?)?,
        }
        .into_rgba8();
        draw(w, h, 4, &mut |sy, line| {
            let n = line.len();
            let i = sy as usize * n;
            line.copy_from_slice(img.get(i..i + n).context("image row")?);
            Ok(())
        })?;
    }
    let fill = Fill::Image {
        width,
        height,
        rgba: pixels.into(),
        repeat,
    };
    budget.pictures.insert(id, area, fill.clone());
    Ok(fill)
}
#[allow(clippy::too_many_arguments)]
pub fn shape(
    items: &mut Vec<Item>,
    b: Box2,
    name: &str,
    fill: Option<Fill>,
    line: Option<Line>,
    geom: Option<N>,
    budget: &mut Budget,
    truncated: &mut bool,
) -> Result<()> {
    if b.w <= 0. || b.h <= 0. {
        return Ok(());
    }
    if let Some(g) = geom.filter(|g| g.tag() == "custGeom") {
        for path in g.child("pathLst").children().filter(|n| n.tag() == "path") {
            let mut pb = PathBuilder::new();
            let sx = b.w / path.num("w", b.w * 9525.).max(1.);
            let sy = b.h / path.num("h", b.h * 9525.).max(1.);
            let mut path_pts = 0usize;
            for cmd in path.children().filter(Node::is_element) {
                let pts = cmd
                    .children()
                    .filter(|n| n.tag() == "pt")
                    .map(|p| (b.x + sx * p.num("x", 0.), b.y + sy * p.num("y", 0.)))
                    .take(3)
                    .collect::<Vec<_>>();
                let add = match (cmd.tag(), pts.as_slice()) {
                    ("moveTo", [_]) | ("lnTo", [_]) => 1,
                    ("quadBezTo", [_, _]) => 2,
                    ("cubicBezTo", [_, _, _]) => 3,
                    ("close", _) => 0,
                    _ => continue,
                };
                if path_pts + add > MAX_PATH_POINTS || budget.points < add {
                    *truncated = true;
                    break;
                }
                path_pts += add;
                budget.points -= add;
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
                let shape = Shape {
                    role: PresetPathFill::Normal,
                    rule: FillRule::Winding,
                    path,
                    fill: fill.clone(),
                    stroke: None,
                };
                match &line {
                    Some(line) => draw(items, shape, line.clone(), budget),
                    None => items.push(Item::Shape(shape)),
                }
            }
            if budget.points == 0 {
                break;
            }
        }
        return Ok(());
    }
    let adj = geom.map_or(vec![], adjustments);
    for mut s in crate::ready_shapes::layers(if name.is_empty() { "rect" } else { name }, b, &adj)
        .or_else(|_| preset("rect", b, &[]))?
    {
        if let Some(Fill::Solid(c)) = fill {
            s.recolor(c)
        } else if s.role != PresetPathFill::None {
            s.fill = fill.clone()
        }
        match (s.stroke.take(), &line) {
            (Some(_), Some(line)) => draw(items, s, line.clone(), budget),
            _ => items.push(Item::Shape(s)),
        }
    }
    Ok(())
}

fn adjustments<'a>(geom: N<'a>) -> Vec<(&'a str, f64)> {
    let list = geom.child("avLst").children();
    list.filter_map(|n| Some((n.a("name"), n.a("fmla").strip_prefix("val ")?.parse().ok()?)))
        .take(32)
        .collect()
}

/// A line between two shapes: straight, or around corners or in curves as its
/// geometry says.
pub fn connector(items: &mut Vec<Item>, b: Box2, geom: N, line: Line, budget: &mut Budget) {
    let name = geom.a("prst");
    if (name.starts_with("bentConnector") || name.starts_with("curvedConnector"))
        && let Ok(layers) = crate::ready_shapes::layers(name, b, &adjustments(geom))
    {
        for mut shape in layers {
            shape.fill = None;
            draw(items, shape, line.clone(), budget);
        }
        return;
    }
    connect(items, [(b.x, b.y), (b.x + b.w, b.y + b.h)], line, budget);
}

/// A single repeating, unscaled DrawingML hatch tile. Keep alpha in both inks.
pub(crate) fn tile(name: &str, fg: Color, bg: Color) -> Fill {
    let mut pixels = Vec::with_capacity(256);
    let premultiply = |[r, g, b, a]: Color| {
        let channel = |v: u8| ((u16::from(v) * u16::from(a) + 127) / 255) as u8;
        [channel(r), channel(g), channel(b), a]
    };
    let [fg, bg] = [fg, bg].map(premultiply);
    let density = name
        .strip_prefix("pct")
        .and_then(|n| n.parse::<usize>().ok());
    for y in 0usize..8 {
        for x in 0usize..8 {
            let d = (8 + x - y) % 8;
            let a = (x + y) % 8;
            let diamond = x.abs_diff(4) + y.abs_diff(4);
            let on = match name {
                "horz" => y == 0,
                "vert" => x == 0,
                "cross" | "lgGrid" => x == 0 || y == 0,
                "dnDiag" => d == 0,
                "upDiag" => a == 0,
                "diagCross" => a == 0 || d == 0,
                "smCheck" => (x / 2 + y / 2).is_multiple_of(2),
                "lgCheck" => (x / 4 + y / 4).is_multiple_of(2),
                "ltHorz" => y.is_multiple_of(4),
                "ltVert" => x.is_multiple_of(4),
                "dkHorz" => y % 4 < 2,
                "dkVert" => x % 4 < 2,
                "narHorz" => y.is_multiple_of(2),
                "narVert" => x.is_multiple_of(2),
                "dashHorz" => y.is_multiple_of(4) && (x + y) % 8 < 5,
                "dashVert" => x.is_multiple_of(4) && (x + y) % 8 < 5,
                "ltDnDiag" => d.is_multiple_of(4),
                "ltUpDiag" => a.is_multiple_of(4),
                "dkDnDiag" => d % 4 < 2,
                "dkUpDiag" => a % 4 < 2,
                "wdDnDiag" => d < 3,
                "wdUpDiag" => a < 3,
                "dashDnDiag" => d.is_multiple_of(4) && x < 5,
                "dashUpDiag" => a.is_multiple_of(4) && x < 5,
                "smGrid" => x.is_multiple_of(4) || y.is_multiple_of(4),
                "dotGrid" => {
                    (x.is_multiple_of(4) || y.is_multiple_of(4)) && (x + y).is_multiple_of(2)
                }
                "smConfetti" => (x * 3 + y * 5).is_multiple_of(11),
                "lgConfetti" => (x / 2 * 3 + y / 2 * 5).is_multiple_of(7),
                "horzBrick" => y.is_multiple_of(4) || x == y / 4 * 4,
                "diagBrick" => d.is_multiple_of(4) || a == d / 4 * 4,
                "solidDmnd" => diamond <= 3,
                "openDmnd" => diamond == 4,
                "dotDmnd" => diamond == 4 && x.is_multiple_of(2),
                "plaid" => x < 2 || y < 2 || (x + y).is_multiple_of(2),
                "sphere" => matches!(x.abs_diff(4).pow(2) + y.abs_diff(4).pow(2), 9..=15),
                "weave" => {
                    if (x / 4 + y / 4).is_multiple_of(2) {
                        a % 4 < 2
                    } else {
                        d % 4 < 2
                    }
                }
                "divot" => y % 4 == x.abs_diff(4) && y % 4 < 2,
                "shingle" => y == x.abs_diff(4) || x == 0 && y >= 4,
                "wave" => y % 4 == [1, 0, 0, 1, 2, 3, 3, 2][x],
                "trellis" => a < 2 || d < 2,
                "zigZag" => y % 4 == x.abs_diff(4) % 4,
                _ => {
                    // Bayer thresholds distribute sparse and dense dots uniformly.
                    let rank = (0..3).fold(0, |v, i| {
                        v * 4 + [0, 2, 3, 1][((x >> i) & 1) + 2 * ((y >> i) & 1)]
                    });
                    rank * 100 < density.unwrap_or(50).min(100) * 64
                }
            };
            pixels.extend_from_slice(if on { &fg } else { &bg });
        }
    }
    Fill::Image {
        width: 8,
        height: 8,
        rgba: pixels.into(),
        repeat: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn patterns_have_transparent_gaps_and_premultiplied_foreground() {
        for name in crate::edit::PATTERNS {
            let Fill::Image {
                width,
                height,
                rgba,
                repeat,
            } = tile(name, [255, 0, 0, 128], [0; 4])
            else {
                panic!("not a tile")
            };
            assert_eq!((width, height, repeat), (8, 8, true));
            assert!(
                rgba.as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p == &[128, 0, 0, 128]),
                "{name}"
            );
            assert!(
                rgba.as_chunks::<4>().0.iter().any(|p| p == &[0; 4]),
                "{name}"
            );
        }
    }

    #[test]
    fn theme_gradient_uses_reference_color_and_physical_direction() {
        let doc=roxmltree::Document::parse(r#"<theme><fillStyleLst><gradFill><gsLst><gs pos="0"><schemeClr val="phClr"/></gs><gs pos="100000"><srgbClr val="FFFFFF"/></gs></gsLst><lin ang="0"/></gradFill></fillStyleLst><fillRef idx="1"><srgbClr val="123456"/></fillRef></theme>"#).unwrap();
        let root = doc.root_element();
        let theme = Theme::new(root);
        let Some(Fill::Linear { start, end, stops }) =
            theme.styled_fill(root.child("fillRef"), Box2::new(20., 10., 100., 50.))
        else {
            panic!("lost gradient")
        };
        assert_eq!(start, (20., 35.));
        assert_eq!(end, (120., 35.));
        assert_eq!(stops[0].1, [18, 52, 86, 255]);
    }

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
        let mut pics = Pictures::default();
        let mut budget = Budget {
            pictures: &mut pics,
            dropped_picture: false,
            work: 1024,
            pixels: 1,
            glyphs: 0,
            points: 0,
            dashes: 0.,
            glass: 0.,
            line_samples: HashMap::new(),
            placed: Transform::identity(),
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

    #[test]
    fn pictures_lru_evicts_oldest() {
        let mut cache = Pictures {
            limit: 4,
            ..Default::default()
        };
        let fill = |v: u8| Fill::Image {
            width: 2,
            height: 1,
            rgba: vec![v; 8].into(),
            repeat: false,
        };
        let k = |s: &str| (s.to_owned(), [0; 9], false);
        cache.insert(k("a"), 2, fill(1));
        cache.insert(k("b"), 2, fill(2));
        // Touch "a" so "b" is LRU
        assert!(cache.get(&k("a")).is_some());
        cache.insert(k("c"), 2, fill(3));
        assert!(cache.get(&k("a")).is_some());
        assert!(cache.get(&k("b")).is_none());
        assert!(cache.get(&k("c")).is_some());
        assert_eq!(cache.pixels, 4);
    }
}
