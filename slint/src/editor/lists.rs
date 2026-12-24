// SPDX-License-Identifier: MPL-2.0
//! Lists while people write: signs, numbers, levels, and what the clipboard
//! brings and takes.
use super::*;
use crate::{ListFormat, clipboard::Clipboard};
use shara2e7_core::edit::{
    Mark, Scheme, begin_at, bullets, copied, deeper, end_item, in_html, lines_of, numbers, part_of,
    put_in, same_words, toggle,
};
use std::{cell::RefCell, rc::Rc};

fn mark_name(mark: Mark) -> String {
    match mark {
        Mark::None => String::new(),
        Mark::Sign(c) => format!("sign:{c}"),
        Mark::Number(scheme, _) => format!("number:{}", scheme.name()),
        Mark::Other => "other".into(),
    }
}

/// What the controls for lists show of the chosen lines.
pub(super) fn describe(lines: &[&TextParagraph], s: &mut Selection) {
    let marks: Vec<Mark> = lines.iter().map(|line| line.list.mark()).collect();
    let signs = |mark: &Mark| matches!(mark, Mark::Sign(_) | Mark::Other);
    s.bullet = !marks.is_empty() && marks.iter().all(signs);
    s.numbered = !marks.is_empty() && marks.iter().all(|mark| matches!(mark, Mark::Number(..)));
    let name = marks.first().map(|mark| mark_name(*mark));
    let same = |mark: &Mark| Some(mark_name(*mark)) == name;
    s.list = if marks.iter().all(same) {
        name.unwrap_or_default().into()
    } else {
        "mixed".into()
    };
    let level = |line: &&TextParagraph| i32::from(line.list.level());
    s.list_level = lines.iter().map(level).min().unwrap_or(0);
    s.list_can_rise = lines.iter().any(|line| line.list.level() > 0);
    s.list_can_sink = lines.iter().any(|line| line.list.level() < 8);
}

/// What a command of the menu gives the lines.
fn change(lines: &mut Vec<TextParagraph>, what: &str) -> Result<()> {
    let (kind, value) = what.split_once(':').unwrap_or((what, ""));
    match kind {
        "sign" => {
            let sign = value.chars().next().context("no sign")?;
            toggle(lines, Mark::Sign(sign));
        }
        "number" => {
            let scheme = Scheme::find(value).context("no such numbers")?;
            toggle(lines, Mark::Number(scheme, None));
        }
        "none" => {
            for line in lines {
                toggle(std::slice::from_mut(line), Mark::None);
            }
        }
        "deeper" => {
            deeper(lines, true);
        }
        "higher" => {
            deeper(lines, false);
        }
        "left" | "right" => {
            for line in lines {
                let more = (kind == "right") != line.rtl;
                deeper(std::slice::from_mut(line), more);
            }
        }
        _ => bail!("no such list"),
    }
    Ok(())
}

impl State {
    pub(super) fn bullets(&mut self, rtl: bool) -> Result<()> {
        self.lines(rtl, |lines| bullets(lines))
    }

    fn list(&mut self, what: &str, rtl: bool) -> Result<()> {
        self.first_text().context("expected text")?;
        // Known before it is done, as every text gets it.
        change(&mut vec![], what)?;
        self.lines(rtl, |lines| {
            let _ = change(lines, what);
        })
    }

    /// Let the list with the caret count from a number.
    fn begin_list(&mut self, start: u16, rtl: bool) -> Result<()> {
        let Some(part) = self.part.clone() else {
            return self.paragraphs(rtl, |lines| {
                let all = 0..lines.len();
                begin_at(lines, all, start);
            });
        };
        let (id, mut lines) = self.written(rtl)?;
        let on = lines_of(&lines, &part);
        begin_at(&mut lines, on, start);
        self.write_back(id, lines)
    }

    /// The number that the first chosen line has, for the field that changes
    /// it.
    pub(super) fn list_number(&self) -> i32 {
        let Some(lines) = self.first_text() else {
            return 1;
        };
        let part = self.part.clone().unwrap_or(0..0);
        let numbers = numbers(lines);
        let number = numbers.get(lines_of(lines, &part).start).copied();
        number.flatten().map_or(1, |n| n.min(32_767) as i32)
    }

    /// Tab at the start of an item, or with whole items chosen, changes the
    /// level. In a table it goes to the next cell. False when the key has
    /// something else to do: in any other line, and on the last level, so that
    /// it always leads out in the end.
    fn tab(&mut self, more: bool, rtl: bool) -> Result<bool> {
        let Some(part) = self.part.clone() else {
            return Ok(false);
        };
        if self.in_table() {
            return self.tab_cell(more);
        }
        let (id, mut lines) = self.written(rtl)?;
        let on = lines_of(&lines, &part);
        let start: usize = lines[..on.start]
            .iter()
            .map(|line| line.plain_text().len() + 1)
            .sum();
        let items = lines[on.clone()].iter().all(|line| line.list.shows());
        if !items || (part.start != start && on.len() == 1) {
            return Ok(false);
        }
        if !deeper(&mut lines[on], more) {
            return Ok(false);
        }
        self.write_back(id, lines)?;
        Ok(true)
    }

    /// Enter in an item without text ends the list there. False when this is
    /// another line.
    pub(super) fn end_list(&mut self, at: usize, rtl: bool) -> Result<bool> {
        let (id, mut lines) = self.written(rtl)?;
        let on = lines_of(&lines, &(at..at)).start;
        if !end_item(&mut lines[on]) {
            return Ok(false);
        }
        self.write_back(id, lines)?;
        self.put_caret(at);
        Ok(true)
    }

    /// The text changed here and not in the field, which gets it with the
    /// caret.
    fn put_caret(&mut self, at: usize) {
        self.part = Some(at..at);
        self.shown.moved = true;
    }

    /// The chosen lines when there is a list in them. A part of one line is
    /// only its letters.
    fn chosen_list(&self) -> Option<Vec<TextParagraph>> {
        let part = self.part.clone().filter(|part| !part.is_empty())?;
        let lines = self.first_text()?;
        let on = lines_of(lines, &part);
        let items = lines[on.clone()].iter().any(|line| line.list.shows());
        if on.len() < 2 || !items {
            return None;
        }
        let mut chosen = part_of(lines, &part);
        // Its numbers go on as they are, also when the first items stay here.
        let first = numbers(lines)[on.start];
        if let (Some(count), Some(line)) = (first.filter(|n| *n > 1), chosen.first())
            && let Mark::Number(..) = line.list.mark()
        {
            begin_at(&mut chosen, 0..1, count.min(32_767) as u16);
        }
        Some(chosen)
    }

    fn take_out(&mut self, rtl: bool) -> Result<()> {
        let part = self.part.clone().context("nobody writes")?;
        let (id, lines) = self.written(rtl)?;
        let at = part.start;
        let typed = shara2e7_core::edit::Typed {
            gone: part,
            new: "",
        };
        let lines = shara2e7_core::edit::type_text(&lines, &typed, None)?;
        self.write_back(id, lines)?;
        self.put_caret(at);
        Ok(())
    }

    fn bring_in(&mut self, html: &str, text: Option<&str>, rtl: bool) -> Result<bool> {
        let (Some(items), Some(part)) = (in_html(html), self.part.clone()) else {
            return Ok(false);
        };
        // With other words, something of the page was not understood.
        if text.is_some_and(|text| !text.trim().is_empty() && !same_words(&items, text)) {
            return Ok(false);
        }
        let (id, lines) = self.written(rtl)?;
        let (lines, caret) = put_in(&lines, part, &items)?;
        self.write_back(id, lines)?;
        self.put_caret(caret);
        Ok(true)
    }
}

/// Let the list count from this number. Gives what is wrong with it, or nothing.
pub(super) fn begin(ui: &EditorWindow, state: &SharedState, text: &str) -> SharedString {
    let rtl = ui.get_ui_rtl();
    let digits: String = text.trim().chars().map(western).collect();
    let Some(start) = digits.parse().ok().filter(|n| (1..=32_767).contains(n)) else {
        return if rtl {
            "اكتب رقمًا من 1 إلى 32767."
        } else {
            "Type a number from 1 to 32767."
        }
        .into();
    };
    try_update(ui, state, |s| s.begin_list(start, rtl))
}

pub(super) fn install(
    ui: &EditorWindow,
    state: &SharedState,
    clipboard: &Rc<RefCell<Box<dyn Clipboard>>>,
) {
    // Whether something changed or can change here now.
    let open =
        |ui: &EditorWindow| !ui.get_update_installing() && !ui.get_read_only() && ui.invoke_flush();
    let format = ui.global::<ListFormat>();
    let shared = state.clone();
    let weak = ui.as_weak();
    format.on_apply(move |what| {
        let Some(ui) = weak.upgrade().filter(open) else {
            return;
        };
        let rtl = ui.get_ui_rtl();
        update(&ui, &shared, true, |s| s.list(&what, rtl));
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    format.on_begin(move |text| {
        let Some(ui) = weak.upgrade().filter(open) else {
            return false;
        };
        begin(&ui, &shared, &text).is_empty()
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_tab_level(move |more| {
        let Some(ui) = weak.upgrade().filter(open) else {
            return false;
        };
        let rtl = ui.get_ui_rtl();
        let mut moved = false;
        update(&ui, &shared, true, |s| {
            moved = s.tab(more, rtl)?;
            Ok(())
        });
        moved
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    let board = clipboard.clone();
    ui.on_copy_list(move |cut| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        let Some(lines) = shared.borrow().chosen_list() else {
            return false;
        };
        if let Err(error) = board.borrow_mut().write(&copied(&lines)) {
            // The text field copies the letters.
            tracing::warn!(%error, "could not copy a list");
            return false;
        }
        if cut && open(&ui) {
            let rtl = ui.get_ui_rtl();
            update(&ui, &shared, true, |s| s.take_out(rtl));
        }
        true
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    let board = clipboard.clone();
    ui.on_paste_list(move || {
        let Some(ui) = weak.upgrade().filter(open) else {
            return false;
        };
        // Cells go into the cells of a table. One alone is only its text.
        if shared.borrow().in_table() {
            let grid = match cells::copied(board.borrow_mut().as_mut()) {
                Ok(grid) => grid,
                Err(error) => {
                    let (ar, en) = cells::refusal(error);
                    objects::say(&ui, ar, en);
                    return true;
                }
            };
            if let Some(grid) = grid.filter(|grid| grid.sure && grid.single().is_none()) {
                if cells::paste(&ui, &shared, &grid) {
                    // The chosen cells show now, and nobody writes in one.
                    ui.invoke_focus_canvas();
                }
                return true;
            }
        }
        let Ok(Some(html)) = board.borrow_mut().html() else {
            return false;
        };
        let text = board.borrow_mut().text().unwrap_or_default();
        let rtl = ui.get_ui_rtl();
        let mut done = false;
        update(&ui, &shared, true, |s| {
            done = s.bring_in(&html, text.as_deref(), rtl)?;
            Ok(())
        });
        done
    });
}

/// Digits of an Arabic keyboard as those of a number.
pub(super) fn western(c: char) -> char {
    match c {
        '٠'..='٩' => char::from_digit(c as u32 - '٠' as u32, 10).unwrap_or(c),
        '۰'..='۹' => char::from_digit(c as u32 - '۰' as u32, 10).unwrap_or(c),
        c => c,
    }
}
