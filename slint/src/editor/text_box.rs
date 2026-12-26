// SPDX-License-Identifier: MPL-2.0
//! How text stands in its box: the position, the margins, the fit, the columns
//! and the direction, for all the chosen shapes at once.
use super::{
    paragraph::{CENTIMETER, FURTHEST, number, short},
    *,
};
use shara2e7_core::edit::{Anchor, Fit, TextFrame, Turn};

/// The most columns that PowerPoint has.
const MOST_COLUMNS: f32 = 16.;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// The left, the top, the right or the bottom one.
    Margin(usize),
    Gap,
    Columns,
}

impl Kind {
    fn find(name: &str) -> Option<Self> {
        Some(match name {
            "left" => Self::Margin(0),
            "top" => Self::Margin(1),
            "right" => Self::Margin(2),
            "bottom" => Self::Margin(3),
            "gap" => Self::Gap,
            "columns" => Self::Columns,
            _ => return None,
        })
    }

    fn shown(self, frame: &TextFrame) -> String {
        match self {
            Self::Margin(side) => short(frame.margins[side] as f32 / CENTIMETER),
            Self::Gap => short(frame.gap as f32 / CENTIMETER),
            Self::Columns => frame.columns.to_string(),
        }
    }

    fn wrong(self, rtl: bool) -> &'static str {
        match (self, rtl) {
            (Self::Columns, false) => "Type a number of columns from 1 to 16.",
            (Self::Columns, true) => "اكتب عدد الأعمدة من 1 إلى 16.",
            (_, false) => "Type centimeters from 0 to 55.88.",
            (_, true) => "اكتب المسافة بالسنتيمتر من 0 إلى 55.88.",
        }
    }

    /// Columns as they are, and all else in EMU.
    fn read(self, text: &str) -> Option<i32> {
        let (value, unit) = number(text)?;
        if self == Self::Columns {
            let fits = (1. ..=MOST_COLUMNS).contains(&value) && value.fract() == 0.;
            return (fits && unit.is_empty()).then_some(value as i32);
        }
        let fits = (0. ..=FURTHEST).contains(&value);
        let unit = matches!(unit.as_str(), "" | "cm" | "سم");
        (fits && unit).then(|| (value * CENTIMETER).round() as i32)
    }

    fn change(self, frame: &mut TextFrame, to: i32) {
        let mut now = *frame;
        match self {
            Self::Margin(side) => now.margins[side] = to,
            Self::Gap => now.gap = to,
            Self::Columns => now.columns = to as u8,
        }
        // The file can be more exact than what is shown and typed.
        if self.shown(&now) != self.shown(frame) {
            *frame = now;
        }
    }
}

/// What a button of the menu does.
fn choice(kind: &str, value: &str) -> Option<fn(&mut TextFrame)> {
    let change: fn(&mut TextFrame) = match (kind, value) {
        ("anchor", "0") => |frame| frame.anchor = Anchor::Top,
        ("anchor", "1") => |frame| frame.anchor = Anchor::Middle,
        ("anchor", "2") => |frame| frame.anchor = Anchor::Bottom,
        ("fit", "0") => |frame| frame.fit = Fit::Overflow,
        // Text that is smaller already keeps its size.
        ("fit", "1") => |frame| {
            if !frame.fit.shrinks() {
                frame.fit = Fit::SHRINK;
            }
        },
        ("fit", "2") => |frame| frame.fit = Fit::Grow,
        ("wrap", "0") => |frame| frame.wrap = false,
        ("wrap", "1") => |frame| frame.wrap = true,
        ("turn", "0") => |frame| frame.turn = Turn::None,
        ("turn", "1") => |frame| frame.turn = Turn::Clockwise,
        ("turn", "2") => |frame| frame.turn = Turn::Counter,
        _ => return None,
    };
    Some(change)
}

/// What all of them have, or nothing.
fn common<T: PartialEq>(frames: &[&TextFrame], value: impl Fn(&TextFrame) -> T) -> Option<T> {
    let first = value(frames.first()?);
    let same = frames.iter().all(|frame| value(frame) == first);
    same.then_some(first)
}

/// What the menu shows of the chosen shapes. -1 stands for more than one value.
pub(super) fn describe(frames: &[&TextFrame], s: &mut Selection) {
    s.boxed = !frames.is_empty();
    let number = |value: &dyn Fn(&TextFrame) -> i32| common(frames, value).unwrap_or(-1);
    s.text_anchor = number(&|frame| match frame.anchor {
        Anchor::Top => 0,
        Anchor::Middle => 1,
        Anchor::Bottom => 2,
        Anchor::Spread => 3,
    });
    s.text_fit = number(&|frame| match frame.fit {
        Fit::Overflow => 0,
        Fit::Shrink { .. } => 1,
        Fit::Grow => 2,
    });
    s.text_wraps = number(&|frame| frame.wrap.into());
    s.text_turn = number(&|frame| match frame.turn {
        Turn::None => 0,
        Turn::Clockwise => 1,
        Turn::Counter => 2,
        Turn::Other => 3,
    });
    let shown = |kind: Kind| -> SharedString {
        let value = common(frames, |frame| kind.shown(frame));
        value.unwrap_or_default().into()
    };
    s.margin_left = shown(Kind::Margin(0));
    s.margin_top = shown(Kind::Margin(1));
    s.margin_right = shown(Kind::Margin(2));
    s.margin_bottom = shown(Kind::Margin(3));
    s.text_columns = shown(Kind::Columns);
    s.text_gap = shown(Kind::Gap);
}

impl State {
    /// The boxes of the chosen shapes that can have text.
    pub(super) fn text_frames(&self) -> Vec<&TextFrame> {
        let chosen = |el: &&SlideElement| self.chosen.contains(&el.id) && el.holds_text();
        let slide = self.current();
        let elements = slide.elements.iter().filter(chosen);
        elements.map(|el| &el.text_frame).collect()
    }
}

/// Set one of the values. Gives what is wrong with it, or nothing.
pub(super) fn apply(
    ui: &EditorWindow,
    state: &SharedState,
    kind: &str,
    value: &str,
) -> SharedString {
    let set = |change: &dyn Fn(&mut TextFrame)| {
        try_update(ui, state, |s| {
            let ids = s.chosen.clone();
            tracing::debug!("text frame setting");
            s.deck.set_text_frame(s.index, &ids, change)
        })
    };
    if let Some(change) = choice(kind, value) {
        return set(&change);
    }
    let Some(kind) = Kind::find(kind) else {
        return SharedString::default();
    };
    match kind.read(value) {
        Some(to) => set(&|frame| kind.change(frame, to)),
        None => kind.wrong(ui.get_ui_rtl()).into(),
    }
}

#[test]
fn values_as_people_type_them() {
    for (kind, text, value) in [
        (Kind::Margin(0), "0.25", Some(90_000)),
        (Kind::Margin(3), "٠٫٥ سم", Some(180_000)),
        (Kind::Gap, "1,5 cm", Some(540_000)),
        (Kind::Gap, "-1", None),
        (Kind::Margin(1), "56", None),
        (Kind::Margin(1), "1 pt", None),
        (Kind::Columns, "٣", Some(3)),
        (Kind::Columns, "16", Some(16)),
        (Kind::Columns, "17", None),
        (Kind::Columns, "1.5", None),
        (Kind::Columns, "0", None),
        (Kind::Columns, "2 cm", None),
    ] {
        assert_eq!(kind.read(text), value, "{text}");
    }
}

#[test]
fn a_value_that_is_shown_already_changes_nothing() {
    let was = TextFrame::default();
    let mut frame = was;
    let kind = Kind::Margin(0);
    assert_eq!(kind.shown(&frame), "0.25");
    kind.change(&mut frame, kind.read("0.25").unwrap());
    assert_eq!(frame, was);
    kind.change(&mut frame, kind.read("1").unwrap());
    assert_eq!(frame.margins[0], 360_000);
}

#[test]
fn boxes_that_are_not_alike_show_no_value() {
    let one = TextFrame::default();
    let mut two = one;
    choice("anchor", "2").unwrap()(&mut two);
    two.margins[0] = 0;
    let mut s = Selection::default();
    describe(&[&one, &two], &mut s);
    assert_eq!((s.text_anchor, s.text_fit), (-1, 0));
    assert_eq!(
        (s.margin_left.as_str(), s.margin_top.as_str()),
        ("", "0.13")
    );
    describe(&[], &mut s);
    assert!(!s.boxed);
}
