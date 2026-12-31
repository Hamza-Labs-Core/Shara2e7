// SPDX-License-Identifier: MPL-2.0
//! Pictures on slides: reading a picture file, placing it, cropping it and
//! replacing it. A crop never touches the file, so it can always be undone.
use super::*;
use image::{DynamicImage, ImageEncoder, metadata::Orientation};

/// Largest picture file that is read before it is made smaller.
pub const MAX_PICTURE_FILE_BYTES: usize = 64 * 1024 * 1024;
/// A picture as wide as a widescreen slide at 220 pixels per inch, the size
/// PowerPoint keeps by default.
const LONG_EDGE: u32 = 2933;
const KEEP_BYTES: usize = 4 * 1024 * 1024;
/// The smallest visible part of a cropped picture, in CSS pixels.
const MIN_VISIBLE: f32 = 1.;

/// Why a picture cannot be used. The window turns it into a sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureError {
    /// Not a picture, or a format that is not read.
    Unsupported,
    Damaged,
    TooLarge,
    /// The slide holds as many picture pixels as can be drawn.
    SlideFull,
    /// The presentation holds as many bytes of pictures as can be saved.
    DeckFull,
}

impl std::fmt::Display for PictureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unsupported => "unsupported picture format",
            Self::Damaged => "damaged picture",
            Self::TooLarge => "picture too large",
            Self::SlideFull => "slide aggregate image pixel budget exceeded",
            Self::DeckFull => "deck media budget exceeded",
        })
    }
}
impl std::error::Error for PictureError {}

/// The part cut from each side, as a fraction of the whole picture. A negative
/// value from a file leaves an empty margin on that side.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Crop {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Crop {
    pub fn is_none(self) -> bool {
        self == Self::default()
    }

    pub(crate) fn valid(self) -> bool {
        let edges = [self.left, self.top, self.right, self.bottom];
        edges.iter().all(|e| (-8.0..1.0).contains(e))
            && self.left + self.right <= 0.999
            && self.top + self.bottom <= 0.999
    }

    /// The size of the whole picture whose visible part has this size.
    pub fn whole(self, w: f32, h: f32) -> (f32, f32) {
        (
            w / (1. - self.left - self.right),
            h / (1. - self.top - self.bottom),
        )
    }
}

impl ImageFormat {
    pub(crate) fn vector(self) -> bool {
        matches!(self, Self::Svg | Self::Emf | Self::Wmf)
    }

    /// Resolve only embedded images. A presentation must never read paths from SVG.
    pub(crate) fn rasterize(self, bytes: &[u8]) -> Result<DynamicImage> {
        use resvg::{tiny_skia, usvg};
        ensure!(bytes.len() <= MAX_IMAGE_BYTES, "vector image too large");
        let rendered;
        let xml = if self == Self::Svg {
            std::str::from_utf8(bytes)?
        } else {
            let mut options = metafile::RenderOptions::default();
            options.limits.max_svg_bytes = 16 * 1024 * 1024;
            options.limits.max_pixels = 16_777_216;
            rendered = metafile::to_svg(bytes, options)?;
            &rendered.svg
        };
        let mut options = usvg::Options::default();
        #[cfg(feature = "bundled-fonts")]
        if xml.contains("<text") {
            for family in ["Carlito", "Noto Naskh Arabic"] {
                let face = nosos_text::Font::resolve(family, false, false).face();
                options
                    .fontdb_mut()
                    .load_font_data(face.raw_face().data.to_vec());
            }
            options.font_family = "Carlito".into();
            options.fontdb_mut().set_sans_serif_family("Carlito");
        }
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let tree = usvg::Tree::from_str(xml, &options)?;
        let size = tree.size();
        let scale = (LONG_EDGE as f32 / size.width().max(size.height())).min(1.);
        let (w, h) = (
            (size.width() * scale).round().max(1.) as u32,
            (size.height() * scale).round().max(1.) as u32,
        );
        let mut map = tiny_skia::Pixmap::new(w, h).context("vector dimensions")?;
        resvg::render(
            &tree,
            tiny_skia::Transform::from_scale(scale, scale),
            &mut map.as_mut(),
        );
        let mut pixels = map.take();
        for p in pixels.as_chunks_mut::<4>().0 {
            let a = u16::from(p[3]);
            if a != 0 && a != 255 {
                for c in &mut p[..3] {
                    *c = ((u16::from(*c) * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        Ok(image::RgbaImage::from_raw(w, h, pixels)
            .context("vector pixels")?
            .into())
    }

    pub fn decode(self, bytes: &[u8]) -> Result<DynamicImage> {
        if self.vector() {
            self.rasterize(bytes)
        } else {
            Ok(image::load_from_memory(bytes)?)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Recolor {
    #[default]
    Original,
    Grayscale,
    Duotone([u8; 3], [u8; 3]),
}

/// The shapes a picture can be cut to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mask {
    #[default]
    Rectangle,
    RoundedRectangle,
    Oval,
    Triangle,
    Diamond,
    Pentagon,
    Hexagon,
    Octagon,
    Star5,
    RightArrow,
    Chevron,
    Heart,
    /// One that a file has and that is not offered here. It stays until another is chosen.
    Other,
}

impl Mask {
    pub const ALL: [Self; 12] = [
        Self::Rectangle,
        Self::RoundedRectangle,
        Self::Oval,
        Self::Triangle,
        Self::Diamond,
        Self::Pentagon,
        Self::Hexagon,
        Self::Octagon,
        Self::Star5,
        Self::RightArrow,
        Self::Chevron,
        Self::Heart,
    ];

    /// The name of its preset geometry.
    pub fn id(self) -> &'static str {
        match self {
            Self::Rectangle | Self::Other => "rect",
            Self::RoundedRectangle => "roundRect",
            Self::Oval => "ellipse",
            Self::Triangle => "triangle",
            Self::Diamond => "diamond",
            Self::Pentagon => "pentagon",
            Self::Hexagon => "hexagon",
            Self::Octagon => "octagon",
            Self::Star5 => "star5",
            Self::RightArrow => "rightArrow",
            Self::Chevron => "chevron",
            Self::Heart => "heart",
        }
    }

    pub fn find(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|mask| mask.id() == id)
    }

    /// Whether a picture in this box shows anything at a point of it.
    pub fn covers(self, b: Box2, x: f32, y: f32) -> bool {
        if matches!(self, Self::Rectangle | Self::Other) {
            return true;
        }
        let Ok(layers) = crate::ready_shapes::layers(self.id(), b, &[]) else {
            return true;
        };
        layers.iter().any(|layer| turns(&layer.path, (x, y)) != 0)
    }

    pub fn name(self, ar: bool) -> &'static str {
        let (english, arabic) = match self {
            Self::Rectangle => ("Rectangle", "مستطيل"),
            Self::RoundedRectangle => ("Rounded rectangle", "مستطيل بزوايا مدوّرة"),
            Self::Oval => ("Oval", "بيضاوي"),
            Self::Triangle => ("Triangle", "مثلث"),
            Self::Diamond => ("Diamond", "معيّن"),
            Self::Pentagon => ("Pentagon", "خماسي"),
            Self::Hexagon => ("Hexagon", "سداسي"),
            Self::Octagon => ("Octagon", "ثماني"),
            Self::Star5 => ("Star", "نجمة"),
            Self::RightArrow => ("Right arrow", "سهم لليمين"),
            Self::Chevron => ("Chevron", "سهم زاوية"),
            Self::Heart => ("Heart", "قلب"),
            Self::Other => ("Another shape", "شكل آخر"),
        };
        if ar { arabic } else { english }
    }
}

/// How many times a path goes around a point.
fn turns(path: &crate::Path, (x, y): (f32, f32)) -> i32 {
    use crate::usvg::tiny_skia_path::PathSegment;
    const STEPS: u8 = 16;
    let mut around = 0;
    let mut edge = |from: (f32, f32), to: (f32, f32)| {
        if (from.1 <= y) != (to.1 <= y) {
            let at = from.0 + (y - from.1) / (to.1 - from.1) * (to.0 - from.0);
            if at > x {
                around += if to.1 > from.1 { 1 } else { -1 };
            }
        }
    };
    let (mut start, mut last) = ((0., 0.), (0., 0.));
    for segment in path.segments() {
        let from = last;
        match segment {
            PathSegment::MoveTo(p) => {
                edge(last, start);
                last = (p.x, p.y);
                start = last;
            }
            PathSegment::LineTo(p) => {
                last = (p.x, p.y);
                edge(from, last);
            }
            PathSegment::QuadTo(c, p) => {
                for i in 1..=STEPS {
                    let t = f32::from(i) / f32::from(STEPS);
                    let u = 1. - t;
                    let at = |a: f32, c: f32, b: f32| u * u * a + 2. * u * t * c + t * t * b;
                    let next = (at(from.0, c.x, p.x), at(from.1, c.y, p.y));
                    edge(last, next);
                    last = next;
                }
            }
            PathSegment::CubicTo(c, d, p) => {
                for i in 1..=STEPS {
                    let t = f32::from(i) / f32::from(STEPS);
                    let u = 1. - t;
                    let at = |a: f32, c: f32, d: f32, b: f32| {
                        u * u * u * a + 3. * u * u * t * c + 3. * u * t * t * d + t * t * t * b
                    };
                    let next = (at(from.0, c.x, d.x, p.x), at(from.1, c.y, d.y, p.y));
                    edge(last, next);
                    last = next;
                }
            }
            PathSegment::Close => {
                edge(last, start);
                last = start;
            }
        }
    }
    edge(last, start);
    around
}

/// Signed percentage changes, except transparency (0 to 100) and border (slide pixels).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PictureEffects {
    pub brightness: i16,
    pub contrast: i16,
    pub saturation: i16,
    pub transparency: u8,
    pub recolor: Recolor,
    pub background: Option<[u8; 3]>,
    /// The shape that the picture is cut to.
    pub mask: Mask,
    pub border: u8,
    pub border_color: [u8; 3],
}

impl PictureEffects {
    pub(super) fn validate(self) -> Result<()> {
        ensure!(
            [self.brightness, self.contrast, self.saturation]
                .into_iter()
                .all(|v| (-100..=100).contains(&v))
                && self.transparency <= 100
                && self.border <= 100,
            "picture adjustment out of range"
        );
        Ok(())
    }

    pub fn adjust(self, p: &mut [u8; 4]) {
        let original = [p[0], p[1], p[2]];
        if self.background == Some(original) {
            p[3] = 0;
        }
        p[3] = (u16::from(p[3]) * u16::from(100u8.saturating_sub(self.transparency)) + 50)
            .div_euclid(100) as u8;
        if self.brightness == 0
            && self.contrast == 0
            && self.saturation == 0
            && self.recolor == Recolor::Original
        {
            return;
        }
        let mut channels = original.map(|v| {
            ((f32::from(v) - 127.5) * (1. + f32::from(self.contrast) / 100.)
                + 127.5
                + f32::from(self.brightness) * 2.55)
                .clamp(0., 255.)
        });
        if self.saturation != 0 {
            let [h, s, l] = crate::paint::hsl(channels.map(|v| v / 255.));
            channels =
                crate::paint::rgb([h, (s + f32::from(self.saturation) / 100.).clamp(0., 1.), l])
                    .map(|v| v * 255.);
        }
        let gray = channels[0] * 0.299 + channels[1] * 0.587 + channels[2] * 0.114;
        for i in 0..3 {
            p[i] = match self.recolor {
                Recolor::Original => channels[i],
                Recolor::Grayscale => gray,
                Recolor::Duotone(a, b) => {
                    f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * gray / 255.
                }
            }
            .round() as u8;
        }
    }
}

/// A picture that is ready to go on a slide.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub format: ImageFormat,
    pub bytes: Arc<[u8]>,
    pub width: u32,
    pub height: u32,
}

impl Picture {
    /// Whether importing a raster file would reduce its dimensions or recompress it.
    pub fn needs_reduction(bytes: &[u8]) -> bool {
        if ImageFormat::of(bytes).is_none_or(ImageFormat::vector) {
            return false;
        }
        bytes.len()
            > if bytes.starts_with(b"GIF") {
                MAX_IMAGE_BYTES
            } else {
                KEEP_BYTES
            }
            || image::ImageReader::new(Cursor::new(bytes))
                .with_guessed_format()
                .ok()
                .and_then(|r| r.into_dimensions().ok())
                .is_some_and(|(w, h)| w.max(h) > LONG_EDGE)
    }

    pub fn large_bitmap(width: usize, height: usize) -> bool {
        width.max(height) > LONG_EDGE as usize
    }

    /// Read a picture file, orienting and reducing large raster images.
    /// Interactive callers should ask before reduction using `needs_reduction`.
    pub fn read(bytes: &[u8]) -> std::result::Result<Self, PictureError> {
        Self::read_with_budget(bytes, MAX_IMAGE_BYTES)
    }

    /// The second limit accounts for the space left in an already large deck.
    pub fn read_with_budget(
        bytes: &[u8],
        remaining: usize,
    ) -> std::result::Result<Self, PictureError> {
        use PictureError::*;
        if bytes.len() > MAX_PICTURE_FILE_BYTES {
            return Err(TooLarge);
        }
        if let Some(format) = ImageFormat::of(bytes).filter(|f| f.vector()) {
            if bytes.len() > MAX_IMAGE_BYTES {
                return Err(TooLarge);
            }
            let img = format.rasterize(bytes).map_err(|_| Damaged)?;
            return Ok(Self {
                format,
                bytes: bytes.into(),
                width: img.width(),
                height: img.height(),
            });
        }
        let mut reader = image::ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|_| Damaged)?;
        let source = reader.format().ok_or(Unsupported)?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(32_768);
        limits.max_image_height = Some(32_768);
        limits.max_alloc = Some(512 * 1024 * 1024);
        reader.limits(limits);
        let sort = |error: image::ImageError| match error {
            image::ImageError::Unsupported(_) => Unsupported,
            image::ImageError::Limits(_) => TooLarge,
            _ => Damaged,
        };
        let mut decoder = reader.into_decoder().map_err(sort)?;
        let (width, height) = decoder.dimensions();
        if width == 0 || height == 0 {
            return Err(Damaged);
        }
        if u64::from(width) * u64::from(height) > 120_000_000 {
            return Err(TooLarge);
        }
        if source == image::ImageFormat::Gif {
            let limit = remaining.min(MAX_IMAGE_BYTES);
            if width.max(height) <= LONG_EDGE && bytes.len() <= limit {
                // No transcoding, even above the usual photo reduction threshold.
                DynamicImage::from_decoder(decoder).map_err(sort)?;
                return Ok(Self {
                    format: ImageFormat::Gif,
                    bytes: bytes.into(),
                    width,
                    height,
                });
            }
            if let Some(animated) = smaller_gif(bytes, width, height, limit) {
                return Ok(animated);
            }
        }
        let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
        let mut img = DynamicImage::from_decoder(decoder).map_err(sort)?;
        let kept = match source {
            image::ImageFormat::Png => Some(ImageFormat::Png),
            image::ImageFormat::Jpeg => Some(ImageFormat::Jpeg),
            image::ImageFormat::Bmp => Some(ImageFormat::Bmp),
            image::ImageFormat::WebP => Some(ImageFormat::WebP),
            image::ImageFormat::Tiff => Some(ImageFormat::Tiff),
            _ => None,
        };
        if let Some(format) = kept
            && turn == Orientation::NoTransforms
            && width.max(height) <= LONG_EDGE
            && bytes.len() <= KEEP_BYTES
        {
            return Ok(Self {
                format,
                bytes: bytes.into(),
                width,
                height,
            });
        }
        if width.max(height) > LONG_EDGE {
            img = img.thumbnail(LONG_EDGE, LONG_EDGE);
        }
        img.apply_orientation(turn);
        Self::encode(img, source == image::ImageFormat::Jpeg)
    }

    /// A picture of plain pixels, as the clipboard gives it.
    pub fn from_rgba(
        width: usize,
        height: usize,
        rgba: Vec<u8>,
    ) -> std::result::Result<Self, PictureError> {
        let (w, h) = (
            u32::try_from(width).map_err(|_| PictureError::TooLarge)?,
            u32::try_from(height).map_err(|_| PictureError::TooLarge)?,
        );
        if w == 0 || h == 0 {
            return Err(PictureError::Damaged);
        }
        let mut img: DynamicImage = image::RgbaImage::from_raw(w, h, rgba)
            .ok_or(PictureError::Damaged)?
            .into();
        if w.max(h) > LONG_EDGE {
            img = img.thumbnail(LONG_EDGE, LONG_EDGE);
        }
        Self::encode(img, false)
    }

    /// Lossless where it stays small enough, except for photos.
    fn encode(mut img: DynamicImage, photo: bool) -> std::result::Result<Self, PictureError> {
        let clear = img.color().has_alpha() && img.to_rgba8().pixels().any(|p| p[3] != 255);
        loop {
            let (width, height) = (img.width(), img.height());
            for format in [ImageFormat::Png, ImageFormat::Jpeg] {
                if (format == ImageFormat::Png && photo && !clear)
                    || (format == ImageFormat::Jpeg && clear)
                {
                    continue;
                }
                let mut out = Vec::new();
                let written = if format == ImageFormat::Jpeg {
                    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).write_image(
                        &img.to_rgb8(),
                        width,
                        height,
                        image::ExtendedColorType::Rgb8,
                    )
                } else if clear {
                    image::codecs::png::PngEncoder::new(&mut out).write_image(
                        &img.to_rgba8(),
                        width,
                        height,
                        image::ExtendedColorType::Rgba8,
                    )
                } else {
                    image::codecs::png::PngEncoder::new(&mut out).write_image(
                        &img.to_rgb8(),
                        width,
                        height,
                        image::ExtendedColorType::Rgb8,
                    )
                };
                written.map_err(|_| PictureError::Damaged)?;
                if out.len() <= KEEP_BYTES {
                    return Ok(Self {
                        format,
                        bytes: out.into(),
                        width,
                        height,
                    });
                }
            }
            let edge = width.max(height) * 7 / 10;
            if edge < 256 {
                return Err(PictureError::TooLarge);
            }
            img = img.thumbnail(edge, edge);
        }
    }

    /// The size on a slide: a picture pixel is a slide pixel, made smaller to
    /// fit the given room but never larger.
    fn fit(&self, w: f32, h: f32, grow: bool) -> (f32, f32) {
        let (pw, ph) = (self.width as f32, self.height as f32);
        let scale = (w / pw).min(h / ph);
        let scale = if grow { scale } else { scale.min(1.) };
        ((pw * scale).max(1.), (ph * scale).max(1.))
    }
}

/// Work on composited frames, so local palettes, transparency, subrectangles
/// and disposal of the previous frame are resolved before resampling.
fn smaller_gif(bytes: &[u8], width: u32, height: u32, limit: usize) -> Option<Picture> {
    use image::{AnimationDecoder, codecs::gif::GifDecoder};
    let area = u64::from(width) * u64::from(height);
    if limit < 64 || area > 24_000_000 {
        return None;
    }
    // Inspect compressed blocks first. No allocation of all the canvases.
    let info = GifInfo::read(bytes)?;
    if info.frames > 4096 || info.frames * area > 320_000_000 {
        return None;
    }
    let mut edge = LONG_EDGE.min(width.max(height));
    // Limit the first attempt on noisy, poorly compressible inputs.
    if bytes.len() > limit {
        let ratio = (limit as f64 / bytes.len() as f64).sqrt();
        edge = edge.min(((width.max(height) as f64 * ratio) as u32).max(1));
    }
    loop {
        let mut encoder = GifFrames::new(limit, info.repeat).ok()?;
        let mut size = (0, 0);
        let mut count = 0;
        for frame in GifDecoder::new(Cursor::new(bytes)).ok()?.into_frames() {
            let frame = frame.ok()?;
            let delay = frame.delay();
            let pixels = DynamicImage::ImageRgba8(frame.into_buffer())
                .thumbnail(edge, edge)
                .into_rgba8();
            size = pixels.dimensions();
            if !encoder.push(pixels, delay).ok()? {
                break;
            }
            count += 1;
        }
        if count == info.frames
            && let Some(out) = encoder.finish()
        {
            return Some(Picture {
                format: ImageFormat::Gif,
                bytes: out.into(),
                width: size.0,
                height: size.1,
            });
        }
        if edge == 1 {
            return None;
        }
        edge = (edge / 2).max(1);
    }
}

// The original path drawings below are also offered under the MIT license.
// Keep their IDs stable across releases so saved pictures remain recolorable.
const ICONS: &[(&str, bool)] = &[
    ("M2 10H14V4L22 12L14 20V14H2Z", true),
    ("M2 4H17L23 10L17 16H14V23H10V16H2Z", true),
    ("M2 12L5 9L10 14L19 4L22 7L10 20Z", false),
    (
        "M12 1L15 8L23 9L17 15L19 23L12 19L5 23L7 15L1 9L9 8Z",
        false,
    ),
    ("M12 22L3 13C-4 5 6 -2 12 5C18 -2 28 5 21 13Z", false),
    ("M1 11L12 1L23 11H20V22H14V15H10V22H4V11Z", false),
    ("M12 1L24 22H0ZM11 8V15H13V8ZM11 17V19H13V17Z", false),
    ("M2 3H22V18H10L3 23V18H2Z", true),
    ("M3 20H7V12H3ZM10 20H14V4H10ZM17 20H21V8H17Z", false),
    ("M5 2H9V4H20V18H9V22H5ZM9 7V15H17V7Z", true),
];
fn drawing(index: usize, rtl: bool, [r, g, b]: [u8; 3]) -> Option<String> {
    let &(path, directional) = ICONS.get(index)?;
    let transform = if rtl && directional {
        "translate(24 0) scale(-1 1)"
    } else {
        "translate(0 0)"
    };
    Some(format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="120" viewBox="0 0 24 24" id="icon-{index}"><path fill-rule="evenodd" transform="{transform}" d="{path}" fill="#{r:02x}{g:02x}{b:02x}"/></svg>"##
    ))
}

impl Picture {
    pub fn icon(index: usize, rtl: bool, rgb: [u8; 3]) -> Result<Self> {
        Ok(Self::read(
            drawing(index, rtl, rgb).context("unknown icon")?.as_bytes(),
        )?)
    }
}

impl ElementKind {
    fn icon_parts(&self) -> Option<(usize, bool, [u8; 3])> {
        let Self::Image {
            format: ImageFormat::Svg,
            bytes,
            ..
        } = self
        else {
            return None;
        };
        if bytes.len() > 512 {
            return None;
        }
        let svg = std::str::from_utf8(bytes).ok()?;
        let index = svg
            .split_once("id=\"icon-")?
            .1
            .split_once('"')?
            .0
            .parse()
            .ok()?;
        let rtl = svg.contains("scale(-1 1)");
        let hex = svg.split_once("fill=\"#")?.1.split_once('"')?.0;
        let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
        let rgb = [r, g, b];
        (drawing(index, rtl, rgb)? == svg).then_some((index, rtl, rgb))
    }
    pub fn icon_color(&self) -> Option<[u8; 4]> {
        self.icon_parts().map(|(_, _, [r, g, b])| [r, g, b, 255])
    }
}

impl DeckSession {
    pub fn color_icon(&mut self, slide: usize, id: u64, rgb: [u8; 3]) -> Result<()> {
        let (index, rtl, _) = self
            .picture(slide, id)?
            .0
            .kind
            .icon_parts()
            .context("select an icon")?;
        let picture = Picture::icon(index, rtl, rgb)?;
        self.room_for(slide, &picture, Some(id))?;
        self.push_undo();
        if let ElementKind::Image { bytes, .. } = &mut self.slides[slide].element_mut(id)?.kind {
            *bytes = picture.bytes;
        }
        self.trim_history();
        Ok(())
    }

    /// Append in reading order. Load lazily so the deck limits also bound decoded input.
    pub fn append_album(
        &mut self,
        photos: impl IntoIterator<Item = Result<(Picture, String)>>,
        per: usize,
        captions: bool,
        rtl: bool,
    ) -> Result<usize> {
        ensure!(matches!(per, 1 | 2 | 4), "invalid album layout");
        self.together(|deck| {
            let start = deck.slide_count();
            let cols = per.min(2);
            let cw = deck.width / cols as f32;
            let ch = deck.height / (per / cols) as f32;
            let caption = if captions { (ch * 0.2).min(44.) } else { 0. };
            for (i, item) in photos.into_iter().enumerate() {
                let (photo, name) = item?;
                let slot = i % per;
                if slot == 0 {
                    deck.add_slide(None, SlideLayoutKind::Blank, rtl)?;
                }
                let at = deck.slide_count() - 1;
                let col = if rtl {
                    cols - 1 - slot % cols
                } else {
                    slot % cols
                };
                let x = col as f32 * cw;
                let y = (slot / cols) as f32 * ch;
                let (w, h) = photo.fit(cw * 0.92, ch * 0.92 - caption, true);
                let id = deck.insert_picture(at, photo)?;
                deck.resize_element(
                    at,
                    id,
                    Box2::new(x + (cw - w) / 2., y + (ch - caption - h) / 2., w, h),
                )?;
                deck.set_picture_alt(at, id, name.clone())?;
                if captions {
                    deck.add_element(
                        at,
                        Box2::new(x + cw * 0.04, y + ch - caption, cw * 0.92, caption),
                        ElementKind::Shape {
                            shape: ShapeKind::TextBox,
                            fill: None,
                            stroke: None,
                            paragraphs: vec![TextParagraph::plain(name, 16., rtl)],
                        },
                    )?;
                }
            }
            ensure!(deck.slide_count() > start, "empty album");
            Ok(deck.slide_count() - start)
        })
    }

    /// Put a picture in the middle of a slide, selected by the returned ID.
    pub fn insert_picture(&mut self, slide_index: usize, picture: Picture) -> Result<u64> {
        let slide = self
            .slide(slide_index)
            .context("slide index out of range")?;
        self.room_for(slide_index, &picture, None)?;
        let bytes = self.shared(picture.bytes.clone());
        let (w, h) = picture.fit(self.width * 0.75, self.height * 0.75, false);
        let step = (slide.elements.len() % 7) as f32 * self.width.min(self.height) * 0.025;
        let bounds = Box2::new(
            (self.width - w) / 2. + step,
            (self.height - h) / 2. + step,
            w,
            h,
        );
        self.add_element(
            slide_index,
            bounds,
            ElementKind::Image {
                format: picture.format,
                bytes,
                alt: String::new(),
                crop: Crop::default(),
                effects: Default::default(),
                lock_ratio: true,
            },
        )
    }

    /// Show another picture in the same place. The new one keeps its own
    /// proportions inside the old frame. The old crop and description, which
    /// were about the old picture, go.
    pub fn replace_picture(&mut self, slide_index: usize, id: u64, picture: Picture) -> Result<()> {
        let (el, ..) = self.picture(slide_index, id)?;
        let old = el.bounds;
        self.room_for(slide_index, &picture, Some(id))?;
        let _ = validate_image_payload(picture.format, &picture.bytes)?;
        let (w, h) = picture.fit(old.w, old.h, true);
        let (cx, cy) = old.center();
        let bounds = Box2::new(cx - w / 2., cy - h / 2., w, h);
        validate_bounds(bounds)?;
        let shared = self.shared(picture.bytes);
        self.push_undo();
        let el = self.slides[slide_index].element_mut(id)?;
        el.bounds = bounds;
        if let ElementKind::Image {
            format,
            bytes,
            alt,
            effects,
            crop,
            ..
        } = &mut el.kind
        {
            el.regions = Default::default();
            *format = picture.format;
            *bytes = shared;
            alt.clear();
            *effects = PictureEffects::default();
            *crop = Crop::default();
        }
        self.trim_history();
        Ok(())
    }

    /// Crop to the frame `next`, given like a resize of the picture: the
    /// picture itself stays where it is. The frame ends at the picture's edge.
    pub fn crop_picture(&mut self, slide_index: usize, id: u64, next: Box2) -> Result<()> {
        validate_bounds(next)?;
        let (el, crop) = self.picture(slide_index, id)?;
        let flip = el.flip;
        let crop = crop.seen(flip);
        let b = el.bounds;
        let (fw, fh) = crop.whole(b.w, b.h);
        let (sin, cos) = el.rotation_deg.to_radians().sin_cos();
        let (dx, dy) = (
            next.center().0 - b.center().0,
            next.center().1 - b.center().1,
        );
        let x = crop.left * fw + b.w / 2. + dx * cos + dy * sin - next.w / 2.;
        let y = crop.top * fh + b.h / 2. + dy * cos - dx * sin - next.h / 2.;
        self.set_picture_crop(
            slide_index,
            id,
            Crop {
                left: (x / fw).max(crop.left.min(0.)),
                top: (y / fh).max(crop.top.min(0.)),
                right: (1. - (x + next.w) / fw).max(crop.right.min(0.)),
                bottom: (1. - (y + next.h) / fh).max(crop.bottom.min(0.)),
            }
            .seen(flip),
        )
    }

    /// Set the four cuts. What stays visible keeps its size and its place.
    pub fn set_picture_crop(&mut self, slide_index: usize, id: u64, next: Crop) -> Result<()> {
        self.set_crop_and_effects(slide_index, id, next, None)
    }

    pub fn reset_picture(&mut self, slide_index: usize, id: u64) -> Result<()> {
        self.set_crop_and_effects(
            slide_index,
            id,
            Crop::default(),
            Some(PictureEffects::default()),
        )
    }

    pub fn set_picture_effects(
        &mut self,
        slide_index: usize,
        id: u64,
        effects: PictureEffects,
    ) -> Result<()> {
        let crop = self.picture(slide_index, id)?.1;
        self.set_crop_and_effects(slide_index, id, crop, Some(effects))
    }

    fn set_crop_and_effects(
        &mut self,
        slide_index: usize,
        id: u64,
        next: Crop,
        change: Option<PictureEffects>,
    ) -> Result<()> {
        let (el, crop) = self.picture(slide_index, id)?;
        let ElementKind::Image { effects: old, .. } = el.kind else {
            bail!("not a picture")
        };
        let effects = change.unwrap_or(old);
        effects.validate()?;
        ensure!(next.valid(), "nothing left of the picture");
        if effects.mask != old.mask {
            crate::diagnostics::Event::CropMask {
                crop_mask: effects.mask.id(),
                pictures: 1,
            }
            .record();
        }
        if next == crop {
            if effects != old {
                self.push_undo();
                if let ElementKind::Image {
                    effects: current, ..
                } = &mut self.slides[slide_index].element_mut(id)?.kind
                {
                    *current = effects;
                }
            }
            return Ok(());
        }
        let b = el.bounds;
        let (fw, fh) = crop.whole(b.w, b.h);
        let (w, h) = (
            fw * (1. - next.left - next.right),
            fh * (1. - next.top - next.bottom),
        );
        ensure!(
            w >= MIN_VISIBLE && h >= MIN_VISIBLE,
            "nothing left of the picture"
        );
        // The middle of the visible part moves along the picture's own axes.
        let (was, now) = (crop.seen(el.flip), next.seen(el.flip));
        let mx = fw * (now.left - was.left) + (w - b.w) / 2.;
        let my = fh * (now.top - was.top) + (h - b.h) / 2.;
        let (sin, cos) = el.rotation_deg.to_radians().sin_cos();
        let (cx, cy) = b.center();
        let bounds = Box2::new(
            cx + mx * cos - my * sin - w / 2.,
            cy + mx * sin + my * cos - h / 2.,
            w,
            h,
        );
        validate_bounds(bounds)?;
        self.push_undo();
        let el = self.slides[slide_index].element_mut(id)?;
        el.bounds = bounds;
        if let ElementKind::Image {
            crop,
            effects: style,
            ..
        } = &mut el.kind
        {
            *style = effects;
            *crop = next;
        }
        Ok(())
    }

    /// Move the picture behind its frame, as far as it still fills it.
    pub fn pan_picture(&mut self, slide_index: usize, id: u64, dx: f32, dy: f32) -> Result<()> {
        ensure!(dx.is_finite() && dy.is_finite(), "invalid translation");
        let (el, crop) = self.picture(slide_index, id)?;
        let flip = el.flip;
        let mut crop = crop.seen(flip);
        let (fw, fh) = crop.whole(el.bounds.w, el.bounds.h);
        let (sin, cos) = el.rotation_deg.to_radians().sin_cos();
        let shift = |by: f32, before: f32, after: f32| {
            by.clamp(after.min(0.) - after, before - before.min(0.))
        };
        let x = shift((dx * cos + dy * sin) / fw, crop.left, crop.right);
        let y = shift((dy * cos - dx * sin) / fh, crop.top, crop.bottom);
        if x == 0. && y == 0. {
            return Ok(());
        }
        crop.left -= x;
        crop.right += x;
        crop.top -= y;
        crop.bottom += y;
        self.push_undo();
        if let ElementKind::Image { crop: old, .. } =
            &mut self.slides[slide_index].element_mut(id)?.kind
        {
            *old = crop.seen(flip);
        }
        Ok(())
    }

    /// The description a screen reader reads out for the picture.
    pub fn set_picture_alt(&mut self, slide_index: usize, id: u64, text: String) -> Result<()> {
        ensure!(text.len() <= MAX_ALT_TEXT_BYTES, "image alt text too long");
        self.picture(slide_index, id)?;
        let slide = &self.slides[slide_index];
        let ElementKind::Image { alt, .. } = &slide.element(id).context("element not found")?.kind
        else {
            bail!("element is not a picture");
        };
        if *alt == text {
            return Ok(());
        }
        let grown = |total: usize| total.saturating_sub(alt.len()).saturating_add(text.len());
        ensure!(
            grown(slide.body_text_bytes()) <= MAX_SLIDE_BODY_TEXT_BYTES,
            "slide text budget exceeded"
        );
        ensure!(
            grown(self.total_text_bytes()) <= MAX_DECK_TEXT_BYTES,
            "deck text budget exceeded"
        );
        self.push_undo();
        if let ElementKind::Image { alt, .. } = &mut self.slides[slide_index].element_mut(id)?.kind
        {
            *alt = text;
        }
        Ok(())
    }

    /// Whether resizing by a corner keeps the picture's proportions.
    pub fn set_picture_lock(&mut self, slide_index: usize, id: u64, locked: bool) -> Result<()> {
        self.picture(slide_index, id)?;
        self.push_undo();
        if let ElementKind::Image { lock_ratio, .. } =
            &mut self.slides[slide_index].element_mut(id)?.kind
        {
            *lock_ratio = locked;
        }
        Ok(())
    }

    /// Move an element one step to the front or to the back.
    pub fn restack(&mut self, slide_index: usize, id: u64, forward: bool) -> Result<()> {
        let to = if forward {
            Stack::Forward
        } else {
            Stack::Backward
        };
        self.stack_elements(slide_index, &[id], to)
    }

    fn picture(&self, slide_index: usize, id: u64) -> Result<(&SlideElement, Crop)> {
        let el = self
            .slide(slide_index)
            .and_then(|s| s.element(id))
            .context("element not found")?;
        match el.kind {
            ElementKind::Image { crop, .. } => Ok((el, crop)),
            _ => bail!("element is not a picture"),
        }
    }

    /// What is left for one more picture.
    pub fn remaining_media_bytes(&self) -> usize {
        MAX_DECK_PICTURE_BYTES
            .saturating_sub(self.total_picture_bytes())
            .min(MAX_DECK_MEDIA_BYTES.saturating_sub(self.total_media_bytes()))
    }

    /// Whether the slide and the deck can hold one more picture, or this one
    /// in place of the picture `instead`.
    fn room_for(&self, slide_index: usize, picture: &Picture, instead: Option<u64>) -> Result<()> {
        let slide = &self.slides[slide_index];
        let old = instead
            .and_then(|id| slide.element(id))
            .and_then(|el| match &el.kind {
                ElementKind::Image { bytes, .. } => Some(bytes),
                _ => None,
            });
        // What the deck holds after that. The new picture can be in it already, and the
        // old one can be there again elsewhere.
        let (pictures, media) = self.bytes_after(
            |i| {
                let here = instead.filter(|_| i == slide_index);
                here.map(Gone::Picture)
            },
            &picture.bytes,
        );
        let mut pixels =
            slide_image_pixels(slide)?.saturating_add(drawn_pixels(picture.width, picture.height));
        if let Some(old) = old {
            pixels = pixels.saturating_sub(image_pixels(old)?);
        }
        ensure!(
            pictures <= MAX_DECK_PICTURE_BYTES && media <= MAX_DECK_MEDIA_BYTES,
            PictureError::DeckFull
        );
        ensure!(pixels <= MAX_SLIDE_IMAGE_PIXELS, PictureError::SlideFull);
        Ok(())
    }
}

/// The pixels a picture costs when it is drawn. The renderer never keeps more
/// than three mebipixels of one picture.
pub(super) fn drawn_pixels(w: u32, h: u32) -> u64 {
    (u64::from(w) * u64::from(h)).min(3 * 1024 * 1024)
}

pub(super) fn image_pixels(bytes: &[u8]) -> Result<u64> {
    if let Some(format) = ImageFormat::of(bytes).filter(|f| f.vector()) {
        let img = format.rasterize(bytes)?;
        return Ok(drawn_pixels(img.width(), img.height()));
    }
    let (w, h) = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .context("inspect slide image dimensions")?
        .into_dimensions()?;
    Ok(drawn_pixels(w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo(w: u32, h: u32, format: image::ImageFormat) -> Vec<u8> {
        let img = image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x ^ y) % 256) as u8])
        });
        let mut out = Cursor::new(vec![]);
        img.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    fn deck() -> DeckSession {
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
    }

    #[test]
    fn icons_keep_their_direction_and_color_in_powerpoint() -> Result<()> {
        for i in 0..ICONS.len() {
            let normal = Picture::icon(i, false, [1, 2, 3])?;
            let mirrored = Picture::icon(i, true, [1, 2, 3])?;
            assert_eq!(normal.bytes != mirrored.bytes, matches!(i, 0 | 1 | 7 | 9));
        }
        let mut s = deck();
        let id = s.insert_picture(0, Picture::icon(0, true, [1, 2, 3])?)?;
        s.color_icon(0, id, [12, 34, 56])?;
        let saved = crate::write::write_pptx_bytes(&s)?;
        let opened = crate::open(&saved)?;
        let parts = opened.parts().unwrap();
        assert!(parts.values().any(|v| v.starts_with(b"\x89PNG")));
        let expected = Picture::icon(0, true, [12, 34, 56])?;
        assert!(parts.values().any(|v| v == &expected.bytes));
        assert!(std::str::from_utf8(&parts["ppt/slides/slide1.xml"])?.contains("asvg:svgBlip"));
        let (again, _) = DeckSession::import(&opened, |_| bail!("flattened icon"))?;
        assert_eq!(
            again.slides()[0].elements[0].kind.icon_color(),
            Some([12, 34, 56, 255])
        );
        Ok(())
    }

    #[test]
    fn album_is_one_reversible_edit() -> Result<()> {
        for per in [1, 2, 4] {
            let mut s = deck();
            let pictures =
                (0..5).map(|i| Ok((Picture::from_rgba(2, 1, vec![255; 8])?, i.to_string())));
            let count = s.append_album(pictures, per, true, true)?;
            assert_eq!(count, 5_usize.div_ceil(per));
            assert_eq!(s.slides()[1].elements.len(), per * 2);
            assert!(s.undo());
            assert_eq!(s.slide_count(), 1);
            assert!(s.redo());
            assert_eq!(s.slide_count(), 1 + count);
            let broken = [
                Ok((Picture::from_rgba(1, 1, vec![255; 4])?, String::new())),
                Err(anyhow::anyhow!("bad photo")),
            ];
            assert!(s.append_album(broken, 1, false, false).is_err());
            assert_eq!(s.slide_count(), 1 + count);
        }
        Ok(())
    }

    fn cut(s: &DeckSession, id: u64) -> (Box2, Crop) {
        let (el, crop) = s.picture(0, id).unwrap();
        (el.bounds, crop)
    }

    fn near(a: f32, b: f32) {
        assert!((a - b).abs() < 0.01, "{a} is not {b}");
    }

    #[test]
    fn picture_files_are_kept_and_large_ones_are_made_smaller() {
        for (format, kept) in [
            (image::ImageFormat::Png, ImageFormat::Png),
            (image::ImageFormat::Jpeg, ImageFormat::Jpeg),
            (image::ImageFormat::Gif, ImageFormat::Gif),
            (image::ImageFormat::Bmp, ImageFormat::Bmp),
        ] {
            let bytes = photo(60, 40, format);
            let picture = Picture::read(&bytes).unwrap();
            assert_eq!(picture.format, kept);
            assert_eq!(picture.bytes.as_ref(), bytes.as_slice());
            assert_eq!((picture.width, picture.height), (60, 40));
        }
        let large = Picture::read(&photo(4000, 1000, image::ImageFormat::Jpeg)).unwrap();
        assert_eq!((large.width, large.height), (2933, 733));
        assert_eq!(large.format, ImageFormat::Jpeg);
        assert!(large.bytes.len() <= KEEP_BYTES);
        assert_eq!(
            Picture::read(b"%PDF-1.7 not a picture"),
            Err(PictureError::Unsupported)
        );
        let mut short = photo(60, 40, image::ImageFormat::Png);
        short.truncate(short.len() / 2);
        assert_eq!(Picture::read(&short), Err(PictureError::Damaged));
        assert_eq!(Picture::read(b""), Err(PictureError::Unsupported));
    }

    #[test]
    fn reduced_gif_keeps_delays_loop_count_and_colours() {
        use image::{AnimationDecoder, Delay, Rgba, RgbaImage, codecs::gif::GifDecoder};
        let mut encoder = GifFrames::new(KEEP_BYTES, Some(3)).unwrap();
        for (ms, colour) in [(70, [255, 0, 0, 255]), (230, [0, 0, 255, 255])] {
            let frame = RgbaImage::from_pixel(3000, 4, Rgba(colour));
            assert!(
                encoder
                    .push(frame, Delay::from_numer_denom_ms(ms, 1))
                    .unwrap()
            );
        }
        let mut bytes = encoder.finish().unwrap();
        let pic = Picture::read(&bytes).unwrap();
        assert_eq!((pic.width, pic.format), (LONG_EDGE, ImageFormat::Gif));
        assert_eq!(GifInfo::read(&pic.bytes).unwrap().repeat, Some(3));
        let mut decoder = GifDecoder::new(Cursor::new(&pic.bytes[..]))
            .unwrap()
            .into_frames();
        for (ms, rgb) in [(70, [255, 0, 0]), (230, [0, 0, 255])] {
            let frame = decoder.next().unwrap().unwrap();
            assert_eq!(frame.delay(), Delay::from_numer_denom_ms(ms, 1));
            assert_eq!(frame.buffer().as_raw()[..3], rgb);
        }
        assert!(decoder.next().is_none());
        let mut padded = pic.bytes.to_vec();
        padded.resize(KEEP_BYTES + 1, 0);
        assert_eq!(&*Picture::read(&padded).unwrap().bytes, padded);
        // A broken second frame is reported by the desktop as a still.
        bytes.truncate(bytes.len() - 10);
        assert_ne!(Picture::read(&bytes).unwrap().format, ImageFormat::Gif);
    }

    #[test]
    fn a_photo_stored_on_its_side_stands_up() {
        // Orientation 6: turn a quarter clockwise. The marker goes after SOI.
        let mut bytes = photo(60, 40, image::ImageFormat::Jpeg);
        let exif = [
            0xff, 0xe1, 0, 34, b'E', b'x', b'i', b'f', 0, 0, b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0,
            0x12, 1, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
        ];
        bytes.splice(2..2, exif);
        let picture = Picture::read(&bytes).unwrap();
        assert_eq!((picture.width, picture.height), (40, 60));
    }

    #[test]
    fn a_picture_is_placed_whole_and_only_made_smaller() {
        let mut s = deck();
        let small = Picture::read(&photo(100, 50, image::ImageFormat::Png)).unwrap();
        let id = s.insert_picture(0, small).unwrap();
        assert_eq!(cut(&s, id).0, Box2::new(430., 245., 100., 50.));
        let tall = Picture::read(&photo(900, 1800, image::ImageFormat::Png)).unwrap();
        let id = s.insert_picture(0, tall).unwrap();
        let b = cut(&s, id).0;
        near(b.h, 405.);
        near(b.w, 202.5);
        assert!(s.undo() && s.undo());
        assert!(s.slides()[0].elements.is_empty());
    }

    #[test]
    fn cropping_leaves_the_picture_in_place_at_any_angle() {
        for angle in [0., 90., 30.] {
            let mut s = deck();
            let id = s
                .insert_picture(
                    0,
                    Picture::read(&photo(200, 100, image::ImageFormat::Png)).unwrap(),
                )
                .unwrap();
            s.rotate_element(0, id, angle).unwrap();
            let (before, _) = cut(&s, id);
            let corner = |b: Box2, crop: Crop| {
                // Where the whole picture's top left corner is on the slide.
                let (fw, fh) = crop.whole(b.w, b.h);
                let (x, y) = (-b.w / 2. - crop.left * fw, -b.h / 2. - crop.top * fh);
                let (sin, cos) = angle.to_radians().sin_cos();
                let (cx, cy) = b.center();
                (cx + x * cos - y * sin, cy + x * sin + y * cos)
            };
            let at = corner(before, Crop::default());
            s.set_picture_crop(
                0,
                id,
                Crop {
                    left: 0.25,
                    top: 0.1,
                    right: 0.,
                    bottom: 0.4,
                },
            )
            .unwrap();
            let (b, crop) = cut(&s, id);
            near(b.w, 150.);
            near(b.h, 50.);
            let now = corner(b, crop);
            near(now.0, at.0);
            near(now.1, at.1);
            // The frame cannot leave the picture.
            let (cx, cy) = b.center();
            s.crop_picture(0, id, Box2::new(cx - 400., cy - 400., 800., 800.))
                .unwrap();
            let (b, crop) = cut(&s, id);
            near(b.w, 200.);
            near(b.h, 100.);
            assert!(crop.left.abs() < 1e-3 && crop.bottom.abs() < 1e-3);
            near(b.x, before.x);
            near(b.y, before.y);
        }
    }

    #[test]
    fn the_picture_moves_behind_its_frame_only_as_far_as_it_fills_it() {
        let mut s = deck();
        let id = s
            .insert_picture(
                0,
                Picture::read(&photo(200, 100, image::ImageFormat::Png)).unwrap(),
            )
            .unwrap();
        s.pan_picture(0, id, 30., 30.).unwrap();
        assert!(cut(&s, id).1.is_none(), "an uncropped picture has no slack");
        s.set_picture_crop(
            0,
            id,
            Crop {
                left: 0.25,
                right: 0.25,
                ..Default::default()
            },
        )
        .unwrap();
        let frame = cut(&s, id).0;
        s.pan_picture(0, id, 20., 0.).unwrap();
        let (b, crop) = cut(&s, id);
        assert_eq!(b, frame);
        near(crop.left, 0.15);
        near(crop.right, 0.35);
        s.pan_picture(0, id, -900., 0.).unwrap();
        let crop = cut(&s, id).1;
        near(crop.left, 0.5);
        near(crop.right, 0.);
        assert!(
            s.set_picture_crop(
                0,
                id,
                Crop {
                    left: 0.6,
                    right: 0.6,
                    ..Default::default()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn replacing_keeps_the_middle_the_angle_and_the_order() {
        let mut s = deck();
        let wide = Picture::read(&photo(200, 100, image::ImageFormat::Png)).unwrap();
        let id = s.insert_picture(0, wide.clone()).unwrap();
        s.insert_picture(0, wide).unwrap();
        s.set_picture_alt(0, id, "Harbour".into()).unwrap();
        s.rotate_element(0, id, 20.).unwrap();
        let before = cut(&s, id).0;
        let square = Picture::read(&photo(50, 50, image::ImageFormat::Jpeg)).unwrap();
        s.replace_picture(0, id, square).unwrap();
        let el = &s.slides()[0].elements[0];
        assert_eq!((el.id, el.rotation_deg), (id, 20.));
        assert_eq!((el.bounds.w, el.bounds.h), (100., 100.));
        near(el.bounds.center().0, before.center().0);
        assert!(matches!(&el.kind, ElementKind::Image { alt, format, .. }
            if alt.is_empty() && *format == ImageFormat::Jpeg));
        s.undo();
        assert!(
            matches!(&s.slides()[0].elements[0].kind, ElementKind::Image { alt, .. }
            if alt == "Harbour")
        );
    }

    #[test]
    fn one_step_forward_and_back() {
        let mut s = deck();
        let p = Picture::read(&photo(20, 20, image::ImageFormat::Png)).unwrap();
        let ids: Vec<u64> = (0..3)
            .map(|_| s.insert_picture(0, p.clone()).unwrap())
            .collect();
        let order =
            |s: &DeckSession| -> Vec<u64> { s.slides()[0].elements.iter().map(|e| e.id).collect() };
        s.restack(0, ids[0], true).unwrap();
        assert_eq!(order(&s), [ids[1], ids[0], ids[2]]);
        s.restack(0, ids[1], false).unwrap();
        assert_eq!(order(&s), [ids[1], ids[0], ids[2]], "already at the back");
        s.undo();
        assert_eq!(order(&s), ids);
    }

    #[test]
    fn a_full_slide_says_so() {
        let mut s = deck();
        let p = Picture::read(&photo(2048, 2048, image::ImageFormat::Jpeg)).unwrap();
        let error = (0..20)
            .find_map(|_| s.insert_picture(0, p.clone()).err())
            .unwrap();
        assert!(matches!(
            error.downcast_ref(),
            Some(PictureError::SlideFull | PictureError::DeckFull)
        ));
    }
}
