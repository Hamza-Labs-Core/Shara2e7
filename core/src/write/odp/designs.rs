// SPDX-License-Identifier: MPL-2.0
//! ODF has one master page per page design. Emit a composite for each layout,
//! retaining the parent name and object ownership for subsequent edits.
use super::*;
use crate::{Element, keep};

#[derive(Default)]
pub(super) struct Export {
    pub(super) pages: Vec<String>,
    pub(super) styles: Option<String>,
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
    let mut mapping = std::collections::HashMap::new();
    let mut parent = None;
    for (index, d) in designs.iter().enumerate() {
        if d.master {
            parent = Some((index, d));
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
        let mut page_style = String::new();
        if !bg.is_empty() {
            write!(
                styles,
                r##"<style:style style:name="B{key}" style:family="drawing-page"><style:drawing-page-properties draw:fill="solid" draw:fill-color="#{}"/></style:style>"##,
                escape(bg)
            )?;
            page_style = format!(r#" draw:style-name="B{key}""#);
        }
        write!(
            masters,
            r#"<style:master-page style:name="{key}" style:display-name="{}" style:page-layout-name="Layout"{page_style} shr:group="{group}" shr:parent="{}" shr:paper="{}" shr:back="{}">"#,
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
                        write!(
                            masters,
                            r#"<draw:frame {rect} {meta} presentation:class="{class}" presentation:placeholder="true" presentation:style-name="{style}"><draw:text-box/></draw:frame>"#
                        )?;
                    }
                }
            }
        }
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
