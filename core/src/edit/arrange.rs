// SPDX-License-Identifier: MPL-2.0
//! Several objects at once: groups, order, alignment, spacing and one undo
//! step for all of it.
use super::*;

/// Where chosen objects go in the order of the slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stack {
    Front,
    Forward,
    Backward,
    Back,
}

/// What is on a slide, in the order it is painted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PaintSlot {
    /// The element with this ID.
    Editable(u64),
    /// One of the drawings that only the file has, counted from the back. They never
    /// change places with each other.
    Foreign(u32),
}

/// The same order with other IDs, without the elements that have none.
pub(crate) fn renamed(order: &[PaintSlot], id: impl Fn(u64) -> Option<u64>) -> Arc<Vec<PaintSlot>> {
    let slots = order.iter().filter_map(|slot| match *slot {
        PaintSlot::Editable(old) => id(old).map(PaintSlot::Editable),
        PaintSlot::Foreign(_) => Some(*slot),
    });
    Arc::new(slots.collect())
}

/// Put the elements that moved right after the ones they went past, and no farther. The
/// lists are the elements before and after that.
fn pass(order: &mut Vec<PaintSlot>, was: &[u64], now: &[u64], moved: &HashSet<u64>) {
    let mut last = None;
    let mut old = HashMap::new();
    for id in was {
        if moved.contains(id) {
            old.insert(*id, last);
        } else {
            last = Some(*id);
        }
    }
    let mut last = None;
    let mut passed = HashSet::new();
    let mut behind: HashMap<u64, Vec<PaintSlot>> = HashMap::new();
    for id in now {
        if !moved.contains(id) {
            last = Some(*id);
        } else if let Some(other) = last
            && old.get(id) != Some(&last)
        {
            passed.insert(*id);
            behind
                .entry(other)
                .or_default()
                .push(PaintSlot::Editable(*id));
        }
    }
    let mut out = Vec::with_capacity(order.len());
    for slot in order.drain(..) {
        match slot {
            PaintSlot::Editable(id) if passed.contains(&id) => {}
            PaintSlot::Editable(id) => {
                out.push(slot);
                out.extend(behind.remove(&id).into_iter().flatten());
            }
            PaintSlot::Foreign(_) => out.push(slot),
        }
    }
    *order = out;
}

/// The same order with these elements in front of all the rest, or behind it.
fn outermost(order: &[PaintSlot], ids: &HashSet<u64>, front: bool) -> Vec<PaintSlot> {
    let (chosen, rest): (Vec<_>, Vec<_>) = order
        .iter()
        .copied()
        .partition(|slot| matches!(slot, PaintSlot::Editable(id) if ids.contains(id)));
    let (mut below, above) = if front {
        (rest, chosen)
    } else {
        (chosen, rest)
    };
    below.extend(above);
    below
}

fn set(ids: &[u64]) -> HashSet<u64> {
    ids.iter().copied().collect()
}

/// The line objects are brought to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    Top,
    Middle,
    Bottom,
}

/// The upright box around an object, whatever its angle.
fn frame(el: &SlideElement) -> Box2 {
    let b = el.bounds;
    let (sin, cos) = el.rotation_deg.to_radians().sin_cos();
    let w = (b.w * cos).abs() + (b.h * sin).abs();
    let h = (b.w * sin).abs() + (b.h * cos).abs();
    let (cx, cy) = b.center();
    Box2::new(cx - w / 2., cy - h / 2., w, h)
}

pub(crate) fn frame_of<'a>(elements: impl IntoIterator<Item = &'a SlideElement>) -> Option<Box2> {
    let shown = elements.into_iter().filter(|el| !el.kind.is_hidden());
    shown.map(frame).reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        let right = (a.x + a.w).max(b.x + b.w);
        let bottom = (a.y + a.h).max(b.y + b.h);
        Box2::new(x, y, right - x, bottom - y)
    })
}

fn common(a: &[u64], b: &[u64]) -> usize {
    a.iter().zip(b).take_while(|(a, b)| a == b).count()
}

impl EditableSlide {
    /// The upright box around these objects.
    pub fn frame(&self, ids: &[u64]) -> Option<Box2> {
        frame_of(self.elements.iter().filter(|el| ids.contains(&el.id)))
    }

    /// The groups the chosen objects are inside of. A group chosen whole is
    /// itself an object, so it does not count.
    pub fn scope(&self, ids: &[u64]) -> &[u64] {
        let selected = set(ids);
        let mut chosen = self.elements.iter().filter(|el| selected.contains(&el.id));
        let Some(first) = chosen.next() else {
            return &[];
        };
        let mut depth = chosen.fold(first.groups.len(), |depth, el| {
            depth.min(common(&first.groups, &el.groups))
        });
        while depth > 0
            && self
                .elements
                .iter()
                .filter(|el| common(&el.groups, &first.groups) >= depth)
                .all(|el| selected.contains(&el.id))
        {
            depth -= 1;
        }
        &first.groups[..depth]
    }

    /// The object a click on element `id` means: its outermost group, or,
    /// once something inside of a group is chosen, its part of that group.
    pub fn unit(&self, id: u64, chosen: &[u64]) -> Vec<u64> {
        let Some(el) = self.element(id) else {
            return vec![];
        };
        let scope = self.scope(chosen);
        let depth = if el.groups.starts_with(scope) {
            scope.len()
        } else {
            0
        };
        self.members(el, depth)
    }

    /// Select the nearest enclosing group, one level at a time.
    pub fn enclosing(&self, ids: &[u64]) -> Vec<u64> {
        let scope = self.scope(ids);
        if scope.is_empty() {
            return vec![];
        }
        self.elements
            .iter()
            .filter(|el| el.groups.starts_with(scope))
            .map(|el| el.id)
            .collect()
    }

    /// Visible peers in the current editing scope, in slide order.
    pub fn peers(&self, ids: &[u64]) -> Vec<Vec<u64>> {
        let scope = self.scope(ids);
        self.units_of(scope.len(), |el| {
            !el.kind.is_hidden() && el.groups.starts_with(scope)
        })
    }

    /// The part of the chosen group a second click on element `id` means.
    pub fn inside(&self, id: u64, chosen: &[u64]) -> Vec<u64> {
        let Some(el) = self.element(id) else {
            return vec![];
        };
        self.members(el, self.scope(chosen).len() + 1)
    }

    fn members(&self, el: &SlideElement, depth: usize) -> Vec<u64> {
        if el.groups.len() <= depth {
            return vec![el.id];
        }
        self.elements
            .iter()
            .filter(|other| other.groups.starts_with(&el.groups[..=depth]))
            .map(|other| other.id)
            .collect()
    }

    /// The objects at this depth that one of these elements is part of, each with all of its
    /// elements, in slide order.
    pub(super) fn units_of(
        &self,
        depth: usize,
        chosen: impl Fn(&SlideElement) -> bool,
    ) -> Vec<Vec<u64>> {
        let mut groups: HashMap<&[u64], Vec<u64>> = HashMap::new();
        for el in &self.elements {
            if let Some(group) = el.groups.get(..=depth) {
                groups.entry(group).or_default().push(el.id);
            }
        }
        let chosen = self.elements.iter().filter(|el| chosen(el));
        chosen
            .filter_map(|el| match el.groups.get(..=depth) {
                // The other elements of a group have nothing left to take.
                Some(group) => groups.remove(group),
                None => Some(vec![el.id]),
            })
            .collect()
    }

    /// The chosen objects, each with its elements. A group is one object.
    pub fn units(&self, ids: &[u64]) -> Vec<Vec<u64>> {
        let depth = self.scope(ids).len();
        let selected = set(ids);
        self.units_of(depth, |el| selected.contains(&el.id))
    }

    /// The chosen objects with all of each group that counts as one of them.
    /// A part of a group chosen with something outside means the whole group.
    pub fn whole(&self, ids: &[u64]) -> Vec<u64> {
        self.units(ids).concat()
    }

    /// Whether one of the chosen objects is a group.
    pub fn grouped(&self, ids: &[u64]) -> bool {
        let depth = self.scope(ids).len();
        let selected = set(ids);
        self.elements
            .iter()
            .any(|el| selected.contains(&el.id) && el.groups.len() > depth)
    }

    /// The chosen objects on their own, out of the groups around them.
    pub(super) fn lift(&self, ids: &[u64]) -> Vec<SlideElement> {
        let depth = self.scope(ids).len();
        let selected = set(ids);
        let mut lifted: Vec<_> = self
            .elements
            .iter()
            .filter(|el| selected.contains(&el.id))
            .cloned()
            .collect();
        for el in &mut lifted {
            el.groups.drain(..depth);
            el.group_info.drain(..depth);
        }
        lifted
    }

    /// Bring the paint order up to date after objects were added or deleted. A new one is
    /// right in front of the one before it, and of the drawings on top of that. Nothing
    /// happens on a slide without such drawings.
    pub(crate) fn fit_paint_order(&mut self) {
        if self.paint_order.is_empty() {
            return;
        }
        let order = &self.paint_order[..];
        let places: HashMap<u64, usize> = order
            .iter()
            .enumerate()
            .filter_map(|(i, slot)| match slot {
                PaintSlot::Editable(id) => Some((*id, i)),
                PaintSlot::Foreign(_) => None,
            })
            .collect();
        let is_foreign = |slot: &&PaintSlot| matches!(slot, PaintSlot::Foreign(_));
        let mut out: Vec<PaintSlot> = Vec::with_capacity(order.len() + self.elements.len());
        let mut next = 0;
        for el in &self.elements {
            let known = places.get(&el.id).copied().filter(|at| *at >= next);
            let end =
                known.unwrap_or_else(|| next + order[next..].iter().take_while(is_foreign).count());
            out.extend(order[next..end].iter().filter(is_foreign));
            out.push(PaintSlot::Editable(el.id));
            next = end + usize::from(known.is_some());
        }
        out.extend(order[next..].iter().filter(is_foreign));
        self.paint_order = Arc::new(out);
    }

    /// The objects `ids` were added last, as parts of a group. Put them in front of the
    /// others in that group, and not of the whole slide.
    pub(super) fn settle(&mut self, scope: &[u64], ids: &[u64]) {
        let old = self.elements.len().saturating_sub(ids.len());
        let last = self.elements[..old]
            .iter()
            .rposition(|el| el.groups.starts_with(scope));
        let Some(last) = last.filter(|_| !scope.is_empty()) else {
            return;
        };
        self.elements[last + 1..].rotate_right(ids.len());
        if !self.paint_order.is_empty() {
            Arc::make_mut(&mut self.paint_order)
                .retain(|slot| !matches!(slot, PaintSlot::Editable(id) if ids.contains(id)));
            self.fit_paint_order();
        }
    }

    /// Take back the object that was added last.
    pub(crate) fn pop_element(&mut self) -> Option<SlideElement> {
        let el = self.elements.pop()?;
        if self.paint_order.last() == Some(&PaintSlot::Editable(el.id)) {
            Arc::make_mut(&mut self.paint_order).pop();
        }
        Some(el)
    }

    /// Bring objects in front of all that is on the slide, or behind it, also of the
    /// drawings that only the file has.
    pub(crate) fn paint_outermost(&mut self, ids: &HashSet<u64>, front: bool) {
        if self.paint_order.is_empty() {
            return;
        }
        self.paint_order = Arc::new(outermost(&self.paint_order, ids, front));
    }

    /// Bring objects together where the front one of them is.
    fn paint_together(&mut self, ids: &HashSet<u64>) {
        if self.paint_order.is_empty() {
            return;
        }
        let chosen = |slot: &PaintSlot| matches!(slot, PaintSlot::Editable(id) if ids.contains(id));
        let order = Arc::make_mut(&mut self.paint_order);
        let front = order.iter().rposition(chosen).map_or(0, |i| i + 1);
        let behind = order[..front].iter().filter(|slot| !chosen(slot)).count();
        let (members, mut rest): (Vec<_>, Vec<_>) = order.drain(..).partition(chosen);
        rest.splice(behind..behind, members);
        *order = rest;
    }

    /// Drop groups with a single object left in them. That object, which can be a group, takes
    /// the place of its group, so no other group has more or fewer objects than before.
    pub(super) fn tidy_groups(&mut self) {
        // What is in each group, if it is one thing: a group or an element.
        let mut inside: HashMap<(usize, u64), Option<(bool, u64)>> = HashMap::new();
        for el in &self.elements {
            for (depth, group) in el.groups.iter().enumerate() {
                let inner = el.groups.get(depth + 1);
                let child = Some(inner.map_or((false, el.id), |inner| (true, *inner)));
                let only = inside.entry((depth, *group)).or_insert(child);
                if *only != child {
                    *only = None;
                }
            }
        }
        inside.retain(|_, only| only.is_some());
        if inside.is_empty() {
            return;
        }
        let alone: HashSet<u64> = inside.into_keys().map(|(_, group)| group).collect();
        for el in &mut self.elements {
            for depth in (0..el.groups.len()).rev() {
                if alone.contains(&el.groups[depth]) {
                    el.groups.remove(depth);
                    el.group_info.remove(depth);
                }
            }
        }
    }

    fn all(&self, ids: &[u64]) -> Result<()> {
        ensure!(!ids.is_empty(), "nothing chosen");
        let found = if let [id] = ids {
            self.element(*id).is_some()
        } else {
            let present: HashSet<u64> = self.elements.iter().map(|el| el.id).collect();
            ids.iter().all(|id| present.contains(id))
        };
        ensure!(found, "element not found");
        Ok(())
    }
}

impl DeckSession {
    /// Make several edits one undo step. When one of them fails, none stays.
    pub fn together<T>(&mut self, edits: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        self.batch(false, edits)
    }

    fn batch<T>(
        &mut self,
        continuing: bool,
        edits: impl FnOnce(&mut Self) -> Result<T>,
    ) -> Result<T> {
        if self.importing {
            return edits(self);
        }
        let dimensions = (self.width, self.height);
        let (slides, guides) = (self.slides.clone(), self.guides.lines.clone());
        self.importing = true;
        let done = edits(self);
        self.importing = false;
        // Apply attachments after the complete transform. A selection may
        // include both the targets and their connector in any order.
        if done.is_ok() {
            for slide in &mut self.slides {
                if !slide.elements.iter().any(|el| {
                    matches!(
                        el.kind,
                        ElementKind::Kept {
                            what: KeptKind::Connector,
                            ..
                        }
                    )
                }) {
                    continue;
                }
                let Some(old) = slides.iter().find(|s| s.id == slide.id) else {
                    continue;
                };
                let before: HashMap<_, _> = old.elements.iter().map(|el| (el.id, el)).collect();
                let changed: Vec<_> = slide
                    .elements
                    .iter()
                    .filter_map(|el| {
                        let was = before.get(&el.id)?;
                        ((el.bounds, el.rotation_deg, el.flip)
                            != (was.bounds, was.rotation_deg, was.flip))
                            .then_some(el.id)
                    })
                    .collect();
                slide.follow(&changed);
            }
        }
        let edited = std::mem::replace(&mut self.slides, slides);
        let lines = std::mem::replace(&mut self.guides.lines, guides);
        let resized = (self.width, self.height);
        (self.width, self.height) = dimensions;
        if done.is_ok()
            && (resized != dimensions || edited != self.slides || lines != self.guides.lines)
        {
            if continuing && self.is_dirty() && self.redo.is_empty() && self.can_undo() {
                // Keep the snapshot before the first key, but invalidate previews.
                self.revision = self.alloc_revision();
            } else {
                self.push_undo();
            }
            (self.width, self.height) = resized;
            self.slides = edited;
            self.guides.lines = lines;
            self.trim_history();
        }
        done
    }

    fn chosen(&self, index: usize, ids: &[u64]) -> Result<&EditableSlide> {
        let slide = self.slide(index).context("slide index out of range")?;
        slide.all(ids)?;
        Ok(slide)
    }

    /// A presentation with one object of a slide and nothing else.
    pub fn only(&self, index: usize, id: u64) -> Result<Self> {
        let mut copy = self.single_slide(index)?;
        copy.slides[0].elements.retain(|el| el.id == id);
        copy.slides[0].fit_paint_order();
        copy.slides[0].tidy_groups();
        // A shape without text gets a line, where the text is to be.
        if let Some(SlideElement {
            kind: ElementKind::Shape { paragraphs, .. },
            ..
        }) = copy.slides[0].elements.first_mut()
            && paragraphs.is_empty()
        {
            paragraphs.push(TextParagraph::plain("", 22., false));
        }
        Ok(copy)
    }

    pub fn delete_elements(&mut self, index: usize, ids: &[u64]) -> Result<()> {
        let selected = set(&self.chosen(index, ids)?.whole(ids));
        self.push_undo();
        let slide = &mut self.slides[index];
        slide.elements.retain(|el| !selected.contains(&el.id));
        slide.fit_paint_order();
        slide.tidy_groups();
        Ok(())
    }

    pub fn move_elements(&mut self, index: usize, ids: &[u64], dx: f32, dy: f32) -> Result<()> {
        self.nudge_elements(index, ids, dx, dy, None)
    }

    /// Continue a keyboard move only at the revision left by the preceding key.
    pub fn nudge_elements(
        &mut self,
        index: usize,
        ids: &[u64],
        dx: f32,
        dy: f32,
        previous: Option<u64>,
    ) -> Result<()> {
        let ids = self.chosen(index, ids)?.whole(ids);
        if (dx, dy) == (0., 0.) {
            return Ok(());
        }
        self.batch(previous == Some(self.revision), |s| {
            ids.iter()
                .try_for_each(|id| s.move_element(index, *id, dx, dy))
        })
    }

    /// Fit the upright box around the objects to `to`: each keeps its place
    /// and its share of the box.
    pub fn fit_elements(&mut self, index: usize, ids: &[u64], to: Box2) -> Result<()> {
        let slide = self.chosen(index, ids)?;
        let from = slide.frame(ids).context("nothing chosen")?;
        if from == to {
            return Ok(());
        }
        if (from.w, from.h) == (to.w, to.h) {
            return self.move_elements(index, ids, to.x - from.x, to.y - from.y);
        }
        validate_bounds(to)?;
        let (sx, sy) = (to.w / from.w, to.h / from.h);
        ensure!(sx.is_finite() && sy.is_finite(), "invalid size");
        self.together(|s| {
            for id in ids {
                let el = s.slides[index].element(*id).context("element not found")?;
                let b = el.bounds;
                let (cx, cy) = b.center();
                // An object on its side is as wide as the box is high.
                let turned = (45. ..135.).contains(&(el.rotation_deg.rem_euclid(180.)));
                let (sw, sh) = if turned { (sy, sx) } else { (sx, sy) };
                // A level line stays level.
                let scaled = |size: f32, by: f32| {
                    if size < 0.5 {
                        size
                    } else {
                        (size * by).max(1.)
                    }
                };
                let (w, h) = (scaled(b.w, sw), scaled(b.h, sh));
                let x = to.x + (cx - from.x) * sx - w / 2.;
                let y = to.y + (cy - from.y) * sy - h / 2.;
                s.resize_element(index, *id, Box2::new(x, y, w, h))?;
            }
            Ok(())
        })
    }

    /// Turn the objects about the middle of their box.
    pub fn turn_elements(&mut self, index: usize, ids: &[u64], degrees: f32) -> Result<()> {
        ensure!(degrees.is_finite(), "invalid rotation");
        let slide = self.chosen(index, ids)?;
        let (ox, oy) = slide.frame(ids).context("nothing chosen")?.center();
        let (sin, cos) = degrees.to_radians().sin_cos();
        self.together(|s| {
            for id in ids {
                let el = s.slides[index].element(*id).context("element not found")?;
                let angle = el.rotation_deg + degrees;
                let (cx, cy) = el.bounds.center();
                let (dx, dy) = (cx - ox, cy - oy);
                let to = (ox + dx * cos - dy * sin, oy + dx * sin + dy * cos);
                s.move_element(index, *id, to.0 - cx, to.1 - cy)?;
                s.rotate_element(index, *id, angle)?;
            }
            Ok(())
        })
    }

    /// Change the order. Inside of a group, objects move within the group.
    pub fn stack_elements(&mut self, index: usize, ids: &[u64], to: Stack) -> Result<()> {
        let slide = self.chosen(index, ids)?;
        let scope = slide.scope(ids).to_vec();
        let selected = set(ids);
        let inside = |el: &SlideElement| el.groups.starts_with(&scope);
        let start = slide
            .elements
            .iter()
            .position(inside)
            .context("element not found")?;
        let end = slide.elements.iter().rposition(inside).unwrap_or(start) + 1;
        let mut units: Vec<(bool, Option<u64>, Vec<SlideElement>)> = vec![];
        for el in &slide.elements[start..end] {
            let group = el.groups.get(scope.len()).copied();
            let chosen = selected.contains(&el.id);
            match units.last_mut() {
                Some((picked, last, unit)) if group.is_some() && *last == group => {
                    *picked |= chosen;
                    unit.push(el.clone());
                }
                _ => units.push((chosen, group, vec![el.clone()])),
            }
        }
        match to {
            Stack::Front => units.sort_by_key(|unit| unit.0),
            Stack::Back => units.sort_by_key(|unit| !unit.0),
            Stack::Forward => {
                for i in (1..units.len()).rev() {
                    if units[i - 1].0 && !units[i].0 {
                        units.swap(i - 1, i);
                    }
                }
            }
            Stack::Backward => {
                for i in 1..units.len() {
                    if units[i].0 && !units[i - 1].0 {
                        units.swap(i - 1, i);
                    }
                }
            }
        }
        let moved: HashSet<u64> = units
            .iter()
            .filter(|unit| unit.0)
            .flat_map(|unit| &unit.2)
            .map(|el| el.id)
            .collect();
        let ordered: Vec<_> = units.into_iter().flat_map(|unit| unit.2).collect();
        // The outermost object can still have a drawing that only the file has in the way.
        let next = (matches!(to, Stack::Front | Stack::Back)
            && scope.is_empty()
            && !slide.paint_order.is_empty())
        .then(|| outermost(&slide.paint_order, &moved, to == Stack::Front));
        if ordered == slide.elements[start..end]
            && next
                .as_deref()
                .is_none_or(|next| next == slide.paint_order.as_slice())
        {
            return Ok(());
        }
        let numbers =
            |elements: &[SlideElement]| -> Vec<u64> { elements.iter().map(|el| el.id).collect() };
        let mut was = numbers(&slide.elements[start..end]);
        let mut now = numbers(&ordered);
        self.push_undo();
        let slide = &mut self.slides[index];
        slide.elements.splice(start..end, ordered);
        match (next, to) {
            (Some(next), _) => slide.paint_order = Arc::new(next),
            _ if slide.paint_order.is_empty() => {}
            (None, Stack::Front | Stack::Forward) => {
                pass(Arc::make_mut(&mut slide.paint_order), &was, &now, &moved);
            }
            (None, Stack::Back | Stack::Backward) => {
                let order = Arc::make_mut(&mut slide.paint_order);
                order.reverse();
                was.reverse();
                now.reverse();
                pass(order, &was, &now, &moved);
                order.reverse();
            }
        }
        Ok(())
    }

    /// Make the chosen objects one group, where the front one of them is.
    pub fn group_elements(&mut self, index: usize, ids: &[u64]) -> Result<()> {
        let slide = self.chosen(index, ids)?;
        let units = slide.units(ids);
        ensure!(units.len() > 1, "a group needs two objects");
        let ids = units.concat();
        let selected = set(&ids);
        // PowerPoint has no tables in groups.
        ensure!(
            !slide
                .elements
                .iter()
                .any(|el| selected.contains(&el.id) && matches!(el.kind, ElementKind::Table { .. })),
            "a table can't be in a group"
        );
        let scope = slide.scope(&ids).to_vec();
        // The new group goes around the ones that are inside of it too.
        let deepest = slide
            .elements
            .iter()
            .filter(|el| selected.contains(&el.id))
            .map(|el| el.groups.len())
            .max()
            .unwrap_or(0);
        ensure!(deepest < MAX_GROUP_DEPTH, "too many groups");
        self.push_undo();
        let group = self.alloc_id();
        let elements = &mut self.slides[index].elements;
        let front = elements
            .iter()
            .rposition(|el| selected.contains(&el.id))
            .unwrap_or(0);
        let behind = elements[..=front]
            .iter()
            .filter(|el| !selected.contains(&el.id))
            .count();
        let (mut members, rest): (Vec<_>, Vec<_>) = std::mem::take(elements)
            .into_iter()
            .partition(|el| selected.contains(&el.id));
        for el in &mut members {
            el.groups.insert(scope.len(), group);
            el.group_info.insert(scope.len(), Default::default());
        }
        *elements = rest;
        elements.splice(behind..behind, members);
        self.slides[index].paint_together(&selected);
        Ok(())
    }

    /// Take the chosen groups apart, one level.
    pub fn ungroup_elements(&mut self, index: usize, ids: &[u64]) -> Result<()> {
        let slide = self.chosen(index, ids)?;
        ensure!(slide.grouped(ids), "not a group");
        let depth = slide.scope(ids).len();
        let selected = set(&slide.whole(ids));
        self.push_undo();
        for el in &mut self.slides[index].elements {
            if selected.contains(&el.id) && el.groups.len() > depth {
                el.groups.remove(depth);
                el.group_info.remove(depth);
            }
        }
        Ok(())
    }

    /// Bring objects to a line of the slide, or of the box around them.
    /// A single object always goes to a line of the slide.
    pub fn align_elements(
        &mut self,
        index: usize,
        ids: &[u64],
        to: Align,
        on_slide: bool,
    ) -> Result<()> {
        let slide = self.chosen(index, ids)?;
        let units = slide.units(ids);
        let page = Box2::new(0., 0., self.width, self.height);
        let within = if on_slide || units.len() < 2 {
            page
        } else {
            slide.frame(&units.concat()).context("nothing chosen")?
        };
        let moves = units
            .into_iter()
            .map(|unit| {
                let b = slide.frame(&unit).context("nothing chosen")?;
                let (dx, dy) = match to {
                    Align::Left => (within.x - b.x, 0.),
                    Align::Center => (within.center().0 - b.center().0, 0.),
                    Align::Right => (within.x + within.w - b.x - b.w, 0.),
                    Align::Top => (0., within.y - b.y),
                    Align::Middle => (0., within.center().1 - b.center().1),
                    Align::Bottom => (0., within.y + within.h - b.y - b.h),
                };
                Ok((unit, dx, dy))
            })
            .collect::<Result<Vec<_>>>()?;
        self.shift(index, moves)
    }

    /// Make the gaps between objects equal, over the slide or between the
    /// outer two.
    pub fn distribute_elements(
        &mut self,
        index: usize,
        ids: &[u64],
        across: bool,
        on_slide: bool,
    ) -> Result<()> {
        let slide = self.chosen(index, ids)?;
        let mut units = slide
            .units(ids)
            .into_iter()
            .map(|unit| {
                let b = slide.frame(&unit).context("nothing chosen")?;
                Ok(if across {
                    (unit, b.x, b.w)
                } else {
                    (unit, b.y, b.h)
                })
            })
            .collect::<Result<Vec<_>>>()?;
        ensure!(on_slide || units.len() > 2, "equal gaps need three objects");
        units.sort_by(|a, b| (a.1 + a.2 / 2.).total_cmp(&(b.1 + b.2 / 2.)));
        let (start, end) = if on_slide {
            (0., if across { self.width } else { self.height })
        } else {
            let far = |far: f32, unit: &(Vec<u64>, f32, f32)| far.max(unit.1 + unit.2);
            (
                units.iter().map(|unit| unit.1).fold(f32::MAX, f32::min),
                units.iter().fold(f32::MIN, far),
            )
        };
        let taken: f32 = units.iter().map(|unit| unit.2).sum();
        // On the slide, the outer objects keep the same gap to its edges.
        let gaps = if on_slide {
            units.len() + 1
        } else {
            units.len() - 1
        };
        let gap = (end - start - taken) / gaps as f32;
        let mut at = if on_slide { start + gap } else { start };
        let moves = units
            .into_iter()
            .map(|(unit, from, size)| {
                let by = at - from;
                at += size + gap;
                if across {
                    (unit, by, 0.)
                } else {
                    (unit, 0., by)
                }
            })
            .collect();
        self.shift(index, moves)
    }

    /// Exchange left and right positions throughout the deck, keeping
    /// text direction, artwork and spacing within each group intact.
    pub fn mirror_layout(&mut self) -> Result<()> {
        let width = self.width();
        self.together(|deck| {
            for index in 0..deck.slide_count() {
                let slide = &deck.slides()[index];
                for unit in slide.peers(&[]) {
                    if let Some(b) = deck.slides()[index].frame(&unit) {
                        let dx = width - 2. * b.center().0;
                        if dx.abs() > 1e-3 {
                            deck.move_elements(index, &unit, dx, 0.)?;
                        }
                    }
                }
            }
            Ok(())
        })
    }

    fn shift(&mut self, index: usize, moves: Vec<(Vec<u64>, f32, f32)>) -> Result<()> {
        self.together(|s| {
            for (unit, dx, dy) in moves {
                if dx.abs() > 1e-3 || dy.abs() > 1e-3 {
                    s.move_elements(index, &unit, dx, dy)?;
                }
            }
            Ok(())
        })
    }

    /// Copy objects a little lower and to the side; the copies are returned.
    pub fn duplicate_elements(&mut self, index: usize, ids: &[u64]) -> Result<Vec<u64>> {
        let slide = self.chosen(index, ids)?;
        let copies = slide.lift(ids);
        self.insert_elements(index, copies)
    }

    /// Copies are groups of their own.
    pub(super) fn renew_groups(&mut self, elements: &mut [SlideElement]) {
        let known = self.group_origins.clone();
        self.renumber(elements, &known);
    }

    /// Give groups numbers of this session. `known` has where they come from.
    pub(super) fn renumber(&mut self, elements: &mut [SlideElement], known: &Groups) {
        // Older ones stay older: that tells the one of the file from a copy.
        let old: std::collections::BTreeSet<u64> =
            elements.iter().flat_map(|el| &el.groups).copied().collect();
        let mut renewed: HashMap<u64, u64> = HashMap::new();
        for old in old {
            let new = self.alloc_id();
            renewed.insert(old, new);
            if let Some(origin) = known.get(&old) {
                self.group_origins.insert(new, origin.clone());
            }
        }
        for group in elements.iter_mut().flat_map(|el| &mut el.groups) {
            *group = renewed[&*group];
        }
    }

    /// Copy slides after the last of them, as one step.
    pub fn duplicate_slides(&mut self, slides: &[usize]) -> Result<usize> {
        let last = *slides.iter().max().context("nothing chosen")?;
        self.together(|s| {
            for (i, from) in slides.iter().enumerate() {
                let copy = s.duplicate_slide(*from)?;
                s.move_slide(copy, last + 1 + i)?;
            }
            Ok(last + 1)
        })
    }

    /// Delete slides as one step. One slide always stays.
    pub fn delete_slides(&mut self, slides: &[usize]) -> Result<()> {
        self.together(|s| {
            for index in slides.iter().rev() {
                s.delete_slide(*index)?;
            }
            Ok(())
        })
    }

    /// Drop an ordered selection on a slide. Moving forward places the
    /// block after the target, moving backward places it before the target.
    pub fn drop_slides(&mut self, indices: &[usize], target: usize) -> Result<usize> {
        let first = *indices.first().context("nothing chosen")?;
        ensure!(
            target < self.slide_count()
                && indices.last().is_some_and(|i| *i < self.slide_count())
                && indices.windows(2).all(|pair| pair[0] < pair[1]),
            "invalid slide selection"
        );
        if indices.contains(&target) {
            return Ok(first);
        }
        let at = target - indices.partition_point(|i| *i < target) + usize::from(first < target);
        self.push_undo();
        let mut block = Vec::with_capacity(indices.len());
        let mut rest = Vec::with_capacity(self.slides.len());
        for (i, mut slide) in self.slides.drain(..).enumerate() {
            if indices.get(block.len()) == Some(&i) {
                slide.moved = true;
                block.push(slide);
            } else {
                rest.push(slide);
            }
        }
        rest.splice(at..at, block);
        self.slides = rest;
        self.refresh_fields();
        Ok(at)
    }

    /// Move slides one place earlier or later. They stop at the end of the
    /// deck and keep their order.
    pub fn shift_slides(&mut self, slides: &[usize], earlier: bool) -> Result<()> {
        self.together(|s| {
            if earlier {
                let mut floor = 0;
                for &i in slides {
                    if i > floor {
                        s.move_slide(i, i - 1)?;
                        floor = i;
                    } else {
                        floor = i + 1;
                    }
                }
            } else {
                let mut ceiling = s.slide_count();
                for &i in slides.iter().rev() {
                    if i + 1 < ceiling {
                        s.move_slide(i, i + 1)?;
                        ceiling = i + 1;
                    } else {
                        ceiling = i;
                    }
                }
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A slide with objects 0 to 5, and a foreign drawing behind each of them and on top.
    fn mixed() -> (DeckSession, Vec<u64>) {
        let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let ids: Vec<_> = (0..6).map(|_| add(&mut s)).collect();
        let mut order = vec![PaintSlot::Foreign(0)];
        for (id, i) in ids.iter().zip(1..) {
            order.extend([PaintSlot::Editable(*id), PaintSlot::Foreign(i)]);
        }
        s.slides[0].paint_order = Arc::new(order);
        (s, ids)
    }

    fn add(s: &mut DeckSession) -> u64 {
        let kind = ElementKind::Shape {
            shape: ShapeKind::Rect,
            fill: Some([1, 2, 3, 255]),
            stroke: None,
            paragraphs: vec![],
        };
        s.add_element(0, Box2::new(0., 0., 10., 10.), kind).unwrap()
    }

    /// The order with the objects as numbers and the drawings as letters. Checks that it
    /// has all of both, in the order of the slide and of the file.
    fn painted(s: &DeckSession, ids: &[u64]) -> String {
        let slide = &s.slides[0];
        let mut elements = slide.elements.iter().map(|el| el.id);
        let mut foreign = 0..7;
        let mut out = String::new();
        for slot in slide.paint_order.iter() {
            match *slot {
                PaintSlot::Editable(id) => {
                    assert_eq!(elements.next(), Some(id));
                    let known = ids.iter().position(|old| *old == id);
                    out.push(known.map_or('+', |i| (b'0' + i as u8) as char));
                }
                PaintSlot::Foreign(i) => {
                    assert_eq!(foreign.next(), Some(i));
                    out.push((b'a' + i as u8) as char);
                }
            }
        }
        assert_eq!((elements.next(), foreign.next()), (None, None));
        out
    }

    #[test]
    fn every_edit_keeps_the_drawings_of_the_file_in_place() {
        use Stack::*;
        type Edit = fn(&mut DeckSession, &[u64]);
        let cases: [(Edit, &str); 11] = [
            (|_, _| {}, "a0b1c2d3e4f5g"),
            (
                |s, ids| s.stack_elements(0, &[ids[1], ids[3]], Front).unwrap(),
                "a0bc2de4f5g13",
            ),
            (
                |s, ids| s.stack_elements(0, &[ids[1], ids[3]], Back).unwrap(),
                "13a0bc2de4f5g",
            ),
            (
                |s, ids| s.stack_elements(0, &[ids[1], ids[5]], Forward).unwrap(),
                "a0bc21d3e4f5g",
            ),
            (
                |s, ids| s.stack_elements(0, &[ids[0], ids[3]], Backward).unwrap(),
                "a0b1c32de4f5g",
            ),
            (
                |s, _| {
                    add(s);
                },
                "a0b1c2d3e4f5g+",
            ),
            (
                |s, ids| s.delete_elements(0, &[ids[0], ids[2]]).unwrap(),
                "ab1cd3e4f5g",
            ),
            (
                |s, ids| s.group_elements(0, &[ids[1], ids[3]]).unwrap(),
                "a0bc2d13e4f5g",
            ),
            (
                // Past a whole group, and back.
                |s, ids| {
                    s.group_elements(0, &ids[1..3]).unwrap();
                    s.stack_elements(0, &ids[..1], Forward).unwrap();
                    s.stack_elements(0, &ids[..1], Backward).unwrap();
                },
                "abc012d3e4f5g",
            ),
            (
                // To the front of a group, and no farther.
                |s, ids| {
                    s.group_elements(0, &ids[1..4]).unwrap();
                    s.stack_elements(0, &ids[1..2], Front).unwrap();
                },
                "a0bcd231e4f5g",
            ),
            (
                |s, ids| {
                    s.group_elements(0, &ids[1..4]).unwrap();
                    s.ungroup_elements(0, &ids[1..4]).unwrap();
                    s.stack_elements(0, &ids[3..4], Backward).unwrap();
                },
                "a0bcd132e4f5g",
            ),
        ];
        for (i, (edit, expected)) in cases.into_iter().enumerate() {
            let (mut s, ids) = mixed();
            edit(&mut s, &ids);
            assert_eq!(painted(&s, &ids), expected, "case {i}");
        }
    }

    /// The outermost object can still have a drawing of the file in front of it or behind it.
    #[test]
    fn the_outermost_objects_go_past_the_drawings_of_the_file() {
        let cases: [(&[usize], Stack, &str); 4] = [
            (&[5], Stack::Front, "a0b1c2d3e4fg5"),
            (&[4, 5], Stack::Front, "a0b1c2d3efg45"),
            (&[0], Stack::Back, "0ab1c2d3e4f5g"),
            (&[0, 1], Stack::Back, "01abc2d3e4f5g"),
        ];
        for (chosen, to, expected) in cases {
            let (mut s, ids) = mixed();
            let chosen: Vec<_> = chosen.iter().map(|i| ids[*i]).collect();
            let (first, steps) = (s.slides.clone(), s.undo.len());
            s.stack_elements(0, &chosen, to).unwrap();
            assert_eq!(painted(&s, &ids), expected);
            assert_eq!(s.undo.len(), steps + 1, "{expected}");
            // They are there now.
            let (second, revision) = (s.slides.clone(), s.revision);
            s.stack_elements(0, &chosen, to).unwrap();
            assert_eq!((s.undo.len(), s.revision), (steps + 1, revision));
            assert!(
                s.slides == second && s.undo() && s.slides == first,
                "{expected}"
            );
            assert!(s.redo() && s.slides == second, "{expected}");
        }
    }

    #[test]
    fn many_objects_move_at_once_and_the_order_does_not_grow() {
        let (mut s, mut ids) = mixed();
        ids.extend((6..600).map(|_| add(&mut s)));
        let slots = s.slides[0].paint_order.len();
        let every_other =
            |first: usize| -> Vec<u64> { ids[first..].iter().step_by(2).copied().collect() };
        let (even, odd) = (every_other(0), every_other(1));
        for _ in 0..50 {
            s.stack_elements(0, &even, Stack::Back).unwrap();
            s.stack_elements(0, &even, Stack::Front).unwrap();
        }
        let numbers = |s: &DeckSession| -> Vec<u64> {
            let slots = s.slides[0].paint_order.iter();
            slots
                .filter_map(|slot| match slot {
                    PaintSlot::Editable(id) => Some(*id),
                    PaintSlot::Foreign(_) => None,
                })
                .collect()
        };
        assert_eq!(numbers(&s), [&odd[..], &even].concat());
        assert_eq!(s.slides[0].paint_order.len(), slots);
        assert!(s.history_bytes <= MAX_UNDO_BYTES);
        s.group_elements(0, &odd).unwrap();
        s.delete_elements(0, &even).unwrap();
        assert_eq!(numbers(&s), odd);
        assert_eq!(s.slides[0].paint_order.len(), slots - even.len());
    }

    /// A slide with one object in each of these groups, from the outermost one in.
    fn grouped(groups: impl IntoIterator<Item = Vec<u64>>) -> (DeckSession, Vec<u64>) {
        let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        add(&mut s);
        let model = s.slides[0].elements.pop().unwrap();
        let mut ids = vec![];
        for groups in groups {
            let id = s.alloc_id();
            ids.push(id);
            s.slides[0].elements.push(SlideElement {
                id,
                group_info: vec![Default::default(); groups.len()],
                groups,
                ..model.clone()
            });
        }
        (s, ids)
    }

    #[test]
    fn a_group_with_one_thing_in_it_goes_and_the_others_stay() {
        type Groups<'a> = &'a [&'a [u64]];
        let cases: [(Groups, Groups); 9] = [
            (&[&[1]], &[&[]]),
            (&[&[1], &[1]], &[&[1], &[1]]),
            // Nothing but a group.
            (&[&[1, 2], &[1, 2]], &[&[2], &[2]]),
            (&[&[1, 2, 3]], &[&[]]),
            (&[&[1, 2, 3], &[1, 2, 3]], &[&[3], &[3]]),
            // The object takes the place of its group, so there are still two.
            (&[&[1], &[1, 2]], &[&[1], &[1]]),
            (&[&[1, 2], &[1, 3]], &[&[1], &[1]]),
            (&[&[1, 2], &[1, 2], &[1]], &[&[1, 2], &[1, 2], &[1]]),
            (
                &[&[1, 2, 3], &[1, 2, 4], &[], &[5, 6]],
                &[&[2], &[2], &[], &[]],
            ),
        ];
        for (before, after) in cases {
            let (mut s, _) = grouped(before.iter().map(|groups| groups.to_vec()));
            s.slides[0].tidy_groups();
            for (el, groups) in s.slides[0].elements.iter().zip(after) {
                assert_eq!(&el.groups, groups, "{before:?}");
                assert_eq!(el.group_info.len(), groups.len(), "{before:?}");
            }
        }
    }

    #[test]
    fn hundreds_of_groups_are_chosen_and_taken_apart_at_once() {
        const PAIRS: u64 = 512;
        // Every other pair is in one more group, alone.
        let (mut s, ids) = grouped((0..2 * PAIRS).map(|i| {
            let pair = i / 2;
            let mut groups = vec![10_000 + pair];
            if pair.is_multiple_of(2) {
                groups.insert(0, 20_000 + pair);
            }
            groups
        }));
        let first: Vec<u64> = ids.iter().step_by(2).copied().collect();
        let pairs: Vec<Vec<u64>> = ids.chunks(2).map(<[u64]>::to_vec).collect();
        let slide = &s.slides[0];
        assert_eq!(slide.units(&ids), pairs);
        assert_eq!(slide.units(&first), pairs);
        assert_eq!(slide.peers(&[]), pairs);
        assert_eq!(slide.whole(&first), ids);

        s.delete_elements(0, &first[..200]).unwrap();
        s.ungroup_elements(0, &first[200..400]).unwrap();
        let left: Vec<u64> = s.slides[0].elements.iter().map(|el| el.id).collect();
        assert_eq!(left, ids[400..]);
        for (i, el) in s.slides[0].elements.iter().enumerate() {
            let pair = 200 + i as u64 / 2;
            let groups = if pair < 400 {
                vec![]
            } else {
                vec![10_000 + pair]
            };
            assert_eq!(el.groups, groups, "{pair}");
            assert_eq!(el.group_info.len(), groups.len(), "{pair}");
        }

        // One object of each pair.
        let slide = &mut s.slides[0];
        slide.elements.retain(|el| first.contains(&el.id));
        slide.tidy_groups();
        assert_eq!(slide.elements.len(), 312);
        let apart = |el: &SlideElement| el.groups.is_empty() && el.group_info.is_empty();
        assert!(slide.elements.iter().all(apart));
    }

    #[test]
    fn objects_in_place_of_others_are_where_those_were() {
        let (mut s, ids) = mixed();
        let slide = &mut s.slides[0];
        let old = slide.elements.remove(2);
        for id in [101, 102] {
            let at = slide.elements.len() - 3;
            slide
                .elements
                .insert(at, SlideElement { id, ..old.clone() });
        }
        slide.fit_paint_order();
        assert_eq!(painted(&s, &ids), "a0b1c++d3e4f5g");
    }

    #[test]
    fn the_paint_order_does_not_grow_and_counts_as_history() {
        let (mut s, ids) = mixed();
        let slots = s.slides[0].paint_order.len();
        let with = s.slides[0].approx_snapshot_bytes();
        let order = std::mem::take(&mut s.slides[0].paint_order);
        let without = s.slides[0].approx_snapshot_bytes();
        assert_eq!(with - without, slots * std::mem::size_of::<PaintSlot>());
        s.slides[0].paint_order = order;
        for _ in 0..1000 {
            s.send_to_back(0, ids[3]).unwrap();
            s.bring_to_front(0, ids[3]).unwrap();
        }
        assert_eq!(s.slides[0].paint_order.len(), slots);
        assert_eq!(painted(&s, &ids), "a0b1c2de4f5g3");
        let steps: usize = s.undo.iter().map(|step| step.bytes).sum();
        assert_eq!(steps, s.history_bytes);
        assert!(steps >= MAX_UNDO_STEPS * with && steps <= MAX_UNDO_BYTES);
    }
}
