// SPDX-License-Identifier: MPL-2.0
//! The cells of a table: which ones are chosen, and their text.
use super::*;
use crate::{TableLine, clipboard::Clipboard};
use shara2e7_core::edit::{CellEdit, CellText, Grid, GridError, NARROWEST_COLUMN, TableEdit};

/// Two corners of the chosen cells, each a row and a column.
pub(super) type Range = [(usize, usize); 2];

/// The cell of a table at a point of its box, before it was turned.
pub(super) fn at(el: &SlideElement, x: f32, y: f32) -> (usize, usize) {
    let ElementKind::Table {
        rows,
        col_widths,
        rtl,
        ..
    } = &el.kind
    else {
        return (0, 0);
    };
    let b = el.bounds;
    let mut dx = if *rtl { b.x + b.w - x } else { x - b.x };
    let mut dy = y - b.y;
    // What is beyond the last line, by a rounding error, is in the last cell.
    let mut cell = (rows.len().max(1) - 1, col_widths.len().max(1) - 1);
    for (i, w) in col_widths.iter().enumerate() {
        dx -= w;
        if dx <= 0. {
            cell.1 = i;
            break;
        }
    }
    for (i, row) in rows.iter().enumerate() {
        dy -= row.height;
        if dy <= 0. {
            cell.0 = i;
            break;
        }
    }
    el.kind.cell(cell.0, cell.1)
}

/// The cells on the clipboard, when a spreadsheet or a table of another app is
/// there.
pub(super) fn copied(clipboard: &mut dyn Clipboard) -> Result<Option<Grid>, GridError> {
    let html = clipboard.html().ok().flatten();
    // Objects of this app come with all they have.
    if html.as_deref().is_some_and(DeckSession::is_copied) {
        return Ok(None);
    }
    let Some(text) = clipboard.text().ok().flatten() else {
        return Ok(None);
    };
    Grid::from_clipboard(html.as_deref(), &text)
}

/// Why cells do not go in, in Arabic and in English.
pub(super) fn refusal(error: GridError) -> (&'static str, &'static str) {
    match error {
        GridError::Merged => (
            "توجد خلية مدمجة في مكان اللصق. اختر خلية أخرى.",
            "There is a merged cell in the way. Choose another cell.",
        ),
        GridError::TooLarge => (
            "هذا أكثر مما تتسع له شريحة. جرّب عددًا أقل من الصفوف أو الأعمدة.",
            "That is more than one slide can hold. Try fewer rows or columns.",
        ),
    }
}

/// Paste cells, and say why when they do not go in.
pub(super) fn paste(ui: &EditorWindow, state: &SharedState, grid: &Grid) -> bool {
    let rtl = ui.get_ui_rtl();
    let mut known = true;
    let done = update(ui, state, true, |s| {
        s.paste_cells(grid, rtl).inspect_err(|error| {
            known = error.downcast_ref::<GridError>().is_some();
        })
    });
    if !done && !known {
        objects::say(
            ui,
            "تعذّر اللصق. قد لا تتسع الشريحة أو العرض للمزيد.",
            "Could not paste. The slide or the presentation may be full.",
        );
    }
    done
}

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
            rows,
            col_widths,
            style,
            ..
        } = &el.kind
        else {
            return;
        };
        let name = |(r, c): (usize, usize)| format!("{} × {}", r + 1, c + 1);
        let picked = self.picked(el);
        s.table = true;
        let palette = self.deck.theme_colors(self.index);
        s.accent_one = color(palette[4]);
        s.accent_two = color(palette[5]);
        s.accent_three = color(palette[6]);
        s.table_accent = style.gallery_index().map_or(0, |i| i as i32 + 1);
        s.header_row = style.flags[0];
        s.total_row = style.flags[1];
        s.first_column = style.flags[2];
        s.last_column = style.flags[3];
        s.band_rows = style.flags[4];
        s.band_columns = style.flags[5];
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
            ..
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
            ..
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
            Command::MergeCells => TableEdit::Merge(top, end),
            Command::SplitCell => TableEdit::Split(top),
            Command::AccentOne => TableEdit::Style(0),
            Command::AccentTwo => TableEdit::Style(1),
            Command::AccentThree => TableEdit::Style(2),
            Command::HeaderRow => TableEdit::Toggle("firstRow"),
            Command::TotalRow => TableEdit::Toggle("lastRow"),
            Command::FirstColumn => TableEdit::Toggle("firstCol"),
            Command::LastColumn => TableEdit::Toggle("lastCol"),
            Command::BandRows => TableEdit::Toggle("bandRow"),
            Command::BandColumns => TableEdit::Toggle("bandCol"),
            Command::CellBorders => TableEdit::Format(top, end, CellEdit::Borders(true)),
            Command::ClearBorders => TableEdit::Format(top, end, CellEdit::Borders(false)),
            Command::ShadeBlue => {
                TableEdit::Format(top, end, CellEdit::Shade(Some([193, 221, 252, 255])))
            }
            Command::ShadeGold => {
                TableEdit::Format(top, end, CellEdit::Shade(Some([255, 231, 159, 255])))
            }
            Command::ClearShade => TableEdit::Format(top, end, CellEdit::Shade(None)),
            Command::CellTop => TableEdit::Format(top, end, CellEdit::Anchor("t")),
            Command::CellMiddle => TableEdit::Format(top, end, CellEdit::Anchor("ctr")),
            Command::CellBottom => TableEdit::Format(top, end, CellEdit::Anchor("b")),
            Command::TightMargins => TableEdit::Format(top, end, CellEdit::Margins([2.; 4])),
            Command::NormalMargins => {
                TableEdit::Format(top, end, CellEdit::Margins([9.6, 9.6, 4.8, 4.8]))
            }
            Command::WideMargins => TableEdit::Format(top, end, CellEdit::Margins([16.; 4])),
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
        tracing::debug!(
            rows = end.0 - top.0 + 1,
            columns = end.1 - top.1 + 1,
            "table edit applied"
        );
        self.choose_part(None);
        // The new ones are chosen, so that they can be filled in.
        let corners = match edit {
            TableEdit::Merge(..) => [top; 2],
            TableEdit::Split(_) => [top, end],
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
        if field == Geometry::RowHeight {
            return self.say_height(top.0..end.0 + 1, value);
        }
        if value < NARROWEST_COLUMN {
            self.hint = Some((
                "أقل عرض للعمود هو 16.",
                "A column can't be narrower than 16.",
            ));
        }
        Ok(())
    }

    /// Whether one table is chosen, and nothing else.
    pub(super) fn in_table(&self) -> bool {
        matches!(self.element(), Ok(el) if matches!(el.kind, ElementKind::Table { .. }))
    }

    /// The line of the chosen table that the pointer can take: the one before
    /// a column (1) or the one below a row (2). The first lines are only the
    /// edge of the table.
    pub(super) fn table_line(&self, x: f32, y: f32, within: f32) -> TableLine {
        let none = TableLine::default();
        let Ok(el) = self.element() else { return none };
        let ElementKind::Table {
            rows,
            col_widths,
            rtl,
            ..
        } = &el.kind
        else {
            return none;
        };
        let (left, top) = (el.bounds.x, el.bounds.y);
        let w: f32 = col_widths.iter().sum();
        let h: f32 = rows.iter().map(|row| row.height).sum();
        let (x, y) = (x - left, y - top);
        let near = |at: f32, size: f32| at >= -within && at <= size + within;
        if self.reading() || el.rotation_deg != 0. || !near(x, w) || !near(y, h) {
            return none;
        }
        // Beside the table, it is the cell at its edge.
        let edge = |at: f32, size: f32| at.clamp(0., size.max(0.));
        let cell = at(el, left + edge(x, el.bounds.w), top + edge(y, h));
        let Some(b) = el.kind.cell_box(cell) else {
            return none;
        };
        // What is merged into the cell has no lines.
        let (first, last) = el.kind.reach(cell, cell);
        let (before, after) = if *rtl {
            (b.x + b.w, b.x)
        } else {
            (b.x, b.x + b.w)
        };
        let lines = [
            (1, first.1, before, (x - before).abs()),
            (1, last.1 + 1, after, (x - after).abs()),
            (2, first.0, b.y, (y - b.y).abs()),
            (2, last.0 + 1, b.y + b.h, (y - b.y - b.h).abs()),
        ];
        let found = lines
            .into_iter()
            .filter(|(which, line, _, far)| {
                // The middle of a small cell stays free to move the table.
                let size = if *which == 1 { b.w } else { b.h };
                *line > 0 && *far <= within.min(size / 4.)
            })
            .min_by(|a, b| a.3.total_cmp(&b.3));
        let Some((which, line, place, _)) = found else {
            return none;
        };
        const FAR: f32 = 100_000.;
        let (less, more) = if which == 1 {
            let give = |width: f32| (width - NARROWEST_COLUMN).max(0.);
            let less = give(col_widths[line - 1]);
            let more = col_widths.get(line).map_or(FAR, |w| give(*w));
            if *rtl { (more, less) } else { (less, more) }
        } else {
            ((rows[line - 1].height - 1.).max(0.), FAR)
        };
        let from = if which == 1 { left } else { top };
        TableLine {
            which,
            line: line as i32,
            at: from + place,
            least: from + place - less,
            most: from + place + more,
        }
    }

    /// Drag a line of the table to the right or down, or the other way with a
    /// number below 0.
    pub(super) fn move_line(&mut self, which: i32, line: i32, by: f32) -> Result<()> {
        let el = self.element()?;
        let id = el.id;
        let ElementKind::Table {
            rows,
            col_widths,
            rtl,
            ..
        } = &el.kind
        else {
            bail!("expected table")
        };
        let line = usize::try_from(line)?;
        let above = line.checked_sub(1).context("no such line")?;
        ensure!(by.is_finite(), "expected a number");
        ensure!(which != 1 || line <= col_widths.len(), "no such line");
        if which != 1 {
            let row = rows.get(above).context("no such line")?;
            let height = (row.height + by).max(1.);
            let edit = TableEdit::RowHeight(above..line, Some(height));
            self.deck.edit_table(self.index, id, edit)?;
            return self.say_height(above..line, height);
        }
        let by = if *rtl { -by } else { by };
        let edit = if line == col_widths.len() {
            // The last line has no other side: the table gets wider.
            let width = (col_widths[above] + by).max(NARROWEST_COLUMN);
            TableEdit::ColumnWidth(above..line, Some(width))
        } else {
            TableEdit::ColumnLine { line, by }
        };
        self.deck.edit_table(self.index, id, edit)
    }

    /// Say why a row is higher than it was made.
    fn say_height(&mut self, asked: std::ops::Range<usize>, height: f32) -> Result<()> {
        let ElementKind::Table { rows, .. } = &self.element()?.kind else {
            return Ok(());
        };
        if rows[asked].iter().any(|row| row.height > height + 0.05) {
            self.hint = Some((
                "لا يمكن أن يقل ارتفاع الصف عما يحتاجه نصه.",
                "A row can't be lower than its text needs.",
            ));
        }
        Ok(())
    }

    /// Tab in a cell: go on to the next one, or back. After the last one comes
    /// a new row. False before the first one, where the key leaves the table.
    pub(super) fn tab_cell(&mut self, more: bool) -> Result<bool> {
        let el = self.element()?;
        let id = el.id;
        let ElementKind::Table {
            rows, col_widths, ..
        } = &el.kind
        else {
            return Ok(false);
        };
        let (height, width) = (rows.len(), col_widths.len());
        let here = self.cell.0 * width + self.cell.1;
        // A merged cell is one step.
        let whole = |i: &usize| el.kind.cell(i / width, i % width) == (i / width, i % width);
        let next = if more {
            (here + 1..height * width).find(whole)
        } else {
            (0..here).rev().find(whole)
        };
        let next = match next {
            Some(i) => (i / width, i % width),
            None if !more => return Ok(false),
            None => {
                let edit = TableEdit::AddRows {
                    at: height,
                    count: 1,
                    like: height - 1,
                };
                self.deck.edit_table(self.index, id, edit)?;
                (height, 0)
            }
        };
        (self.cell, self.cells) = (next, None);
        // Its text is chosen: what is typed now takes its place.
        let text = self.first_text().map_or(0, |lines| part::body(lines).len());
        self.choose_part(Some(0..text));
        self.shown.moved = true;
        Ok(true)
    }

    /// Paste cells into the chosen table, from the first chosen cell on, or as
    /// a new table.
    fn paste_cells(&mut self, grid: &Grid, rtl: bool) -> Result<()> {
        if !self.in_table() {
            if let Some(text) = grid.single() {
                return self.write_down(text, rtl);
            }
            let words = grid.rows.concat().concat();
            let rtl = objects::goes_left(&words, rtl);
            let id = self.deck.add_grid(self.index, grid, rtl)?;
            self.choose(vec![id]);
            return Ok(());
        }
        let el = self.element()?;
        let id = el.id;
        let from = self.picked(el).first().copied().unwrap_or(self.cell);
        let (from, to) = self.deck.fill_cells(self.index, id, from, grid)?;
        self.cell = from;
        self.cells = (from != to).then_some([from, to]);
        self.choose_part(None);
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
