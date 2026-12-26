// SPDX-License-Identifier: MPL-2.0
//! Rows and columns of a table: more of them, fewer, and their sizes. What is
//! merged stays merged, and new cells look like the ones beside them.
use super::{cells::height, *};
use crate::paint::Theme;
use std::ops::Range;

type At = (usize, usize);

pub(crate) const FLAGS: [&str; 6] = [
    "firstRow", "lastRow", "firstCol", "lastCol", "bandRow", "bandCol",
];
pub(crate) const SIDES: [&str; 4] = ["marL", "marR", "marT", "marB"];
pub(crate) const EDGES: [&str; 4] = ["lnL", "lnR", "lnT", "lnB"];
pub(crate) const STYLES: [&str; 3] = [
    "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}",
    "{21E4AEA4-8DFA-4A89-87EB-49C32662AFE0}",
    "{F5AB1C69-6EDB-4FF4-983F-18BD219EF322}",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableStyle {
    pub id: String,
    /// Header, total, first and last columns, row and column bands.
    pub flags: [bool; 6],
}

impl TableStyle {
    pub fn gallery_index(&self) -> Option<usize> {
        STYLES
            .iter()
            .position(|id| id.eq_ignore_ascii_case(&self.id))
    }
}

impl Default for TableStyle {
    fn default() -> Self {
        Self {
            id: String::new(),
            flags: [true, false, false, false, true, false],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CellFormat {
    /// Physical left, right, top and bottom in pixels. None inherits.
    pub margins: [Option<f32>; 4],
    pub anchor: Option<&'static str>,
    /// Width in EMUs and colour. Zero width suppresses inherited lines.
    pub borders: [Option<(u32, [u8; 4])>; 4],
    pub no_fill: bool,
}
impl CellFormat {
    pub(super) fn padding(self) -> (f32, f32) {
        let [l, r, t, b] = self.margins;
        (
            l.unwrap_or(9.6) + r.unwrap_or(9.6),
            t.unwrap_or(4.8) + b.unwrap_or(4.8),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CellEdit {
    Borders(bool),
    Shade(Option<[u8; 4]>),
    Margins([f32; 4]),
    Anchor(&'static str),
    Align(TextAlign),
}

/// A change of the rows or columns of a table.
#[derive(Debug, Clone, PartialEq)]
pub enum TableEdit {
    Merge(At, At),
    Split(At),
    Format(At, At, CellEdit),
    Style(usize),
    Toggle(&'static str),
    /// New rows before the row `at`, which look like the row `like`.
    AddRows {
        at: usize,
        count: usize,
        like: usize,
    },
    AddColumns {
        at: usize,
        count: usize,
        like: usize,
    },
    DeleteRows(Range<usize>),
    DeleteColumns(Range<usize>),
    /// The height of each of these rows, or the same for all of them.
    RowHeight(Range<usize>, Option<f32>),
    ColumnWidth(Range<usize>, Option<f32>),
    /// Move the line before the column `line`: the column on one side gets what
    /// the other one gives, and the table stays as wide as it is.
    ColumnLine {
        line: usize,
        by: f32,
    },
}

/// The narrowest column that can be asked for.
pub const NARROWEST_COLUMN: f32 = 16.;

/// Where a row or column of the changed table comes from.
#[derive(Clone, Copy)]
enum Slot {
    Old(usize),
    /// A new one that looks like an old one.
    New(usize),
}

impl Slot {
    fn index(self) -> usize {
        let (Self::Old(i) | Self::New(i)) = self;
        i
    }
}

fn slots(count: usize) -> Vec<Slot> {
    (0..count).map(Slot::Old).collect()
}

fn add(slots: &mut Vec<Slot>, at: usize, count: usize, like: usize, limit: usize) -> Result<()> {
    ensure!(
        at <= slots.len() && like < slots.len(),
        "no such place in the table"
    );
    ensure!(
        count == 0 || count <= limit.saturating_sub(slots.len()),
        GridError::TooLarge
    );
    ensure!(count > 0, "nothing to add");
    slots.splice(at..at, vec![Slot::New(like); count]);
    Ok(())
}

fn delete(slots: &mut Vec<Slot>, gone: Range<usize>) -> Result<()> {
    check(&gone, slots.len())?;
    ensure!(gone.len() < slots.len(), "nothing left of the table");
    slots.drain(gone);
    Ok(())
}

fn check(range: &Range<usize>, count: usize) -> Result<()> {
    ensure!(
        range.start < range.end && range.end <= count,
        "no such place in the table"
    );
    Ok(())
}

/// An empty cell that looks like `cell`.
pub(super) fn blank(cell: &TableCell, rtl: bool) -> TableCell {
    let mut paragraphs = cell.paragraphs.clone();
    paragraphs.truncate(1);
    match paragraphs.first_mut() {
        Some(p) if !p.runs.is_empty() => {
            p.runs.truncate(1);
            p.runs[0].text.clear();
            p.runs[0].origin = p.runs[0].origin.as_text();
        }
        _ => paragraphs = TableCell::text("", rtl).paragraphs,
    }
    TableCell {
        origin: Source::default(),
        like: cell.looks_like(),
        merged: Merged::No,
        format: cell.format,
        fill: cell.fill,
        paragraphs,
    }
}

/// The table with other rows and columns, and which cell of the old one each
/// of its cells comes from.
fn rebuilt(kind: &ElementKind, down: &[Slot], across: &[Slot]) -> (ElementKind, Vec<Vec<At>>) {
    let ElementKind::Table {
        style,
        rtl,
        col_widths,
        rows,
    } = kind
    else {
        return (kind.clone(), vec![]);
    };
    let mut from = vec![];
    let mut new: Vec<TableRow> = vec![];
    for down in down {
        let row = &rows[down.index()];
        let mut sources = vec![];
        let mut cells = vec![];
        for across in across {
            let at = (down.index(), across.index());
            if let (Slot::Old(_), Slot::Old(_)) = (down, across) {
                sources.push(at);
                cells.push(TableCell {
                    merged: Merged::No,
                    ..row.cells[at.1].clone()
                });
            } else {
                let at = kind.cell(at.0, at.1);
                sources.push(at);
                cells.push(blank(&rows[at.0].cells[at.1], *rtl));
            }
        }
        from.push(sources);
        new.push(TableRow {
            origin: match down {
                Slot::Old(_) => row.origin,
                Slot::New(_) => Source::default(),
            },
            height: row.height,
            cells,
        });
    }
    // A merged cell reaches over all that is left of it and what came in
    // between.
    let left = |slots: &[Slot], first: usize, last: usize| {
        let mut own = (0..slots.len())
            .filter(|i| matches!(slots[*i], Slot::Old(old) if (first..=last).contains(&old)));
        let start = own.next()?;
        Some((start, own.next_back().unwrap_or(start)))
    };
    for (top, end) in merged_areas(kind) {
        let (Some(y), Some(x)) = (left(down, top.0, end.0), left(across, top.1, end.1)) else {
            continue;
        };
        if from[y.0][x.0] != top {
            // Its text was in what is gone.
            from[y.0][x.0] = top;
            new[y.0].cells[x.0] = rows[top.0].cells[top.1].clone();
        }
        for (r, row) in new.iter_mut().enumerate().take(y.1 + 1).skip(y.0) {
            for (c, cell) in row.cells.iter_mut().enumerate().take(x.1 + 1).skip(x.0) {
                cell.merged = if c > x.0 {
                    Merged::Before
                } else if r > y.0 {
                    Merged::Above
                } else {
                    Merged::No
                };
            }
        }
    }
    let kind = ElementKind::Table {
        style: style.clone(),
        rtl: *rtl,
        col_widths: across.iter().map(|slot| col_widths[slot.index()]).collect(),
        rows: new,
    };
    (kind, from)
}

/// The first and the last place of each merged cell.
fn merged_areas(kind: &ElementKind) -> Vec<(At, At)> {
    let ElementKind::Table { rows, .. } = kind else {
        return vec![];
    };
    let mut out = vec![];
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.cells.iter().enumerate() {
            let last = kind.last_place((r, c));
            if cell.merged == Merged::No && last != (r, c) {
                out.push(((r, c), last));
            }
        }
    }
    out
}

/// The height a cell needs when it is this wide.
fn needs(cell: &TableCell, width: f32, theme: Option<&Theme>) -> f32 {
    let margins = cell.format.padding();
    let empty = cell
        .paragraphs
        .iter()
        .all(|p| p.plain_text().trim().is_empty());
    let text = if empty {
        // A line without text is as high as one with some.
        let size = cell.paragraphs.first().and_then(|p| p.runs.first());
        size.map_or(18., |run| run.font_size) * 1.6
    } else {
        height(&cell.paragraphs, width - margins.0, theme)
    };
    text + margins.1
}

/// Make rows higher where the text had room before and has none now.
fn grow(kind: &mut ElementKind, old: &ElementKind, from: &[Vec<At>], theme: Option<&Theme>) {
    let ElementKind::Table { rows: before, .. } = old else {
        return;
    };
    for (r, sources) in from.iter().enumerate() {
        for (c, source) in sources.iter().enumerate() {
            let (Some(now), Some(was)) = (kind.cell_box((r, c)), old.cell_box(*source)) else {
                continue;
            };
            if now.w >= was.w - 0.01 && now.h >= was.h - 0.01 {
                continue;
            }
            let last = kind.last_place((r, c)).0;
            let ElementKind::Table { rows, .. } = kind else {
                return;
            };
            let cell = &rows[r].cells[c];
            if cell.merged != Merged::No {
                continue;
            }
            let needed = needs(cell, now.w, theme);
            let needed_before = needs(&before[source.0].cells[source.1], was.w, theme);
            // Text that already was too much for its cell is not measured as
            // PowerPoint does it. It keeps the room it had.
            let least = if needed_before <= was.h + 0.5 {
                needed
            } else {
                was.h + (needed - needed_before).max(0.)
            };
            if least > now.h + 0.5 {
                rows[last].height += least - now.h;
            }
        }
    }
}

/// The text of a cell of the file, as it looks at its old and its new place.
pub(crate) type Looks = [Vec<TextParagraph>; 2];

/// Give text the look of its new place where it had that of the old one. What
/// a person has chosen stays.
pub(crate) fn relook(lines: &mut [TextParagraph], [before, after]: &Looks) {
    let runs = |lines: &'_ [TextParagraph]| -> Vec<TextRun> {
        lines.iter().flat_map(|p| p.runs.iter().cloned()).collect()
    };
    let (before, after) = (runs(before), runs(after));
    for run in lines.iter_mut().flat_map(|p| &mut p.runs) {
        let Some(at) = run.origin.at() else { continue };
        let known = before.iter().position(|was| was.origin.at() == Some(at));
        let Some((was, now)) = known.and_then(|i| Some((&before[i], after.get(i)?))) else {
            continue;
        };
        if run.color == was.color {
            run.color = now.color;
        }
        if run.bold == was.bold {
            run.bold = now.bold;
        }
    }
}

/// The style of a table can give a heading, or the last row, its own look.
/// Text that comes there or leaves takes the look of its new place.
pub(super) fn restyle(
    kind: &mut ElementKind,
    old: &ElementKind,
    from: &[Vec<At>],
    origin: &crate::keep::ElementOrigin,
) -> Result<()> {
    let size = |kind: &ElementKind| match kind {
        ElementKind::Table {
            rows, col_widths, ..
        } => (rows.len(), col_widths.len()),
        _ => (0, 0),
    };
    let (now, was) = (size(kind), size(old));
    let ElementKind::Table { rows, .. } = kind else {
        return Ok(());
    };
    let mut moved = vec![];
    let mut asked = vec![];
    for (r, row) in rows.iter().enumerate() {
        for (c, cell) in row.cells.iter().enumerate() {
            if let Some(at) = cell.origin.at().or(cell.like.at()) {
                moved.push((r, c));
                asked.push((at, [(from[r][c], was), ((r, c), now)]));
            }
        }
    }
    let looks = crate::ppt::restyled(origin, &asked)?;
    for ((r, c), looks) in moved.into_iter().zip(looks) {
        if let Some(looks) = looks {
            relook(&mut rows[r].cells[c].paragraphs, &looks);
        }
    }
    Ok(())
}

impl TableCell {
    /// The cell of the file a copy of this one looks like.
    pub(super) fn looks_like(&self) -> Source {
        if self.origin.at().is_some() {
            self.origin
        } else {
            self.like
        }
    }
}

impl ElementKind {
    /// The first and the last place of a choice of cells.
    pub fn reach(&self, a: At, b: At) -> (At, At) {
        let cells = self.cells_between(a, b);
        let first = cells.first().copied().unwrap_or(a);
        cells.into_iter().fold((first, first), |(top, end), cell| {
            let last = self.last_place(cell);
            (
                (top.0.min(cell.0), top.1.min(cell.1)),
                (end.0.max(last.0), end.1.max(last.1)),
            )
        })
    }

    /// What the file says about a place of a table that is part of a merged
    /// cell.
    pub(crate) fn spans(&self, place: At) -> [(&'static str, Option<usize>); 4] {
        let cell = self.cell(place.0, place.1);
        let last = self.last_place(cell);
        let (high, wide) = (last.0 + 1 - cell.0, last.1 + 1 - cell.1);
        [
            ("rowSpan", (place.0 == cell.0 && high > 1).then_some(high)),
            ("gridSpan", (place.1 == cell.1 && wide > 1).then_some(wide)),
            ("hMerge", (place.1 > cell.1).then_some(1)),
            ("vMerge", (place.0 > cell.0).then_some(1)),
        ]
    }
}

impl DeckSession {
    /// Change the rows or columns of a table, as one step. More of them than
    /// the slide can hold are refused with [`GridError::TooLarge`].
    pub fn edit_table(&mut self, slide_index: usize, id: u64, edit: TableEdit) -> Result<()> {
        let more = matches!(
            edit,
            TableEdit::AddRows { .. } | TableEdit::AddColumns { .. }
        );
        if !more {
            return self.change_table(slide_index, id, edit);
        }
        self.sized(slide_index, |deck| deck.change_table(slide_index, id, edit))
    }

    fn change_table(&mut self, slide_index: usize, id: u64, edit: TableEdit) -> Result<()> {
        let slide = self
            .slide(slide_index)
            .context("slide index out of range")?;
        let el = slide.element(id).context("element not found")?;
        let ElementKind::Table {
            style,
            rtl,
            col_widths,
            rows,
        } = &el.kind
        else {
            bail!("element is not a table")
        };
        let mut down = slots(rows.len());
        let mut across = slots(col_widths.len());
        match &edit {
            TableEdit::Merge(..)
            | TableEdit::Split(_)
            | TableEdit::Format(..)
            | TableEdit::Style(_)
            | TableEdit::Toggle(_) => {
                let mut kind = el.kind.clone();
                apply_format(&mut kind, &edit)?;
                if kind != el.kind {
                    self.push_undo();
                    self.slides[slide_index].element_mut(id)?.kind = kind;
                    self.trim_history();
                }
                return Ok(());
            }
            TableEdit::AddRows { at, count, like } => {
                // Below the heading comes another row of the others.
                let heading = style.flags[0] && *like == 0 && *at == 1 && rows.len() > 1;
                add(&mut down, *at, *count, if heading { 1 } else { *like }, 256)?;
            }
            TableEdit::AddColumns { at, count, like } => {
                add(&mut across, *at, *count, *like, 64)?;
            }
            TableEdit::DeleteRows(gone) => delete(&mut down, gone.clone())?,
            TableEdit::DeleteColumns(gone) => delete(&mut across, gone.clone())?,
            TableEdit::RowHeight(range, _) => check(range, down.len())?,
            TableEdit::ColumnWidth(range, _) => check(range, across.len())?,
            TableEdit::ColumnLine { line, by } => ensure!(
                *line > 0 && *line < across.len() && by.is_finite(),
                "no such line in the table"
            ),
        }
        let (mut kind, from) = rebuilt(&el.kind, &down, &across);
        let old_w: f32 = col_widths.iter().sum();
        let ElementKind::Table {
            rows: new_rows,
            col_widths: widths,
            ..
        } = &mut kind
        else {
            bail!("element is not a table")
        };
        let given = |size: Option<f32>, least: f32, all: f32, count: usize| -> Result<f32> {
            let size = size.unwrap_or(all / count as f32);
            ensure!(size.is_finite() && size <= 5376., "invalid size");
            Ok(size.max(least))
        };
        match &edit {
            TableEdit::RowHeight(range, size) => {
                let all = rows[range.clone()].iter().map(|row| row.height).sum();
                let size = given(*size, 1., all, range.len())?;
                for row in &mut new_rows[range.clone()] {
                    row.height = size;
                }
            }
            TableEdit::ColumnWidth(range, size) => {
                let all = col_widths[range.clone()].iter().sum();
                // Columns that are narrow already can be made equal.
                let least = if size.is_some() { NARROWEST_COLUMN } else { 1. };
                let size = given(*size, least, all, range.len())?;
                widths[range.clone()].fill(size);
            }
            TableEdit::ColumnLine { line, by } => {
                let (one, other) = (widths[line - 1], widths[*line]);
                // A column that is narrow already becomes no narrower.
                let give = |width: f32| (width - NARROWEST_COLUMN).max(0.);
                let by = by.clamp(-give(one), give(other));
                widths[line - 1] = one + by;
                widths[*line] = other - by;
            }
            TableEdit::AddColumns { .. } => {
                // The table grows as far as the slide goes. From there on the
                // columns become narrower.
                let b = el.bounds;
                let room = if *rtl { b.x + old_w } else { self.width - b.x };
                let total: f32 = widths.iter().sum();
                let most = old_w.max(room);
                if total > most {
                    for w in widths.iter_mut() {
                        *w *= most / total;
                    }
                }
            }
            _ => {}
        }
        let theme = fragment::theme_behind(slide);
        grow(&mut kind, &el.kind, &from, theme.as_ref());
        if let (TableEdit::RowHeight(range, None), ElementKind::Table { rows, .. }) =
            (&edit, &mut kind)
        {
            // As high as the one that needs the most.
            let rows = &mut rows[range.clone()];
            let most = rows.iter().map(|row| row.height).fold(0., f32::max);
            for row in rows {
                row.height = most;
            }
        }
        if let Some(origin) = el.origin.get() {
            restyle(&mut kind, &el.kind, &from, origin)?;
        }
        let ElementKind::Table {
            rows: new_rows,
            col_widths: widths,
            ..
        } = &kind
        else {
            bail!("element is not a table")
        };
        validate_table(widths, new_rows)?;
        let mut b = el.bounds;
        if *widths != *col_widths {
            let w = widths.iter().sum();
            // The first column of an Arabic table is at its right side. Some
            // apps write another width for the table than that of its columns.
            if *rtl {
                b.x += old_w - w;
            }
            b.w = w;
        }
        let heights = |rows: &[TableRow]| rows.iter().map(|row| row.height).sum::<f32>();
        if heights(new_rows) != heights(rows) {
            b.h = heights(new_rows);
        }
        let more = down.len() > rows.len() || across.len() > col_widths.len();
        validate_bounds(b).map_err(|error| match more {
            true => error.context(GridError::TooLarge),
            false => error,
        })?;
        if kind == el.kind && b == el.bounds {
            return Ok(());
        }
        self.push_undo();
        let el = self.slides[slide_index].element_mut(id)?;
        (el.kind, el.bounds) = (kind, b);
        self.trim_history();
        Ok(())
    }
}

fn apply_format(kind: &mut ElementKind, edit: &TableEdit) -> Result<()> {
    let ElementKind::Table { style, .. } = kind else {
        bail!("expected table")
    };
    let (a, b) = match *edit {
        TableEdit::Style(index) => {
            style.id = STYLES
                .get(index)
                .context("unknown table style")?
                .to_string();
            return Ok(());
        }
        TableEdit::Toggle(name) => {
            let index = FLAGS
                .iter()
                .position(|flag| *flag == name)
                .context("unknown table option")?;
            style.flags[index] ^= true;
            return Ok(());
        }
        TableEdit::Split(at) => (at, at),
        TableEdit::Merge(a, b) | TableEdit::Format(a, b, _) => (a, b),
        _ => bail!("expected formatting"),
    };
    ensure!(
        kind.cell_box(a).is_some() && kind.cell_box(b).is_some(),
        "cell out of range"
    );
    let (top, end) = kind.reach(a, b);
    let ElementKind::Table { rows, .. } = kind else {
        bail!("expected table")
    };
    // Covered cells keep their own text and formatting for split and undo.
    for (r, row) in rows[top.0..=end.0].iter_mut().enumerate() {
        for (c, cell) in row.cells[top.1..=end.1].iter_mut().enumerate() {
            match *edit {
                TableEdit::Merge(..) => {
                    cell.merged = if c > 0 {
                        Merged::Before
                    } else if r > 0 {
                        Merged::Above
                    } else {
                        Merged::No
                    }
                }
                TableEdit::Split(_) => cell.merged = Merged::No,
                TableEdit::Format(_, _, change) => match change {
                    CellEdit::Margins(m) => {
                        ensure!(
                            m.iter().all(|v| (0.0..=5376.).contains(v)),
                            "invalid margin"
                        );
                        cell.format.margins = m.map(Some);
                    }
                    CellEdit::Anchor(value) => {
                        ensure!(matches!(value, "t" | "ctr" | "b"), "invalid alignment");
                        cell.format.anchor = Some(value);
                    }
                    CellEdit::Align(value) => {
                        for p in &mut cell.paragraphs {
                            p.align = value;
                        }
                    }
                    CellEdit::Shade(fill) => {
                        cell.fill = fill;
                        cell.format.no_fill = fill.is_none();
                    }
                    CellEdit::Borders(on) => cell
                        .format
                        .borders
                        .fill(Some((if on { 12700 } else { 0 }, [40, 50, 65, 255]))),
                },
                _ => unreachable!(),
            }
        }
    }
    Ok(())
}
