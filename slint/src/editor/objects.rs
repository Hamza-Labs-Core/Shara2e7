// SPDX-License-Identifier: MPL-2.0
//! Several objects or slides at once: choosing them, the clipboard, groups,
//! alignment and equal sizes.
use super::*;
use crate::{
    TableLine,
    clipboard::{Clipboard, Pasted},
};
use shara2e7_core::edit::{Align, Arrived, Copied, Design, EditableSlide, Stack};

impl State {
    /// Choose these objects. Tools for one object work when it is alone.
    pub(super) fn choose(&mut self, ids: Vec<u64>) {
        self.nudge = None;
        self.selected = match ids[..] {
            [one] => Some(one),
            _ => None,
        };
        if !self.lead.is_some_and(|lead| ids.contains(&lead)) {
            self.lead = ids.first().copied();
        }
        self.object_selected = self.selected.is_some();
        self.chosen = ids;
        self.held = false;
        self.cell = (0, 0);
        self.cells = None;
        self.choose_part(None);
    }

    /// Forget objects and slides that are gone, after an undo for example.
    pub(super) fn prune(&mut self) {
        let slide = &self.deck.slides()[self.index];
        if self.chosen.iter().any(|id| slide.element(*id).is_none()) {
            let left = self.chosen.iter().copied();
            let left = left.filter(|id| slide.element(*id).is_some()).collect();
            self.choose(left);
        }
        let slides = self.deck.slides();
        self.marks
            .retain(|mark| slides.iter().any(|slide| slide.id == *mark));
    }

    /// The object at a point, and the cell of a table there.
    pub(super) fn under(&self, x: f32, y: f32) -> Option<(u64, (usize, usize))> {
        let el = self.current().elements.iter().rev().find(|el| {
            let (x, y) = local(el, x, y);
            // A line is hard to hit exactly.
            let b = el.bounds;
            let room = |size: f32| ((8. - size) / 2.).max(0.);
            let (dx, dy) = (room(b.w), room(b.h));
            let b = Box2::new(b.x - dx, b.y - dy, b.w + 2. * dx, b.h + 2. * dy);
            if el.kind.is_hidden() || !b.contains(x, y) {
                return false;
            }
            // What is behind the cut corners of a picture can be reached through them.
            match &el.kind {
                ElementKind::Image { effects, .. } if dx == 0. && dy == 0. => {
                    let (cx, cy) = el.bounds.center();
                    let x = if el.flip.across { 2. * cx - x } else { x };
                    let y = if el.flip.down { 2. * cy - y } else { y };
                    effects.mask.covers(el.bounds, x, y)
                }
                _ => true,
            }
        })?;
        let (x, y) = local(el, x, y);
        Some((el.id, cells::at(el, x, y)))
    }

    /// The pointer went down on the slide. What is chosen already stays, so
    /// that all of it can be dragged.
    pub(super) fn hit(&mut self, x: f32, y: f32) {
        if self.reading() {
            return self.choose(vec![]);
        }
        let Some((id, cell)) = self.under(x, y) else {
            return self.choose(vec![]);
        };
        let unit = self.current().unit(id, &self.chosen);
        self.held = unit.iter().all(|id| self.chosen.contains(id));
        if !self.held {
            self.choose(unit);
        }
        if self.selected.is_some() {
            self.object_selected = true;
            self.cell = cell;
            self.cells = None;
            self.choose_part(None);
        }
    }

    /// Add the object at a point to the chosen ones, or take it out.
    fn hit_also(&mut self, x: f32, y: f32) {
        if self.reading() {
            return;
        }
        let Some((id, cell)) = self.under(x, y) else {
            return;
        };
        if self.reach_cell(id, cell) {
            return;
        }
        // Objects inside of a group are not chosen with ones outside of it.
        let unit = self.current().unit(id, &self.chosen);
        let mut chosen = std::mem::take(&mut self.chosen);
        if unit.iter().all(|id| chosen.contains(id)) {
            chosen.retain(|id| !unit.contains(id));
        } else {
            chosen.extend(
                unit.iter()
                    .filter(|id| !chosen.contains(id))
                    .copied()
                    .collect::<Vec<_>>(),
            );
            chosen = self.current().whole(&chosen);
        }
        self.choose(chosen);
    }

    /// A click, without a drag, on something chosen: one of several objects
    /// alone, or the object inside of the group.
    fn settle(&mut self, x: f32, y: f32) {
        if !std::mem::take(&mut self.held) || self.chosen.len() < 2 {
            return;
        }
        let Some((id, _)) = self.under(x, y) else {
            return;
        };
        let slide = self.current();
        let unit = slide.unit(id, &self.chosen);
        let whole = unit.len() == self.chosen.len();
        let next = if whole {
            slide.inside(id, &self.chosen)
        } else {
            unit
        };
        self.choose(next);
    }

    /// Choose every object that is wholly inside of a box.
    fn sweep(&mut self, area: Box2, add: bool) {
        if self.reading() {
            return;
        }
        let slide = self.current();
        let all = shown(slide);
        let mut chosen = if add { self.chosen.clone() } else { vec![] };
        for unit in slide.units(&all) {
            let inside = slide.frame(&unit).is_some_and(|b| {
                b.x >= area.x
                    && b.y >= area.y
                    && b.x + b.w <= area.x + area.w
                    && b.y + b.h <= area.y + area.h
            });
            if inside {
                chosen.extend(
                    unit.into_iter()
                        .filter(|id| !chosen.contains(id))
                        .collect::<Vec<_>>(),
                );
            }
        }
        let chosen = slide.whole(&chosen);
        self.choose(chosen);
    }

    pub(super) fn group_level(&mut self, enter: bool) {
        let slide = self.current();
        let next = if enter {
            if !slide.grouped(&self.chosen) || slide.units(&self.chosen).len() != 1 {
                return;
            }
            let Some(el) = slide
                .elements
                .iter()
                .find(|el| self.chosen.contains(&el.id) && !el.kind.is_hidden())
            else {
                return;
            };
            slide.inside(el.id, &self.chosen)
        } else {
            slide.enclosing(&self.chosen)
        };
        if !next.is_empty() {
            tracing::debug!(enter, count = next.len(), "group selection");
            self.choose(next);
        }
    }

    /// The next object or group in the order of the slide.
    pub(super) fn step(&mut self, forward: bool) -> bool {
        if self.reading() {
            return false;
        }
        let slide = self.current();
        let units = slide.peers(&self.chosen);
        let at = units
            .iter()
            .position(|unit| unit.iter().any(|id| self.chosen.contains(id)));
        let to = match (at, forward) {
            (None, true) => Some(0),
            (None, false) => units.len().checked_sub(1),
            (Some(i), true) => Some(i + 1),
            (Some(i), false) => i.checked_sub(1),
        };
        let next = to.and_then(|i| units.get(i)).cloned().unwrap_or_default();
        self.choose(next);
        !self.chosen.is_empty()
    }

    /// The box and the abilities of several chosen objects.
    pub(super) fn describe_several(&self, s: &mut Selection) {
        let slide = self.current();
        let Some(b) = slide.frame(&self.chosen) else {
            return;
        };
        s.active = true;
        s.several = true;
        (s.left, s.top, s.w, s.h) = (b.x, b.y, b.w, b.h);
        let units = slide.units(&self.chosen);
        s.objects = units.len() as i32;
        s.grouped = slide.grouped(&self.chosen);
        let chosen = || {
            slide
                .elements
                .iter()
                .filter(|el| self.chosen.contains(&el.id))
        };
        s.wordart_ready = chosen().any(|el| matches!(&el.kind, ElementKind::Shape { paragraphs, .. } if paragraphs.iter().any(|p| !p.runs.is_empty())));
        s.flat_preview = chosen().any(|el| el.has_3d());
        s.groupable =
            units.len() > 1 && !chosen().any(|el| matches!(el.kind, ElementKind::Table { .. }));
        s.locked = chosen().any(|el| {
            matches!(
                el.kind,
                ElementKind::Image {
                    lock_ratio: true,
                    ..
                }
            )
        });
        let first = chosen().find_map(|el| match &el.kind {
            ElementKind::Shape { fill, stroke, .. } => Some((fill, stroke)),
            _ => None,
        });
        s.table = chosen().any(|el| matches!(el.kind, ElementKind::Table { .. }));
        self.describe_text(s);
        if let Some((fill, stroke)) = first {
            s.shape = true;
            s.fill = fill.map(color).unwrap_or_default();
            s.stroke = stroke.map(|(c, _)| color(c)).unwrap_or_default();
        } else if let Some(line) = chosen().find_map(|el| el.kind.outline()) {
            s.line = true;
            s.stroke = line.map(|(c, _)| color(c)).unwrap_or_default();
        }
    }

    /// The slides a command is about, in their order.
    pub(super) fn marked(&self) -> Vec<usize> {
        (0..self.deck.slide_count())
            .filter(|i| *i == self.index || self.marks.contains(&self.deck.slides()[*i].id))
            .collect()
    }

    /// Mark these slides and show the first of them.
    pub(super) fn mark_slides(&mut self, first: usize, count: usize) {
        self.select_slide(first);
        self.marks = self
            .deck
            .slides()
            .iter()
            .skip(first)
            .take(count)
            .map(|slide| slide.id)
            .collect();
    }

    fn mark(&mut self, index: usize, range: bool) {
        let Some(slide) = self.deck.slide(index) else {
            return;
        };
        let id = slide.id;
        if range {
            let (from, to) = (self.index.min(index), self.index.max(index));
            self.marks = self.deck.slides()[from..=to].iter().map(|s| s.id).collect();
        } else if index != self.index && self.marks.contains(&id) {
            self.marks.retain(|mark| *mark != id);
        } else if index == self.index {
            // Without the slide on show, the next marked one takes its place.
            if let Some(next) = self.marked().into_iter().find(|i| *i != index) {
                let marks = std::mem::take(&mut self.marks);
                self.select_slide(next);
                self.marks = marks;
                self.marks.retain(|mark| *mark != id);
            }
        } else {
            let marks = std::mem::take(&mut self.marks);
            let shown = self.current().id;
            self.select_slide(index);
            self.marks = marks;
            self.marks.extend([shown, id]);
        }
    }

    pub(super) fn arrange(&mut self, cmd: Command, on_slide: bool) -> Result<()> {
        use Command::*;
        let (i, ids) = (self.index, self.chosen.clone());
        let deck = &mut self.deck;
        match cmd {
            Front => deck.stack_elements(i, &ids, Stack::Front),
            Forward => deck.stack_elements(i, &ids, Stack::Forward),
            Backward => deck.stack_elements(i, &ids, Stack::Backward),
            Back => deck.stack_elements(i, &ids, Stack::Back),
            Group => deck.group_elements(i, &ids),
            Ungroup => deck.ungroup_elements(i, &ids),
            ObjectLeft => deck.align_elements(i, &ids, Align::Left, on_slide),
            ObjectCenter => deck.align_elements(i, &ids, Align::Center, on_slide),
            ObjectRight => deck.align_elements(i, &ids, Align::Right, on_slide),
            ObjectTop => deck.align_elements(i, &ids, Align::Top, on_slide),
            ObjectMiddle => deck.align_elements(i, &ids, Align::Middle, on_slide),
            ObjectBottom => deck.align_elements(i, &ids, Align::Bottom, on_slide),
            SpreadAcross => deck.distribute_elements(i, &ids, true, on_slide),
            SpreadDown => deck.distribute_elements(i, &ids, false, on_slide),
            FlipAcross => deck.flip_elements(i, &ids, true),
            FlipDown => deck.flip_elements(i, &ids, false),
            SameWidth | SameHeight | SameSize => {
                let lead = self.lead.context("select objects")?;
                let sides = (cmd != SameHeight, cmd != SameWidth);
                deck.match_sizes(i, &ids, lead, sides)
            }
            RemoveElement => {
                deck.delete_elements(i, &ids)?;
                self.choose(vec![]);
                Ok(())
            }
            DuplicateElement => {
                let copies = deck.duplicate_elements(i, &ids)?;
                self.choose(copies);
                Ok(())
            }
            _ => bail!("not about objects"),
        }
    }

    fn copy(&self) -> Result<Copied> {
        if self.chosen.is_empty() {
            self.deck.copy_slides(&self.marked())
        } else {
            self.deck.copy_elements(self.index, &self.chosen)
        }
    }

    fn cut(&mut self) -> Result<()> {
        if self.chosen.is_empty() {
            let slides = self.marked();
            self.deck.delete_slides(&slides)?;
            self.select_slide(slides[0]);
            Ok(())
        } else {
            self.arrange(Command::RemoveElement, false)
        }
    }

    fn arrive(&mut self, html: &str, design: Design) -> Result<()> {
        // Slides come after the last marked one.
        let after = self.marked().last().copied().unwrap_or(self.index);
        let at = if html.contains("data-shara2e7=\"slides:") {
            after
        } else {
            self.index
        };
        match self.deck.paste(at, html, design)? {
            Arrived::Objects(ids) => self.choose(ids),
            Arrived::Slides(first, count) => self.mark_slides(first, count),
        }
        Ok(())
    }

    /// Plain text from another app becomes a text box.
    pub(super) fn write_down(&mut self, text: &str, rtl: bool) -> Result<()> {
        let text = text.replace("\r\n", "\n");
        let text = text.trim_end();
        ensure!(!text.is_empty(), "nothing to paste");
        let (w, h) = (self.deck.width(), self.deck.height());
        let rtl = goes_left(text, rtl);
        let size = 18.;
        let lines = text
            .split('\n')
            .map(|line| 1 + line.chars().count() / 60)
            .sum::<usize>();
        let (bw, bh) = (w * 0.6, (lines as f32 * size * 1.8 + 16.).min(h * 0.8));
        let kind = ElementKind::Shape {
            shape: ShapeKind::TextBox,
            fill: None,
            stroke: None,
            paragraphs: text
                .split('\n')
                .map(|line| TextParagraph::plain(line.trim_end_matches('\r'), size, rtl))
                .collect(),
        };
        let b = Box2::new((w - bw) / 2., (h - bh) / 2., bw, bh);
        let id = self.deck.add_element(self.index, b, kind)?;
        self.choose(vec![id]);
        Ok(())
    }
}

/// Whether a text goes from the right to the left, by its first letter. Digits
/// alone go as the window does.
pub(super) fn goes_left(text: &str, window: bool) -> bool {
    text.chars()
        .find(|c| c.is_alphabetic())
        .map_or(window, |c| ('\u{590}'..='\u{8ff}').contains(&c))
}

/// A point in the box of an object before it was turned.
pub(super) fn local(el: &SlideElement, x: f32, y: f32) -> (f32, f32) {
    let (cx, cy) = el.bounds.center();
    let (sin, cos) = el.rotation_deg.to_radians().sin_cos();
    (
        cx + (x - cx) * cos + (y - cy) * sin,
        cy - (x - cx) * sin + (y - cy) * cos,
    )
}

pub(super) fn say(ui: &EditorWindow, ar: &str, en: &str) {
    ui.set_error(if ui.get_ui_rtl() { ar } else { en }.into());
}

pub(super) fn install(
    ui: &EditorWindow,
    state: &SharedState,
    clipboard: Rc<RefCell<Box<dyn Clipboard>>>,
) {
    macro_rules! bind {
        ($cb:ident, |$s:ident $(,$arg:ident)*| $body:block) => {{
            let shared = state.clone();
            let weak = ui.as_weak();
            ui.$cb(move |$($arg),*| {
                let Some(ui) = weak.upgrade() else { return };
                if ui.get_update_installing() || ui.get_read_only() || !ui.invoke_flush() {
                    return;
                }
                let mut $s = shared.borrow_mut();
                $body
                $s.sync(&ui);
            });
        }};
    }
    bind!(on_hit_also, |s, x, y| {
        s.hit_also(x, y);
    });
    bind!(on_choose_cells, |s, which| {
        s.choose_cells(which);
    });
    bind!(on_step_cell, |s, across, down| {
        s.step_cell(across, down);
    });
    let shared = state.clone();
    ui.on_table_line(move |x, y, within| {
        // While something changes, there is no line to take.
        let state = shared.try_borrow();
        state.map_or_else(|_| TableLine::default(), |s| s.table_line(x, y, within))
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_move_line(move |which, line, by| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_update_installing() || ui.get_read_only() || !ui.invoke_flush() {
            return;
        }
        update(&ui, &shared, true, |s| s.move_line(which, line, by));
    });
    bind!(on_settle, |s, x, y| {
        s.settle(x, y);
    });
    bind!(on_sweep, |s, x, y, w, h, add| {
        s.sweep(Box2::new(x, y, w, h), add);
    });
    bind!(on_select_all, |s| {
        let all = shown(s.current());
        s.choose(all);
    });

    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_marked(move |i| {
        let _ = weak.upgrade().map(|ui| ui.get_epoch());
        let s = shared.borrow();
        !s.reading()
            && s.marks.len() > 1
            && s.deck
                .slide(i as usize)
                .is_some_and(|slide| s.marks.contains(&slide.id))
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_mark(move |i, range| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_read_only() {
            return ui.invoke_navigate(i);
        }
        if ui.get_update_installing() || ui.get_presenting() || !ui.invoke_flush() {
            return;
        }
        update(&ui, &shared, true, |s| {
            s.mark(i as usize, range);
            Ok(())
        });
    });

    let shared = state.clone();
    let weak = ui.as_weak();
    let writer = clipboard.clone();
    ui.on_copy(move |cut| {
        let Some(ui) = weak.upgrade() else { return };
        if !pictures::ready(&ui) {
            return;
        }
        let copied = shared.borrow().copy();
        let written = copied.and_then(|copied| writer.borrow_mut().write(&copied));
        if let Err(error) = written {
            tracing::warn!(%error, "could not copy");
            return say(
                &ui,
                "تعذّر النسخ إلى الحافظة. حاول مرة أخرى.",
                "Could not copy to the clipboard. Try again.",
            );
        }
        ui.set_error(SharedString::default());
        if cut && !update(&ui, &shared, true, State::cut) {
            say(
                &ui,
                "لا يمكن قص كل الشرائح. تبقى شريحة واحدة على الأقل.",
                "Can't cut every slide. At least one stays.",
            );
        }
    });

    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_paste(move |target| {
        let Some(ui) = weak.upgrade() else { return };
        if !pictures::ready(&ui) {
            return;
        }
        let rtl = ui.get_ui_rtl();
        // A spreadsheet brings a picture of its cells too.
        let grid = match cells::copied(clipboard.borrow_mut().as_mut()) {
            Ok(grid) => grid,
            Err(error) => {
                let (ar, en) = cells::refusal(error);
                return say(&ui, ar, en);
            }
        };
        if let Some(grid) = grid
            && (grid.sure || shared.borrow().in_table())
        {
            cells::paste(&ui, &shared, &grid);
            return;
        }
        let pasted = clipboard.borrow_mut().read();
        match pasted {
            Ok(Pasted::Objects(html)) => {
                let design = if target { Design::Target } else { Design::Keep };
                let done = update(&ui, &shared, true, |s| {
                    s.arrive(&html, design)
                        .inspect_err(|error| tracing::info!(%error, "paste refused"))
                });
                if !done {
                    say(
                        &ui,
                        "تعذّر اللصق. قد لا تتسع الشريحة أو العرض للمزيد.",
                        "Could not paste. The slide or the presentation may be full.",
                    );
                }
            }
            Ok(Pasted::Files(files)) => {
                pictures::insert_files(&ui, &shared, &files);
            }
            Ok(Pasted::Picture {
                width,
                height,
                rgba,
            }) => {
                pictures::paste_pixels(&ui, &shared, width, height, rgba);
            }
            Ok(Pasted::Text(text)) => {
                if !update(&ui, &shared, true, |s| s.write_down(&text, rtl)) {
                    say(
                        &ui,
                        "النص أطول مما تتسع له شريحة.",
                        "The text is longer than a slide can hold.",
                    );
                }
            }
            Ok(Pasted::Nothing) => say(
                &ui,
                "لا يوجد في الحافظة ما يمكن لصقه.",
                "There is nothing to paste on the clipboard.",
            ),
            Err(error) => {
                tracing::warn!(%error, "could not read the clipboard");
                say(
                    &ui,
                    "تعذّرت قراءة الحافظة. حاول مرة أخرى.",
                    "Could not read the clipboard. Try again.",
                );
            }
        }
    });
}

/// The objects a person can see and choose.
fn shown(slide: &EditableSlide) -> Vec<u64> {
    let shown = slide.elements.iter().filter(|el| !el.kind.is_hidden());
    shown.map(|el| el.id).collect()
}
