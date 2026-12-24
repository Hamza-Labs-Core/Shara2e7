// SPDX-License-Identifier: MPL-2.0
//! Tab from cell to cell, and cells that come from a spreadsheet, with a
//! clipboard that belongs to the test.
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use shara2e7_core::edit::{Copied, DeckSession, SlideAspect};
use shara2e7_slint::{
    Command, EditorWindow,
    clipboard::{Clipboard, Pasted},
    editor_with_clipboard,
};
use slint::{
    ComponentHandle, LogicalSize, SharedString,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::{cell::RefCell, rc::Rc};

/// A copy of a spreadsheet: a table, its text, and a picture of it.
#[derive(Clone, Default)]
struct Sheet(Rc<RefCell<(String, String)>>);
impl Sheet {
    fn copy(&self, rows: &[&[&str]]) {
        let row = |cells: &&[&str]| format!("<tr><td>{}</td></tr>", cells.join("</td><td>"));
        let html: String = rows.iter().map(row).collect();
        let text = rows.iter().map(|row| row.join("\t") + "\r\n").collect();
        *self.0.borrow_mut() = (format!("<table>{html}</table>"), text);
    }
    fn text(&self, text: &str) {
        *self.0.borrow_mut() = (String::new(), text.into());
    }
}
impl Clipboard for Sheet {
    fn read(&mut self) -> anyhow::Result<Pasted> {
        let (html, text) = self.0.borrow().clone();
        Ok(if html.is_empty() {
            Pasted::Text(text)
        } else {
            Pasted::Picture {
                width: 1,
                height: 1,
                rgba: vec![0; 4],
            }
        })
    }
    fn write(&mut self, _: &Copied) -> anyhow::Result<()> {
        Ok(())
    }
    fn html(&mut self) -> anyhow::Result<Option<String>> {
        let html = self.0.borrow().0.clone();
        Ok((!html.is_empty()).then_some(html))
    }
    fn text(&mut self) -> anyhow::Result<Option<String>> {
        Ok(Some(self.0.borrow().1.clone()))
    }
}

fn settle() {
    mock_elapsed_time(std::time::Duration::from_millis(1));
}

fn press(ui: &EditorWindow, keys: &[SharedString]) {
    for text in keys {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    }
    for text in keys.iter().rev() {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: text.clone() });
    }
    settle();
}

fn write(ui: &EditorWindow, text: &str) {
    for c in text.chars() {
        press(ui, &[c.into()]);
    }
}

fn paste(ui: &EditorWindow) {
    press(ui, &[Key::Control.into(), "v".into()]);
}

fn window(sheet: &Sheet) -> EditorWindow {
    // A thread has one backend for all its windows.
    thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor_with_clipboard(deck, None, Box::new(sheet.clone())).unwrap();
    ui.set_ui_rtl(false);
    ui.window().set_size(LogicalSize::new(1440., 1400.));
    ui.show().unwrap();
    ui.set_more_open(true);
    ui.set_inspector_open(true);
    ui.invoke_focus_canvas();
    settle();
    ui
}

/// A new table with the caret in the text of its first cell, in the inspector.
fn in_first_cell(sheet: &Sheet) -> EditorWindow {
    let ui = window(sheet);
    ui.invoke_action(Command::Table);
    settle();
    let field = ElementHandle::find_by_accessible_label(&ui, "Text of cell 1 × 1")
        .find(|e| e.size().width > 0.)
        .expect("no field for the text of the cell");
    let (at, size) = (field.absolute_position(), field.size());
    let position = slint::LogicalPosition::new(at.x + size.width / 2., at.y + 8.);
    let button = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        ui.window().dispatch_event(event);
    }
    settle();
    assert_eq!(ui.get_writing_in(), 2);
    ui
}

fn tab(ui: &EditorWindow) {
    press(ui, &[Key::Tab.into()]);
}

fn back(ui: &EditorWindow) {
    press(ui, &[Key::Shift.into(), Key::Backtab.into()]);
}

fn cell(ui: &EditorWindow) -> String {
    ui.get_selection().cell.into()
}

/// The words of a cell. The rows are as high as the first one.
fn read(ui: &EditorWindow, row: usize, col: usize, of: (usize, usize)) -> String {
    let s = ui.get_selection();
    let part = |i: usize, size: f32, of: usize| (i as f32 + 0.5) * size / of as f32;
    ui.invoke_hit(s.left + part(col, s.w, of.1), s.top + part(row, s.h, of.0));
    ui.get_body().into()
}

#[test]
fn tab_goes_from_cell_to_cell_and_adds_a_row() {
    let ui = in_first_cell(&Sheet::default());
    let was = ui.get_selection().h;
    tab(&ui);
    assert_eq!(
        (cell(&ui), ui.get_body().as_str()),
        ("1 × 2".into(), "Column 2")
    );
    // The text of the cell is chosen, so typing takes its place.
    write(&ui, "Riders");
    assert_eq!(ui.get_body(), "Riders");
    back(&ui);
    assert_eq!(cell(&ui), "1 × 1");
    for _ in 0..8 {
        tab(&ui);
    }
    assert_eq!(cell(&ui), "3 × 3");
    assert_eq!(ui.get_selection().h, was);
    tab(&ui);
    assert_eq!(cell(&ui), "4 × 1");
    assert!((ui.get_selection().h - was * 4. / 3.).abs() < 0.1);
    write(&ui, "New");
    assert_eq!(ui.get_body(), "New");
    // Escape ends the writing. From there, Tab goes to other objects.
    press(&ui, &[Key::Escape.into()]);
    assert_eq!(ui.get_writing_in(), 0);
    tab(&ui);
    assert_ne!(cell(&ui), "4 × 2");
    assert_eq!(ui.get_error(), "");
}

/// Shift and Tab in the first cell leads out of the text.
#[test]
fn tab_is_no_trap_in_a_table() {
    let ui = in_first_cell(&Sheet::default());
    back(&ui);
    assert_eq!(cell(&ui), "1 × 1");
    write(&ui, "x");
    assert_eq!(ui.get_body(), "Column 1");
}

#[test]
fn cells_of_a_spreadsheet_become_a_table() {
    let sheet = Sheet::default();
    let ui = window(&sheet);
    sheet.copy(&[&["Port", "Riders"], &["Harbor", "20"], &["Old town", "30"]]);
    paste(&ui);
    let s = ui.get_selection();
    assert!(s.table && !s.picture);
    assert_eq!(read(&ui, 0, 0, (3, 2)), "Port");
    assert_eq!(read(&ui, 2, 1, (3, 2)), "30");
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_selection().active);
    // Arabic words make a table that starts at the right.
    sheet.copy(&[&["المدينة", "السكان"], &["مرفأ", "20"]]);
    paste(&ui);
    assert_eq!(read(&ui, 0, 1, (2, 2)), "المدينة");
    // One cell is only its text.
    press(&ui, &[Key::Escape.into()]);
    ui.invoke_hit(-50., -50.);
    sheet.copy(&[&["Harbor"]]);
    paste(&ui);
    let s = ui.get_selection();
    assert!(s.shape && !s.table);
    assert_eq!(ui.get_body(), "Harbor");
    // Tabs alone make no table.
    ui.invoke_hit(-50., -50.);
    sheet.text("a\tb");
    paste(&ui);
    assert!(ui.get_selection().shape);
    assert_eq!(ui.get_error(), "");
}

#[test]
fn cells_go_into_the_chosen_table() {
    let sheet = Sheet::default();
    let ui = window(&sheet);
    ui.invoke_action(Command::Table);
    settle();
    press(&ui, &[Key::Escape.into()]);
    press(&ui, &[Key::Alt.into(), Key::DownArrow.into()]);
    press(&ui, &[Key::Alt.into(), Key::RightArrow.into()]);
    assert_eq!(cell(&ui), "2 × 2");
    sheet.text("1\t2\t3\n4\t5\t6\n7\t8\t9\n");
    paste(&ui);
    let s = ui.get_selection();
    assert_eq!((s.cells, s.cell.as_str()), (9, "2 × 2 – 4 × 4"));
    assert_eq!(read(&ui, 3, 3, (4, 4)), "9");
    assert_eq!(read(&ui, 0, 0, (4, 4)), "Column 1");
    ui.invoke_action(Command::Undo);
    assert_eq!(read(&ui, 1, 1, (3, 3)), "");
    // More than a table can have says so and changes nothing.
    sheet.text(&"a\tb\n".repeat(300));
    paste(&ui);
    assert_eq!(
        ui.get_error(),
        "That is more than one slide can hold. Try fewer rows or columns."
    );
    assert_eq!(read(&ui, 1, 1, (3, 3)), "");
}

#[test]
fn cells_are_pasted_while_people_write_in_one() {
    let sheet = Sheet::default();
    let ui = in_first_cell(&sheet);
    sheet.copy(&[&["1", "2"], &["3", "4"]]);
    paste(&ui);
    let s = ui.get_selection();
    assert_eq!((s.cells, s.cell.as_str()), (4, "1 × 1 – 2 × 2"));
    assert_eq!(ui.get_writing_in(), 0);
    assert_eq!(read(&ui, 1, 1, (3, 3)), "4");
    assert_eq!(read(&ui, 0, 2, (3, 3)), "Column 3");
}
