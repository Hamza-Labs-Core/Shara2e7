// SPDX-License-Identifier: MPL-2.0
//! Independent overrides. Anything left unset stays in the source DrawingML.
use super::*;
use crate::{Element, N};

pub const PATTERNS: &[&str] = &[
    "horz",
    "vert",
    "cross",
    "dnDiag",
    "upDiag",
    "diagCross",
    "smCheck",
    "lgCheck",
    "pct5",
    "pct10",
    "pct20",
    "pct25",
    "pct30",
    "pct40",
    "pct50",
    "pct60",
    "pct70",
    "pct75",
    "pct80",
    "pct90",
    "ltHorz",
    "ltVert",
    "dkHorz",
    "dkVert",
    "narHorz",
    "narVert",
    "dashHorz",
    "dashVert",
    "ltDnDiag",
    "ltUpDiag",
    "dkDnDiag",
    "dkUpDiag",
    "wdDnDiag",
    "wdUpDiag",
    "dashDnDiag",
    "dashUpDiag",
    "smGrid",
    "lgGrid",
    "dotGrid",
    "smConfetti",
    "lgConfetti",
    "horzBrick",
    "diagBrick",
    "solidDmnd",
    "openDmnd",
    "dotDmnd",
    "plaid",
    "sphere",
    "weave",
    "divot",
    "shingle",
    "wave",
    "trellis",
    "zigZag",
];
pub const DASHES: &[&str] = &[
    "solid",
    "dot",
    "dash",
    "lgDash",
    "dashDot",
    "lgDashDot",
    "lgDashDotDot",
    "sysDash",
    "sysDot",
    "sysDashDot",
    "sysDashDotDot",
];
pub const ENDS: &[&str] = &["none", "triangle", "stealth", "diamond", "oval", "arrow"];
pub const CAPS: &[&str] = &["flat", "rnd", "sq"];
pub const COMPOUNDS: &[&str] = &["sng", "dbl", "thickThin", "thinThick", "tri"];
pub const JOINS: &[&str] = &["round", "bevel", "miter"];
pub const SCHEME: &[&str] = &[
    "bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ink {
    Rgb([u8; 4]),
    Theme(usize, u8),
}
impl Ink {
    pub(crate) fn resolve(self, palette: &[[u8; 4]; 10]) -> Result<[u8; 4]> {
        match self {
            Self::Rgb(c) => Ok(c),
            Self::Theme(i, a) => {
                let mut c = *palette.get(i).context("invalid theme colour")?;
                c[3] = a;
                Ok(c)
            }
        }
    }
    pub(crate) fn xml(self) -> String {
        match self {
            Self::Rgb(c) => {
                let mut s = String::new();
                crate::write::append_srgb_clr(&mut s, c);
                s
            }
            Self::Theme(i, a) => format!(
                r#"<a:schemeClr val="{}"><a:alpha val="{}"/></a:schemeClr>"#,
                SCHEME[i],
                (u32::from(a) * 100000 + 127) / 255
            ),
        }
    }
}
/// Where a radial gradient has its first colour.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Focus {
    #[default]
    Center,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}
impl Focus {
    pub const ALL: [Self; 5] = [
        Self::Center,
        Self::TopLeft,
        Self::TopRight,
        Self::BottomLeft,
        Self::BottomRight,
    ];
    /// From the left and from the top, as parts of the whole.
    pub fn place(self) -> (f32, f32) {
        match self {
            Self::Center => (0.5, 0.5),
            Self::TopLeft => (0., 0.),
            Self::TopRight => (1., 0.),
            Self::BottomLeft => (0., 1.),
            Self::BottomRight => (1., 1.),
        }
    }
    /// The one that is nearest to a place.
    pub(crate) fn near(x: f32, y: f32) -> Self {
        let far = |one: &Self| {
            let (u, v) = one.place();
            (u - x).hypot(v - y)
        };
        Self::ALL
            .into_iter()
            .min_by(|a, b| far(a).total_cmp(&far(b)))
            .unwrap_or_default()
    }
}
/// The lines of equal colour: circles, rectangles like the box, or the form of the shape,
/// which is an oval in an ellipse and a rectangle in all others.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Rings {
    #[default]
    Circle,
    Rect,
    Shape,
}
impl Rings {
    pub const ALL: [Self; 3] = [Self::Circle, Self::Rect, Self::Shape];
    fn id(self) -> &'static str {
        match self {
            Self::Circle => "circle",
            Self::Rect => "rect",
            Self::Shape => "shape",
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Radial {
    pub focus: Focus,
    pub rings: Rings,
}
impl Radial {
    /// From the `path` of a gradient.
    pub(crate) fn read(path: N) -> Self {
        let (x, y) = Self::place(path);
        Self {
            focus: Focus::near(x, y),
            rings: match path.a("path") {
                "rect" => Rings::Rect,
                "shape" => Rings::Shape,
                _ => Rings::Circle,
            },
        }
    }
    /// The middle of the rectangle that has the first colour.
    pub(crate) fn place(path: N) -> (f32, f32) {
        let to = path.child("fillToRect");
        let side = |key| to.pct(key, 0.) / 100000.;
        let middle = |near: f32, far: f32| ((near + 1. - far) / 2.).clamp(-4., 5.);
        (middle(side("l"), side("r")), middle(side("t"), side("b")))
    }
    pub(crate) fn xml(self) -> String {
        let (x, y) = self.focus.place();
        let [l, t, r, b] = [x, y, 1. - x, 1. - y].map(|v| (v * 100000.) as u32);
        format!(
            r#"<a:path path="{}"><a:fillToRect l="{l}" t="{t}" r="{r}" b="{b}"/></a:path>"#,
            self.rings.id()
        )
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Brush {
    Solid(Option<Ink>),
    /// Clockwise degrees and stop positions in thousandths of a percent.
    Linear(u16, Vec<(u32, Ink)>),
    /// The first stop is at the focus, the last at the corner farthest from it.
    Radial(Radial, Vec<(u32, Ink)>),
    Pattern(usize, Ink, Ink),
    Picture(ImageFormat, Arc<[u8]>, u8, bool),
    /// One-based index into the theme's fill style list.
    Style(u8, Ink),
}
impl Brush {
    /// The kind of a gradient for the log, and how many colours it has.
    fn gradient(&self) -> Option<(&'static str, usize)> {
        match self {
            Self::Linear(_, stops) => Some(("linear", stops.len())),
            Self::Radial(_, stops) => Some(("radial", stops.len())),
            _ => None,
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum Decoration {
    /// Property (shadow, glow, reflection, soft edge, text style, warp) and preset.
    Effect(usize, usize),
    Fill(Brush),
    /// Keep all stops, including their transforms.
    Angle(u16),
    /// Keep the image, crop, placement and other effects.
    PictureOpacity(u8),
    Outline(Option<Ink>),
    Width(f32),
    Dash(usize),
    Start(usize),
    End(usize),
    Cap(usize),
    Join(usize),
    Compound(usize),
    Style(u8, Ink),
}
#[derive(Default, Clone, Debug, PartialEq)]
pub(crate) struct Appearance {
    pub effects: [Option<usize>; 6],
    pub original_fx: Option<Arc<OriginalEffects>>,
    pub fill: Option<Brush>,
    pub angle: Option<u16>,
    pub opacity: Option<u8>,
    pub ink: Option<Option<Ink>>,
    pub dash: Option<usize>,
    pub ends: [Option<usize>; 2],
    pub cap: Option<usize>,
    pub join: Option<usize>,
    pub compound: Option<usize>,
    pub line_style: Option<(u8, Ink)>,
    pub width: Option<f32>,
}
#[derive(Default, Clone, Debug, PartialEq)]
pub(crate) struct OriginalEffects {
    pub has_3d: bool,
    pub depth: String,
    pub shape: String,
    pub body: String,
    pub runs: Vec<String>,
}

impl Appearance {
    pub(super) fn snapshot_bytes(&self) -> usize {
        let extra = self.original_fx.as_ref().map_or(0, |fx| {
            fx.shape.len()
                + fx.body.len()
                + fx.depth.len()
                + fx.runs
                    .iter()
                    .map(|r| r.len() + size_of::<String>())
                    .sum::<usize>()
        });
        extra
            + if let Some(Brush::Linear(_, stops) | Brush::Radial(_, stops)) = &self.fill {
                stops.len() * std::mem::size_of::<(u32, Ink)>()
            } else {
                0
            }
    }
    pub(crate) fn picture(&self) -> Option<(&Arc<[u8]>, ImageFormat)> {
        if let Some(Brush::Picture(format, bytes, ..)) = &self.fill {
            Some((bytes, *format))
        } else {
            None
        }
    }
}
impl SlideElement {
    pub fn has_3d(&self) -> bool {
        self.origin.get().is_some_and(|o| o.has_3d)
            || self
                .appearance
                .original_fx
                .as_ref()
                .is_some_and(|fx| fx.has_3d)
    }
}
impl DeckSession {
    /// Edit one property without flattening the other properties of the object.
    pub fn decorate(&mut self, index: usize, id: u64, change: Decoration) -> Result<()> {
        use Decoration::*;
        let el = self
            .slide(index)
            .and_then(|s| s.element(id))
            .context("missing shape")?;
        let line =
            if matches!(change, Effect(0..=3, _)) && matches!(el.kind, ElementKind::Image { .. }) {
                None
            } else {
                el.kind.outline().context("expected outline")?
            };
        let mut next = el.appearance.clone();
        let palette = self.theme_colors(index);
        let mut stroke = line;
        let mut fill = None;
        match change {
            Effect(property, preset) => {
                ensure!(
                    property < 6 && preset <= if property == 5 { 3 } else { 2 },
                    "invalid effect"
                );
                ensure!(
                    (property < 4
                        && matches!(
                            el.kind,
                            ElementKind::Shape { .. } | ElementKind::Image { .. }
                        ))
                        || matches!(&el.kind, ElementKind::Shape { paragraphs, .. } if paragraphs.iter().any(|p| !p.runs.is_empty())),
                    "select a shape with text"
                );
                next.effects[property] = Some(preset);
            }
            Angle(angle) => {
                ensure!(angle < 360, "invalid angle");
                match &mut next.fill {
                    Some(Brush::Linear(a, _)) => *a = angle,
                    None if el.origin.get().is_some_and(|o| o.linear_fill) => {
                        next.angle = Some(angle)
                    }
                    _ => bail!("expected linear gradient"),
                }
            }
            PictureOpacity(alpha) => match &mut next.fill {
                Some(Brush::Picture(_, _, a, _)) => *a = alpha,
                None if el.origin.get().is_some_and(|o| o.picture_fill) => {
                    next.opacity = Some(alpha)
                }
                _ => bail!("expected picture fill"),
            },
            Fill(brush) => {
                next.angle = None;
                next.opacity = None;
                ensure!(
                    matches!(el.kind, ElementKind::Shape { .. }),
                    "expected shape"
                );
                let first = match &brush {
                    Brush::Solid(c) => *c,
                    Brush::Linear(_, stops) | Brush::Radial(_, stops) => {
                        ensure!(
                            !matches!(&brush, Brush::Linear(angle, _) if *angle >= 360)
                                && (2..=64).contains(&stops.len())
                                && stops.windows(2).all(|s| s[0].0 <= s[1].0),
                            "invalid gradient"
                        );
                        for (pos, c) in stops {
                            ensure!(*pos <= 100000, "invalid stop");
                            c.resolve(&palette)?;
                        }
                        Some(stops[0].1)
                    }
                    Brush::Pattern(i, a, b) => {
                        ensure!(*i < PATTERNS.len(), "invalid pattern");
                        b.resolve(&palette)?;
                        Some(*a)
                    }
                    Brush::Picture(format, bytes, ..) => {
                        let pixels = validate_image_payload(*format, bytes)?;
                        let old = next
                            .picture()
                            .map(|(b, _)| picture::image_pixels(b))
                            .transpose()?
                            .unwrap_or(0);
                        ensure!(
                            self.picture_fits(bytes)
                                && slide_image_pixels(&self.slides[index])?
                                    .saturating_sub(old)
                                    .saturating_add(pixels)
                                    <= MAX_SLIDE_IMAGE_PIXELS,
                            "picture limit"
                        );
                        None
                    }
                    Brush::Style(i, c) => {
                        ensure!((1..=3).contains(i), "invalid style");
                        Some(*c)
                    }
                };
                if let Some((gradient_kind, stops)) = brush.gradient() {
                    crate::diagnostics::Event::GradientFill {
                        gradient_kind,
                        stops,
                        background: false,
                    }
                    .record();
                }
                fill = Some(first.map(|c| c.resolve(&palette)).transpose()?);
                next.fill = Some(brush);
            }
            Outline(ink) => {
                stroke = ink
                    .map(|c| c.resolve(&palette))
                    .transpose()?
                    .map(|c| (c, line.map_or(2., |s| s.1)));
                next.ink = Some(ink);
            }
            Style(i, c) => {
                ensure!((1..=3).contains(&i), "invalid style");
                let rgb = c.resolve(&palette)?;
                next = Appearance {
                    line_style: Some((i, c)),
                    ..Default::default()
                };
                stroke = Some((rgb, i as f32));
                if matches!(el.kind, ElementKind::Shape { .. }) {
                    next.fill = Some(Brush::Style(i, c));
                    fill = Some(Some(rgb));
                }
            }
            other => {
                let mut pen = line.unwrap_or(([0, 0, 0, 255], 2.));
                if line.is_none() {
                    next.ink = Some(Some(Ink::Rgb(pen.0)));
                }
                match other {
                    Width(w) if w.is_finite() && w > 0. && w <= 256. => {
                        pen.1 = w;
                        next.width = Some(w);
                    }
                    Dash(i) if i < DASHES.len() => next.dash = Some(i),
                    Start(i) if i < ENDS.len() => next.ends[0] = Some(i),
                    End(i) if i < ENDS.len() => next.ends[1] = Some(i),
                    Cap(i) if i < CAPS.len() => next.cap = Some(i),
                    Join(i) if i < JOINS.len() => next.join = Some(i),
                    Compound(i) if i < COMPOUNDS.len() => next.compound = Some(i),
                    _ => bail!("invalid line property"),
                }
                stroke = Some(pen);
            }
        }
        if next == el.appearance && line == stroke {
            return Ok(());
        }
        self.push_undo();
        let el = self.slides[index].element_mut(id)?;
        el.appearance = next;
        match &mut el.kind {
            ElementKind::Shape {
                fill: f, stroke: s, ..
            } => {
                if let Some(value) = fill {
                    *f = value;
                }
                *s = stroke;
            }
            ElementKind::Kept { stroke: s, .. } => *s = stroke,
            ElementKind::Image { .. } => {}
            _ => unreachable!(),
        }
        Ok(())
    }
}
