// SPDX-License-Identifier: MPL-2.0
//! ODF presentation package and automatic styles.
use super::*;
mod annotations;
mod designs;
mod pages;
/// Where the groups, frames and themes of the designs are, as packages of their own.
const SOURCE_FOLDER: &str = "Shara2e7";
const SOURCES: [&str; 2] = ["Shara2e7/design", "Shara2e7/theme"];
fn is_source(path: &str) -> bool {
    SOURCES.iter().any(|start| path.starts_with(start))
}
use crate::edit::{Mark, Mask, Merged, ShapeKind};
use crate::odp::{MIME_ODP, MIME_OTP, Object};
use base64::Engine as _;
pub use designs::odp_design_losses;
pub use pages::{OdpRewrites, odp_rewrites};
use roxmltree::{Document, Node};

const NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;

/// OpenDocument presentation container variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OdpFormat {
    /// Packaged `.odp` presentation (`application/vnd.oasis.opendocument.presentation`).
    Presentation,
    /// Packaged `.otp` presentation template (`application/vnd.oasis.opendocument.presentation-template`).
    Template,
    /// Single-file Flat XML `.fodp` presentation (`<office:document>`).
    FlatXml,
}
fn length(px: f32) -> String {
    format!("{:.5}cm", px * 2.54 / 96.)
}
fn rgb([r, g, b, _]: [u8; 4]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}
fn direction(rtl: bool) -> &'static str {
    if rtl { "rl-tb" } else { "lr-tb" }
}

/// The new parts of a file, with their entries in its manifest.
#[derive(Default)]
struct Store {
    parts: Parts,
    entries: String,
    known: std::collections::HashMap<(&'static str, String, crate::edit::Print), Vec<String>>,
    /// Pictures and clips of the file that is written over, by path.
    old: Parts,
    /// The ones of those that new objects use as well, with their media types.
    reused: std::collections::BTreeMap<String, String>,
}

impl Store {
    /// Know the pictures and clips of the file that is written over. All of its parts stay,
    /// so an object that is written again can lead to the same one.
    fn reuse(&mut self, parts: &Parts) {
        let mut old: Vec<_> = parts.iter().collect();
        old.sort_unstable_by_key(|(path, _)| *path);
        for (path, bytes) in old {
            let Some((folder, ending)) = ["Pictures", "Media"].iter().find_map(|folder| {
                let name = path.strip_prefix(folder)?.strip_prefix('/')?;
                Some((*folder, name.rsplit_once('.')?.1))
            }) else {
                continue;
            };
            // Any other name would have to be written in another way in a link.
            let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/');
            if !path.chars().all(plain) {
                continue;
            }
            // This is the extension that a new part with these bytes would have.
            let extension = match crate::edit::ImageFormat::of(bytes) {
                Some(format) if folder == "Pictures" => format.extension().to_owned(),
                _ => ending.to_ascii_lowercase(),
            };
            let key = (folder, extension, crate::edit::fingerprint(bytes));
            self.known.entry(key).or_default().push(path.clone());
            self.old.insert(path.clone(), bytes.clone());
        }
    }

    /// The path of a part with these bytes. What is there already in the same folder and
    /// with the same extension is not stored again, whoever used it first.
    fn add(
        &mut self,
        folder: &'static str,
        name: &str,
        (extension, kind): (&str, &str),
        bytes: &std::sync::Arc<[u8]>,
    ) -> String {
        let print = crate::edit::fingerprint(bytes);
        let known = self
            .known
            .entry((folder, extension.to_owned(), print))
            .or_default();
        let same = known.iter().find(|path| {
            let part = self.parts.get(*path).or_else(|| self.old.get(*path));
            part.is_some_and(|part| part == bytes)
        });
        if let Some(path) = same {
            if self.old.contains_key(path) {
                self.reused.insert(path.clone(), kind.to_owned());
            }
            return path.clone();
        }
        let path = format!("{folder}/{name}.{extension}");
        known.push(path.clone());
        self.parts.insert(path.clone(), bytes.clone());
        self.entries.push_str(&format!(
            r#"<manifest:file-entry manifest:full-path="{path}" manifest:media-type="{kind}"/>"#
        ));
        path
    }
}

/// Pictures that look the same at first, with their names.
type Named = Vec<(std::sync::Arc<[u8]>, String)>;

#[derive(Default)]
struct Writer {
    destinations: std::collections::HashMap<u64, String>,
    pages: Vec<String>,
    index: usize,
    styles: String,
    resources: String,
    /// The names of the background pictures so far, by what they are of.
    background_images:
        std::collections::HashMap<(crate::edit::Print, crate::edit::PictureMode), Named>,
    prefix: String,
    names: std::collections::HashMap<String, String>,
    store: Store,
    lists: usize,
    line_resources: std::collections::BTreeMap<String, String>,
    /// How many gradients and pictures the shapes have.
    fills: usize,
    /// The colours of the design of the slide that is written.
    palette: [[u8; 4]; 10],
}

/// Which way the colours of a gradient go.
enum Blend {
    /// Clockwise, in 60000ths of a degree.
    Linear(u32),
    Radial(crate::edit::Radial),
}

impl Writer {
    fn href(&self, link: Option<&crate::edit::Hyperlink>) -> Option<String> {
        use crate::edit::Hyperlink::*;
        let name = match link? {
            External(value) => return Some(escape(value)),
            Slide(id) => self.destinations.get(id)?,
            First => self.pages.first()?,
            Last => self.pages.last()?,
            Next => self.pages.get(self.index + 1)?,
            Previous => self.pages.get(self.index.checked_sub(1)?)?,
            Removed => return None,
        };
        Some(format!("#{}", escape(name)))
    }
    /// Store a gradient, and get what a shape or page says to have it.
    fn gradient(&mut self, name: &str, way: &Blend, stops: &[(u32, [u8; 4])]) -> String {
        const LOEXT: &str =
            r#"xmlns:loext="urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0""#;
        let mut stops = stops.to_vec();
        let look = match way {
            Blend::Linear(angle) => {
                let angle = (900 + 3600 - angle / 6000) % 3600;
                (
                    r#"draw:style="linear""#.to_owned(),
                    format!(r#" draw:angle="{angle}""#),
                )
            }
            Blend::Radial(radial) => {
                // There the first colour is at the edge.
                stops.reverse();
                stops.iter_mut().for_each(|stop| stop.0 = 100000 - stop.0);
                let style = match radial.rings {
                    crate::edit::Rings::Circle => "radial",
                    _ => "rectangular",
                };
                let (x, y) = radial.focus.place();
                let place = format!(
                    r#" draw:cx="{}%" draw:cy="{}%""#,
                    (x * 100.) as u32,
                    (y * 100.) as u32
                );
                (format!(r#"draw:style="{style}""#), place)
            }
        };
        let (first, last) = (stops[0], stops[stops.len() - 1]);
        let plain = stops.len() == 2 && first.0 == 0 && last.0 == 100000;
        let whole = |at: u32| f64::from(at) / 100000.;
        let mut each = String::new();
        let mut veil = String::new();
        if !plain {
            for (at, c) in &stops {
                let (at, shown) = (whole(*at), f32::from(c[3]) / 255.);
                each.push_str(&format!(
                    r#"<loext:gradient-stop svg:offset="{at}" loext:color-type="rgb" loext:color-value="{}"/>"#,
                    rgb(*c)
                ));
                veil.push_str(&format!(
                    r#"<loext:opacity-stop svg:offset="{at}" svg:stop-opacity="{shown}"/>"#
                ));
            }
        }
        let (style, place) = look;
        self.resources.push_str(&format!(
            r#"<draw:gradient {NS} {LOEXT} draw:name="{name}" {style} draw:start-color="{}" draw:end-color="{}"{place}>{each}</draw:gradient>"#,
            rgb(first.1),
            rgb(last.1)
        ));
        let mut said = format!(r#"draw:fill="gradient" draw:fill-gradient-name="{name}""#);
        if stops.iter().any(|(_, c)| c[3] < 255) {
            let shown = |c: [u8; 4]| f32::from(c[3]) * 100. / 255.;
            self.resources.push_str(&format!(
                r#"<draw:opacity {NS} {LOEXT} draw:name="{name}veil" {style} draw:start="{}%" draw:end="{}%"{place}>{veil}</draw:opacity>"#,
                shown(first.1),
                shown(last.1)
            ));
            said.push_str(&format!(r#" draw:opacity-name="{name}veil""#));
        }
        said
    }

    /// The gradient of a shape, with the colours it has on this slide.
    fn shape_gradient(&mut self, el: &SlideElement) -> Option<String> {
        use crate::edit::Brush;
        let (way, stops) = match el.appearance.fill.as_ref()? {
            Brush::Linear(angle, stops) => {
                (Blend::Linear(u32::from(*angle) * 60000), stops.as_slice())
            }
            Brush::Radial(radial, stops) => (Blend::Radial(*radial), stops.as_slice()),
            _ => return None,
        };
        let stops: Vec<_> = stops
            .iter()
            .filter_map(|(at, ink)| Some((*at, ink.resolve(&self.palette).ok()?)))
            .collect();
        if stops.len() < 2 {
            return None;
        }
        let name = self.fill_name();
        Some(self.gradient(&name, &way, &stops))
    }

    fn fill_name(&mut self) -> String {
        self.fills += 1;
        format!("{}fill{}", self.prefix, self.fills)
    }

    /// The gradient of a background.
    fn blend(&mut self, name: &str, fill: &crate::edit::Background) -> Option<String> {
        use crate::edit::Background;
        match fill {
            Background::Linear { angle, stops } => {
                Some(self.gradient(name, &Blend::Linear(*angle), stops))
            }
            Background::Radial { radial, stops } => {
                Some(self.gradient(name, &Blend::Radial(*radial), stops))
            }
            _ => None,
        }
    }

    fn background(&mut self, slide: &EditableSlide) -> Result<String> {
        use crate::edit::{Background, PictureMode};
        let name = format!("{}bg{}", self.prefix, slide.id);
        let alpha = |a: u8| f32::from(a) * 100. / 255.;
        Ok(match &slide.background_fill {
            None | Some(Background::Solid(_)) => format!(
                r#"draw:fill="solid" draw:fill-color="{}" draw:opacity="{}%""#,
                rgb(slide.background),
                alpha(slide.background[3])
            ),
            Some(gradient @ (Background::Linear { .. } | Background::Radial { .. })) => {
                self.blend(&name, gradient).context("missing gradient")?
            }
            Some(Background::Pattern {
                preset,
                foreground,
                background,
            }) => {
                let (kind, rotation) = match preset {
                    0 => ("single", 0),
                    1 => ("single", 900),
                    3 => ("single", 1350),
                    4 => ("single", 450),
                    5 => ("double", 450),
                    _ => ("double", 0),
                };
                write!(
                    self.resources,
                    r#"<draw:hatch {NS} draw:name="{name}" draw:style="{kind}" draw:color="{}" draw:distance="0.2cm" draw:rotation="{rotation}"/>"#,
                    rgb(*foreground)
                )?;
                format!(
                    r#"draw:fill="hatch" draw:fill-hatch-name="{name}" draw:fill-hatch-solid="true" draw:fill-color="{}""#,
                    rgb(*background)
                )
            }
            Some(Background::Picture {
                format,
                bytes,
                opacity,
                mode,
            }) => {
                let key = (crate::edit::fingerprint(bytes), *mode);
                let known = self.background_images.get(&key);
                let known = known.and_then(|all| all.iter().find(|(other, _)| other == bytes));
                let name = if let Some((_, existing)) = known {
                    existing.clone()
                } else {
                    let whole = bytes.clone();
                    let (format, bytes) = if let PictureMode::Fill([l, t, r, b]) = *mode {
                        let img = format.decode(bytes)?;
                        let edge = |v: i32, size: u32| {
                            (v as f64 * size as f64 / 100000.)
                                .round()
                                .clamp(0., f64::from(size - 1)) as u32
                        };
                        let (w, h) = (img.width(), img.height());
                        let (x, y) = (edge(l, w), edge(t, h));
                        let crop = img.crop_imm(
                            x,
                            y,
                            w.saturating_sub(x + edge(r, w)).max(1),
                            h.saturating_sub(y + edge(b, h)).max(1),
                        );
                        let mut out = Cursor::new(Vec::new());
                        crop.write_to(&mut out, image::ImageFormat::Png)?;
                        (crate::edit::ImageFormat::Png, out.into_inner().into())
                    } else {
                        (*format, bytes.clone())
                    };
                    let kind = (format.extension(), format.media_type());
                    let path = self.store.add("Pictures", &name, kind, &bytes);
                    write!(
                        self.resources,
                        r#"<draw:fill-image {NS} draw:name="{name}" xlink:href="{path}" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/>"#
                    )?;
                    let known = self.background_images.entry(key).or_default();
                    known.push((whole, name.clone()));
                    name
                };
                let repeat = if *mode == PictureMode::Tile {
                    "repeat"
                } else {
                    "stretch"
                };
                format!(
                    r#"draw:fill="bitmap" draw:fill-image-name="{name}" style:repeat="{repeat}" draw:opacity="{}%""#,
                    alpha(*opacity)
                )
            }
        })
    }

    fn style(&mut self, family: &str, properties: String) -> String {
        let key = format!("{family}:{properties}");
        if let Some(name) = self.names.get(&key) {
            return name.clone();
        }
        let name = format!("{}s{}", self.prefix, self.names.len());
        write!(
            self.styles,
            r#"<style:style style:name="{name}" style:family="{family}">{properties}</style:style>"#
        )
        .unwrap();
        self.names.insert(key, name.clone());
        name
    }
    fn text(&mut self, out: &mut String, paras: &[TextParagraph]) {
        let mut stack = Vec::new();
        for p in paras {
            let mark = p.list.mark();
            let depth = if p.list.shows() {
                usize::from(p.list.level()) + 1
            } else {
                0
            };
            while stack.len() > depth {
                out.push_str("</text:list-item></text:list>");
                stack.pop();
            }
            if depth > 0 {
                let (label, start) = match mark {
                    Mark::Number(scheme, start) => {
                        let (prefix, suffix) = match scheme.name() {
                            "arabicParenBoth" => ("(", ")"),
                            "arabicParenR" => ("", ")"),
                            "arabicPlain" => ("", ""),
                            _ => ("", "."),
                        };
                        (
                            format!(
                                r#"<text:list-level-style-number text:level="{depth}" style:num-format="1" style:num-prefix="{prefix}" style:num-suffix="{suffix}"/>"#
                            ),
                            start,
                        )
                    }
                    Mark::Sign(c) => (
                        format!(
                            r#"<text:list-level-style-bullet text:level="{depth}" text:bullet-char="{}"/>"#,
                            escape(&c.to_string())
                        ),
                        None,
                    ),
                    _ => (
                        format!(
                            r#"<text:list-level-style-bullet text:level="{depth}" text:bullet-char="•"/>"#
                        ),
                        None,
                    ),
                };
                if stack.len() == depth {
                    out.push_str("</text:list-item>");
                    if stack.last() != Some(&label) {
                        out.push_str("</text:list>");
                        stack.pop();
                    }
                }
                while stack.len() < depth {
                    self.lists += 1;
                    let name = format!("{}L{}", self.prefix, self.lists);
                    write!(
                        self.styles,
                        r#"<text:list-style style:name="{name}">{label}</text:list-style>"#
                    )
                    .unwrap();
                    write!(out, r#"<text:list text:style-name="{name}">"#).unwrap();
                    stack.push(label.clone());
                    if stack.len() < depth {
                        out.push_str("<text:list-item>")
                    }
                }
                if let Some(start) = start {
                    write!(out, r#"<text:list-item text:start-value="{start}">"#).unwrap();
                } else {
                    out.push_str("<text:list-item>")
                }
            }
            let align = match p.align {
                TextAlign::Left => "left",
                TextAlign::Right => "right",
                TextAlign::Center => "center",
                _ => "justify",
            };
            let style=self.style("paragraph",format!(r#"<style:paragraph-properties style:writing-mode="{}" fo:text-align="{align}"/>"#,direction(p.rtl)));
            write!(out, r#"<text:p text:style-name="{style}">"#).unwrap();
            for r in &p.runs {
                let weight = if r.bold { "bold" } else { "normal" };
                let italic = if r.italic { "italic" } else { "normal" };
                let size = r.font_size * 0.75;
                let mut extra = String::new();
                if r.spacing != 0 {
                    write!(
                        extra,
                        r#" fo:letter-spacing="{}pt""#,
                        f64::from(r.spacing) / 100.
                    )
                    .unwrap();
                }
                if let Some(color) = r.highlight {
                    write!(extra, r#" fo:background-color="{}""#, rgb(color)).unwrap();
                }
                if r.underline {
                    extra.push_str(r#" style:text-underline-style="solid""#);
                }
                if r.strike {
                    extra.push_str(r#" style:text-line-through-style="solid""#);
                }
                if let Some(font) = &r.font.latin {
                    write!(extra, r#" fo:font-family="{}""#, escape(font)).unwrap();
                }
                if let Some(font) = &r.font.arabic {
                    write!(extra, r#" style:font-family-complex="{}""#, escape(font)).unwrap();
                }
                let style=self.style("text",format!(r#"<style:text-properties fo:font-size="{size}pt" style:font-size-complex="{size}pt" fo:font-weight="{weight}" style:font-weight-complex="{weight}" fo:font-style="{italic}" style:font-style-complex="{italic}" fo:color="{}"{extra}/>"#,rgb(r.color)));
                let text = escape(&r.text.replace('\u{b}', "\n"))
                    .replace('\t', "<text:tab/>")
                    .replace('\n', "<text:line-break/>")
                    .replace("  ", "<text:s text:c=\"2\"/>");
                let text = match r.origin.live {
                    Some(crate::edit::footer::Field::Number) => {
                        format!("<text:page-number>{text}</text:page-number>")
                    }
                    Some(crate::edit::footer::Field::Date(_)) => {
                        format!("<text:date>{text}</text:date>")
                    }
                    None => text,
                };
                let span = format!(r#"<text:span text:style-name="{style}">{text}</text:span>"#);
                if let Some(href) = self.href(r.hyperlink.as_ref()) {
                    write!(
                        out,
                        r#"<text:a xlink:type="simple" xlink:href="{href}">{span}</text:a>"#
                    )
                    .unwrap();
                } else {
                    out.push_str(&span);
                }
            }
            out.push_str("</text:p>");
        }
        for _ in stack {
            out.push_str("</text:list-item></text:list>");
        }
    }
    fn graphic(&mut self, el: &SlideElement, stroke: Option<([u8; 4], f32)>) -> String {
        let mut properties = String::new();
        if let Some((color, width)) = stroke {
            let mut kind = "solid";
            if let Some(dash) = el
                .appearance
                .dash
                .filter(|i| *i > 0 && *i < crate::edit::DASHES.len())
            {
                kind = "dash";
                let name = format!("{}-{}", self.prefix, crate::edit::DASHES[dash]);
                let size = match dash {
                    1 | 8 => 100,
                    3 | 5 | 6 => 800,
                    _ => 400,
                };
                let dots = match dash {
                    4 | 5 | 9 => 1,
                    6 | 10 => 2,
                    _ => 0,
                };
                let extra = if dots == 0 {
                    String::new()
                } else {
                    format!(r#" draw:dots2="{dots}" draw:dots2-length="100%""#)
                };
                self.line_resources.insert(name.clone(),format!(r#"<draw:stroke-dash {NS} draw:name="{name}" draw:style="rect" draw:dots1="1" draw:dots1-length="{size}%"{extra} draw:distance="200%"/>"#));
                write!(properties, r#" draw:stroke-dash="{name}""#).unwrap();
            }
            write!(
                properties,
                r#" draw:stroke="{kind}" svg:stroke-color="{}" svg:stroke-width="{}""#,
                rgb(color),
                length(width)
            )
            .unwrap();
            for (side, end) in ["start", "end"].into_iter().zip(el.appearance.ends) {
                let Some(index) = end.filter(|i| *i > 0 && *i < crate::edit::ENDS.len()) else {
                    continue;
                };
                let name = format!("{}-{}", self.prefix, crate::edit::ENDS[index]);
                let path = match index {
                    2 => "M0 20L10 0L20 20L10 15Z",
                    3 => "M0 10L10 0L20 10L10 20Z",
                    4 => "M10 0A10 10 0 1 1 9.99 0Z",
                    5 => "M0 18L10 0L20 18L18 20L10 5L2 20Z",
                    _ => "M0 20L10 0L20 20Z",
                };
                self.line_resources.insert(name.clone(),format!(r#"<draw:marker {NS} draw:name="{name}" svg:viewBox="0 0 20 20" svg:d="{path}"/>"#));
                write!(
                    properties,
                    r#" draw:marker-{side}="{name}" draw:marker-{side}-width="{}""#,
                    length(width * 3.)
                )
                .unwrap();
            }
        } else {
            properties.push_str(r#" draw:stroke="none""#);
        }
        if let Some(level @ 1..=2) = el.appearance.effects[0] {
            let offset = length(level as f32 * 3.);
            write!(properties,r##" draw:shadow="visible" draw:shadow-color="#000000" draw:shadow-opacity="40%" draw:shadow-offset-x="{offset}" draw:shadow-offset-y="{offset}""##).unwrap();
        }
        properties
    }

    fn plugin(&mut self, el: &SlideElement) -> String {
        let Some(clip) = &el.clip else {
            return String::new();
        };
        let name = format!("{}{}", self.prefix, el.id);
        let mut store = |extension: &str, mime: &str, bytes: &std::sync::Arc<[u8]>| {
            self.store.add("Media", &name, (extension, mime), bytes)
        };
        let path = store(clip.extension, clip.mime, &clip.bytes);
        let mut xml = format!(
            r#"<draw:plugin xlink:href="{path}" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad" draw:mime-type="application/vnd.sun.star.media">"#
        );
        let mut param = |name: &str, value: &str| {
            let _ = write!(
                xml,
                r#"<draw:param draw:name="{name}" draw:value="{}"/>"#,
                escape(value)
            );
        };
        let p = &clip.play;
        param("Loop", if p.looping { "true" } else { "false" });
        param("Mute", if p.muted { "true" } else { "false" });
        param("AutoPlay", if p.automatic { "true" } else { "false" });
        param("HideWhenStopped", if p.hide { "true" } else { "false" });
        for (name, value) in [
            ("TrimStart", p.start),
            ("TrimEnd", p.tail),
            ("FadeIn", p.fade_in),
            ("FadeOut", p.fade_out),
            ("Volume", p.volume),
            ("Slides", p.slides),
        ] {
            param(name, &value.to_string());
        }
        for (at, label) in &p.bookmarks {
            param("Bookmark", &format!("{at}:{label}"));
        }
        if let Some(c) = &clip.captions {
            param("Captions", &store("vtt", "text/vtt", &c.vtt));
        }
        xml.push_str("</draw:plugin>");
        xml
    }
    fn element(&mut self, out: &mut String, el: &SlideElement) {
        let b = el.bounds;
        let mut pos = format!(
            r#"svg:width="{}" svg:height="{}""#,
            length(b.w),
            length(b.h)
        );
        if el.rotation_deg == 0. {
            write!(pos, r#" svg:x="{}" svg:y="{}""#, length(b.x), length(b.y)).unwrap();
        } else {
            write!(
                pos,
                r#" draw:transform="translate({} {}) rotate({}) translate({} {})""#,
                length(-b.w / 2.),
                length(-b.h / 2.),
                -el.rotation_deg.to_radians(),
                length(b.x + b.w / 2.),
                length(b.y + b.h / 2.)
            )
            .unwrap();
        }
        if let Some(class) = el.odp_class() {
            write!(pos, r#" presentation:class="{class}""#).unwrap();
        }
        if let Some(name) = &el.info.name {
            write!(pos, r#" draw:name="{}""#, escape(name)).unwrap();
        }
        let mut description = String::new();
        if !el.info.title.is_empty() {
            write!(
                description,
                "<svg:title>{}</svg:title>",
                escape(&el.info.title)
            )
            .unwrap();
        }
        if !el.info.description.is_empty() && !matches!(el.kind, ElementKind::Image { .. }) {
            write!(
                description,
                "<svg:desc>{}</svg:desc>",
                escape(&el.info.description)
            )
            .unwrap();
        }
        match &el.kind {
            ElementKind::Shape {
                shape,
                fill,
                stroke,
                paragraphs,
            } => {
                let gradient = self.shape_gradient(el).filter(|_| fill.is_some());
                let fill = gradient.unwrap_or_else(|| {
                    fill.map_or_else(
                        || r#"draw:fill="none""#.into(),
                        |c| {
                            format!(
                                r#"draw:fill="solid" draw:fill-color="{}" draw:opacity="{}%""#,
                                rgb(c),
                                u32::from(c[3]) * 100 / 255
                            )
                        },
                    )
                });
                let stroke = self.graphic(el, *stroke);
                let style=self.style("graphic",format!(r#"<style:graphic-properties {fill} {stroke} draw:auto-grow-height="false"/>"#));
                let tag = match shape {
                    ShapeKind::Custom(_) => "path",
                    ShapeKind::TextBox => "frame",
                    ShapeKind::Rect => "rect",
                    ShapeKind::Ellipse => "ellipse",
                    ShapeKind::Line => {
                        let [(x, y), (u, v)] = [el.end(0), el.end(1)];
                        write!(out,r#"<draw:line draw:style-name="{style}" svg:x1="{}" svg:y1="{}" svg:x2="{}" svg:y2="{}"/>"#,length(x),length(y),length(u),length(v)).unwrap();
                        return;
                    }
                    _ => "custom-shape",
                };
                let geometry = if let ShapeKind::Custom(path) = shape {
                    format!(
                        r#" svg:viewBox="0 0 100000 100000" svg:d="{}""#,
                        path.svg_with_flip(100000., el.flip)
                    )
                } else {
                    String::new()
                };
                write!(
                    out,
                    r#"<draw:{tag} draw:style-name="{style}" {pos}{geometry}>"#
                )
                .unwrap();
                if tag == "frame" {
                    out.push_str("<draw:text-box>");
                }
                self.text(out, paragraphs);
                if tag == "frame" {
                    out.push_str("</draw:text-box>");
                }
                if tag == "custom-shape" {
                    let kind = match shape {
                        ShapeKind::RoundRect => "round-rectangle".into(),
                        ShapeKind::Diamond => "diamond".into(),
                        ShapeKind::Arrow => "right-arrow".into(),
                        _ => format!("ooxml-{}", shape.ready().map_or("rect", |r| r.id())),
                    };
                    write!(out, r#"<draw:enhanced-geometry draw:type="{kind}" draw:mirror-horizontal="{}" draw:mirror-vertical="{}"/>"#,el.flip.across,el.flip.down).unwrap();
                }
                write!(out, "{description}</draw:{tag}>").unwrap();
            }
            ElementKind::Image {
                format,
                bytes,
                alt,
                effects,
                ..
            } => {
                let [r, g, b] = effects.border_color;
                let stroke = self.graphic(
                    el,
                    (effects.border > 0).then_some(([r, g, b, 255], f32::from(effects.border))),
                );
                let looks = format!(
                    r#"{stroke} draw:image-opacity="{}%" draw:luminance="{}%" draw:contrast="{}%""#,
                    100 - effects.transparency,
                    effects.brightness,
                    effects.contrast
                );
                let name = format!("{}{}", self.prefix, el.id);
                let kind = (format.extension(), format.media_type());
                let name = self.store.add("Pictures", &name, kind, bytes);
                let plugin = self.plugin(el);
                if !matches!(effects.mask, Mask::Rectangle | Mask::Other) && plugin.is_empty() {
                    // No frame has another form, so it is a shape that has the picture in it.
                    let fill = self.fill_name();
                    self.resources.push_str(&format!(
                        r#"<draw:fill-image {NS} draw:name="{fill}" xlink:href="{name}" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/>"#
                    ));
                    let style = self.style(
                        "graphic",
                        format!(
                            r#"<style:graphic-properties draw:fill="bitmap" draw:fill-image-name="{fill}" style:repeat="stretch" draw:opacity="{}%" {looks}/>"#,
                            100 - effects.transparency
                        ),
                    );
                    let form = match effects.mask {
                        Mask::RoundedRectangle => "round-rectangle".into(),
                        Mask::Oval => "ellipse".into(),
                        Mask::Triangle => "isosceles-triangle".into(),
                        Mask::Diamond => "diamond".into(),
                        Mask::RightArrow => "right-arrow".into(),
                        mask => format!("ooxml-{}", mask.id()),
                    };
                    write!(out,r#"<draw:custom-shape draw:style-name="{style}" {pos}>{description}<svg:desc>{}</svg:desc><draw:enhanced-geometry draw:type="{form}"/></draw:custom-shape>"#,escape(alt)).unwrap();
                    return;
                }
                let style = self.style("graphic", format!("<style:graphic-properties {looks}/>"));
                write!(out,r#"<draw:frame draw:style-name="{style}" {pos}>{plugin}<draw:image xlink:href="{name}" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/>{description}<svg:desc>{}</svg:desc></draw:frame>"#,escape(alt)).unwrap();
            }
            ElementKind::Table {
                rtl,
                col_widths,
                rows,
                ..
            } => {
                let style = self.style(
                    "table",
                    format!(
                        r#"<style:table-properties style:writing-mode="{}"/>"#,
                        direction(*rtl)
                    ),
                );
                write!(out,r#"<draw:frame {pos}><table:table table:name="Table{}" table:style-name="{style}">"#,el.id).unwrap();
                for w in col_widths {
                    let name = self.style(
                        "table-column",
                        format!(
                            r#"<style:table-column-properties style:column-width="{}"/>"#,
                            length(*w)
                        ),
                    );
                    write!(out, r#"<table:table-column table:style-name="{name}"/>"#).unwrap();
                }
                for (i, row) in rows.iter().enumerate() {
                    let name = self.style(
                        "table-row",
                        format!(
                            r#"<style:table-row-properties style:row-height="{}"/>"#,
                            length(row.height)
                        ),
                    );
                    write!(out, r#"<table:table-row table:style-name="{name}">"#).unwrap();
                    for (j, cell) in row.cells.iter().enumerate() {
                        if cell.merged != Merged::No {
                            out.push_str("<table:covered-table-cell/>");
                            continue;
                        }
                        let cols = 1 + row.cells[j + 1..]
                            .iter()
                            .take_while(|c| c.merged == Merged::Before)
                            .count();
                        let lines = 1 + rows[i + 1..]
                            .iter()
                            .take_while(|r| r.cells[j].merged == Merged::Above)
                            .count();
                        let color = cell.fill.map_or_else(|| "transparent".into(), rgb);
                        let mut extra = String::new();
                        for (i, side) in ["left", "right", "top", "bottom"].into_iter().enumerate()
                        {
                            if let Some((width, c)) = cell.format.borders[i] {
                                let value = if width == 0 {
                                    "none".into()
                                } else {
                                    format!("{}pt solid {}", width as f32 / 12700., rgb(c))
                                };
                                write!(extra, r#" fo:border-{side}="{value}""#).unwrap();
                            }
                            if let Some(margin) = cell.format.margins[i] {
                                write!(extra, r#" fo:padding-{side}="{}""#, length(margin))
                                    .unwrap();
                            }
                        }
                        if let Some(anchor) = cell.format.anchor {
                            let align = match anchor {
                                "ctr" => "middle",
                                "b" => "bottom",
                                _ => "top",
                            };
                            write!(extra, r#" style:vertical-align="{align}""#).unwrap();
                        }
                        let name=self.style("table-cell",format!(r##"<style:table-cell-properties fo:background-color="{color}" fo:border="0.75pt solid #808080"{extra}/>"##));
                        write!(out,r#"<table:table-cell table:style-name="{name}" table:number-columns-spanned="{cols}" table:number-rows-spanned="{lines}">"#).unwrap();
                        self.text(out, &cell.paragraphs);
                        out.push_str("</table:table-cell>");
                    }
                    out.push_str("</table:table-row>");
                }
                write!(out, "</table:table>{description}</draw:frame>").unwrap();
            }
            ElementKind::Chart(c) => {
                use crate::chart::{Kind, OWN_CHART};
                // The nearest class of the format. What it cannot say goes in
                // attributes of our own, which other programs pass over.
                let class = |kind: Kind| match kind {
                    Kind::Bar | Kind::Column | Kind::Waterfall | Kind::Funnel => "bar",
                    Kind::Line => "line",
                    Kind::Pie | Kind::Treemap => "circle",
                    Kind::Doughnut => "ring",
                    Kind::Scatter => "scatter",
                    Kind::Area => "area",
                };
                let first = c.kind_of(0);
                let vertical = matches!(first, Kind::Bar | Kind::Funnel);
                let mut own = String::new();
                if first.modern() {
                    write!(
                        own,
                        r#" xmlns:shr="{OWN_CHART}" shr:kind="{}" shr:connectors="{}""#,
                        first.id(),
                        c.connectors
                    )
                    .unwrap();
                    if !c.totals.is_empty() {
                        let totals: Vec<_> = c.totals.iter().map(ToString::to_string).collect();
                        write!(own, r#" shr:totals="{}""#, totals.join(" ")).unwrap();
                    }
                }
                let combined = c.combined();
                let title = |text: &str| {
                    if text.is_empty() {
                        String::new()
                    } else {
                        format!(
                            r#"<chart:title><text:p text:style-name="chartTitle">{}</text:p></chart:title>"#,
                            escape(text)
                        )
                    }
                };
                let labels = if c.labels {
                    r#" chart:data-label-number="value""#
                } else {
                    ""
                };
                let look = |name: &str, line: bool, color: crate::Color| {
                    let (ink, shown) = (rgb(color), f32::from(color[3]) * 100. / 255.);
                    let stroke = if line { "solid" } else { "none" };
                    format!(
                        r#"<style:style style:name="{name}" style:family="chart"><style:chart-properties{labels}/><style:graphic-properties draw:fill="solid" draw:fill-color="{ink}" draw:opacity="{shown:.1}%" draw:stroke="{stroke}" svg:stroke-color="{ink}" svg:stroke-opacity="{shown:.1}%"/></style:style>"#
                    )
                };
                let mut looks = String::new();
                for (i, s) in c.series.iter().enumerate() {
                    let line = matches!(c.kind_of(i), Kind::Line | Kind::Scatter);
                    looks.push_str(&look(&format!("series{i}"), line, s.color));
                }
                for (i, color) in c.slices.iter().enumerate() {
                    looks.push_str(&look(&format!("slice{i}"), false, *color));
                }
                write!(out,r#"<draw:frame {pos}><draw:object><office:document xmlns:chart="urn:oasis:names:tc:opendocument:xmlns:chart:1.0" office:mimetype="application/vnd.oasis.opendocument.chart" office:version="1.3"><office:automatic-styles><style:style style:name="chartTitle" style:family="paragraph"><style:paragraph-properties style:writing-mode="{}"/></style:style><style:style style:name="plot" style:family="chart"><style:chart-properties chart:vertical="{}" chart:stacked="{}" chart:percentage="{}"{labels}/></style:style>{looks}</office:automatic-styles><office:body><office:chart><chart:chart{own} chart:class="chart:{}" svg:width="{}" svg:height="{}"><chart:title><text:p text:style-name="chartTitle">{}</text:p></chart:title>"#,direction(c.rtl),vertical,c.stacked,c.percent,class(first),length(b.w),length(b.h),escape(&c.title)).unwrap();
                if c.legend {
                    out.push_str(r#"<chart:legend chart:legend-position="bottom"/>"#)
                }
                let end = c.categories.len() + 1;
                write!(out,r#"<chart:plot-area chart:style-name="plot"><chart:axis chart:dimension="x" chart:name="x">{}<chart:categories table:cell-range-address="local-table.A2:.A{end}"/></chart:axis><chart:axis chart:dimension="y" chart:name="y">{}</chart:axis>"#,title(&c.axes[0]),title(&c.axes[1])).unwrap();
                if (0..c.series.len()).any(|i| c.on_second(i)) {
                    write!(out,r#"<chart:axis chart:dimension="y" chart:name="secondary-y">{}</chart:axis>"#,title(&c.second_axis)).unwrap();
                }
                for i in 0..c.series.len() {
                    let col = (b'B' + i as u8) as char;
                    let kind = c.kind_of(i);
                    let mut more = String::new();
                    if combined {
                        write!(more, r#" xmlns:shr="{OWN_CHART}" shr:kind="{}""#, kind.id())
                            .unwrap();
                    }
                    if c.on_second(i) {
                        more.push_str(r#" chart:attached-axis="secondary-y""#);
                    }
                    let class = class(kind);
                    write!(out,r#"<chart:series{more} chart:style-name="series{i}" chart:class="chart:{class}" chart:values-cell-range-address="local-table.{col}2:.{col}{end}" chart:label-cell-address="local-table.{col}1">"#).unwrap();
                    if i == 0 {
                        // The parts of a pie and the tiles of a treemap have their own colours.
                        for slice in 0..c.slices.len() {
                            write!(
                                out,
                                r#"<chart:data-point chart:style-name="slice{slice}"/>"#
                            )
                            .unwrap();
                        }
                    }
                    out.push_str("</chart:series>");
                }
                out.push_str(r#"</chart:plot-area><table:table table:name="local-table"><table:table-header-rows><table:table-row><table:table-cell/>"#);
                for s in &c.series {
                    write!(out,r#"<table:table-cell office:value-type="string"><text:p>{}</text:p></table:table-cell>"#,escape(&s.name)).unwrap()
                }
                out.push_str("</table:table-row></table:table-header-rows><table:table-rows>");
                for (i, category) in c.categories.iter().enumerate() {
                    write!(out,r#"<table:table-row><table:table-cell office:value-type="string"><text:p>{}</text:p></table:table-cell>"#,escape(category)).unwrap();
                    for s in &c.series {
                        write!(
                            out,
                            r#"<table:table-cell office:value-type="float" office:value="{}"/>"#,
                            s.values[i]
                        )
                        .unwrap()
                    }
                    out.push_str("</table:table-row>");
                }
                write!(out,"</table:table-rows></table:table></chart:chart></office:chart></office:body></office:document></draw:object>{description}</draw:frame>").unwrap()
            }
            ElementKind::SmartArt(art) => {
                // The format has no diagrams, so this is a group of shapes.
                let [light, dark, _, _, accent, ..] = self.palette;
                write!(out, "<draw:g>{description}").unwrap();
                for shape in art.shapes(el.bounds, [accent, light, dark]) {
                    self.element(out, &shape);
                }
                out.push_str("</draw:g>");
            }
            ElementKind::Kept {
                what: crate::edit::KeptKind::Connector,
                hidden: false,
                stroke,
                ..
            } => {
                let properties = self.graphic(el, *stroke);
                let style = self.style(
                    "graphic",
                    format!(r#"<style:graphic-properties {properties}/>"#),
                );
                let route = match el.connector.as_ref().map(|link| link.preset.id()) {
                    Some(name) if name.starts_with("bent") => "standard",
                    Some(name) if name.starts_with("curved") => "curve",
                    _ => "line",
                };
                let [(x, y), (u, v)] = [el.end(0), el.end(1)];
                write!(out,r#"<draw:connector draw:style-name="{style}" draw:type="{route}" svg:x1="{}" svg:y1="{}" svg:x2="{}" svg:y2="{}"/>"#,length(x),length(y),length(u),length(v)).unwrap();
            }
            ElementKind::Kept { .. } => {}
        }
    }
}

fn attr<'a>(node: Node<'a, '_>, key: &str) -> Option<&'a str> {
    node.attributes()
        .find(|a| a.name() == key)
        .map(|a| a.value())
}
fn notes(out: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    out.push_str(r#"<presentation:notes><draw:frame presentation:class="notes" svg:x="2cm" svg:y="12cm" svg:width="17cm" svg:height="13cm"><draw:text-box>"#);
    for line in text.split('\n') {
        write!(out, "<text:p>{}</text:p>", escape(line)).unwrap();
    }
    out.push_str("</draw:text-box></draw:frame></presentation:notes>");
}

fn layout(deck: &DeckSession) -> String {
    format!(
        r#"<office:document-styles {NS} office:version="1.3"><office:styles/><office:automatic-styles><style:page-layout style:name="Layout"><style:page-layout-properties fo:page-width="{}" fo:page-height="{}" style:print-orientation="{}" fo:margin="0cm"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Default" style:page-layout-name="Layout"/></office:master-styles></office:document-styles>"#,
        length(deck.width()),
        length(deck.height()),
        if deck.width() >= deck.height() {
            "landscape"
        } else {
            "portrait"
        }
    )
}

fn source_part<'a>(parts: &'a Parts, key: &str) -> Result<&'a str> {
    Ok(std::str::from_utf8(
        parts.get(key).map_or(&[][..], |v| v.as_ref()),
    )?)
}

/// Save to ODP. Supply the original ODP and its matching editing snapshot
/// together so unchanged page objects can stay in their native form.
pub fn write_odp_bytes(
    deck: &DeckSession,
    original: Option<(&[u8], &[EditableSlide])>,
) -> Result<Vec<u8>> {
    write_odp_format_bytes(deck, OdpFormat::Presentation, original)
}

/// Save to an OpenDocument Presentation Template (`.otp`).
pub fn write_otp_bytes(
    deck: &DeckSession,
    original: Option<(&[u8], &[EditableSlide])>,
) -> Result<Vec<u8>> {
    write_odp_format_bytes(deck, OdpFormat::Template, original)
}

/// Save to a single-file Flat XML OpenDocument Presentation (`.fodp`),
/// embedding media via `<office:binary-data>` and enforcing strict XML budgets.
pub fn write_fodp_bytes(
    deck: &DeckSession,
    original: Option<(&[u8], &[EditableSlide])>,
) -> Result<Vec<u8>> {
    write_odp_format_bytes(deck, OdpFormat::FlatXml, original)
}

/// Serialize a [`DeckSession`] into `.odp`, `.otp`, or `.fodp`.
///
/// A new file gets the designs of a PowerPoint presentation. Over the original, they are
/// only written again when they were edited, or when a slide has another one now. It is an
/// error if they do not fit in the file: they are never left out without a word.
pub fn write_odp_format_bytes(
    deck: &DeckSession,
    format: OdpFormat,
    original: Option<(&[u8], &[EditableSlide])>,
) -> Result<Vec<u8>> {
    ensure!(!deck.slides().is_empty(), "cannot export empty deck");
    let mime = match format {
        OdpFormat::Presentation | OdpFormat::FlatXml => MIME_ODP,
        OdpFormat::Template => MIME_OTP,
    };
    let (mut parts, baseline) = match original {
        Some((bytes, old)) => (crate::odp::unpack_any(bytes)?, old),
        None => (Parts::new(), &[][..]),
    };
    let objects = if original.is_some() {
        crate::odp::page_objects(&parts)?
    } else {
        vec![]
    };
    let mut writer = Writer::default();
    let source = source_part(&parts, "content.xml")?;
    let doc = (!source.is_empty())
        .then(|| crate::odp::parse_large(source))
        .transpose()?;
    let mut namespaces = deck.theme.as_ref().map_or_else(String::new, |t| t.odp());
    let mut automatic = String::new();
    let mut pages = vec![];
    // The texts of headers and footers come before the pages, the settings of the slide
    // show after them.
    let (mut before_pages, mut after_pages) = (String::new(), String::new());
    if let Some(doc) = &doc {
        let root = doc.root_element();
        for ns in root.namespaces() {
            if let Some(name) = ns.name().filter(|s| *s != "shrtheme")
                && !NS.contains(&format!("xmlns:{name}="))
            {
                write!(namespaces, r#" xmlns:{name}="{}""#, escape(ns.uri())).unwrap();
            }
        }
        for node in root.children().filter(Node::is_element) {
            match node.tag_name().name() {
                "automatic-styles" => {
                    for style in node.children().filter(Node::is_element) {
                        automatic.push_str(&source[style.range()]);
                    }
                }
                "body" => {
                    for n in node
                        .children()
                        .filter(|n| n.tag_name().name() == "presentation")
                        .flat_map(|n| n.children())
                        .filter(Node::is_element)
                    {
                        if n.tag_name().name() == "page" {
                            pages.push(n);
                        } else if pages.is_empty() {
                            before_pages.push_str(&source[n.range()]);
                        } else {
                            after_pages.push_str(&source[n.range()]);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    for i in 0.. {
        let prefix = format!("Shr{i}_");
        let media_prefix = format!("Pictures/{prefix}");
        if !source.contains(&prefix)
            && !source_part(&parts, "styles.xml")?.contains(&prefix)
            && !parts.keys().any(|k| {
                k.starts_with(&media_prefix)
                    || k.strip_prefix("Media/")
                        .is_some_and(|s| s.starts_with(&prefix))
            })
        {
            writer.prefix = prefix;
            break;
        }
    }
    writer.store.reuse(&parts);
    let before = original.map(|(_, slides)| (&parts, slides));
    let redesigned = designs::wanted(deck, before);
    let designs = if redesigned {
        designs::export(deck, &mut writer)?
    } else {
        designs::Export::default()
    };
    let file = pages::File::new(source, &parts, format);
    let places = pages::by_id(baseline);
    let mut body = String::new();
    for (index, slide) in deck.slides().iter().enumerate() {
        let name = places
            .get(&slide.id)
            .filter(|_| !redesigned)
            .and_then(|&i| pages.get(i))
            .and_then(|p| attr(*p, "name"))
            .map_or_else(|| format!("Slide {}", index + 1), str::to_owned);
        writer.destinations.insert(slide.id, name.clone());
        writer.pages.push(name);
    }
    let (mut kept, mut rewritten) = (0, 0);
    for (index, slide) in deck.slides().iter().enumerate() {
        // The page this slide was. With another design its objects are written again, but
        // what the editor does not know still stays.
        let was = places
            .get(&slide.id)
            .and_then(|&i| Some((&baseline[i], *pages.get(i)?, objects.get(i)?)));
        let old = was
            .filter(|_| !redesigned)
            .map(|(before, page, _)| (before, page));
        let original = was.map(|(before, page, objects)| {
            pages::Original::new(&file, before, page, &objects.children, slide, old.is_some())
        });
        if let Some((before, page)) = old
            && before == slide
            && original.as_ref().is_some_and(|page| page.keeps_clips())
        {
            kept += before.elements.len();
            body.push_str(&source[page.range()]);
            continue;
        }
        let rtl = slide.reads_rtl();
        let master_changed = old.is_some()
            && original
                .as_ref()
                .is_some_and(|page| page.changes_master(slide));
        let (style, new_style) = if let Some((before, page)) = old
            && before.layout_rtl == slide.layout_rtl
            && !master_changed
            && before.motion.transition == slide.motion.transition
            && before.background == slide.background
            && before.background_fill == slide.background_fill
            && before.hide_master_graphics == slide.hide_master_graphics
        {
            (escape(attr(page, "style-name").unwrap_or("")), false)
        } else {
            // A save before this one can have hidden the master, when an object of it was
            // changed or deleted. The slide itself does not say that.
            let stays_hidden = old.is_some()
                && was.is_some_and(|(before, _, objects)| {
                    objects.hides_master
                        && before.hide_master_graphics == slide.hide_master_graphics
                });
            let hide = if master_changed || stays_hidden || slide.hide_master_graphics {
                r#" presentation:background-objects-visible="false""#
            } else {
                ""
            };
            let fill = writer.background(slide)?;
            let t = slide.motion.transition;
            let speed = if t.ms < 750 {
                "fast"
            } else if t.ms < 1500 {
                "medium"
            } else {
                "slow"
            };
            let motion = if t.kind == 0 {
                String::new()
            } else {
                format!(
                    r#"{} presentation:transition-speed="{speed}""#,
                    t.odp_attributes()
                )
            };
            // The slide has its footers as objects of its own, unless it still is the page
            // that shows those of its master.
            let shown = match old {
                Some((_, page)) => pages::shown(page),
                None => pages::NO_FOOTERS.to_owned(),
            };
            let style = writer.style(
                "drawing-page",
                format!(
                    r#"<style:drawing-page-properties{hide}{shown}{motion} {fill} style:writing-mode="{}"/>"#,
                    direction(rtl)
                ),
            );
            (style, true)
        };
        let master = old
            .and_then(|(_, p)| attr(p, "master-page-name"))
            .or_else(|| pages.first().and_then(|p| attr(*p, "master-page-name")))
            .unwrap_or("Default");
        let master = designs.pages.get(index).map_or(master, String::as_str);
        let layout_ref = if designs.pages.is_empty() {
            String::new()
        } else {
            format!(r#" presentation:presentation-page-layout-name="L{master}""#)
        };
        let name = old
            .and_then(|(_, p)| attr(p, "name"))
            .map_or_else(|| format!("Slide {}", index + 1), escape);
        let visible = if slide.hidden { "hidden" } else { "visible" };
        let rest = was.map_or_else(String::new, |(_, page, _)| {
            pages::attributes(source, page, !layout_ref.is_empty(), new_style)
        });
        write!(body,r#"<draw:page draw:name="{name}" draw:master-page-name="{}"{layout_ref} draw:style-name="{style}" presentation:visibility="{visible}"{rest}>"#,escape(master)).unwrap();
        writer.index = index;
        writer.palette = deck.theme_colors(index);
        // Unchanged objects retain their native XML and package references,
        // even when another object was edited, removed or reordered.
        let skip = original.as_ref().map_or(0, |page| page.skip);
        let elements: Vec<_> = slide.elements[skip..]
            .iter()
            .filter(|el| {
                el.odp_node != Some(Object::Master)
                    || !slide.hide_master_graphics
                        && (master_changed
                            || old.is_none()
                            || original.as_ref().is_some_and(|page| page.has(el)))
            })
            .collect();
        let mut between = vec![];
        if let Some(page) = &original {
            body.extend(page.first.iter().copied());
            between = page.between(slide, &elements);
            kept += page.foreign();
        }
        let mut between = between.into_iter();
        for el in elements {
            body.extend(between.next());
            if let Some(xml) = original.as_ref().and_then(|page| page.verbatim(el)) {
                kept += 1;
                body.push_str(&xml);
                continue;
            }
            rewritten += 1;
            let href = writer.href(el.hyperlink.as_ref());
            if let Some(href) = &href {
                write!(body, r#"<draw:a xlink:type="simple" xlink:href="{href}">"#).unwrap();
            }
            writer.element(&mut body, el);
            if href.is_some() {
                body.push_str("</draw:a>");
            }
        }
        body.extend(between);
        if let Some(page) = &original {
            body.extend(page.annotations.iter().copied());
        }
        if old.is_none_or(|(before, _)| before.comments != slide.comments) {
            // The pages that stay as they were can have names of an earlier save.
            let names = format!("{}c{index}", writer.prefix);
            annotations::write(&mut body, &names, deck.comments(index));
        }
        if let Some(page) = &original {
            body.extend(page.last.iter().copied());
        }
        if let Some(xml) = original.as_ref().and_then(|page| page.notes) {
            body.push_str(xml);
        } else {
            notes(&mut body, &slide.notes);
        }
        body.push_str("</draw:page>");
    }
    let fonts = doc
        .as_ref()
        .and_then(|d| {
            d.root_element()
                .children()
                .find(|n| n.tag_name().name() == "font-face-decls")
        })
        .map_or("", |n| &source[n.range()]);
    let content = format!(
        r#"<office:document-content {NS}{namespaces} office:version="1.3">{fonts}<office:automatic-styles>{automatic}{}</office:automatic-styles><office:body><office:presentation>{before_pages}{body}{after_pages}</office:presentation></office:body></office:document-content>"#,
        writer.styles
    );
    let manifest = source_part(&parts, "META-INF/manifest.xml")?;
    let mut extra = String::new();
    let mut manifest_ns = String::new();
    let mut reused = writer.store.reused;
    if !manifest.is_empty() {
        let doc = Document::parse(manifest)?;
        for ns in doc.root_element().namespaces() {
            if let Some(name) = ns.name()
                && name != "manifest"
            {
                write!(manifest_ns, r#" xmlns:{name}="{}""#, escape(ns.uri())).unwrap();
            }
        }
        for node in doc.root_element().children().filter(Node::is_element) {
            let path = attr(node, "full-path");
            if !matches!(path, Some("/" | "content.xml" | "styles.xml" | "meta.xml"))
                && !(designs.styles.is_some() && path.is_some_and(is_source))
            {
                extra.push_str(&manifest[node.range()]);
                // One entry is enough for a part that new objects lead to as well.
                if let Some(path) = path {
                    reused.remove(path);
                }
            }
        }
    }
    for (path, kind) in &reused {
        write!(
            extra,
            r#"<manifest:file-entry manifest:full-path="{path}" manifest:media-type="{}"/>"#,
            escape(kind)
        )?;
    }
    let manifest = format!(
        r#"<manifest:manifest{manifest_ns} xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3"><manifest:file-entry manifest:full-path="/" manifest:version="1.3" manifest:media-type="{mime}"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/><manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/><manifest:file-entry manifest:full-path="meta.xml" manifest:media-type="text/xml"/>{extra}{}</manifest:manifest>"#,
        writer.store.entries
    );
    Document::parse(&manifest)?;
    parts.remove("mimetype");
    if designs.styles.is_some() {
        // Those of the file it was opened from have new names now.
        parts.retain(|path, _| !is_source(path));
    }
    parts.extend(writer.store.parts);
    parts.insert("content.xml".into(), content.into_bytes().into());
    parts.insert("META-INF/manifest.xml".into(), manifest.into_bytes().into());
    parts
        .entry("styles.xml".into())
        .or_insert_with(|| layout(deck).into_bytes().into());
    if let Some(styles) = designs.styles {
        parts.insert("styles.xml".into(), styles.into_bytes().into());
    }
    // Backgrounds, stroke dashes and markers share the ODF styles section.
    writer.resources.extend(writer.line_resources.into_values());
    if original.is_some() || !writer.resources.is_empty() {
        let source = source_part(&parts, "styles.xml")?;
        let doc = Document::parse(source)?;
        let root = doc.root_element();
        let mut patch = crate::keep::Patch::new(source);
        let resources = writer.resources;
        for layout in root
            .descendants()
            .filter(|n| n.has_tag_name("page-layout-properties"))
        {
            for a in layout.attributes() {
                let value = match a.name() {
                    "page-width" => length(deck.width()),
                    "page-height" => length(deck.height()),
                    "print-orientation" => if deck.width() >= deck.height() {
                        "landscape"
                    } else {
                        "portrait"
                    }
                    .to_owned(),
                    _ => continue,
                };
                patch.replace(a.range_value(), value);
            }
        }
        if !resources.is_empty() {
            if let Some(node) = root.children().find(|n| n.has_tag_name("styles")) {
                patch.append(node, &resources);
            } else {
                patch.insert(
                    root,
                    &["automatic-styles", "master-styles"],
                    &format!("<office:styles {NS}>{resources}</office:styles>"),
                );
            }
        }
        let styles = patch.finish(0..source.len());
        Document::parse(&styles)?;
        parts.insert("styles.xml".into(), styles.into_bytes().into());
    }
    parts.entry("meta.xml".into()).or_insert_with(||format!(r#"<office:document-meta {NS} office:version="1.3"><office:meta/></office:document-meta>"#).into_bytes().into());
    let bytes = if format == OdpFormat::FlatXml {
        serialize_flat_odp(&parts, mime)?
    } else {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        zip.start_file("mimetype", options)?;
        zip.write_all(mime.as_bytes())?;
        let mut names = parts.keys().collect::<Vec<_>>();
        names.sort_unstable();
        for name in names {
            zip.start_file(name.as_str(), options)?;
            zip.write_all(&parts[name])?;
        }
        zip.finish()?.into_inner()
    };
    ensure!(
        bytes.len() <= crate::MAX_INPUT,
        "serialized presentation exceeds the input limit of the reader"
    );
    let opened = crate::open(&bytes)?;
    let expected_format = match format {
        OdpFormat::Presentation => crate::DeckFormat::Odp,
        OdpFormat::Template => crate::DeckFormat::Otp,
        OdpFormat::FlatXml => crate::DeckFormat::Fodp,
    };
    ensure!(
        opened.source_format() == Some(expected_format)
            && opened.len() == deck.slide_count()
            && (0..opened.len()).all(|i| opened.slide(i).is_some_and(|slide| !slide.truncated)),
        "incomplete ODP"
    );
    if original.is_some() {
        crate::diagnostics::Event::ObjectsKept { kept, rewritten }.record();
    }
    crate::diagnostics::Event::SaveFormat {
        format: expected_format.into(),
        slides: deck.slide_count(),
    }
    .record();
    Ok(bytes)
}

/// Documents inside of each other, as in a chart in a spreadsheet on a slide.
const MAX_DOCUMENT_DEPTH: usize = 4;

/// Take some of the room in a flat file before anything is made that needs it.
fn spend(remaining: &mut usize, bytes: usize) -> Result<()> {
    *remaining = remaining
        .checked_sub(bytes)
        .context("the file would be too large to open again")?;
    Ok(())
}

/// The parts a flat file has no room for go where the XML refers to them. A clip can't:
/// only its picture stays. See [`OdpRewrites::media`].
fn inline_parts(path: &str, parts: &Parts, depth: usize, remaining: &mut usize) -> Result<String> {
    let source = source_part(parts, path)?;
    spend(remaining, source.len())?;
    let doc = Document::parse(source)?;
    let mut patch = crate::keep::Patch::new(source);
    for n in doc.descendants().filter(|n| {
        matches!(
            n.tag_name().name(),
            "image"
                | "fill-image"
                | "object"
                | "object-ole"
                | "plugin"
                | "design-source"
                | "design-theme"
        )
    }) {
        let Some(target) =
            attr(n, "href").and_then(|href| crate::resolve(path, href.trim_end_matches('/')))
        else {
            continue;
        };
        if n.tag_name().name() == "plugin" {
            // One on the web stays where it is.
            if parts.contains_key(&target) {
                patch.remove(n);
            }
            continue;
        }
        let inside = if n.tag_name().name() == "object" {
            inline_document(&target, parts, depth, remaining)?
        } else if let Some(bytes) = parts.get(&target) {
            let encoded_len = bytes.len().div_ceil(3).saturating_mul(4)
                + "<office:binary-data></office:binary-data>".len();
            spend(remaining, encoded_len)?;
            let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
            Some(format!(
                "<office:binary-data>{encoded}</office:binary-data>"
            ))
        } else {
            None
        };
        let Some(inside) = inside else { continue };
        for a in n.attributes() {
            if matches!(a.name(), "href" | "type" | "show" | "actuate") {
                patch.replace(a.range(), "");
            }
        }
        patch.append(n, &inside);
    }
    Ok(patch.finish(0..source.len()))
}

fn section<'a>(root: Node, xml: &'a str, tag: &str) -> &'a str {
    root.children()
        .find(|n| n.tag_name().name() == tag)
        .map_or("", |n| &xml[n.range()])
}

/// A document in a folder of the package, as one element. None if there is none.
fn inline_document(
    folder: &str,
    parts: &Parts,
    depth: usize,
    remaining: &mut usize,
) -> Result<Option<String>> {
    let path = format!("{folder}/content.xml");
    if depth == 0 || !parts.contains_key(&path) {
        return Ok(None);
    }
    let content = inline_parts(&path, parts, depth - 1, remaining)?;
    let content_doc = Document::parse(&content)?;
    let root = content_doc.root_element();
    if root.tag_name().name() != "document-content" {
        // A formula.
        return Ok(Some(content[root.range()].to_owned()));
    }
    let path = format!("{folder}/styles.xml");
    let styles = if parts.contains_key(&path) {
        inline_parts(&path, parts, depth - 1, remaining)?
    } else {
        "<none/>".to_owned()
    };
    let styles_doc = Document::parse(&styles)?;
    // Both parts are now in one element, so a prefix has one meaning.
    let mut names = std::collections::BTreeMap::new();
    for ns in root
        .namespaces()
        .chain(styles_doc.root_element().namespaces())
    {
        ensure!(
            *names.entry(ns.name()).or_insert(ns.uri()) == ns.uri(),
            "embedded document namespaces"
        );
    }
    let mut out = "<office:document".to_owned();
    for (name, uri) in names {
        let name = name.map_or_else(String::new, |name| format!(":{name}"));
        write!(out, r#" xmlns{name}="{}""#, crate::keep::escape_attr(uri))?;
    }
    for a in root.attributes() {
        write!(out, " {}", &content[a.range()])?;
    }
    let manifest = source_part(parts, "META-INF/manifest.xml")?;
    let manifest = Document::parse(if manifest.is_empty() {
        "<none/>"
    } else {
        manifest
    })?;
    if let Some(mime) = manifest
        .descendants()
        .find(|n| attr(*n, "full-path").is_some_and(|s| s.trim_end_matches('/') == folder))
        .and_then(|n| attr(n, "media-type"))
        .filter(|mime| !mime.is_empty())
    {
        write!(
            out,
            r#" office:mimetype="{}""#,
            crate::keep::escape_attr(mime)
        )?;
    }
    out.push('>');
    let styles_root = styles_doc.root_element();
    let either = |tag| match section(root, &content, tag) {
        "" => section(styles_root, &styles, tag),
        found => found,
    };
    // The order of these is fixed.
    out.push_str(section(root, &content, "scripts"));
    out.push_str(either("font-face-decls"));
    out.push_str(section(styles_root, &styles, "styles"));
    out.push_str("<office:automatic-styles>");
    for (root, xml) in [(styles_root, &styles), (root, &content)] {
        for n in root
            .children()
            .filter(|n| n.tag_name().name() == "automatic-styles")
            .flat_map(|n| n.children())
            .filter(Node::is_element)
        {
            out.push_str(&xml[n.range()]);
        }
    }
    out.push_str("</office:automatic-styles>");
    out.push_str(section(styles_root, &styles, "master-styles"));
    out.push_str(section(root, &content, "body"));
    out.push_str("</office:document>");
    Ok(Some(out))
}

fn serialize_flat_odp(parts: &Parts, mime: &str) -> Result<Vec<u8>> {
    let meta_raw = source_part(parts, "meta.xml")?;
    let mut remaining = crate::odp::MAX_PAGES_BYTES;
    spend(&mut remaining, meta_raw.len() + NS.len())?;
    let content_raw = inline_parts("content.xml", parts, MAX_DOCUMENT_DEPTH, &mut remaining)?;
    let styles_raw = inline_parts("styles.xml", parts, MAX_DOCUMENT_DEPTH, &mut remaining)?;

    let content_doc = Document::parse(&content_raw)?;
    let styles_doc = Document::parse(&styles_raw)?;
    let meta_doc = Document::parse(meta_raw)?;

    let mut declared = std::collections::HashSet::new();
    let mut extra_ns = String::new();
    for root in [content_doc.root_element(), styles_doc.root_element()] {
        for ns in root.namespaces() {
            if let Some(name) = ns.name()
                && !NS.contains(&format!("xmlns:{name}="))
                && declared.insert(name.to_owned())
            {
                write!(
                    extra_ns,
                    r#" xmlns:{name}="{}""#,
                    crate::keep::escape_attr(ns.uri())
                )?;
            }
        }
    }

    let mut extra_attrs = String::new();
    let content_root = content_doc.root_element();
    for a in content_root.attributes() {
        if matches!(a.name(), "version" | "mimetype") {
            continue;
        }
        let prefix = a.namespace().and_then(|uri| {
            content_root
                .namespaces()
                .find(|ns| ns.uri() == uri)
                .and_then(|ns| ns.name())
        });
        match prefix {
            Some(p) => write!(
                extra_attrs,
                r#" {p}:{}="{}""#,
                a.name(),
                crate::keep::escape_attr(a.value())
            )?,
            None => write!(
                extra_attrs,
                r#" {}="{}""#,
                a.name(),
                crate::keep::escape_attr(a.value())
            )?,
        }
    }

    let meta_section = meta_doc
        .root_element()
        .children()
        .find(|n| n.tag_name().name() == "meta")
        .map_or("<office:meta/>", |n| &meta_raw[n.range()]);

    let fonts_section = content_root
        .children()
        .find(|n| n.tag_name().name() == "font-face-decls")
        .map(|n| &content_raw[n.range()])
        .or_else(|| {
            styles_doc
                .root_element()
                .children()
                .find(|n| n.tag_name().name() == "font-face-decls")
                .map(|n| &styles_raw[n.range()])
        })
        .unwrap_or("");

    let styles_section = styles_doc
        .root_element()
        .children()
        .find(|n| n.tag_name().name() == "styles")
        .map_or("<office:styles/>", |n| &styles_raw[n.range()]);

    let mut auto_styles = String::new();
    if let Some(node) = styles_doc
        .root_element()
        .children()
        .find(|n| n.tag_name().name() == "automatic-styles")
    {
        for child in node.children().filter(Node::is_element) {
            auto_styles.push_str(&styles_raw[child.range()]);
        }
    }
    if let Some(node) = content_root
        .children()
        .find(|n| n.tag_name().name() == "automatic-styles")
    {
        for child in node.children().filter(Node::is_element) {
            auto_styles.push_str(&content_raw[child.range()]);
        }
    }

    let master_section = styles_doc
        .root_element()
        .children()
        .find(|n| n.tag_name().name() == "master-styles")
        .map_or("<office:master-styles/>", |n| &styles_raw[n.range()]);

    let body_section = content_root
        .children()
        .find(|n| n.tag_name().name() == "body")
        .map_or("<office:body><office:presentation/></office:body>", |n| {
            &content_raw[n.range()]
        });

    let out = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document {NS}{extra_ns}{extra_attrs} office:mimetype="{mime}" office:version="1.3">{meta_section}{fonts_section}{styles_section}<office:automatic-styles>{auto_styles}</office:automatic-styles>{master_section}{body_section}</office:document>"#
    );

    crate::odp::parse_large(&out).context("the file would be too large to open again")?;
    Ok(out.into_bytes())
}
