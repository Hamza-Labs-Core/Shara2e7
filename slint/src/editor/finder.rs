// SPDX-License-Identifier: MPL-2.0
//! Find and replace in the window: which place is on show, and the marks on
//! the slide.
use super::*;
use shara2e7_core::{
    Slide,
    edit::{Found, Spot},
    find::{Find, Source},
};
use slint::{Model, ModelRc, VecModel};

pub(super) struct Finder {
    find: Find,
    found: Vec<Found>,
    /// The edits `found` belongs to.
    revision: Option<(bool, u64)>,
    at: Option<usize>,
    /// The place was just shown: select it in the notes.
    fresh: bool,
}

/// What to mark on the slide that is drawn next.
pub(super) struct Marking {
    find: Find,
    /// The text around the current place, where it starts, and how many of
    /// the same follow on the slide.
    current: Option<(String, usize, usize)>,
    rendered: Option<usize>,
    region: Option<Box2>,
}

impl Marking {
    /// The boxes on a drawn slide, and whether they are the current place.
    pub fn areas(&self, slide: &Slide) -> Vec<(Box2, bool)> {
        if let Some(b) = self.region {
            return vec![(b, true)];
        }
        let marks = slide.marks(&self.find);
        let current = self.rendered.or_else(|| {
            self.current.as_ref().and_then(|(text, start, after)| {
                let same = marks.iter().enumerate().rev();
                same.filter(|(_, mark)| *mark.text == **text && mark.start == *start)
                    .nth(*after)
                    .map(|(i, _)| i)
            })
        });
        marks
            .into_iter()
            .enumerate()
            .flat_map(|(i, mark)| {
                let now = Some(i) == current;
                mark.areas.into_iter().map(move |area| (area, now))
            })
            .collect()
    }
}

/// Show the boxes over the slide.
pub(super) fn show(ui: &EditorWindow, areas: Vec<(Box2, bool)>) {
    if areas.is_empty() && ui.get_marks().row_count() == 0 {
        return;
    }
    let marks: Vec<_> = areas
        .into_iter()
        .map(|(b, current)| crate::FoundMark {
            left: b.x,
            top: b.y,
            w: b.w,
            h: b.h,
            current,
        })
        .collect();
    ui.set_marks(ModelRc::new(VecModel::from(marks)));
}

impl State {
    /// Look again after an edit. The place on show stays, or the next one
    /// takes its turn.
    pub(super) fn look(&mut self) {
        let revision = (self.reading(), self.deck.revision());
        let Some(finder) = &mut self.finder else {
            return;
        };
        if finder.revision == Some(revision) {
            return;
        }
        let before = finder.at.and_then(|at| finder.found.get(at)).cloned();
        finder.found = match &self.original {
            Some(original) if revision.0 => original.deck.find(&finder.find),
            _ => self.deck.find(&finder.find),
        };
        finder.revision = Some(revision);
        finder.at = before.and_then(|before| finder.found.iter().position(|f| *f == before));
    }

    fn start_finding(&mut self, find: Find) {
        let from = match &self.finder {
            Some(finder) if finder.at.is_some() => finder.at.map(|at| finder.found[at].clone()),
            _ => None,
        };
        self.finder = Some(Finder {
            find,
            found: vec![],
            revision: None,
            at: None,
            fresh: false,
        });
        self.look();
        // While typing, the place stays the same as long as it fits.
        let index = self.index;
        let found = &self.finder.as_ref().unwrap().found;
        let same = |f: &&Found| {
            from.as_ref().is_some_and(|from| {
                (f.slide, f.spot, f.paragraph, f.range.start)
                    == (from.slide, from.spot, from.paragraph, from.range.start)
            })
        };
        let next = found
            .iter()
            .position(|f| same(&f))
            .or_else(|| found.iter().position(|f| f.slide >= index))
            .or((!found.is_empty()).then_some(0));
        if let Some(next) = next {
            self.go(next);
        }
    }

    fn seek(&mut self, by: isize) {
        self.look();
        let Some(finder) = &self.finder else { return };
        let count = finder.found.len();
        if count == 0 {
            return;
        }
        let index = self.index;
        let next = match finder.at {
            // After turning to another slide, go on from there.
            Some(at) if finder.found[at].slide == index => {
                (at as isize + by).rem_euclid(count as isize) as usize
            }
            _ if by > 0 => {
                let next = finder.found.iter().position(|f| f.slide >= index);
                next.unwrap_or(0)
            }
            _ => {
                let last = finder.found.iter().rposition(|f| f.slide <= index);
                last.unwrap_or(count - 1)
            }
        };
        self.go(next);
    }

    /// Show a place: its slide, with its object selected.
    fn go(&mut self, at: usize) {
        let Some(finder) = &mut self.finder else {
            return;
        };
        finder.at = Some(at);
        finder.fresh = true;
        let Found { slide, spot, .. } = finder.found[at];
        if slide != self.index {
            self.select_slide(slide);
        }
        match spot {
            Spot::Shape(id) | Spot::ReadOnly(id, _) => self.choose(vec![id]),
            Spot::Cell(id, row, column) => {
                self.choose(vec![id]);
                self.cell = (row, column);
            }
            Spot::Notes | Spot::Rendered(_) => self.choose(vec![]),
        }
    }

    fn replace(&mut self, ui: &EditorWindow, with: &str) -> Result<()> {
        self.look();
        let Some(finder) = &self.finder else {
            return Ok(());
        };
        // The first press shows what will be replaced.
        let Some(at) = finder.at.filter(|at| finder.found[*at].slide == self.index) else {
            self.seek(1);
            return Ok(());
        };
        let place = finder.found[at].clone();
        if matches!(place.spot, Spot::ReadOnly(..)) {
            self.seek(1);
            ui.set_skipped(1);
            ui.set_replaced(0);
            return Ok(());
        }
        self.deck.replace(&finder.find, &place, with)?;
        ui.set_replaced(1);
        self.look();
        // Go on behind the new text, also when it has the old one in it.
        let finder = self.finder.as_ref().unwrap();
        let end = place.range.start + with.len();
        let order = |f: &Found| {
            (f.slide, f.spot, f.paragraph) == (place.slide, place.spot, place.paragraph)
        };
        let same = finder.found.iter().position(order);
        let next = match same {
            Some(first) => {
                let here = finder.found[first..].iter().take_while(|f| order(f));
                first + here.filter(|f| f.range.start < end).count()
            }
            // Nothing left in this text: the places before it did not change.
            None => at.min(finder.found.len()),
        };
        let count = finder.found.len();
        if count > 0 {
            self.go(next % count);
        }
        Ok(())
    }

    /// What to mark on the slide on show.
    pub(super) fn marking(&self) -> Option<Marking> {
        let finder = self.finder.as_ref()?;
        let here = |f: &&Found| f.slide == self.index && f.spot != Spot::Notes;
        if !finder.found.iter().any(|f| here(&f)) {
            return None;
        }
        let current = finder.at.and_then(|at| {
            let now = finder.found.get(at).filter(here)?;
            if matches!(now.spot, Spot::ReadOnly(..) | Spot::Rendered(_)) {
                return None;
            }
            let text = self.deck.text_around(now)?;
            let after = finder.found[at + 1..]
                .iter()
                .take_while(here)
                .filter(|f| {
                    !matches!(f.spot, Spot::ReadOnly(..))
                        && f.range.start == now.range.start
                        && self.deck.text_around(f).is_some_and(|other| other == text)
                })
                .count();
            Some((text, now.range.start, after))
        });
        let region = finder
            .at
            .and_then(|at| finder.found.get(at))
            .filter(here)
            .and_then(|f| self.deck.read_only_area(f));
        let rendered = finder
            .at
            .and_then(|at| finder.found.get(at))
            .filter(here)
            .and_then(|now| match now.spot {
                Spot::Rendered(index) => Some(index),
                _ => None,
            });
        Some(Marking {
            rendered,
            region,
            find: finder.find.clone(),
            current,
        })
    }

    pub(super) fn sync_finder(&mut self, ui: &EditorWindow) {
        self.look();
        let index = self.index;
        let (count, at, notes) = match &self.finder {
            Some(finder) => {
                let now = finder.at.and_then(|at| finder.found.get(at));
                (
                    finder.found.len(),
                    now.and(finder.at).map_or(0, |at| at + 1),
                    now.filter(|f| f.spot == Spot::Notes && f.slide == index)
                        .map(|f| f.range.clone()),
                )
            }
            None => (0, 0, None),
        };
        let source = self
            .finder
            .as_ref()
            .and_then(|f| f.at.and_then(|at| f.found.get(at)))
            .filter(|f| f.slide == index)
            .map(|f| f.spot);
        ui.set_found_source(match source {
            Some(Spot::ReadOnly(_, Source::Chart)) => 1,
            Some(Spot::ReadOnly(_, Source::SmartArt)) => 2,
            Some(Spot::ReadOnly(_, Source::Picture)) => 3,
            _ => 0,
        });
        ui.set_found_count(count as i32);
        ui.set_found_at(at as i32);
        ui.set_found_in_notes(notes.is_some());
        let fresh = self
            .finder
            .as_mut()
            .is_some_and(|f| std::mem::take(&mut f.fresh));
        if let Some(range) = notes.filter(|_| fresh) {
            ui.invoke_mark_notes(range.start as i32, range.end as i32);
        }
    }
}

fn wanted(ui: &EditorWindow, text: &str) -> Find {
    Find {
        text: text.into(),
        match_case: ui.get_find_case(),
        whole_words: ui.get_find_words(),
        exact: ui.get_find_exact(),
    }
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    macro_rules! bind {
        ($cb:ident, $writing:literal, |$s:ident, $ui:ident $(, $arg:ident)*| $body:expr) => {{
            let shared = state.clone();
            let weak = ui.as_weak();
            ui.$cb(move |$($arg),*| {
                let Some($ui) = weak.upgrade() else { return };
                if $ui.get_update_installing()
                    || ($writing && $ui.get_read_only())
                    || $ui.get_presenting()
                {
                    return;
                }
                if !$ui.get_read_only() && !$ui.invoke_flush() {
                    // The edit before failed and says so. Do not go on with a
                    // search that is no longer the one in the box.
                    shared.borrow_mut().finder = None;
                    $ui.set_found_count(0);
                    $ui.set_found_at(0);
                    $ui.set_found_in_notes(false);
                    $ui.set_found_source(0);
                    $ui.set_replaced(-1);
                    show(&$ui, vec![]);
                    return;
                }
                $ui.set_replaced(-1);
                $ui.set_skipped(0);
                update(&$ui, &shared, true, |$s| $body);
            });
        }};
    }
    bind!(on_find, false, |s, ui, text| {
        s.start_finding(wanted(&ui, &text));
        Ok(())
    });
    bind!(on_find_step, false, |s, ui, by| {
        if s.finder.is_some() {
            s.seek(by as isize);
        } else {
            s.start_finding(wanted(&ui, &ui.get_find_text()));
        }
        Ok(())
    });
    bind!(on_replace_one, true, |s, ui, with| s.replace(&ui, &with));
    bind!(on_replace_all, true, |s, ui, with| {
        s.look();
        let Some(finder) = &s.finder else {
            return Ok(());
        };
        let count = s.deck.replace_all(&finder.find, &with)?;
        ui.set_skipped(finder.found.len().saturating_sub(count) as i32);
        ui.set_replaced(count as i32);
        Ok(())
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_find_end(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut s = shared.borrow_mut();
        if s.finder.take().is_none() {
            return;
        }
        s.sync(&ui);
        drop(s);
        ui.set_replaced(-1);
        show(&ui, vec![]);
    });
}
