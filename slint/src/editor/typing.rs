// SPDX-License-Identifier: MPL-2.0
//! Home and End in text with Arabic letters. Slint goes to the left and the
//! right end of the line on the screen. In an Arabic line these are the wrong
//! ways round, and in a mixed one the end can be in the middle of the text.
//! On a Mac Slint does nothing with the two keys, and what is typed next takes
//! the place of the text that is still selected.
use crate::{EditorWindow, Letters};
use slint::{ComponentHandle, Global};

/// The keys, as `letters.slint` numbers them.
const HOME: i32 = 0;
const LEFT: i32 = 2;
const RIGHT: i32 = 3;

pub(super) fn install(ui: &EditorWindow) {
    Letters::get(ui).on_line_edge(|text, at, key| {
        line_edge(&text, usize::try_from(at).unwrap_or(0), key)
            .and_then(|at| i32::try_from(at).ok())
            .unwrap_or(-1)
    });
}

/// True for a letter that is written from right to left.
fn from_right(c: char) -> bool {
    c.is_alphabetic()
        && matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}')
}

/// Where a key brings the caret from `at`: the start or the end of its line
/// as it is read. None where Slint is right: in a line without such letters,
/// but for Home and End on a Mac.
fn line_edge(text: &str, at: usize, key: i32) -> Option<usize> {
    let at = (0..=at.min(text.len()))
        .rev()
        .find(|at| text.is_char_boundary(*at))?;
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = text[at..].find('\n').map_or(text.len(), |i| at + i);
    let line = &text[start..end];
    let unknown = cfg!(target_os = "macos") && key < LEFT;
    if !unknown && !line.chars().any(from_right) {
        return None;
    }
    // The first letter tells which way a line goes.
    let rtl = line
        .chars()
        .find(|c| c.is_alphabetic())
        .is_some_and(from_right);
    let to_start = match key {
        LEFT => !rtl,
        RIGHT => rtl,
        key => key == HOME,
    };
    Some(if to_start { start } else { end })
}

#[test]
fn a_line_ends_where_it_is_read_to_the_end() {
    const END: i32 = 1;
    let mixed = "Port ميناء";
    let arabic = "ميناء 12";
    for (text, at) in [(mixed, 0), (mixed, 7), (arabic, 0), (arabic, arabic.len())] {
        assert_eq!(line_edge(text, at, HOME), Some(0), "{text} {at}");
        assert_eq!(line_edge(text, at, END), Some(text.len()), "{text} {at}");
    }
    // Cmd and an arrow on a Mac: to the side the arrow points to.
    assert_eq!(line_edge(mixed, 0, RIGHT), Some(mixed.len()));
    assert_eq!(line_edge(arabic, 0, LEFT), Some(arabic.len()));
    assert_eq!(line_edge(arabic, 9, RIGHT), Some(0));
    // Each line by itself, and none without Arabic letters but on a Mac.
    let mac = |at| cfg!(target_os = "macos").then_some(at);
    let lines = "Port\nميناء\n";
    assert_eq!(line_edge(lines, 2, END), mac(4));
    assert_eq!(line_edge(lines, 2, RIGHT), None);
    assert_eq!(line_edge(lines, 5, END), Some(lines.len() - 1));
    assert_eq!(line_edge(lines, lines.len(), HOME), mac(lines.len()));
    assert_eq!(line_edge("", 0, END), mac(0));
}
