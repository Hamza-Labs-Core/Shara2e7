// SPDX-License-Identifier: MPL-2.0
//! A text as it is drawn on a slide, for the people who write in it: where the
//! caret stands, where the chosen letters are, and which place is below the
//! pointer. Places are bytes of its lines with a line break between them.
use crate::{Box2, Slide, typography::TextLine};
use maktab_kit::caret::{self, Rows};
use nosos_text::Affinity;
use std::{borrow::Cow, ops::Range};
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

    /// Where the left or the right arrow brings the caret, by a letter or by a
    /// word, and whether the left arrow goes down from there, for the next
    /// step. `anchor` is where the letters are chosen from, if they are.
    pub fn beside(
        &self,
        from: Spot,
        right: bool,
        word: bool,
        left_down: Option<bool>,
        anchor: Option<usize>,
    ) -> (Spot, Option<bool>) {
        let drawn = Drawn { text: self, anchor };
        let step = if word { caret::step_word } else { caret::step };
        let (to, left_down) = step(&drawn, drawn.lend(from), right, left_down);
        (drawn.take(to), left_down)
    }

    /// The one of two spots that is on the side an arrow points to.
    pub fn toward(&self, a: Spot, b: Spot, right: bool) -> Spot {
        let drawn = Drawn {
            text: self,
            anchor: None,
        };
        drawn.take(caret::toward(&drawn, drawn.lend(a), drawn.lend(b), right))
    }

    /// How far a spot is from the left of its column, for [`Self::step`].
    pub fn across(&self, spot: Spot) -> f32 {
        let row = spot.row.min(self.rows.len() - 1);
        self.after(row, spot.left) + self.inset(row)
    }

    /// How far a row is from the left of its column.
    fn inset(&self, row: usize) -> f32 {
        let line = &self.rows[row].line;
        line.x - line.column.0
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
        let drawn = Drawn {
            text: self,
            anchor: None,
        };
        drawn.take(caret::outer(&drawn, drawn.lend(spot)))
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
            // The column decides first, then the line in it.
            let (left, wide) = line.column;
            let beside = far(x + line.x, left, left + wide);
            let down = far(y, line.top, line.top + line.height);
            let across = far(x, 0., line.line.width);
            Some((i, x, [beside, down, across]))
        });
        let closest = rows.min_by(|a, b| {
            let far = a.2.iter().zip(&b.2).map(|(a, b)| a.total_cmp(b));
            far.fold(std::cmp::Ordering::Equal, |all, next| all.then(next))
        });
        closest.map_or_else(|| self.spot(0), |(row, x, _)| self.in_row(row, x))
    }

    /// The start or the end of the row with a place.
    pub fn edge(&self, at: usize, end: bool) -> usize {
        let row = &self.rows[self.row(at)];
        if end { self.end(row) } else { row.range.start }
    }

    /// The place in the row above or below, and how far from the left of the
    /// column the way there is, for the next step. Beyond the last row it is the end.
    pub fn step(&self, at: usize, down: bool, x: Option<f32>) -> (usize, f32) {
        let row = self.row(at);
        let x = x.unwrap_or_else(|| self.x(row, at) + self.inset(row));
        let to = if down {
            Some(row + 1).filter(|row| *row < self.rows.len())
        } else {
            row.checked_sub(1)
        };
        let place = match to {
            Some(to) => self.in_row(to, x - self.inset(to)).at,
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

/// The rows for the rules of the arrow keys, which are the kit's. After the
/// last one comes the line without letters, if there is one. The kit counts
/// places from the start of the paragraph.
struct Drawn<'a> {
    text: &'a Written,
    /// Where the letters are chosen from, while Shift is held.
    anchor: Option<usize>,
}

impl Drawn<'_> {
    fn start(&self, row: usize) -> usize {
        let row = self.text.rows.get(row);
        row.map_or(self.text.text.len(), |row| row.paragraph)
    }

    fn lend(&self, spot: Spot) -> caret::Spot<usize> {
        caret::Spot {
            row: spot.row,
            at: spot.at.saturating_sub(self.start(spot.row)),
            left: spot.left,
        }
    }

    fn take(&self, spot: caret::Spot<usize>) -> Spot {
        Spot {
            at: self.start(spot.row) + spot.at,
            row: spot.row,
            left: spot.left,
        }
    }
}

impl Rows for Drawn<'_> {
    type Row = usize;

    fn below(&self, row: usize) -> Option<usize> {
        let (next, count) = (row + 1, self.text.rows.len());
        let blank = || self.text.below(row, self.text.text.len());
        (next < count || (next == count && blank())).then_some(next)
    }

    fn above(&self, row: usize) -> Option<usize> {
        row.checked_sub(1)
    }

    fn same_paragraph(&self, a: usize, b: usize) -> bool {
        let count = self.text.rows.len();
        (a < count) == (b < count) && self.start(a) == self.start(b)
    }

    fn starts_right(&self, row: usize) -> bool {
        let last = self.text.rows.len() - 1;
        self.text.rows[row.min(last)].line.line.rtl
    }

    fn range(&self, row: usize) -> Range<usize> {
        self.text.rows.get(row).map_or(0..0, |row| {
            row.range.start - row.paragraph..self.text.end(row) - row.paragraph
        })
    }

    fn letters(&self, row: usize) -> usize {
        let row = self.text.rows.get(row);
        row.map_or(0, |row| row.line.line.carets.len() / 2)
    }

    fn letter(&self, row: usize, letter: usize) -> Option<(usize, usize)> {
        let row = self.text.rows.get(row)?;
        let sides = row.line.line.carets.get(2 * letter..2 * letter + 2)?;
        let (a, b) = (sides[0].byte, sides[1].byte);
        // The space where a line is broken is not shown.
        (row.paragraph + a.min(b) < self.text.end(row)).then_some((a, b))
    }

    fn paragraph(&self, row: usize) -> Cow<'_, str> {
        let rest = &self.text.text[self.start(row)..];
        rest.split('\n').next().unwrap_or_default().into()
    }

    fn anchor(&self, row: usize) -> Option<usize> {
        let (from, start) = (self.anchor?, self.start(row));
        let after = from > start + self.paragraph(row).len();
        Some(if after {
            usize::MAX
        } else {
            from.saturating_sub(start)
        })
    }
}
