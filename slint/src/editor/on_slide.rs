// SPDX-License-Identifier: MPL-2.0
//! Writing in the text as the slide shows it. The text field above it only
//! gets the keys: the caret, the chosen letters and the pointer follow the
//! lines that were drawn.
use super::*;
use crate::{FoundMark, SlideCaret, Span};
use shara2e7_core::{
    edit::look_at,
    writing::{Spot, Unit, Written},
};
use slint::{Model, ModelRc, VecModel};
use std::{
    ops::Range,
    time::{Duration, Instant},
};

/// The lines of the text people write in, as long as nothing changes.
#[derive(Default)]
pub(super) struct Shown {
    /// The edits, the slide, the object, and whether the fonts are all there.
    of: Option<(u64, usize, u64, bool)>,
    written: Option<Rc<Written>>,
    /// Up and down go on from here: the caret, and how far from the left.
    way: Option<(usize, f32)>,
    /// Where an arrow left the caret. A place between two directions has two
    /// spots.
    stand: Option<Spot>,
    /// Whether the left arrow goes down from the caret, once it came to
    /// another row.
    left_down: Option<bool>,
    grab: Option<Grab>,
    /// What was typed is not what the field has: it gets the caret again.
    pub(super) moved: bool,
}

/// The pointer went down on the text.
struct Grab {
    when: Instant,
    x: f32,
    y: f32,
    unit: Unit,
    chosen: Range<usize>,
}

const TWICE: Duration = Duration::from_millis(500);
/// How far two presses of a double click are from each other, on the slide.
const BESIDE: f32 = 5.;
const NOWHERE: Span = Span { from: -1, to: -1 };

fn span(from: usize, to: usize) -> Span {
    match (i32::try_from(from), i32::try_from(to)) {
        (Ok(from), Ok(to)) => Span { from, to },
        _ => NOWHERE,
    }
}

/// Choose from what was pressed first to a place, by letters, words or lines.
fn reach(first: &Range<usize>, now: &Range<usize>) -> Span {
    if now.start < first.start {
        span(first.end, now.start)
    } else {
        span(first.start, now.end.max(first.end))
    }
}

impl State {
    /// The text people write in, when the slide shows it in a way they can
    /// write in.
    fn written_lines(&mut self) -> Option<Rc<Written>> {
        self.part.as_ref()?;
        let el = self.element().ok()?;
        let ElementKind::Shape { paragraphs, .. } = &el.kind else {
            return None;
        };
        let fonts = shara2e7_core::fonts_are_read();
        let of = Some((self.deck.revision(), self.index, el.id, fonts));
        if self.shown.of != of {
            let mut lines: Vec<_> = paragraphs.iter().map(TextParagraph::plain_text).collect();
            if lines.is_empty() {
                lines.push(String::new());
            }
            let only = self.deck.only(self.index, el.id);
            let slide = only.and_then(|deck| Ok(deck.to_deck()?.slide(0)));
            let written = slide.ok().flatten().and_then(|s| s.written(&lines));
            self.shown.of = of;
            self.shown.written = written.map(Rc::new);
            self.shown.way = None;
            self.shown.stand = None;
        }
        self.shown.written.clone()
    }

    /// Show the caret or the chosen letters on the slide.
    pub(super) fn show_on_slide(&mut self, ui: &EditorWindow) {
        let written = match ui.get_writing_in() {
            1 => self.written_lines(),
            _ => None,
        };
        let (Some(written), Some(part)) = (written, self.part.clone()) else {
            if ui.get_on_slide() {
                ui.set_on_slide(false);
                ui.set_chosen_areas(ModelRc::default());
            }
            return;
        };
        let areas: Vec<_> = written
            .areas(&part)
            .into_iter()
            .map(|b| FoundMark {
                left: b.x,
                top: b.y,
                w: b.w,
                h: b.h,
                current: false,
            })
            .collect();
        let was = ui.get_chosen_areas();
        if !was.iter().eq(areas.iter().cloned()) {
            ui.set_chosen_areas(ModelRc::new(VecModel::from(areas)));
        }
        let at = usize::try_from(ui.get_part_to()).unwrap_or(part.end);
        let stand = self.shown.stand.filter(|spot| spot.at == at);
        self.shown.stand = stand;
        let caret = stand.map_or_else(|| written.caret(at), |spot| written.caret_in(spot));
        let look = self.next.clone();
        let look = look.or_else(|| look_at(self.first_text()?, at));
        let highlight = look.as_ref().and_then(|run| run.highlight);
        let [r, g, b, _] = look.map_or([8, 8, 8, 255], |run| run.color);
        let behind = highlight.or_else(|| self.behind(caret.center()));
        let paper = crate::dark::paper(ui.get_dark_page());
        let [nr, ng, nb] = crate::dark::on_page(paper, [r, g, b], behind);
        ui.set_slide_caret(SlideCaret {
            left: caret.x,
            top: caret.y,
            w: caret.w,
            h: caret.h,
            ink: Color::from_rgb_u8(r, g, b),
            night: Color::from_rgb_u8(nr, ng, nb),
        });
        ui.set_on_slide(true);
    }

    /// The fill below the text people write in: of its own shape, or else of
    /// one under it.
    fn behind(&self, (x, y): (f32, f32)) -> Option<[u8; 4]> {
        let own = self.element().ok()?.id;
        let elements = &self.current().elements;
        let count = elements.iter().position(|el| el.id == own)? + 1;
        elements[..count].iter().rev().find_map(|el| {
            let b = el.bounds;
            let over = x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h;
            match &el.kind {
                ElementKind::Shape { fill, .. } if over => fill.filter(|c| c[3] >= 128),
                _ => None,
            }
        })
    }

    /// Where a key brings the caret: the start (0) or the end (1) of the line,
    /// the line above (2) or below (3), and the left (4) or right (5) end. The
    /// left arrow is 8 and the right one 9, with 2 more for a word and 4 more
    /// to choose letters on the way.
    fn along(&mut self, key: i32, at: usize, anchor: usize) -> Option<usize> {
        let written = self.written_lines()?;
        let way = self.shown.way.take();
        let stand = self.shown.stand.take().filter(|spot| spot.at == at);
        if key >= 8 {
            let left_down = stand.and(self.shown.left_down);
            let now = stand.unwrap_or_else(|| written.spot(at));
            let (right, word, choose) = (key & 1 != 0, key & 2 != 0, key & 4 != 0);
            let from = choose.then_some(anchor);
            let (to, left_down) = if word {
                written.beside_word(now, right, left_down, from)
            } else if choose || anchor == at {
                written.beside(now, right, left_down, from)
            } else {
                // It ends the selection on its side.
                (written.toward(now, written.spot(anchor), right), None)
            };
            self.shown.stand = Some(to);
            self.shown.left_down = left_down;
            return Some(to.at);
        }
        Some(match key {
            0 | 1 => written.edge(at, key == 1),
            2 | 3 => {
                let x = way.filter(|(caret, _)| *caret == at).map(|(_, x)| x);
                let x = x.or_else(|| stand.map(|spot| written.across(spot)));
                let (to, x) = written.step(at, key == 3, x);
                self.shown.way = Some((to, x));
                to
            }
            _ => written.edge(at, written.rtl(at) == (key == 4)),
        })
    }

    /// The pointer on the text: pressed (0), pressed with Shift (1), moved
    /// (2), or the second press of the click that starts the writing (3).
    fn point(&mut self, x: f32, y: f32, how: i32, anchor: i32) -> Span {
        let Some(written) = self.written_lines() else {
            return NOWHERE;
        };
        let spot = written.spot_near(x, y);
        let at = spot.at;
        self.shown.stand = None;
        self.shown.left_down = None;
        if how == 2 {
            let Some(grab) = &self.shown.grab else {
                return NOWHERE;
            };
            return reach(&grab.chosen, &written.around(at, grab.unit));
        }
        if how == 1 {
            let from = usize::try_from(anchor).unwrap_or(at);
            self.shown.stand = Some(spot);
            self.shown.grab = Some(Grab {
                when: Instant::now(),
                x,
                y,
                unit: Unit::Letter,
                chosen: from..from,
            });
            return span(from, at);
        }
        let before = self.shown.grab.take().filter(|grab| {
            grab.when.elapsed() < TWICE && (grab.x - x).abs() + (grab.y - y).abs() < BESIDE
        });
        let unit = match before.map(|grab| grab.unit) {
            _ if how == 3 => Unit::Word,
            None | Some(Unit::Line) => Unit::Letter,
            Some(Unit::Letter) => Unit::Word,
            Some(Unit::Word) => Unit::Line,
        };
        if unit == Unit::Letter {
            self.shown.stand = Some(spot);
        }
        // The words of a new text box are there to be replaced.
        let new = how == 3 && matches!(written.text(), "New text" | "نص جديد");
        let chosen = if new {
            0..written.text().len()
        } else {
            written.around(at, unit)
        };
        self.shown.grab = Some(Grab {
            when: Instant::now(),
            x,
            y,
            unit,
            chosen: chosen.clone(),
        });
        span(chosen.start, chosen.end)
    }
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_along(move |key, at| {
        let to = usize::try_from(at).ok().and_then(|at| {
            let ui = weak.upgrade()?;
            let anchor = usize::try_from(ui.get_part_from()).unwrap_or(at);
            let mut s = shared.borrow_mut();
            let to = s.along(key, at, anchor)?;
            // To the other side of the same place: the field tells nothing.
            if to == at {
                s.show_on_slide(&ui);
            }
            Some(to)
        });
        to.and_then(|to| i32::try_from(to).ok()).unwrap_or(-1)
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_write_at(move |x, y, how| {
        let anchor = weak.upgrade().map_or(-1, |ui| ui.get_part_from());
        shared.borrow_mut().point(x, y, how, anchor)
    });
}

#[test]
fn the_pointer_chooses_to_both_sides_of_what_it_pressed() {
    let ends = |span: Span| (span.from, span.to);
    assert_eq!(ends(reach(&(4..9), &(12..16))), (4, 16));
    assert_eq!(ends(reach(&(4..9), &(0..3))), (9, 0));
    assert_eq!(ends(reach(&(4..9), &(4..9))), (4, 9));
    assert_eq!(ends(reach(&(6..6), &(2..2))), (6, 2));
}
