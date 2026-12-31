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
    Radial {
        radial: Radial,
        /// Like those of a linear one. The first is at the focus.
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
    /// The kind of a gradient for the log, and how many colours it has.
    pub(super) fn gradient(&self) -> Option<(&'static str, usize)> {
        match self {
            Self::Linear { stops, .. } => Some(("linear", stops.len())),
            Self::Radial { stops, .. } => Some(("radial", stops.len())),
            _ => None,
        }
    }

    /// What [`MasterDesign::background`] and [`DesignEdit::Background`] call it: a colour of
    /// six digits, or a gradient with its colours. Patterns and pictures have no such name.
    pub fn design(&self) -> Option<String> {
        let (way, stops) = match self {
            Self::Solid([r, g, b, 255]) => return Some(format!("{r:02X}{g:02X}{b:02X}")),
            Self::Linear { angle, stops } => (format!("linear {angle}"), stops),
            Self::Radial { radial, stops } => {
                let focus = Focus::ALL.iter().position(|f| *f == radial.focus)?;
                let rings = Rings::ALL.iter().position(|r| *r == radial.rings)?;
                (format!("radial {focus} {rings}"), stops)
            }
            _ => return None,
        };
        let mut text = way;
        for (at, [r, g, b, a]) in stops {
            text.push_str(&format!("|{at} {r:02X}{g:02X}{b:02X}{a:02X}"));
        }
        Some(text)
    }

    /// The gradient that [`Self::design`] wrote.
    pub(crate) fn of_design(text: &str) -> Option<Self> {
        let mut parts = text.split('|');
        let way: Vec<&str> = parts.next()?.split(' ').collect();
        let stop = |part: &str| {
            let (at, color) = part.split_once(' ')?;
            let digits = color.len() == 8 && color.bytes().all(|b| b.is_ascii_hexdigit());
            let color = u32::from_str_radix(color, 16).ok().filter(|_| digits)?;
            Some((at.parse::<u32>().ok()?, color.to_be_bytes()))
        };
        let stops = parts.map(stop).collect::<Option<Vec<_>>>()?;
        if !in_order(&stops) {
            return None;
        }
        match way[..] {
            ["linear", angle] => Some(Self::Linear {
                angle: angle.parse::<u32>().ok().filter(|a| *a < 21600000)?,
                stops,
            }),
            ["radial", focus, rings] => Some(Self::Radial {
                radial: Radial {
                    focus: *Focus::ALL.get(focus.parse::<usize>().ok()?)?,
                    rings: *Rings::ALL.get(rings.parse::<usize>().ok()?)?,
                },
                stops,
            }),
            _ => None,
        }
    }

    /// The DrawingML of a gradient.
    pub(crate) fn gradient_xml(&self) -> Option<String> {
        let (way, stops) = match self {
            Self::Linear { angle, stops } => {
                (format!(r#"<a:lin ang="{angle}" scaled="0"/>"#), stops)
            }
            Self::Radial { radial, stops } => (radial.xml(), stops),
            _ => return None,
        };
        let list: String = stops
            .iter()
            .map(|(pos, c)| format!(r#"<a:gs pos="{pos}">{}</a:gs>"#, Ink::Rgb(*c).xml()))
            .collect();
        Some(format!(
            "<a:gradFill><a:gsLst>{list}</a:gsLst>{way}</a:gradFill>"
        ))
    }

    pub(crate) fn swatch(&self) -> [u8; 4] {
        match self {
            Self::Solid(c) => *c,
            Self::Linear { stops, .. } | Self::Radial { stops, .. } => stops[0].1,
            Self::Pattern { background, .. } => *background,
            Self::Picture { .. } => [0; 4],
        }
    }
}

/// Whether the colours of a gradient can be used: two or more, one after the other.
fn in_order(stops: &[(u32, [u8; 4])]) -> bool {
    (2..=64).contains(&stops.len())
        && stops.iter().all(|s| s.0 <= 100000)
        && stops.windows(2).all(|s| s[0].0 <= s[1].0)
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
            Background::Linear { angle, stops } => {
                ensure!(*angle < 21600000 && in_order(stops), "invalid gradient")
            }
            Background::Radial { stops, .. } => ensure!(in_order(stops), "invalid gradient"),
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
        if let Some((gradient_kind, stops)) = fill.gradient() {
            crate::diagnostics::Event::GradientFill {
                gradient_kind,
                stops,
                background: true,
            }
            .record();
        }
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
