// SPDX-License-Identifier: MPL-2.0
//! ODF has one master page per page design. Emit a composite for each layout,
//! retaining the parent name and object ownership for subsequent edits.
//!
//! A group, table or chart of a design is there twice: as objects of ODF that any
//! program shows, and after them the whole object, which only this app reads. One that
//! can't be there whole is still drawn, and the save says so before.
use super::*;
use crate::{Element, keep};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Export {
    pub(super) pages: Vec<String>,
    pub(super) styles: Option<String>,
    /// How many objects are not whole.
    lost: usize,
}

/// How many objects of the designs an OpenDocument file can't keep whole. It still shows
/// one that leads to something that has no place in it, such as the sheet of another file,
/// but leaves out lines that join two shapes.
pub fn odp_design_losses(deck: &DeckSession) -> usize {
    export(deck, &mut Writer::default()).map_or(0, |designs| designs.lost)
}

/// A group or frame as ODF draws it, and the part of the package it has whole.
struct Carried {
    drawing: String,
    source: Option<String>,
}

/// An object that is only drawn. The attribute keeps the designs of the file from being
/// read without it.
fn only_drawn(name: &str, inside: &str) -> String {
    format!(
        r#"<draw:g draw:name="{}" shr:drawn="only">{inside}</draw:g>"#,
        escape(name)
    )
}

/// The place of an object that can't be drawn.
fn outline(own: &mut Writer, rect: &str) -> String {
    let look = r##"<style:graphic-properties draw:fill="none" draw:stroke="solid" svg:stroke-color="#808080" svg:stroke-width="0.03cm"/>"##;
    let style = own.style("graphic", look.to_owned());
    format!(r#"<draw:rect draw:style-name="{style}" {rect}/>"#)
}

/// A group or frame of a design, whole if that can be, and else at least as a drawing.
fn carry(
    own: &mut Writer,
    parts: &Parts,
    (layer, layout): (&str, &str),
    object: &keep::design::DesignObject,
    rect: &str,
    count: usize,
) -> Carried {
    let packed = keep::design::detach(parts, layer, object.id, false);
    let whole = packed.is_ok();
    let drawn = packed
        .or_else(|_| keep::design::detach(parts, layer, object.id, true))
        .and_then(|bytes| Ok((draw(own, parts, layout, &bytes, count)?, bytes)));
    let (mut inside, source) = match drawn {
        Ok((inside, bytes)) if whole => {
            let kind = ("zip", "application/zip");
            let name = format!("design{count}");
            let source = own.store.add(SOURCE_FOLDER, &name, kind, &bytes.into());
            (inside, Some(source))
        }
        Ok((inside, _)) => (inside, None),
        Err(_) => (String::new(), None),
    };
    if inside.is_empty() {
        inside = outline(own, rect);
    }
    let drawing = if source.is_some() {
        format!(
            r#"<draw:g draw:name="{}">{inside}</draw:g>"#,
            escape(&object.name)
        )
    } else {
        only_drawn(&object.name, &inside)
    };
    Carried { drawing, source }
}

/// Draw what is in a group or frame of a design. The styles of a master page are
/// in the same part as the page, so they do not go with those of the slides.
fn draw(
    writer: &mut Writer,
    parts: &Parts,
    layout: &str,
    bytes: &[u8],
    count: usize,
) -> Result<String> {
    let deck = crate::from_parts(keep::design::on_page(parts, layout, bytes)?)?;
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
    let mut drawing = String::new();
    for (i, mut element) in opened.slide.elements.into_iter().enumerate() {
        // Pictures get their names from it.
        element.id = (count * crate::edit::MAX_ELEMENTS_PER_SLIDE + i) as u64;
        writer.element(&mut drawing, &element);
    }
    Ok(drawing)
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
    // The styles for the slides wait while the masters get theirs. The parts are the same.
    let mut own = Writer {
        prefix: format!("{}M", writer.prefix),
        store: std::mem::take(&mut writer.store),
        ..Default::default()
    };
    let mut carried: HashMap<(String, u32), Carried> = HashMap::new();
    let mut lost: HashSet<(String, u32)> = HashSet::new();
    let mut unlisted: HashMap<&str, usize> = HashMap::new();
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
            unlisted.insert(&layer.path, keep::design::unlisted(doc.root_element()));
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
                let node = keep::design::object(doc.root_element(), obj.id);
                let place = (layer.path.clone(), obj.id);
                if node.is_some_and(keep::design::carried) {
                    let count = carried.len();
                    let object = carried.entry(place.clone()).or_insert_with(|| {
                        let paths = (layer.path.as_str(), d.path.as_str());
                        carry(&mut own, &parts, paths, obj, &rect, count)
                    });
                    masters.push_str(&object.drawing);
                    let Some(source) = &object.source else {
                        lost.insert(place);
                        continue;
                    };
                    let whole = if layer.master && !first {
                        String::new()
                    } else {
                        format!(r#" shr:owner="{side}" xlink:href="{source}" xlink:type="simple""#)
                    };
                    write!(masters, "<shr:design-source{whole}/>")?;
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
                        let rid = node.context("missing picture")?.find("blip").a("embed");
                        let image = keep::design::image(&parts, &layer.path, rid)?;
                        let Some((format, bytes)) = image
                            .and_then(|bytes| Some((crate::edit::ImageFormat::of(bytes)?, bytes)))
                        else {
                            // A picture on the web, or of a kind that no part can be.
                            let place_only = outline(&mut own, &rect);
                            masters.push_str(&only_drawn(&obj.name, &place_only));
                            lost.insert(place);
                            continue;
                        };
                        let name = format!("{}Design{}", writer.prefix, own.store.parts.len());
                        let kind = (format.extension(), format.media_type());
                        let dest = own.store.add("Pictures", &name, kind, bytes);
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
    writer.store = own.store;
    writer.resources.push_str(&own.resources);
    writer.line_resources.extend(own.line_resources);
    let lost = lost.len() + unlisted.values().sum::<usize>();
    if !carried.is_empty() || lost > 0 {
        let whole = carried.values().filter(|c| c.source.is_some()).count();
        crate::diagnostics::Event::DesignObjects { whole, lost }.record();
    }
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
        lost,
    })
}
