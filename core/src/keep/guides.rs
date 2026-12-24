// SPDX-License-Identifier: MPL-2.0
//! Guides are in the presentation, and whether they are shown is one of its
//! view settings.
use super::{
    PRESENTATION, lead, link,
    package::{Package, plain, relations},
    parse,
    patch::Patch,
};
use crate::{
    Element, N, Parts,
    edit::{Guide, Guides, MAX_GUIDES},
};
use anyhow::Result;
use roxmltree::Document;
use std::fmt::Write as _;

const NS_P15: &str = "http://schemas.microsoft.com/office/powerpoint/2012/main";
const NS_A: &str = super::NS_A;
/// The number of the extension with the guides of the slides.
const GUIDES: &str = "{EFAFB233-063F-42B5-8137-9DF3F51BA10A}";
const VIEW_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.viewProps+xml";
/// Guides are placed in eighths of a point.
const UNITS: f32 = 6.;

fn list<'a>(doc: &'a Document<'a>) -> Option<N<'a>> {
    doc.root_element()
        .child("extLst")
        .children()
        .filter(|ext| ext.tag() == "ext")
        .flat_map(|ext| ext.children())
        .find(|n| n.tag() == "sldGuideLst")
}

fn lines<'a>(list: N<'a>) -> impl Iterator<Item = N<'a>> {
    list.children()
        .filter(|n| n.is_element() && n.tag() == "guide")
}

/// The view of the slides, which says whether the guides are shown.
fn view<'a>(doc: &'a Document<'a>) -> Option<N<'a>> {
    let view = doc.root_element().child("slideViewPr").child("cSldViewPr");
    view.is_element().then_some(view)
}

pub(crate) fn guides(parts: &Parts) -> Guides {
    let read = || -> Result<Vec<Guide>> {
        let doc = parse(parts, PRESENTATION)?;
        let Some(list) = list(&doc) else {
            return Ok(vec![]);
        };
        let lines = lines(list).enumerate().filter_map(|(i, n)| {
            let pos = plain(n, "pos");
            let pos: i32 = if pos.is_empty() { 0 } else { pos.parse().ok()? };
            Some(Guide {
                upright: plain(n, "orient") != "horz",
                at: pos as f32 / UNITS,
                from: Some(i),
            })
        });
        Ok(lines.take(MAX_GUIDES).collect())
    };
    let shown = || {
        let doc = parse(parts, &lead(parts, PRESENTATION, "viewProps")?).ok()?;
        Some(matches!(plain(view(&doc)?, "showGuides"), "1" | "true"))
    };
    Guides {
        lines: read().unwrap_or_default(),
        shown: shown().unwrap_or(false),
    }
}

/// Write the guides, when they are not those of the file.
pub(super) fn write(package: &mut Package, now: &Guides) -> Result<()> {
    let was = guides(&package.parts);
    if now.lines != was.lines
        && let Some(xml) = place(&package.parts, &was.lines, &now.lines)?
    {
        package
            .parts
            .insert(PRESENTATION.into(), xml.into_bytes().into());
    }
    if now.shown != was.shown {
        show(package, now.shown)?;
    }
    Ok(())
}

fn place(parts: &Parts, was: &[Guide], now: &[Guide]) -> Result<Option<String>> {
    let doc = parse(parts, PRESENTATION)?;
    let text = doc.input_text();
    let mut patch = Patch::new(text);
    let list = list(&doc);
    let mut last = 0;
    for (i, n) in list.into_iter().flat_map(lines).enumerate() {
        last = last.max(plain(n, "id").parse::<u32>().unwrap_or(0));
        let Some(old) = was.iter().find(|guide| guide.from == Some(i)) else {
            continue;
        };
        match now.iter().find(|guide| guide.from == Some(i)) {
            Some(new) if new.at == old.at => {}
            Some(new) => patch.attr(n, "pos", Some(&units(new.at).to_string())),
            None => patch.remove(n),
        }
    }
    let mut added = String::new();
    for guide in now.iter().filter(|guide| guide.from.is_none()) {
        last = last.saturating_add(1);
        let orient = if guide.upright {
            ""
        } else {
            r#" orient="horz""#
        };
        let _ = write!(
            added,
            r#"<p15:guide xmlns:p15="{NS_P15}" id="{last}"{orient} pos="{}" userDrawn="1"><p15:clr><a:srgbClr xmlns:a="{NS_A}" val="A4A3A4"/></p15:clr></p15:guide>"#,
            units(guide.at)
        );
    }
    if !added.is_empty() {
        let root = doc.root_element();
        let extensions = root.child("extLst");
        match list {
            Some(list) => patch.append(list, &added),
            None => {
                let ext = format!(
                    r#"<p:ext uri="{GUIDES}"><p15:sldGuideLst xmlns:p15="{NS_P15}">{added}</p15:sldGuideLst></p:ext>"#
                );
                if extensions.is_element() {
                    patch.append(extensions, &ext);
                } else {
                    patch.append(root, &format!("<p:extLst>{ext}</p:extLst>"));
                }
            }
        }
    }
    Ok((!patch.is_empty()).then(|| patch.finish(0..text.len())))
}

fn units(at: f32) -> i32 {
    (at * UNITS).round() as i32
}

fn show(package: &mut Package, shown: bool) -> Result<()> {
    if let Some(path) = lead(&package.parts, PRESENTATION, "viewProps") {
        let xml = parse(&package.parts, &path).ok().and_then(|doc| {
            let mut patch = Patch::new(doc.input_text());
            patch.attr(view(&doc)?, "showGuides", shown.then_some("1"));
            Some(patch.finish(0..doc.input_text().len()))
        });
        // Damaged settings, or none for this view, stay as they are.
        if let Some(xml) = xml {
            package.parts.insert(path, xml.into_bytes().into());
        }
        return Ok(());
    }
    if !shown {
        return Ok(());
    }
    let mut path = "ppt/viewProps.xml".to_owned();
    if package.parts.contains_key(&path) {
        path = package.free(&path);
    }
    let ns_p = super::NS_P;
    let xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:viewPr xmlns:a="{NS_A}" xmlns:p="{ns_p}"><p:slideViewPr><p:cSldViewPr showGuides="1"><p:cViewPr varScale="1"><p:scale><a:sx n="100" d="100"/><a:sy n="100" d="100"/></p:scale><p:origin x="0" y="0"/></p:cViewPr><p:guideLst/></p:cSldViewPr></p:slideViewPr></p:viewPr>"#
    );
    package.write(&path, xml, VIEW_TYPE);
    let mut rels = relations(&package.parts, PRESENTATION)?;
    let id = format!("rId{}", super::package::next_id(&rels));
    rels.push(link(id, "viewProps", path));
    package.set_relations(PRESENTATION, &rels)
}
