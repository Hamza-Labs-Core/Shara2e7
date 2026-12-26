// SPDX-License-Identifier: MPL-2.0
//! The space between lines and around a paragraph, and its indents, as people
//! read and type them.
use super::*;
use crate::ParagraphFormat;
use shara2e7_core::edit::{Space, TabAlignment, TabStop};

/// EMU in a centimeter.
pub(super) const CENTIMETER: f32 = 360_000.;
/// As far as PowerPoint puts a text: 22 inches.
pub(super) const FURTHEST: f32 = 55.88;
const MOST_POINTS: f64 = 1584.;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Lines,
    Before,
    After,
    Indent,
    AfterIndent,
    Tabs,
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
            "after-indent" => Self::AfterIndent,
            "tabs" => Self::Tabs,
            "first-line" => Self::First,
            _ => return None,
        })
    }

    fn shown(self, line: &TextParagraph) -> String {
        let around = |space| match space {
            Space::Points(points) => short(points as f32 / 100.),
            Space::Percent(part) => format!("{}%", f64::from(part) / 1000.),
        };
        match self {
            Self::Lines => match line.space.lines {
                Space::Percent(part @ 10_000..=999_000) => (f64::from(part) / 100_000.).to_string(),
                percent @ Space::Percent(_) => around(percent),
                Space::Points(points) => format!("{} pt", short(points as f32 / 100.)),
            },
            Self::Before => around(line.space.before),
            Self::After => around(line.space.after),
            Self::AfterIndent => short(line.list.after as f32 / CENTIMETER),
            Self::Tabs => {
                if line.tabs.is_empty() {
                    "0".into()
                } else {
                    line.tabs
                        .iter()
                        .map(|tab| {
                            let suffix = match tab.alignment {
                                TabAlignment::Left => "",
                                TabAlignment::Right => "r",
                                TabAlignment::Center => "ctr",
                                TabAlignment::Decimal => "dec",
                            };
                            format!("{}{suffix}", short(tab.position as f32 / CENTIMETER))
                        })
                        .collect::<Vec<_>>()
                        .join(" ")
                }
            }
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
            (Self::Tabs, false) => "Type increasing stops such as 2 4r 6dec, or 0 to clear.",
            (Self::Tabs, true) => "اكتب مواضع متزايدة مثل ٢ ٤ ٦ أو ٠ للمسح.",
            (Self::Indent | Self::AfterIndent, false) => "Type centimeters from 0 to 55.88.",
            (Self::Indent | Self::AfterIndent, true) => "اكتب المسافة بالسنتيمتر من 0 إلى 55.88.",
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
    decimal(text).map(|(value, unit)| (value as f32, unit))
}

fn decimal(text: &str) -> Option<(f64, String)> {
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
    let value: f64 = grouped(&text[..end])?.parse().ok()?;
    Some((value, text[end..].trim().to_owned()))
}

fn read(kind: Kind, text: &str) -> Option<Amount> {
    let (value, unit) = decimal(text)?;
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
    let percent = |value: f64| Space::Percent((value * 1000.).round() as i32);
    let space = match (kind, unit) {
        (Kind::Lines, None) if (0.1..=9.99).contains(&value) => percent(value * 100.),
        (Kind::Lines | Kind::Before | Kind::After, Some("%"))
            if (0. ..=13_200.).contains(&value) =>
        {
            percent(value)
        }
        (Kind::Lines | Kind::Before | Kind::After, Some("pt"))
        | (Kind::Before | Kind::After, None) => points()?,
        (Kind::Indent | Kind::AfterIndent | Kind::First, None | Some("cm")) => {
            let value = value as f32;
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
        (Kind::AfterIndent, Amount::Emu(emu)) => now.list.after = emu,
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
    s.after_indent = common(Kind::AfterIndent);
    s.tabs = common(Kind::Tabs);
    s.first_line = common(Kind::First);
}

fn tab_stops(text: &str) -> Option<std::sync::Arc<[TabStop]>> {
    if matches!(text.trim(), "0" | "٠" | "۰") {
        return Some(Default::default());
    }
    let mut stops = Vec::new();
    let mut last = 0;
    for part in text.split_whitespace() {
        let (cm, suffix) = number(part)?;
        let alignment = match suffix.as_str() {
            "" | "l" => TabAlignment::Left,
            "r" => TabAlignment::Right,
            "ctr" => TabAlignment::Center,
            "dec" => TabAlignment::Decimal,
            _ => return None,
        };
        let position = (cm * CENTIMETER).round() as i32;
        if cm > FURTHEST || position <= last || stops.len() >= shara2e7_core::edit::MAX_TAB_STOPS {
            return None;
        }
        stops.push(TabStop {
            position,
            alignment,
        });
        last = position;
    }
    (!stops.is_empty()).then(|| stops.into())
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
        if kind == Kind::Tabs {
            let Some(tabs) = tab_stops(&value) else {
                return kind.wrong(rtl).into();
            };
            return try_update(&ui, &shared, |s| {
                s.lines(rtl, |lines| {
                    tracing::debug!(?kind, "paragraph setting");
                    for line in lines {
                        if kind.shown(line) != value.as_str() {
                            line.tabs = tabs.clone();
                        }
                    }
                })
            });
        }
        let Some(to) = read(kind, &value) else {
            return kind.wrong(rtl).into();
        };
        try_update(&ui, &shared, |s| {
            s.lines(rtl, |lines| {
                tracing::debug!(?kind, "paragraph setting");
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
        (Kind::Lines, "5%", percent(5_000)),
        (Kind::Lines, "0.25 pt", points(25)),
        (Kind::Before, "13199.999%", percent(13_199_999)),
        (Kind::After, "13200.001%", None),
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

#[test]
fn tab_stops_accept_local_digits_and_reject_invalid_lists() {
    let tabs = tab_stops("١٫٥ ٢ctr ٣r ٤dec").unwrap();
    assert_eq!(tabs[0].position, 540000);
    assert_eq!(tabs[1].alignment, TabAlignment::Center);
    assert_eq!(tabs[2].alignment, TabAlignment::Right);
    assert_eq!(tabs[3].alignment, TabAlignment::Decimal);
    assert!(tab_stops("٠").unwrap().is_empty());
    for bad in ["", "1 1", "-1", "2 1", "4pt", "56", "1 0"] {
        assert!(tab_stops(bad).is_none());
    }
}
