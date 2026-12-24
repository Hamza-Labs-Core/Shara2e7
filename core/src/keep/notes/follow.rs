// SPDX-License-Identifier: MPL-2.0
//! Which letters of the new notes were there before. Words are compared, over
//! all the notes, and the end of a line is a word of its own.
use std::{
    collections::{HashMap, VecDeque},
    hash::Hash,
    ops::Range,
};

/// How many pairs of words, or of lines, are compared at most.
const MOST: usize = 4_000_000;

struct Word {
    at: Range<usize>,
    id: usize,
    weight: u32,
}

/// A number for each different thing.
fn number<T: Hash + Eq>(known: &mut HashMap<T, usize>, thing: T) -> usize {
    let next = known.len();
    *known.entry(thing).or_insert(next)
}

fn words<'a>(text: &'a [char], known: &mut HashMap<&'a [char], usize>) -> Vec<Word> {
    let mut out = vec![];
    let mut start = 0;
    while start < text.len() {
        let letters = text[start..].iter().take_while(|c| c.is_alphanumeric());
        let long = letters.count();
        let at = start..start + long.max(1);
        start = at.end;
        out.push(Word {
            id: number(known, &text[at.clone()]),
            // A space that is the same says little.
            weight: match text[at.start] {
                _ if long > 0 => 64,
                '\n' => 8,
                _ => 1,
            },
            at,
        });
    }
    out
}

/// The things that both have in the same order, as many as possible.
fn common(a: &[usize], b: &[usize], weight: impl Fn(usize) -> u32) -> Vec<(usize, usize)> {
    let width = b.len() + 1;
    let mut best = vec![0_u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            best[i * width + j] = if a[i] == b[j] {
                best[(i + 1) * width + j + 1].saturating_add(weight(i))
            } else {
                best[(i + 1) * width + j].max(best[i * width + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = vec![];
    while i < a.len() && j < b.len() {
        if a[i] == b[j] {
            out.push((i, j));
            (i, j) = (i + 1, j + 1);
        } else if best[(i + 1) * width + j] >= best[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    out
}

struct Follow {
    /// Where each new letter was before.
    was: Vec<Option<usize>>,
    /// How many pairs may still be compared.
    left: usize,
}

impl Follow {
    fn found(&mut self, a: &[Word], b: &[Word]) {
        for (a, b) in a.iter().zip(b) {
            for (from, to) in a.at.clone().zip(b.at.clone()) {
                self.was[to] = Some(from);
            }
        }
    }

    fn may(&mut self, a: usize, b: usize) -> bool {
        let left = self.left.checked_sub(a.saturating_mul(b));
        self.left = left.unwrap_or(self.left);
        left.is_some()
    }

    fn compare(&mut self, a: &[Word], b: &[Word], lines: bool) {
        let same = |(a, b): &(&Word, &Word)| a.id == b.id;
        let head = a.iter().zip(b).take_while(same).count();
        self.found(&a[..head], &b[..head]);
        let (a, b) = (&a[head..], &b[head..]);
        let ends = a.iter().rev().zip(b.iter().rev());
        let tail = ends.take_while(same).count();
        let (a, more_a) = a.split_at(a.len() - tail);
        let (b, more_b) = b.split_at(b.len() - tail);
        self.found(more_a, more_b);
        if a.is_empty() || b.is_empty() {
            return;
        }
        if self.may(a.len(), b.len()) {
            let ids = |words: &[Word]| words.iter().map(|w| w.id).collect::<Vec<_>>();
            for (i, j) in common(&ids(a), &ids(b), |i| a[i].weight) {
                self.found(&a[i..=i], &b[j..=j]);
            }
        } else if lines {
            self.compare_lines(a, b);
        }
    }

    /// For long notes: whole lines first, and words only between them.
    fn compare_lines(&mut self, a: &[Word], b: &[Word]) {
        let mut known = HashMap::new();
        // Its number, and its words.
        let mut split = |words: &[Word]| -> (Vec<usize>, Vec<Range<usize>>) {
            let mut end = 0;
            let lines = words.split_inclusive(|word| word.weight == 8);
            lines
                .map(|line| {
                    end += line.len();
                    let ids: Vec<_> = line.iter().map(|word| word.id).collect();
                    (number(&mut known, ids), end - line.len()..end)
                })
                .unzip()
        };
        let ((a_ids, a_at), (b_ids, b_at)) = (split(a), split(b));
        if !self.may(a_ids.len(), b_ids.len()) {
            return;
        }
        let long = |i: usize| u32::try_from(a_at[i].len()).unwrap_or(u32::MAX);
        let (mut i, mut j) = (0, 0);
        for (x, y) in common(&a_ids, &b_ids, long) {
            let (x, y) = (a_at[x].clone(), b_at[y].clone());
            self.compare(&a[i..x.start], &b[j..y.start], false);
            (i, j) = (x.end, y.end);
            self.found(&a[x], &b[y]);
        }
        self.compare(&a[i..], &b[j..], false);
    }
}

/// Where each letter of the new text was in the old one, by whole words.
pub(super) fn same_words(old: &[char], new: &[char]) -> Vec<Option<usize>> {
    let mut known = HashMap::new();
    let (a, b) = (words(old, &mut known), words(new, &mut known));
    let mut follow = Follow {
        was: vec![None; new.len()],
        left: MOST,
    };
    follow.compare(&a, &b, true);
    follow.was
}

/// What was replaced, and by what. One of both can be empty.
fn gaps(was: &[Option<usize>], old: usize) -> Vec<(Range<usize>, Range<usize>)> {
    let mut out = vec![];
    let (mut i, mut j) = (0, 0);
    let end = std::iter::once((was.len(), Some(old)));
    for (at, from) in was.iter().copied().enumerate().chain(end) {
        if let Some(from) = from {
            if from > i || at > j {
                out.push((i..from, j..at));
            }
            (i, j) = (from + 1, at + 1);
        }
    }
    out
}

/// A place where the text changed.
pub(super) struct Gap {
    pub(super) old: Range<usize>,
    pub(super) new: Range<usize>,
    /// The parts of lines that were there, and those that are there now.
    /// Lines that only moved are in neither.
    pub(super) gone: Vec<Range<usize>>,
    pub(super) fresh: Vec<Range<usize>>,
}

/// Whole lines that are at another place now.
pub(super) struct Moves {
    /// Where each starts in the old text and in the new one.
    pub(super) all: Vec<(usize, Range<usize>)>,
    away: Vec<bool>,
    here: Vec<bool>,
}

impl Moves {
    /// Each old line is used once. The letters of the lines found here are no
    /// longer in `was`, where everything stays in its order.
    pub(super) fn find(old: &[char], new: &[char], was: &mut [Option<usize>]) -> Self {
        let mut moves = Self {
            all: vec![],
            away: vec![false; old.len()],
            here: vec![false; new.len()],
        };
        let mut stays = vec![false; old.len()];
        let mut open = vec![];
        for line in lines(new, 0..new.len()) {
            if !new[line.clone()].iter().any(|c| c.is_alphanumeric()) {
                continue;
            }
            let from = was[line.start].map(|from| from..from + line.len());
            let whole = from.filter(|from| {
                let start = from.start == 0 || old[from.start - 1] == '\n';
                let end = old.get(from.end).is_none_or(|c| *c == '\n');
                let mut letters = from.clone().zip(line.clone());
                start && end && letters.all(|(from, at)| was[at] == Some(from))
            });
            match whole {
                Some(from) => stays[from.start] = true,
                None => open.push(line),
            }
        }
        let mut free: HashMap<&[char], VecDeque<Range<usize>>> = HashMap::new();
        for line in lines(old, 0..old.len()) {
            if !line.is_empty() && !stays[line.start] {
                free.entry(&old[line.clone()]).or_default().push_back(line);
            }
        }
        for line in open {
            let found = free.get_mut(&new[line.clone()]);
            if let Some(from) = found.and_then(VecDeque::pop_front) {
                moves.away[from.clone()].fill(true);
                moves.here[line.clone()].fill(true);
                moves.all.push((from.start, line));
            }
        }
        for (from, here) in was.iter_mut().zip(&moves.here) {
            if *here || from.is_some_and(|from| moves.away[from]) {
                *from = None;
            }
        }
        moves
    }

    pub(super) fn gaps(&self, old: &[char], new: &[char], was: &[Option<usize>]) -> Vec<Gap> {
        let parts = |text: &[char], at: &Range<usize>, moved: &[bool]| {
            let mut parts = lines(text, at.clone());
            parts.retain(|part| part.is_empty() || !moved[part.start]);
            parts
        };
        let all = gaps(was, old.len()).into_iter();
        all.map(|(a, b)| Gap {
            gone: parts(old, &a, &self.away),
            fresh: parts(new, &b, &self.here),
            old: a,
            new: b,
        })
        .collect()
    }

    /// A word that is spelled a little differently is still the same one. Only
    /// letters that are `plain` in the old text can be found this way.
    pub(super) fn spelled(
        &self,
        old: &[char],
        new: &[char],
        was: &mut [Option<usize>],
        plain: impl Fn(usize) -> bool,
    ) {
        for gap in self.gaps(old, new, was) {
            for (a, b) in gap.gone.into_iter().zip(gap.fresh) {
                let same = |(i, j): &(usize, usize)| old[*i] == new[*j] && plain(*i);
                let head = a.clone().zip(b.clone()).take_while(same).count();
                let ends = (a.start + head..a.end).rev();
                let ends = ends.zip((b.start + head..b.end).rev());
                let tail = ends.take_while(same).count();
                if (head + tail) * 2 < a.len().max(b.len()) {
                    continue;
                }
                for k in 0..head {
                    was[b.start + k] = Some(a.start + k);
                }
                for k in 1..=tail {
                    was[b.end - k] = Some(a.end - k);
                }
            }
        }
    }
}

/// The parts of some text that are on lines of their own.
pub(super) fn lines(text: &[char], at: Range<usize>) -> Vec<Range<usize>> {
    let mut start = at.start;
    let parts = text[at].split(|c| *c == '\n');
    parts
        .map(|part| {
            let line = start..start + part.len();
            start = line.end + 1;
            line
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(old: &str, new: &str) -> String {
        let [old, new] = [old, new].map(|s| s.chars().collect::<Vec<_>>());
        let was = same_words(&old, &new);
        let mut last = None;
        for from in was.iter().flatten() {
            assert!(last < Some(*from));
            last = Some(*from);
        }
        let letters = new.iter().zip(&was);
        letters
            .map(|(c, was)| match was {
                Some(from) => {
                    assert_eq!(old[*from], *c);
                    *c
                }
                None => '_',
            })
            .collect()
    }

    #[test]
    fn words_are_found_between_others() {
        assert_eq!(
            kept("Say hello now", "Please say hello today"),
            "______ ____hello _____"
        );
        assert_eq!(kept("Page 7", "Page 17"), "Page __");
        assert_eq!(kept("A\nB", "A B"), "A_B");
        assert_eq!(kept("", "A"), "_");
        assert_eq!(kept("A", ""), "");
    }

    #[test]
    fn a_moved_line_is_found_once() {
        let [old, new] =
            ["One\nTwo a\n\nSix", "Six\nOne\nSix\n\nTwo b"].map(|s| s.chars().collect::<Vec<_>>());
        let mut was = same_words(&old, &new);
        let moves = Moves::find(&old, &new, &mut was);
        assert_eq!(moves.all.len(), 1);
        assert_eq!(moves.all[0].0, 11);
        assert!(was.iter().flatten().is_sorted());
    }

    #[test]
    fn long_notes_are_compared_by_lines() {
        let line = |i: usize| format!("Line {i} of the tides\n");
        let old: String = (0..1500).map(line).collect();
        // Something else at the start, in the middle and at the end.
        let new: String = (0..1500)
            .map(|i| match i {
                0 | 750 | 1499 => format!("Row {i} of the tides\n"),
                _ => line(i),
            })
            .collect();
        assert_eq!(kept(&old, &new), new.replace("Row", "___"));
        // Nothing in common, and far too much to compare.
        let old: String = (0..9000).map(|i| format!("a{i}\n\n")).collect();
        let new: String = (0..9000).map(|i| format!("b{i}\n.\n")).collect();
        assert_eq!(kept(&old, &new).len(), new.len());
    }
}
