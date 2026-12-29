// SPDX-License-Identifier: MPL-2.0
//! Use the print walk with the original glyph outlines. No document strings,
//! external fonts or external image references enter the SVG.
use anyhow::Result;
use base64::{Engine, engine::general_purpose::STANDARD};
use shara2e7_core::{
    Box2, Color, LineCap, LineJoin, Path, Slide, TextRun, Transform,
    usvg::tiny_skia_path::PathSegment,
};
use shara2e7_render::{Ink, Pen, Pixmap, Surface, draw_slide};
use std::{fmt::Write, io::Write as _, sync::Arc};

const LIMIT: usize = 32 * 1024 * 1024;
#[derive(Default)]
struct Svg {
    body: String,
    id: usize,
    full: bool,
}

pub(super) fn save(slide: &Slide, pixels: &Pixmap, file: &mut std::fs::File) -> Result<()> {
    let bytes = render_bytes(slide, pixels)?;
    file.write_all(&bytes)?;
    shara2e7_core::diagnostics::Event::ExportFormat {
        format: shara2e7_core::diagnostics::Format::Svg,
        slides: 1,
    }
    .record();
    Ok(())
}

pub fn export_bytes(slide: &Slide) -> Result<Vec<u8>> {
    let pixels = shara2e7_render::render(slide, 1920)?;
    let bytes = render_bytes(slide, &pixels)?;
    shara2e7_core::diagnostics::Event::ExportFormat {
        format: shara2e7_core::diagnostics::Format::Svg,
        slides: 1,
    }
    .record();
    Ok(bytes)
}

pub fn render_bytes(slide: &Slide, pixels: &Pixmap) -> Result<Vec<u8>> {
    let (w, h) = (pixels.width(), pixels.height());
    let mut svg = Svg::default();
    let partial = draw_slide(slide, &mut svg, &|| false)?;
    let header =
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink""#;
    let mut out = Vec::new();
    if partial || svg.full {
        let png = STANDARD.encode(pixels.encode_png()?);
        write!(
            out,
            r#"{header} width="{w}" height="{h}"><image width="{w}" height="{h}" xlink:href="data:image/png;base64,{png}"/></svg>"#
        )?;
    } else {
        write!(
            out,
            r#"{header} width="{w}" height="{h}" viewBox="0 0 {} {}"><rect width="100%" height="100%" fill="white"/>{}</svg>"#,
            slide.page.width, slide.page.height, svg.body
        )?;
    }
    Ok(out)
}

impl Svg {
    fn add(&mut self, args: std::fmt::Arguments<'_>) {
        if self.body.len() >= LIMIT {
            self.full = true;
        }
        if !self.full {
            self.body.write_fmt(args).unwrap();
        }
    }
    fn path(&mut self, path: &Path) {
        self.add(format_args!("<path d=\""));
        for part in path.segments() {
            if self.full {
                break;
            }
            match part {
                PathSegment::MoveTo(p) => self.add(format_args!("M{} {} ", p.x, p.y)),
                PathSegment::LineTo(p) => self.add(format_args!("L{} {} ", p.x, p.y)),
                PathSegment::QuadTo(a, p) => {
                    self.add(format_args!("Q{} {} {} {} ", a.x, a.y, p.x, p.y))
                }
                PathSegment::CubicTo(a, b, p) => self.add(format_args!(
                    "C{} {} {} {} {} {} ",
                    a.x, a.y, b.x, b.y, p.x, p.y
                )),
                PathSegment::Close => self.add(format_args!("Z")),
            }
        }
        self.add(format_args!("\" "));
    }
    fn paint(&mut self, ink: &Ink, attribute: &str) -> String {
        self.id += 1;
        let id = self.id;
        let (tag, coords, stops) = match ink {
            Ink::Solid([r, g, b, a]) => {
                return format!(
                    r#"{attribute}="rgb({r},{g},{b})" {attribute}-opacity="{}""#,
                    f32::from(*a) / 255.
                );
            }
            Ink::Linear {
                start: (x, y),
                end: (u, v),
                stops,
            } => (
                "linearGradient",
                format!(r#"x1="{x}" y1="{y}" x2="{u}" y2="{v}""#),
                stops,
            ),
            Ink::Radial {
                center: (x, y),
                radius,
                stops,
            } => (
                "radialGradient",
                format!(r#"cx="{x}" cy="{y}" r="{radius}""#),
                stops,
            ),
        };
        self.add(format_args!(
            r#"<defs><{tag} id="g{id}" gradientUnits="userSpaceOnUse" {coords}>"#
        ));
        for (offset, [r, g, b, a]) in stops {
            self.add(format_args!(
                r#"<stop offset="{offset}" stop-color="rgb({r},{g},{b})" stop-opacity="{}"/>"#,
                f32::from(*a) / 255.
            ));
        }
        self.add(format_args!("</{tag}></defs>"));
        format!(r#"{attribute}="url(#g{id})""#)
    }
}

impl Surface for Svg {
    fn outline_text(&self) -> bool {
        true
    }
    fn text(&mut self, _: &TextRun, _: Color) {
        self.full = true;
    }
    fn push_transform(&mut self, t: Transform) {
        self.add(format_args!(
            r#"<g transform="matrix({} {} {} {} {} {})">"#,
            t.sx, t.ky, t.kx, t.sy, t.tx, t.ty
        ));
    }
    fn push_clip(&mut self, path: &Path, even: bool) {
        self.id += 1;
        let id = self.id;
        self.add(format_args!(r#"<defs><clipPath id="c{id}">"#));
        self.path(path);
        let rule = if even { "evenodd" } else { "nonzero" };
        self.add(format_args!(
            r#"clip-rule="{rule}"/></clipPath></defs><g clip-path="url(#c{id})">"#
        ));
    }
    fn push_opacity(&mut self, a: f32) {
        self.add(format_args!(r#"<g opacity="{a}">"#));
    }
    fn pop(&mut self) {
        self.add(format_args!("</g>"));
    }
    fn fill(&mut self, path: &Path, ink: &Ink, even: bool) {
        let paint = self.paint(ink, "fill");
        let rule = if even { "evenodd" } else { "nonzero" };
        self.path(path);
        self.add(format_args!(r#"{paint} fill-rule="{rule}"/>"#));
    }
    fn stroke(&mut self, path: &Path, ink: &Ink, pen: &Pen) {
        let paint = self.paint(ink, "stroke");
        let cap = match pen.cap {
            LineCap::Round => "round",
            LineCap::Square => "square",
            LineCap::Butt => "butt",
        };
        let join = match pen.join {
            LineJoin::Round => "round",
            LineJoin::Bevel => "bevel",
            _ => "miter",
        };
        self.path(path);
        self.add(format_args!(r#"{paint} fill="none" stroke-width="{}" stroke-linecap="{cap}" stroke-linejoin="{join}" stroke-miterlimit="{}" "#,pen.width,pen.miter));
        if !pen.dash.is_empty() {
            self.add(format_args!(
                r#"stroke-dashoffset="{}" stroke-dasharray=""#,
                pen.dash_offset
            ));
            for value in &pen.dash {
                self.add(format_args!("{value} "));
            }
            self.add(format_args!("\""));
        }
        self.add(format_args!("/>"));
    }
    fn pixels(&mut self, rgba: &Arc<[u8]>, (w, h): (u32, u32), b: Box2) {
        if self.full || rgba.len() > LIMIT {
            self.full = true;
            return;
        }
        let Some(mut image) = Pixmap::new(w, h) else {
            self.full = true;
            return;
        };
        image.data_mut().copy_from_slice(rgba);
        let Ok(bytes) = image.encode_png() else {
            self.full = true;
            return;
        };
        let data = STANDARD.encode(bytes);
        self.add(format_args!(r#"<image x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" xlink:href="data:image/png;base64,{data}"/>"#,b.x,b.y,b.w,b.h));
    }
}
