// SPDX-License-Identifier: MPL-2.0
//! The space between lines and around a paragraph, and its indents, as people
//! read and type them.
use super::*;
use crate::ParagraphFormat;
use shara2e7_core::edit::Space;

/// EMU in a centimeter.
pub(super) const CENTIMETER: f32 = 360_000.;
/// As far as PowerPoint puts a text: 22 inches.
pub(super) const FURTHEST: f32 = 55.88;
const MOST_POINTS: f32 = 1584.;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Lines,
    Before,
    After,
    Indent,
    First,
}

/// Up to two digits after the point, and none that say nothing.
pub(super) fn short(value: f32) -> String {
    let value = (value * 100.).round() / 100.;
    // Not a zero below zero.
    format!("{}", if value == 0. { 0. } else { value })
}

impl Kind {
    fn find(name: &str) -> Option<Self> {
        Some(match name {
            "lines" => Self::Lines,
            "before" => Self::Before,
            "after" => Self::After,
            "indent" => Self::Indent,
            "first-line" => Self::First,
            _ => return None,
        })
    }

    fn shown(self, line: &TextParagraph) -> String {
        let around = |space| match space {
            Space::Points(points) => short(points as f32 / 100.),
            Space::Percent(part) => format!("{}%", short(part as f32 / 1000.)),
        };
        match self {
            Self::Lines => match line.space.lines {
                Space::Percent(part) => short(part as f32 / 100_000.),
                Space::Points(points) => format!("{} pt", short(points as f32 / 100.)),
            },
            Self::Before => around(line.space.before),
            Self::After => around(line.space.after),
            Self::Indent => short(line.list.place().0 as f32 / CENTIMETER),
            Self::First => short(line.list.place().1 as f32 / CENTIMETER),
        }
    }

    fn wrong(self, rtl: bool) -> &'static str {
        match (self, rtl) {
            (Self::Lines, false) => {
                "Type a number of lines such as 1.5, or a height such as 18 pt."
            }
            (Self::Lines, true) => "اكتب عدد أسطر مثل 1.5، أو ارتفاعًا مثل 18 نقطة.",
            (Self::Before | Self::After, false) => {
                "Type points from 0 to 1584, or percent of a line such as 50%."
            }
            (Self::Before | Self::After, true) => {
                "اكتب عدد النقاط من 0 إلى 1584، أو نسبة من ارتفاع السطر مثل 50%."
            }
            (Self::Indent, false) => "Type centimeters from 0 to 55.88.",
            (Self::Indent, true) => "اكتب المسافة بالسنتيمتر من 0 إلى 55.88.",
            (Self::First, false) => {
                "Type centimeters up to 55.88, with a minus for a hanging line."
            }
            (Self::First, true) => "اكتب المسافة بالسنتيمتر حتى 55.88، بإشارة ناقص لسطر أول بارز.",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Amount {
    Space(Space),
    Emu(i32),
}

/// A number without its commas: 1,000 is a thousand, and 1,5 is one and a half.
fn grouped(number: &str) -> Option<String> {
    let whole = number.split('.').next()?;
    let mut parts = whole.trim_start_matches(['-', '+']).split(',');
    let first = parts.next()?;
    let thousands = (1..=3).contains(&first.len()) && first != "0";
    match number.matches(',').count() {
        0 => Some(number.to_owned()),
        _ if thousands && parts.all(|part| part.len() == 3) => Some(number.replace(',', "")),
        1 if !number.contains('.') => Some(number.replace(',', ".")),
        _ => None,
    }
}

/// The number and the unit after it, in the digits of any keyboard.
pub(super) fn number(text: &str) -> Option<(f32, String)> {
    let clean = |c| match c {
        '٫' => '.',
        '٬' => ',',
        '−' => '-',
        '٪' => '%',
        c => lists::western(c).to_ascii_lowercase(),
    };
    // Signs that only turn the text around come along from the clipboard.
    let turns = |c: &char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{61c}');
    let text: String = text
        .trim()
        .chars()
        .filter(|c| !turns(c))
        .map(clean)
        .collect();
    let end = text
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '+')))
        .unwrap_or(text.len());
    let value: f32 = grouped(&text[..end])?.parse().ok()?;
    Some((value, text[end..].trim().to_owned()))
}

fn read(kind: Kind, text: &str) -> Option<Amount> {
    let (value, unit) = number(text)?;
    let unit = match unit.as_str() {
        "" => None,
        "pt" | "نقطة" | "نقاط" => Some("pt"),
        "cm" | "سم" => Some("cm"),
        "%" => Some("%"),
        _ => return None,
    };
    let points = || {
        let fits = (0. ..=MOST_POINTS).contains(&value);
        fits.then(|| Space::Points((value * 100.).round() as i32))
    };
    let percent = |value: f32| Space::Percent((value * 1000.).round() as i32);
    let space = match (kind, unit) {
        (Kind::Lines, None) if (0.1..=9.99).contains(&value) => percent(value * 100.),
        (Kind::Lines, Some("%")) if (10. ..=999.).contains(&value) => percent(value),
        (Kind::Lines, Some("pt")) if value >= 1. => points()?,
        (Kind::Before | Kind::After, None | Some("pt")) => points()?,
        (Kind::Before | Kind::After, Some("%")) if (0. ..=999.).contains(&value) => percent(value),
        (Kind::Indent | Kind::First, None | Some("cm")) => {
            let least = if kind == Kind::First { -FURTHEST } else { 0. };
            let fits = (least..=FURTHEST).contains(&value);
            return fits.then(|| Amount::Emu((value * CENTIMETER).round() as i32));
        }
        _ => return None,
    };
    Some(Amount::Space(space))
}

fn change(line: &mut TextParagraph, kind: Kind, to: Amount) {
    let mut now = line.clone();
    match (kind, to) {
        (Kind::Lines, Amount::Space(space)) => now.space.lines = space,
        (Kind::Before, Amount::Space(space)) => now.space.before = space,
        (Kind::After, Amount::Space(space)) => now.space.after = space,
        (Kind::Indent, Amount::Emu(emu)) => now.list.indent(emu),
        (Kind::First, Amount::Emu(emu)) => now.list.indent_first(emu),
        _ => return,
    }
    // The file can be more exact than what is shown and typed.
    if kind.shown(&now) != kind.shown(line) {
        *line = now;
    }
}

/// What the menu shows of the chosen lines.
pub(super) fn describe(lines: &[&TextParagraph], s: &mut Selection) {
    let common = |kind: Kind| -> SharedString {
        let mut all = lines.iter().map(|line| kind.shown(line));
        let first = all.next().unwrap_or_default();
        if all.all(|other| other == first) {
            first.into()
        } else {
            SharedString::default()
        }
    };
    let lines = common(Kind::Lines);
    // The window has its own word for points.
    let exact = lines.strip_suffix(" pt");
    s.lines_exact = exact.is_some();
    s.lines = exact.unwrap_or(&lines).into();
    s.before = common(Kind::Before);
    s.after = common(Kind::After);
    s.indent = common(Kind::Indent);
    s.first_line = common(Kind::First);
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.global::<ParagraphFormat>().on_apply(move |kind, value| {
        let open = |ui: &EditorWindow| {
            !ui.get_update_installing() && !ui.get_read_only() && !ui.get_presenting()
        };
        let Some(ui) = weak.upgrade().filter(open) else {
            return SharedString::default();
        };
        if !ui.invoke_flush() {
            return ui.get_error();
        }
        if let Some(kind) = kind.strip_prefix("box-") {
            return text_box::apply(&ui, &shared, kind, &value);
        }
        if kind == "start" {
            // The list can be gone since the number was typed.
            if !ui.get_selection().numbered {
                return SharedString::default();
            }
            return lists::begin(&ui, &shared, &value);
        }
        let Some(kind) = Kind::find(&kind) else {
            return SharedString::default();
        };
        let rtl = ui.get_ui_rtl();
        let Some(to) = read(kind, &value) else {
            return kind.wrong(rtl).into();
        };
        try_update(&ui, &shared, |s| {
            s.lines(rtl, |lines| {
                for line in lines {
                    change(line, kind, to);
                }
            })
        })
    });
}

#[test]
fn amounts_as_people_type_them() {
    let percent = |part| Some(Amount::Space(Space::Percent(part)));
    let points = |points| Some(Amount::Space(Space::Points(points)));
    for (kind, text, amount) in [
        (Kind::Lines, "1.5", percent(150_000)),
        (Kind::Lines, "١٫٥", percent(150_000)),
        (Kind::Lines, "1,15", percent(115_000)),
        (Kind::Lines, "90%", percent(90_000)),
        (Kind::Lines, "18 pt", points(1800)),
        (Kind::Lines, "18 نقطة", points(1800)),
        (Kind::Lines, "18", None),
        (Kind::Lines, "1,000", None),
        (Kind::Before, "1,000", points(100_000)),
        (Kind::Before, "١٬٠٠٠", points(100_000)),
        (Kind::Before, "0,125", points(13)),
        (Kind::Before, "1,5", points(150)),
        (Kind::Before, "1,00,5", None),
        (Kind::Lines, "0", None),
        (Kind::Before, "6", points(600)),
        (Kind::After, " 4.5PT ", points(450)),
        (Kind::After, "20%", percent(20_000)),
        (Kind::After, "1585", None),
        (Kind::After, "-1", None),
        (Kind::After, "2 cm", None),
        (Kind::Indent, "1.27", Some(Amount::Emu(457_200))),
        (Kind::Indent, "1 سم", Some(Amount::Emu(360_000))),
        (Kind::Indent, "-1", None),
        (Kind::First, "\u{200e}−1", Some(Amount::Emu(-360_000))),
        (Kind::First, "56", None),
        (Kind::First, "NaN", None),
        (Kind::First, "", None),
        (Kind::First, "1 2", None),
    ] {
        assert_eq!(read(kind, text), amount, "{text}");
    }
}

#[test]
fn what_is_shown_can_be_typed() {
    let mut line = TextParagraph::plain("I", 18., false);
    line.space.lines = Space::Points(1850);
    line.space.after = Space::Percent(20_000);
    line.list.indent(457_200);
    line.list.indent_first(-252_000);
    let all = [
        (Kind::Lines, "18.5 pt"),
        (Kind::Before, "0"),
        (Kind::After, "20%"),
        (Kind::Indent, "1.27"),
        (Kind::First, "-0.7"),
    ];
    for (kind, text) in all {
        assert_eq!(kind.shown(&line), text);
        // The same again changes nothing, also where less is shown.
        let was = line.clone();
        change(&mut line, kind, read(kind, text).unwrap());
        assert_eq!(line, was);
    }
}
