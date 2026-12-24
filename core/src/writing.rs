// SPDX-License-Identifier: MPL-2.0
//! A text as it is drawn on a slide, for the people who write in it: where the
//! caret stands, where the chosen letters are, and which place is below the
//! pointer. Places are bytes of its lines with a line break between them.
use crate::{Box2, Slide, typography::TextLine};
use nosos_text::Affinity;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

struct Row {
    /// Where its paragraph starts in the text, and the part it shows.
    paragraph: usize,
    range: Range<usize>,
    line: TextLine,
}

/// What a press of the pointer chooses: nothing yet, a word, or a paragraph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Unit {
    Letter,
    Word,
    Line,
}

/// The caret as it is drawn. Where letters of two directions meet, one place in
/// the text has two on the slide: beside the letter before it, and beside the
/// one after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    /// The place in the text.
    pub at: usize,
    row: usize,
    /// How many letters of its row are to the left of it.
    left: usize,
}

/// The last text that was drawn on a slide.
pub struct Written {
    text: String,
    rows: Vec<Row>,
}

impl Slide {
    /// The text that was drawn last, when these are its lines. None when it is
    /// shown in another way, or neither upright nor turned by a right angle.
    pub fn written(&self, lines: &[String]) -> Option<Written> {
        let first = self.paragraphs.len().checked_sub(lines.len())?;
        let mut rows = vec![];
        let mut start = 0;
        for (i, text) in lines.iter().enumerate() {
            let paragraph = &self.paragraphs[first + i];
            if paragraph.text.get(paragraph.bullet_end..) != Some(text.as_str()) {
                return None;
            }
            let before = rows.len();
            let own = self.lines.iter().filter(|l| l.paragraph == first + i);
            rows.extend(own.map(|line| Row {
                paragraph: start,
                range: start + line.line.range.start..start + line.line.range.end,
                line: line.clone(),
            }));
            if rows.len() == before {
                return None;
            }
            start += text.len() + 1;
        }
        let square = |row: &Row| {
            let tr = row.line.turned;
            let none = |a: f32, b: f32| a.abs() + b.abs() < 0.001;
            none(tr.kx, tr.ky) || none(tr.sx, tr.sy)
        };
        (!rows.is_empty() && rows.iter().all(square)).then(|| Written {
            text: lines.join("\n"),
            rows,
        })
    }
}

impl Written {
    pub fn text(&self) -> &str {
        &self.text
    }

    fn row(&self, at: usize) -> usize {
        let after = self.rows.iter().rposition(|row| row.range.start <= at);
        after.unwrap_or(0)
    }

    /// How many letters of its row are to the left of a place. The carets of a
    /// row come from the left, two for each letter: its sides.
    fn left(&self, row: usize, at: usize) -> usize {
        let row = &self.rows[row];
        let at = at.saturating_sub(row.paragraph);
        let carets = &row.line.line.carets;
        let after = at > row.line.line.range.start;
        // Beside the letter before it, where what is typed goes on.
        let caret = carets
            .iter()
            .position(|c| after && c.byte == at && c.affinity == Affinity::Upstream)
            .or_else(|| carets.iter().position(|c| c.byte == at))
            .or_else(|| {
                let next = (0..carets.len()).filter(|i| carets[*i].byte > at);
                next.min_by_key(|i| carets[*i].byte)
            })
            .or_else(|| (0..carets.len()).max_by_key(|i| carets[*i].byte));
        caret.map_or(0, |i| i.div_ceil(2))
    }

    /// How far it is from the left of a row to the place after some letters.
    fn after(&self, row: usize, left: usize) -> f32 {
        let carets = &self.rows[row].line.line.carets;
        let caret = carets.get(2 * left).or(carets.last());
        caret.map_or(0., |c| c.x)
    }

    /// How far a place is from the left of its row.
    fn x(&self, row: usize, at: usize) -> f32 {
        self.after(row, self.left(row, at))
    }

    /// A break at the very end makes a line that has no letters yet.
    fn below(&self, row: usize, at: usize) -> bool {
        row + 1 == self.rows.len()
            && at >= self.rows[row].range.end
            && !self.rows[row].range.is_empty()
            && self.text.ends_with('\n')
            && self.text[self.rows[row].paragraph..].len() > 1
    }

    /// The caret at a place, as a box without a width, or without a height in
    /// a text that is turned to its side.
    pub fn caret(&self, at: usize) -> Box2 {
        self.caret_in(self.spot(at))
    }

    /// Where the caret is drawn at a place, when no arrow brought it there.
    pub fn spot(&self, at: usize) -> Spot {
        let at = at.min(self.text.len());
        let row = self.row(at);
        if self.below(row, at) {
            return self.last_line();
        }
        let left = self.left(row, at);
        Spot { at, row, left }
    }

    /// The line without letters after a break at the very end.
    fn last_line(&self) -> Spot {
        Spot {
            at: self.text.len(),
            row: self.rows.len(),
            left: 0,
        }
    }

    /// The caret at a spot, as [`Self::caret`] tells it.
    pub fn caret_in(&self, spot: Spot) -> Box2 {
        let last = self.rows.len() - 1;
        let line = &self.rows[spot.row.min(last)].line;
        let (x, top) = if spot.row > last {
            let start = self.rows[last].range.start;
            (self.x(last, start), line.top + line.height)
        } else {
            (self.after(spot.row, spot.left), line.top)
        };
        line.placed(x, top, 0., line.height)
    }

    /// Whether a row starts at the right.
    fn starts_right(&self, row: usize) -> bool {
        self.rows[row.min(self.rows.len() - 1)].line.line.rtl
    }

    /// The letter after some others of a row, from the left: its left and its
    /// right side. None when there is no more, or when it is not shown: the
    /// space where a line is broken.
    fn letter(&self, row: usize, left: usize) -> Option<(usize, usize)> {
        let row = self.rows.get(row)?;
        let sides = row.line.line.carets.get(2 * left..2 * left + 2)?;
        let [a, b] = [0, 1].map(|i| row.paragraph + sides[i].byte);
        (a.min(b) < self.end(row)).then_some((a, b))
    }

    /// The spot over the next letter of the row to one side, and where the
    /// letter starts in the text.
    fn over(&self, from: Spot, right: bool) -> Option<(Spot, usize)> {
        let row = self.rows.get(from.row)?;
        let count = row.line.line.carets.len() / 2;
        let mut left = from.left;
        loop {
            let letter = if right {
                Some(left).filter(|left| *left < count)?
            } else {
                left.checked_sub(1)?
            };
            left = if right { left + 1 } else { letter };
            if let Some((a, b)) = self.letter(from.row, letter) {
                let at = if right { b } else { a };
                return Some((Spot { at, left, ..from }, a.min(b)));
            }
        }
    }

    /// Where a row is entered that the caret comes to from the left, or else
    /// from the right.
    fn enter(&self, row: usize, from_left: bool) -> Spot {
        let count = self.rows[row].line.line.carets.len() / 2;
        let mut letters = 0..count;
        let shown = |left: &usize| self.letter(row, *left).is_some();
        let first = if from_left {
            letters.find(shown)
        } else {
            letters.rfind(shown)
        };
        match first.and_then(|left| Some((left, self.letter(row, left)?))) {
            Some((left, (at, _))) if from_left => Spot { at, row, left },
            Some((left, (_, at))) => Spot {
                at,
                row,
                left: left + 1,
            },
            None => {
                let at = self.rows[row].range.start;
                let left = self.left(row, at);
                Spot { at, row, left }
            }
        }
    }

    /// The place of a spot at the outer side of a row. A number at the end of
    /// an Arabic row is drawn from the left, so its left side is before its
    /// first digit; but there the row ends for who reads it, and what is typed
    /// goes on after the number. The same at the start of a row.
    ///
    /// A side that is the start or the end of the row anyway stays so, as in
    /// an Arabic word in a paragraph from left to right. And who chooses
    /// letters from an `anchor` gets all that the caret passed.
    fn outer(&self, spot: Spot, anchor: Option<usize>) -> Spot {
        let Some(row) = self.rows.get(spot.row) else {
            return spot;
        };
        let side = |right| self.over(spot, right).is_none();
        let (start, end) = (row.range.start, self.end(row));
        if side(false) == side(true) || spot.at == start || spot.at == end {
            return spot;
        }
        let at = if side(false) == row.line.line.rtl {
            end
        } else {
            start
        };
        match anchor {
            Some(from) if spot.at.abs_diff(from) >= at.abs_diff(from) => spot,
            _ => Spot { at, ..spot },
        }
    }

    /// Where the left or the right arrow brings the caret: over one letter, or
    /// from the side of a row to the next row or the one before. `anchor` is
    /// where the letters are chosen from, if they are.
    ///
    /// Rows can start at different sides. An arrow that comes to a row from the
    /// one before goes over its letters and on to the one after, and the other
    /// arrow goes all the way back. So `left_down` goes from step to step:
    /// whether the left arrow goes down, once that is known.
    pub fn beside(
        &self,
        from: Spot,
        right: bool,
        left_down: Option<bool>,
        anchor: Option<usize>,
    ) -> (Spot, Option<bool>) {
        let (to, left_down) = self.next(from, right, left_down);
        if to == from {
            return (from, left_down);
        }
        (self.outer(to, anchor), left_down)
    }

    fn next(&self, from: Spot, right: bool, left_down: Option<bool>) -> (Spot, Option<bool>) {
        if let Some((spot, _)) = self.over(from, right) {
            return (spot, left_down);
        }
        let left_down = left_down.unwrap_or_else(|| self.starts_right(from.row));
        let to = if right != left_down {
            let next = from.row + 1;
            if next < self.rows.len() {
                Some(self.enter(next, right))
            } else {
                let below = self.below(self.rows.len() - 1, self.text.len());
                (below && next == self.rows.len()).then(|| self.last_line())
            }
        } else {
            let before = from.row.checked_sub(1);
            before.map(|row| self.enter(row, right))
        };
        (to.unwrap_or(from), Some(left_down))
    }

    /// The same by a word: to its other side.
    pub fn beside_word(
        &self,
        from: Spot,
        right: bool,
        left_down: Option<bool>,
        anchor: Option<usize>,
    ) -> (Spot, Option<bool>) {
        let (to, left_down) = self.next_word(from, right, left_down);
        if to == from {
            return (from, left_down);
        }
        (self.outer(to, anchor), left_down)
    }

    fn next_word(
        &self,
        from: Spot,
        right: bool,
        mut left_down: Option<bool>,
    ) -> (Spot, Option<bool>) {
        let words: Vec<_> = self
            .text
            .unicode_word_indices()
            .map(|(start, word)| start..start + word.len())
            .collect();
        let paragraph = |spot: Spot| self.rows.get(spot.row).map(|row| row.paragraph);
        let mut now = from;
        let mut inside = None;
        loop {
            if let Some((next, letter)) = self.over(now, right) {
                let word = words.iter().position(|word| word.contains(&letter));
                if inside.is_some() && word != inside {
                    return (now, left_down);
                }
                inside = word;
                now = next;
                continue;
            }
            let (next, down) = self.next(now, right, left_down);
            // A word goes on in the next row of its paragraph. Another
            // paragraph is a step of its own.
            if next == now || paragraph(next) != paragraph(now) {
                return if now == from {
                    (next, down)
                } else {
                    (now, left_down)
                };
            }
            // The space between the two rows ends a word.
            if inside.is_some() && now.at != next.at {
                return (now, left_down);
            }
            (now, left_down) = (next, down);
        }
    }

    /// The one of two spots that is on the side an arrow points to.
    pub fn toward(&self, a: Spot, b: Spot, right: bool) -> Spot {
        let further = if a.row == b.row {
            (b.left > a.left) == right
        } else {
            (b.row > a.row) == (right != self.starts_right(a.row))
        };
        if further { b } else { a }
    }

    /// How far a spot is from the left, for [`Self::step`].
    pub fn across(&self, spot: Spot) -> f32 {
        let row = spot.row.min(self.rows.len() - 1);
        self.after(row, spot.left) + self.rows[row].line.x
    }

    /// The boxes of a part.
    pub fn areas(&self, part: &Range<usize>) -> Vec<Box2> {
        let mut out = vec![];
        for row in &self.rows {
            let from = part.start.max(row.paragraph) - row.paragraph;
            let to = part.end.max(row.paragraph) - row.paragraph;
            if from < to {
                out.extend(row.line.areas(from..to));
            }
            // A line without letters shows that it is chosen too.
            let start = row.range.start;
            let blank = self.text[start..self.end(row)].is_empty();
            if blank && part.start <= start && start < part.end {
                let line = &row.line;
                let width = line.height * 0.3;
                let left = if line.line.rtl { -width } else { 0. };
                out.push(line.placed(left, line.top, width, line.height));
            }
        }
        out
    }

    /// The last place of a row that is still shown in it.
    fn end(&self, row: &Row) -> usize {
        let end = row.range.end.min(self.text.len());
        let shown = &self.text[row.range.start..end];
        let next = self
            .rows
            .iter()
            .any(|other| other.paragraph == row.paragraph && other.range.start == row.range.end);
        let shown = match shown.strip_suffix('\n') {
            Some(shown) => shown,
            // The space where a line is broken belongs to both.
            None if next => shown.trim_end_matches(' '),
            None => shown,
        };
        row.range.start + shown.len()
    }

    fn in_row(&self, index: usize, x: f32) -> Spot {
        let row = &self.rows[index];
        let caret = row.line.line.hit(x);
        let at = (row.paragraph + caret.byte).clamp(row.range.start, self.end(row));
        let place = row.line.line.carets.iter().position(|c| *c == caret);
        let left = place.map_or_else(|| self.left(index, at), |i| i.div_ceil(2));
        let spot = Spot {
            at,
            row: index,
            left,
        };
        self.outer(spot, None)
    }

    /// The place that is the closest to a point of the slide.
    pub fn place(&self, x: f32, y: f32) -> usize {
        self.spot_near(x, y).at
    }

    /// The same, with the side where the caret is drawn.
    pub fn spot_near(&self, x: f32, y: f32) -> Spot {
        let far = |value: f32, from: f32, to: f32| (from - value).max(value - to).max(0.);
        let rows = self.rows.iter().enumerate().filter_map(|(i, row)| {
            let line = &row.line;
            let (x, y) = line.inside(x, y)?;
            let down = far(y, line.top, line.top + line.height);
            let across = far(x, 0., line.line.width);
            Some((i, x, (down, across)))
        });
        let closest = rows.min_by(|a, b| {
            let (a, b) = (a.2, b.2);
            a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
        });
        closest.map_or_else(|| self.spot(0), |(row, x, _)| self.in_row(row, x))
    }

    /// The start or the end of the row with a place.
    pub fn edge(&self, at: usize, end: bool) -> usize {
        let row = &self.rows[self.row(at)];
        if end { self.end(row) } else { row.range.start }
    }

    /// The place in the row above or below, and how far from the left the way
    /// there is, for the next step. Beyond the last row it is the end.
    pub fn step(&self, at: usize, down: bool, x: Option<f32>) -> (usize, f32) {
        let row = self.row(at);
        let x = x.unwrap_or_else(|| self.x(row, at) + self.rows[row].line.x);
        let to = if down {
            Some(row + 1).filter(|row| *row < self.rows.len())
        } else {
            row.checked_sub(1)
        };
        let place = match to {
            Some(to) => self.in_row(to, x - self.rows[to].line.x).at,
            None if down => self.text.len(),
            None => 0,
        };
        (place, x)
    }

    /// Whether the row with a place starts at the right.
    pub fn rtl(&self, at: usize) -> bool {
        self.rows[self.row(at)].line.line.rtl
    }

    /// What a press at a place chooses.
    pub fn around(&self, at: usize, unit: Unit) -> Range<usize> {
        match unit {
            Unit::Letter => at..at,
            Unit::Word => self.word(at),
            Unit::Line => {
                let start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
                let end = self.text[at..].find('\n').map(|i| at + i);
                start..end.unwrap_or(self.text.len())
            }
        }
    }

    /// The word around a place, or the letter before it.
    fn word(&self, at: usize) -> Range<usize> {
        let words = self.text.split_word_bound_indices();
        let mut words = words
            .map(|(start, word)| (start..start + word.len(), word))
            .filter(|(place, _)| place.start <= at && at <= place.end)
            .collect::<Vec<_>>();
        words.sort_by_key(|(_, word)| !word.chars().any(char::is_alphanumeric));
        words
            .into_iter()
            .find(|(_, word)| *word != "\n")
            .map_or(at..at, |(place, _)| place)
    }
}
