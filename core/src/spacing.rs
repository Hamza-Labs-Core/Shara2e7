// SPDX-License-Identifier: MPL-2.0
//! More or less room between the letters of a text, in hundredths of a point
//! as in the file.
use crate::{
    edit::TextParagraph,
    fonts::{self, Script},
};
use std::ops::Range;

/// The most that a file may have.
const MOST: f32 = 400_000.;

/// The value of an attribute: hundredths of a point, or a number with a unit.
pub(crate) fn read(value: &str) -> Option<i32> {
    let digits = value.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let unit = match &value[digits.len()..] {
        "" => 1.,
        "pt" => 100.,
        "pc" | "pi" => 1200.,
        "in" => 7200.,
        "cm" => 7200. / 2.54,
        "mm" => 720. / 2.54,
        _ => return None,
    };
    let number: f32 = digits.parse().ok()?;
    let all = number * unit;
    all.is_finite()
        .then(|| all.round().clamp(-MOST, MOST) as i32)
}

/// The parts of a text that are drawn alike. With spacing, words with joined
/// letters are apart from the others, such as the number in "ميناء 2026".
pub(crate) fn parts(text: &str, rtl: bool, spacing: i32) -> Vec<(Range<usize>, Script)> {
    let parts = fonts::parts(text, rtl);
    if spacing == 0 {
        return parts;
    }
    let mut out: Vec<(Range<usize>, Script)> = vec![];
    for (range, script) in parts {
        let mut at = range.start;
        let mut before = None;
        for word in text[range].split_inclusive(char::is_whitespace) {
            let end = at + word.len();
            let blank = word.trim().is_empty();
            let now = word.contains(joined);
            match out.last_mut() {
                Some((last, _)) if before.is_some_and(|before| blank || before == now) => {
                    last.end = end;
                }
                _ => {
                    out.push((at..end, script));
                    before = Some(now);
                }
            }
            at = end;
        }
    }
    out
}

/// Case is a display attribute. Keep the original spelling in the editor.
pub(crate) fn display<'a>(text: &'a str, cap: &str) -> std::borrow::Cow<'a, str> {
    if matches!(cap, "all" | "small") {
        text.to_uppercase().into()
    } else {
        text.into()
    }
}

pub(crate) fn styled_parts(
    text: &str,
    rtl: bool,
    spacing: i32,
    cap: &str,
) -> Vec<(Range<usize>, Script)> {
    let parts = parts(text, rtl, spacing);
    if cap != "small" {
        return parts;
    }
    let mut out = Vec::new();
    for (range, script) in &parts {
        let mut start = range.start;
        let mut lower = None;
        for (offset, c) in text[range.clone()].char_indices() {
            if !c.is_alphabetic() {
                continue;
            }
            if lower.is_some_and(|v| v != c.is_lowercase()) {
                if out.len() >= 255 {
                    return parts;
                }
                out.push((start..range.start + offset, *script));
                start = range.start + offset;
            }
            lower = Some(c.is_lowercase());
        }
        out.push((start..range.end, *script));
    }
    out
}

pub(crate) fn cap_scale(text: &str, cap: &str) -> f32 {
    if cap == "small" && text.chars().any(char::is_lowercase) {
        0.8
    } else {
        1.
    }
}

/// How far apart the letters of a part of a text are drawn. Arabic letters are
/// joined, and a gap would tear a word into pieces.
pub(crate) fn drawn(part: &str, spacing: i32, scale: f32) -> f32 {
    if spacing == 0 || part.contains(joined) {
        return 0.;
    }
    (spacing as f32 / 75. * scale).clamp(-512., 512.)
}

fn joined(c: char) -> bool {
    c.is_alphabetic()
        && matches!(c, '\u{600}'..='\u{8ff}' | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
}

/// Whether there are letters or digits that can stand closer or further apart.
pub fn can_space(lines: &[TextParagraph]) -> bool {
    lines.iter().any(|line| {
        line.runs.iter().any(|run| {
            // Any spacing takes the words apart.
            parts(&run.text, line.rtl, 1)
                .into_iter()
                .map(|(range, _)| &run.text[range])
                .any(|part| !part.trim().is_empty() && !part.contains(joined))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_with_and_without_a_unit() {
        for (value, spacing) in [
            ("300", Some(300)),
            ("-150", Some(-150)),
            ("1.5pt", Some(150)),
            ("-1in", Some(-7200)),
            ("1cm", Some(2835)),
            ("9999999", Some(400_000)),
            ("", None),
            ("3%", None),
            ("pt", None),
            ("3 pt", None),
        ] {
            assert_eq!(read(value), spacing, "{value}");
        }
    }

    #[test]
    fn joined_letters_stay_together() {
        assert_eq!(drawn("Port", 300, 1.), 4.);
        assert_eq!(drawn("Port", -150, 0.5), -1.);
        assert_eq!(drawn("ميناء ", 300, 1.), 0.);
        let text = |text: &str, rtl| [TextParagraph::plain(text, 18., rtl)];
        assert!(can_space(&text("ميناء Port", true)));
        assert!(can_space(&text("2026", true)));
        assert!(can_space(&text("ميناء 2026", true)));
        assert!(!can_space(&text("ميناء بحر", true)));
        assert!(!can_space(&text(" ", false)));
    }

    #[test]
    fn a_number_beside_joined_letters_is_a_part_of_its_own() {
        let words = |text: &'static str, spacing| -> Vec<&str> {
            parts(text, true, spacing)
                .into_iter()
                .map(|(range, _)| &text[range])
                .collect()
        };
        assert_eq!(words("ميناء 2026", 0), ["ميناء 2026"]);
        assert_eq!(words("ميناء 2026", 300), ["ميناء ", "2026"]);
        assert_eq!(words("في  عام 2026 م", 300), ["في  عام ", "2026 ", "م"]);
        assert_eq!(
            words("2026 ميناء Port 7", 300),
            ["2026 ", "ميناء ", "Port 7"]
        );
        assert_eq!(words("", 300), [""; 0]);
    }
}
