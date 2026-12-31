// SPDX-License-Identifier: MPL-2.0
//! ODF has one master page per page design. Emit a composite for each layout,
//! retaining the parent name and object ownership for subsequent edits.
//!
//! A group, table or chart of a design is there twice: as objects of ODF that any
//! program shows, and after them the whole object, which only this app reads.
use super::*;
use crate::{Element, keep};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Export {
    pub(super) pages: Vec<String>,
    pub(super) styles: Option<String>,
}

/// A group or frame as ODF draws it, and the part of the package it has whole.
struct Carried {
    drawing: String,
    source: String,
}

/// Draw what is in a group or frame of a design. The styles of a master page are
/// in the same part as the page, so they do not go with those of the slides.
fn carry(
    writer: &mut Writer,
    parts: &Parts,
    layer: &str,
    layout: &str,
    object: &keep::design::DesignObject,
    count: usize,
) -> Result<Carried> {
    let bytes = keep::design::detach(parts, layer, object.id)?;
    let deck = crate::from_parts(keep::design::on_page(parts, layout, &bytes)?)?;
    let crate::DeckSource::Pptx(package) = &deck.inner.source else {
        anyhow::bail!("not a PowerPoint package");
    };
    let (mut text, mut room) = (
        crate::edit::MAX_DECK_TEXT_BYTES,
        crate::edit::MAX_DECK_TEXT_BYTES,
    );
    let mut media = crate::ppt::Media::new(crate::edit::MAX_DECK_MEDIA_BYTES);
    let opened = package
        .kept(&deck, 0, &mut media, &mut text, &mut room)?
        .context("unusual package")?;
    let mut drawing = format!(r#"<draw:g draw:name="{}">"#, escape(&object.name));
    for (i, mut element) in opened.slide.elements.into_iter().enumerate() {
        // Pictures get their names from it.
        element.id = (count * crate::edit::MAX_ELEMENTS_PER_SLIDE + i) as u64;
        writer.element(&mut drawing, &element);
    }
    drawing.push_str("</draw:g>");
    let source = format!("{SOURCES}{count}.zip");
    writer.media.insert(source.clone(), bytes.into());
    write!(
        writer.entries,
        r#"<manifest:file-entry manifest:full-path="{source}" manifest:media-type="application/zip"/>"#
    )?;
    Ok(Carried { drawing, source })
}

pub(super) fn export(deck: &DeckSession, writer: &mut Writer) -> Result<Export> {
    if !deck.designs_edited {
        return Ok(Export::default());
    }
    let parts = assemble(deck)?;
    let designs = keep::design::list(&parts)?;
    let mut masters = String::new();
    let mut layouts = String::new();
    let mut styles = String::new();
    let mut mapping = HashMap::new();
    let mut parent = None;
    // The styles for the slides wait while the masters get theirs.
    let mut own = Writer {
        prefix: format!("{}M", writer.prefix),
        ..Default::default()
    };
    let mut carried: HashMap<(String, u32), Option<Carried>> = HashMap::new();
    // Only the first layout of a master has the whole objects of the master.
    let mut first = true;
    for (index, d) in designs.iter().enumerate() {
        if d.master {
            parent = Some((index, d));
            first = true;
            continue;
        }
        let (group, base) = parent.context("missing master")?;
        let key = format!("M{index}");
        mapping.insert(&d.path, key.clone());
        let bg = if d.background.is_empty() {
            &base.background
        } else {
            &d.background
        };
        let fill = if bg.is_empty() {
            r#"draw:fill="none""#.to_owned()
        } else {
            format!(
                r##"presentation:background-size="border" draw:fill="solid" draw:fill-color="#{}""##,
                escape(bg)
            )
        };
        write!(
            styles,
            r#"<style:style style:name="B{key}" style:family="drawing-page"><style:drawing-page-properties {fill}/></style:style>"#
        )?;
        write!(
            masters,
            r#"<style:master-page style:name="{key}" style:display-name="{}" style:page-layout-name="Layout" draw:style-name="B{key}" shr:group="{group}" shr:parent="{}" shr:paper="{}" shr:back="{}">"#,
            escape(&d.name),
            escape(&base.name),
            escape(&base.background),
            escape(&d.background)
        )?;
        write!(
            layouts,
            r#"<style:presentation-page-layout style:name="L{key}">"#
        )?;
        for layer in [base, d] {
            let doc = keep::parse(&parts, &layer.path)?;
            for (i, obj) in layer.objects.iter().enumerate() {
                let [x, y, w, h] = obj.bounds.map(length);
                let rect = format!(r#"svg:x="{x}" svg:y="{y}" svg:width="{w}" svg:height="{h}""#);
                let k = escape(&obj.kind);
                let rgb = if obj.color.is_empty() {
                    "1C2026".to_owned()
                } else {
                    escape(&obj.color)
                };
                let name = escape(&obj.name);
                let side = if layer.master { "master" } else { "layout" };
                let meta = format!(
                    r#"draw:name="{name}" shr:owner="{side}" shr:kind="{k}" shr:rgb="{}" shr:points="{}" shr:rtl="{}""#,
                    escape(&obj.color),
                    obj.points,
                    obj.rtl
                );
                let style = format!("S{key}{side}{i}");
                let node = doc
                    .descendants()
                    .find(|n| n.tag() == "cNvPr" && n.a("id") == obj.id.to_string())
                    .and_then(|n| n.parent()?.parent());
                if let Some(node) = node
                    && keep::design::carried(node)
                {
                    let count = carried.len();
                    let known = carried
                        .entry((layer.path.clone(), obj.id))
                        .or_insert_with(|| {
                            carry(&mut own, &parts, &layer.path, &d.path, obj, count)
                                .inspect_err(|_| {
                                    // Not the error: it can have the name of a part.
                                    tracing::warn!("design object without OpenDocument form");
                                })
                                .ok()
                        });
                    if let Some(object) = known {
                        let whole = if layer.master && !first {
                            String::new()
                        } else {
                            format!(
                                r#" shr:owner="{side}" xlink:href="{}" xlink:type="simple""#,
                                object.source
                            )
                        };
                        write!(masters, "{}<shr:design-source{whole}/>", object.drawing)?;
                    }
                    continue;
                }
                match k.as_str() {
                    "rect" | "ellipse" | "roundRect" | "triangle" => {
                        let tag = if k == "ellipse" { "ellipse" } else { "rect" };
                        write!(
                            styles,
                            r##"<style:style style:name="{style}" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#{}" draw:stroke="none"/></style:style>"##,
                            rgb
                        )?;
                        write!(
                            masters,
                            r#"<draw:{tag} {rect} {meta} draw:style-name="{style}"/>"#
                        )?;
                    }
                    "logo" => {
                        let n = doc
                            .descendants()
                            .find(|n| n.tag() == "cNvPr" && n.a("id") == obj.id.to_string())
                            .context("missing picture")?;
                        let rid = n
                            .parent()
                            .and_then(|p| p.parent())
                            .context("missing picture")?
                            .find("blip")
                            .a("embed");
                        let Some(bytes) = keep::design::image(&parts, &layer.path, rid)? else {
                            continue;
                        };
                        let Some(format) = crate::edit::ImageFormat::of(bytes) else {
                            continue;
                        };
                        let dest = format!(
                            "Pictures/{}Design{}.{}",
                            writer.prefix,
                            writer.media.len(),
                            format.extension()
                        );

                        writer.media.insert(dest.clone(), bytes.clone());
                        write!(
                            writer.entries,
                            r#"<manifest:file-entry manifest:full-path="{dest}" manifest:media-type="{}"/>"#,
                            format.media_type()
                        )?;
                        write!(
                            masters,
                            r#"<draw:frame {rect} {meta}><draw:image xlink:href="{dest}" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/></draw:frame>"#
                        )?;
                    }
                    _ => {
                        let class = match k.as_str() {
                            "title" | "ctrTitle" => "title",
                            "subTitle" => "subtitle",
                            "pic" => "graphic",
                            "dt" => "date-time",
                            "ftr" => "footer",
                            "sldNum" => "page-number",
                            _ => "outline",
                        };
                        write!(
                            layouts,
                            r#"<presentation:placeholder presentation:object="{class}" {rect}/>"#
                        )?;
                        write!(
                            styles,
                            r##"<style:style style:name="{style}" style:family="presentation"><style:paragraph-properties style:writing-mode="{}" fo:text-align="{}"/><style:text-properties fo:font-size="{}pt" fo:color="#{}"/></style:style>"##,
                            direction(obj.rtl),
                            if obj.rtl { "end" } else { "start" },
                            obj.points,
                            rgb
                        )?;
                        // A slide fills in its footer, date and number here, so these are
                        // no empty places to click in.
                        let (empty, inside) = match class {
                            "date-time" => ("", "<presentation:date-time/>"),
                            "footer" => ("", "<presentation:footer/>"),
                            "page-number" => {
                                ("", "<text:page-number>&lt;number&gt;</text:page-number>")
                            }
                            _ => (r#" presentation:placeholder="true""#, ""),
                        };
                        let text = if inside.is_empty() {
                            "<draw:text-box/>".to_owned()
                        } else {
                            format!("<draw:text-box><text:p>{inside}</text:p></draw:text-box>")
                        };
                        write!(
                            masters,
                            r#"<draw:frame {rect} {meta} presentation:class="{class}"{empty} presentation:style-name="{style}">{text}</draw:frame>"#
                        )?;
                    }
                }
            }
        }
        first = false;
        masters.push_str("</style:master-page>");
        layouts.push_str("</style:presentation-page-layout>");
    }
    let pages = keep::design::slides(&parts)?
        .iter()
        .map(|path| {
            let layout = keep::lead(&parts, path, "slideLayout").context("missing layout")?;
            mapping.get(&layout).cloned().context("unknown layout")
        })
        .collect::<Result<Vec<_>>>()?;
    styles.push_str(&own.styles);
    writer.media.extend(own.media);
    writer.entries.push_str(&own.entries);
    writer.resources.push_str(&own.resources);
    writer.line_resources.extend(own.line_resources);
    tracing::debug!(
        designs = designs.len(),
        carried = carried.len(),
        "OpenDocument designs"
    );
    let xml = layout(deck)
        .replace(
            "<office:styles/>",
            &format!("<office:styles>{layouts}</office:styles>"),
        )
        .replace(
            "</office:automatic-styles>",
            &format!("{styles}</office:automatic-styles>"),
        )
        .replace(
            r#"<style:master-page style:name="Default" style:page-layout-name="Layout"/>"#,
            &masters,
        )
        .replace(
            "<office:document-styles ",
            r#"<office:document-styles xmlns:shr="urn:shara2e7:design:1" "#,
        );
    Document::parse(&xml)?;
    Ok(Export {
        pages,
        styles: Some(xml),
    })
}
