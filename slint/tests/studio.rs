// SPDX-License-Identifier: MPL-2.0
//! The studio dialogs in the window: SmartArt, combined charts, the canvas of
//! a master, crop shapes and radial gradients, in both languages and themes.
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use shara2e7_core::edit::{DeckSession, Picture, SlideAspect};
use shara2e7_slint::{Command, DiagramStudio, EditorWindow, MasterStudio, Studio, editor};
use slint::{
    Color, ComponentHandle, LogicalSize, Model, SharedString,
    platform::{Key, WindowEvent},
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
    studio.invoke_write("Confidential".into());
    studio.invoke_paint("204080".into());
    assert_eq!(studio.get_words(), "Confidential");
    assert_eq!(studio.get_fill(), "204080");
    act("table");
    studio.invoke_write_cell(0, 1, "Total".into());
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
    assert!(ui.get_error().is_empty());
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
