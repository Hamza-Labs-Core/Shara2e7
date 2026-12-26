// SPDX-License-Identifier: MPL-2.0
//! Text in the cells of a table: several cells in one step, where a cell is,
//! and rows that grow with their text.
use super::*;
use crate::{
    Budget, Slide,
    fonts::{self, Script},
    paint::{Pictures, Theme},
    spacing,
    typography::{self, Paragraph},
};

/// New paragraphs for one cell: its row, its column and the text.
pub type CellText = ((usize, usize), Vec<TextParagraph>);

/// The room around the text of a cell in PowerPoint, both sides together.
pub(super) const MARGINS: (f32, f32) = (19.2, 9.6);

impl ElementKind {
    /// The cells from one corner to the other, each once: a merged one counts
    /// for all of the places it covers. The box grows until no merged cell
    /// reaches out of it, as in PowerPoint.
    pub fn cells_between(&self, a: (usize, usize), b: (usize, usize)) -> Vec<(usize, usize)> {
        let Self::Table { rows, .. } = self else {
            return vec![];
        };
        let mut top = (a.0.min(b.0), a.1.min(b.1));
        let mut end = (a.0.max(b.0), a.1.max(b.1));
        loop {
            let mut out = vec![];
            let (mut first, mut last) = (top, end);
            for row in top.0..=end.0 {
                for col in top.1..=end.1 {
                    let cell = self.cell(row, col);
                    let known = rows.get(cell.0).is_some_and(|row| cell.1 < row.cells.len());
                    if !known {
                        continue;
                    }
                    if cell == (row, col) {
                        out.push(cell);
                    }
                    let to = self.last_place(cell);
                    first = (first.0.min(cell.0), first.1.min(cell.1));
                    last = (last.0.max(to.0), last.1.max(to.1));
                }
            }
            // All the first places of the merged cells are inside now.
            if (first, last) == (top, end) {
                return out;
            }
            (top, end) = (first, last);
        }
    }

    /// The last row and column a cell reaches into.
    pub(super) fn last_place(&self, (row, col): (usize, usize)) -> (usize, usize) {
        let Self::Table { rows, .. } = self else {
            return (row, col);
        };
        let beside = rows[row].cells[col + 1..].iter();
        let across = beside.take_while(|cell| cell.merged == Merged::Before);
        (self.last_row(row, col), col + across.count())
    }

    /// Where a cell is, with what is merged into it, from the corner of the
    /// table at the top left.
    pub fn cell_box(&self, (row, col): (usize, usize)) -> Option<Box2> {
        let Self::Table {
            rows,
            col_widths,
            rtl,
        } = self
        else {
            return None;
        };
        let cells = &rows.get(row)?.cells;
        cells.get(col)?;
        let (last, right) = self.last_place((row, col));
        let across = 1 + right - col;
        let before: f32 = col_widths.iter().take(col).sum();
        let w: f32 = col_widths.iter().skip(col).take(across).sum();
        let x = if *rtl {
            col_widths.iter().sum::<f32>() - before - w
        } else {
            before
        };
        let y = rows[..row].iter().map(|row| row.height).sum();
        let h = rows[row..=last].iter().map(|row| row.height).sum();
        Some(Box2::new(x, y, w, h))
    }

    /// The last row a cell reaches into.
    fn last_row(&self, row: usize, col: usize) -> usize {
        let Self::Table { rows, .. } = self else {
            return row;
        };
        let below = rows.iter().skip(row + 1);
        let above = |row: &&TableRow| {
            row.cells
                .get(col)
                .is_some_and(|c| c.merged == Merged::Above)
        };
        row + below.take_while(above).count()
    }
}

impl DeckSession {
    /// Give cells of a table other paragraphs, as one step. A row becomes
    /// higher where its text needs it, as in PowerPoint.
    pub fn set_table_cells(
        &mut self,
        slide_index: usize,
        id: u64,
        mut changes: Vec<CellText>,
    ) -> Result<()> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        let slide = &self.slides[slide_index];
        let el = slide.element(id).context("element not found")?;
        let ElementKind::Table { rows, .. } = &el.kind else {
            bail!("element is not a table")
        };
        let mut was = (0usize, 0usize);
        let mut now = (0usize, 0usize);
        for ((row, col), paragraphs) in &changes {
            let cell = rows
                .get(*row)
                .and_then(|row| row.cells.get(*col))
                .context("table cell out of range")?;
            ensure!(
                cell.merged == Merged::No,
                "the cell is merged into another one"
            );
            validate_paragraphs(paragraphs)?;
            was.0 = was.0.saturating_add(cell.text_bytes());
            was.1 = was.1.saturating_add(cell.glyph_count());
            for p in paragraphs {
                now.0 = now.0.saturating_add(p.text_bytes());
                now.1 = now.1.saturating_add(p.glyph_count());
            }
        }
        changes.retain(|((row, col), new)| rows[*row].cells[*col].paragraphs != *new);
        if changes.is_empty() {
            return Ok(());
        }
        let after =
            |all: usize, was: usize, now: usize| all.saturating_sub(was).saturating_add(now);
        ensure!(
            after(slide.body_text_bytes(), was.0, now.0) <= MAX_SLIDE_BODY_TEXT_BYTES,
            "slide text budget exceeded"
        );
        ensure!(
            after(slide.body_glyph_count(), was.1, now.1) <= MAX_SLIDE_GLYPHS,
            "slide glyph budget exceeded"
        );
        ensure!(
            after(self.total_text_bytes(), was.0, now.0) <= MAX_DECK_TEXT_BYTES,
            "deck text budget exceeded"
        );
        let theme = fragment::theme_behind(slide);
        let mut next = el.clone();
        for (cell, paragraphs) in changes {
            put(&mut next, cell, paragraphs, theme.as_ref());
        }
        self.push_undo();
        *self.slides[slide_index].element_mut(id)? = next;
        Ok(())
    }
}

/// Put the text into the cell, and make its last row higher if the text needs
/// more room than it did and than there is.
fn put(
    el: &mut SlideElement,
    cell: (usize, usize),
    new: Vec<TextParagraph>,
    theme: Option<&Theme>,
) {
    let place = el.kind.cell_box(cell);
    let last = el.kind.last_row(cell.0, cell.1);
    let ElementKind::Table { rows, .. } = &mut el.kind else {
        return;
    };
    let dst = &mut rows[cell.0].cells[cell.1].paragraphs;
    let mut new = new;
    footer::detach_replacements(dst, &mut new);
    let old = std::mem::replace(dst, new);
    let Some(place) = place else { return };
    let needs = |lines: &[TextParagraph]| height(lines, place.w - MARGINS.0, theme) + MARGINS.1;
    let needed = needs(&rows[cell.0].cells[cell.1].paragraphs);
    if needed <= place.h + 0.5 || needed <= needs(&old) {
        return;
    }
    let more = needed - place.h;
    let b = el.bounds;
    let taller = Box2::new(b.x, b.y, b.w, b.h + more);
    if validate_bounds(taller).is_ok() {
        rows[last].height += more;
        el.bounds = taller;
    }
}

/// How high a text is when its lines are this wide.
pub(super) fn height(lines: &[TextParagraph], width: f32, theme: Option<&Theme>) -> f32 {
    measure(lines, width, theme, (100_000, 0), true).1.needed(1)
}

/// How wide a text is, and how high its lines are, in a column this wide, with letters of a
/// part of their size and less space between the lines, both in thousandths
/// of a percent. Without `wrap`, lines go on beyond the column.
pub(super) fn measure(
    lines: &[TextParagraph],
    width: f32,
    theme: Option<&Theme>,
    (scale, less): (i32, i32),
    wrap: bool,
) -> (f32, typography::Heights) {
    let scale = scale as f32 / 100_000.;
    let paragraphs: Vec<_> = lines
        .iter()
        .zip(crate::lists::labels(lines))
        .map(|(line, label)| {
            let px = |size: f32| size.clamp(4., 400.) * 4. / 3. * scale;
            let first = line.runs.first();
            let mut p = Paragraph::new(px(first.map_or(18., |run| run.font_size)), line.rtl);
            let black = [0, 0, 0, 255];
            let (text, first) = line.list.place();
            let from_side = text as f32 / 9525.;
            p.tabs = line.tabs.clone();
            let after = line.list.after as f32 / 9525.;
            if line.rtl {
                p.margin_right = from_side;
                p.margin = after;
            } else {
                p.margin = from_side;
                p.margin_right = after;
            }
            p.indent = first as f32 / 9525.;
            p.reduction = less as f32 / 100_000.;
            p.before = line.space.before.px(p.size);
            p.after = line.space.after.px(p.size);
            match line.space.lines {
                Space::Percent(part) => p.leading = (part as f32 / 100_000.).clamp(0.1, 10.),
                exact => p.spacing = Some(exact.px(p.size).max(1.)),
            }
            if !label.is_empty() {
                p.push(
                    &label,
                    fonts::resolve("Arial", false, false),
                    p.size,
                    black,
                    0,
                );
                p.bullet_end = p.text.len();
            }
            for (i, run) in line.runs.iter().enumerate() {
                for (range, script) in
                    spacing::styled_parts(&run.text, line.rtl, run.spacing, run.effects.cap)
                {
                    let name = match (run.font.of(script), theme) {
                        (None, Some(theme)) if script == Script::Complex => theme.minor.as_str(),
                        (name, _) => name.unwrap_or_default(),
                    };
                    let font = fonts::resolve(name, run.bold, run.italic);
                    p.push(
                        &spacing::display(&run.text[range.clone()], run.effects.cap),
                        font,
                        typography::raised(px(run.font_size), run.baseline).0
                            * spacing::cap_scale(&run.text[range.clone()], run.effects.cap),
                        black,
                        i as u32 + 1,
                    );
                    p.space(spacing::drawn(&run.text[range], run.spacing, scale));
                }
            }
            p
        })
        .collect();
    let mut pictures = Pictures::default();
    let mut budget = Budget::for_slide(&mut pictures);
    let area = Box2::new(0., 0., width.max(1.), 1.);
    let column = typography::Columns {
        wrap,
        ..typography::Columns::from(1)
    };
    let beside: Vec<f32> = paragraphs
        .iter()
        .map(|p| p.margin + p.margin_right + p.indent.max(0.))
        .collect();
    let Ok(mut page) = Slide::new(area.w, 1., false) else {
        return Default::default();
    };
    let mut heights = typography::Heights::default();
    // What is too much for a slide is not drawn either.
    let _ = typography::lay_out(
        &mut page,
        area,
        paragraphs,
        column,
        "t",
        &mut budget,
        &mut heights,
    );
    let wide = page
        .lines
        .iter()
        .map(|line| line.line.width + beside.get(line.paragraph).copied().unwrap_or(0.))
        .fold(0., f32::max);
    (wide, heights)
}
