// SPDX-License-Identifier: MPL-2.0
//! The notes of a slide. The app shows them as plain lines, so an edit is
//! matched with the lines and words of the file, which keep their look.
use super::patch::{Patch, escape};
use crate::{Element, N};
use roxmltree::Node;
use std::fmt::Write as _;

/// The text of a paragraph. A line break in it starts another line.
pub(crate) fn spoken(paragraph: N) -> String {
    let lines = lines_of(paragraph).into_iter().map(|line| line.text);
    lines.collect::<Vec<_>>().join("\n")
}

/// One line of the notes as the file has it.
struct Line<'a> {
    paragraph: N<'a>,
    /// The line break before it. The others start a paragraph.
    after: Option<N<'a>>,
    runs: Vec<(N<'a>, String)>,
    text: String,
}

fn lines_of<'a>(paragraph: N<'a>) -> Vec<Line<'a>> {
    let line = |after| Line {
        paragraph,
        after,
        runs: vec![],
        text: String::new(),
    };
    let mut out = vec![];
    let mut now = line(None);
    for n in paragraph.children().filter(Node::is_element) {
        match n.tag() {
            "pPr" | "endParaRPr" => {}
            "br" => out.push(std::mem::replace(&mut now, line(Some(n)))),
            tag => {
                let words = if matches!(tag, "r" | "fld") {
                    n.child("t").text().unwrap_or("").to_owned()
                } else {
                    crate::content(n)
                };
                let words = words.replace(['\n', '\r'], " ");
                now.text.push_str(&words);
                now.runs.push((n, words));
            }
        }
    }
    out.push(now);
    out
}

/// Where a line of the new notes comes from.
#[derive(Clone, Copy, PartialEq)]
enum Match {
    Same(usize),
    Edited(usize),
    /// A new one, that looks like this.
    New(usize),
}

impl Match {
    fn line(self) -> usize {
        let (Self::Same(at) | Self::Edited(at) | Self::New(at)) = self;
        at
    }
}

/// How many letters two lines have in common at the start and at the end.
fn shared(a: &str, b: &str) -> (usize, usize) {
    let head = a.chars().zip(b.chars()).take_while(|(a, b)| a == b).count();
    let rest = a.chars().count().min(b.chars().count()) - head;
    let both = a.chars().rev().zip(b.chars().rev());
    (head, both.take(rest).take_while(|(a, b)| a == b).count())
}

fn follow(old: &[Line], new: &[&str]) -> Vec<Match> {
    let same = |(a, b): &(&Line, &&str)| a.text == **b;
    let head = old.iter().zip(new).take_while(same).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(same)
        .count();
    let mut out: Vec<_> = (0..head).map(Match::Same).collect();
    let (from, to) = (old.len() - tail, new.len() - tail);
    let (a, b) = (&old[head..from], &new[head..to]);

    // Lines that are still there, in the same order, tell where the others are.
    let mut pairs = vec![];
    if a.len().saturating_mul(b.len()) <= 1_000_000 {
        let width = b.len() + 1;
        let mut length = vec![0_u32; (a.len() + 1) * width];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                length[i * width + j] = if a[i].text == b[j] {
                    length[(i + 1) * width + j + 1] + 1
                } else {
                    length[(i + 1) * width + j].max(length[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < a.len() && j < b.len() {
            if a[i].text == b[j] {
                pairs.push((i, j));
                (i, j) = (i + 1, j + 1);
            } else if length[(i + 1) * width + j] >= length[i * width + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    pairs.push((a.len(), b.len()));
    let (mut i, mut j) = (0, 0);
    for (next, at) in pairs {
        let gap = &a[i..next];
        for (k, line) in b[j..at].iter().enumerate() {
            let near = k.min(gap.len().saturating_sub(1));
            let best = (0..gap.len())
                .filter(|_| gap.len().saturating_mul(at - j) <= 10_000)
                .map(|g| {
                    let (start, end) = shared(&gap[g].text, line);
                    (start + end, std::cmp::Reverse(g.abs_diff(near)), g)
                })
                .max();
            out.push(match best {
                Some((common, _, g)) if common > 0 => Match::Edited(head + i + g),
                _ if k < gap.len() => Match::Edited(head + i + k),
                _ => Match::New((head + i + near).saturating_sub(usize::from(gap.is_empty()))),
            });
        }
        if at < b.len() {
            out.push(Match::Same(head + next));
        }
        (i, j) = (next + 1, at + 1);
    }
    out.extend((from..old.len()).map(Match::Same));
    out
}

/// Whether the first letter is of a script that goes from right to left.
fn rtl(line: &str) -> bool {
    line.chars().find(|c| c.is_alphabetic()).is_some_and(
        |c| matches!(c, '\u{590}'..='\u{8FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}'),
    )
}

/// The settings of a new paragraph for a line in Arabic, for example.
pub(crate) fn direction(line: &str) -> &'static str {
    if rtl(line) {
        r#"<a:pPr algn="r" rtl="1"/>"#
    } else {
        ""
    }
}

struct Writer<'a> {
    text: &'a str,
    /// How many texts were a field and are not now.
    fixed: usize,
}

impl<'a> Writer<'a> {
    fn raw(&self, n: N) -> &'a str {
        &self.text[n.range()]
    }

    /// The look of a run, for other text. A link stays with its own words.
    fn look(&self, run: Option<N>, whole: bool) -> String {
        let pr = run.map(|n| n.child("rPr")).filter(Node::is_element);
        let Some(pr) = pr else {
            return String::new();
        };
        let mut patch = Patch::new(self.text);
        if !whole {
            pr.children()
                .filter(|n| n.tag().starts_with("hlink"))
                .for_each(|n| patch.remove(n));
        }
        patch.finish(pr.range())
    }

    fn run(&self, out: &mut String, look: &str, words: &str) {
        if !words.is_empty() {
            let _ = write!(out, "<a:r>{look}<a:t>{}</a:t></a:r>", escape(words));
        }
    }

    fn edited(&mut self, out: &mut String, old: &Line, new: &str) {
        let (head, tail) = shared(&old.text, new);
        let end = old.text.chars().count() - tail;
        let letters: Vec<char> = new.chars().collect();
        let fresh: String = letters[head..letters.len() - tail].iter().collect();
        // New text looks like what it replaces, or else like what is before it.
        let mut at = 0;
        let spans: Vec<_> = old
            .runs
            .iter()
            .map(|(_, words)| {
                let start = at;
                at += words.chars().count();
                (start, at)
            })
            .collect();
        let host = if end > head {
            spans.iter().position(|(s, e)| *e > head && *s < end)
        } else {
            let before = spans.iter().position(|(s, e)| *s < head && head <= *e);
            before.or_else(|| spans.iter().position(|(s, e)| e > s))
        };
        if host.is_none() {
            self.run(out, "", &fresh);
        }
        for (i, ((n, words), (s, e))) in old.runs.iter().zip(spans).enumerate() {
            let part = |from: usize, to: usize| -> String {
                let count = to.saturating_sub(from);
                words.chars().skip(from - s).take(count).collect()
            };
            let before = part(s, e.min(head).max(s));
            let after = part(s.max(end).min(e), e);
            let whole = e <= head || s >= end;
            let here = host == Some(i) && !fresh.is_empty();
            let link = n.child("rPr").child("hlinkClick").is_element();
            // In front of everything, or behind a run that is no plain text.
            let first = here && head == 0 && end == 0;
            if whole && (!here || first || link || n.tag() != "r") {
                if first {
                    self.run(out, &self.look(Some(*n), false), &fresh);
                }
                out.push_str(self.raw(*n));
                if here && !first {
                    self.run(out, &self.look(Some(*n), false), &fresh);
                }
                continue;
            }
            if n.tag() != "r" && (here || !before.is_empty() || !after.is_empty()) {
                self.fixed += 1;
            }
            let look = self.look(Some(*n), true);
            let fresh = if here { fresh.as_str() } else { "" };
            self.run(out, &look, &format!("{before}{fresh}{after}"));
        }
    }

    fn write(&mut self, old: &[Line], new: &[&str]) -> String {
        let mut out = String::new();
        // The paragraph that is open.
        let mut open: Option<N> = None;
        let mut before: Option<Match> = None;
        let close = |out: &mut String, open: Option<N>, text: &str| {
            if let Some(paragraph) = open {
                let end = paragraph.child("endParaRPr");
                if end.is_element() {
                    out.push_str(&text[end.range()]);
                }
                out.push_str("</a:p>");
            }
        };
        for (from, words) in follow(old, new).into_iter().zip(new) {
            let line = &old[from.line()];
            let follows = before.is_some_and(|before| {
                !matches!(before, Match::New(_)) && before.line() + 1 == from.line()
            });
            match line.after {
                Some(br) if follows && !matches!(from, Match::New(_)) => {
                    out.push_str(self.raw(br));
                }
                _ => {
                    close(&mut out, open, self.text);
                    out.push_str("<a:p>");
                    let pr = line.paragraph.child("pPr");
                    if pr.is_element() {
                        out.push_str(self.raw(pr));
                    } else if old.iter().all(|line| line.text.is_empty()) {
                        out.push_str(direction(words));
                    }
                    open = Some(line.paragraph);
                }
            }
            match from {
                Match::Same(_) => line.runs.iter().for_each(|(n, _)| {
                    out.push_str(self.raw(*n));
                }),
                Match::Edited(_) => self.edited(&mut out, line, words),
                Match::New(_) => {
                    let look = self.look(line.runs.last().map(|(n, _)| *n), false);
                    self.run(&mut out, &look, words);
                }
            }
            before = Some(from);
        }
        close(&mut out, open, self.text);
        out
    }
}

/// The notes with other text, and how many fields are ordinary text now. None
/// when there is no place for text.
pub(super) fn write(text: &str, root: N, notes: &str) -> Option<(String, usize)> {
    let bodies: Vec<N> = root
        .descendants()
        .filter(|n| n.tag() == "sp" && matches!(n.find("ph").a("type"), "" | "body"))
        .map(|n| n.child("txBody"))
        .filter(Node::is_element)
        .collect();
    let first = *bodies.first()?;
    let old: Vec<Line> = bodies
        .iter()
        .flat_map(|body| body.children().filter(|n| n.tag() == "p"))
        .flat_map(lines_of)
        .collect();
    let new: Vec<&str> = notes.split('\n').collect();
    let mut writer = Writer { text, fixed: 0 };
    let xml = if old.is_empty() {
        let lines = new.iter().map(|line| {
            let mut out = format!("<a:p>{}", direction(line));
            writer.run(&mut out, "", line);
            out + "</a:p>"
        });
        lines.collect()
    } else {
        writer.write(&old, &new)
    };
    let mut patch = Patch::new(text);
    super::content::set_paragraphs(&mut patch, first, &xml);
    for other in &bodies[1..] {
        // Its lines are in the first one now.
        if let Some(object) = other.parent() {
            patch.remove(object);
        }
    }
    Some((patch.finish(0..text.len()), writer.fixed))
}
