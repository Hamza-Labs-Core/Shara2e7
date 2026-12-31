// SPDX-License-Identifier: MPL-2.0
//! Mirrored objects, and objects of one size.
use super::*;

/// How an object is mirrored in its own box, before it is turned.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flip {
    /// Left and right have changed places.
    pub across: bool,
    /// Top and bottom have changed places. Text is upside down then.
    pub down: bool,
}

impl Flip {
    pub fn is_none(self) -> bool {
        self == Self::default()
    }
}

impl Crop {
    /// The cuts at the sides where people see them, or back from there.
    pub fn seen(self, flip: Flip) -> Self {
        let mut out = self;
        if flip.across {
            (out.left, out.right) = (self.right, self.left);
        }
        if flip.down {
            (out.top, out.bottom) = (self.bottom, self.top);
        }
        out
    }
}

/// PowerPoint doesn't mirror tables, charts and diagrams.
fn flips(el: &SlideElement) -> bool {
    match &el.kind {
        ElementKind::Shape { .. } | ElementKind::Image { .. } => true,
        ElementKind::Chart(_) | ElementKind::SmartArt(_) | ElementKind::Table { .. } => false,
        ElementKind::Kept { what, hidden, .. } => {
            !hidden
                && matches!(
                    what,
                    KeptKind::Connector | KeptKind::Picture | KeptKind::Group
                )
        }
    }
}

/// Closer to standing on its side than upright.
fn on_side(el: &SlideElement) -> bool {
    (45. ..135.).contains(&el.rotation_deg.rem_euclid(180.))
}

/// How wide and how high an object looks.
fn sides(el: &SlideElement) -> (f32, f32) {
    let b = el.bounds;
    if on_side(el) { (b.h, b.w) } else { (b.w, b.h) }
}

/// Objects that belong together, and how wide and high they get.
type Resized = (Vec<u64>, (f32, f32));

/// A line has no height, and gets none.
const FLAT: f32 = 0.5;

impl EditableSlide {
    /// Whether one of the chosen objects can be mirrored.
    pub fn can_flip(&self, ids: &[u64]) -> bool {
        self.elements
            .iter()
            .any(|el| ids.contains(&el.id) && flips(el))
    }

    fn size_of(&self, unit: &[u64]) -> Option<(f32, f32)> {
        match unit {
            [one] => self.element(*one).map(sides),
            _ => self.frame(unit).map(|b| (b.w, b.h)),
        }
    }

    /// Whether the size of the object `lead` changes one of the others.
    pub fn can_match(&self, ids: &[u64], lead: u64, sides: (bool, bool)) -> bool {
        self.matched(ids, lead, sides)
            .is_ok_and(|sizes| !sizes.is_empty())
    }

    /// The objects and groups whose size changes, with the new one.
    fn matched(
        &self,
        ids: &[u64],
        lead: u64,
        (width, height): (bool, bool),
    ) -> Result<Vec<Resized>> {
        let units = self.units(ids);
        ensure!(units.len() > 1, "one size needs two objects");
        let first = units.iter().position(|unit| unit.contains(&lead));
        let first = first.unwrap_or(0);
        let want = self.size_of(&units[first]).context("nothing chosen")?;
        let mut sizes = vec![];
        for (i, unit) in units.into_iter().enumerate() {
            if i == first {
                continue;
            }
            let old = self.size_of(&unit).context("nothing chosen")?;
            let side = |on: bool, want: f32, old: f32| {
                if on && want >= FLAT && old >= FLAT {
                    want
                } else {
                    old
                }
            };
            let mut new = (side(width, want.0, old.0), side(height, want.1, old.1));
            let locked = unit.iter().filter_map(|id| self.element(*id)).any(|el| {
                matches!(
                    el.kind,
                    ElementKind::Image {
                        lock_ratio: true,
                        ..
                    }
                )
            });
            if locked {
                let (sx, sy) = (new.0 / old.0, new.1 / old.1);
                let by = match (width, height) {
                    (true, false) => sx,
                    (false, true) => sy,
                    _ => sx.min(sy),
                };
                new = (old.0 * by, old.1 * by);
            }
            if (new.0 - old.0).abs() > 1e-3 || (new.1 - old.1).abs() > 1e-3 {
                sizes.push((unit, new));
            }
        }
        Ok(sizes)
    }
}

impl EditableSlide {
    pub(crate) fn reads_rtl(&self) -> bool {
        self.layout_rtl.unwrap_or_else(|| self.content_rtl())
    }

    pub(crate) fn content_rtl(&self) -> bool {
        self.elements
            .iter()
            .find_map(|el| match &el.kind {
                ElementKind::Shape { paragraphs, .. } => paragraphs.first().map(|p| p.rtl),
                ElementKind::Table { rtl, .. } => Some(*rtl),
                ElementKind::Chart(chart) => Some(chart.rtl),
                ElementKind::SmartArt(art) => Some(art.rtl),
                _ => None,
            })
            .unwrap_or(false)
    }

    fn turn(&mut self, width: f32, rtl: bool) {
        let mirror = self.reads_rtl() != rtl;
        self.layout_rtl = Some(rtl);
        if mirror {
            self.motion.mirror_horizontal();
        }
        let paragraph = |p: &mut TextParagraph| {
            if mirror || p.rtl != rtl {
                p.align = match p.align {
                    TextAlign::Left => TextAlign::Right,
                    TextAlign::Right => TextAlign::Left,
                    other => other,
                };
            }
            p.rtl = rtl;
        };
        for el in &mut self.elements {
            if mirror {
                el.bounds.x = (width - el.bounds.w) - el.bounds.x;
                // Groups store their members in slide coordinates. Reflect each
                // member once, including the joint sites of connected shapes.
                if matches!(
                    el.kind,
                    ElementKind::Shape { .. }
                        | ElementKind::Kept {
                            what: KeptKind::Connector,
                            ..
                        }
                ) {
                    el.rotation_deg = (-el.rotation_deg).rem_euclid(360.);
                    el.flip.across = !el.flip.across;
                }
            }
            match &mut el.kind {
                ElementKind::Shape { paragraphs, .. } => paragraphs.iter_mut().for_each(paragraph),
                ElementKind::Chart(chart) => chart.rtl = rtl,
                ElementKind::SmartArt(art) => art.rtl = rtl,
                ElementKind::Table {
                    rtl: direction,
                    rows,
                    ..
                } => {
                    // Column widths and merged cells remain in logical order.
                    *direction = rtl;
                    for cell in rows.iter_mut().flat_map(|row| &mut row.cells) {
                        cell.paragraphs.iter_mut().for_each(paragraph);
                    }
                }
                _ => {}
            }
        }
    }
}

impl DeckSession {
    /// Convert the requested slides in one undo step. Repeating a direction
    /// leaves already converted slides and the redo stack alone.
    pub fn turn_slides(&mut self, indices: &[usize], rtl: bool) -> Result<usize> {
        let mut changes = Vec::new();
        for index in indices
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
        {
            let old = self.slide(index).context("slide index out of range")?;
            let mut slide = old.clone();
            slide.turn(self.width(), rtl);
            if old.reads_rtl() == rtl && slide.elements == old.elements {
                continue;
            }
            for el in &slide.elements {
                validate_bounds(el.bounds)?;
            }
            changes.push((index, slide));
        }
        let count = changes.len();
        if count > 0 {
            self.push_undo();
            for (index, slide) in changes {
                self.slides[index] = slide;
            }
        }
        Ok(count)
    }

    /// Mirror each of the chosen objects about its own middle: left and right
    /// change places, or top and bottom. A group goes with all that is in it.
    pub fn flip_elements(&mut self, index: usize, ids: &[u64], across: bool) -> Result<()> {
        let slide = self.slide(index).context("slide index out of range")?;
        ensure!(slide.can_flip(ids), "nothing to mirror");
        let mut next = vec![];
        for unit in slide.units(ids) {
            if !slide.can_flip(&unit) {
                continue;
            }
            let (ox, oy) = slide.frame(&unit).context("nothing chosen")?.center();
            for id in unit {
                let el = slide.element(id).context("element not found")?;
                let mut el = el.clone();
                if across {
                    el.bounds.x = 2. * ox - el.bounds.x - el.bounds.w;
                } else {
                    el.bounds.y = 2. * oy - el.bounds.y - el.bounds.h;
                }
                validate_bounds(el.bounds)?;
                // A mirrored turn goes the other way round.
                el.rotation_deg = (-el.rotation_deg).rem_euclid(360.);
                if flips(&el) {
                    if across {
                        el.flip.across = !el.flip.across;
                    } else {
                        el.flip.down = !el.flip.down;
                    }
                }
                next.push(el);
            }
        }
        self.push_undo();
        let changed: Vec<_> = next.iter().map(|el| el.id).collect();
        for el in next {
            let id = el.id;
            *self.slides[index].element_mut(id)? = el;
        }
        self.slides[index].follow(&changed);
        Ok(())
    }

    /// Give the chosen objects the width, the height or both of the object
    /// `lead` is part of. Their upper left corners stay. One with locked
    /// proportions keeps them.
    pub fn match_sizes(
        &mut self,
        index: usize,
        ids: &[u64],
        lead: u64,
        sides: (bool, bool),
    ) -> Result<()> {
        let slide = self.slide(index).context("slide index out of range")?;
        let sizes = slide.matched(ids, lead, sides)?;
        self.together(|s| {
            for (unit, (w, h)) in sizes {
                let slide = &s.slides[index];
                let from = slide.frame(&unit).context("nothing chosen")?;
                let [id] = unit[..] else {
                    s.fit_elements(index, &unit, Box2::new(from.x, from.y, w, h))?;
                    continue;
                };
                let el = slide.element(id).context("element not found")?;
                let b = el.bounds;
                let (w, h) = if on_side(el) { (h, w) } else { (w, h) };
                s.resize_element(index, id, Box2::new(b.x, b.y, w, h))?;
                let now = s.slides[index].frame(&unit).context("nothing chosen")?;
                s.move_element(index, id, from.x - now.x, from.y - now.y)?;
            }
            Ok(())
        })
    }
}
