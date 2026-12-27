// SPDX-License-Identifier: MPL-2.0
//! Text in a table is formatted with the controls for any other text: a cell,
//! a row, a column, some cells or all of them.
use i_slint_backend_testing::ElementHandle;
use shara2e7_core::{
    Box2,
    edit::{DeckSession, ElementKind, Merged, SlideAspect, TableCell, TableRow},
};
use shara2e7_slint::{Command, EditorWindow, Paint, TextFormat, editor};
use slint::{
    Color, ComponentHandle, Global, LogicalSize, SharedString,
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

/// The middle of a cell of the new table, on the slide.
fn at(ui: &EditorWindow, row: usize, col: usize) -> (f32, f32) {
    let s = ui.get_selection();
    let part = |i: usize, size: f32| (i as f32 + 0.5) * size / 3.;
    (s.left + part(col, s.w), s.top + part(row, s.h))
}

fn choose(ui: &EditorWindow, row: usize, col: usize) {
    let (x, y) = at(ui, row, col);
    ui.invoke_hit(x, y);
}

#[test]
fn one_cell_gets_every_setting() {
    let ui = window(false);
    click(&ui, "Bold");
    click(&ui, "Italic");
    click(&ui, "Strikethrough");
    click(&ui, "Align center");
    let apply = |kind: &str, value: &str| {
        let format = TextFormat::get(&ui);
        assert_eq!(format.invoke_apply(kind.into(), value.into()), "");
    };
    apply("size", "21.5");
    apply("latin", "Marsa Nonesuch");
    apply("ink", "#102030");
    ui.invoke_paint(Paint::Highlight, Color::from_rgb_u8(255, 255, 0));
    let s = ui.get_selection();
    assert!(s.bold && s.italic && s.strike);
    assert_eq!((s.alignment, s.size), (1, 21.5));
    assert_eq!(s.latin_font, "Marsa Nonesuch");
    assert_eq!(s.ink, Color::from_rgb_u8(0x10, 0x20, 0x30));
    assert_eq!(s.highlight, Color::from_rgb_u8(255, 255, 0));
    assert_eq!(ui.get_error(), "");
    // The cell beside it is as it was.
    choose(&ui, 0, 1);
    let s = ui.get_selection();
    assert_eq!(s.cell, "1 × 2");
    assert!(!s.bold && !s.strike && s.size != 21.5);
}

#[test]
fn a_row_a_column_and_the_whole_table() {
    let ui = window(false);
    let bold = |row, col| {
        choose(&ui, row, col);
        ui.get_selection().bold
    };
    choose(&ui, 1, 1);
    click(&ui, "Whole row");
    let s = ui.get_selection();
    assert_eq!((s.cells, s.cells_are), (3, 1));
    assert_eq!(s.cell, "2 × 1 – 2 × 3");
    assert!((s.cells_w - s.w).abs() < 0.1);
    press(&ui, &[Key::Control.into(), "b".into()]);
    // The cells stay chosen, and one step takes it back.
    assert_eq!(ui.get_selection().cells, 3);
    assert!(bold(1, 0) && bold(1, 2) && !bold(0, 0) && !bold(2, 1));
    ui.invoke_action(Command::Undo);
    assert!(!bold(1, 0) && !bold(1, 2));

    choose(&ui, 1, 1);
    click(&ui, "Whole column");
    assert_eq!(ui.get_selection().cell, "1 × 2 – 3 × 2");
    click(&ui, "Bold");
    assert!(bold(0, 1) && bold(2, 1) && !bold(1, 0));
    ui.invoke_action(Command::Undo);

    ui.invoke_palette_run(86);
    assert_eq!(ui.get_selection().cells, 9);
    click(&ui, "Bold");
    assert!(bold(0, 0) && bold(2, 2));
    click(&ui, "Whole row");
    click(&ui, "This cell");
    assert_eq!(ui.get_selection().cells, 1);
}

/// What the frame is around is what gets the setting: a merged cell that
/// reaches out of a column takes the cells above and below it along.
#[test]
fn the_frame_is_around_all_that_is_formatted() {
    let mut rows = vec![];
    for row in 0..3 {
        let mut cells: Vec<_> = (0..3).map(|_| TableCell::text("Port", false)).collect();
        if row == 1 {
            cells[1] = TableCell::text("", false);
            cells[1].merged = Merged::Before;
        }
        rows.push(TableRow {
            origin: Default::default(),
            height: 40.,
            cells,
        });
    }
    let kind = ElementKind::Table {
        style: Default::default(),
        rtl: false,
        col_widths: vec![100.; 3],
        rows,
    };
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    deck.add_element(0, Box2::new(100., 100., 300., 120.), kind)
        .unwrap();
    let ui = open(deck, false);
    let choose = |row: usize, col: usize| {
        ui.invoke_hit(150. + 100. * col as f32, 120. + 40. * row as f32);
    };
    choose(0, 1);
    click(&ui, "Whole column");
    let s = ui.get_selection();
    assert_eq!((s.cells, s.cell.as_str()), (5, "1 × 1 – 3 × 2"));
    assert_eq!((s.cells_left, s.cells_top), (0., 0.));
    assert_eq!((s.cells_w, s.cells_h), (200., 120.));
    click(&ui, "Italic");
    for row in 0..3 {
        for col in 0..3 {
            choose(row, col);
            assert_eq!(ui.get_selection().italic, col < 2, "{row} {col}");
        }
    }
    // A column that no merged cell reaches into stays one column.
    choose(1, 2);
    click(&ui, "Whole column");
    let s = ui.get_selection();
    assert_eq!((s.cells, s.cells_left, s.cells_w), (3, 200., 100.));
}

#[test]
fn shift_reaches_to_another_cell() {
    let ui = window(false);
    let (x, y) = at(&ui, 1, 1);
    ui.invoke_hit_also(x, y);
    let s = ui.get_selection();
    assert_eq!((s.cells, s.cell.as_str()), (4, "1 × 1 – 2 × 2"));
    click(&ui, "Italic");
    for (row, col, yes) in [(0, 0, true), (1, 1, true), (2, 2, false), (0, 2, false)] {
        choose(&ui, row, col);
        assert_eq!(ui.get_selection().italic, yes, "{row} {col}");
    }
}

#[test]
fn alt_and_arrows_go_to_other_cells() {
    for rtl in [false, true] {
        let ui = window(rtl);
        press(&ui, &[Key::Escape.into()]);
        ui.invoke_sweep(0., 0., 5000., 5000., false);
        let alt = |key: Key| press(&ui, &[Key::Alt.into(), key.into()]);
        let place = ui.get_selection().left;
        alt(Key::DownArrow);
        alt(if rtl { Key::LeftArrow } else { Key::RightArrow });
        assert_eq!(ui.get_selection().cell, "2 × 2", "{rtl}");
        alt(Key::UpArrow);
        // At the edge it stays.
        alt(Key::UpArrow);
        assert_eq!(ui.get_selection().cell, "1 × 2", "{rtl}");
        assert_eq!(ui.get_selection().left, place);
    }
}

#[test]
fn a_table_among_other_objects_is_formatted_whole() {
    let ui = window(false);
    ui.invoke_action(Command::TextBox);
    ui.invoke_select_all();
    let s = ui.get_selection();
    assert!(s.several && s.shape && s.table);
    let was = s.underline;
    click(&ui, "Underline");
    ui.invoke_hit(-50., -50.);
    // Below the text box, which is over the middle of the table.
    press(&ui, &[Key::Tab.into()]);
    assert!(ui.get_selection().table);
    assert_eq!(ui.get_selection().underline, !was);
    press(&ui, &[Key::Alt.into(), Key::DownArrow.into()]);
    assert_eq!(ui.get_selection().underline, !was);
}
