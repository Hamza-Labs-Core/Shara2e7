// SPDX-License-Identifier: MPL-2.0
//! The letters that are chosen in a text, and the caret in it. What people
//! format is this part, and all the text when they do not write in it.
use super::*;
use shara2e7_core::edit::{TextRun, Typed, change_part, lines_of, look_at, part_of, type_text};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// The text of these lines as a text field has it.
pub(super) fn body(lines: &[TextParagraph]) -> String {
    let lines: Vec<_> = lines.iter().map(TextParagraph::plain_text).collect();
    lines.join("\n")
}

/// Text with the line breaks that a slide has, and a place in it. Windows
/// pastes two signs for one break, and PowerPoint has one of its own inside a
/// paragraph.
pub(super) fn with_breaks(text: &str, at: usize) -> (String, usize) {
    let mut out = String::with_capacity(text.len());
    let mut place = None;
    let mut signs = text.char_indices().peekable();
    while let Some((i, c)) = signs.next() {
        if i >= at {
            place.get_or_insert(out.len());
        }
        match c {
            '\r' if signs.peek().is_some_and(|(_, next)| *next == '\n') => {}
            '\r' | '\u{b}' => out.push('\n'),
            c => out.push(c),
        }
    }
    let place = place.unwrap_or(out.len());
    (out, place)
}

/// Whether all are this, and whether only some are.
fn all_or_some<T>(of: &[T], is: impl Fn(&T) -> bool) -> (bool, bool) {
    let count = of.iter().filter(|one| is(one)).count();
    let all = count > 0 && count == of.len();
    (all, count > 0 && !all)
}

fn differ<T, V: PartialEq>(of: &[T], value: impl Fn(&T) -> V) -> bool {
    of.windows(2).any(|two| value(&two[0]) != value(&two[1]))
}

/// What the controls for letters show. A value that is not the same for all is
/// that of the first ones, and is marked as mixed.
fn describe_runs(runs: &[&TextRun], s: &mut Selection) {
    let Some(first) = runs.first() else { return };
    (s.bold, s.mixed_bold) = all_or_some(runs, |run| run.bold);
    (s.italic, s.mixed_italic) = all_or_some(runs, |run| run.italic);
    (s.underline, s.mixed_underline) = all_or_some(runs, |run| run.underline);
    (s.strike, s.mixed_strike) = all_or_some(runs, |run| run.strike);
    let (raised, some_raised) = all_or_some(runs, |run| run.baseline > 0);
    let (lowered, some_lowered) = all_or_some(runs, |run| run.baseline < 0);
    s.raised = i32::from(raised) - i32::from(lowered);
    (s.mixed_raised, s.mixed_lowered) = (some_raised, some_lowered);
    s.spacing = first.spacing;
    s.mixed_spacing = differ(runs, |run| run.spacing);
    s.spacing_text = if s.mixed_spacing {
        "—".into()
    } else {
        (f64::from(first.spacing) / 100.).to_string().into()
    };
    s.latin_font = first.font.latin.as_deref().unwrap_or_default().into();
    s.mixed_latin = differ(runs, |run| run.font.latin.clone());
    s.arabic_font = first.font.arabic.as_deref().unwrap_or_default().into();
    s.mixed_arabic = differ(runs, |run| run.font.arabic.clone());
    s.ink = color(first.color);
    s.mixed_ink = differ(runs, |run| run.color);
    s.highlight = first.highlight.map(color).unwrap_or_default();
    s.mixed_highlight = differ(runs, |run| run.highlight);
    // As PowerPoint has it: the smallest one, with a plus.
    s.size = runs.iter().map(|run| run.font_size).fold(400., f32::min);
    s.mixed_size = differ(runs, |run| run.font_size);
    spelling::describe(runs, s);
}

/// What the controls for lines show.
fn describe_lines(lines: &[&TextParagraph], s: &mut Selection) {
    let Some(first) = lines.first() else { return };
    s.rtl = first.rtl;
    lists::describe(lines, s);
    paragraph::describe(lines, s);
    s.alignment = if differ(lines, |line| line.align) {
        -1
    } else {
        side(first)
    };
}

fn side(line: &TextParagraph) -> i32 {
    match line.align {
        TextAlign::Left => 0,
        TextAlign::Center => 1,
        TextAlign::Right => 2,
        TextAlign::Justify => 3,
        TextAlign::Distribute => 4,
    }
}

impl State {
    /// The letters from one place to another are chosen now, or the caret is
    /// there. None: nobody writes. Gives whether that is new.
    pub(super) fn choose_part(&mut self, part: Option<Range<usize>>) -> bool {
        if part == self.part {
            return false;
        }
        if part.is_some() {
            self.object_selected = false;
        }
        self.part = part;
        self.next = None;
        self.spelling.typing = false;
        true
    }

    /// The text people write in: that of the one chosen object or cell.
    pub(super) fn written(&self, rtl: bool) -> Result<(u64, Vec<TextParagraph>)> {
        let el = self.element()?;
        let (mut lines, size, rtl) = match &el.kind {
            ElementKind::Shape { paragraphs, .. } => (paragraphs.clone(), 22., rtl),
            ElementKind::Table { rows, rtl, .. } => {
                let (row, col) = self.cell;
                let cell = rows.get(row).and_then(|row| row.cells.get(col));
                (cell.context("no such cell")?.paragraphs.clone(), 14., *rtl)
            }
            _ => bail!("expected text"),
        };
        if lines.is_empty() {
            lines.push(TextParagraph::plain("", size, rtl));
        }
        Ok((el.id, lines))
    }

    pub(super) fn write_back(&mut self, id: u64, lines: Vec<TextParagraph>) -> Result<()> {
        let index = self.index;
        if matches!(self.element()?.kind, ElementKind::Table { .. }) {
            let cells = vec![(self.cell, lines)];
            return self.deck.set_table_cells(index, id, cells);
        }
        // The same text again is no step.
        self.deck
            .together(|deck| deck.set_shape_paragraphs(index, id, lines))
    }

    /// Change the chosen letters, or those that are typed next, or all the text
    /// when nobody writes.
    pub(super) fn letters(
        &mut self,
        rtl: bool,
        change: impl Fn(&mut Vec<TextParagraph>),
    ) -> Result<()> {
        let Some(part) = self.part.clone() else {
            return self.paragraphs(rtl, change);
        };
        let (id, mut lines) = self.written(rtl)?;
        let blank = lines[lines_of(&lines, &part)]
            .iter()
            .all(|line| line.plain_text().is_empty());
        if part.is_empty() && !blank {
            let look = self.next.take().or_else(|| look_at(&lines, part.start));
            let mut next = TextParagraph::plain("", 22., rtl);
            next.runs = look.into_iter().collect();
            let mut next = vec![next];
            change(&mut next);
            self.next = next.pop().and_then(|mut line| line.runs.pop());
            return Ok(());
        }
        let now = change_part(&mut lines, &part, |inside| change(inside));
        self.write_back(id, lines)?;
        self.part = Some(now);
        Ok(())
    }

    /// Change the lines with the caret or with chosen letters, or all of them
    /// when nobody writes.
    pub(super) fn lines(
        &mut self,
        rtl: bool,
        change: impl Fn(&mut Vec<TextParagraph>),
    ) -> Result<()> {
        let Some(part) = self.part.clone() else {
            return self.paragraphs(rtl, change);
        };
        let (id, mut lines) = self.written(rtl)?;
        let on = lines_of(&lines, &part);
        let mut some = lines[on.clone()].to_vec();
        change(&mut some);
        lines.splice(on, some);
        self.write_back(id, lines)
    }

    /// Text was typed, pasted or taken out, and the caret is at `caret` now.
    pub(super) fn type_in(&mut self, text: &str, caret: usize, rtl: bool) -> Result<()> {
        let (clean, caret) = with_breaks(text, caret);
        // The field gets this text, and its caret with it.
        self.shown.moved = clean != text;
        let text = clean.as_str();
        let (id, lines) = self.written(rtl)?;
        let was = body(&lines);
        self.object_selected = false;
        let part = self.part.replace(caret..caret);
        let look = self.next.take();
        if was == text {
            return Ok(());
        }
        let typed = part.and_then(|part| Typed::between(&was, text, part, caret));
        let Some(typed) = typed else {
            return self.edit_text(text.to_owned(), rtl);
        };
        if typed.new == "\n" && typed.gone.is_empty() && self.end_list(typed.gone.start, rtl)? {
            self.next = look;
            return Ok(());
        }
        let goes_on = typed.new.ends_with('\n').then(|| {
            let replaced = was[typed.gone.clone()].chars().next();
            let at = typed.gone.start + replaced.map_or(0, char::len_utf8);
            look.clone().or_else(|| look_at(&lines, at))
        });
        let lines = type_text(&lines, &typed, look)?;
        self.spelling.typing = true;
        // A new line goes on in the look of the one before, also when it
        // starts with letters of another look. A blank one has it already.
        let blank = lines[lines_of(&lines, &(caret..caret))]
            .iter()
            .all(|line| line.plain_text().is_empty());
        self.write_back(id, lines)?;
        self.next = goes_on.flatten().filter(|_| !blank);
        Ok(())
    }

    /// What the text controls show: the look of the chosen letters, or of what
    /// is typed next, or of all the text.
    pub(super) fn describe_text(&self, s: &mut Selection) {
        let Some(own) = self.first_text() else { return };
        if let Some(line) = own.first() {
            (s.box_rtl, s.box_alignment) = (line.rtl, side(line));
            if let Some(run) = line.runs.first() {
                (s.box_bold, s.box_italic) = (run.bold, run.italic);
                s.box_size = run.font_size;
            }
        }
        if let Some(part) = &self.part {
            if own.is_empty() {
                return;
            }
            let lines: Vec<_> = own[lines_of(own, part)].iter().collect();
            describe_lines(&lines, s);
            let seen: Vec<TextRun> = if part.is_empty() {
                let look = self.next.clone().or_else(|| look_at(own, part.start));
                look.into_iter().collect()
            } else {
                let lines = part_of(own, part);
                lines.into_iter().flat_map(|line| line.runs).collect()
            };
            describe_runs(&with_letters(&seen), s);
            return;
        }
        let lines: Vec<_> = self.texts().into_iter().flatten().collect();
        describe_lines(&lines, s);
        let runs = lines.iter().flat_map(|line| &line.runs);
        describe_runs(&with_letters(runs), s);
    }

    /// The letters whose case a command changes: the chosen ones, or the word
    /// with the caret. None when nobody writes.
    pub(super) fn cased_part(&self) -> Option<Range<usize>> {
        let part = self.part.clone()?;
        if !part.is_empty() {
            return Some(part);
        }
        let text = body(self.first_text()?);
        let word = text
            .unicode_word_indices()
            .map(|(at, word)| at..at + word.len())
            .find(|word| word.start <= part.start && part.start <= word.end);
        Some(word.unwrap_or(part))
    }

    /// The letters of a part by themselves.
    pub(super) fn letters_of(&self, part: &Range<usize>) -> Vec<TextParagraph> {
        self.first_text()
            .map(|lines| part_of(lines, part))
            .unwrap_or_default()
    }

    /// Give the chosen letters another case. The caret stays in its word.
    pub(super) fn change_case(&mut self, case: Case, rtl: bool) -> Result<()> {
        let change = |lines: &mut Vec<TextParagraph>| {
            for line in lines {
                change_case(line, case);
            }
        };
        let Some(part) = self.cased_part() else {
            return self.paragraphs(rtl, change);
        };
        if part.is_empty() {
            return Ok(());
        }
        let caret = self.part.clone().filter(Range::is_empty);
        let (id, mut lines) = self.written(rtl)?;
        let now = change_part(&mut lines, &part, change);
        self.write_back(id, lines)?;
        self.part = Some(match caret {
            Some(at) if at.start == part.end => now.end..now.end,
            Some(at) => at,
            None => now,
        });
        Ok(())
    }

    /// Tell the window where the part is, when it is not where it says.
    pub(super) fn show_part(&self, ui: &EditorWindow) {
        let Some(part) = &self.part else {
            if ui.get_writing_in() != 0 {
                ui.set_writing_in(0);
                ui.set_part_from(-1);
                ui.set_part_to(-1);
            }
            return;
        };
        let (Ok(start), Ok(end)) = (i32::try_from(part.start), i32::try_from(part.end)) else {
            return;
        };
        let (anchor, caret) = (ui.get_part_from(), ui.get_part_to());
        if (anchor.min(caret), anchor.max(caret)) != (start, end) {
            ui.set_part_from(start);
            ui.set_part_to(end);
        }
    }
}

/// The runs that show, or all of them when none does.
fn with_letters<'a>(runs: impl IntoIterator<Item = &'a TextRun>) -> Vec<&'a TextRun> {
    let all: Vec<_> = runs.into_iter().collect();
    let some: Vec<_> = all
        .iter()
        .copied()
        .filter(|run| !run.text.is_empty())
        .collect();
    if some.is_empty() { all } else { some }
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_choose_part(move |anchor, caret| {
        let Some(ui) = weak.upgrade() else { return };
        let part = usize::try_from(anchor)
            .ok()
            .zip(usize::try_from(caret).ok())
            .map(|(anchor, caret)| anchor.min(caret)..anchor.max(caret));
        let mut s = shared.borrow_mut();
        if s.reading() {
            return;
        }
        let typing = s.spelling.typing;
        if s.choose_part(part) {
            s.sync(&ui);
            // The word that was typed last is checked now.
            if typing {
                drop(s);
                ui.invoke_refresh();
            }
        } else {
            s.show_on_slide(&ui);
        }
    });
}
