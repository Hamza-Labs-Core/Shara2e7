// SPDX-License-Identifier: MPL-2.0
//! The cells of a table: which ones are chosen, and their text.
use super::*;
use shara2e7_core::edit::{CellText, NARROWEST_COLUMN, TableEdit};

/// Two corners of the chosen cells, each a row and a column.
pub(super) type Range = [(usize, usize); 2];

impl State {
    /// The chosen cells of a table: all of them when it is one of several
    /// objects.
    pub(super) fn picked(&self, el: &SlideElement) -> Vec<(usize, usize)> {
        let ElementKind::Table {
            rows, col_widths, ..
        } = &el.kind
        else {
            return vec![];
        };
        let [from, to] = if self.selected.is_none() {
            let last = (rows.len().max(1) - 1, col_widths.len().max(1) - 1);
            [(0, 0), last]
        } else {
            self.cells.unwrap_or([self.cell; 2])
        };
        el.kind.cells_between(from, to)
    }

    /// What the inspector and the slide show of the chosen cells.
    pub(super) fn describe_cells(&self, el: &SlideElement, s: &mut Selection) {
        let ElementKind::Table {
            rows, col_widths, ..
        } = &el.kind
        else {
            return;
        };
        let name = |(r, c): (usize, usize)| format!("{} × {}", r + 1, c + 1);
        let picked = self.picked(el);
        s.table = true;
        s.row_height = rows.get(self.cell.0).map_or(0., |row| row.height);
        s.column_width = col_widths.get(self.cell.1).copied().unwrap_or(0.);
        s.cells = picked.len() as i32;
        s.cell = match (picked.first(), picked.last()) {
            (Some(first), Some(last)) if first != last => {
                format!("{} – {}", name(*first), name(*last))
            }
            _ => name(self.cell),
        }
        .into();
        s.cells_are = match self.cells {
            None => 0,
            Some([(0, 0), to]) if to == (rows.len() - 1, col_widths.len() - 1) => 3,
            Some([(a, 0), (b, last)]) if a == b && last + 1 == col_widths.len() => 1,
            Some([(0, a), (last, b)]) if a == b && last + 1 == rows.len() => 2,
            Some(_) => -1,
        };
        let boxes = picked.iter().filter_map(|cell| el.kind.cell_box(*cell));
        let sides = boxes.fold(None, |all: Option<[f32; 4]>, b| {
            let own = [b.x, b.y, b.x + b.w, b.y + b.h];
            Some(all.map_or(own, |all| {
                [
                    all[0].min(own[0]),
                    all[1].min(own[1]),
                    all[2].max(own[2]),
                    all[3].max(own[3]),
                ]
            }))
        });
        if let Some([left, top, right, bottom]) = sides {
            (s.cells_left, s.cells_top) = (left, top);
            (s.cells_w, s.cells_h) = (right - left, bottom - top);
        }
    }

    /// The text whose look the controls show.
    pub(super) fn first_text(&self) -> Option<&Vec<TextParagraph>> {
        let mut chosen = self
            .current()
            .elements
            .iter()
            .filter(|el| self.chosen.contains(&el.id));
        chosen.find_map(|el| match &el.kind {
            ElementKind::Shape { paragraphs, .. } => Some(paragraphs),
            ElementKind::Table { rows, .. } => {
                let (row, col) = self.cell;
                Some(&rows.get(row)?.cells.get(col)?.paragraphs)
            }
            _ => None,
        })
    }

    /// The chosen cells of the chosen tables with the change in their text.
    pub(super) fn changed_cells(
        &self,
        change: impl Fn(&mut Vec<TextParagraph>),
    ) -> Vec<(u64, Vec<CellText>)> {
        let slide = self.current();
        let chosen = slide
            .elements
            .iter()
            .filter(|el| self.chosen.contains(&el.id));
        chosen
            .filter_map(|el| {
                let ElementKind::Table { rows, rtl, .. } = &el.kind else {
                    return None;
                };
                let cells = self.picked(el).into_iter().map(|(row, col)| {
                    let mut lines = rows[row].cells[col].paragraphs.clone();
                    if lines.is_empty() {
                        lines.push(TextParagraph::plain("", 14., *rtl));
                    }
                    change(&mut lines);
                    ((row, col), lines)
                });
                Some((el.id, cells.collect()))
            })
            .collect()
    }

    /// Shift and a click on another cell of the chosen table: the cells from
    /// one to the other.
    pub(super) fn reach_cell(&mut self, id: u64, cell: (usize, usize)) -> bool {
        let table = self.selected == Some(id)
            && matches!(self.element(), Ok(el) if matches!(el.kind, ElementKind::Table { .. }));
        if table {
            let (a, b) = (self.cell, cell);
            self.cells =
                (a != b).then_some([(a.0.min(b.0), a.1.min(b.1)), (a.0.max(b.0), a.1.max(b.1))]);
        }
        table
    }

    /// The cell alone, its row, its column or the whole table.
    pub(super) fn choose_cells(&mut self, which: i32) {
        let Ok(el) = self.element() else { return };
        let ElementKind::Table {
            rows, col_widths, ..
        } = &el.kind
        else {
            return;
        };
        let last = (rows.len().max(1) - 1, col_widths.len().max(1) - 1);
        let (row, col) = self.cell;
        self.cells = match which {
            1 => Some([(row, 0), (row, last.1)]),
            2 => Some([(0, col), (last.0, col)]),
            3 => Some([(0, 0), last]),
            _ => None,
        };
    }

    /// The next cell to a side, as it is on the slide.
    pub(super) fn step_cell(&mut self, across: i32, down: i32) {
        let Ok(el) = self.element() else { return };
        let ElementKind::Table {
            rows,
            col_widths,
            rtl,
        } = &el.kind
        else {
            return;
        };
        let across = if *rtl { -across } else { across };
        let (mut row, mut col) = self.cell;
        let next = loop {
            let to = (
                row.checked_add_signed(down as isize),
                col.checked_add_signed(across as isize),
            );
            let (Some(r), Some(c)) = to else { return };
            if r >= rows.len() || c >= col_widths.len() || (r, c) == (row, col) {
                return;
            }
            (row, col) = (r, c);
            // A merged cell is one step, however wide it is.
            let cell = el.kind.cell(row, col);
            if cell != self.cell {
                break cell;
            }
        };
        self.cell = next;
        self.cells = None;
        self.choose_part(None);
    }
}

/// Rows and columns: more of them, fewer, and their sizes.
impl State {
    /// The first and the last place of what is chosen in the table.
    fn reach(&self, el: &SlideElement) -> Range {
        let [from, to] = self.cells.unwrap_or([self.cell; 2]);
        let (top, end) = el.kind.reach(from, to);
        [top, end]
    }

    pub(super) fn table_action(&mut self, cmd: Command) -> Result<()> {
        let el = self.element()?;
        let id = el.id;
        let ElementKind::Table {
            rtl,
            rows,
            col_widths,
        } = &el.kind
        else {
            bail!("expected table")
        };
        let (rtl, height, width) = (*rtl, rows.len(), col_widths.len());
        let [top, end] = self.reach(el);
        let down = top.0..end.0 + 1;
        let across = top.1..end.1 + 1;
        // The columns of an Arabic table go from the right to the left.
        let before = (cmd == Command::ColumnLeft) != rtl;
        // As many new ones as are chosen, in front of or behind them.
        let edit = match cmd {
            Command::RowAbove => TableEdit::AddRows {
                at: top.0,
                count: down.len(),
                like: top.0,
            },
            Command::RowBelow => TableEdit::AddRows {
                at: end.0 + 1,
                count: down.len(),
                like: end.0,
            },
            Command::ColumnLeft | Command::ColumnRight => TableEdit::AddColumns {
                at: if before { top.1 } else { end.1 + 1 },
                count: across.len(),
                like: if before { top.1 } else { end.1 },
            },
            // A table without cells is none.
            Command::DeleteRows if down.len() == height => {
                return self.arrange(Command::RemoveElement, false);
            }
            Command::DeleteColumns if across.len() == width => {
                return self.arrange(Command::RemoveElement, false);
            }
            Command::DeleteRows => TableEdit::DeleteRows(down),
            Command::DeleteColumns => TableEdit::DeleteColumns(across),
            // One cell, even a merged one, or one row alone: all are meant.
            Command::EqualRows if self.cells.is_none() || down.len() == 1 => {
                TableEdit::RowHeight(0..height, None)
            }
            Command::EqualRows => TableEdit::RowHeight(down, None),
            Command::EqualColumns if self.cells.is_none() || across.len() == 1 => {
                TableEdit::ColumnWidth(0..width, None)
            }
            Command::EqualColumns => TableEdit::ColumnWidth(across, None),
            _ => bail!("nothing to do with a table"),
        };
        self.deck.edit_table(self.index, id, edit.clone())?;
        self.choose_part(None);
        // The new ones are chosen, so that they can be filled in.
        let corners = match edit {
            TableEdit::AddRows { at, count, .. } => [(at, top.1), (at + count - 1, end.1)],
            TableEdit::AddColumns { at, count, .. } => [(top.0, at), (end.0, at + count - 1)],
            TableEdit::DeleteRows(_) | TableEdit::DeleteColumns(_) => [top; 2],
            _ => return Ok(()),
        };
        self.cell = corners[0];
        self.cells = (corners[0] != corners[1]).then_some(corners);
        Ok(())
    }

    /// The height of the chosen rows, or the width of the chosen columns.
    pub(super) fn size_cells(&mut self, field: Geometry, value: f32) -> Result<()> {
        ensure!(value > 0., "expected a size");
        let el = self.element()?;
        let (id, [top, end]) = (el.id, self.reach(el));
        let edit = if field == Geometry::RowHeight {
            TableEdit::RowHeight(top.0..end.0 + 1, Some(value))
        } else {
            TableEdit::ColumnWidth(top.1..end.1 + 1, Some(value))
        };
        self.deck.edit_table(self.index, id, edit)?;
        let ElementKind::Table { rows, .. } = &self.element()?.kind else {
            return Ok(());
        };
        let mut chosen = rows.iter().take(end.0 + 1).skip(top.0);
        self.hint = match field {
            Geometry::RowHeight if chosen.any(|row| row.height > value + 0.05) => Some((
                "لا يمكن أن يقل ارتفاع الصف عما يحتاجه نصه.",
                "A row can't be lower than its text needs.",
            )),
            Geometry::ColumnWidth if value < NARROWEST_COLUMN => Some((
                "أقل عرض للعمود هو 16.",
                "A column can't be narrower than 16.",
            )),
            _ => None,
        };
        Ok(())
    }

    /// The chosen cells can be gone, for example after undo.
    pub(super) fn prune_cells(&mut self) {
        let Ok(el) = self.element() else { return };
        let ElementKind::Table {
            rows, col_widths, ..
        } = &el.kind
        else {
            return;
        };
        let last = (rows.len().max(1) - 1, col_widths.len().max(1) - 1);
        let inside = |at: (usize, usize)| (at.0.min(last.0), at.1.min(last.1));
        let (row, col) = inside(self.cell);
        let cell = el.kind.cell(row, col);
        let cells = self.cells.map(|corners| corners.map(inside));
        if cell != self.cell {
            self.choose_part(None);
        }
        (self.cell, self.cells) = (cell, cells.filter(|[from, to]| from != to));
    }
}
