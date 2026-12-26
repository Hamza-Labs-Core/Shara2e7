// SPDX-License-Identifier: MPL-2.0
//! The notes of a slide. An edit to the text is
//! matched with the lines and words of the file, which keep their look.
use super::patch::{Patch, escape};
use crate::{Element, N};
use roxmltree::Node;
use std::{collections::HashSet, fmt::Write as _, ops::Range};

mod follow;
pub(crate) mod languages;

/// The text of a paragraph. A line break in it starts another line.
pub(crate) fn spoken(paragraph: N) -> String {
    let lines = lines_of(paragraph).into_iter().map(|line| line.text);
    lines.collect::<Vec<_>>().join("\n")
}

/// One line of the notes as the file has it.
pub(crate) struct Line<'a> {
    pub(crate) paragraph: N<'a>,
    /// The line break before it. The others start a paragraph.
    pub(crate) after: Option<N<'a>>,
    pub(crate) runs: Vec<(N<'a>, String)>,
    pub(crate) text: String,
}

pub(crate) fn lines_of<'a>(paragraph: N<'a>) -> Vec<Line<'a>> {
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

/// The old notes, letter by letter.
struct Old<'a> {
    lines: Vec<Line<'a>>,
    letters: Vec<char>,
    /// Where each line starts.
    starts: Vec<usize>,
    /// The runs of all lines, and their letters.
    runs: Vec<(N<'a>, Range<usize>)>,
    /// The run of each letter. The end of a line has none.
    run_of: Vec<Option<usize>>,
    /// The first run of each line, and the end.
    firsts: Vec<usize>,
}

impl<'a> Old<'a> {
    fn new(lines: Vec<Line<'a>>) -> Self {
        let mut old = Self {
            lines: vec![],
            letters: vec![],
            starts: vec![],
            runs: vec![],
            run_of: vec![],
            firsts: vec![0],
        };
        for line in &lines {
            if !old.starts.is_empty() {
                old.letters.push('\n');
                old.run_of.push(None);
            }
            old.starts.push(old.letters.len());
            for (n, words) in &line.runs {
                let start = old.letters.len();
                old.letters.extend(words.chars());
                let end = old.letters.len();
                old.run_of.resize(end, Some(old.runs.len()));
                old.runs.push((*n, start..end));
            }
            old.firsts.push(old.runs.len());
        }
        old.lines = lines;
        old
    }

    fn line_at(&self, letter: usize) -> usize {
        self.starts.partition_point(|start| *start <= letter) - 1
    }

    /// Ordinary text, and no field, for example.
    fn plain(&self, run: usize) -> bool {
        self.runs[run].0.tag() == "r"
    }

    /// What it says about its link, if it has one.
    fn link(&self, run: usize) -> Option<&'a str> {
        let mut inside = self.runs[run].0.child("rPr").children();
        let link = inside.find(|n| n.tag().starts_with("hlink"))?;
        Some(&link.document().input_text()[link.range()])
    }

    /// Whether two lines have only line breaks between them.
    fn together(&self, first: usize, second: usize) -> bool {
        first < second && self.lines[first].paragraph == self.lines[second].paragraph
    }
}

/// Whether a field is still a word of its own, and no part of a number.
fn alone(old: &[char], was: &Range<usize>, new: &[char], at: usize) -> bool {
    let joined = |c: Option<&char>, next: Option<&char>| {
        matches!(c, Some('.' | ',' | '٫' | '٬')) && next.is_some_and(|c| c.is_alphanumeric())
    };
    let behind = |text: &[char], end: usize| [text.get(end).copied(), text.get(end + 1).copied()];
    let before =
        |text: &[char], start: usize| [1, 2].map(|back| start.checked_sub(back).map(|at| text[at]));
    let same = [
        (before(old, was.start), before(new, at)),
        (behind(old, was.end), behind(new, at + was.len())),
    ];
    same.into_iter()
        .all(|(was, now)| was == now || !joined(now[0].as_ref(), now[1].as_ref()))
}

/// What a letter of the new notes looks like.
#[derive(Clone, Copy, PartialEq)]
struct Look {
    run: usize,
    /// It is in this run. The others only look like it, and are in no link.
    inside: bool,
}

/// What is ordinary text now, because other text is in its place.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Lost {
    pub(crate) fields: usize,
    pub(crate) links: usize,
}

/// The new notes, letter by letter.
struct New {
    letters: Vec<char>,
    /// Where each letter was in the old notes.
    was: Vec<Option<usize>>,
    looks: Vec<Option<Look>>,
    lines: Vec<Range<usize>>,
    /// The old line that each line was.
    from: Vec<Option<usize>>,
    /// The next old line that is still there.
    next: Vec<Option<usize>>,
}

impl New {
    fn read(old: &Old, notes: &str) -> (Self, Lost) {
        let letters: Vec<char> = notes.chars().collect();
        let mut was = follow::same_words(&old.letters, &letters);
        let moves = follow::Moves::find(&old.letters, &letters, &mut was);
        moves.spelled(&old.letters, &letters, &mut was, |at| {
            old.run_of[at].is_some_and(|run| old.plain(run))
        });
        let mut now = vec![None; old.letters.len()];
        for (at, from) in was.iter().enumerate() {
            if let Some(from) = from {
                now[*from] = Some(at);
            }
        }
        // A field stays only as a whole.
        for (run, (_, span)) in old.runs.iter().enumerate() {
            if old.plain(run) || span.is_empty() {
                continue;
            }
            let whole = now[span.start].is_some_and(|at| {
                let mut all = span.clone().enumerate();
                all.all(|(k, from)| now[from] == Some(at + k))
                    && alone(&old.letters, span, &letters, at)
            });
            if !whole {
                for from in span.clone() {
                    if let Some(at) = now[from].take() {
                        was[at] = None;
                    }
                }
            }
        }

        let look = |from: Option<usize>| {
            let run = old.run_of[from?]?;
            Some(Look { run, inside: true })
        };
        let lines = follow::lines(&letters, 0..letters.len());
        let mut new = Self {
            looks: was.iter().map(|from| look(*from)).collect(),
            from: vec![None; lines.len()],
            next: vec![None; lines.len()],
            letters,
            was,
            lines,
        };
        let mut instead = vec![None; new.letters.len()];
        let gaps = moves.gaps(&old.letters, &new.letters, &new.was);
        let replaced = new.replaced(old, &gaps, &now, &mut instead);
        let lost = new.lost(old, &moves, replaced);
        for (from, line) in moves.all {
            for (from, at) in (from..).zip(line) {
                new.was[at] = Some(from);
            }
        }
        new.trace(old, &instead);
        (new, lost)
    }

    /// New text looks like what it replaces, or else like what is before it.
    /// `instead` gets the old line of what it replaces. Tells which runs have
    /// other text in their place.
    fn replaced(
        &mut self,
        old: &Old,
        gaps: &[follow::Gap],
        now: &[Option<usize>],
        instead: &mut [Option<usize>],
    ) -> Vec<bool> {
        let mut replaced = vec![false; old.runs.len()];
        for gap in gaps {
            let mut fresh = gap.fresh.iter().flat_map(|part| part.clone());
            if fresh.any(|at| !self.letters[at].is_whitespace()) {
                for at in gap.gone.iter().flat_map(|part| part.clone()) {
                    if let Some(run) = old.run_of[at] {
                        replaced[run] = true;
                    }
                }
            }
            for (k, part) in gap.fresh.iter().enumerate() {
                if part.is_empty() {
                    continue;
                }
                let gone = gap.gone.get(k).filter(|gone| !gone.is_empty());
                let host = if let Some(gone) = gone {
                    instead[part.start] = Some(old.line_at(gone.start));
                    old.run_of[gone.start].map(|run| {
                        // Other words for all of a link are not in it.
                        let some = || old.runs[run].1.clone().any(|at| now[at].is_some());
                        let inside = old.plain(run) && (old.link(run).is_none() || some());
                        Look { run, inside }
                    })
                } else {
                    let before = gap.old.start.checked_sub(1);
                    let before = before.filter(|_| part.start == gap.new.start);
                    let before = before.and_then(|at| old.run_of[at]);
                    let after = (part.end == gap.new.end).then_some(gap.old.end);
                    let after = after.and_then(|at| *old.run_of.get(at)?);
                    before.or(after).map(|run| {
                        let between = before == after;
                        let inside = old.plain(run) && (old.link(run).is_none() || between);
                        Look { run, inside }
                    })
                };
                self.looks[part.clone()].fill(host);
            }
        }
        replaced
    }

    /// Count the fields and links that are gone and not just deleted: there is
    /// other text in their place, or their words are somewhere else now. The
    /// lines that moved get their looks here.
    fn lost(&mut self, old: &Old, moves: &follow::Moves, replaced: Vec<bool>) -> Lost {
        for (from, line) in &moves.all {
            for (from, at) in (*from..).zip(line.clone()) {
                self.looks[at] = old.run_of[from].map(|run| Look { run, inside: true });
            }
        }
        let mut kept = vec![false; old.runs.len()];
        for look in self.looks.iter().flatten().filter(|look| look.inside) {
            kept[look.run] = true;
        }
        let moved: HashSet<usize> = moves.all.iter().map(|(_, line)| line.start).collect();
        let mut typed = HashSet::new();
        for line in self
            .lines
            .iter()
            .filter(|line| !moved.contains(&line.start))
        {
            for word in self.words(line.clone()) {
                if word.clone().any(|at| self.was[at].is_none()) {
                    typed.insert(&self.letters[word]);
                }
            }
        }
        let known = (0..kept.len()).filter(|run| kept[*run]);
        let mut links: HashSet<&str> = known.filter_map(|run| old.link(run)).collect();
        let mut lost = Lost::default();
        for (run, (_, span)) in old.runs.iter().enumerate() {
            let link = old.link(run);
            if kept[run] || span.is_empty() || (old.plain(run) && link.is_none()) {
                continue;
            }
            let text = &old.letters[span.clone()];
            let mut words = text
                .split(|c| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .peekable();
            let again = words.peek().is_some() && words.all(|word| typed.contains(word));
            if !replaced[run] && !again {
                continue;
            }
            lost.fields += usize::from(!old.plain(run));
            lost.links += usize::from(link.is_some_and(|link| links.insert(link)));
        }
        lost
    }

    /// The words in a part of the new notes.
    fn words(&self, at: Range<usize>) -> Vec<Range<usize>> {
        let mut start = at.start;
        let parts = self.letters[at].split(|c| !c.is_alphanumeric());
        let parts = parts.map(|part| {
            let word = start..start + part.len();
            start = word.end + 1;
            word
        });
        parts.filter(|word| !word.is_empty()).collect()
    }

    /// Find the old line of each line.
    fn trace(&mut self, old: &Old, instead: &[Option<usize>]) {
        for (line, from) in self.lines.iter().zip(&mut self.from) {
            // The one that most of its words are from.
            let mut best = (0, None);
            let mut now = best;
            for at in line.clone() {
                let Some(was) = self.was[at] else { continue };
                let was = Some(old.line_at(was));
                if now.1 != was {
                    now = (0, was);
                }
                now.0 += if self.letters[at].is_alphanumeric() {
                    8
                } else {
                    1
                };
                if now.0 > best.0 {
                    best = now;
                }
            }
            *from = best
                .1
                .or_else(|| instead[line.clone()].iter().copied().flatten().next());
        }
        let mut next = None;
        for (from, after) in self.from.iter().zip(&mut self.next).rev() {
            *after = next;
            next = from.or(next);
        }
        // One without old words can be in the place of an old one.
        let mut used = vec![false; old.lines.len()];
        for from in self.from.iter().flatten() {
            used[*from] = true;
        }
        for (j, line) in self.lines.iter().enumerate() {
            if self.from[j].is_none() {
                let place = match line.start.checked_sub(1) {
                    None => Some(0),
                    Some(end) => self.was[end].map(|end| old.line_at(end) + 1),
                };
                self.from[j] = place.filter(|place| !std::mem::replace(&mut used[*place], true));
            }
        }
    }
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
        // What a check found in other words says nothing about these.
        patch.attr(pr, "dirty", None);
        patch.attr(pr, "err", None);
        patch.finish(pr.range())
    }

    fn run(&self, out: &mut String, look: &str, words: &str) {
        if !words.is_empty() {
            let _ = write!(out, "<a:r>{look}<a:t>{}</a:t></a:r>", escape(words));
        }
    }

    /// The settings of a paragraph for a new line. It goes in the direction of
    /// its own first letter, if it has one.
    fn turned(&self, pr: N, words: &str) -> String {
        if !pr.is_element() {
            return direction(words).into();
        }
        let right = rtl(words);
        let mut patch = Patch::new(self.text);
        if words.chars().any(char::is_alphabetic) && pr.yes("rtl") != right {
            patch.attr(pr, "rtl", right.then_some("1"));
            match (right, pr.a("algn")) {
                (true, "" | "l") => patch.attr(pr, "algn", Some("r")),
                (false, "r") => patch.attr(pr, "algn", None),
                _ => {}
            }
        }
        patch.finish(pr.range())
    }

    /// Whether a line has the direction of its text, and other text now. What
    /// somebody chose in the file stays.
    fn turns(&self, old: &Old, new: &New, line: &Range<usize>, from: usize) -> bool {
        let Line {
            paragraph, text, ..
        } = &old.lines[from];
        let pr = paragraph.child("pPr");
        if text.is_empty() {
            return pr.a("rtl").is_empty();
        }
        let words = |at: usize| new.letters[at].is_alphanumeric();
        let next = old.lines.get(from + 1);
        let alone = next.is_none_or(|next| next.paragraph != *paragraph);
        alone
            && pr.yes("rtl") == rtl(text)
            && line.clone().all(|at| !words(at) || new.was[at].is_none())
    }

    fn close(&self, out: &mut String, open: Option<N>) {
        if let Some(paragraph) = open {
            let end = paragraph.child("endParaRPr");
            if end.is_element() {
                out.push_str(self.raw(end));
            }
            out.push_str("</a:p>");
        }
    }

    fn write(&self, old: &Old, new: &New) -> String {
        let mut out = String::new();
        // The paragraph that is open.
        let mut open: Option<N> = None;
        let mut last = None;
        // The runs without text that are written.
        let mut done = vec![false; old.runs.len()];
        for (j, line) in new.lines.iter().enumerate() {
            let from = new.from[j];
            let near = from.or(last).or(new.next[j]).unwrap_or(0);
            let next = from.or(new.next[j]);
            let together = last.zip(next).filter(|(a, b)| old.together(*a, *b));
            if let Some(br) = together.and_then(|(_, next)| old.lines[next].after) {
                out.push_str(self.raw(br));
            } else {
                self.close(&mut out, open);
                let paragraph = old.lines[near].paragraph;
                open = Some(paragraph);
                out.push_str("<a:p>");
                let pr = paragraph.child("pPr");
                if from.is_none_or(|from| self.turns(old, new, line, from)) {
                    let words: String = new.letters[line.clone()].iter().collect();
                    out.push_str(&self.turned(pr, &words));
                } else if pr.is_element() {
                    out.push_str(self.raw(pr));
                }
            }
            last = from.or(last);

            let mut at = line.start;
            while at < line.end {
                let look = new.looks[at];
                let same = new.looks[at..line.end].iter().take_while(|l| **l == look);
                let part = at..at + same.count();
                at = part.end;
                let words: String = new.letters[part.clone()].iter().collect();
                let Some(Look { run, inside }) = look else {
                    let like = old.lines[near].runs.last().map(|(n, _)| *n);
                    self.run(&mut out, &self.look(like, false), &words);
                    continue;
                };
                let (n, span) = &old.runs[run];
                if inside {
                    let first = old.firsts[old.line_at(span.start)];
                    self.silent(&mut out, old, &mut done, first..run);
                }
                let whole = span.len() == part.len()
                    && span.clone().map(Some).eq(new.was[part].iter().copied());
                if inside && whole {
                    out.push_str(self.raw(*n));
                } else {
                    self.run(&mut out, &self.look(Some(*n), inside), &words);
                }
            }
            if let Some(from) = from {
                let runs = old.firsts[from]..old.firsts[from + 1];
                self.silent(&mut out, old, &mut done, runs);
            }
        }
        self.close(&mut out, open);
        out
    }

    /// What has no text of its own stays where it is.
    fn silent(&self, out: &mut String, old: &Old, done: &mut [bool], runs: Range<usize>) {
        for run in runs {
            let (n, span) = &old.runs[run];
            if span.is_empty() && !std::mem::replace(&mut done[run], true) {
                out.push_str(self.raw(*n));
            }
        }
    }
}

/// The notes with other text, and what is ordinary text now. None when there is
/// no place for text.
pub(crate) fn write(text: &str, root: N, notes: &str) -> Option<(String, Lost)> {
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
    let writer = Writer { text };
    let mut lost = Lost::default();
    let xml: String = if old.is_empty() {
        let lines = notes.split('\n').map(|line| {
            let mut out = format!("<a:p>{}", direction(line));
            writer.run(&mut out, "", line);
            out + "</a:p>"
        });
        lines.collect()
    } else {
        let old = Old::new(old);
        let (new, count) = New::read(&old, notes);
        lost = count;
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
    Some((patch.finish(0..text.len()), lost))
}
