// SPDX-License-Identifier: MPL-2.0
//! The settings of text in its box, and text or boxes that fit themselves to
//! each other when one of them changes.
use super::{cells::measure, fragment::theme_behind, *};
use crate::{
    paint::Theme,
    typography::{Columns, Heights},
};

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

fn ready(el: &SlideElement) -> Option<Ready> {
    match &el.kind {
        ElementKind::Shape { shape, .. } => shape.ready(),
        _ => None,
    }
}

/// Where a shape has room for its text and the margins of it.
fn room(el: &SlideElement) -> Box2 {
    ready(el).map_or(el.bounds, |shape| shape.text_area(el.bounds))
}

/// How wide the text of an object is, and how high its lines are.
fn needs(el: &SlideElement, theme: Option<&Theme>, step: (i32, i32)) -> (f32, Heights) {
    #[cfg(test)]
    tests::MEASURED.set(tests::MEASURED.get() + 1);
    let frame = &el.text_frame;
    let width = Columns::of(frame).width(frame.area(room(el)).w);
    measure(text(el), width, theme, step, frame.wrap)
}

/// The step that is the closest to what a file says.
fn nearest(scale: i32, less: i32) -> usize {
    let far = |i: &usize| ((STEPS[*i].0 - scale).abs(), (STEPS[*i].1 - less).abs());
    (0..STEPS.len()).min_by_key(far).unwrap_or(0)
}

/// The first of the steps that fits. It is looked for from the one where it is
/// likely to be.
fn step(el: &SlideElement, theme: Option<&Theme>, from: usize) -> usize {
    let room = el.text_frame.area(room(el)).h;
    let count = usize::from(el.text_frame.columns);
    let fits = |step: usize| needs(el, theme, STEPS[step]).1.fit(count, room);
    let last = STEPS.len() - 1;
    let mut at = from.min(last);
    if fits(at) {
        while at > 0 && fits(at - 1) {
            at -= 1;
        }
    } else {
        while at < last {
            at += 1;
            if fits(at) {
                break;
            }
        }
    }
    at
}

/// What the step of a text goes by, and the step.
struct Fitted {
    kind: ElementKind,
    frame: TextFrame,
    size: (f32, f32),
    font: Option<String>,
    fonts: bool,
    step: usize,
}

thread_local! {
    /// Whoever types makes each text from the one before it, which does not
    /// have to be measured again.
    static LAST: std::cell::RefCell<Option<Fitted>> = const { std::cell::RefCell::new(None) };
}

#[cfg(not(target_arch = "wasm32"))]
fn fonts_are_read() -> bool {
    crate::fonts_are_read()
}

#[cfg(target_arch = "wasm32")]
fn fonts_are_read() -> bool {
    true
}

/// The same as [`step`], which remembers the last one.
fn fitted(el: &SlideElement, theme: Option<&Theme>, from: usize) -> usize {
    let size = (el.bounds.w, el.bounds.h);
    let frame = TextFrame {
        fit: Fit::SHRINK,
        ..el.text_frame
    };
    let font = theme.map(|theme| theme.minor.clone());
    let fonts = fonts_are_read();
    let known = LAST.with_borrow(|last| {
        let last = last.as_ref()?;
        let same = (last.size, last.fonts) == (size, fonts)
            && (last.frame, &last.font) == (frame, &font)
            && last.kind == el.kind;
        same.then_some(last.step)
    });
    if let Some(step) = known {
        return step;
    }
    let step = step(el, theme, from);
    LAST.set(Some(Fitted {
        kind: el.kind.clone(),
        frame,
        size,
        font,
        fonts,
        step,
    }));
    step
}

/// The size of text that changed. PowerPoint has measured the one of a file
/// with other fonts, so it goes as many steps on as it would here.
fn shrink(el: &SlideElement, was: &SlideElement, theme: Option<&Theme>) -> Fit {
    let Fit::Shrink { scale, less } = was.text_frame.fit else {
        let (scale, less) = STEPS[fitted(el, theme, 0)];
        return Fit::Shrink { scale, less };
    };
    let old = nearest(scale, less);
    let before = fitted(was, theme, old);
    let now = fitted(el, theme, before);
    if before == now {
        return was.text_frame.fit;
    }
    let to = if now == 0 {
        // There is room for all of it.
        0
    } else {
        (old + now).saturating_sub(before).min(STEPS.len() - 1)
    };
    let (scale, less) = STEPS[to];
    Fit::Shrink { scale, less }
}

/// How long a side has to be for `inside` to come to this. The room in a shape
/// can depend on its sides in any way, so it is looked for.
fn side_for(now: f32, wanted: f32, inside: impl Fn(f32) -> f32) -> f32 {
    let fits = |side: f32| (inside(side) - wanted).abs() < 0.01;
    if let Some(side) = [now, wanted].into_iter().find(|side| fits(*side)) {
        return side;
    }
    let (mut least, mut most) = (1., now.max(wanted));
    let mut tries = 0;
    while inside(most) < wanted {
        tries += 1;
        if tries > 8 {
            // It has no more room, however large it is.
            return now;
        }
        least = most;
        most *= 2.;
    }
    for _ in 0..30 {
        let middle = (least + most) / 2.;
        if inside(middle) < wanted {
            least = middle;
        } else {
            most = middle;
        }
    }
    most
}

/// Make the box as high as its text. How much its height changes is measured,
/// and not the height: a box from PowerPoint must not jump because the fonts
/// here are others.
fn grow(el: &mut SlideElement, was: &SlideElement, theme: Option<&Theme>) {
    let frame = el.text_frame;
    let lies = frame.lies();
    let along = |b: &Box2| if lies { b.w } else { b.h };
    let across = |b: &Box2| if lies { b.h } else { b.w };
    // What the room in the shape has to be for the text and its margins.
    let whole = |el: &SlideElement| {
        let (w, heights) = needs(el, theme, STEPS[0]);
        let h = heights.needed(el.text_frame.columns.into());
        let room = room(el);
        let area = el.text_frame.area(room);
        (w + across(&room) - area.w, h + along(&room) - area.h)
    };
    let grew = was.text_frame.fit == Fit::Grow
        && was.text_frame.turn == frame.turn
        && !text(was).is_empty();
    let mut b = el.bounds;
    // The room there was, and what it had to be.
    let mut before = None;
    if grew {
        let same = text(was) == text(el) && was.text_frame == frame && ready(was) == ready(el);
        if same && (!frame.wrap || across(&b) == across(&was.bounds)) {
            // Only its height was changed, and that is not up to anybody.
            if (b.w, b.h) != (was.bounds.w, was.bounds.h) {
                el.bounds = was.bounds;
            }
            return;
        }
        before = Some((room(was), whole(was)));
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
    }
    // How wide the text is can depend on how high the shape is, and the other
    // way round.
    let with = |wide: f32, high: f32| {
        let (w, h) = if lies { (high, wide) } else { (wide, high) };
        let mut el = el.clone();
        el.bounds = Box2::new(b.x, b.y, w, h);
        el
    };
    let (mut wide, mut high) = (across(&b), along(&b));
    for _ in 0..4 {
        let now = whole(&with(wide, high));
        let (mut w, mut h) = now;
        if let Some((had, old)) = &before {
            h = along(had) + (now.1 - old.1);
            if !was.text_frame.wrap {
                w = across(had) + (now.0 - old.0);
            }
        }
        let last = (wide, high);
        if !frame.wrap {
            wide = side_for(wide, w.max(1.), |wide| across(&room(&with(wide, high))));
        }
        high = side_for(high, h.max(1.), |high| along(&room(&with(wide, high))));
        if last == (wide, high) {
            break;
        }
    }
    let (more, wider) = (high - along(&b), wide - across(&b));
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
        let Ok(el) = self.element_mut(was.id) else {
            return;
        };
        let first = |el: &SlideElement| text(el).first().map(|line| line.rtl);
        if el.text_frame.columns > 1
            && first(el) != first(was)
            && let Some(rtl) = first(el)
        {
            // Whoever reads from the right starts there.
            el.text_frame.columns_rtl = rtl;
        }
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
            new.text_frame.fit = shrink(&new, was, theme);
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

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// How often a text was laid out to find out how high it is.
        pub(super) static MEASURED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    #[test]
    fn a_letter_in_a_long_text_takes_few_looks_at_it() {
        let sentence = "The harbour is open to all ships that come with the tide.";
        let mut words = [sentence; 60].join(" ");
        let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let line = |words: &str| vec![TextParagraph::plain(words, 18., false)];
        let kind = ElementKind::Shape {
            shape: ShapeKind::TextBox,
            fill: None,
            stroke: None,
            paragraphs: line(&words),
        };
        let id = s
            .add_element(0, Box2::new(60., 60., 400., 200.), kind)
            .unwrap();
        s.set_text_frame(0, &[id], |frame| frame.fit = Fit::SHRINK)
            .unwrap();
        MEASURED.set(0);
        let start = std::time::Instant::now();
        let letters = "and then they leave again";
        for letter in letters.chars() {
            words.push(letter);
            s.set_shape_paragraphs(0, id, line(&words)).unwrap();
        }
        println!("{:?} for {} letters", start.elapsed(), letters.len());
        // The size it has and the one above it, and now and then a new one.
        let looks = MEASURED.get();
        assert!(looks >= letters.len(), "{looks}");
        assert!(looks <= 2 * letters.len() + STEPS.len(), "{looks}");
    }
}
