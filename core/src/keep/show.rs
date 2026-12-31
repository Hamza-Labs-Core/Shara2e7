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
                && slide.motion.effects.iter().any(|e| e.on_slide(slide)))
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
    /// None, fade, push, wipe, split, cut, morph, vortex, prism, cover, uncover.
    pub kind: u8,
    /// Where the slide moves: left, right, up, down. Cover and uncover also have the
    /// corners: left up, right up, left down, right down.
    pub direction: u8,
    pub ms: u32,
}
/// Where the slide that goes and the one that comes are, in widths and heights of the
/// slide away from their place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Travel {
    pub old: [f32; 2],
    pub new: [f32; 2],
    /// The one that goes is in front.
    pub old_above: bool,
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
/// Where the slide comes from when it moves in one of the directions.
const ODP_COVER: [&str; 8] = [
    "move-from-right",
    "move-from-left",
    "move-from-bottom",
    "move-from-top",
    "move-from-lowerright",
    "move-from-lowerleft",
    "move-from-upperright",
    "move-from-upperleft",
];
const ODP_UNCOVER: [&str; 8] = [
    "uncover-to-left",
    "uncover-to-right",
    "uncover-to-top",
    "uncover-to-bottom",
    "uncover-to-upperleft",
    "uncover-to-upperright",
    "uncover-to-lowerleft",
    "uncover-to-lowerright",
];
/// The same in the words of SMIL.
const SMIL_FROM: [&str; 8] = [
    "fromRight",
    "fromLeft",
    "fromBottom",
    "fromTop",
    "fromBottomRight",
    "fromBottomLeft",
    "fromTopRight",
    "fromTopLeft",
];
const DIRECTIONS: [&str; 8] = ["l", "r", "u", "d", "lu", "ru", "ld", "rd"];
const PUSH: u8 = 2;
const COVER: u8 = 9;
const UNCOVER: u8 = 10;

impl Transition {
    /// A fixed name for the log.
    pub fn name(self) -> &'static str {
        const NAMES: [&str; 11] = [
            "none", "fade", "push", "wipe", "split", "cut", "morph", "vortex", "prism", "cover",
            "uncover",
        ];
        NAMES.get(self.kind as usize).copied().unwrap_or("none")
    }

    /// How many directions this kind has.
    pub fn directions(kind: u8) -> u8 {
        match kind {
            PUSH | 3 | 4 | 7 | 8 => 4,
            COVER | UNCOVER => 8,
            _ => 1,
        }
    }

    /// How the slides move at a moment from 0 to 1. None when neither does.
    pub fn travel(self, p: f32) -> Option<Travel> {
        let (x, y) = match self.direction {
            0 => (-1., 0.),
            1 => (1., 0.),
            2 => (0., -1.),
            3 => (0., 1.),
            4 => (-1., -1.),
            5 => (1., -1.),
            6 => (-1., 1.),
            _ => (1., 1.),
        };
        let (p, left) = (p.clamp(0., 1.), (1. - p).clamp(0., 1.));
        let (going, coming) = ([x * p, y * p], [-x * left, -y * left]);
        Some(match self.kind {
            PUSH => Travel {
                old: going,
                new: coming,
                old_above: false,
            },
            COVER => Travel {
                old: [0.; 2],
                new: coming,
                old_above: false,
            },
            UNCOVER => Travel {
                old: going,
                new: [0.; 2],
                old_above: true,
            },
            _ => return None,
        })
    }

    /// The attributes of a page that starts with this. The style is the older word, which
    /// cannot tell a push from a cover, so the exact one stands beside it.
    pub(crate) fn odp_attributes(self) -> String {
        let at = self.direction as usize;
        let style = match self.kind {
            COVER => ODP_COVER[at],
            UNCOVER => ODP_UNCOVER[at],
            kind => ODP_TRANSITIONS
                .get(kind as usize)
                .map_or("none", |names| names[at]),
        };
        let kind = match self.kind {
            PUSH => "pushWipe",
            COVER | UNCOVER => "slideWipe",
            _ => return format!(r#" presentation:transition-style="{style}""#),
        };
        let direction = if self.kind == UNCOVER {
            "reverse"
        } else {
            "forward"
        };
        format!(
            r#" presentation:transition-style="{style}" xmlns:smil="urn:oasis:names:tc:opendocument:xmlns:smil-compatible:1.0" smil:type="{kind}" smil:subtype="{}" smil:direction="{direction}""#,
            SMIL_FROM[at]
        )
    }

    /// `smil` is the type, the subtype and the direction, when the page has them.
    pub(crate) fn from_odp(style: &str, speed: &str, smil: [&str; 3]) -> Self {
        let ms = match speed {
            "slow" => 2000,
            "medium" => 1000,
            _ => 500,
        };
        let found = |names: &[&str], word: &str| names.iter().position(|v| *v == word);
        let exact = match smil[0] {
            "pushWipe" => found(&SMIL_FROM[..4], smil[1]).map(|at| (PUSH, at)),
            "slideWipe" => found(&SMIL_FROM, smil[1]).map(|at| {
                let kind = if smil[2] == "reverse" { UNCOVER } else { COVER };
                (kind, at)
            }),
            _ => None,
        };
        let known = exact
            .or_else(|| found(&ODP_UNCOVER, style).map(|at| (UNCOVER, at)))
            // Without the exact word a side is a push, as this app wrote it before.
            .or_else(|| found(&ODP_COVER[4..], style).map(|at| (COVER, at + 4)));
        if let Some((kind, direction)) = known {
            return Self {
                kind,
                direction: direction as u8,
                ms,
            };
        }
        for (kind, names) in ODP_TRANSITIONS.iter().enumerate().skip(1) {
            if let Some(direction) = names.iter().position(|v| *v == style) {
                return Self {
                    kind: kind as u8,
                    direction: direction as u8,
                    ms,
                };
            }
        }
        Self::default()
    }

    pub(crate) fn valid(self) -> bool {
        let directions = Self::directions(self.kind).max(4);
        self.kind <= UNCOVER && self.direction < directions && (1..=60000).contains(&self.ms)
    }
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Effect {
    pub target: u64,
    /// Appear, fade, fly, wipe, zoom, motion path, split, spin, grow, teeter. The first
    /// five pulse when they emphasise.
    pub kind: u8,
    /// Entrance, emphasis, exit. Paths always move a visible object.
    pub phase: u8,
    /// Click, with previous, after previous.
    pub start: u8,
    pub ms: u32,
    pub delay: u32,
    /// All at once, paragraph, word. There is deliberately no letter mode.
    pub delivery: u8,
    pub trigger: Option<u64>,
    /// PowerPoint coordinates are fractions of the slide, relative to the object.
    pub path: String,
    /// The side a fly or wipe is from: left, right, top, bottom. For a split: upright in
    /// and out, level in and out.
    pub direction: u8,
}
impl Effect {
    pub const PATH: u8 = 5;
    pub const SPLIT: u8 = 6;
    pub const SPIN: u8 = 7;
    pub const GROW: u8 = 8;
    pub const TEETER: u8 = 9;

    /// A fixed name for the log.
    pub fn name(&self) -> &'static str {
        match (self.phase, self.kind) {
            (_, Self::PATH) => "path",
            (_, Self::SPIN) => "spin",
            (_, Self::GROW) => "grow_shrink",
            (_, Self::TEETER) => "teeter",
            (1, _) => "pulse",
            (2, 0) => "disappear",
            (2, 1) => "fade_out",
            (2, 2) => "fly_out",
            (2, 3) => "wipe_out",
            (2, 4) => "shrink_out",
            (2, _) => "split_out",
            (_, 0) => "appear",
            (_, 1) => "fade",
            (_, 2) => "fly_in",
            (_, 3) => "wipe",
            (_, 4) => "zoom",
            _ => "split",
        }
    }

    /// Whether the object comes from, or goes to, one side.
    pub fn has_side(&self) -> bool {
        self.phase != 1 && matches!(self.kind, 2 | 3)
    }

    pub(crate) fn valid(&self) -> bool {
        let phase = match self.kind {
            Self::SPLIT => self.phase != 1,
            Self::SPIN | Self::GROW | Self::TEETER => self.phase == 1,
            _ => true,
        };
        self.kind <= Self::TEETER
            && phase
            && self.direction < 4
            && self.phase < 3
            && self.start < 3
            && self.delivery < 3
            && (1..=60000).contains(&self.ms)
            && self.delay <= 60000
            && if self.kind == 5 {
                self.phase == 1 && self.delivery == 0 && self.points().is_some()
            } else {
                self.path.is_empty()
            }
    }
    pub fn on_slide(&self, slide: &EditableSlide) -> bool {
        let present = |id| slide.elements.iter().any(|el| el.id == id);
        present(self.target) && self.trigger.is_none_or(present)
    }

    fn remap(&mut self, ids: &HashMap<u64, u64>) -> bool {
        let Some(id) = ids.get(&self.target) else {
            return false;
        };
        self.target = *id;
        if let Some(trigger) = &mut self.trigger {
            let Some(mapped) = ids.get(trigger) else {
                return false;
            };
            *trigger = *mapped;
        }
        true
    }
}
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Motion {
    pub(crate) hidden_posters: Vec<u64>,
    pub transition: Transition,
    pub effects: Vec<Effect>,
    pub zooms: Vec<crate::edit::Zoom>,
    pub(crate) changed_transition: bool,
    mirrored_transition: bool,
    mirrored_paths: bool,
    pub(crate) changed_effects: bool,
}
impl Motion {
    pub(crate) fn mirror_horizontal(&mut self) {
        // Push, wipe, vortex, prism, cover and uncover have left/right variants, and the
        // last two corners. Split uses in/out instead.
        let t = &mut self.transition;
        if matches!(t.kind, 2 | 3 | 7 | 8 | COVER | UNCOVER) && !(2..4).contains(&t.direction) {
            t.direction ^= 1;
            self.mirrored_transition = !self.mirrored_transition;
        }
        // An object that has changed sides also moves the other way.
        for e in &mut self.effects {
            if let Some(path) = Effect::mirrored(&e.path) {
                e.path = path;
            }
            if e.has_side() && e.direction < 2 {
                e.direction ^= 1;
            }
        }
        self.mirrored_paths = !self.mirrored_paths;
    }

    pub(crate) fn bind(&mut self, elements: &[SlideElement]) {
        let ids: HashMap<u64, u64> = elements
            .iter()
            .filter_map(|el| Some((el.origin.get()?.number.parse().ok()?, el.id)))
            .collect();
        self.remap(&ids);
    }
    pub(crate) fn remap(&mut self, ids: &HashMap<u64, u64>) {
        self.effects.retain_mut(|e| e.remap(ids));
        self.zooms.retain_mut(|z| {
            let Some(id) = ids.get(&z.object) else {
                return false;
            };
            z.object = *id;
            true
        });
    }
    pub fn hides_posters(&self) -> bool {
        !self.hidden_posters.is_empty()
    }
    pub fn frame(&self, page: &crate::Slide, step: usize) -> crate::Slide {
        self.sample(page, &vec![Some(1.); step.min(self.effects.len())])
    }
}
impl Deck {
    pub fn motion(&self, i: usize) -> Motion {
        let read = || {
            let DeckSource::Pptx(src) = &self.inner.source else {
                return None;
            };
            let doc = parse(src.parts(), src.slides.get(i)?.as_ref()?).ok()?;
            let mut motion = read_motion(doc.root_element());
            motion.zooms = super::zoom::read(doc.root_element(), src.parts());
            Some(motion)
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
            "push" => PUSH,
            "cover" => COVER,
            "pull" => UNCOVER,
            "wipe" => 3,
            "split" => 4,
            "cut" => 5,
            "morph" => 6,
            "vortex" => 7,
            "prism" => 8,
            _ => 1,
        };
        let direction = match (plain(n, "dir"), plain(n, "orient")) {
            ("r", _) | ("out", "horz") => 1,
            ("u", _) | ("in", "vert") => 2,
            ("d", _) | ("out", "vert") => 3,
            (corner, _) if matches!(kind, COVER | UNCOVER) => DIRECTIONS
                .iter()
                .position(|v| *v == corner)
                .unwrap_or_default()
                as u8,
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
    out.effects = read_effects(timing, &mut out.hidden_posters)
        .into_iter()
        .map(|(effect, _)| effect)
        .collect();
    out
}

/// Keep the owning XML node with each effect through deduplication and pane
/// ordering. Multiple effects can have the same shape and even the same preset.
fn read_effects<'a>(timing: N<'a>, hidden_posters: &mut Vec<u64>) -> Vec<(Effect, N<'a>)> {
    let mut effects = Vec::new();
    let mut last = None;
    let builds: HashMap<_, _> = timing
        .child("bldLst")
        .children()
        .filter(|n| n.tag() == "bldP")
        .map(|n| ((plain(n, "spid"), plain(n, "grpId")), plain(n, "build")))
        .collect();
    let mut order = Vec::new();
    for target in timing
        .descendants()
        .filter(|n| n.tag() == "spTgt")
        .take(4096)
    {
        if let Some(node) = target.ancestors().find(|n| n.tag() == "cMediaNode") {
            if matches!(node.a("showWhenStopped"), "0" | "false")
                && let Ok(id) = target.a("spid").parse()
            {
                hidden_posters.push(id);
            }
            continue;
        }
        if target
            .ancestors()
            .any(|n| matches!(n.tag(), "cond" | "cmd"))
        {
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
        let path = node
            .descendants()
            .take(128)
            .find(|n| n.tag() == "animMotion")
            .map(|n| plain(n, "path"))
            .filter(|p| p.len() <= 4096)
            .unwrap_or_default();
        let phase = match plain(node, "presetClass") {
            "path" | "emph" => 1,
            "exit" => 2,
            _ if plain(behavior, "transition") == "out" => 2,
            _ => 0,
        };
        let start = match plain(node, "nodeType") {
            "withEffect" => 1,
            "afterEffect" => 2,
            _ => 0,
        };
        let kind = match (plain(node, "presetID"), phase) {
            _ if !path.is_empty() => Effect::PATH,
            ("8", 1) => Effect::SPIN,
            ("6", 1) => Effect::GROW,
            ("32", 1) => Effect::TEETER,
            ("26", 1) => 1,
            ("16", 0 | 2) => Effect::SPLIT,
            ("1", _) => 0,
            ("10", _) => 1,
            ("2", _) => 2,
            ("22", _) => 3,
            ("23", _) => 4,
            _ => match behavior.tag() {
                "set" => 0,
                "animMotion" => 2,
                "animScale" => 4,
                _ if plain(behavior, "filter").starts_with("wipe") => 3,
                _ if phase != 1 && plain(behavior, "filter").starts_with("barn") => Effect::SPLIT,
                _ => 1,
            },
        };
        let direction = match (kind, plain(node, "presetSubtype")) {
            _ if phase == 1 => 0,
            // The corners go with their upper or lower side.
            (2 | 3, "2") => 1,
            (2 | 3, "1" | "3" | "9") => 2,
            (2 | 3, "4" | "6" | "12") => 3,
            (Effect::SPLIT, "37") => 1,
            (Effect::SPLIT, "26") => 2,
            (Effect::SPLIT, "42") => 3,
            _ => 0,
        };
        let ms = node
            .descendants()
            .take(128)
            .filter(|n| n.tag() == "cTn")
            .filter_map(|n| plain(n, "dur").parse::<u32>().ok())
            .max()
            .unwrap_or(500)
            .clamp(1, 60000);
        let trigger = target
            .ancestors()
            .filter(|p| p.tag() == "cTn")
            .find_map(|parent| {
                let start = parent.child("stCondLst");
                start
                    .children()
                    .filter(|n| n.tag() == "cond" && plain(*n, "evt") == "onClick")
                    .find_map(|n| plain(n.child("tgtEl").child("spTgt"), "spid").parse().ok())
            });
        let delay = plain(node.child("stCondLst").child("cond"), "delay")
            .parse::<u32>()
            .unwrap_or(0)
            .min(60000);
        let group = plain(node, "grpId");
        let build = builds.get(&(plain(target, "spid"), group));
        let delivery = match plain(node.child("iterate"), "type") {
            "wd" | "lt" => 2,
            "el" if node.child("iterate").is_element() => 1,
            _ if build == Some(&"p") || target.child("txEl").child("pRg").is_element() => 1,
            _ => 0,
        };
        let mut effect = Effect {
            target: id,
            kind,
            phase,
            start,
            ms,
            delay,
            trigger,
            delivery,
            path: path.to_owned(),
            direction,
        };
        if effect.kind == Effect::PATH {
            effect.phase = 1;
            effect.delivery = 0;
            if effect.points().is_none() {
                effect.path.clear();
                effect.kind = 2;
            }
        }
        order.push(group.parse::<usize>().ok());
        effects.push((effect, node));
        if effects.len() == 1024 {
            break;
        }
    }
    // Interactive sequences live outside mainSeq. Our group numbers retain
    // the pane order across that split without reordering foreign builds.
    if order.iter().all(Option::is_some) && order.contains(&Some(0)) {
        let mut indexed: Vec<_> = order.into_iter().zip(effects.iter()).collect();
        indexed.sort_by_key(|(g, _)| *g);
        if indexed.iter().enumerate().all(|(i, (g, _))| *g == Some(i)) {
            return indexed.into_iter().map(|(_, e)| e.clone()).collect();
        }
    }
    effects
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
    let d = DIRECTIONS[t.direction as usize];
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
        6 => r#"<p159:morph option="byObject"/>"#.into(),
        7 => format!(r#"<p14:vortex dir="{d}"/>"#),
        8 => format!(r#"<p14:prism dir="{d}"/>"#),
        COVER => format!(r#"<p:cover dir="{d}"/>"#),
        UNCOVER => format!(r#"<p:pull dir="{d}"/>"#),
        _ => "<p:fade/>".into(),
    };
    let speed = if t.ms < 750 {
        "fast"
    } else if t.ms < 1250 {
        "med"
    } else {
        "slow"
    };
    if matches!(t.kind, 6..=8) {
        let requires = if t.kind == 6 { "p159" } else { "p14" };
        return format!(
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" xmlns:p159="http://schemas.microsoft.com/office/powerpoint/2015/09/main"><mc:Choice Requires="{requires}"><p:transition spd="{speed}" p14:dur="{}"{time}>{effect}</p:transition></mc:Choice><mc:Fallback><p:transition spd="{speed}"{time}><p:fade/></p:transition></mc:Fallback></mc:AlternateContent>"#,
            t.ms
        );
    }
    format!(
        r#"<p:transition xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="p14" spd="{speed}" p14:dur="{}"{time}>{effect}</p:transition>"#,
        t.ms
    )
}
/// The step of an effect, and how many numbers it took.
fn action(
    e: &Effect,
    id: u32,
    n: usize,
    group: usize,
    el: &SlideElement,
    condition: &str,
    builds: &mut String,
) -> (String, usize) {
    let path = e.kind == Effect::PATH;
    let class = if path {
        "path"
    } else {
        ["entr", "emph", "exit"][e.phase as usize]
    };
    let start = ["clickEffect", "withEffect", "afterEffect"][e.start as usize];
    let side = e.direction as usize;
    let (preset, subtype) = match (e.phase, e.kind) {
        (_, Effect::PATH) => (0, 0),
        (_, Effect::SPIN) => (8, 0),
        (_, Effect::GROW) => (6, 0),
        (_, Effect::TEETER) => (32, 0),
        (1, _) => (26, 0),
        (_, 0) => (1, 0),
        (_, 1) => (10, 0),
        (_, 2) => (2, [8, 2, 1, 4][side]),
        (_, 3) => (22, [8, 2, 1, 4][side]),
        (_, 4) => (23, 16),
        _ => (16, [21, 37, 26, 42][side]),
    };
    let dir = if e.phase == 2 { "out" } else { "in" };
    let mut iterate = String::new();
    let mut target = String::new();
    let mut ms = e.ms;
    if let crate::edit::ElementKind::Shape { paragraphs, .. } = &el.kind
        && e.delivery != 0
        && !paragraphs.is_empty()
    {
        let last = paragraphs.len() - 1;
        let (build, unit, count) = if e.delivery == 2 {
            (
                "allAtOnce",
                "wd",
                paragraphs
                    .iter()
                    .map(|p| p.plain_text().split_whitespace().count())
                    .sum::<usize>(),
            )
        } else {
            ("p", "el", paragraphs.len())
        };
        ms = (ms / count.max(1) as u32).max(1);
        builds.push_str(&format!(
            r#"<p:bldP spid="{id}" grpId="{group}" build="{build}" animBg="1"/>"#
        ));
        target = format!(r#"<p:txEl><p:pRg st="0" end="{last}"/></p:txEl>"#);
        iterate = format!(r#"<p:iterate type="{unit}"><p:tmAbs val="{ms}"/></p:iterate>"#);
    }
    let attrs = if path {
        "<p:attrNameLst><p:attrName>ppt_x</p:attrName><p:attrName>ppt_y</p:attrName></p:attrNameLst>"
    } else if matches!(e.kind, Effect::SPIN | Effect::TEETER) {
        "<p:attrNameLst><p:attrName>r</p:attrName></p:attrNameLst>"
    } else if e.kind == 0 && e.phase != 1 {
        "<p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst>"
    } else {
        ""
    };
    let reverse = if e.phase == 1 && e.kind < Effect::PATH {
        ms = ms.div_ceil(2);
        r#" autoRev="1""#
    } else {
        ""
    };
    let target =
        format!(r#"<p:tgtEl><p:spTgt spid="{id}">{target}</p:spTgt></p:tgtEl>{attrs}</p:cBhvr>"#);
    let bhvr = format!(
        r#"<p:cBhvr><p:cTn id="{}" dur="{ms}" fill="hold"{reverse}/>{target}"#,
        n + 1
    );
    let mut used = 2;
    let behavior = if path {
        format!(
            r#"<p:animMotion origin="layout" path="{}" pathEditMode="relative">{bhvr}</p:animMotion>"#,
            super::patch::escape_attr(&e.path)
        )
    } else if e.kind == Effect::SPIN {
        format!(r#"<p:animRot by="21600000">{bhvr}</p:animRot>"#)
    } else if e.kind == Effect::GROW {
        format!(r#"<p:animScale>{bhvr}<p:by x="150000" y="150000"/></p:animScale>"#)
    } else if e.kind == Effect::TEETER {
        // Two degrees to one side, then across and back, and upright again.
        let part = (ms / 5).max(1);
        used = 6;
        [120000, -240000, 240000, -240000, 120000]
            .into_iter()
            .enumerate()
            .map(|(i, by)| {
                format!(
                    r#"<p:animRot by="{by}"><p:cBhvr><p:cTn id="{}" dur="{part}" fill="hold"><p:stCondLst><p:cond delay="{}"/></p:stCondLst></p:cTn>{target}</p:animRot>"#,
                    n + 1 + i,
                    part * i as u32
                )
            })
            .collect()
    } else if e.phase == 1 {
        format!(r#"<p:animScale>{bhvr}<p:by x="115000" y="115000"/></p:animScale>"#)
    } else if e.kind == 0 {
        let value = if e.phase == 2 { "hidden" } else { "visible" };
        format!(r#"<p:set>{bhvr}<p:to><p:strVal val="{value}"/></p:to></p:set>"#)
    } else {
        let filter = match e.kind {
            2 => [
                "slide(fromLeft)",
                "slide(fromRight)",
                "slide(fromTop)",
                "slide(fromBottom)",
            ][side],
            3 => ["wipe(left)", "wipe(right)", "wipe(up)", "wipe(down)"][side],
            4 => "zoom(in)",
            Effect::SPLIT => [
                "barn(inVertical)",
                "barn(outVertical)",
                "barn(inHorizontal)",
                "barn(outHorizontal)",
            ][side],
            _ => "fade",
        };
        format!(r#"<p:animEffect transition="{dir}" filter="{filter}">{bhvr}</p:animEffect>"#)
    };
    let xml = format!(
        r#"<p:par><p:cTn id="{n}" dur="{}" presetID="{preset}" presetClass="{class}" presetSubtype="{subtype}" grpId="{group}" nodeType="{start}" fill="hold"><p:stCondLst>{condition}</p:stCondLst>{iterate}<p:childTnLst>{behavior}</p:childTnLst></p:cTn></p:par>"#,
        e.ms
    );
    (xml, used)
}

pub(super) fn effects_xml(slide: &EditableSlide, numbers: &HashMap<u64, String>) -> String {
    let objects: HashMap<_, _> = slide
        .elements
        .iter()
        .filter_map(|el| {
            let id = numbers
                .get(&el.id)
                .or_else(|| el.origin.get().map(|o| &o.number))?
                .parse::<u32>()
                .ok()?;
            Some((el.id, (id, el)))
        })
        .collect();
    let mut sequences: std::collections::BTreeMap<_, Vec<_>> = std::collections::BTreeMap::new();
    let valid = slide.motion.effects.iter().filter_map(|e| {
        let &(id, el) = objects.get(&e.target)?;
        let trigger = match e.trigger {
            Some(target) => Some(objects.get(&target)?.0),
            None => None,
        };
        Some((trigger, e, id, el))
    });
    for (group, (trigger, e, id, el)) in valid.enumerate() {
        sequences
            .entry(trigger)
            .or_default()
            .push((e, id, el, group));
    }
    if sequences.is_empty() {
        return String::new();
    }
    let mut body = String::new();
    let mut builds = String::new();
    let mut next = 2;
    for (trigger, effects) in sequences {
        let seq = next;
        next += 1;
        let (props, first, last) = if let Some(spid) = trigger {
            let click = format!(
                r#"<p:cond evt="onClick" delay="0"><p:tgtEl><p:spTgt spid="{spid}"/></p:tgtEl></p:cond>"#
            );
            (
                r#"restart="whenNotActive" fill="hold" evtFilter="cancelBubble" nodeType="interactiveSeq""#,
                format!(
                    r#"<p:stCondLst>{click}</p:stCondLst><p:endSync evt="end" delay="0"><p:rtn val="all"/></p:endSync>"#
                ),
                format!("<p:nextCondLst>{click}</p:nextCondLst>"),
            )
        } else {
            (r#"dur="indefinite" nodeType="mainSeq""#,String::new(),
             r#"<p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst>"#.into())
        };
        body.push_str(&format!(
            r#"<p:seq concurrent="1" nextAc="seek"><p:cTn id="{seq}" {props}>{first}<p:childTnLst>"#
        ));
        let mut previous = None;
        for (e, id, el, group) in effects {
            let new_group = previous.is_none() || e.start == 0;
            if new_group {
                if previous.is_some() {
                    body.push_str("</p:childTnLst></p:cTn></p:par>");
                }
                let wait = if e.start == 0 && (trigger.is_none() || previous.is_some()) {
                    "indefinite"
                } else {
                    "0"
                };
                body.push_str(&format!(r#"<p:par><p:cTn id="{next}" fill="hold"><p:stCondLst><p:cond delay="{wait}"/></p:stCondLst><p:childTnLst>"#));
                next += 1;
            }
            let delay = e.delay;
            let condition = if let Some(prev) = previous.filter(|_| !new_group) {
                let evt = if e.start == 1 { "onBegin" } else { "onEnd" };
                format!(r#"<p:cond evt="{evt}" delay="{delay}"><p:tn val="{prev}"/></p:cond>"#)
            } else {
                format!(r#"<p:cond delay="{delay}"/>"#)
            };
            let (step, used) = action(e, id, next, group, el, &condition, &mut builds);
            body.push_str(&step);
            previous = Some(next);
            next += used;
        }
        body.push_str(&format!(
            "</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn>{last}</p:seq>"
        ));
    }
    if !builds.is_empty() {
        builds = format!("<p:bldLst>{builds}</p:bldLst>");
    }
    format!(
        r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst>{body}</p:childTnLst></p:cTn></p:par></p:tnLst>{builds}</p:timing>"#
    )
}

/// Only replacement of an existing tree risks losing imported animations.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TimingChange {
    Kept,
    Added,
    Rebuilt,
}

pub(super) fn patch_motion(
    patch: &mut Patch,
    root: N,
    slide: &EditableSlide,
    numbers: &HashMap<u64, String>,
) -> TimingChange {
    if slide.motion.changed_transition {
        let xml = transition_xml(slide);
        let mut nodes = transitions(root).peekable();
        if nodes.peek().is_none() {
            patch.insert(root, &["timing", "extLst"], &xml);
        }
        let mut replaced = None;
        for n in nodes {
            let container = n
                .ancestors()
                .nth(2)
                .filter(|c| c.tag() == "AlternateContent")
                .unwrap_or(n);
            if replaced == Some(container) {
                continue;
            }
            replaced = Some(container);
            // Sound and mouse advance are independent of the visual choice.
            let mut replacement = xml.clone();
            let sound = n.child("sndAc");
            let keep_click = matches!(plain(n, "advClick"), "0" | "false" | "off");
            if replacement.is_empty() && (sound.is_element() || keep_click) {
                replacement = "<p:transition></p:transition>".into();
            }
            if keep_click {
                replacement = replacement.replace("<p:transition", r#"<p:transition advClick="0""#);
            }
            if sound.is_element() {
                let raw = &n.document().input_text()[sound.range()];
                replacement =
                    replacement.replace("</p:transition>", &format!("{raw}</p:transition>"));
            }
            patch.replace(container.range(), replacement);
        }
    } else {
        timing(patch, root, slide.advance_ms);
        if slide.motion.mirrored_transition {
            // Preserve imported variants, sound and alternate content in place.
            for effect in transitions(root).flat_map(|t| t.children()).filter(|n| {
                matches!(
                    n.tag(),
                    "push" | "wipe" | "cover" | "pull" | "vortex" | "prism"
                )
            }) {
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
        let timings: Vec<_> = super::timing::trees(root).collect();
        let ids: HashMap<u64, u64> = slide
            .elements
            .iter()
            .filter_map(|el| {
                let number = numbers
                    .get(&el.id)
                    .or_else(|| el.origin.get().map(|o| &o.number))?;
                Some((number.parse().ok()?, el.id))
            })
            .collect();
        let preserved = timings.iter().all(|&timing| {
            let mut original = read_effects(timing, &mut Vec::new());
            original.retain_mut(|(e, _)| e.remap(&ids));
            super::timing::retime(patch, original, &slide.motion.effects)
        });
        crate::diagnostics::Event::TimingEdit {
            trees: timings.len(),
            effects: slide.motion.effects.len(),
            rebuilt: !preserved,
        }
        .record();
        if timings.is_empty() {
            patch.insert(root, &["extLst"], &effects_xml(slide, numbers));
            return TimingChange::Added;
        }
        if !preserved {
            // Whole-tree replacements supersede any proposed attribute edits.
            let xml = effects_xml(slide, numbers);
            for timing in timings {
                patch.replace(timing.range(), xml.clone());
            }
            return TimingChange::Rebuilt;
        }
    }
    if slide.motion.mirrored_paths {
        // Preserve the imported timing tree, with its unsupported effects.
        for n in root.descendants().filter(|n| n.tag() == "animMotion") {
            if let Some(path) = Effect::mirrored(plain(n, "path")) {
                patch.attr(n, "path", Some(&path));
            }
            for point in n.children() {
                if let Ok(x) = plain(point, "x").parse::<f64>() {
                    patch.attr(point, "x", Some(&(0. - x).to_string()));
                }
            }
        }
        for step in super::timing::trees(root).flat_map(|n| n.descendants()) {
            mirror_side(patch, step);
        }
    }
    TimingChange::Kept
}

/// A fly or wipe from the left is from the right on the mirrored slide. Everything else
/// of the step stays.
fn mirror_side(patch: &mut Patch, step: N) {
    if step.tag() != "cTn"
        || !matches!(plain(step, "presetClass"), "entr" | "exit")
        || !matches!(plain(step, "presetID"), "2" | "22")
    {
        return;
    }
    let turned = match plain(step, "presetSubtype") {
        // Without a side it is from the left.
        "" | "0" | "8" => "2",
        "2" => "8",
        "9" => "3",
        "3" => "9",
        "12" => "6",
        "6" => "12",
        _ => return,
    };
    patch.attr(step, "presetSubtype", Some(turned));
    for n in step.descendants().take(256) {
        let (key, turned) = match (n.tag(), plain(n, "filter"), plain(n, "val")) {
            ("animEffect", "wipe(left)", _) => ("filter", "wipe(right)"),
            ("animEffect", "wipe(right)", _) => ("filter", "wipe(left)"),
            ("animEffect", "slide(fromLeft)", _) => ("filter", "slide(fromRight)"),
            ("animEffect", "slide(fromRight)", _) => ("filter", "slide(fromLeft)"),
            ("strVal", _, "0-#ppt_w/2") => ("val", "1+#ppt_w/2"),
            ("strVal", _, "1+#ppt_w/2") => ("val", "0-#ppt_w/2"),
            _ => continue,
        };
        patch.attr(n, key, Some(turned));
    }
}
