// SPDX-License-Identifier: MPL-2.0
//! A part of a text: from one place to another, in bytes of its lines with a
//! line break between them, as a text field has them.
use super::{TextParagraph, TextRun, validate_paragraphs};
use anyhow::Result;
use std::ops::Range;

/// Letters of a text that were typed, or taken out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Typed<'a> {
    /// What went away. It is empty where text was only added.
    pub gone: Range<usize>,
    pub new: &'a str,
}

impl<'a> Typed<'a> {
    /// What turned `was` into `now`, when `part` was chosen before and the
    /// caret is at `caret` after. Without that, one of two equal letters could
    /// be the new one. None when something else happened.
    pub fn between(was: &str, now: &'a str, part: Range<usize>, caret: usize) -> Option<Self> {
        let from = part.start.min(caret);
        let end = (was.len() + caret).checked_sub(now.len())?;
        let new = now.get(from..caret)?;
        let same = was.get(..from)? == now.get(..from)?
            && was.get(end..)? == now.get(caret..)?
            && from <= end;
        same.then_some(Self {
            gone: from..end,
            new,
        })
    }
}

fn length(line: &TextParagraph) -> usize {
    line.runs.iter().map(|run| run.text.len()).sum()
}

/// Where each line starts, and how long it is.
fn places(lines: &[TextParagraph]) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut at = 0;
    lines.iter().map(move |line| {
        let start = at;
        at += length(line) + 1;
        start..at - 1
    })
}

/// The same part, inside of the text and between letters. What the file fills
/// in by itself, as the number of the slide, is chosen as a whole.
fn fit(lines: &[TextParagraph], part: &Range<usize>) -> Range<usize> {
    let end = places(lines).last().map_or(0, |line| line.end);
    let mut fit = part.start.min(end)..part.end.min(end).max(part.start.min(end));
    let some = !fit.is_empty();
    for (line, place) in lines.iter().zip(places(lines)) {
        let mut start = place.start;
        for run in &line.runs {
            let end = start + run.text.len();
            let inside = |at: usize| start < at && at < end;
            let back = |mut at: usize| {
                while !run.text.is_char_boundary(at - start) {
                    at -= 1;
                }
                at
            };
            let whole = some && run.origin.is_field();
            if inside(fit.start) {
                fit.start = if whole { start } else { back(fit.start) };
            }
            if inside(fit.end) {
                fit.end = if whole { end } else { back(fit.end) };
            }
            start = end;
        }
    }
    fit
}

/// Whether a line without text at `at` belongs to the part.
fn takes_blank(part: &Range<usize>, at: usize, end: usize) -> bool {
    part.start <= at && (at < part.end || (at == part.end && (part.is_empty() || at == end)))
}

/// The lines the part is in. A line that is only reached is not one of them.
pub fn lines_of(lines: &[TextParagraph], part: &Range<usize>) -> Range<usize> {
    let part = fit(lines, part);
    let mut on = places(lines).enumerate().filter(|(_, line)| {
        line.start <= part.end
            && part.start <= line.end
            && (part.is_empty() || line.start < part.end)
    });
    let first = on.next().map_or(0, |(i, _)| i);
    first..on.last().map_or(first, |(i, _)| i) + 1
}

/// The run that starts at `at` in a line, after cutting one there if needed.
fn cut_at(runs: &mut Vec<TextRun>, at: usize) -> usize {
    let mut start = 0;
    for i in 0..runs.len() {
        if start >= at {
            return i;
        }
        let end = start + runs[i].text.len();
        if at < end {
            let mut rest = runs[i].clone();
            rest.text = runs[i].text.split_off(at - start);
            runs.insert(i + 1, rest);
            return i + 1;
        }
        start = end;
    }
    runs.len()
}

/// Make one run of those beside each other that look the same and come from
/// the same one of the file.
fn join(runs: &mut Vec<TextRun>) {
    let mut out: Vec<TextRun> = Vec::with_capacity(runs.len());
    for run in runs.drain(..) {
        match out.last_mut() {
            Some(last) if last.looks_like(&run) => last.text.push_str(&run.text),
            _ => out.push(run),
        }
    }
    // One without text keeps the look of a line that has none.
    let mut spare = out.iter().any(|run| !run.text.is_empty());
    out.retain(|run| {
        let keep = !run.text.is_empty() || run.origin.is_field();
        keep || !std::mem::replace(&mut spare, true)
    });
    *runs = out;
}

/// Change the letters of a part and leave the others alone. `change` gets the
/// lines with only these letters. It can give them another look or replace
/// them, but has to keep the lines. Gives where the part is afterwards.
pub fn change_part(
    lines: &mut [TextParagraph],
    part: &Range<usize>,
    change: impl FnOnce(&mut Vec<TextParagraph>),
) -> Range<usize> {
    let part = fit(lines, part);
    let places: Vec<_> = places(lines).collect();
    let end = places.last().map_or(0, |line| line.end);
    let (mut inside, mut from) = (vec![], vec![]);
    for (i, (line, place)) in lines.iter_mut().zip(&places).enumerate() {
        let (a, b) = if place.is_empty() {
            if !takes_blank(&part, place.start, end) {
                continue;
            }
            (0, line.runs.len())
        } else {
            let a = part.start.max(place.start);
            let b = part.end.min(place.end);
            if a >= b {
                continue;
            }
            let a = cut_at(&mut line.runs, a - place.start);
            (a, cut_at(&mut line.runs, b - place.start))
        };
        let mut own = line.clone();
        own.runs = line.runs.drain(a..b).collect();
        inside.push(own);
        from.push((i, a));
    }
    let count = |lines: &[TextParagraph]| lines.iter().map(length).sum::<usize>();
    let was = count(&inside);
    change(&mut inside);
    let now = count(&inside);
    for ((i, at), own) in from.into_iter().zip(inside) {
        let line = &mut lines[i];
        line.runs.splice(at..at, own.runs);
        join(&mut line.runs);
    }
    part.start..part.end + now - was
}

/// The lines with only the letters of a part, to see how they look.
pub fn part_of(lines: &[TextParagraph], part: &Range<usize>) -> Vec<TextParagraph> {
    let mut out = vec![];
    change_part(&mut lines.to_vec(), part, |inside| out = inside.clone());
    out
}

/// A run without text that looks like the letter before a place: what is
/// typed there goes on like it. At the start of a line it is the one after.
pub fn look_at(lines: &[TextParagraph], at: usize) -> Option<TextRun> {
    let at = fit(lines, &(at..at)).start;
    let (line, place) = lines
        .iter()
        .zip(places(lines))
        .find(|(_, place)| at <= place.end)?;
    let mut end = place.start;
    let mut runs = line.runs.iter().map(|run| {
        end += run.text.len();
        (run, end)
    });
    let (run, end) = runs
        .find(|(run, end)| *end >= at && (!run.text.is_empty() || place.is_empty()))
        .or_else(|| Some((line.runs.last()?, at)))?;
    let mut look = run.clone();
    look.text.clear();
    // Beside the number of the slide, text is not a part of the number.
    if end == at || at == end - run.text.len() {
        look.origin = look.origin.as_text();
    }
    Some(look)
}

/// Put typed text in, in the look of `look`, or else of the first letter it
/// replaces, or else of the one before it. A new line goes on like the one it
/// was made in.
pub fn type_text(
    lines: &[TextParagraph],
    typed: &Typed,
    look: Option<TextRun>,
) -> Result<Vec<TextParagraph>> {
    let Range { start, end } = typed.gone;
    let mut look = look
        .or_else(|| {
            let gone = part_of(lines, &(start..end));
            let mut gone = gone.into_iter().flat_map(|line| line.runs);
            let mut first = gone.find(|run| !run.text.is_empty())?;
            first.origin = first.origin.as_text();
            Some(first)
        })
        .or_else(|| look_at(lines, start))
        .unwrap_or_else(|| TextRun::plain("", 18.));
    look.text.clear();

    let on = |at: usize| {
        let mut all = places(lines).enumerate();
        all.find(|(_, place)| at <= place.end)
            .map(|(i, place)| (i, at - place.start))
    };
    let (Some((first, from)), Some((last, to))) = (on(start), on(end)) else {
        anyhow::bail!("no such place in the text")
    };
    let mut head = lines[first].clone();
    let at = cut_at(&mut head.runs, from);
    head.runs.truncate(at);
    let mut tail = lines[last].clone();
    let at = cut_at(&mut tail.runs, to);
    tail.runs.drain(..at);
    // When a whole line goes, the one after it stays as it is.
    if first != last && from == 0 && typed.new.is_empty() {
        head = TextParagraph {
            runs: vec![],
            ..tail.clone()
        };
    }

    let mut new = lines[..first].to_vec();
    let mut now = head;
    for (i, piece) in typed.new.split('\n').enumerate() {
        if i > 0 {
            let next = TextParagraph {
                runs: vec![],
                ..now.clone()
            };
            new.push(std::mem::replace(&mut now, next));
        }
        if !piece.is_empty() {
            let mut run = look.clone();
            run.text = piece.to_owned();
            now.runs.push(run);
        }
    }
    now.runs.append(&mut tail.runs);
    new.push(now);
    for line in &mut new[first..] {
        join(&mut line.runs);
        if line.runs.is_empty() {
            line.runs.push(look.clone());
        }
    }
    new.extend_from_slice(&lines[last + 1..]);
    validate_paragraphs(&new)?;
    Ok(new)
}

impl TextRun {
    /// Whether both look the same and have the same place in the file.
    pub(crate) fn looks_like(&self, other: &Self) -> bool {
        let Self {
            hyperlink,
            origin,
            font,
            text: _,
            bold,
            italic,
            underline,
            strike,
            effects,
            baseline,
            spacing,
            highlight,
            proofing,
            font_size,
            color,
        } = self;
        (origin.at(), origin.is_field()) == (other.origin.at(), other.origin.is_field())
            && *hyperlink == other.hyperlink
            && *font == other.font
            && (*bold, *italic, *underline, *strike)
                == (other.bold, other.italic, other.underline, other.strike)
            && *effects == other.effects
            && *baseline == other.baseline
            && *spacing == other.spacing
            && *highlight == other.highlight
            && *proofing == other.proofing
            && *font_size == other.font_size
            && *color == other.color
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Source;

    /// Lines of runs, where a name before the text says how it looks: `b:` is
    /// bold, and `#` a field.
    fn lines(text: &[&[&str]]) -> Vec<TextParagraph> {
        let mut at = 0;
        text.iter()
            .map(|runs| {
                let mut line = TextParagraph::plain("", 18., false);
                line.runs = runs
                    .iter()
                    .map(|run| {
                        at += 1;
                        let (bold, text) = match run.strip_prefix("b:") {
                            Some(text) => (true, text),
                            None => (false, *run),
                        };
                        let field = text.strip_prefix('#');
                        let mut run = TextRun::plain(field.unwrap_or(text), 18.);
                        run.bold = bold;
                        run.origin = Source::new(at);
                        if field.is_some() {
                            run.origin = run.origin.as_field();
                        }
                        run
                    })
                    .collect();
                line
            })
            .collect()
    }

    /// The same way back.
    fn seen(lines: &[TextParagraph]) -> Vec<Vec<String>> {
        let run = |run: &TextRun| {
            let bold = if run.bold { "b:" } else { "" };
            let field = if run.origin.is_field() { "#" } else { "" };
            format!("{bold}{field}{}", run.text)
        };
        let line = |line: &TextParagraph| line.runs.iter().map(run).collect();
        lines.iter().map(line).collect()
    }

    fn bold(lines: &mut [TextParagraph], part: Range<usize>, on: bool) -> Range<usize> {
        change_part(lines, &part, |inside| {
            for run in inside.iter_mut().flat_map(|line| &mut line.runs) {
                run.bold = on;
            }
        })
    }

    #[test]
    fn a_part_gets_its_own_runs_and_loses_them_again() {
        let mut text = lines(&[&["Port Said"], &[""], &["ميناء بحر"]]);
        assert_eq!(bold(&mut text, 5..9, true), 5..9);
        assert_eq!(seen(&text)[0], ["Port ", "b:Said"]);
        // Both pieces know where they come from.
        assert_eq!(text[0].runs[0].origin.at(), text[0].runs[1].origin.at());
        bold(&mut text, 0..9, false);
        assert_eq!(seen(&text)[0], ["Port Said"]);
        // From a word of one line to one of another, with the blank one.
        let arabic = "Port Said\n\n".len();
        bold(&mut text, 5..arabic + "ميناء".len(), true);
        assert_eq!(
            seen(&text),
            [vec!["Port ", "b:Said"], vec!["b:"], vec!["b:ميناء", " بحر"]]
        );
        // A line that is only reached stays.
        let mut text = lines(&[&["ab"], &[""], &["cd"]]);
        bold(&mut text, 0..3, true);
        assert_eq!(seen(&text), [["b:ab"], [""], ["cd"]]);
        // The last one is a part of all.
        let mut text = lines(&[&["ab"], &[""]]);
        bold(&mut text, 0..3, true);
        assert_eq!(seen(&text), [["b:ab"], ["b:"]]);
        // A caret in a blank line is in it.
        let mut text = lines(&[&["ab"], &[""], &["cd"]]);
        bold(&mut text, 3..3, true);
        assert_eq!(seen(&text), [["ab"], ["b:"], ["cd"]]);
    }

    #[test]
    fn a_part_that_does_not_fit_does_no_harm() {
        for part in [0..0, 7..90, 90..95, 1..3] {
            let mut text = lines(&[&["ميناء"]]);
            bold(&mut text, part, true);
            assert_eq!(text[0].plain_text(), "ميناء");
        }
        assert_eq!(change_part(&mut [], &(0..4), |_| {}), 0..0);
        assert!(part_of(&[], &(0..4)).is_empty());
        assert!(look_at(&[], 0).is_none());
    }

    #[test]
    fn a_number_that_fills_itself_in_stays_whole() {
        let mut text = lines(&[&["Page ", "#12", " of 20"]]);
        assert_eq!(bold(&mut text, 6..9, true), 5..9);
        assert_eq!(seen(&text)[0], ["Page ", "b:#12", "b: o", "f 20"]);
        // What is typed beside it is text.
        let text = lines(&[&["Page ", "#12"]]);
        let typed = Typed {
            gone: 7..7,
            new: "!",
        };
        assert_eq!(
            seen(&type_text(&text, &typed, None).unwrap())[0],
            ["Page ", "#12", "!"]
        );
    }

    #[test]
    fn the_part_follows_letters_of_another_length() {
        let mut text = lines(&[&["aııb"]]);
        let part = change_part(&mut text, &(1..5), |inside| {
            inside[0].runs[0].text = "II".into();
        });
        assert_eq!((text[0].plain_text().as_str(), part), ("aIIb", 1..3));
    }

    #[test]
    fn what_is_typed_looks_like_the_letter_before() {
        let was = lines(&[&["b:aa", "aa"], &["cd"]]);
        let write = |part: Range<usize>, now: &str, caret| {
            let old = "aaaa\ncd";
            let typed = Typed::between(old, now, part, caret).unwrap();
            seen(&type_text(&was, &typed, None).unwrap())
        };
        // Among equal letters only the caret tells which one is new.
        assert_eq!(write(2..2, "aaaaa\ncd", 3)[0], ["b:aaa", "aa"]);
        assert_eq!(write(3..3, "aaaaa\ncd", 4)[0], ["b:aa", "aaa"]);
        assert_eq!(write(0..0, "aaaaa\ncd", 1)[0], ["b:aaa", "aa"]);
        // Backspace, Delete, and over the chosen letters.
        assert_eq!(write(2..2, "aaa\ncd", 1)[0], ["b:a", "aa"]);
        assert_eq!(write(2..2, "aaa\ncd", 2)[0], ["b:aa", "a"]);
        assert_eq!(write(1..3, "axa\ncd", 2)[0], ["b:ax", "a"]);
        // A new line, and two that become one.
        assert_eq!(
            write(2..2, "aa\naa\ncd", 3),
            [vec!["b:aa"], vec!["aa"], vec!["cd"]]
        );
        assert_eq!(write(5..5, "aaaacd", 4), [["b:aa", "aa", "cd"]]);
        // The look of a blank line is its own.
        let text = lines(&[&["b:ab"], &[""]]);
        let typed = Typed {
            gone: 0..3,
            new: "",
        };
        assert_eq!(seen(&type_text(&text, &typed, None).unwrap()), [[""]]);
        // Nothing is left, and the look stays.
        assert_eq!(write(0..7, "", 0), [["b:"]]);
        // The caret does not fit to the change.
        assert_eq!(Typed::between("ab", "xyz", 1..1, 2), None);
        assert_eq!(Typed::between("ab", "abc", 0..0, 9), None);
    }

    #[test]
    fn a_chosen_look_is_for_what_comes_next() {
        let was = lines(&[&["ab"]]);
        let mut look = look_at(&was, 1).unwrap();
        look.bold = true;
        let typed = Typed {
            gone: 1..1,
            new: "x\ny",
        };
        assert_eq!(
            seen(&type_text(&was, &typed, Some(look)).unwrap()),
            [vec!["a", "b:x"], vec!["b:y", "b"]]
        );
    }

    #[test]
    fn a_line_that_goes_leaves_the_next_one_alone() {
        let mut was = lines(&[&["ab"], &["cd"]]);
        was[1].list = crate::edit::ListItem::bullet(18.);
        let typed = Typed {
            gone: 0..3,
            new: "",
        };
        let now = type_text(&was, &typed, None).unwrap();
        assert_eq!(
            (seen(&now), now[0].list.shows()),
            (vec![vec!["cd".to_owned()]], true)
        );
    }

    #[test]
    fn the_lines_of_a_part() {
        let text = lines(&[&["ab"], &["cd"], &["ef"]]);
        for (part, on) in [
            (0..0, 0..1),
            (1..4, 0..2),
            (0..3, 0..1),
            (3..3, 1..2),
            (0..8, 0..3),
            (90..99, 2..3),
        ] {
            assert_eq!(lines_of(&text, &part), on, "{part:?}");
        }
    }
}
