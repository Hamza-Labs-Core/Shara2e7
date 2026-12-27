// SPDX-License-Identifier: MPL-2.0
//! Animations follow the objects and paragraphs they are for. One whose text
//! can't be told apart from other text after an edit is taken away and named,
//! so that nothing else moves in its place.
use super::{package::plain, patch::Patch};
use crate::{Element, N, edit::TextParagraph, loss::LossKind};
use roxmltree::Node;
use std::collections::{HashMap, HashSet};

/// Where the paragraphs of an object went.
pub(super) struct Moved {
    /// The new places of each old paragraph. A paragraph that was split has
    /// more than one.
    to: Vec<Vec<usize>>,
    /// Old paragraphs that are gone, although their text may be in others.
    doubt: Vec<bool>,
    /// So many characters at the start of the text are as they were.
    same: usize,
}

impl Moved {
    pub(super) fn between(old: &[TextParagraph], new: &[TextParagraph]) -> Self {
        let to: Vec<Vec<usize>> = old
            .iter()
            .map(|was| {
                let at = was.origin.at();
                let now = new.iter().enumerate();
                now.filter(|(_, p)| at.is_some() && p.origin.at() == at)
                    .map(|(i, _)| i)
                    .collect()
            })
            .collect();
        // More lines than old ones that stay: some may be an old one retyped.
        let extra = new.len() > to.iter().filter(|to| !to.is_empty()).count();
        let doubt = old
            .iter()
            .zip(&to)
            .map(|(was, to)| {
                let elsewhere = || {
                    let mut runs = new.iter().flat_map(|p| &p.runs);
                    runs.any(|run| {
                        !run.text.is_empty()
                            && run.origin.at().is_some()
                            && was.runs.iter().any(|r| r.origin.at() == run.origin.at())
                    })
                };
                to.is_empty() && !was.plain_text().is_empty() && (extra || elsewhere())
            })
            .collect();
        let text = |paragraphs: &[TextParagraph]| {
            let lines: Vec<_> = paragraphs.iter().map(TextParagraph::plain_text).collect();
            lines.join("\n")
        };
        let same = text(old)
            .chars()
            .zip(text(new).chars())
            .take_while(|(a, b)| a == b)
            .count();
        Self { to, doubt, same }
    }

    fn follow(&self, range: N) -> Fate {
        let number = |name| plain(range, name).parse::<usize>().ok();
        let (Some(from), Some(to)) = (number("st"), number("end")) else {
            return Fate::Stays;
        };
        match range.tag() {
            "charRg" if to < self.same => Fate::Stays,
            "charRg" => Fate::Lost,
            "pRg" if from <= to && from < self.to.len() => {
                let old = from..to.saturating_add(1).min(self.to.len());
                let doubt = self.doubt[old.clone()].contains(&true);
                let mut places: Vec<usize> = self.to[old].iter().flatten().copied().collect();
                places.sort_unstable();
                match (places.first(), places.last()) {
                    (Some(&first), Some(&last)) if last - first + 1 == places.len() => {
                        Fate::Goes(first, last, doubt)
                    }
                    (None, _) if !doubt => Fate::Deleted,
                    _ => Fate::Lost,
                }
            }
            _ => Fate::Stays,
        }
    }
}

/// What a step is for: an object, ink, or a bookmark of a film or sound.
fn is_target(n: &N) -> bool {
    matches!(n.tag(), "spTgt" | "inkTgt" | "bmkTgt")
}

/// Whether one of these objects has an animation on its slide. A click on it
/// that only starts the steps of others is none.
pub(super) fn animated(slide: N, ids: &HashMap<&str, String>) -> bool {
    animation_targets(slide).any(|n| ids.contains_key(plain(n, "spid")))
}

pub(super) fn animation_targets<'a>(slide: N<'a>) -> impl Iterator<Item = N<'a>> {
    slide
        .children()
        .filter(|n| n.tag() != "cSld")
        .flat_map(|n| n.descendants())
        .filter(|n| n.tag() == "timing")
        .flat_map(|n| n.descendants())
        .filter(is_target)
        .filter(|n| !n.ancestors().any(|n| n.tag() == "cond"))
}

enum Fate {
    Stays,
    /// It is at these paragraphs now, and maybe not with all of its text.
    Goes(usize, usize, bool),
    /// Its text was deleted.
    Deleted,
    /// Nobody can say where its text is.
    Lost,
}

/// Fit the animations of a slide to what is on it now. Tells which of them
/// could not be matched with the text they were for.
/// `apart` has the numbers of groups whose objects are there without them.
pub(super) fn fit(
    root: N,
    moved: &HashMap<String, Moved>,
    apart: &HashSet<String>,
    patch: &mut Patch,
) -> Vec<(LossKind, String)> {
    let shapes: HashSet<&str> = root
        .child("cSld")
        .descendants()
        .filter(|n| n.tag() == "cNvPr")
        .map(|n| plain(n, "id"))
        .collect();
    let mut lost = vec![];
    // Newer effects are in a block with a version for older apps.
    let timings = root
        .children()
        .filter(|n| n.tag() != "cSld")
        .flat_map(|n| n.descendants())
        .filter(|n| n.tag() == "timing");
    for timing in timings {
        let mut gone = HashSet::new();
        for target in timing.descendants().filter(is_target) {
            let id = plain(target, "spid");
            if !shapes.contains(id) {
                gone.insert(target);
                if apart.contains(id) {
                    lost.push((LossKind::Animations, format!("group {id}")));
                }
                continue;
            }
            let Some(moved) = moved.get(id) else { continue };
            let Some(range) = target
                .children()
                .find(|n| n.tag() == "txEl")
                .and_then(|n| n.children().find(Node::is_element))
            else {
                continue;
            };
            let what = || format!("{id} {} {}", plain(range, "st"), plain(range, "end"));
            match moved.follow(range) {
                Fate::Stays => {}
                Fate::Goes(first, last, doubt) => {
                    for (name, value) in [("st", first), ("end", last)] {
                        let value = value.to_string();
                        if plain(range, name) != value {
                            patch.attr(range, name, Some(&value));
                        }
                    }
                    if doubt {
                        lost.push((LossKind::TextAnimations, what()));
                    }
                }
                Fate::Deleted => {
                    gone.insert(target);
                }
                Fate::Lost => {
                    gone.insert(target);
                    lost.push((LossKind::TextAnimations, what()));
                }
            }
        }
        // Steps that wait for a click on an object can't start without it.
        for wait in timing
            .descendants()
            .filter(|n| n.tag() == "seq" && plain(n.child("cTn"), "nodeType") == "interactiveSeq")
        {
            let targets = |tag: &str| -> Vec<N> {
                let list = wait.child("cTn").child(tag);
                list.descendants().filter(is_target).collect()
            };
            let (starts, steps) = (targets("stCondLst"), targets("childTnLst"));
            let started = starts.is_empty() || starts.iter().any(|n| !gone.contains(n));
            let shown = steps.iter().any(|n| !gone.contains(n));
            if started && (shown || steps.is_empty()) {
                continue;
            }
            if shown {
                let id = plain(wait.child("cTn"), "id");
                lost.push((LossKind::Animations, format!("trigger {id}")));
            }
            gone.extend(wait.descendants().filter(is_target));
        }
        if !gone.is_empty() {
            prune(timing, &gone, &shapes, patch);
        }
    }
    // A recorded show starts and stops films by their numbers.
    let recorded = root
        .child("extLst")
        .descendants()
        .filter(|n| n.tag() == "showEvtLst");
    for list in recorded {
        let events: Vec<N> = list.children().filter(Node::is_element).collect();
        let over = |n: &N| {
            let id = plain(*n, "objId");
            !id.is_empty() && !shapes.contains(id)
        };
        remove_from(list, &events, over, patch);
    }
    lost
}

/// Take these away from a list, or the whole list when nothing is left in it.
fn remove_from(list: N, items: &[N], over: impl Fn(&N) -> bool, patch: &mut Patch) {
    if !items.is_empty() && items.iter().all(&over) {
        let ext = list.parent().filter(|n| n.tag() == "ext");
        patch.remove(ext.unwrap_or(list));
    } else {
        for item in items.iter().filter(|n| over(n)) {
            patch.remove(*item);
        }
    }
}

/// Take away every step that is only for targets that are gone.
fn prune(timing: N, gone: &HashSet<N>, shapes: &HashSet<&str>, patch: &mut Patch) {
    // Some that are gone, and none that is here.
    let dead = |n: N| {
        let mut targets = n.descendants().filter(is_target).peekable();
        targets.peek().is_some() && targets.all(|n| gone.contains(&n))
    };
    if dead(timing) {
        patch.remove(timing);
        return;
    }
    let lists = timing
        .descendants()
        .filter(|n| matches!(n.tag(), "tnLst" | "childTnLst" | "subTnLst"));
    let mut ended: HashSet<&str> = HashSet::new();
    for list in lists {
        let steps: Vec<N> = list.children().filter(Node::is_element).collect();
        remove_from(list, &steps, |n| dead(*n), patch);
        let over = steps.into_iter().filter(|n| dead(*n));
        let inside = over.flat_map(|n| n.descendants());
        ended.extend(inside.filter(|n| n.tag() == "cTn").map(|n| plain(n, "id")));
    }
    // What is left does not wait for a step or an object that is gone.
    let waits = timing.descendants().filter(|n| {
        matches!(
            n.tag(),
            "stCondLst" | "endCondLst" | "prevCondLst" | "nextCondLst"
        )
    });
    for list in waits {
        let conditions: Vec<N> = list.children().filter(Node::is_element).collect();
        let over = |n: &N| {
            n.descendants()
                .any(|n| gone.contains(&n) || n.tag() == "tn" && ended.contains(plain(n, "val")))
        };
        remove_from(list, &conditions, over, patch);
    }
    for list in timing.children().filter(|n| n.tag() == "bldLst") {
        let over = |build: &N| {
            let id = plain(*build, "spid");
            if id.is_empty() {
                return false;
            }
            let group = plain(*build, "grpId");
            let mut targets = timing
                .descendants()
                .filter(|n| n.tag() == "cTn" && plain(*n, "grpId") == group)
                .flat_map(|n| n.descendants())
                .filter(|n| n.tag() == "spTgt" && plain(*n, "spid") == id)
                .peekable();
            !shapes.contains(id) || targets.peek().is_some() && targets.all(|n| gone.contains(&n))
        };
        let builds: Vec<N> = list.children().filter(Node::is_element).collect();
        if builds.iter().all(over) {
            patch.remove(list);
        } else {
            builds
                .into_iter()
                .filter(over)
                .for_each(|n| patch.remove(n));
        }
    }
}
