// SPDX-License-Identifier: MPL-2.0
//! The settings of text in its box, and text or boxes that fit themselves to
//! each other when one of them changes.
use super::{cells::measure, fragment::theme_behind, *};
use crate::{paint::Theme, typography::Columns};

/// The sizes PowerPoint tries one after the other: the letters, and what is
/// taken away between the lines.
const STEPS: [(i32, i32); 13] = [
    (100_000, 0),
    (100_000, 10_000),
    (92_500, 10_000),
    (92_500, 20_000),
    (85_000, 20_000),
    (77_500, 20_000),
    (70_000, 20_000),
    (62_500, 20_000),
    (55_000, 20_000),
    (47_500, 20_000),
    (40_000, 20_000),
    (32_500, 20_000),
    (25_000, 20_000),
];

fn text(el: &SlideElement) -> &[TextParagraph] {
    match &el.kind {
        ElementKind::Shape { paragraphs, .. } => paragraphs,
        _ => &[],
    }
}

/// How wide and how high the text of an object is.
fn needs(el: &SlideElement, theme: Option<&Theme>, step: (i32, i32)) -> (f32, f32) {
    let frame = &el.text_frame;
    let columns = Columns::of(frame);
    let width = columns.width(frame.area(el.bounds).w);
    let (w, h) = measure(text(el), width, theme, step, frame.wrap);
    (w, h / columns.count as f32)
}

/// The first of the steps that fits.
fn step(el: &SlideElement, theme: Option<&Theme>) -> usize {
    let room = el.text_frame.area(el.bounds).h + 0.5;
    let high = |step: &(i32, i32)| needs(el, theme, *step).1 > room;
    STEPS.partition_point(high).min(STEPS.len() - 1)
}

/// Make the box as high as its text. How much its height changes is measured,
/// and not the height: a box from PowerPoint must not jump because the fonts
/// here are others.
fn grow(el: &mut SlideElement, was: &SlideElement, theme: Option<&Theme>) {
    let frame = el.text_frame;
    let lies = frame.lies();
    let along = |b: &Box2| if lies { b.w } else { b.h };
    let across = |b: &Box2| if lies { b.h } else { b.w };
    let whole = |el: &SlideElement| {
        let (w, h) = needs(el, theme, STEPS[0]);
        let area = el.text_frame.area(el.bounds);
        (
            w + across(&el.bounds) - area.w,
            h + along(&el.bounds) - area.h,
        )
    };
    let now = whole(el);
    let grew = was.text_frame.fit == Fit::Grow
        && was.text_frame.turn == frame.turn
        && !text(was).is_empty();
    let mut wide = across(&el.bounds);
    let mut high = now.1;
    let mut b = el.bounds;
    if grew {
        let same = text(was) == text(el) && was.text_frame == frame;
        if same && (!frame.wrap || across(&b) == across(&was.bounds)) {
            // Only its height was changed, and that is not up to anybody.
            if (b.w, b.h) != (was.bounds.w, was.bounds.h) {
                el.bounds = was.bounds;
            }
            return;
        }
        let before = whole(was);
        high = along(&was.bounds) + now.1 - before.1;
        // The side that somebody moved goes back before the text decides.
        let old = was.bounds;
        if lies {
            if (b.x + b.w - old.x - old.w).abs() < 0.01 {
                b.x = old.x;
            }
            b.w = old.w;
        } else {
            if (b.y + b.h - old.y - old.h).abs() < 0.01 {
                b.y = old.y;
            }
            b.h = old.h;
        }
        if !frame.wrap && !was.text_frame.wrap {
            wide = across(&was.bounds) + now.0 - before.0;
        } else if !frame.wrap {
            wide = now.0;
        }
    } else if !frame.wrap {
        wide = now.0;
    }
    let (more, wider) = (high.max(1.) - along(&b), wide.max(1.) - across(&b));
    // The side the text stands at stays where it is.
    let down = more
        * match frame.anchor {
            Anchor::Top | Anchor::Spread => 0.5,
            Anchor::Middle => 0.,
            Anchor::Bottom => -0.5,
        };
    let beside = wider
        * match text(el).first().map(|line| line.align) {
            Some(TextAlign::Right) => -0.5,
            Some(TextAlign::Center) => 0.,
            _ => 0.5,
        };
    let (dx, dy) = match frame.turn {
        Turn::Clockwise => (-down, beside),
        Turn::Counter => (down, -beside),
        _ => (beside, down),
    };
    let (sin, cos) = el.rotation_deg.to_radians().sin_cos();
    let (cx, cy) = b.center();
    let (cx, cy) = (cx + dx * cos - dy * sin, cy + dx * sin + dy * cos);
    let (w, h) = if lies {
        (b.w + more, b.h + wider)
    } else {
        (b.w + wider, b.h + more)
    };
    el.bounds = Box2::new(cx - w / 2., cy - h / 2., w, h);
}

impl EditableSlide {
    /// Fit an object again that is another one than it was.
    pub(super) fn refit(&mut self, was: &SlideElement) {
        let Some(el) = self.element(was.id) else {
            return;
        };
        let size = |el: &SlideElement| (el.bounds.w, el.bounds.h);
        let same = size(el) == size(was) && el.text_frame == was.text_frame && el.kind == was.kind;
        if same || el.text_frame.fit == Fit::Overflow || text(el).is_empty() {
            return;
        }
        let theme = theme_behind(self);
        let theme = theme.as_ref();
        let mut new = el.clone();
        if new.text_frame.fit.shrinks() {
            let now = step(&new, theme);
            // PowerPoint has measured it with the fonts of the file. That
            // counts as long as nothing changes here.
            if !was.text_frame.fit.shrinks() || step(was, theme) != now {
                let (scale, less) = STEPS[now];
                new.text_frame.fit = Fit::Shrink { scale, less };
            }
        } else {
            grow(&mut new, was, theme);
        }
        if validate_bounds(new.bounds).is_ok()
            && let Ok(el) = self.element_mut(was.id)
        {
            *el = new;
        }
    }
}

impl SlideElement {
    /// Whether it is a shape that can have text.
    pub fn holds_text(&self) -> bool {
        matches!(&self.kind, ElementKind::Shape { shape, .. } if *shape != ShapeKind::Line)
    }
}

impl DeckSession {
    /// Change how text stands in the chosen shapes, as one step. Other objects
    /// stay as they are.
    pub fn set_text_frame(
        &mut self,
        index: usize,
        ids: &[u64],
        change: impl Fn(&mut TextFrame),
    ) -> Result<()> {
        self.together(|s| {
            let slide = s.slides.get_mut(index).context("invalid slide")?;
            for id in ids {
                let el = slide.element_mut(*id)?;
                if !el.holds_text() {
                    continue;
                }
                let was = el.clone();
                let mut now = was.text_frame;
                change(&mut now);
                if now.columns != was.text_frame.columns
                    && let Some(line) = text(el).first()
                {
                    // Whoever reads from the right starts there.
                    now.columns_rtl = line.rtl;
                }
                ensure!(now.valid(), "invalid text box");
                el.text_frame = now;
                slide.refit(&was);
            }
            Ok(())
        })
    }
}
