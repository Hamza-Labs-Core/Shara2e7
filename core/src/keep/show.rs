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
        if slide.fade
            || slide.motion.transition.kind != 0
            || (slide.motion.changed_effects
                && slide
                    .motion
                    .effects
                    .iter()
                    .any(|e| slide.elements.iter().any(|el| el.id == e.target)))
            || slide.advance_ms.is_some()
        {
            return true;
        }
        let Some(origin) = slide.origin.get() else {
            return false;
        };
        let effects = &origin.effects;
        if effects.transition && !slide.motion.changed_transition {
            return true;
        }
        if slide.motion.changed_effects || effects.targets.is_empty() {
            return false;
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
    pub fn custom_shows(&self) -> Vec<crate::edit::CustomShow> {
        let DeckSource::Pptx(src) = &self.inner.source else {
            return vec![];
        };
        let Ok(doc) = parse(src.parts(), PRESENTATION) else {
            return vec![];
        };
        let list = doc.root_element().child("custShowLst");
        if !list.is_element() {
            return vec![];
        }
        let Ok(rels) = relations(src.parts(), PRESENTATION) else {
            return vec![];
        };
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
        list.children()
            .filter(|n| n.tag() == "custShow")
            .filter_map(|n| {
                Some(crate::edit::CustomShow {
                    id: plain(n, "id").parse().ok()?,
                    name: plain(n, "name").to_owned(),
                    slides: n
                        .child("sldLst")
                        .children()
                        .filter(|v| v.tag() == "sld")
                        .filter_map(|v| indices.get(rel_ids(v).next()?.1).copied())
                        .collect(),
                })
            })
            .collect()
    }

    pub fn custom_order(&self, id: u32) -> Option<Vec<usize>> {
        let show = self.custom_shows().into_iter().find(|s| s.id == id)?;
        Some(
            show.slides
                .into_iter()
                .filter(|i| !self.is_hidden(*i))
                .collect(),
        )
    }

    pub fn show_order(&self) -> Vec<usize> {
        let settings = self.show_settings();
        if let Some(order) = settings.custom.and_then(|id| self.custom_order(id)) {
            return order;
        }
        let (start, end) = settings.range.unwrap_or((1, self.len()));
        (start.saturating_sub(1)..end.min(self.len()))
            .filter(|i| !self.is_hidden(*i))
            .collect()
    }
}

// The editor uses stable element IDs. The show reads the same timeline with
// package shape numbers, which are also attached to the rendered item ranges.
use crate::edit::{EditableSlide, SlideElement};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transition {
    /// None, fade, push, wipe, split, cut.
    pub kind: u8,
    /// Left, right, up, down.
    pub direction: u8,
    pub ms: u32,
}
impl Default for Transition {
    fn default() -> Self {
        Self {
            kind: 0,
            direction: 0,
            ms: 500,
        }
    }
}
const ODP_TRANSITIONS: [[&str; 4]; 5] = [
    ["none"; 4],
    ["fade-through-black"; 4],
    [
        "move-from-right",
        "move-from-left",
        "move-from-bottom",
        "move-from-top",
    ],
    [
        "fade-from-right",
        "fade-from-left",
        "fade-from-bottom",
        "fade-from-top",
    ],
    [
        "close-horizontal",
        "open-horizontal",
        "close-vertical",
        "open-vertical",
    ],
];
impl Transition {
    pub(crate) fn odp_name(self) -> &'static str {
        ODP_TRANSITIONS
            .get(self.kind as usize)
            .map_or("none", |names| names[self.direction as usize])
    }
    pub(crate) fn from_odp(style: &str, speed: &str) -> Self {
        for (kind, names) in ODP_TRANSITIONS.iter().enumerate().skip(1) {
            if let Some(direction) = names.iter().position(|v| *v == style) {
                return Self {
                    kind: kind as u8,
                    direction: direction as u8,
                    ms: match speed {
                        "slow" => 2000,
                        "medium" => 1000,
                        _ => 500,
                    },
                };
            }
        }
        Self::default()
    }

    pub(crate) fn valid(self) -> bool {
        self.kind <= 5 && self.direction < 4 && (1..=60000).contains(&self.ms)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Effect {
    pub target: u64,
    /// Appear, fade, fly, wipe, zoom.
    pub kind: u8,
    /// Entrance, emphasis, exit.
    pub phase: u8,
    /// Click, with previous, after previous.
    pub start: u8,
    pub ms: u32,
}
impl Effect {
    pub(crate) fn valid(self) -> bool {
        self.kind < 5 && self.phase < 3 && self.start < 3 && (1..=60000).contains(&self.ms)
    }
}
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Motion {
    pub transition: Transition,
    pub effects: Vec<Effect>,
    pub(crate) changed_transition: bool,
    mirrored_transition: bool,
    pub(crate) changed_effects: bool,
}
impl Motion {
    pub(crate) fn mirror_horizontal(&mut self) {
        // Push and wipe have left/right variants. Split uses in/out instead.
        let t = &mut self.transition;
        if matches!(t.kind, 2 | 3) && t.direction < 2 {
            t.direction ^= 1;
            self.mirrored_transition = !self.mirrored_transition;
        }
    }

    pub(crate) fn bind(&mut self, elements: &[SlideElement]) {
        let ids: HashMap<u64, u64> = elements
            .iter()
            .filter_map(|el| Some((el.origin.get()?.number.parse().ok()?, el.id)))
            .collect();
        self.effects.retain_mut(|e| {
            if let Some(id) = ids.get(&e.target) {
                e.target = *id;
                true
            } else {
                false
            }
        });
    }
    pub fn frame(&self, page: &crate::Slide, step: usize) -> crate::Slide {
        let mut frame = page.clone();
        let mut visible = HashMap::new();
        for (i, e) in self.effects.iter().enumerate() {
            if e.phase != 1 {
                let shown = visible.entry(e.target).or_insert(e.phase == 2);
                if i < step {
                    *shown = e.phase == 0;
                }
            }
        }
        for (id, range) in page.shape_items.iter().rev() {
            if visible.get(id) == Some(&false) {
                frame.page.items.drain(range.clone());
            }
        }
        frame.shape_items.clear();
        frame
    }
}
impl Deck {
    pub fn motion(&self, i: usize) -> Motion {
        let read = || {
            let DeckSource::Pptx(src) = &self.inner.source else {
                return None;
            };
            let doc = parse(src.parts(), src.slides.get(i)?.as_ref()?).ok()?;
            Some(read_motion(doc.root_element()))
        };
        read().unwrap_or_default()
    }
}
fn read_motion(root: N) -> Motion {
    let mut out = Motion::default();
    if let Some(t) = transitions(root).next()
        && let Some(n) = t
            .children()
            .find(|n| n.is_element() && !matches!(n.tag(), "sndAc" | "extLst"))
    {
        let kind = match n.tag() {
            "push" | "cover" | "pull" => 2,
            "wipe" => 3,
            "split" => 4,
            "cut" => 5,
            _ => 1,
        };
        let direction = match (plain(n, "dir"), plain(n, "orient")) {
            ("r", _) | ("out", "horz") => 1,
            ("u", _) | ("in", "vert") => 2,
            ("d", _) | ("out", "vert") => 3,
            _ => 0,
        };
        let ms = t
            .attributes()
            .find(|a| a.name() == "dur")
            .and_then(|a| a.value().parse::<u32>().ok())
            .unwrap_or(match plain(t, "spd") {
                "slow" => 1500,
                "med" => 1000,
                _ => 500,
            })
            .clamp(1, 60000);
        out.transition = Transition {
            kind,
            direction,
            ms,
        };
    }
    let Some(timing) = root.descendants().find(|n| n.tag() == "timing") else {
        return out;
    };
    let mut last = None;
    for target in timing
        .descendants()
        .filter(|n| n.tag() == "spTgt")
        .take(4096)
    {
        if target.ancestors().any(|n| n.tag() == "cond") {
            continue;
        }
        let Ok(id) = plain(target, "spid").parse() else {
            continue;
        };
        let owner = target.ancestors().find(|n| {
            n.tag() == "cTn"
                && (n.has_attribute("presetClass")
                    || matches!(
                        plain(*n, "nodeType"),
                        "clickEffect" | "withEffect" | "afterEffect"
                    ))
        });
        if owner.is_some() && last == Some((owner, id)) {
            continue;
        }
        last = Some((owner, id));
        let behavior = target
            .ancestors()
            .find(|n| {
                matches!(
                    n.tag(),
                    "animEffect"
                        | "animMotion"
                        | "animScale"
                        | "set"
                        | "anim"
                        | "animRot"
                        | "animClr"
                )
            })
            .unwrap_or(target);
        let node = owner.unwrap_or(behavior);
        let phase = match plain(node, "presetClass") {
            "exit" => 2,
            "emph" => 1,
            _ if plain(behavior, "transition") == "out" => 2,
            _ => 0,
        };
        let start = match plain(node, "nodeType") {
            "withEffect" => 1,
            "afterEffect" => 2,
            _ => 0,
        };
        let kind = match plain(node, "presetID") {
            "1" => 0,
            "2" => 2,
            "22" => 3,
            "23" => 4,
            _ => match behavior.tag() {
                "set" => 0,
                "animMotion" => 2,
                "animScale" => 4,
                _ if plain(behavior, "filter").starts_with("wipe") => 3,
                _ => 1,
            },
        };
        let ms = node
            .descendants()
            .take(128)
            .filter(|n| n.tag() == "cTn")
            .filter_map(|n| plain(n, "dur").parse::<u32>().ok())
            .max()
            .unwrap_or(500)
            .clamp(1, 60000);
        out.effects.push(Effect {
            target: id,
            kind,
            phase,
            start,
            ms,
        });
        if out.effects.len() == 1024 {
            break;
        }
    }
    out
}

pub(super) fn transition_xml(slide: &EditableSlide) -> String {
    let t = slide.motion.transition;
    let time = slide
        .advance_ms
        .map(|ms| format!(r#" advTm="{ms}""#))
        .unwrap_or_default();
    if t.kind == 0 || slide.fade {
        let effect = if slide.fade {
            "<p:fade/>"
        } else if time.is_empty() {
            return String::new();
        } else {
            ""
        };
        return format!(r#"<p:transition{time}>{effect}</p:transition>"#);
    }
    let d = ["l", "r", "u", "d"][t.direction as usize];
    let effect = match t.kind {
        2 => format!(r#"<p:push dir="{d}"/>"#),
        3 => format!(r#"<p:wipe dir="{d}"/>"#),
        4 => format!(
            r#"<p:split orient="{}" dir="{}"/>"#,
            if t.direction < 2 { "horz" } else { "vert" },
            if t.direction.is_multiple_of(2) {
                "in"
            } else {
                "out"
            }
        ),
        5 => "<p:cut/>".into(),
        _ => "<p:fade/>".into(),
    };
    let speed = if t.ms < 750 {
        "fast"
    } else if t.ms < 1250 {
        "med"
    } else {
        "slow"
    };
    format!(
        r#"<p:transition xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="p14" spd="{speed}" p14:dur="{}"{time}>{effect}</p:transition>"#,
        t.ms
    )
}
pub(super) fn effects_xml(slide: &EditableSlide, numbers: &HashMap<u64, String>) -> String {
    let mut body = String::new();
    let mut previous = None;
    for e in &slide.motion.effects {
        let Some(el) = slide.elements.iter().find(|el| el.id == e.target) else {
            continue;
        };
        let Some(id) = numbers
            .get(&el.id)
            .or_else(|| el.origin.get().map(|o| &o.number))
            .and_then(|v| v.parse::<u32>().ok())
        else {
            continue;
        };
        let class = ["entr", "emph", "exit"][e.phase as usize];
        let start = ["clickEffect", "withEffect", "afterEffect"][e.start as usize];
        let preset = [1, 10, 2, 22, 23][e.kind as usize];
        let filter =
            ["fade", "fade", "slide(fromLeft)", "wipe(right)", "zoom(in)"][e.kind as usize];
        let dir = if e.phase == 2 { "out" } else { "in" };
        let n = previous.map_or(5, |id: usize| id + 4);
        let group = previous.is_none() || e.start == 0;
        if group {
            if previous.is_some() {
                body.push_str("</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>");
            }
            let delay = if e.start == 0 { "indefinite" } else { "0" };
            body.push_str(&format!(r#"<p:par><p:cTn id="{}" fill="hold"><p:stCondLst><p:cond delay="{delay}"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="{}" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst>"#,n-2,n-1));
        }
        let condition = match e.start {
            2 if previous.is_some() => format!(
                r#"<p:cond evt="onEnd" delay="0"><p:tn val="{}"/></p:cond>"#,
                n - 4
            ),
            _ => r#"<p:cond delay="0"/>"#.to_owned(),
        };
        previous = Some(n);
        let ms = e.ms;
        let bhvr = format!(
            r#"<p:cBhvr><p:cTn id="{}" dur="{ms}" fill="hold"/><p:tgtEl><p:spTgt spid="{id}"/></p:tgtEl></p:cBhvr>"#,
            n + 1
        );
        let action = if e.phase == 1 {
            format!(r#"<p:animScale>{bhvr}<p:by x="115000" y="115000"/></p:animScale>"#)
        } else if e.kind == 0 {
            let value = if e.phase == 2 { "hidden" } else { "visible" };
            let bhvr=bhvr.replace("</p:cBhvr>","<p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr>");
            format!(r#"<p:set>{bhvr}<p:to><p:strVal val="{value}"/></p:to></p:set>"#)
        } else {
            format!(r#"<p:animEffect transition="{dir}" filter="{filter}">{bhvr}</p:animEffect>"#)
        };
        body.push_str(&format!(r#"<p:par><p:cTn id="{n}" presetID="{preset}" presetClass="{class}" nodeType="{start}" fill="hold"><p:stCondLst>{condition}</p:stCondLst><p:childTnLst>{action}</p:childTnLst></p:cTn></p:par>"#));
    }
    if body.is_empty() {
        return body;
    }
    body.push_str("</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>");
    format!(
        r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>{body}</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#
    )
}
pub(super) fn patch_motion(
    patch: &mut Patch,
    root: N,
    slide: &EditableSlide,
    numbers: &HashMap<u64, String>,
) {
    if slide.motion.changed_transition {
        let xml = transition_xml(slide);
        let mut nodes = transitions(root).peekable();
        if nodes.peek().is_none() {
            patch.insert(root, &["timing", "extLst"], &xml);
        }
        for n in nodes {
            // Sound and mouse advance are independent of the visual choice.
            let mut replacement = xml.clone();
            let sound = n.child("sndAc");
            let keep_click = matches!(plain(n, "advClick"), "0" | "false" | "off");
            if replacement.is_empty() && (sound.is_element() || keep_click) {
                replacement = "<p:transition></p:transition>".into();
            }
            if keep_click {
                replacement =
                    replacement.replacen("<p:transition", r#"<p:transition advClick="0""#, 1);
            }
            if sound.is_element() {
                let raw = &n.document().input_text()[sound.range()];
                replacement =
                    replacement.replace("</p:transition>", &format!("{raw}</p:transition>"));
            }
            patch.replace(n.range(), replacement);
        }
    } else {
        timing(patch, root, slide.advance_ms);
        if slide.motion.mirrored_transition {
            // Preserve imported variants, sound and alternate content in place.
            for effect in transitions(root)
                .flat_map(|t| t.children())
                .filter(|n| matches!(n.tag(), "push" | "wipe" | "cover" | "pull"))
            {
                let dir = match plain(effect, "dir") {
                    "" | "l" => "r",
                    "r" => "l",
                    "lu" => "ru",
                    "ru" => "lu",
                    "ld" => "rd",
                    "rd" => "ld",
                    _ => continue,
                };
                patch.attr(effect, "dir", Some(dir));
            }
        }
    }
    if slide.motion.changed_effects {
        let xml = effects_xml(slide, numbers);
        let mut found = false;
        for n in root
            .children()
            .filter(|n| n.tag() != "cSld")
            .flat_map(|n| n.descendants())
            .filter(|n| n.tag() == "timing")
        {
            found = true;
            patch.replace(n.range(), xml.clone());
        }
        if !found {
            patch.insert(root, &["extLst"], &xml);
        }
    }
}
