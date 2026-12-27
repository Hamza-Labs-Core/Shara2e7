// SPDX-License-Identifier: MPL-2.0
//! Rows and columns of a table from the inspector, the commands and the
//! number fields.
use i_slint_backend_testing::ElementHandle;
use shara2e7_core::{
    Box2,
    edit::{DeckSession, ElementKind, Merged, SlideAspect, TableCell, TableRow},
};
use shara2e7_slint::{Command, EditorWindow, Geometry, editor};
use slint::{
    ComponentHandle, LogicalSize, SharedString,
    platform::{Key, WindowEvent},
};

fn press(ui: &EditorWindow, keys: &[SharedString]) {
    for text in keys {
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    }
    for text in keys.iter().rev() {
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: text.clone() });
    }
}

fn click(ui: &EditorWindow, label: &str) {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.size().width > 0.)
        .unwrap_or_else(|| panic!("no {label}"))
        .invoke_accessible_default_action();
}

/// A new table of three rows and three columns, with its first cell chosen.
fn window(rtl: bool) -> EditorWindow {
    let ui = open(
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        rtl,
    );
    ui.invoke_action(Command::Table);
    let s = ui.get_selection();
    assert!(s.table && !s.shape);
    assert_eq!((s.cells, s.cell.as_str()), (1, "1 × 1"));
    ui
}

fn open(deck: DeckSession, rtl: bool) -> EditorWindow {
    // A thread has one backend for all its windows.
    thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let ui = editor(deck, None).unwrap();
    ui.set_ui_rtl(rtl);
    ui.window().set_size(LogicalSize::new(1440., 1400.));
    ui.show().unwrap();
    ui.set_more_open(true);
    ui.set_inspector_open(true);
    ui
}

/// The words of the table, cell by cell, in the order they are on the slide.
fn read(ui: &EditorWindow, rows: usize, cols: usize) -> Vec<Vec<String>> {
    let s = ui.get_selection();
    let (left, top, w, h) = (s.left, s.top, s.w, s.h);
    let part = |i: usize, size: f32, of: usize| (i as f32 + 0.5) * size / of as f32;
    (0..rows)
        .map(|r| {
            (0..cols)
                .map(|c| {
                    ui.invoke_hit(left + part(c, w, cols), top + part(r, h, rows));
                    ui.get_body().to_string()
                })
                .collect()
        })
        .collect()
}

fn number(ui: &EditorWindow, field: Geometry, text: &str) {
    let ticket = ui.invoke_draft(field, text.into());
    ui.invoke_finish(ticket);
}

#[test]
fn rows_come_and_go() {
    let ui = window(false);
    let was = ui.get_selection();
    click(&ui, "Insert row below");
    let s = ui.get_selection();
    // The new row is chosen, and can be written in.
    assert_eq!((s.cells, s.cell.as_str()), (1, "2 × 1"));
    assert!((s.h - was.h * 4. / 3.).abs() < 0.1);
    ui.invoke_text_changed("New".into());
    ui.invoke_flush();
    assert_eq!(read(&ui, 4, 3)[1], ["New", "", ""]);
    // Two are chosen: two come.
    ui.invoke_hit(s.left + 5., s.top + 5.);
    ui.invoke_hit_also(s.left + 5., s.top + s.h * 0.375);
    assert_eq!(ui.get_selection().cells, 2);
    click(&ui, "Insert row above");
    let s = ui.get_selection();
    assert_eq!(s.cell, "1 × 1 – 2 × 1");
    assert_eq!(read(&ui, 6, 3)[0], ["", "", ""]);
    ui.invoke_action(Command::Undo);
    assert_eq!(read(&ui, 4, 3)[0][0], "Column 1");
    ui.invoke_hit(s.left + 5., s.top + 5.);
    click(&ui, "Delete row");
    assert_eq!(read(&ui, 3, 3)[0], ["New", "", ""]);
    // All of them: the table goes.
    click(&ui, "Whole column");
    click(&ui, "Delete row");
    assert!(!ui.get_selection().active);
    ui.invoke_action(Command::Undo);
    ui.invoke_hit(s.left + 5., s.top + 5.);
    assert!(ui.get_selection().table);
    assert_eq!(ui.get_error(), "");
}

/// Left and right are the sides of the slide, in an Arabic table too.
#[test]
fn columns_come_where_they_are_asked_for() {
    for rtl in [false, true] {
        let ui = window(rtl);
        let first = ui.get_body();
        let (left, right) = if rtl {
            ("إضافة عمود إلى اليسار", "إضافة عمود إلى اليمين")
        } else {
            ("Insert column left", "Insert column right")
        };
        click(&ui, right);
        let row = &read(&ui, 3, 4)[0];
        let at = row.iter().position(|text| *text == first.as_str()).unwrap();
        assert_eq!(row[at + 1], "", "{rtl} {row:?}");
        ui.invoke_action(Command::Undo);
        let row = &read(&ui, 3, 3)[0];
        let at = row.iter().position(|text| *text == first.as_str()).unwrap();
        let s = ui.get_selection();
        ui.invoke_hit(s.left + (at as f32 + 0.5) * s.w / 3., s.top + 5.);
        click(&ui, left);
        let row = &read(&ui, 3, 4)[0];
        let at = row.iter().position(|text| *text == first.as_str()).unwrap();
        assert_eq!(row[at - 1], "", "{rtl} {row:?}");
        assert_eq!(ui.get_error(), "");
    }
}

#[test]
fn heights_and_widths_are_typed() {
    let ui = window(false);
    let was = ui.get_selection();
    assert!(was.row_height > 0. && was.column_width > 0.);
    number(&ui, Geometry::RowHeight, "120");
    number(&ui, Geometry::ColumnWidth, "90.5");
    let s = ui.get_selection();
    assert_eq!((s.row_height, s.column_width), (120., 90.5));
    assert!((s.h - was.h - 120. + was.row_height).abs() < 0.01);
    assert!((s.w - was.w - 90.5 + was.column_width).abs() < 0.01);
    ui.invoke_palette_run(110);
    ui.invoke_palette_run(111);
    let s = ui.get_selection();
    assert!((s.row_height - s.h / 3.).abs() < 0.01);
    assert!((s.column_width - s.w / 3.).abs() < 0.01);
    // Each was one step.
    for _ in 0..4 {
        ui.invoke_action(Command::Undo);
    }
    let s = ui.get_selection();
    assert_eq!(
        (s.row_height, s.column_width),
        (was.row_height, was.column_width)
    );
    // What cannot be as small as asked says why, and other edits do not.
    number(&ui, Geometry::RowHeight, "3");
    assert!(ui.get_selection().row_height > 3.);
    assert_eq!(ui.get_error(), "A row can't be lower than its text needs.");
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_error(), "");
    number(&ui, Geometry::ColumnWidth, "9");
    assert_eq!(ui.get_selection().column_width, 16.);
    assert_eq!(ui.get_error(), "A column can't be narrower than 16.");
    ui.invoke_action(Command::Undo);
    // No row is 0 high.
    number(&ui, Geometry::RowHeight, "0");
    assert_ne!(ui.get_error(), "");
    assert_eq!(ui.get_selection().row_height, was.row_height);
}

#[test]
fn undo_does_not_leave_a_cell_that_is_gone() {
    let ui = window(false);
    press(&ui, &[Key::Escape.into()]);
    for _ in 0..3 {
        ui.invoke_action(Command::RowBelow);
    }
    assert_eq!(ui.get_selection().cell, "4 × 1");
    ui.invoke_action(Command::Undo);
    ui.invoke_action(Command::Undo);
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_selection().cell, "3 × 1");
    ui.invoke_action(Command::Bold);
    assert_eq!(ui.get_error(), "");
}

/// Letters that were chosen in a cell are not letters of another cell.
#[test]
fn a_change_of_the_table_ends_the_writing() {
    let ui = window(false);
    let bold = ui.get_selection().bold;
    ui.invoke_choose_part(0, 6);
    ui.invoke_action(Command::ColumnLeft);
    assert_eq!(
        (ui.get_selection().cell.as_str(), ui.get_body().as_str()),
        ("1 × 1", "")
    );
    ui.invoke_action(Command::Bold);
    assert_eq!(ui.get_error(), "");
    assert_eq!(ui.get_selection().bold, !bold);
    let s = ui.get_selection();
    ui.invoke_hit(s.left + s.w * 0.375, s.top + 5.);
    assert_eq!(ui.get_body(), "Column 1");
    assert_eq!(ui.get_selection().bold, bold);

    // Undo takes the cell away in which the letters are.
    ui.invoke_hit(s.left + 5., s.top + s.h - 5.);
    ui.invoke_action(Command::RowBelow);
    ui.invoke_text_changed("Letters".into());
    ui.invoke_flush();
    ui.invoke_choose_part(0, 7);
    ui.invoke_action(Command::Undo);
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_selection().cell, "3 × 1");
    ui.invoke_action(Command::Italic);
    assert_eq!(ui.get_error(), "");
    assert!(ui.get_selection().italic);
}

/// One merged cell is one cell, however many rows it is over.
#[test]
fn equal_heights_from_a_merged_cell_are_for_the_whole_table() {
    let row = |height: f32, merged: Merged| {
        let mut cells: Vec<_> = (0..2).map(|_| TableCell::text("Port", false)).collect();
        cells[0].merged = merged;
        TableRow {
            origin: Default::default(),
            height,
            cells,
        }
    };
    let kind = ElementKind::Table {
        style: Default::default(),
        rtl: false,
        col_widths: vec![150.; 2],
        rows: vec![
            row(60., Merged::No),
            row(60., Merged::Above),
            row(120., Merged::No),
        ],
    };
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    deck.add_element(0, Box2::new(100., 100., 300., 240.), kind)
        .unwrap();
    let ui = open(deck, false);
    ui.invoke_hit(110., 110.);
    assert_eq!(ui.get_selection().cells, 1);
    click(&ui, "Equal row heights");
    let s = ui.get_selection();
    assert_eq!((s.row_height, s.h), (80., 240.));
}

#[test]
fn table_controls_are_named_in_both_languages() {
    for rtl in [false, true] {
        let ui = window(rtl);
        ui.invoke_choose_cells(1);
        assert_eq!(ui.get_selection().cells, 3);
        click(
            &ui,
            if rtl {
                "دمج الخلايا"
            } else {
                "Merge cells"
            },
        );
        assert_eq!(ui.get_selection().cells, 1);
        click(
            &ui,
            if rtl {
                "تقسيم الخلية"
            } else {
                "Split cell"
            },
        );
        assert_eq!(ui.get_selection().cells, 3);
        click(
            &ui,
            if rtl {
                "العمود الأول"
            } else {
                "First column"
            },
        );
        assert!(ui.get_selection().first_column);
        ui.invoke_action(Command::Undo);
        assert!(!ui.get_selection().first_column);
    }
}
