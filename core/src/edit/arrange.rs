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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Front,
    Back,
}

/// Which objects of a slide were last brought to the front or the back. The order of the
/// objects does not say which of two of them moved, and so not on which side of it
/// something should be that only the file has. It is no part of how the slide looks.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stacked(Arc<HashMap<u64, Side>>);

impl Stacked {
    pub(crate) fn get(&self, id: u64) -> Option<Side> {
        self.0.get(&id).copied()
    }
}

impl PartialEq for Stacked {
    fn eq(&self, _: &Self) -> bool {
        true
    }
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
        let mut chosen = self.elements.iter().filter(|el| ids.contains(&el.id));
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
                .all(|el| ids.contains(&el.id))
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
        let mut units: Vec<Vec<u64>> = vec![];
        for el in self
            .elements
            .iter()
            .filter(|el| !el.kind.is_hidden() && el.groups.starts_with(scope))
        {
            if !units.iter().any(|unit| unit.contains(&el.id)) {
                units.push(self.members(el, scope.len()));
            }
        }
        units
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

    /// The chosen objects, each with its elements. A group is one object.
    pub fn units(&self, ids: &[u64]) -> Vec<Vec<u64>> {
        let depth = self.scope(ids).len();
        let mut units: Vec<Vec<u64>> = vec![];
        for el in &self.elements {
            if ids.contains(&el.id) && !units.iter().any(|unit| unit.contains(&el.id)) {
                units.push(self.members(el, depth));
            }
        }
        units
    }

    /// The chosen objects with all of each group that counts as one of them.
    /// A part of a group chosen with something outside means the whole group.
    pub fn whole(&self, ids: &[u64]) -> Vec<u64> {
        self.units(ids).concat()
    }

    /// Whether one of the chosen objects is a group.
    pub fn grouped(&self, ids: &[u64]) -> bool {
        let depth = self.scope(ids).len();
        self.elements
            .iter()
            .any(|el| ids.contains(&el.id) && el.groups.len() > depth)
    }

    /// The chosen objects on their own, out of the groups around them.
    pub(super) fn lift(&self, ids: &[u64]) -> Vec<SlideElement> {
        let depth = self.scope(ids).len();
        let mut lifted: Vec<_> = self
            .elements
            .iter()
            .filter(|el| ids.contains(&el.id))
            .cloned()
            .collect();
        for el in &mut lifted {
            el.groups.drain(..depth);
            el.group_info.drain(..depth);
        }
        lifted
    }

    /// Drop groups with a single object left in them.
    pub(super) fn tidy_groups(&mut self) {
        let alone = |elements: &[SlideElement]| {
            elements.iter().find_map(|el| {
                (0..el.groups.len()).find_map(|depth| {
                    let group = el.groups[depth];
                    let mut members = elements
                        .iter()
                        .filter(|other| other.groups.get(depth) == Some(&group));
                    let inner = el.groups.get(depth + 1);
                    members
                        .all(|other| {
                            other.id == el.id
                                || inner.is_some() && other.groups.get(depth + 1) == inner
                        })
                        .then_some(group)
                })
            })
        };
        while let Some(group) = alone(&self.elements) {
            for el in &mut self.elements {
                if let Some(depth) = el.groups.iter().position(|g| *g == group) {
                    el.groups.remove(depth);
                    el.group_info.remove(depth);
                }
            }
        }
    }

    fn all(&self, ids: &[u64]) -> Result<()> {
        ensure!(!ids.is_empty(), "nothing chosen");
        ensure!(
            ids.iter().all(|id| self.element(*id).is_some()),
            "element not found"
        );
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
        let ids = self.chosen(index, ids)?.whole(ids);
        self.push_undo();
        let slide = &mut self.slides[index];
        slide.elements.retain(|el| !ids.contains(&el.id));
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
            let chosen = ids.contains(&el.id);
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
        let side = match to {
            Stack::Front | Stack::Forward => Side::Front,
            Stack::Back | Stack::Backward => Side::Back,
        };
        let moved: Vec<_> = units
            .iter()
            .filter(|unit| unit.0)
            .flat_map(|unit| &unit.2)
            .map(|el| (el.id, side))
            .collect();
        let ordered: Vec<_> = units.into_iter().flat_map(|unit| unit.2).collect();
        if ordered == slide.elements[start..end] {
            return Ok(());
        }
        self.push_undo();
        let slide = &mut self.slides[index];
        slide.elements.splice(start..end, ordered);
        Arc::make_mut(&mut slide.stacked.0).extend(moved);
        Ok(())
    }

    /// Make the chosen objects one group, where the front one of them is.
    pub fn group_elements(&mut self, index: usize, ids: &[u64]) -> Result<()> {
        let slide = self.chosen(index, ids)?;
        let units = slide.units(ids);
        ensure!(units.len() > 1, "a group needs two objects");
        let ids = units.concat();
        // PowerPoint has no tables in groups.
        ensure!(
            !slide
                .elements
                .iter()
                .any(|el| ids.contains(&el.id) && matches!(el.kind, ElementKind::Table { .. })),
            "a table can't be in a group"
        );
        let scope = slide.scope(&ids).to_vec();
        // The new group goes around the ones that are inside of it too.
        let deepest = slide
            .elements
            .iter()
            .filter(|el| ids.contains(&el.id))
            .map(|el| el.groups.len())
            .max()
            .unwrap_or(0);
        ensure!(deepest < MAX_GROUP_DEPTH, "too many groups");
        self.push_undo();
        let group = self.alloc_id();
        let elements = &mut self.slides[index].elements;
        let front = elements
            .iter()
            .rposition(|el| ids.contains(&el.id))
            .unwrap_or(0);
        let behind = elements[..=front]
            .iter()
            .filter(|el| !ids.contains(&el.id))
            .count();
        let (mut members, rest): (Vec<_>, Vec<_>) = std::mem::take(elements)
            .into_iter()
            .partition(|el| ids.contains(&el.id));
        for el in &mut members {
            el.groups.insert(scope.len(), group);
            el.group_info.insert(scope.len(), Default::default());
        }
        *elements = rest;
        elements.splice(behind..behind, members);
        Ok(())
    }

    /// Take the chosen groups apart, one level.
    pub fn ungroup_elements(&mut self, index: usize, ids: &[u64]) -> Result<()> {
        let slide = self.chosen(index, ids)?;
        ensure!(slide.grouped(ids), "not a group");
        let depth = slide.scope(ids).len();
        let ids = slide.units(ids).concat();
        self.push_undo();
        for el in &mut self.slides[index].elements {
            if ids.contains(&el.id) && el.groups.len() > depth {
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
