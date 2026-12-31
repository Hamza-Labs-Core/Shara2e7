// SPDX-License-Identifier: MPL-2.0
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PictureMode {
    Stretch,
    /// Physical left, top, right and bottom crops in thousandths of a percent.
    Fill([i32; 4]),
    Tile,
}

impl PictureMode {
    pub fn cover(image: (u32, u32), page: (f32, f32)) -> Self {
        let ratio = (image.0 as f64 * page.1 as f64) / (image.1 as f64 * page.0 as f64);
        let margin = |scale: f64| ((1. - scale) * 50000.).round().clamp(0., 49999.) as i32;
        let (x, y) = if ratio > 1. {
            (margin(1. / ratio), 0)
        } else {
            (0, margin(ratio))
        };
        Self::Fill([x, y, x, y])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Background {
    Solid([u8; 4]),
    Linear {
        /// Clockwise DrawingML angle in 1/60000 degrees.
        angle: u32,
        /// Positions in thousandths of a percent, in ascending order.
        stops: Vec<(u32, [u8; 4])>,
    },
    Pattern {
        preset: usize,
        foreground: [u8; 4],
        background: [u8; 4],
    },
    Picture {
        format: ImageFormat,
        bytes: Arc<[u8]>,
        opacity: u8,
        mode: PictureMode,
    },
}

impl Background {
    pub(crate) fn swatch(&self) -> [u8; 4] {
        match self {
            Self::Solid(c) => *c,
            Self::Linear { stops, .. } => stops[0].1,
            Self::Pattern { background, .. } => *background,
            Self::Picture { .. } => [0; 4],
        }
    }
}

impl DeckSession {
    pub fn set_background(&mut self, index: usize, mut fill: Background, all: bool) -> Result<()> {
        ensure!(index < self.slides.len(), "slide index out of range");
        let range = if all {
            0..self.slides.len()
        } else {
            index..index + 1
        };
        match &mut fill {
            Background::Linear { angle, stops } => ensure!(
                *angle < 21600000
                    && (2..=64).contains(&stops.len())
                    && stops.iter().all(|s| s.0 <= 100000)
                    && stops.windows(2).all(|s| s[0].0 <= s[1].0),
                "invalid gradient"
            ),
            Background::Pattern { preset, .. } => {
                ensure!(*preset < PATTERNS.len(), "invalid pattern")
            }
            Background::Picture {
                format,
                bytes,
                mode,
                ..
            } => {
                if let PictureMode::Fill([l, t, r, b]) = *mode {
                    ensure!(
                        i64::from(l) + i64::from(r) < 100000
                            && i64::from(t) + i64::from(b) < 100000,
                        "empty picture crop"
                    );
                }
                ensure!(
                    bytes.len() <= MAX_IMAGE_BYTES
                        && ImageFormat::of(bytes) == Some(*format)
                        && format.can_read(bytes),
                    "invalid background picture"
                );
                // The old backgrounds make room for this one.
                let (pictures, media) =
                    self.bytes_after(|i| range.contains(&i).then_some(Gone::Background), bytes);
                ensure!(
                    pictures <= MAX_DECK_PICTURE_BYTES && media <= MAX_DECK_MEDIA_BYTES,
                    PictureError::DeckFull
                );
                *bytes = self.shared(bytes.clone());
            }
            _ => {}
        }
        let color = fill.swatch();
        if self.slides[range.clone()].iter().all(|s| {
            s.background_fill.as_ref() == Some(&fill)
                || (s.background_fill.is_none()
                    && s.background == color
                    && matches!(fill, Background::Solid(_))
                    && s.origin.get().is_none()
                    && s.layout.get().is_none())
        }) {
            return Ok(());
        }
        self.push_undo();
        for slide in &mut self.slides[range] {
            slide.inherits_background = false;
            slide.background = color;
            slide.background_fill = Some(fill.clone());
        }
        self.trim_history();
        Ok(())
    }

    pub fn hide_background_graphics(&mut self, index: usize, hide: bool, all: bool) -> Result<()> {
        ensure!(index < self.slides.len(), "slide index out of range");
        let range = if all {
            0..self.slides.len()
        } else {
            index..index + 1
        };
        if self.slides[range.clone()]
            .iter()
            .any(|s| s.hide_master_graphics != hide)
        {
            self.push_undo();
            for slide in &mut self.slides[range] {
                slide.hide_master_graphics = hide;
            }
        }
        Ok(())
    }
}
