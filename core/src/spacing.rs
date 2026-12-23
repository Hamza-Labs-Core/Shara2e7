// SPDX-License-Identifier: MPL-2.0
//! More or less room between the letters of a text, in hundredths of a point
//! as in the file.
use crate::{edit::TextParagraph, fonts};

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
            fonts::parts(&run.text, line.rtl)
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
        assert!(!can_space(&text("ميناء بحر", true)));
        assert!(!can_space(&text(" ", false)));
    }
}
