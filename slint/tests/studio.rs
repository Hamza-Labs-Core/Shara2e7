// SPDX-License-Identifier: MPL-2.0
//! The studio dialogs in the window: SmartArt, combined charts, the canvas of
//! a master, crop shapes and radial gradients, in both languages and themes.
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use shara2e7_core::{
    Box2,
    edit::{DeckSession, ElementKind, Picture, ShapeKind, SlideAspect},
};
use shara2e7_slint::{Command, DiagramStudio, EditorWindow, MasterStudio, Studio, editor};
use slint::{
    Color, ComponentHandle, LogicalPosition, LogicalSize, Model, SharedString,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::time::Duration;

fn window(deck: DeckSession, rtl: bool) -> EditorWindow {
    i_slint_backend_testing::init_no_event_loop();
    let ui = editor(deck, None).unwrap();
    ui.set_ui_rtl(rtl);
    ui.window().set_size(LogicalSize::new(1440., 900.));
    ui.show().unwrap();
    ui.window()
        .dispatch_event(WindowEvent::WindowActiveChanged(true));
    settle();
    ui
}

fn blank() -> DeckSession {
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn settle() {
    mock_elapsed_time(Duration::from_millis(1));
}

fn press(ui: &EditorWindow, keys: &[SharedString]) {
    for text in keys {
        let text = text.clone();
        ui.window().dispatch_event(WindowEvent::KeyPressed { text });
    }
    for text in keys.iter().rev() {
        let text = text.clone();
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }
    settle();
}

fn visible(ui: &EditorWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, label).any(|e| e.size().width > 0.)
}

fn all_visible(ui: &EditorWindow, labels: &[&str]) {
    for label in labels {
        assert!(visible(ui, label), "{label}");
    }
}

#[test]
fn a_diagram_is_written_as_an_outline_and_put_on_the_slide() {
    let ui = window(blank(), false);
    ui.invoke_palette_run(246);
    settle();
    let studio = ui.global::<DiagramStudio>();
    assert!(studio.get_open() && studio.get_fresh() && ui.get_modal());
    assert_eq!(studio.get_rows().row_count(), 3);
    all_visible(
        &ui,
        &[
            "Hierarchy",
            "List",
            "Process",
            "Cycle",
            "Item 1",
            "Add item",
            "Add item below",
            "Delete item",
            "Move up",
            "Move down",
            "Promote",
            "Demote",
            "Undo",
            "Redo",
            "Right to left",
            "Insert",
            "Cancel",
        ],
    );
    let words = |row: usize| studio.get_rows().row_data(row).unwrap().words;
    let level = |row: usize| studio.get_rows().row_data(row).unwrap().level;
    studio.invoke_change("below".into(), 0);
    assert_eq!((studio.get_row(), level(3)), (3, 1));
    // The letters of one label are one step.
    for text in ["B", "Bo", "Board"] {
        studio.invoke_relabel(3, text.into());
    }
    assert_eq!(words(3), "Board");
    studio.invoke_change("undo".into(), 0);
    assert_eq!(words(3), "");
    studio.invoke_change("redo".into(), 0);
    assert_eq!(words(3), "Board");
    studio.invoke_change("up".into(), 3);
    assert_eq!((studio.get_row(), words(2)), (2, "Board".into()));
    studio.invoke_change("demote".into(), 2);
    assert_eq!(level(2), 2);
    studio.invoke_change("family".into(), 3);
    assert_eq!(studio.get_family(), 3);
    assert!(studio.get_status().contains("Cycle SmartArt, 4 items"));
    // What cannot be done changes nothing and says why.
    studio.invoke_change("promote".into(), 0);
    assert!(studio.get_status().contains("not possible"));
    assert_eq!(studio.get_rows().row_count(), 4);
    assert!(!ui.get_can_undo(), "the slide has changed already");

    press(&ui, &[Key::Control.into(), Key::Return.into()]);
    assert!(!studio.get_open() && ui.get_selection().smart_art);
    // Another look at it, and Escape leaves it alone.
    ui.invoke_palette_run(247);
    settle();
    assert!(studio.get_open() && !studio.get_fresh());
    assert_eq!(words(2), "Board");
    studio.invoke_change("remove".into(), 2);
    press(&ui, &[Key::Escape.into()]);
    assert!(!studio.get_open());
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_can_undo(), "the diagram is more than one step");
}

#[test]
fn the_diagram_dialog_is_arabic_from_the_right() {
    let ui = window(blank(), true);
    ui.invoke_palette_run(246);
    settle();
    let studio = ui.global::<DiagramStudio>();
    assert!(studio.get_open() && studio.get_right_to_left());
    all_visible(
        &ui,
        &[
            "هرمي",
            "قائمة",
            "خطوات",
            "دورة",
            "العنصر 1",
            "إضافة عنصر",
            "إضافة عنصر فرعي",
            "رفع المستوى",
            "خفض المستوى",
            "إدراج",
            "إلغاء",
        ],
    );
    // The outline begins at the right.
    let left = |label: &str| {
        let mut found = ElementHandle::find_by_accessible_label(&ui, label);
        found.next().unwrap().absolute_position().x
    };
    assert!(left("هرمي") > left("قائمة"));
    assert!(studio.get_status().contains("هرمي"));
}

#[test]
fn every_series_of_a_chart_has_a_type_and_an_axis() {
    let ui = window(blank(), false);
    ui.invoke_palette_run(240);
    settle();
    let series = |i: usize| ui.get_chart_series().row_data(i).unwrap();
    assert_eq!(ui.get_chart_series().row_count(), 2);
    all_visible(
        &ui,
        &[
            "Type of series 1",
            "Type of series 2",
            "Primary",
            "Secondary",
            "Add row",
            "Add series",
            "Secondary axis title",
        ],
    );
    // Lines on the second axis.
    ui.invoke_chart_set("kind".into(), 1, 3);
    assert_eq!((series(1).kind, series(1).second), (3, false));
    ui.invoke_chart_set("axis".into(), 1, 1);
    assert!(series(1).second && !series(0).second && !series(1).fixed);
    assert!(ui.get_chart_status().contains("Combination"));
    // Bars beside columns have no choice.
    ui.invoke_chart_set("kind".into(), 1, 2);
    assert!(series(1).second && series(1).fixed);
    ui.invoke_chart_set("kind".into(), 1, 3);

    ui.invoke_chart_set("add-series".into(), 0, 0);
    ui.invoke_chart_set("add-row".into(), 0, 0);
    assert_eq!(ui.get_chart_series().row_count(), 3);
    assert_eq!(ui.get_chart_rows().row_count(), 6);
    assert!(ui.get_chart_valid());
    ui.invoke_chart_set("drop-series".into(), 2, 0);
    ui.invoke_chart_set("drop-row".into(), 0, 0);
    assert_eq!(ui.get_chart_series().row_count(), 2);
    assert_eq!(ui.get_chart_rows().row_count(), 5);

    // A waterfall has totals and lines between its columns.
    ui.set_chart_type(7);
    ui.invoke_chart_change(-1, 0, "".into());
    ui.invoke_chart_set("total".into(), 3, 1);
    settle();
    let totals: Vec<bool> = ui.get_chart_totals().iter().collect();
    assert_eq!(totals, [false, false, false, true]);
    all_visible(&ui, &["Total in row 4", "Connector lines"]);
    assert!(!visible(&ui, "Type of series 1"));
    press(&ui, &[Key::Control.into(), Key::Return.into()]);
    assert!(!ui.get_chart_open() && ui.get_selection().chart);
    ui.invoke_palette_run(241);
    assert_eq!(ui.get_chart_type(), 7);
    let totals: Vec<bool> = ui.get_chart_totals().iter().collect();
    assert_eq!(totals, [false, false, false, true]);
}

#[test]
fn a_master_is_edited_on_its_own_canvas() {
    let ui = window(blank(), false);
    let studio = ui.global::<MasterStudio>();
    studio.invoke_begin(0);
    settle();
    assert!(studio.get_open() && ui.get_modal());
    let count = || studio.get_objects().row_count();
    let own = count();
    let act = |what: &str| {
        studio.invoke_action(what.into());
        settle();
    };
    act("rect");
    act("ellipse");
    assert_eq!(count(), own + 2);
    assert!(studio.get_any() && studio.get_writable() && !studio.get_can_group());
    studio.invoke_pick(own as i32, true);
    assert!(studio.get_can_group());
    act("group");
    assert!(studio.get_can_ungroup() && !studio.get_can_group());
    let last = studio.get_objects().row_data(own + 1).unwrap();
    assert!(last.grouped && last.chosen);
    studio.invoke_fit(0.1, 0.2, 0.5, 0.4);
    let near = |a: f32, b: f32| (a - b).abs() < 0.005;
    assert!(near(studio.get_left(), 0.1) && near(studio.get_top(), 0.2));
    assert!(near(studio.get_wide(), 0.5) && near(studio.get_high(), 0.4));
    act("ungroup");
    assert!(!studio.get_can_ungroup());
    act("delete");
    assert_eq!(count(), own);
    act("undo");
    assert_eq!(count(), own + 2);
    act("redo");
    assert_eq!(count(), own);

    // Text, a colour and a cell.
    act("rect");
    let plain = studio.get_fill();
    let write = |words: Option<&str>, fill: Option<&str>, cell: (i32, i32, &str)| {
        let done = studio.invoke_apply(
            words.is_some(),
            words.unwrap_or_default().into(),
            fill.is_some(),
            fill.unwrap_or_default().into(),
            cell.0,
            cell.1,
            cell.2.into(),
        );
        settle();
        done
    };
    let none = (-1, 0, "");
    assert!(write(Some("Confidential"), Some("204080"), none));
    assert_eq!(studio.get_words(), "Confidential");
    assert_eq!(studio.get_fill(), "204080");
    // Both are one step.
    act("undo");
    assert_eq!((studio.get_words(), studio.get_fill()), ("".into(), plain));
    act("redo");
    assert_eq!(studio.get_words(), "Confidential");
    assert_eq!(studio.get_fill(), "204080");
    // When one of them is not possible, neither is made, and the fields stay as they are.
    let revision = studio.get_revision();
    assert!(!write(Some("Public"), Some("blue"), none));
    assert_eq!(studio.get_words(), "Confidential");
    assert_eq!(studio.get_revision(), revision);
    assert!(studio.get_status().contains("not possible"));
    act("table");
    assert!(!studio.get_writable());
    assert!(write(None, None, (0, 1, "Total")));
    let cell = studio.get_cells().row_data(0).unwrap().row_data(1);
    assert_eq!(cell, Some("Total".into()));

    // A background, and one that is none.
    studio.invoke_pick(-1, false);
    settle();
    assert!(!studio.get_any() && visible(&ui, "Apply background"));
    studio.invoke_backdrop(2, 0, "FFFFFF".into(), "102040".into());
    assert_eq!(studio.get_status(), "Design and slides updated");
    studio.invoke_backdrop(0, 0, "blue".into(), "".into());
    assert!(studio.get_status().contains("not possible"));
    all_visible(
        &ui,
        &[
            "Insert text box",
            "Insert rectangle",
            "Insert table",
            "Insert chart",
            "Group",
            "Ungroup",
            "Design canvas",
            "Done",
        ],
    );
    press(&ui, &[Key::Escape.into()]);
    assert!(!studio.get_open() && !ui.get_modal());
    assert!(ui.get_can_undo());
}

fn middle(of: &ElementHandle) -> LogicalPosition {
    let (at, size) = (of.absolute_position(), of.size());
    LogicalPosition::new(at.x + size.width / 2., at.y + size.height / 2.)
}

/// Press at a place of the window, move the pointer and let go. It is a click when the
/// pointer does not move.
fn drag(ui: &EditorWindow, position: LogicalPosition, by: (f32, f32)) {
    let button = PointerEventButton::Left;
    let to = LogicalPosition::new(position.x + by.0, position.y + by.1);
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerMoved { position: to },
        WindowEvent::PointerReleased {
            position: to,
            button,
        },
    ] {
        ui.window().dispatch_event(event);
    }
    settle();
}

/// Click in the middle of a field, and type after what is in it, or instead of it.
fn type_in(ui: &EditorWindow, field: &str, text: &str) {
    let found = ElementHandle::find_by_accessible_label(ui, field)
        .find(|e| e.size().width > 0. && e.size().height > 0.)
        .unwrap();
    drag(ui, middle(&found), (0., 0.));
    press(ui, &[Key::Control.into(), "a".into()]);
    for letter in text.chars() {
        press(ui, &[letter.into()]);
    }
}

#[test]
fn text_and_fill_typed_before_done_are_both_applied() {
    let ui = window(blank(), false);
    let studio = ui.global::<MasterStudio>();
    studio.invoke_begin(0);
    studio.invoke_action("rect".into());
    settle();
    let at = studio.get_objects().row_count() as i32 - 1;
    let plain = studio.get_fill();
    type_in(&ui, "Object text", "Draft");
    type_in(&ui, "Fill color", "204080");
    let done = || {
        let mut buttons = ElementHandle::find_by_accessible_label(&ui, "Done");
        let button = buttons.find(|e| e.size().width > 0.).unwrap();
        button.invoke_accessible_default_action();
        settle();
    };
    done();
    assert!(!studio.get_open());
    let read = || {
        studio.invoke_begin(0);
        studio.invoke_pick(at, false);
        settle();
        (studio.get_words(), studio.get_fill())
    };
    assert_eq!(read(), ("Draft".into(), "204080".into()));
    // One step back is before both, and the shape is still there.
    studio.invoke_action("undo".into());
    assert_eq!(read(), ("".into(), plain));
    // A colour that is none keeps the panel open, with the words that were typed.
    type_in(&ui, "Object text", "Final");
    type_in(&ui, "Fill color", "nocolour");
    done();
    assert!(studio.get_open() && studio.get_status().contains("not possible"));
    assert_eq!(studio.get_words(), "");
    type_in(&ui, "Fill color", "AA3300");
    press(&ui, &[Key::Return.into()]);
    assert_eq!(studio.get_words(), "Final");
    assert_eq!(studio.get_fill(), "AA3300");
}

fn labelled(ui: &EditorWindow, label: &str) -> ElementHandle {
    ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.size().width > 0. && e.size().height > 0.)
        .unwrap()
}

#[test]
fn a_draft_that_is_not_possible_stays_with_its_object() {
    let ui = window(blank(), false);
    let studio = ui.global::<MasterStudio>();
    studio.invoke_begin(0);
    studio.invoke_action("rect".into());
    studio.invoke_fit(0.02, 0.02, 0.1, 0.1);
    studio.invoke_action("ellipse".into());
    studio.invoke_fit(0.8, 0.8, 0.15, 0.15);
    let count = studio.get_objects().row_count();
    let (rect, ellipse) = (count - 2, count - 1);
    studio.invoke_pick(-1, false);
    studio.invoke_pick(rect as i32, false);
    settle();
    let chosen = |at: usize| studio.get_objects().row_data(at).unwrap().chosen;
    assert!(chosen(rect) && !chosen(ellipse));
    type_in(&ui, "Object text", "Draft");
    type_in(&ui, "Fill color", "nocolour");
    let stays = |what: &str| {
        let value = |label: &str| labelled(&ui, label).accessible_value().unwrap();
        assert!(chosen(rect) && !chosen(ellipse), "{what}");
        assert_eq!(value("Object text"), "Draft", "{what}");
        assert_eq!(value("Fill color"), "nocolour", "{what}");
        assert_eq!((studio.get_design(), studio.get_words()), (0, "".into()));
        assert!(studio.get_status().contains("not possible"), "{what}");
    };
    // On the page: another object, a move of it, and nothing.
    let canvas = labelled(&ui, "Design canvas");
    let (at, size) = (canvas.absolute_position(), canvas.size());
    let on_page =
        |x: f32, y: f32| LogicalPosition::new(at.x + x * size.width, at.y + y * size.height);
    let left = studio.get_left();
    drag(&ui, on_page(0.875, 0.875), (0., 0.));
    stays("a click on another object");
    drag(&ui, on_page(0.875, 0.875), (-40., -20.));
    stays("a move of another object");
    assert_eq!(studio.get_left(), left);
    drag(&ui, on_page(0.005, 0.5), (0., 0.));
    stays("a click beside the objects");
    // In the list. The names can be the same, and the last one is the ellipse.
    let name = studio.get_objects().row_data(ellipse).unwrap().name;
    let press_last = || {
        let rows = ElementHandle::find_by_accessible_label(&ui, &name);
        let rows = rows.filter(|e| e.accessible_checkable() == Some(true));
        let rows: Vec<_> = rows.collect();
        rows.last().unwrap().invoke_accessible_default_action();
        settle();
    };
    press_last();
    stays("the list");
    // Another layout.
    let designs = || labelled(&ui, "Master or layout");
    let shown = designs().accessible_value();
    let next_design = || {
        drag(&ui, middle(&designs()), (0., 0.));
        press(&ui, &[Key::DownArrow.into()]);
        press(&ui, &[Key::Return.into()]);
    };
    next_design();
    stays("another layout");
    assert_eq!(designs().accessible_value(), shown);

    // With a colour that is one, all of them go on, and nothing is lost.
    type_in(&ui, "Fill color", "204080");
    press_last();
    assert!(!chosen(rect) && chosen(ellipse));
    next_design();
    assert_eq!(studio.get_design(), 1);
    assert_ne!(designs().accessible_value(), shown);
    studio.invoke_begin(0);
    studio.invoke_pick(rect as i32, false);
    assert_eq!(studio.get_words(), "Draft");
    assert_eq!(studio.get_fill(), "204080");
}

#[test]
fn a_table_cell_that_could_not_be_written_is_tried_again() {
    let ui = window(blank(), false);
    let studio = ui.global::<MasterStudio>();
    studio.invoke_begin(0);
    studio.invoke_action("table".into());
    settle();
    let table = studio.get_objects().row_count() as i32 - 1;
    type_in(&ui, "Row 1, column 2", "Total");
    let done = || {
        labelled(&ui, "Done").invoke_accessible_default_action();
        settle();
    };
    // Nothing can be written for now.
    ui.set_read_only(true);
    done();
    assert!(studio.get_open());
    ui.set_read_only(false);
    done();
    assert!(!studio.get_open());
    studio.invoke_begin(0);
    studio.invoke_pick(table, false);
    let cell = studio.get_cells().row_data(0).unwrap().row_data(1);
    assert_eq!(cell, Some("Total".into()));
}

#[test]
fn letters_in_another_cell_do_not_replace_those_that_wait() {
    let ui = window(blank(), false);
    let studio = ui.global::<MasterStudio>();
    studio.invoke_begin(0);
    studio.invoke_action("table".into());
    settle();
    let table = studio.get_objects().row_count() as i32 - 1;
    let (first, second) = ("Row 2, column 2", "Row 3, column 1");
    let value = |label: &str| labelled(&ui, label).accessible_value().unwrap();
    let plain = value(second);
    type_in(&ui, first, "Total");
    // The first cell cannot be applied when the caret leaves it.
    ui.set_read_only(true);
    type_in(&ui, second, "Lost");
    assert_eq!(value(first), "Total");
    assert_eq!(value(second), plain);
    // Now it can, and the letters of the second cell are all there as well.
    ui.set_read_only(false);
    type_in(&ui, second, "Kept");
    assert_eq!(value(first), "Total");
    assert_eq!(value(second), "Kept");
    labelled(&ui, "Done").invoke_accessible_default_action();
    settle();
    assert!(!studio.get_open());
    studio.invoke_begin(0);
    studio.invoke_pick(table, false);
    let cell = |row: usize, column: usize| {
        let row = studio.get_cells().row_data(row).unwrap();
        row.row_data(column).unwrap()
    };
    assert_eq!(cell(1, 1), "Total");
    assert_eq!(cell(2, 0), "Kept");
}

#[test]
fn a_cell_given_up_with_escape_is_not_there_the_next_time() {
    let ui = window(blank(), false);
    let studio = ui.global::<MasterStudio>();
    studio.invoke_begin(0);
    studio.invoke_action("table".into());
    settle();
    let table = studio.get_objects().row_count() as i32 - 1;
    let cell = || {
        let row = studio.get_cells().row_data(1).unwrap();
        row.row_data(1).unwrap()
    };
    let plain = cell();
    // Once while it could be applied, and once after it could not.
    for refused in [false, true] {
        type_in(&ui, "Row 2, column 2", "Gone");
        if refused {
            ui.set_read_only(true);
            type_in(&ui, "Row 3, column 1", "x");
            ui.set_read_only(false);
        }
        press(&ui, &[Key::Escape.into()]);
        assert!(!studio.get_open());
        assert!(!studio.get_status().contains("not possible"));
        studio.invoke_begin(0);
        studio.invoke_pick(table, false);
        settle();
        assert_eq!(cell(), plain, "refused: {refused}");
    }
    // The keys of undo and redo are those of the canvas again.
    studio.invoke_action("rect".into());
    settle();
    let count = || studio.get_objects().row_count() as i32;
    assert_eq!(count(), table + 2);
    press(&ui, &[Key::Control.into(), "z".into()]);
    assert_eq!(count(), table + 1);
    press(&ui, &[Key::Control.into(), "y".into()]);
    assert_eq!(count(), table + 2);
    // Words for a shape take no cell along.
    studio.invoke_pick(-1, false);
    studio.invoke_pick(table + 1, false);
    settle();
    type_in(&ui, "Object text", "Words");
    labelled(&ui, "Done").invoke_accessible_default_action();
    settle();
    assert!(!studio.get_open());
    studio.invoke_begin(0);
    studio.invoke_pick(table + 1, false);
    assert_eq!(studio.get_words(), "Words");
    studio.invoke_pick(-1, false);
    studio.invoke_pick(table, false);
    assert_eq!(cell(), plain);
}

#[test]
fn hidden_fields_of_the_master_canvas_take_no_letters() {
    let ui = window(blank(), false);
    let studio = ui.global::<MasterStudio>();
    studio.invoke_begin(0);
    studio.invoke_action("table".into());
    settle();
    assert!(studio.get_any() && !studio.get_writable());
    let count = studio.get_objects().row_count();
    // Around the whole panel and further: no letter goes into a field that is not there.
    for _ in 0..60 {
        press(&ui, &[Key::Tab.into()]);
        press(&ui, &["x".into()]);
    }
    for field in ["Object text", "Fill color"] {
        let fields = ElementHandle::find_by_accessible_label(&ui, field);
        for value in fields.filter_map(|e| e.accessible_value()) {
            assert!(!value.contains('x'), "{field}: {value}");
        }
    }
    assert_eq!(studio.get_objects().row_count(), count);
}

#[test]
fn a_chart_is_put_on_a_master() {
    let ui = window(blank(), false);
    let studio = ui.global::<MasterStudio>();
    studio.invoke_begin(0);
    settle();
    let own = studio.get_objects().row_count();
    let button = ElementHandle::find_by_accessible_label(&ui, "Insert chart")
        .find(|e| e.size().width > 0.)
        .unwrap();
    button.invoke_accessible_default_action();
    settle();
    assert!(ui.get_chart_open());
    press(&ui, &[Key::Control.into(), Key::Return.into()]);
    assert!(!ui.get_chart_open() && studio.get_open());
    assert_eq!(studio.get_objects().row_count(), own + 1);
    assert!(studio.get_chart() && visible(&ui, "Edit Chart Data"));
}

#[test]
fn pictures_have_twelve_crop_shapes() {
    let mut deck = blank();
    let pixels = [200, 80, 40, 255].repeat(64);
    deck.insert_picture(0, Picture::from_rgba(8, 8, pixels).unwrap())
        .unwrap();
    let ui = window(deck, false);
    ui.invoke_select_all();
    assert_eq!(ui.get_selection().mask, 0);
    for shape in (0..12).rev() {
        ui.invoke_crop_to_shape(shape);
        assert_eq!(ui.get_selection().mask, shape);
        assert_eq!(ui.get_selection().oval, shape == 2);
    }
    ui.invoke_crop_to_shape(11);
    for wrong in [-1, 12] {
        ui.invoke_crop_to_shape(wrong);
        assert_eq!(ui.get_selection().mask, 11);
        assert!(!ui.get_error().is_empty());
    }
    ui.invoke_action(Command::Undo);
    assert_eq!(ui.get_selection().mask, 0);
}

#[test]
fn a_click_beside_a_cropped_picture_reaches_what_is_behind() {
    let mut deck = blank();
    let place = Box2::new(200., 100., 300., 300.);
    let behind = ElementKind::Shape {
        shape: ShapeKind::Rect,
        fill: Some([30, 60, 90, 255]),
        stroke: None,
        paragraphs: vec![],
    };
    deck.add_element(0, place, behind).unwrap();
    let pixels = [200, 80, 40, 255].repeat(64);
    let picture = Picture::from_rgba(8, 8, pixels).unwrap();
    let id = deck.insert_picture(0, picture).unwrap();
    deck.fit_elements(0, &[id], place).unwrap();
    let ui = window(deck, false);
    let chosen = |x: f32, y: f32| {
        ui.invoke_hit(2., 530.);
        ui.invoke_hit(x, y);
        let s = ui.get_selection();
        (s.active, s.shape)
    };
    assert_eq!(chosen(204., 104.), (true, false), "the whole picture");
    for shape in [2, 3, 4, 8, 11] {
        assert_eq!(chosen(350., 240.), (true, false), "{shape}");
        ui.invoke_crop_to_shape(shape);
        assert_eq!(chosen(204., 104.), (true, true), "{shape}");
        assert_eq!(chosen(350., 240.), (true, false), "{shape}");
    }
}

#[test]
fn a_radial_gradient_takes_its_place_and_its_colours() {
    let ui = window(blank(), false);
    ui.invoke_action(Command::Rectangle);
    let paint = |choice: i32, first: &str, others: &str| {
        ui.invoke_decorate(
            "radial".into(),
            choice,
            first.into(),
            others.into(),
            "".into(),
        );
        ui.get_error().is_empty()
    };
    // From the bottom right corner, in rectangles, with a colour between.
    assert!(paint(9, "#FFFFFF", "#FFAA00;#102040"));
    assert!(paint(0, "#FFFFFF", "#102040"));
    assert!(!paint(15, "#FFFFFF", "#102040"), "there are 15 ways");
    assert!(!paint(0, "#FFFFFF", ""), "one colour is no gradient");
    assert!(!paint(0, "#FFFFFF", "blue"));
    // The same for the page.
    ui.invoke_edit_background(
        "radial".into(),
        1,
        "#FFFFFF".into(),
        "#102040".into(),
        "".into(),
    );
    assert_eq!(ui.get_error(), "Slide background changed");
}

/// How far apart two colours are for the eye, from 1 to 21.
fn contrast(a: Color, b: Color) -> f32 {
    let light = |c: Color| {
        let part = |v: u8| {
            let v = f32::from(v) / 255.;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * part(c.red()) + 0.7152 * part(c.green()) + 0.0722 * part(c.blue())
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[test]
fn words_in_the_studio_can_be_read_in_both_themes() {
    let ui = window(blank(), false);
    for dark in [false, true] {
        ui.set_dark(dark);
        settle();
        let s = ui.global::<Studio>();
        let grounds = [
            ("panel", s.get_panel()),
            ("canvas", s.get_canvas()),
            ("well", s.get_well()),
            ("hover", s.get_hover()),
            ("chosen", s.get_chosen_tint()),
        ];
        for (ground, back) in grounds {
            for (word, ink) in [("ink", s.get_ink()), ("label", s.get_label())] {
                let found = contrast(ink, back);
                assert!(found >= 4.5, "{word} on {ground}: {found}, dark: {dark}");
            }
        }
        let found = contrast(s.get_accent_ink(), s.get_accent());
        assert!(found >= 4.5, "accent: {found}");
        for (ground, back) in [("panel", s.get_panel()), ("well", s.get_well())] {
            let found = contrast(s.get_danger(), back);
            assert!(found >= 4.5, "danger on {ground}: {found}, dark: {dark}");
        }
    }
}
