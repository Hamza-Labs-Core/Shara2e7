// SPDX-License-Identifier: MPL-2.0
//! Home and End in text with Arabic letters. Slint goes to the left and the
//! right end of the line on the screen. In an Arabic line these are the wrong
//! ways round, and in a mixed one the end can be in the middle of the text.
//! On a Mac Slint does nothing with the two keys, and what is typed next takes
//! the place of the text that is still selected.
//!
//! The left and the right arrow too: Slint steps back and on in the text, so in
//! an Arabic word each goes to the other side.
use crate::{EditorWindow, Letters};
use slint::Global;
use unicode_bidi::{BidiClass, BidiInfo, Direction, Level, get_base_direction};
use unicode_segmentation::UnicodeSegmentation;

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
    Letters::get(ui).on_step(|text, at, anchor, right, word, keep, held| {
        let place = |at| usize::try_from(at).unwrap_or(0);
        let key = Step {
            right,
            word,
            keep,
            held,
        };
        step(&text, place(at), place(anchor), key)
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
    let (start, end) = line_at(text, at);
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

/// Where the line around `at` starts and ends.
fn line_at(text: &str, at: usize) -> (usize, usize) {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    (
        text[..at].rfind('\n').map_or(0, |i| i + 1),
        text[at..].find('\n').map_or(text.len(), |i| at + i),
    )
}

/// Whether the line from `start` to `end` is read from right to left. One
/// without letters, as a blank one or a number, goes on in the way of the
/// nearest line before it that has some, or else of the nearest one after it.
fn runs_left(text: &str, (start, end): (usize, usize)) -> bool {
    let way = |line: &str| match get_base_direction(line) {
        Direction::Ltr => Some(false),
        Direction::Rtl => Some(true),
        Direction::Mixed => None,
    };
    way(&text[start..end])
        .or_else(|| text[..start].rsplit('\n').find_map(way))
        .or_else(|| text[end..].split('\n').find_map(way))
        .unwrap_or(false)
}

/// An arrow key.
#[derive(Clone, Copy)]
struct Step {
    /// To the right, else to the left.
    right: bool,
    /// By a word.
    word: bool,
    /// The selection grows; without it, it ends.
    keep: bool,
    /// The key is still down after an earlier step.
    held: bool,
}

/// A line as it is on the screen.
struct Line {
    levels: Vec<Level>,
    /// The places of the caret in the text, in order, and how many letters are
    /// to the left of it there. Slint draws the caret before the letter that
    /// follows in the text, and at the end after the last one.
    stops: Vec<(usize, usize)>,
}

impl Line {
    fn new(line: &str) -> Self {
        Self::of(line, BidiInfo::new(line, None))
    }

    /// A line that is read from right to left, as words are passed in it: a
    /// number comes after the word before it, and ends on its left side.
    fn for_words(line: &str) -> Self {
        let blank = get_base_direction(line) == Direction::Mixed;
        let mut bidi = BidiInfo::new(line, blank.then(Level::rtl));
        // A number beside Latin letters goes with them.
        let mut latin = false;
        for (class, level) in bidi.original_classes.iter().zip(&mut bidi.levels) {
            match class {
                BidiClass::L => latin = true,
                BidiClass::R | BidiClass::AL => latin = false,
                _ => {}
            }
            if !latin && level.is_ltr() && level.number() >= 2 {
                *level = Level::rtl();
            }
        }
        Self::of(line, bidi)
    }

    fn of(line: &str, bidi: BidiInfo) -> Self {
        let letters: Vec<(usize, Level)> = line
            .grapheme_indices(true)
            .map(|(i, _)| (i, bidi.levels[i]))
            .collect();
        let levels: Vec<Level> = letters.iter().map(|(_, level)| *level).collect();
        let mut stops: Vec<(usize, usize)> = letters.iter().map(|(i, _)| (*i, 0)).collect();
        for (left, letter) in BidiInfo::reorder_visual(&levels).into_iter().enumerate() {
            stops[letter].1 = left + usize::from(levels[letter].is_rtl());
        }
        let end = match (stops.last(), levels.last()) {
            (Some((_, left)), Some(level)) if level.is_rtl() => left - 1,
            (Some((_, left)), _) => left + 1,
            _ => 0,
        };
        stops.push((line.len(), end));
        Self {
            levels: bidi.levels,
            stops,
        }
    }

    /// How many letters are to the left of the caret at `at`.
    fn left_of(&self, at: usize) -> usize {
        let after = self.stops.partition_point(|(stop, _)| *stop <= at);
        self.stops[after.saturating_sub(1)].1
    }

    /// The side of each word that a step comes to.
    fn words(&self, line: &str, right: bool) -> Vec<(usize, usize)> {
        line.unicode_word_indices()
            .map(|(start, word)| {
                let at = if self.levels[start].is_rtl() == right {
                    start
                } else {
                    start + word.len()
                };
                (at, self.left_of(at))
            })
            .collect()
    }
}

/// Where an arrow brings the caret from `at`: to the side it points to. None
/// where Slint is right, among lines without Arabic letters.
///
/// Where the two directions meet, one place in the text has two on the screen,
/// and Slint draws the caret in one of them. A step goes to the next place
/// where it can be, so in a line each one goes the right way. Between a line
/// from right to left and one from left to right the way on turns around: a
/// key that is held would go back and forth, so it stops there, and the next
/// press goes on.
fn step(text: &str, at: usize, anchor: usize, key: Step) -> Option<usize> {
    let (start, end) = line_at(text, at);
    let line = &text[start..end];
    let ends = !key.keep && !key.word && anchor != at;
    let (first, last) = line_at(text, if ends { anchor } else { at });
    // From the edge of a line a step can come to the one before or after.
    let near = |yes: bool, to: usize| line_at(text, if yes { to } else { at });
    let before = near(at == start && start > 0, start.saturating_sub(1));
    let after = near(at == end && end < text.len(), end + 1);
    if ![(start, end), (first, last), before, after]
        .into_iter()
        .any(|line| text[line.0..line.1].contains(from_right) || runs_left(text, line))
    {
        return None;
    }
    // On in the text, or back.
    let rtl = runs_left(text, (start, end));
    let shown = |line: &str| {
        if key.word && rtl {
            Line::for_words(line)
        } else {
            Line::new(line)
        }
    };
    let seen = shown(line);
    let on = key.right != rtl;
    let from = at.clamp(start, end) - start;
    let now = seen.left_of(from);
    if ends {
        let to_anchor = if first == start {
            let other = seen.left_of(anchor.clamp(start, end) - start);
            (other > now) == key.right
        } else {
            (anchor > at) == on
        };
        return Some(if to_anchor { anchor } else { at });
    }
    // The letters on the way to a place, and none when it is the other way.
    let way = |left: usize| {
        if key.right {
            left.checked_sub(now)
        } else {
            now.checked_sub(left)
        }
    };
    let next = |stops: &[(usize, usize)]| {
        stops
            .iter()
            .filter_map(|(stop, left)| Some((way(*left).filter(|n| *n > 0)?, *stop)))
            .min_by_key(|(way, stop)| (*way, stop.abs_diff(from)))
    };
    let found = if key.word {
        next(&seen.words(line, key.right)).or_else(|| {
            // After the last word there can be a dot.
            seen.stops
                .iter()
                .filter_map(|(stop, left)| Some((way(*left).filter(|n| *n > 0)?, *stop)))
                .max_by_key(|(way, stop)| (*way, std::cmp::Reverse(stop.abs_diff(from))))
        })
    } else {
        next(&seen.stops)
    };
    // The next line starts after the break, and the one before ends there.
    let edge = match found {
        Some((_, stop)) => return Some(start + stop),
        None if on && end < text.len() => end + 1,
        None if !on && start > 0 => start - 1,
        None => return Some(at.min(text.len())),
    };
    let (start, end) = line_at(text, edge);
    if runs_left(text, (start, end)) != rtl {
        return Some(if key.held { at } else { edge });
    }
    let other = shown(&text[start..end]);
    // From the side where the key comes in, so that a part which runs the
    // other way is not passed over.
    let first = other.stops.iter().min_by_key(|(stop, left)| {
        let way = if key.right {
            *left
        } else {
            other.stops.len() - left
        };
        (way, stop.abs_diff(edge - start))
    });
    first.map(|(stop, _)| start + stop)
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

#[cfg(test)]
fn walk(text: &str, from: usize, right: bool, word: bool) -> Vec<usize> {
    let mut at = from;
    let mut way = Vec::new();
    // It ends: each step is on the way to one side.
    while let Some(next) = step(
        text,
        at,
        at,
        Step {
            right,
            word,
            keep: false,
            held: false,
        },
    ) {
        if next == at {
            break;
        }
        way.push(next);
        at = next;
        assert!(way.len() <= text.len(), "{text}: {way:?}");
    }
    way
}

#[test]
fn an_arrow_goes_to_its_side() {
    // A letter is two bytes long.
    assert_eq!(walk("ميناء", 0, false, false), [2, 4, 6, 8, 10]);
    assert_eq!(walk("ميناء", 10, true, false), [8, 6, 4, 2, 0]);
    // A mark goes with its letter.
    assert_eq!(walk("مُنى", 0, false, false), [4, 6, 8]);
    // In a mixed line, over the word from one side to the other.
    let mixed = "Port ميناء";
    assert_eq!(
        walk(mixed, 0, true, false),
        [1, 2, 3, 4, 15, 13, 11, 9, 7, 5]
    );
    assert_eq!(
        walk(mixed, 5, false, false),
        [7, 9, 11, 13, 15, 4, 3, 2, 1, 0]
    );
    // A number is read from left to right.
    let number = "ميناء 12";
    assert_eq!(walk(number, 0, false, false), [2, 4, 6, 8, 10, 13, 12, 11]);
    assert_eq!(walk(number, 11, true, false), [12, 13, 10, 8, 6, 4, 2, 0]);
    // Also at the end of a line, before a line that is read the other way.
    let turn = "ميناء 12\nPort";
    let left = Step {
        right: false,
        word: false,
        keep: false,
        held: false,
    };
    for (at, next) in [(13, 12), (12, 11), (11, 14)] {
        assert_eq!(step(turn, at, at, left), Some(next));
    }
    // On to the next line, and back.
    let lines = "ميناء\nبحر";
    assert_eq!(walk(lines, 8, false, false), [10, 11, 13, 15, 17]);
    assert_eq!(walk(lines, 13, true, false), [11, 10, 8, 6, 4, 2, 0]);
    // And through a part at the end of the line that runs the other way.
    assert_eq!(
        walk("ميناء 12\nبحر", 14, true, false),
        [11, 12, 13, 10, 8, 6, 4, 2, 0]
    );
    let back = [5, 7, 9, 11, 13, 15, 4, 3, 2, 1, 0];
    assert_eq!(walk("Port ميناء\nPort بحر", 16, false, false), back);
    // From a line without Arabic letters too.
    assert_eq!(walk("Port ميناء\nPort", 16, false, false), back);
    // And at the start of the next line.
    assert_eq!(
        walk("بحر\n12 ميناء", 6, false, false),
        [8, 7, 10, 12, 14, 16, 18, 20]
    );
    // Through a blank line, more than one, and a line with only a number.
    assert_eq!(
        walk("ميناء\n\nبحر", 0, false, false),
        [2, 4, 6, 8, 10, 11, 12, 14, 16, 18]
    );
    assert_eq!(
        walk("ميناء\n\nبحر", 18, true, false),
        [16, 14, 12, 11, 10, 8, 6, 4, 2, 0]
    );
    assert_eq!(
        walk("بحر\n\n\nبر", 0, false, false),
        [2, 4, 6, 7, 8, 9, 11, 13]
    );
    assert_eq!(
        walk("بحر\n12\nبر", 0, false, false),
        [2, 4, 6, 9, 8, 7, 10, 12, 14]
    );
    assert_eq!(
        walk("بحر\n12\nبر", 14, true, false),
        [12, 10, 7, 8, 9, 6, 4, 2, 0]
    );
    // With Shift as well.
    let key = Step {
        right: true,
        word: false,
        keep: true,
        held: false,
    };
    assert_eq!(step("ميناء 12\nبحر", 14, 16, key), Some(11));
}

/// Where all the lines with letters run the same way, a key that is held gets
/// from the first line to the last one, or back.
#[test]
fn an_arrow_that_is_held_gets_through() {
    let arabic = ["ميناء", "", "12", "ميناء 12", "12 بحر", "بحر Port", "..."];
    let latin = ["Port", "", "12", "Port ميناء", "Port ميناء 12", "..."];
    for (lines, on) in [(&arabic[..], false), (&latin[..], true)] {
        for a in lines {
            for b in lines {
                for c in lines {
                    let text = format!("{a}\n{b}\n\n{c}");
                    let first = 0..=a.len();
                    let last = text.len() - c.len()..=text.len();
                    // Slint takes the steps where there is nothing to do here.
                    if !text.contains(from_right) {
                        continue;
                    }
                    let to =
                        |mut at: usize, right: bool, goal: &std::ops::RangeInclusive<usize>| {
                            let key = Step {
                                right,
                                word: false,
                                keep: true,
                                held: false,
                            };
                            for _ in 0..=text.len() {
                                if goal.contains(&at) {
                                    return true;
                                }
                                at = step(&text, at, at, key).unwrap_or(if right == on {
                                    at + 1
                                } else {
                                    at - 1
                                });
                            }
                            false
                        };
                    assert!(to(0, on, &last), "{text}");
                    assert!(to(text.len(), !on, &first), "{text}");
                }
            }
        }
    }
}

#[test]
fn an_arrow_goes_over_words() {
    let number = "ميناء 12.";
    assert_eq!(walk(number, 0, false, true)[..1], [10]);
    // A number in an Arabic line is passed like a word.
    assert_eq!(walk("ميناء 12", 0, false, true), [10, 13]);
    assert_eq!(walk("ميناء 12", 13, true, true), [11, 0]);
    assert_eq!(walk("ميناء 12", 12, false, true), [13]);
    assert_eq!(walk("ميناء 1.5 بحر", 0, false, true), [10, 14, 21]);
    assert_eq!(walk("12 بحر", 0, false, true), [2, 9]);
    assert_eq!(walk("بحر\n12\nبر", 0, false, true), [6, 7, 9, 10, 14]);
    assert_eq!(walk("بحر\n12\nبر", 14, true, true), [10, 9, 7, 6, 0]);
    // One beside Latin letters goes with them.
    let latin = "ميناء Port 12";
    assert_eq!(walk(latin, 0, false, true)[0], 10);
    assert_eq!(walk(latin, 11, true, true), [15, 18, 0]);
    assert_eq!(walk("abc ميناء xyz", 0, true, true), [3, 4, 18]);
    assert_eq!(walk("ميناء بحر.", 0, false, true), [10, 17, 18]);
}

#[test]
fn an_arrow_ends_a_selection_on_its_side() {
    let end = |text, at, anchor, right| {
        let key = Step {
            right,
            word: false,
            keep: false,
            held: false,
        };
        step(text, at, anchor, key)
    };
    for (at, anchor) in [(4, 8), (8, 4)] {
        assert_eq!(end("ميناء", at, anchor, false), Some(8));
        assert_eq!(end("ميناء", at, anchor, true), Some(4));
    }
    let lines = "Port\nميناء";
    assert_eq!(end(lines, 2, 7, true), Some(7));
    assert_eq!(end(lines, 2, 7, false), Some(2));
    // With Shift it grows.
    let key = Step {
        right: false,
        word: false,
        keep: true,
        held: false,
    };
    assert_eq!(step("ميناء", 4, 0, key), Some(6));
    // Slint does the rest.
    assert_eq!(end(lines, 2, 2, true), None);
    assert_eq!(end("", 0, 0, true), None);
    // Not in the text, or not between two letters.
    assert_eq!(end("ميناء", 99, 99, true), Some(8));
    assert_eq!(end("ميناء", 3, 3, false), Some(4));
}

/// Between lines that are read in different ways a held key stops, and the
/// next press goes on.
#[test]
fn a_held_arrow_does_not_go_back_and_forth() {
    let text = "ميناء\nPort\nبحر";
    let port = 11;
    for word in [false, true] {
        for right in [false, true] {
            for from in 0..=text.len() {
                if !text.is_char_boundary(from) {
                    continue;
                }
                let key = |held| Step {
                    right,
                    word,
                    keep: false,
                    held,
                };
                let mut at = from;
                for _ in 0..text.len() {
                    // Inside of the Latin word Slint takes the steps.
                    at = step(text, at, at, key(true)).unwrap_or(match (word, right) {
                        (true, true) => port + 4,
                        (true, false) => port,
                        (false, true) => at + 1,
                        (false, false) => at - 1,
                    });
                }
                // It is at the side of its line, and stays there.
                let line = line_at(text, from);
                let rtl = line.0 != port;
                let edge = if right == rtl { line.0 } else { line.1 };
                assert_eq!(at, edge, "{from} right {right} word {word}");
                // The next press goes on, but for the ends of the text.
                let next = step(text, at, at, key(false)).unwrap();
                assert_eq!(next == at, at == 0 || at == text.len());
                assert!(next.abs_diff(at) <= 1);
            }
        }
    }
}
