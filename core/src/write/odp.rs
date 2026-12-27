// SPDX-License-Identifier: MPL-2.0
//! ODF presentation package and automatic styles.
use super::*;
mod designs;
use crate::edit::{Mark, Merged, ShapeKind};
use crate::odp::Object;
use roxmltree::{Document, Node};

const MIME: &str = "application/vnd.oasis.opendocument.presentation";
const NS: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;
fn length(px: f32) -> String {
    format!("{:.5}cm", px * 2.54 / 96.)
}
fn rgb([r, g, b, _]: [u8; 4]) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}
fn direction(rtl: bool) -> &'static str {
    if rtl { "rl-tb" } else { "lr-tb" }
}

#[derive(Default)]
struct Writer {
    destinations: std::collections::HashMap<u64, String>,
    pages: Vec<String>,
    index: usize,
    styles: String,
    resources: String,
    // All slides in a session keep their image Arcs alive throughout export.
    background_images: std::collections::HashMap<(*const u8, crate::edit::PictureMode), String>,
    prefix: String,
    names: std::collections::HashMap<String, String>,
    media: Parts,
    entries: String,
    lists: usize,
    line_resources: std::collections::BTreeMap<String, String>,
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
            Some(Background::Linear { angle, stops }) => {
                let angle = (900 + 3600 - angle / 6000) % 3600;
                write!(
                    self.resources,
                    r#"<draw:gradient {NS} draw:name="{name}" draw:style="linear" draw:start-color="{}" draw:end-color="{}" draw:angle="{angle}"/>"#,
                    rgb(stops[0].1),
                    rgb(stops[stops.len() - 1].1)
                )?;
                format!(r#"draw:fill="gradient" draw:fill-gradient-name="{name}""#)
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
                let key = (bytes.as_ptr(), *mode);
                let name = if let Some(existing) = self.background_images.get(&key) {
                    existing.clone()
                } else {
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
                    let path = format!("Pictures/{name}.{}", format.extension());
                    self.media.insert(path.clone(), bytes);
                    write!(
                        self.entries,
                        r#"<manifest:file-entry manifest:full-path="{path}" manifest:media-type="{}"/>"#,
                        format.media_type()
                    )?;
                    write!(
                        self.resources,
                        r#"<draw:fill-image {NS} draw:name="{name}" xlink:href="{path}" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/>"#
                    )?;
                    self.background_images.insert(key, name.clone());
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
        let mut store = |extension: &str, mime: &str, bytes: &std::sync::Arc<[u8]>| {
            let path = format!("Media/{}{}.{}", self.prefix, el.id, extension);
            self.media.insert(path.clone(), bytes.clone());
            let _ = write!(
                self.entries,
                r#"<manifest:file-entry manifest:full-path="{path}" manifest:media-type="{mime}"/>"#
            );
            path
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
                let fill = fill.map_or_else(
                    || r#"draw:fill="none""#.into(),
                    |c| {
                        format!(
                            r#"draw:fill="solid" draw:fill-color="{}" draw:opacity="{}%""#,
                            rgb(c),
                            u32::from(c[3]) * 100 / 255
                        )
                    },
                );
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
                let style=self.style("graphic",format!(r#"<style:graphic-properties {stroke} draw:image-opacity="{}%" draw:luminance="{}%" draw:contrast="{}%"/>"#,100-effects.transparency,effects.brightness,effects.contrast));
                let name = format!("Pictures/{}{}.{}", self.prefix, el.id, format.extension());
                self.media.insert(name.clone(), bytes.clone());
                write!(self.entries,r#"<manifest:file-entry manifest:full-path="{name}" manifest:media-type="{}"/>"#,format.media_type()).unwrap();
                let plugin = self.plugin(el);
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
                use crate::chart::Kind;
                let class = match c.kind {
                    Kind::Bar | Kind::Column => "bar",
                    Kind::Line => "line",
                    Kind::Pie => "circle",
                    Kind::Doughnut => "ring",
                    Kind::Scatter => "scatter",
                    Kind::Area => "area",
                };
                write!(out,r#"<draw:frame {pos}><draw:object><office:document xmlns:chart="urn:oasis:names:tc:opendocument:xmlns:chart:1.0" office:mimetype="application/vnd.oasis.opendocument.chart" office:version="1.3"><office:automatic-styles><style:style style:name="chartTitle" style:family="paragraph"><style:paragraph-properties style:writing-mode="{}"/></style:style><style:style style:name="plot" style:family="chart"><style:chart-properties chart:vertical="{}" chart:stacked="{}" chart:percentage="{}"/></style:style></office:automatic-styles><office:body><office:chart><chart:chart chart:class="chart:{class}" svg:width="{}" svg:height="{}"><chart:title><text:p text:style-name="chartTitle">{}</text:p></chart:title>"#,direction(c.rtl),c.kind==Kind::Bar,c.stacked,c.percent,length(b.w),length(b.h),escape(&c.title)).unwrap();
                if c.legend {
                    out.push_str(r#"<chart:legend chart:legend-position="bottom"/>"#)
                }
                let end = c.categories.len() + 1;
                write!(out,r#"<chart:plot-area chart:style-name="plot"><chart:axis chart:dimension="x" chart:name="x"><chart:categories table:cell-range-address="local-table.A2:.A{end}"/></chart:axis><chart:axis chart:dimension="y" chart:name="y"/>"#).unwrap();
                for i in 0..c.series.len() {
                    let col = (b'B' + i as u8) as char;
                    write!(out,r#"<chart:series chart:class="chart:{class}" chart:values-cell-range-address="local-table.{col}2:.{col}{end}" chart:label-cell-address="local-table.{col}1"/>"#).unwrap();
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
    let (mut parts, baseline) = match original {
        Some((bytes, old)) => (crate::unpack(bytes, None, &crate::USUAL)?, old),
        None => (Parts::new(), &[][..]),
    };
    let mut writer = Writer::default();
    let source = source_part(&parts, "content.xml")?;
    let doc = (!source.is_empty())
        .then(|| Document::parse(source))
        .transpose()?;
    let mut namespaces = deck.theme.as_ref().map_or_else(String::new, |t| t.odp());
    let mut automatic = String::new();
    let mut pages = vec![];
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
                "body" => pages.extend(
                    node.children()
                        .filter(|n| n.tag_name().name() == "presentation")
                        .flat_map(|n| n.children())
                        .filter(|n| n.tag_name().name() == "page"),
                ),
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
    let designs = designs::export(deck, &mut writer)?;
    let mut body = String::new();
    for (index, slide) in deck.slides().iter().enumerate() {
        let name = baseline
            .iter()
            .position(|old| !deck.designs_edited && old.id == slide.id)
            .and_then(|i| pages.get(i))
            .and_then(|p| attr(*p, "name"))
            .map_or_else(|| format!("Slide {}", index + 1), str::to_owned);
        writer.destinations.insert(slide.id, name.clone());
        writer.pages.push(name);
    }
    for (index, slide) in deck.slides().iter().enumerate() {
        let old = baseline
            .iter()
            .position(|s| !deck.designs_edited && s.id == slide.id)
            .and_then(|i| pages.get(i).map(|n| (&baseline[i], *n)));
        let keep = old.filter(|(before, _)| slide.elements.starts_with(&before.elements));
        if let Some((before, page)) = keep
            && before == slide
        {
            body.push_str(&source[page.range()]);
            continue;
        }
        let rtl = slide.reads_rtl();
        let master_changed = old.is_some_and(|(before, _)| {
            let is_master = |e: &&SlideElement| e.odp_node == Some(Object::Master);
            before
                .elements
                .iter()
                .filter(is_master)
                .ne(slide.elements.iter().filter(is_master))
        });
        let style = if let Some((before, page)) = old
            && before.layout_rtl == slide.layout_rtl
            && !master_changed
            && before.motion.transition == slide.motion.transition
            && before.background == slide.background
            && before.background_fill == slide.background_fill
            && before.hide_master_graphics == slide.hide_master_graphics
        {
            escape(attr(page, "style-name").unwrap_or(""))
        } else {
            let hide = if master_changed || slide.hide_master_graphics {
                r#" presentation:background-objects-visible="false""#
            } else {
                ""
            };
            let fill = writer.background(slide)?;
            let t = slide.motion.transition;
            let name = t.odp_name();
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
                    r#" presentation:transition-style="{name}" presentation:transition-speed="{speed}""#
                )
            };
            writer.style(
                "drawing-page",
                format!(
                    r#"<style:drawing-page-properties{hide}{motion} {fill} style:writing-mode="{}"/>"#,
                    direction(rtl)
                ),
            )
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
        write!(body,r#"<draw:page draw:name="{name}" draw:master-page-name="{}"{layout_ref} draw:style-name="{style}" presentation:visibility="{visible}">"#,escape(master)).unwrap();
        writer.index = index;
        let mut skip = 0;
        let mut kept_notes = None;
        if let Some((before, page)) = keep {
            skip = before.elements.len();
            for child in page.children().filter(Node::is_element) {
                if child.tag_name().name() == "annotation" {
                    if before.comments == slide.comments {
                        body.push_str(&source[child.range()]);
                    }
                } else if child.tag_name().name() == "notes" {
                    if before.notes == slide.notes {
                        kept_notes = Some(&source[child.range()]);
                    }
                } else {
                    body.push_str(&source[child.range()]);
                }
            }
        }
        // Unchanged objects retain their native XML and package references,
        // even when another object was edited, removed or reordered.
        let mut originals = std::collections::HashMap::new();
        if keep.is_none()
            && let Some((before, page)) = old
        {
            // On subsequent saves the current baseline paint order includes
            // insertions and deletions. Fall back to import indices for pages
            // containing non-drawing children such as animation sequences.
            let objects = before
                .elements
                .iter()
                .filter(|e| e.odp_node != Some(Object::Master));
            let children = page
                .children()
                .filter(Node::is_element)
                .enumerate()
                .filter(|(_, c)| !matches!(c.tag_name().name(), "notes" | "annotation"));
            let by_index: std::collections::HashMap<_, _> =
                if objects.clone().count() == children.clone().count() {
                    children.map(|(i, _)| i).zip(objects).collect()
                } else {
                    objects
                        .filter_map(|el| match el.odp_node {
                            Some(Object::Page(i)) => Some((i, el)),
                            _ => None,
                        })
                        .collect()
                };
            for (i, child) in page.children().filter(Node::is_element).enumerate() {
                if child.tag_name().name() == "annotation" {
                    if before.comments == slide.comments {
                        body.push_str(&source[child.range()]);
                    }
                } else if child.tag_name().name() == "notes" {
                    if before.notes == slide.notes {
                        kept_notes = Some(&source[child.range()]);
                    }
                } else if let Some(el) = by_index.get(&i) {
                    originals.insert(el.id, (*el, &source[child.range()]));
                } else {
                    body.push_str(&source[child.range()]);
                }
            }
        }
        for el in &slide.elements[skip..] {
            if slide.hide_master_graphics && el.odp_node == Some(Object::Master) {
                continue;
            }
            if let Some((before, xml)) = originals.get(&el.id)
                && *before == el
            {
                body.push_str(xml);
            } else if master_changed || old.is_none() || el.odp_node != Some(Object::Master) {
                let href = writer.href(el.hyperlink.as_ref());
                if let Some(href) = &href {
                    write!(body, r#"<draw:a xlink:type="simple" xlink:href="{href}">"#).unwrap();
                }
                writer.element(&mut body, el);
                if href.is_some() {
                    body.push_str("</draw:a>");
                }
            }
        }
        if old.is_none_or(|(before, _)| before.comments != slide.comments) {
            for thread in deck.comments(index) {
                for (i, m) in thread.messages().enumerate() {
                    let reply = if i == 0 {
                        ""
                    } else {
                        r#" shr:reply-to="previous""#
                    };
                    write!(body,r#"<office:annotation xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:shr="urn:shara2e7:comments:1.0" svg:x="{}" svg:y="{}" shr:resolved="{}"{reply}><dc:creator>{}</dc:creator>"#,length(thread.x),length(thread.y),thread.resolved,escape(&m.author)).unwrap();
                    if !m.created.is_empty() {
                        write!(body, "<dc:date>{}</dc:date>", escape(&m.created)).unwrap();
                    }
                    for line in m.text.split('\n') {
                        write!(body, "<text:p>{}</text:p>", escape(line)).unwrap();
                    }
                    body.push_str("</office:annotation>");
                }
            }
        }
        if let Some(xml) = kept_notes {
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
        r#"<office:document-content {NS}{namespaces} office:version="1.3">{fonts}<office:automatic-styles>{automatic}{}</office:automatic-styles><office:body><office:presentation>{body}</office:presentation></office:body></office:document-content>"#,
        writer.styles
    );
    let manifest = source_part(&parts, "META-INF/manifest.xml")?;
    let mut extra = String::new();
    let mut manifest_ns = String::new();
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
            if !matches!(
                attr(node, "full-path"),
                Some("/" | "content.xml" | "styles.xml" | "meta.xml")
            ) {
                extra.push_str(&manifest[node.range()]);
            }
        }
    }
    let manifest = format!(
        r#"<manifest:manifest{manifest_ns} xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3"><manifest:file-entry manifest:full-path="/" manifest:version="1.3" manifest:media-type="{MIME}"/><manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/><manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/><manifest:file-entry manifest:full-path="meta.xml" manifest:media-type="text/xml"/>{extra}{}</manifest:manifest>"#,
        writer.entries
    );
    Document::parse(&manifest)?;
    parts.remove("mimetype");
    parts.extend(writer.media);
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
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default());
    zip.start_file("mimetype", options)?;
    zip.write_all(MIME.as_bytes())?;
    let mut names = parts.keys().collect::<Vec<_>>();
    names.sort_unstable();
    for name in names {
        zip.start_file(name.as_str(), options)?;
        zip.write_all(&parts[name])?;
    }
    let bytes = zip.finish()?.into_inner();
    let opened = crate::open(&bytes)?;
    ensure!(
        opened.len() == deck.slide_count()
            && (0..opened.len()).all(|i| opened.slide(i).is_some_and(|slide| !slide.truncated)),
        "incomplete ODP"
    );
    Ok(bytes)
}
