// SPDX-License-Identifier: MPL-2.0
//! ODF has one master page per page design. Emit a composite for each layout,
//! retaining the parent name and object ownership for subsequent edits.
//!
//! A group, table or chart of a design is there twice: as objects of ODF that any
//! program shows, and after them the whole object, which only this app reads. One that
//! can't be there whole is still drawn, and the save says so before. Their colours are those
//! of the theme of the master, so the file has that as well.
use super::*;
use crate::{Element, keep};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(super) struct Export {
    pub(super) pages: Vec<String>,
    pub(super) styles: Option<String>,
}

/// Whether a save writes the designs of the presentation. The file that it was opened from
/// already has them, until they are edited or a slide gets another one of them.
pub(super) fn wanted(deck: &DeckSession, original: Option<(&Parts, &[EditableSlide])>) -> bool {
    if deck.designs_edited {
        return true;
    }
    let design = |slide: &EditableSlide| {
        let layout = slide.layout.get()?;
        Some((layout.deck.key(), layout.path.clone()))
    };
    let Some((parts, baseline)) = original else {
        return deck.slides().iter().any(|slide| design(slide).is_some());
    };
    // Without designs of this app, the slides are all there is to such a file.
    if !keep::design::saved(parts) {
        return false;
    }
    let before: HashMap<_, _> = baseline.iter().map(|s| (s.id, design(s))).collect();
    deck.slides().iter().any(|slide| {
        let now = design(slide);
        now.is_some() && before.get(&slide.id) != Some(&now)
    })
}

/// How many objects of the designs a new OpenDocument file can't keep whole. It still shows
/// one that leads to something that has no place in it, such as the sheet of another file,
/// but leaves out lines that join two shapes.
pub fn odp_design_losses(deck: &DeckSession) -> usize {
    if !wanted(deck, None) {
        return 0;
    }
    // A save of designs that can't be read is an error.
    count_losses(deck).unwrap_or(1)
}

/// The same as [`export`] finds, without drawing anything.
fn count_losses(deck: &DeckSession) -> Result<usize> {
    let parts = assemble(deck)?;
    let mut lost = 0;
    for layer in keep::design::list(&parts)? {
        let doc = keep::parse(&parts, &layer.path)?;
        lost += keep::design::unlisted(doc.root_element());
        lost += usize::from(layer.master && keep::design::theme(&parts, &layer.path).is_err());
        let mut seen = HashSet::new();
        for object in layer.objects.iter().filter(|object| seen.insert(object.id)) {
            let Some(n) = keep::design::object(doc.root_element(), object.id) else {
                continue;
            };
            let whole = if keep::design::carried(n) {
                keep::design::detach(&parts, &layer.path, object.id, false).is_ok()
            } else {
                object.kind != "logo" || logo(&parts, &layer.path, n)?.is_some()
            };
            lost += usize::from(!whole);
        }
    }
    Ok(lost)
}

/// The kind and the bytes of a picture.
type Logo<'a> = (crate::edit::ImageFormat, &'a std::sync::Arc<[u8]>);

/// The picture of a logo. None for one on the web, or of a kind that no part can be.
fn logo<'a>(parts: &'a Parts, path: &str, n: crate::N) -> Result<Option<Logo<'a>>> {
    let image = keep::design::image(parts, path, n.find("blip").a("embed"))?;
    Ok(image.and_then(|bytes| Some((crate::edit::ImageFormat::of(bytes)?, bytes))))
}

/// A group or frame of a design as a package, and the part of the file that has it whole.
struct Carried {
    package: Option<std::sync::Arc<[u8]>>,
    source: Option<String>,
    /// What the other layouts of a master call an object that the first one has whole.
    key: usize,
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

/// The object `id` of the design at `layer`, whole if that can be, and else at least to draw.
fn carry(own: &mut Writer, parts: &Parts, (layer, id): (&str, u32), key: usize) -> Carried {
    let whole = keep::design::detach(parts, layer, id, false).ok();
    let is_whole = whole.is_some();
    let package: Option<std::sync::Arc<[u8]>> = whole
        .or_else(|| keep::design::detach(parts, layer, id, true).ok())
        .map(std::sync::Arc::from);
    let source = package.as_ref().filter(|_| is_whole).map(|bytes| {
        let kind = ("zip", "application/zip");
        let name = format!("design{key}");
        own.store.add(SOURCE_FOLDER, &name, kind, bytes)
    });
    Carried {
        package,
        source,
        key,
    }
}

/// The object as ODF draws it with the colours of `layout`. `sheet` has the parts of the
/// presentation with one slide, to draw it on.
fn drawing(
    own: &mut Writer,
    (sheet, layout): (&Parts, &str),
    carried: &Carried,
    (name, rect): (&str, &str),
    count: usize,
) -> String {
    let package = carried.package.as_ref();
    let inside = package.and_then(|bytes| draw(own, sheet, layout, bytes, count).ok());
    let inside = inside
        .filter(|inside| !inside.is_empty())
        .unwrap_or_else(|| outline(own, rect));
    if carried.source.is_some() {
        format!(r#"<draw:g draw:name="{}">{inside}</draw:g>"#, escape(name))
    } else {
        only_drawn(name, &inside)
    }
}

/// The theme of a master and the use it makes of the colours. None if it can't come along
/// whole: the objects would then have other colours.
fn dress(own: &mut Writer, parts: &Parts, master: &str, count: usize) -> Result<Option<String>> {
    let map = keep::design::color_map(parts, master)?;
    let source = match keep::design::theme(parts, master) {
        Ok(Some(bytes)) => {
            let kind = ("zip", "application/zip");
            let name = format!("theme{count}");
            let path = own.store.add(SOURCE_FOLDER, &name, kind, &bytes.into());
            format!(r#" xlink:href="{path}" xlink:type="simple""#)
        }
        Ok(None) => r#" shr:theme="none""#.to_owned(),
        Err(_) => return Ok(None),
    };
    Ok(Some(format!(
        r#"<shr:design-theme shr:map="{map}"{source}/>"#
    )))
}

/// Draw what is in a group or frame of a design. The styles of a master page are
/// in the same part as the page, so they do not go with those of the slides.
fn draw(
    writer: &mut Writer,
    sheet: &Parts,
    layout: &str,
    bytes: &[u8],
    count: usize,
) -> Result<String> {
    let deck = crate::from_parts(keep::design::on_page(sheet, layout, bytes)?)?;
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

/// The designs of a presentation as master pages, for a save that [`wanted`] them.
pub(super) fn export(deck: &DeckSession, writer: &mut Writer) -> Result<Export> {
    let parts = assemble(deck)?;
    let sheet = keep::design::single(&parts)?;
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
    // An object of a master looks different on a layout with another use of the colours.
    let mut drawings: HashMap<(String, u32, String), String> = HashMap::new();
    let mut lost: HashSet<(String, u32)> = HashSet::new();
    let mut unlisted: HashMap<&str, usize> = HashMap::new();
    let mut lost_themes = 0;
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
        let blend = crate::edit::Background::of_design(bg);
        let fill = if bg.is_empty() {
            r#"draw:fill="none""#.to_owned()
        } else if let Some(blend) = &blend {
            let look = own.blend(&format!("{}paper{index}", own.prefix), blend);
            let look = look.context("missing gradient")?;
            format!(r#"presentation:background-size="border" {look}"#)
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
        // The first one also says that the theme is there, to miss it when it is not.
        // Each one says which colours it uses, for the same reason.
        let themed = if first { r#" shr:themed="1""# } else { "" };
        let other = keep::design::layout_color_map(&parts, &d.path)?;
        let map = other.as_deref().unwrap_or("master");
        let colors = format!(r#"{themed} shr:map="{map}""#);
        let map = match other {
            Some(map) => map,
            None => keep::design::color_map(&parts, &base.path)?,
        };
        write!(
            masters,
            r#"<style:master-page style:name="{key}" style:display-name="{}" style:page-layout-name="Layout" draw:style-name="B{key}" shr:group="{group}" shr:parent="{}" shr:paper="{}" shr:back="{}"{colors}>"#,
            escape(&d.name),
            escape(&base.name),
            escape(&base.background),
            escape(&d.background)
        )?;
        if first {
            let theme = dress(&mut own, &parts, &base.path, group)?;
            lost_themes += usize::from(theme.is_none());
            // Like an object that is only drawn, this keeps the designs from being read.
            let none = r#"<shr:design-theme shr:drawn="only"/>"#;
            masters.push_str(theme.as_deref().unwrap_or(none));
        }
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
                        carry(&mut own, &parts, (layer.path.as_str(), obj.id), count)
                    });
                    let count = drawings.len();
                    let drawn = drawings
                        .entry((layer.path.clone(), obj.id, map.clone()))
                        .or_insert_with(|| {
                            let look = (obj.name.as_str(), rect.as_str());
                            drawing(&mut own, (&sheet, d.path.as_str()), object, look, count)
                        });
                    masters.push_str(drawn);
                    let Some(source) = &object.source else {
                        lost.insert(place);
                        continue;
                    };
                    let key = object.key;
                    let whole = if layer.master && !first {
                        format!(r#"shr:of="{key}""#)
                    } else {
                        format!(r#"shr:key="{key}" xlink:href="{source}" xlink:type="simple""#)
                    };
                    write!(
                        masters,
                        r#"<shr:design-source shr:owner="{side}" {whole}/>"#
                    )?;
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
                        let node = node.context("missing picture")?;
                        let Some((format, bytes)) = logo(&parts, &layer.path, node)? else {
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
    let lost = lost.len() + lost_themes + unlisted.values().sum::<usize>();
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
    })
}
