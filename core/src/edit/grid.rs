// SPDX-License-Identifier: MPL-2.0
//! Cells from a spreadsheet: what the clipboard has of them, and a table that
//! takes them in.
use super::*;

type At = (usize, usize);

/// The most rows and columns of a table.
const LIMIT: At = (256, 64);
/// Longer text is not looked at.
const MOST_TEXT: usize = 4 * MAX_SLIDE_BODY_TEXT_BYTES;

/// Why cells cannot be pasted. The window turns it into a sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridError {
    /// A merged cell is where some of the text would go.
    Merged,
    TooLarge,
}

impl std::fmt::Display for GridError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Merged => "a merged cell is in the way",
            Self::TooLarge => "table size limit exceeded",
        })
    }
}
impl std::error::Error for GridError {}

/// The text of some cells. Each row has as many as the others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    pub rows: Vec<Vec<String>>,
    /// The app said that these are cells. Text with tabs in it can be
    /// something else.
    pub sure: bool,
}

impl Grid {
    /// The cells of a copy from Excel, LibreOffice, Google Sheets or a table
    /// of a page. All of them write each row as a line with tabs in it, and a
    /// table as HTML. None when it is another text.
    pub fn from_clipboard(html: Option<&str>, text: &str) -> Option<Self> {
        if text.len() > MOST_TEXT {
            return None;
        }
        let rows = cells(text);
        let across = rows.first()?.len();
        if rows.iter().any(|row| row.len() != across)
            || rows.iter().flatten().all(|cell| cell.trim().is_empty())
        {
            return None;
        }
        let html = html.map(str::to_ascii_lowercase).unwrap_or_default();
        let sure = if across > 1 {
            count(&html, "table") > 0
        } else {
            // Text around a table has lines too. In one column, every line is
            // a row of the table.
            count(&html, "table") == 1
                && count(&html, "tr") == rows.len()
                && count(&html, "td") + count(&html, "th") == rows.len()
        };
        (sure || across > 1).then_some(Self { rows, sure })
    }

    /// The one cell, if there are no others.
    pub fn single(&self) -> Option<&str> {
        match &self.rows[..] {
            [row] if row.len() == 1 => Some(&row[0]),
            _ => None,
        }
    }

    fn size(&self) -> At {
        (self.rows.len(), self.rows.first().map_or(0, Vec::len))
    }
}

/// How often a tag starts in HTML in small letters.
fn count(html: &str, tag: &str) -> usize {
    html.split('<')
        .skip(1)
        .filter_map(|rest| rest.strip_prefix(tag))
        .filter(|rest| rest.starts_with(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/'))
        .count()
}

/// Lines with tabs as cells. A cell with a line break or a tab of its own is
/// in quotes, and the quotes in it are double.
fn cells(text: &str) -> Vec<Vec<String>> {
    let mut rows = vec![];
    let mut row = vec![];
    let mut rest = text;
    while !rest.is_empty() || !row.is_empty() {
        let (cell, after) = quoted(rest).unwrap_or_else(|| {
            let end = rest.find(['\t', '\r', '\n']).unwrap_or(rest.len());
            (rest[..end].to_owned(), &rest[end..])
        });
        row.push(cell);
        if let Some(after) = after.strip_prefix('\t') {
            rest = after;
            if rest.is_empty() {
                // The last cell of all is empty.
                row.push(String::new());
                rows.push(std::mem::take(&mut row));
            }
            continue;
        }
        rows.push(std::mem::take(&mut row));
        rest = after
            .strip_prefix("\r\n")
            .or_else(|| after.strip_prefix(['\r', '\n']))
            .unwrap_or(after);
    }
    rows
}

/// A cell in quotes, and what comes after it. A word in quotes that has no
/// need of them is written as it is in the cell.
fn quoted(text: &str) -> Option<(String, &str)> {
    let inside = text.strip_prefix('"')?;
    let mut cell = String::new();
    let mut rest = inside;
    loop {
        let end = rest.find('"')?;
        cell.push_str(&rest[..end]);
        rest = &rest[end + 1..];
        let Some(more) = rest.strip_prefix('"') else {
            break;
        };
        cell.push('"');
        rest = more;
    }
    let ends = rest.is_empty() || rest.starts_with(['\t', '\r', '\n']);
    let needed = cell.contains(['\t', '\r', '\n', '"']);
    (ends && needed).then(|| (cell.replace("\r\n", "\n").replace('\r', "\n"), rest))
}

impl DeckSession {
    /// Write cells into a table, from one of its cells on, as one step. The
    /// table gets the rows and columns that are missing. Gives the first and
    /// the last cell that were written.
    pub fn fill_cells(
        &mut self,
        slide_index: usize,
        id: u64,
        at: (usize, usize),
        grid: &Grid,
    ) -> Result<((usize, usize), (usize, usize))> {
        let size = |deck: &Self| -> Result<At> {
            let slide = deck
                .slide(slide_index)
                .context("slide index out of range")?;
            match &slide.element(id).context("element not found")?.kind {
                ElementKind::Table {
                    rows, col_widths, ..
                } => Ok((rows.len(), col_widths.len())),
                _ => bail!("element is not a table"),
            }
        };
        let (rows, cols) = size(self)?;
        ensure!(at.0 < rows && at.1 < cols, "table cell out of range");
        let (high, wide) = grid.size();
        ensure!(high > 0 && wide > 0, "nothing to paste");
        let end = (at.0 + high, at.1 + wide);
        if end.0 > LIMIT.0 || end.1 > LIMIT.1 {
            bail!(GridError::TooLarge);
        }
        self.together(|deck| {
            if end.0 > rows {
                let edit = TableEdit::AddRows {
                    at: rows,
                    count: end.0 - rows,
                    like: rows - 1,
                };
                deck.edit_table(slide_index, id, edit)?;
            }
            if end.1 > cols {
                let edit = TableEdit::AddColumns {
                    at: cols,
                    count: end.1 - cols,
                    like: cols - 1,
                };
                deck.edit_table(slide_index, id, edit)?;
            }
            let slide = deck
                .slide(slide_index)
                .context("slide index out of range")?;
            let el = slide.element(id).context("element not found")?;
            let ElementKind::Table { rows, rtl, .. } = &el.kind else {
                bail!("element is not a table")
            };
            let mut changes = vec![];
            for (r, row) in grid.rows.iter().enumerate() {
                for (c, text) in row.iter().enumerate() {
                    let place = (at.0 + r, at.1 + c);
                    let cell = &rows[place.0].cells[place.1];
                    if cell.merged != Merged::No {
                        // Nothing is lost when there is no text for it.
                        ensure!(text.trim().is_empty(), GridError::Merged);
                        continue;
                    }
                    // Another text in the look the cell has at its start.
                    let look = table::blank(cell, *rtl).paragraphs;
                    let lines = TextParagraph::reconcile(&look, text, 14., *rtl)?;
                    changes.push((place, lines));
                }
            }
            deck.set_table_cells(slide_index, id, changes)
        })?;
        Ok((at, (end.0 - 1, end.1 - 1)))
    }

    /// A new table with these cells in the middle of a slide, as one step.
    pub fn add_grid(&mut self, slide_index: usize, grid: &Grid, rtl: bool) -> Result<u64> {
        let (high, wide) = grid.size();
        ensure!(high > 0 && wide > 0, "nothing to paste");
        if high > LIMIT.0 || wide > LIMIT.1 {
            bail!(GridError::TooLarge);
        }
        let (w, h) = (self.width(), self.height());
        // Many rows are written small, so that they stay on the slide as long
        // as they can be read.
        let room = h * 0.9 / high as f32;
        let size = ((room - 9.6) / 1.6).floor().clamp(7., 14.);
        let height = (size * 1.6 + 9.6).max(room.min(36.));
        let width = (wide as f32 * 110.).clamp(w * 0.6, w * 0.9);
        let empty = TableCell {
            paragraphs: vec![TextParagraph::plain("", size, rtl)],
            ..TableCell::text("", rtl)
        };
        let row = TableRow {
            origin: Source::default(),
            height,
            cells: vec![empty; wide],
        };
        let mut rows = vec![row; high];
        if high > 1 {
            // As in every new table.
            for cell in &mut rows[0].cells {
                cell.fill = Some([231, 240, 253, 255]);
            }
        }
        let all = height * high as f32;
        let area = Box2::new((w - width) / 2., ((h - all) / 2.).max(h * 0.05), width, all);
        let kind = ElementKind::Table {
            rtl,
            col_widths: vec![width / wide as f32; wide],
            rows,
        };
        self.together(|deck| {
            let id = deck.add_element(slide_index, area, kind)?;
            deck.fill_cells(slide_index, id, (0, 0), grid)?;
            Ok(id)
        })
    }
}
