// SPDX-License-Identifier: MPL-2.0
use super::{
    NS_A, NS_P, PRESENTATION, lead, link,
    package::{Package, next_id, plain, rel_ids},
    parse,
    patch::Patch,
    relations,
};
use crate::{Deck, DeckSource, Element, N, Parts, edit::ShowSettings};
use anyhow::Result;

fn transitions<'a>(root: N<'a>) -> impl Iterator<Item = N<'a>> {
    root.descendants().filter(move |n| {
        n.tag() == "transition"
            && (n.parent() == Some(root)
                || n.ancestors().nth(3) == Some(root)
                    && n.ancestors()
                        .nth(2)
                        .is_some_and(|p| p.tag() == "AlternateContent"))
    })
}
pub(crate) fn advance(root: N) -> Option<u32> {
    transitions(root).find_map(|n| plain(n, "advTm").parse().ok())
}
pub(super) fn timing(patch: &mut Patch, root: N, time: Option<u32>) {
    if advance(root) == time {
        return;
    }
    let mut found = false;
    let value = time.map(|v| v.to_string());
    for n in transitions(root) {
        found = true;
        patch.attr(n, "advTm", value.as_deref());
    }
    if !found && let Some(ms) = time {
        patch.insert(
            root,
            &["timing", "extLst"],
            &format!(r#"<p:transition xmlns:p="{NS_P}" advTm="{ms}"/>"#),
        );
    }
}

pub(crate) fn read(parts: &Parts) -> ShowSettings {
    let Some(path) = lead(parts, PRESENTATION, "presProps") else {
        return ShowSettings::default();
    };
    let Ok(doc) = parse(parts, &path) else {
        return ShowSettings::default();
    };
    let n = doc.root_element().child("showPr");
    let off = |key| matches!(plain(n, key), "false" | "0" | "off");
    let range = n.child("sldRg");
    ShowSettings {
        looping: matches!(plain(n, "loop"), "true" | "1" | "on"),
        kiosk: n.child("kiosk").is_element(),
        manual: off("useTimings"),
        no_animation: off("showAnimation"),
        no_narration: off("showNarration"),
        range: plain(range, "st")
            .parse()
            .ok()
            .zip(plain(range, "end").parse().ok()),
        custom: plain(n.child("custShow"), "id").parse().ok(),
        pen: u32::from_str_radix(plain(n.child("penClr").child("srgbClr"), "val"), 16)
            .ok()
            .filter(|v| *v <= 0xffffff),
    }
}

// Only replace the choices that changed. Keep browse options, restart time,
// theme colours, extension lists and other presentation properties intact.
pub(super) fn write(package: &mut Package, now: &ShowSettings) -> Result<bool> {
    let old = read(&package.parts);
    if old == *now {
        return Ok(true);
    }
    let path = if let Some(path) = lead(&package.parts, PRESENTATION, "presProps") {
        path
    } else {
        let mut path = "ppt/presProps.xml".to_owned();
        if package.parts.contains_key(&path) {
            path = package.free(&path);
        }
        package.write(
            &path,
            format!(r#"<p:presentationPr xmlns:p="{NS_P}"/>"#),
            "application/vnd.openxmlformats-officedocument.presentationml.presProps+xml",
        );
        let mut rels = relations(&package.parts, PRESENTATION)?;
        rels.push(link(
            format!("rId{}", next_id(&rels)),
            "presProps",
            path.clone(),
        ));
        package.set_relations(PRESENTATION, &rels)?;
        path
    };
    let xml = {
        let doc = parse(&package.parts, &path)?;
        let root = doc.root_element();
        let mut patch = Patch::new(doc.input_text());
        let original = root.child("showPr");
        let blank = format!(r#"<p:showPr xmlns:p="{NS_P}"/>"#);
        let template = roxmltree::Document::parse(&blank)?;
        let n = if original.is_element() {
            original
        } else {
            template.root_element()
        };
        let source = n.document().input_text();
        let mut change = Patch::new(source);
        for (key, before, after) in [
            ("loop", old.looping, now.looping),
            ("useTimings", !old.manual, !now.manual),
            ("showAnimation", !old.no_animation, !now.no_animation),
            ("showNarration", !old.no_narration, !now.no_narration),
        ] {
            if before != after {
                change.attr(n, key, Some(if after { "1" } else { "0" }));
            }
        }
        let mut children = String::new();
        for child in n.children().filter(|c| c.is_element()) {
            if !matches!(
                child.tag(),
                "present" | "browse" | "kiosk" | "sldAll" | "sldRg" | "custShow" | "penClr"
            ) {
                continue;
            }
            change.remove(child);
        }
        let keep = |tags: &[&str]| {
            n.children()
                .find(|c| tags.contains(&c.tag()))
                .map_or("", |c| &source[c.range()])
        };
        if old.kiosk == now.kiosk {
            children.push_str(keep(&["present", "browse", "kiosk"]));
        } else {
            let mode = if now.kiosk { "kiosk" } else { "present" };
            children.push_str(&format!(r#"<p:{mode} xmlns:p="{NS_P}"/>"#));
        }
        let follow = old.range == now.range && old.custom == now.custom;
        if follow {
            children.push_str(keep(&["sldAll", "sldRg", "custShow"]));
        } else {
            let choice = if let Some(id) = now.custom {
                format!(r#"custShow id="{id}""#)
            } else if let Some((a, b)) = now.range {
                format!(r#"sldRg st="{a}" end="{b}""#)
            } else {
                "sldAll".into()
            };
            children.push_str(&format!(r#"<p:{choice} xmlns:p="{NS_P}"/>"#));
        }
        if old.pen == now.pen {
            children.push_str(keep(&["penClr"]));
        } else if let Some(rgb) = now.pen {
            children.push_str(&format!(r#"<p:penClr xmlns:p="{NS_P}"><a:srgbClr xmlns:a="{NS_A}" val="{rgb:06X}"/></p:penClr>"#));
        }
        if !children.is_empty() {
            change.insert(n, &["extLst"], &children);
        }
        let replacement = change.finish(n.range());
        if original.is_element() {
            patch.replace(original.range(), replacement);
        } else {
            patch.insert(root, &["clrMru", "extLst"], &replacement);
        }
        patch.finish(0..doc.input_text().len())
    };
    package.parts.insert(path, xml.into_bytes().into());
    Ok(old.range == now.range)
}

/// Source offsets match the writer's object and group ownership map. Keeping
/// these with the slide avoids parsing XML on every thumbnail refresh.
pub(crate) struct Effects {
    transition: bool,
    targets: Vec<usize>,
}

pub(crate) fn effects(root: N) -> Effects {
    let transition = transitions(root).any(|n| {
        n.children().any(|child| child.is_element())
            || n.attributes()
                .any(|a| matches!(a.name(), "advClick" | "spd" | "dur"))
    });
    let ids: std::collections::HashSet<_> = super::timing::animation_targets(root)
        .map(|n| plain(n, "spid"))
        .collect();
    let targets = root
        .child("cSld")
        .descendants()
        .filter(|n| n.tag() == "cNvPr" && ids.contains(plain(*n, "id")))
        .filter_map(|n| Some(n.parent()?.parent()?.range().start))
        .collect();
    Effects {
        transition,
        targets,
    }
}

impl crate::edit::DeckSession {
    /// Does this slide still have a transition, automatic advance or animation?
    pub fn has_effects(&self, index: usize) -> bool {
        let Some(slide) = self.slide(index) else {
            return false;
        };
        if slide.fade || slide.advance_ms.is_some() {
            return true;
        }
        let Some(origin) = slide.origin.get() else {
            return false;
        };
        let effects = &origin.effects;
        if effects.transition || effects.targets.is_empty() {
            return effects.transition;
        }
        let owners = super::slide::owners(self, slide);
        effects.targets.iter().any(|at| owners.contains_key(at))
    }
}

impl Deck {
    /// Effect indicator while the editable session is still loading.
    pub fn has_effects(&self, index: usize) -> bool {
        let DeckSource::Pptx(src) = &self.inner.source else {
            return false;
        };
        let Some(doc) = src
            .slides
            .get(index)
            .and_then(Option::as_ref)
            .and_then(|path| parse(src.parts(), path).ok())
        else {
            return false;
        };
        let root = doc.root_element();
        let effects = effects(root);
        effects.transition || !effects.targets.is_empty() || advance(root).is_some()
    }

    pub(crate) fn has_custom_show(&self, id: u32) -> bool {
        self.parts()
            .and_then(|parts| parse(parts, PRESENTATION).ok())
            .is_some_and(|doc| {
                doc.root_element()
                    .child("custShowLst")
                    .children()
                    .any(|n| n.tag() == "custShow" && plain(n, "id").parse() == Ok(id))
            })
    }
    pub fn click_advances(&self, i: usize) -> bool {
        let DeckSource::Pptx(src) = &self.inner.source else {
            return true;
        };
        let Some(doc) = src
            .slides
            .get(i)
            .and_then(Option::as_ref)
            .and_then(|path| parse(src.parts(), path).ok())
        else {
            return true;
        };
        !transitions(doc.root_element())
            .any(|n| matches!(plain(n, "advClick"), "0" | "false" | "off"))
    }

    pub fn show_settings(&self) -> ShowSettings {
        self.parts().map(read).unwrap_or_default()
    }
    pub fn advance_ms(&self, i: usize) -> Option<u32> {
        let DeckSource::Pptx(src) = &self.inner.source else {
            return None;
        };
        let doc = parse(src.parts(), src.slides.get(i)?.as_ref()?).ok()?;
        advance(doc.root_element())
    }
    pub fn show_order(&self) -> Vec<usize> {
        let settings = self.show_settings();
        if let Some(id) = settings.custom
            && let DeckSource::Pptx(src) = &self.inner.source
            && let Ok(doc) = parse(src.parts(), PRESENTATION)
            && let Ok(rels) = relations(src.parts(), PRESENTATION)
            && let Some(list) = doc
                .root_element()
                .child("custShowLst")
                .children()
                .find(|n| n.tag() == "custShow" && plain(*n, "id").parse() == Ok(id))
        {
            let positions: std::collections::HashMap<_, _> = src
                .slides
                .iter()
                .enumerate()
                .filter_map(|(i, p)| Some((p.as_ref()?, i)))
                .collect();
            let indices: std::collections::HashMap<_, _> = rels
                .iter()
                .filter_map(|r| Some((r.id.as_str(), *positions.get(r.part.as_ref()?)?)))
                .collect();
            return list
                .child("sldLst")
                .children()
                .filter_map(|n| indices.get(rel_ids(n).next()?.1).copied())
                .filter(|i| !self.is_hidden(*i))
                .collect();
        }
        let (start, end) = settings.range.unwrap_or((1, self.len()));
        (start.saturating_sub(1)..end.min(self.len()))
            .filter(|i| !self.is_hidden(*i))
            .collect()
    }
}
