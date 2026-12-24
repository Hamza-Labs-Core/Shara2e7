// SPDX-License-Identifier: MPL-2.0
//! What pulls an object while it is moved or resized: lines of the slide and
//! of the other objects, equal gaps, equal sizes, and the guides people put on
//! the slides themselves. The rules are those of Rosoom.
use super::*;
use crate::{GuideLine, Measure, Snap};
use shara2e7_core::edit::EditableSlide;
use slint::{Model, ModelRc, VecModel};

/// Start and length along one direction, and the same across it.
#[derive(Clone, Copy)]
struct Bar {
    at: f32,
    len: f32,
    side: f32,
    wide: f32,
}

impl Bar {
    fn of(b: Box2, down: bool) -> Self {
        let [at, len, side, wide] = if down {
            [b.y, b.h, b.x, b.w]
        } else {
            [b.x, b.w, b.y, b.h]
        };
        Self {
            at,
            len,
            side,
            wide,
        }
    }

    fn end(self) -> f32 {
        self.at + self.len
    }

    fn beside(self, o: Self) -> bool {
        self.side < o.side + o.wide && o.side < self.side + self.wide
    }

    fn stops(self) -> [f32; 3] {
        [self.at, self.at + self.len / 2., self.end()]
    }
}

/// The neighbours in the row of an object: two before it and two after it.
struct Row {
    before: Option<Bar>,
    further_before: Option<Bar>,
    after: Option<Bar>,
    further_after: Option<Bar>,
}

impl Row {
    /// `row` has the objects that are beside `b`.
    fn of(b: Bar, row: &[Bar]) -> Self {
        let middle = b.at + b.len / 2.;
        let last = |limit: f32| {
            let bars = row.iter().copied().filter(|o| o.end() <= limit);
            bars.max_by(|a, b| a.end().total_cmp(&b.end()))
        };
        let first = |limit: f32| {
            let bars = row.iter().copied().filter(|o| o.at >= limit);
            bars.min_by(|a, b| a.at.total_cmp(&b.at))
        };
        let (before, after) = (last(middle), first(middle));
        Self {
            further_before: before.and_then(|o| last(o.at)),
            further_after: after.and_then(|o| first(o.end())),
            before,
            after,
        }
    }

    /// The places where the gaps would be equal.
    fn places(&self, len: f32) -> [Option<f32>; 3] {
        let even = |a: Option<Bar>, b: Option<Bar>| Some((a?, b?)).filter(|(a, b)| b.at > a.end());
        [
            even(self.before, self.after)
                .filter(|(a, b)| b.at - a.end() > len)
                .map(|(a, b)| (a.end() + b.at - len) / 2.),
            even(self.further_before, self.before).map(|(a, b)| b.end() + b.at - a.end()),
            even(self.after, self.further_after).map(|(a, b)| a.at - (b.at - a.end()) - len),
        ]
    }

    /// The gaps that are equal while the object is at `b`.
    fn gaps(&self, b: Bar, down: bool) -> Vec<Measure> {
        let mut pairs = vec![];
        for (place, held) in self.places(b.len).into_iter().zip([
            [self.before.map(|a| (a, b)), self.after.map(|c| (b, c))],
            [
                self.further_before.zip(self.before),
                self.before.map(|a| (a, b)),
            ],
            [
                self.after.map(|c| (b, c)),
                self.after.zip(self.further_after),
            ],
        ]) {
            if place.is_some_and(|p| (p - b.at).abs() < 0.01) {
                pairs.extend(held.into_iter().flatten());
            }
        }
        let mut out: Vec<Measure> = vec![];
        for (a, c) in pairs {
            // Where both can be seen, or else beside the first.
            let (from, to) = (a.side.max(c.side), (a.side + a.wide).min(c.side + c.wide));
            let side = if from < to {
                (from + to) / 2.
            } else {
                a.side + a.wide / 2.
            };
            let gap = measure(a.end(), side, c.at - a.end(), down);
            if !out.contains(&gap) {
                out.push(gap);
            }
        }
        out
    }
}

fn measure(at: f32, side: f32, length: f32, down: bool) -> Measure {
    let (left, top) = if down { (side, at) } else { (at, side) };
    Measure {
        left,
        top,
        length,
        down,
    }
}

/// What there is to stop at: the other objects, and upright and level lines.
#[derive(Default)]
struct Near {
    others: Vec<Box2>,
    lines: [Vec<f32>; 2],
}

/// Where a drag ends, and what shows there.
#[derive(Default)]
struct Found {
    b: Box2,
    lines: [Option<f32>; 2],
    measures: Vec<Measure>,
}

fn moved(mut b: Box2, near: &Near, pull: f32) -> Found {
    let mut lines = [None; 2];
    let mut rows = Vec::with_capacity(2);
    let mut by = [0.; 2];
    for down in [false, true] {
        let i = usize::from(down);
        let own = Bar::of(b, down);
        let mut best = pull;
        let mut stop = |to: f32| {
            for from in own.stops() {
                if (to - from).abs() < best {
                    best = (to - from).abs();
                    by[i] = to - from;
                    lines[i] = Some(to);
                }
            }
        };
        near.lines[i].iter().copied().for_each(&mut stop);
        let mut row = vec![];
        for o in &near.others {
            let bar = Bar::of(*o, down);
            if bar.beside(own) {
                row.push(bar);
            }
            bar.stops().into_iter().for_each(&mut stop);
        }
        let row = Row::of(own, &row);
        for place in row.places(own.len).into_iter().flatten() {
            if (place - own.at).abs() < best {
                best = (place - own.at).abs();
                by[i] = place - own.at;
                lines[i] = None;
            }
        }
        rows.push(row);
    }
    b.x += by[0];
    b.y += by[1];
    let measures = [false, true]
        .into_iter()
        .flat_map(|down| rows[usize::from(down)].gaps(Bar::of(b, down), down))
        .collect();
    Found { b, lines, measures }
}

/// `hands` says which sides move: the left or upper ones (-1), the right or
/// lower ones (1), or none. `even` keeps the proportions.
fn resized(hands: [i32; 2], even: bool, mut b: Box2, near: &Near, pull: f32) -> Found {
    // What each side wants: how far, a line to show, or an object of that size.
    type Want = (f32, Option<f32>, Option<Box2>);
    let mut want: [Option<Want>; 2] = [None; 2];
    for down in [false, true] {
        let i = usize::from(down);
        if hands[i] == 0 {
            continue;
        }
        let hand = hands[i] as f32;
        let own = Bar::of(b, down);
        let edge = if hand > 0. { own.end() } else { own.at };
        let mut best = pull;
        let bars = near.others.iter().map(|o| (*o, Bar::of(*o, down)));
        let lines = near.lines[i].iter().copied();
        for to in lines.chain(bars.clone().flat_map(|(_, bar)| bar.stops())) {
            if (to - edge).abs() < best {
                best = (to - edge).abs();
                want[i] = Some(((to - edge) * hand, Some(to), None));
            }
        }
        for (o, bar) in bars {
            if (bar.len - own.len).abs() < best {
                best = (bar.len - own.len).abs();
                want[i] = Some((bar.len - own.len, None, Some(o)));
            }
        }
    }
    let size = [b.w, b.h];
    let mut new = [0, 1].map(|i| (size[i] + want[i].map_or(0., |w| w.0)).max(8.));
    if even {
        // Only the nearer guide can be met without changing the proportions.
        let by = [0, 1].map(|i| want[i].map_or(f32::INFINITY, |w| w.0.abs()));
        let lead = usize::from(by[1] < by[0]);
        if want[lead].is_none() || b.w <= 0. || b.h <= 0. {
            return Found {
                b,
                ..Default::default()
            };
        }
        want[1 - lead] = None;
        let scale = new[lead] / size[lead];
        new = size.map(|side| side * scale);
    }
    let place = |at: f32, old: f32, new: f32, hand: i32| if hand < 0 { at + old - new } else { at };
    b = Box2::new(
        place(b.x, b.w, new[0], hands[0]),
        place(b.y, b.h, new[1], hands[1]),
        new[0],
        new[1],
    );
    let mut found = Found {
        b,
        ..Default::default()
    };
    for down in [false, true] {
        let i = usize::from(down);
        let Some((_, line, same)) = want[i] else {
            continue;
        };
        found.lines[i] = line;
        if let Some(o) = same {
            for bar in [Bar::of(b, down), Bar::of(o, down)] {
                let side = bar.side + bar.wide / 2.;
                found.measures.push(measure(bar.at, side, bar.len, down));
            }
        }
    }
    found
}

/// The answer for the window. `by` is how much further the pointer has to go.
fn answer(found: Found, by: [f32; 2]) -> Snap {
    Snap {
        across: found.lines[0].is_some(),
        dx: by[0],
        x: found.lines[0].unwrap_or(0.),
        down: found.lines[1].is_some(),
        dy: by[1],
        y: found.lines[1].unwrap_or(0.),
        measures: ModelRc::new(VecModel::from(found.measures)),
    }
}

impl State {
    fn near(&self) -> Near {
        let slide: &EditableSlide = self.current();
        let (w, h) = (self.deck.width(), self.deck.height());
        let mut lines = [vec![0., w / 2., w], vec![0., h / 2., h]];
        if self.deck.guides_shown() {
            for guide in self.deck.guides() {
                lines[usize::from(!guide.upright)].push(guide.at);
            }
        }
        // A dense slide has a line everywhere; there only the page and the
        // guides pull.
        let others = if slide.elements.len() > 200 {
            vec![]
        } else {
            let others = slide.elements.iter();
            others
                .filter(|el| !self.chosen.contains(&el.id))
                .filter_map(|el| slide.frame(&[el.id]))
                .collect()
        };
        Near { others, lines }
    }

    /// The chosen objects, moved by this much.
    fn snap(&self, dx: f32, dy: f32, within: f32) -> Snap {
        let Some(b) = self.current().frame(&self.chosen) else {
            return Snap::default();
        };
        let b = Box2::new(b.x + dx, b.y + dy, b.w, b.h);
        let found = moved(b, &self.near(), within);
        let by = [found.b.x - b.x, found.b.y - b.y];
        answer(found, by)
    }

    /// The chosen objects while one of their sides or corners is dragged.
    fn pull(&self, hands: [i32; 2], even: bool, [dx, dy]: [f32; 2], within: f32) -> Snap {
        let Some(b) = self.current().frame(&self.chosen) else {
            return Snap::default();
        };
        let grown = |hand: i32, by: f32, size: f32| (hand as f32 * by).max(8. - size);
        let mut size = [
            b.w + grown(hands[0], dx, b.w),
            b.h + grown(hands[1], dy, b.h),
        ];
        if hands[0] == 0 {
            size[0] = b.w;
        }
        if hands[1] == 0 {
            size[1] = b.h;
        }
        if even {
            let by = (size[0] / b.w.max(1.)).max(size[1] / b.h.max(1.));
            size = [b.w * by, b.h * by];
        }
        let place = |at: f32, old: f32, new: f32, hand: i32| {
            if hand < 0 { at + old - new } else { at }
        };
        let now = Box2::new(
            place(b.x, b.w, size[0], hands[0]),
            place(b.y, b.h, size[1], hands[1]),
            size[0],
            size[1],
        );
        let found = resized(hands, even, now, &self.near(), within);
        if found.lines == [None; 2] && found.measures.is_empty() {
            return Snap::default();
        }
        let by = |hand: i32, new: f32, old: f32, raw: f32| {
            if hand == 0 {
                0.
            } else {
                hand as f32 * (new - old) - raw
            }
        };
        let by = [
            by(hands[0], found.b.w, b.w, dx),
            by(hands[1], found.b.h, b.h, dy),
        ];
        answer(found, by)
    }

    /// The guide at a point, unless an object is there.
    fn guide_at(&self, x: f32, y: f32, within: f32) -> i32 {
        if self.reading() || !self.deck.guides_shown() || self.under(x, y).is_some() {
            return -1;
        }
        let far = |upright: bool, at: f32| (at - if upright { x } else { y }).abs();
        let guides = self.deck.guides().iter().enumerate();
        guides
            .map(|(i, guide)| (i, far(guide.upright, guide.at)))
            .filter(|(_, far)| *far <= within)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(-1, |(i, _)| i as i32)
    }

    /// Where a dragged guide comes to rest: on a line of the slide or of an
    /// object, or on a whole number.
    fn rest(&self, upright: bool, at: f32, within: f32) -> f32 {
        let slide = self.current();
        let size = if upright {
            self.deck.width()
        } else {
            self.deck.height()
        };
        let frames = slide.elements.iter().filter_map(|el| slide.frame(&[el.id]));
        let frames = frames.take(200).flat_map(|b| Bar::of(b, !upright).stops());
        [0., size / 2., size]
            .into_iter()
            .chain(frames)
            .filter(|to| (to - at).abs() <= within)
            .min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()))
            .unwrap_or_else(|| at.round())
    }

    /// Show the guides, or not. A presentation without any gets one through
    /// the middle each way, as in PowerPoint.
    fn toggle_guides(&mut self) -> Result<()> {
        let shown = !self.deck.guides_shown();
        if shown && self.deck.guides().is_empty() {
            let (w, h) = (self.deck.width(), self.deck.height());
            self.deck.together(|deck| {
                deck.add_guide(true, w / 2.)?;
                deck.add_guide(false, h / 2.)?;
                Ok(())
            })?;
        }
        self.deck.show_guides(shown);
        Ok(())
    }

    /// Put a guide here. Below 0 it goes to the middle, or to the first free
    /// place after it.
    fn new_guide(&mut self, upright: bool, mut at: f32) -> Result<usize> {
        if at < 0. {
            let size = if upright {
                self.deck.width()
            } else {
                self.deck.height()
            };
            let taken = |at: &f32| {
                let mut guides = self.deck.guides().iter();
                guides.any(|guide| guide.upright == upright && (guide.at - at).abs() < 1.)
            };
            let mut places = (0..100).map(|i| (size / 2. + 16. * i as f32) % size);
            at = places.find(|at| !taken(at)).unwrap_or(size / 2.);
        }
        let which = self.deck.add_guide(upright, at)?;
        self.deck.show_guides(true);
        Ok(which)
    }

    pub(super) fn sync_guides(&self, ui: &EditorWindow) {
        ui.set_guides_shown(self.deck.guides_shown());
        let guides = self.deck.guides().iter().map(|guide| GuideLine {
            upright: guide.upright,
            at: guide.at,
        });
        ui.set_guides(ModelRc::new(VecModel::from_iter(guides)));
    }
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    ui.on_fitting_commands(|items, s| {
        let fits = |id: i32| match id {
            130 | 131 => s.flippable,
            132 => s.same_width,
            133 => s.same_height,
            134 => s.same_size,
            150..=156 => s.boxed,
            160 => s.reshapable,
            161 => s.handles > 0,
            _ => true,
        };
        ModelRc::new(VecModel::from_iter(items.iter().filter(|c| fits(c.id))))
    });
    let shared = state.clone();
    ui.on_snap(move |dx, dy, within| shared.borrow().snap(dx, dy, within));
    let shared = state.clone();
    ui.on_pull(move |hx, hy, even, dx, dy, within| {
        shared.borrow().pull([hx, hy], even, [dx, dy], within)
    });
    let shared = state.clone();
    ui.on_guide_at(move |x, y, within| {
        let state = shared.try_borrow();
        state.map_or(-1, |s| s.guide_at(x, y, within))
    });
    let shared = state.clone();
    ui.on_guide_rest(move |upright, at, within| {
        let state = shared.try_borrow();
        state.map_or(at, |s| s.rest(upright, at, within))
    });
    // False while the guides can't be changed.
    let ready =
        |ui: &EditorWindow| !ui.get_update_installing() && !ui.get_read_only() && ui.invoke_flush();
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_toggle_guides(move || {
        if let Some(ui) = weak.upgrade().filter(ready) {
            update(&ui, &shared, false, State::toggle_guides);
        }
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_add_guide(move |upright, at| {
        let Some(ui) = weak.upgrade().filter(ready) else {
            return -1;
        };
        let mut which = -1;
        update(&ui, &shared, false, |s| {
            which = s.new_guide(upright, at)? as i32;
            Ok(())
        });
        which
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_move_guide(move |which, at| {
        if let (Some(ui), Ok(which)) = (weak.upgrade().filter(ready), usize::try_from(which)) {
            update(&ui, &shared, false, |s| s.deck.move_guide(which, at));
        }
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_delete_guide(move |which| {
        if let (Some(ui), Ok(which)) = (weak.upgrade().filter(ready), usize::try_from(which)) {
            update(&ui, &shared, false, |s| s.deck.delete_guide(which));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Box2 {
        Box2::new(x, y, 100., 50.)
    }

    fn near(others: &[Box2]) -> Near {
        Near {
            others: others.to_vec(),
            ..Default::default()
        }
    }

    #[test]
    fn an_object_stops_where_the_gaps_are_equal() {
        // In the middle of two, after two, and before two.
        let two = near(&[at(0., 0.), at(400., 7.)]);
        let found = moved(at(203., 16.), &two, 5.);
        assert_eq!(found.b, at(200., 16.));
        assert_eq!(found.lines[0], None);
        let lengths: Vec<f32> = found.measures.iter().map(|m| m.length).collect();
        assert_eq!(lengths, [100., 100.]);
        let close = near(&[at(0., 0.), at(130., 7.)]);
        assert_eq!(moved(at(257., 16.), &close, 5.).b.x, 260.);
        assert_eq!(moved(at(-127., 16.), &close, 5.).b.x, -130.);
        assert!(moved(at(500., 300.), &two, 5.).measures.is_empty());
    }

    #[test]
    fn a_line_shows_when_it_is_nearer_than_an_even_gap() {
        let two = near(&[at(0., 0.), at(402., 7.)]);
        let found = moved(at(201., 1.), &two, 5.);
        assert_eq!(found.b, at(201., 0.));
        assert_eq!(found.lines[1], Some(0.));
    }

    #[test]
    fn a_side_stops_at_a_line_or_at_the_size_of_another_object() {
        let mut others = near(&[Box2::new(0., 300., 160., 90.)]);
        let right = resized([1, 0], false, Box2::new(200., 0., 157., 50.), &others, 5.);
        assert_eq!(right.b, Box2::new(200., 0., 160., 50.));
        assert_eq!(right.measures.len(), 2);
        // The left side meets the right side of the other; the far side stays.
        let left = resized([-1, 0], false, Box2::new(158., 0., 142., 50.), &others, 5.);
        assert_eq!(left.b, Box2::new(160., 0., 140., 50.));
        assert!(left.measures.is_empty() && left.lines[0].is_some());
        // With locked proportions one side leads.
        let even = resized([1, 1], true, Box2::new(200., 0., 156., 78.), &others, 5.);
        assert!((even.b.w - 160.).abs() < 0.01 && (even.b.h - 80.).abs() < 0.01);
        // A guide of the user's own.
        others.lines[0].push(420.);
        let own = resized([1, 0], false, Box2::new(200., 0., 217., 50.), &others, 5.);
        assert_eq!((own.b.w, own.lines[0]), (220., Some(420.)));
    }
}
