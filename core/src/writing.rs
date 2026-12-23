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

    /// How far a place is from the left of its row.
    fn x(&self, row: usize, at: usize) -> f32 {
        let row = &self.rows[row];
        let at = at.saturating_sub(row.paragraph);
        let carets = &row.line.line.carets;
        let after = at > row.line.line.range.start;
        // Beside the letter before it, where what is typed goes on.
        let caret = carets
            .iter()
            .find(|c| after && c.byte == at && c.affinity == Affinity::Upstream)
            .or_else(|| carets.iter().find(|c| c.byte == at))
            .or_else(|| {
                let next = carets.iter().filter(|c| c.byte > at);
                next.min_by_key(|c| c.byte)
            })
            .or_else(|| carets.iter().max_by_key(|c| c.byte));
        caret.map_or(0., |c| c.x)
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
        let at = at.min(self.text.len());
        let index = self.row(at);
        let line = &self.rows[index].line;
        let (x, top) = if self.below(index, at) {
            let start = self.rows[index].range.start;
            (self.x(index, start), line.top + line.height)
        } else {
            (self.x(index, at), line.top)
        };
        line.placed(x, top, 0., line.height)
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

    fn in_row(&self, row: usize, x: f32) -> usize {
        let row = &self.rows[row];
        let caret = row.line.line.hit(x);
        (row.paragraph + caret.byte).clamp(row.range.start, self.end(row))
    }

    /// The place that is the closest to a point of the slide.
    pub fn place(&self, x: f32, y: f32) -> usize {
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
        closest.map_or(0, |(row, x, _)| self.in_row(row, x))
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
            Some(to) => self.in_row(to, x - self.rows[to].line.x),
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
