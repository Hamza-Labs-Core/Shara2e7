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

/// An object with sides of its own: a mirrored text box looks the same, and
/// PowerPoint doesn't mirror tables, charts and diagrams.
fn flips(el: &SlideElement) -> bool {
    match &el.kind {
        ElementKind::Shape { shape, .. } => *shape != ShapeKind::TextBox,
        ElementKind::Image { .. } => true,
        ElementKind::Table { .. } => false,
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
}

impl DeckSession {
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
        for el in next {
            let id = el.id;
            *self.slides[index].element_mut(id)? = el;
        }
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
        (width, height): (bool, bool),
    ) -> Result<()> {
        let slide = self.slide(index).context("slide index out of range")?;
        let units = slide.units(ids);
        ensure!(units.len() > 1, "one size needs two objects");
        let first = units.iter().position(|unit| unit.contains(&lead));
        let first = first.unwrap_or(0);
        let want = slide.size_of(&units[first]).context("nothing chosen")?;
        let mut sizes = vec![];
        for (i, unit) in units.into_iter().enumerate() {
            if i == first {
                continue;
            }
            let old = slide.size_of(&unit).context("nothing chosen")?;
            let side = |on: bool, want: f32, old: f32| {
                if on && want >= FLAT && old >= FLAT {
                    want
                } else {
                    old
                }
            };
            let mut new = (side(width, want.0, old.0), side(height, want.1, old.1));
            let locked = unit.iter().filter_map(|id| slide.element(*id)).any(|el| {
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
