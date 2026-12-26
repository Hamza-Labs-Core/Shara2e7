// SPDX-License-Identifier: MPL-2.0
use crate::{EditorWindow, NoteRow};
use shara2e7_core::edit::NoteLine;
use slint::StyledText;

// Only the markers we add are markup. In particular, never make a link or
// interpret inline HTML from the presentation.
fn literal(out: &mut String, text: &str) {
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
}

fn row(line: NoteLine, arabic: bool) -> NoteRow {
    let mut markup = String::from(if line.rtl { "\u{200f}" } else { "\u{200e}" });
    let mut description = String::from(match (arabic, line.rtl) {
        (true, true) => "من اليمين إلى اليسار، ",
        (true, false) => "من اليسار إلى اليمين، ",
        (false, true) => "Right to left, ",
        (false, false) => "Left to right, ",
    });
    let mut plain = String::new();
    if !line.marker.is_empty() {
        plain.push_str(&line.marker);
        plain.push(' ');
        literal(&mut markup, &plain);
        description.push_str(&plain);
    }
    for run in line.runs {
        plain.push_str(&run.text);
        for (active, en, ar) in [
            (run.bold, "bold", "عريض"),
            (run.italic, "italic", "مائل"),
            (run.underline, "underlined", "مسطر"),
        ] {
            if active {
                description.push_str(if arabic { ar } else { en });
                description.push(' ');
            }
        }
        description.push_str(&run.text);
        let stars = match (run.bold, run.italic) {
            (true, true) => "***",
            (true, false) => "**",
            (false, true) => "*",
            _ => "",
        };
        // Invisible separators keep adjacent emphasis delimiters distinct,
        // even when a run starts or ends with whitespace.
        markup.push('\u{2060}');
        if run.underline {
            markup.push_str("<u>");
        }
        markup.push_str(stars);
        markup.push('\u{2060}');
        literal(&mut markup, &run.text);
        markup.push('\u{2060}');
        markup.push_str(stars);
        if run.underline {
            markup.push_str("</u>");
        }
    }
    NoteRow {
        words: StyledText::from_markdown(&markup)
            .unwrap_or_else(|_| StyledText::from_plain_text(&plain)),
        right: line.right,
        description: description.into(),
    }
}

pub(super) fn show(ui: &EditorWindow, lines: anyhow::Result<Vec<NoteLine>>) {
    let rows: Vec<_> = lines
        .unwrap_or_default()
        .into_iter()
        .map(|line| row(line, ui.get_ui_rtl()))
        .collect();
    ui.set_note_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
}
