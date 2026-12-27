// SPDX-License-Identifier: MPL-2.0
//! MS-PPTX §2.2.15. A Zoom is a choice paired with an ordinary linked
//! picture (a group for a summary). Keep imported choices intact on save.
use super::{NS_A, NS_P, NS_R, PRESENTATION, Patch, escape_attr, package::plain, parse};
use crate::{
    Element, N, Parts,
    edit::{DeckSession, Zoom, ZoomKind},
};
use anyhow::Result;
use std::collections::HashMap;

pub(super) fn read(root: N, parts: &Parts) -> Vec<Zoom> {
    let tree = root.child("cSld").child("spTree");
    if !tree.is_element()
        || !tree
            .descendants()
            .any(|n| matches!(n.tag(), "sldZm" | "sldZoom" | "summaryZm" | "sectionZm"))
    {
        return vec![];
    }
    let Ok(doc) = parse(parts, PRESENTATION) else {
        return vec![];
    };
    let pres = doc.root_element();
    let slides: HashMap<_, _> = pres
        .child("sldIdLst")
        .children()
        .filter(|n| n.tag() == "sldId")
        .enumerate()
        .map(|(i, n)| (plain(n, "id"), i))
        .collect();
    let sections: HashMap<_, _> = pres
        .descendants()
        .filter(|n| n.tag() == "section")
        .filter_map(|n| {
            let mut members = n
                .child("sldIdLst")
                .children()
                .filter_map(|e| slides.get(plain(e, "id")));
            let start = *members.next()?;
            Some((plain(n, "id"), (start, 1 + members.count())))
        })
        .collect();
    let mut out = vec![];
    for alt in tree.descendants().filter(|n| n.tag() == "AlternateContent") {
        let Ok(object) = plain(alt.child("Fallback").find("cNvPr"), "id").parse() else {
            continue;
        };
        let choice = alt.child("Choice");
        let multi = choice
            .descendants()
            .filter(|n| n.tag() == "summaryZmObj")
            .take(2)
            .count()
            > 1;
        let mut member_index = 0;
        for n in choice.descendants() {
            let member = if multi && n.tag() == "summaryZmObj" {
                member_index += 1;
                Some(member_index - 1)
            } else {
                None
            };
            let kind = match n.tag() {
                "sldZmObj" | "sldZoom" => ZoomKind::Slide,
                "sectionZmObj" => ZoomKind::Section,
                "summaryZmObj" => ZoomKind::Summary,
                _ => continue,
            };
            let pr = n.child("zmPr");
            let section = plain(n, "sectionId");
            let (start, span) = if kind == ZoomKind::Slide {
                let Some(&at) = slides.get(plain(n, "sldId")) else {
                    continue;
                };
                (at, 1)
            } else {
                let Some(&range) = sections.get(section) else {
                    continue;
                };
                range
            };
            let xf = pr.child("spPr").child("xfrm");
            let off = xf.child("off");
            let ext = xf.child("ext");
            let region = (multi && ext.is_element()).then(|| {
                [
                    off.num("x", 0.) as i64,
                    off.num("y", 0.) as i64,
                    ext.num("cx", 0.) as i64,
                    ext.num("cy", 0.) as i64,
                ]
            });
            out.push(Zoom {
                object,
                kind,
                destination: start as u64,
                span,
                section: (!section.is_empty()).then(|| section.to_owned()),
                return_to_parent: !matches!(plain(pr, "returnToParent"), "0" | "false" | "off"),
                ms: plain(pr, "transitionDur")
                    .parse::<u32>()
                    .unwrap_or(500)
                    .min(60000),
                region,
                changed: false,
                member,
            });
            if out.len() >= 1024 {
                return out;
            }
        }
    }
    out
}

fn contents<'a>(xml: &'a str, node: N) -> &'a str {
    let Some(first) = node.first_child() else {
        return "";
    };
    &xml[first.range().start..node.last_child().unwrap().range().end]
}

/// Resolve slide numbers only after the presentation writer has allocated
/// fresh IDs for copies and new slides. Never guess a number from its index.
pub(super) fn write(
    parts: &mut Parts,
    session: &DeckSession,
    names: &[String],
    maps: &[HashMap<u64, String>],
) -> Result<()> {
    if !session.slides().iter().any(|s| !s.motion.zooms.is_empty()) {
        return Ok(());
    }
    let doc = parse(parts, PRESENTATION)?;
    let numbers: HashMap<_, _> = session
        .slides()
        .iter()
        .zip(
            doc.root_element()
                .child("sldIdLst")
                .children()
                .filter(|n| n.tag() == "sldId"),
        )
        .map(|(s, n)| (s.id, plain(n, "id").to_owned()))
        .collect();
    let sections = session.zoom_sections();
    for ((slide, path), map) in session.slides().iter().zip(names).zip(maps) {
        if slide.motion.zooms.is_empty() {
            continue;
        }
        let doc = parse(parts, path)?;
        let xml = doc.input_text();
        let mut patch = Patch::new(xml);
        let mut free = doc
            .descendants()
            .filter(|n| n.tag() == "cNvPr")
            .filter_map(|n| plain(n, "id").parse::<u32>().ok())
            .max()
            .unwrap_or(1);
        let objects: HashMap<_, _> = doc
            .descendants()
            .filter(|n| n.tag() == "cNvPr")
            .filter_map(|n| Some((plain(n, "id"), n.parent()?.parent()?)))
            .collect();
        for zoom in &slide.motion.zooms {
            let Some(el) = slide.element(zoom.object) else {
                continue;
            };
            let Some(id) = map
                .get(&el.id)
                .or_else(|| el.origin.get().map(|o| &o.number))
            else {
                continue;
            };
            let Some(&obj) = objects.get(id.as_str()) else {
                continue;
            };
            let linked = if let Some(section) = &zoom.section {
                sections.iter().any(|(_, s)| &s.id == section)
            } else {
                numbers.contains_key(&zoom.destination)
            };
            if let Some(member) = zoom.member {
                if zoom.changed
                    && let Some(alt) = obj.ancestors().find(|n| n.tag() == "AlternateContent")
                    && let Some(entry) = alt
                        .child("Choice")
                        .descendants()
                        .filter(|n| n.tag() == "summaryZmObj")
                        .nth(member)
                    && let Some(section) = &zoom.section
                {
                    patch.attr(entry, "sectionId", Some(section));
                    let props = entry.child("zmPr");
                    if props.is_element() {
                        patch.attr(
                            props,
                            "returnToParent",
                            Some(if zoom.return_to_parent { "1" } else { "0" }),
                        );
                    }
                }
                continue;
            }
            if !zoom.changed {
                if let Some(alt) = obj.ancestors().find(|n| n.tag() == "AlternateContent") {
                    let choice = alt.child("Choice");
                    let multi = choice
                        .descendants()
                        .filter(|n| n.tag() == "summaryZmObj")
                        .take(2)
                        .count()
                        > 1;
                    if !linked && !multi {
                        patch.replace(alt.range(), xml[obj.range()].to_owned());
                    } else if !multi {
                        // The ordinary editor moves the fallback. Keep the
                        // modern object's transform in the same place too.
                        let xf = choice.find("zmPr").child("spPr").child("xfrm");
                        let fallback = super::frame(obj).1;
                        if xf.is_element()
                            && fallback.is_element()
                            && el.origin.get().is_some_and(|o| {
                                o.bounds != el.bounds || o.rotation_deg != el.rotation_deg
                            })
                        {
                            // A summary fallback is a group. Its child coordinates
                            // are not legal inside a picture transform.
                            let mut position = Patch::new(xml);
                            for child in fallback
                                .children()
                                .filter(|n| matches!(n.tag(), "chOff" | "chExt"))
                            {
                                position.remove(child);
                            }
                            patch.replace(xf.range(), position.finish(fallback.range()));
                        }
                    }
                }
                continue;
            }
            if !linked || obj.tag() != "pic" {
                continue;
            }
            let (prefix, ns, tag, attribute) = match zoom.kind {
                ZoomKind::Slide => (
                    "pslz",
                    "slidezoom",
                    "sldZm",
                    format!(r#"sldId="{}""#, escape_attr(&numbers[&zoom.destination])),
                ),
                ZoomKind::Section => (
                    "psez",
                    "sectionzoom",
                    "sectionZm",
                    format!(
                        r#"sectionId="{}""#,
                        escape_attr(zoom.section.as_deref().unwrap_or_default())
                    ),
                ),
                ZoomKind::Summary => (
                    "psuz",
                    "summaryzoom",
                    "summaryZm",
                    format!(
                        r#"sectionId="{}""#,
                        escape_attr(zoom.section.as_deref().unwrap_or_default())
                    ),
                ),
            };
            let guid = format!(
                "{{{:08X}-0000-4000-8000-{:012X}}}",
                slide.id as u32,
                el.id & 0xffffffffffff
            );
            let returns = u8::from(zoom.return_to_parent);
            let ms = zoom.ms;
            let fill = contents(xml, obj.child("blipFill"));
            let props = contents(xml, obj.child("spPr"));
            let mut fallback = xml[obj.range()].to_owned();
            let mut layout = "";
            if zoom.kind == ZoomKind::Summary {
                layout = "<psuz:fixedLayout/>";
                let xf = obj.child("spPr").child("xfrm");
                let off = xf.child("off");
                let ext = xf.child("ext");
                let (x, y, w, h) = (off.a("x"), off.a("y"), ext.a("cx"), ext.a("cy"));
                let mut pic = Patch::new(xml);
                free = free.saturating_add(1);
                pic.attr(obj.find("cNvPr"), "id", Some(&free.to_string()));
                let child = pic.finish(obj.range());
                fallback = format!(
                    r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{id}" name="Summary Zoom"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/><a:chOff x="{x}" y="{y}"/><a:chExt cx="{w}" cy="{h}"/></a:xfrm></p:grpSpPr>{child}</p:grpSp>"#
                );
            }
            let replacement = format!(
                r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:p="{NS_P}" xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:{prefix}="http://schemas.microsoft.com/office/powerpoint/2016/{ns}" xmlns:p166="http://schemas.microsoft.com/office/powerpoint/2016/6/main"><mc:Choice Requires="{prefix}"><{prefix}:{tag}><{prefix}:{tag}Obj {attribute}><{prefix}:zmPr id="{guid}" returnToParent="{returns}" transitionDur="{ms}"><p166:blipFill>{fill}</p166:blipFill><p166:spPr>{props}</p166:spPr></{prefix}:zmPr></{prefix}:{tag}Obj>{layout}</{prefix}:{tag}></mc:Choice><mc:Fallback>{fallback}</mc:Fallback></mc:AlternateContent>"#
            );
            patch.replace(obj.range(), replacement);
        }
        if !patch.is_empty() {
            let next = patch.finish(0..xml.len());
            parts.insert(path.clone(), next.into_bytes().into());
        }
    }
    Ok(())
}
