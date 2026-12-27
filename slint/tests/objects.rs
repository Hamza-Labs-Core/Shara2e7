// SPDX-License-Identifier: MPL-2.0
//! Several objects and slides in the window, with the pointer, the keyboard
//! and a clipboard that belongs to the test.
use i_slint_backend_testing::ElementHandle;
use shara2e7_core::{
    Box2,
    edit::{Copied, DeckSession, ElementKind, SlideAspect, TableCell, TableRow},
};
use shara2e7_slint::{
    Command, EditorWindow, Geometry, Paint,
    clipboard::{Clipboard, Pasted},
    editor_with_clipboard,
};
use slint::{
    Color, ComponentHandle, LogicalPosition, Model, PhysicalSize, SharedString,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::{cell::RefCell, rc::Rc, time::Duration};

#[derive(Clone, Default)]
struct Memory(Rc<RefCell<Pasted>>);
impl Clipboard for Memory {
    fn read(&mut self) -> anyhow::Result<Pasted> {
        Ok(self.0.borrow().clone())
    }
    fn write(&mut self, copied: &Copied) -> anyhow::Result<()> {
        *self.0.borrow_mut() = Pasted::Objects(copied.html.clone());
        Ok(())
    }
}

fn window(clipboard: &Memory) -> EditorWindow {
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    open(deck, clipboard)
}

fn open(deck: DeckSession, clipboard: &Memory) -> EditorWindow {
    // A thread has one backend for all its windows.
    thread_local!(static READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let ui = editor_with_clipboard(deck, None, Box::new(clipboard.clone())).unwrap();
    ui.set_ui_rtl(false);
    ui.show().unwrap();
    ui.window().set_size(PhysicalSize::new(1440, 840));
    ui.invoke_focus_canvas();
    ui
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
}

fn ctrl(ui: &EditorWindow, key: &str) {
    press(ui, &[Key::Control.into(), key.into()]);
}

/// The slide is at 1:1 scale, beside the slides pane.
fn drag(ui: &EditorWindow, x: f32, y: f32, dx: f32, dy: f32) {
    let start = LogicalPosition::new(352. + x, 149. + y);
    let end = LogicalPosition::new(start.x + dx, start.y + dy);
    let button = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position: start },
        WindowEvent::PointerPressed {
            position: start,
            button,
        },
        WindowEvent::PointerMoved { position: end },
        WindowEvent::PointerReleased {
            position: end,
            button,
        },
    ] {
        ui.window().dispatch_event(event);
    }
    // Two clicks in one place are not a double click.
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(1));
}

fn click(ui: &EditorWindow, x: f32, y: f32) {
    drag(ui, x, y, 0., 0.);
}

fn shift_click(ui: &EditorWindow, x: f32, y: f32) {
    let shift: SharedString = Key::Shift.into();
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: shift.clone(),
    });
    click(ui, x, y);
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: shift });
}

fn near(a: f32, b: f32) {
    assert!((a - b).abs() < 0.6, "{a} is not {b}");
}

/// Three shapes in a row, each 100 by 60 at the top 100: left 100, 300, 600.
fn three(ui: &EditorWindow) {
    for x in [100., 300., 600.] {
        ui.invoke_action(Command::Rectangle);
        ui.invoke_bounds(x, 100., 100., 60.);
    }
    ui.set_inspector_open(false);
    ui.invoke_hit(2., 2.);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(1));
}

#[test]
fn choosing_with_the_pointer() {
    let ui = window(&Memory::default());
    three(&ui);
    // A box around the first two.
    drag(&ui, 80., 80., 340., 100.);
    let s = ui.get_selection();
    assert!(s.several && s.groupable && !s.grouped);
    assert_eq!(s.objects, 2);
    assert_eq!((s.left, s.w), (100., 300.));
    shift_click(&ui, 650., 130.);
    assert_eq!(ui.get_selection().objects, 3);
    shift_click(&ui, 150., 130.);
    let s = ui.get_selection();
    assert_eq!((s.objects, s.left), (2, 300.));
    // A drag on one of them takes both along; a click leaves that one.
    drag(&ui, 350., 130., 7., 200.);
    let s = ui.get_selection();
    assert_eq!(s.objects, 2);
    near(s.top, 300.);
    click(&ui, 350., 330.);
    let s = ui.get_selection();
    assert!(s.active && !s.several && s.shape && s.writable);
    click(&ui, 900., 500.);
    assert!(!ui.get_selection().active);
    // What the guides pulled is undone in one step with the drag.
    ui.invoke_action(Command::Undo);
    ui.invoke_hit(350., 130.);
    assert_eq!(ui.get_selection().top, 100.);
}

#[test]
fn guides_pull_a_dragged_object_to_the_others() {
    let ui = window(&Memory::default());
    three(&ui);
    // Four pixels short of the line of the first object's left edge.
    drag(&ui, 350., 130., -196., 150.);
    let s = ui.get_selection();
    assert_eq!(s.left, 100., "it stands under the first one");
    // Alt moves freely.
    let alt: SharedString = Key::Alt.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: alt.clone() });
    drag(&ui, 150., s.top + 30., 4., 100.);
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: alt });
    near(ui.get_selection().left, 104.);
}

#[test]
fn guides_pull_the_side_that_is_dragged() {
    let ui = window(&Memory::default());
    three(&ui);
    // The right side, four pixels short of the left edge of the third one.
    click(&ui, 350., 130.);
    drag(&ui, 400., 130., 196., 0.);
    let s = ui.get_selection();
    assert_eq!((s.left, s.w, s.h), (300., 300., 60.));
    // The left side of it, near the width of the others.
    ui.invoke_action(Command::Undo);
    ui.invoke_bounds(300., 300., 140., 60.);
    drag(&ui, 300., 330., 37., 0.);
    let s = ui.get_selection();
    assert_eq!((s.left, s.w), (340., 100.), "the right side stays");
}

#[test]
fn objects_are_mirrored_and_get_one_size() {
    let ui = window(&Memory::default());
    three(&ui);
    assert!(!ui.get_selection().flippable);
    click(&ui, 650., 130.);
    ui.invoke_bounds(600., 100., 150., 90.);
    assert!(ui.get_selection().flippable);
    ui.invoke_action(Command::FlipAcross);
    assert!(ui.get_can_undo() && ui.get_error().is_empty());
    // The one that was chosen first gives its size, wherever it is.
    shift_click(&ui, 150., 130.);
    shift_click(&ui, 350., 130.);
    ui.invoke_action(Command::SameSize);
    for (x, left) in [(150., 100.), (350., 300.), (650., 600.)] {
        ui.invoke_hit(900., 500.);
        ui.invoke_hit(x, 130.);
        let s = ui.get_selection();
        assert_eq!((s.left, s.top, s.w, s.h), (left, 100., 150., 90.));
    }
    ui.invoke_hit(900., 500.);
    ui.invoke_action(Command::TextBox);
    assert!(ui.get_selection().flippable);
    let offered = |ui: &EditorWindow, id: i32| {
        let items = ui.invoke_fitting_commands(ui.get_palette(), ui.get_selection());
        items.iter().any(|item| item.id == id)
    };
    assert!(offered(&ui, 130) && !offered(&ui, 134));
    ui.invoke_action(Command::Table);
    assert!(!ui.get_selection().flippable);
    assert!(!offered(&ui, 130) && offered(&ui, 24));
}

/// Where the guides are, the upright ones first.
fn guides(ui: &EditorWindow) -> Vec<(bool, f32)> {
    let mut guides: Vec<_> = ui.get_guides().iter().map(|g| (g.upright, g.at)).collect();
    guides.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.total_cmp(&b.1)));
    guides
}

#[test]
fn guides_of_the_user_with_the_pointer_and_the_keyboard() {
    let ui = window(&Memory::default());
    three(&ui);
    let f9 = || press(&ui, &[Key::Alt.into(), Key::F9.into()]);
    f9();
    assert!(ui.get_guides_shown() && ui.get_dirty());
    // A step of its own, not one with the last move.
    ctrl(&ui, "z");
    assert!(guides(&ui).is_empty());
    ui.invoke_hit(150., 130.);
    assert_eq!(ui.get_selection().left, 100.);
    ctrl(&ui, "y");
    assert_eq!(guides(&ui), [(true, 480.), (false, 270.)]);
    // They pull the objects that are dragged.
    drag(&ui, 150., 130., 0., 144.);
    assert_eq!(ui.get_selection().top, 240., "its middle is on the guide");
    drag(&ui, 150., 270., 0., 26.);
    assert_eq!(ui.get_selection().top, 270., "its top is on the guide");
    // A guide is dragged where no object is, onto a whole number.
    drag(&ui, 480., 400., 60.4, 30.);
    assert_eq!(guides(&ui), [(true, 540.), (false, 270.)]);
    // Now it has the keyboard.
    press(&ui, &[Key::RightArrow.into()]);
    ctrl(&ui, &SharedString::from(Key::LeftArrow));
    assert_eq!(guides(&ui)[0], (true, 547.));
    press(&ui, &[Key::Tab.into()]);
    press(&ui, &[Key::DownArrow.into()]);
    assert_eq!(guides(&ui), [(true, 547.), (false, 278.)]);
    press(&ui, &[Key::Delete.into()]);
    assert_eq!(guides(&ui), [(true, 547.)]);
    ctrl(&ui, "z");
    assert_eq!(guides(&ui), [(true, 547.), (false, 278.)]);
    ctrl(&ui, "y");
    assert_eq!(guides(&ui), [(true, 547.)]);
    ctrl(&ui, "z");
    assert_eq!(guides(&ui), [(true, 547.), (false, 278.)]);
    // The third one has the keyboard when an undo takes it away.
    ui.invoke_palette_run(136);
    ctrl(&ui, "z");
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    press(&ui, &[Key::DownArrow.into()]);
    assert_eq!(ui.get_error(), "");
    ctrl(&ui, "z");
    assert_eq!(guides(&ui), [(true, 547.), (false, 278.)]);
    // Escape ends a drag before the button does.
    let at = |x: f32| LogicalPosition::new(352. + x, 549.);
    let button = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position: at(547.) },
        WindowEvent::PointerPressed {
            position: at(547.),
            button,
        },
        WindowEvent::PointerMoved { position: at(700.) },
    ] {
        ui.window().dispatch_event(event);
    }
    press(&ui, &[Key::Escape.into()]);
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: at(700.),
        button,
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(1));
    assert_eq!(guides(&ui), [(true, 547.), (false, 278.)]);
    // Off the slide, a guide goes.
    drag(&ui, 547., 400., 440., 0.);
    assert_eq!(guides(&ui), [(false, 278.)]);
    f9();
    assert!(!ui.get_guides_shown());
    assert_eq!(guides(&ui).len(), 1, "hidden, not gone");
    // Escape gives the keys back to the slide.
    ui.invoke_palette_run(136);
    assert!(ui.get_guides_shown());
    assert_eq!(guides(&ui)[0], (true, 480.));
    press(&ui, &[Key::Escape.into()]);
    ui.invoke_action(Command::Blank);
    press(&ui, &[Key::Home.into()]);
    assert_eq!(ui.get_current(), 0);
}

#[test]
fn a_guide_comes_out_of_the_ruler() {
    let ui = window(&Memory::default());
    let (alt, shift) = (Key::Alt.into(), Key::Shift.into());
    press(&ui, &[alt, shift, Key::F9.into()]);
    assert!(ui.get_ruler());
    // The slides pane is 224 wide.
    let (left, top) = (224., ui.get_workspace_y() + 46.);
    // From the ruler above to 200 below the top of the slide.
    let from = top + 10. - 149.;
    drag(&ui, 300., from, 0., 200.3 - from);
    assert_eq!(guides(&ui), [(false, 200.)]);
    let from = left + 10. - 352.;
    drag(&ui, from, 300., 120.2 - from, 0.);
    assert_eq!(guides(&ui), [(true, 120.), (false, 200.)]);
    // Let go beside the slide, there is none.
    drag(&ui, from, 300., 40., 0.);
    assert_eq!(guides(&ui).len(), 2);
    assert!(ui.get_guides_shown());
}

#[test]
fn a_group_is_one_object_until_a_second_click() {
    let ui = window(&Memory::default());
    three(&ui);
    ctrl(&ui, "a");
    assert_eq!(ui.get_selection().objects, 3);
    ctrl(&ui, "g");
    let s = ui.get_selection();
    assert!(s.grouped && !s.groupable && s.several);
    assert_eq!(s.objects, 1);
    click(&ui, 900., 500.);
    click(&ui, 150., 130.);
    assert_eq!(ui.get_selection().w, 600., "the whole group");
    click(&ui, 150., 130.);
    let s = ui.get_selection();
    assert_eq!((s.w, s.several), (100., false), "the object in it");
    // Another object of the group, now that the group is open.
    click(&ui, 350., 130.);
    assert_eq!(ui.get_selection().left, 300.);
    click(&ui, 900., 500.);
    click(&ui, 150., 130.);
    press(&ui, &[Key::Control.into(), Key::Shift.into(), "G".into()]);
    let s = ui.get_selection();
    assert_eq!((s.objects, s.grouped), (3, false));
    ui.invoke_action(Command::Undo);
    assert!(ui.get_selection().grouped);
}

#[test]
fn tools_work_on_all_chosen_objects() {
    let ui = window(&Memory::default());
    three(&ui);
    ctrl(&ui, "a");
    ui.invoke_paint(Paint::Fill, Color::from_rgb_u8(10, 20, 30));
    ui.invoke_action(Command::Bold);
    ui.invoke_action(Command::ObjectBottom);
    ui.invoke_action(Command::SpreadAcross);
    for x in [150., 400., 650.] {
        ui.invoke_hit(2., 2.);
        ui.invoke_hit(x, 130.);
        let s = ui.get_selection();
        assert!(s.active && s.bold, "{x}");
        assert_eq!(s.fill, Color::from_rgb_u8(10, 20, 30));
    }
    // The middle one now has the same gap on both sides.
    ui.invoke_hit(400., 130.);
    assert_eq!(ui.get_selection().left, 350.);
    ctrl(&ui, "a");
    let ticket = ui.invoke_draft(Geometry::Width, "1200".into());
    ui.invoke_finish(ticket);
    assert_eq!(ui.get_selection().w, 1200.);
    press(&ui, &[Key::DownArrow.into()]);
    assert_eq!(ui.get_selection().top, 108.);
    press(&ui, &[Key::Delete.into()]);
    assert!(!ui.get_selection().active);
    ctrl(&ui, "a");
    assert!(!ui.get_selection().active, "nothing is left");
    ui.invoke_action(Command::Undo);
    ctrl(&ui, "a");
    assert_eq!(ui.get_selection().objects, 3);
    // To the slide instead of to each other.
    ui.set_align_to_slide(true);
    ui.invoke_action(Command::ObjectTop);
    assert_eq!(ui.get_selection().top, 0.);
}

#[test]
fn objects_go_from_window_to_window() {
    let clipboard = Memory::default();
    let ui = window(&clipboard);
    three(&ui);
    drag(&ui, 80., 80., 340., 100.);
    ctrl(&ui, "c");
    let other = window(&clipboard);
    ctrl(&other, "v");
    let s = other.get_selection();
    assert_eq!((s.objects, s.left, s.top), (2, 100., 100.));
    ctrl(&other, "v");
    let s = other.get_selection();
    assert_eq!((s.left, s.top), (116., 116.), "beside the first ones");
    ctrl(&other, "d");
    assert_eq!(other.get_selection().left, 132.);
    ctrl(&ui, "x");
    assert!(!ui.get_selection().active);
    ctrl(&ui, "a");
    assert_eq!(ui.get_selection().left, 600., "one is left");
    // In the design of the slide: the same colour as the shape there.
    ui.invoke_paint(Paint::Fill, Color::from_rgb_u8(200, 0, 0));
    press(&ui, &[Key::Control.into(), Key::Shift.into(), "V".into()]);
    let s = ui.get_selection();
    assert_eq!(s.objects, 2);
    assert_eq!(s.fill, Color::from_rgb_u8(200, 0, 0));
}

#[test]
fn slides_are_copied_when_no_object_is_chosen() {
    let clipboard = Memory::default();
    let ui = window(&clipboard);
    for notes in ["one", "two", "three"] {
        ui.invoke_notes_changed(notes.into());
        if notes != "three" {
            ui.invoke_action(Command::Blank);
        }
    }
    let notes = |ui: &EditorWindow| {
        let shown = ui.get_current();
        let all: Vec<_> = (0..ui.get_count())
            .map(|i| {
                ui.invoke_navigate(i);
                ui.get_notes().to_string()
            })
            .collect();
        ui.invoke_navigate(shown);
        all
    };
    ui.invoke_navigate(0);
    ui.invoke_mark(1, true);
    assert!(ui.invoke_marked(0) && ui.invoke_marked(1) && !ui.invoke_marked(2));
    ctrl(&ui, "x");
    assert_eq!(notes(&ui), ["three"]);
    ctrl(&ui, "v");
    assert_eq!(notes(&ui), ["three", "one", "two"]);
    ui.invoke_navigate(0);
    ui.invoke_mark(2, false);
    assert!(ui.invoke_marked(0) && !ui.invoke_marked(1) && ui.invoke_marked(2));
    ctrl(&ui, "d");
    assert_eq!(notes(&ui), ["three", "one", "two", "three", "two"]);
    ui.invoke_navigate(0);
    ui.invoke_mark(4, true);
    ctrl(&ui, "x");
    assert_eq!(ui.get_count(), 5, "one slide always stays");
    assert!(ui.get_error().contains("every slide"));
}

#[test]
fn text_from_another_app_becomes_a_text_box() {
    let clipboard = Memory::default();
    let ui = window(&clipboard);
    *clipboard.0.borrow_mut() = Pasted::Text("الفصل الأول\r\nChapter one\r\n".into());
    ctrl(&ui, "v");
    let s = ui.get_selection();
    assert!(s.shape && s.rtl);
    assert_eq!(ui.get_body(), "الفصل الأول\nChapter one");
    *clipboard.0.borrow_mut() = Pasted::Objects(r#"<div data-shara2e7="objects:AAAA">"#.into());
    ctrl(&ui, "v");
    assert!(ui.get_error().contains("Could not paste"));
}

#[test]
fn the_controls_have_names_in_both_languages() {
    let ui = window(&Memory::default());
    three(&ui);
    ctrl(&ui, "a");
    ui.set_inspector_open(true);
    for (rtl, names) in [
        (
            false,
            [
                "Copy",
                "Cut",
                "Align objects left",
                "Equal gaps across",
                "Group",
                "Enter group",
                "Select parent group",
                "Mirror positions on all slides",
                "3 objects selected",
            ],
        ),
        (
            true,
            [
                "نسخ",
                "قص",
                "محاذاة العناصر إلى اليسار",
                "مسافات أفقية متساوية",
                "تجميع",
                "الدخول إلى المجموعة",
                "تحديد المجموعة الحاوية",
                "عكس مواضع العناصر في كل الشرائح",
                "العناصر المحددة: 3",
            ],
        ),
    ] {
        ui.set_ui_rtl(rtl);
        for name in names {
            assert!(
                ElementHandle::find_by_accessible_label(&ui, name).any(|e| e.size().width > 0.),
                "{name}"
            );
        }
    }
}

#[test]
fn part_of_a_group_and_an_object_outside_choose_the_whole_group() {
    let ui = window(&Memory::default());
    three(&ui);
    drag(&ui, 80., 80., 340., 100.);
    ctrl(&ui, "g");
    click(&ui, 900., 500.);
    click(&ui, 150., 130.);
    click(&ui, 150., 130.);
    assert_eq!(ui.get_selection().w, 100., "the object in the group");
    shift_click(&ui, 650., 130.);
    let s = ui.get_selection();
    assert_eq!((s.objects, s.left, s.w), (2, 100., 600.));
    ui.invoke_action(Command::RemoveElement);
    ctrl(&ui, "a");
    assert!(!ui.get_selection().active, "nothing is left");
}

#[test]
fn shortcuts_work_on_an_arabic_keyboard() {
    let ui = window(&Memory::default());
    three(&ui);
    ctrl(&ui, "ش");
    assert_eq!(ui.get_selection().objects, 3);
    ctrl(&ui, "ل");
    assert!(ui.get_selection().grouped);
    ctrl(&ui, "ئ");
    assert_eq!(ui.get_selection().objects, 3);
    ctrl(&ui, "غ");
    ctrl(&ui, "ش");
    assert!(ui.get_selection().grouped);
    ctrl(&ui, "ء");
    ctrl(&ui, "ش");
    assert!(!ui.get_selection().active);
    ctrl(&ui, "ر");
    assert!(ui.get_selection().grouped);
    ctrl(&ui, "ؤ");
    ctrl(&ui, "ر");
    ctrl(&ui, "ي");
    ctrl(&ui, "ش");
    assert_eq!(ui.get_selection().objects, 3, "pasted and duplicated");
}

/// A new table of three rows and three columns.
fn new_table(rtl: bool) -> EditorWindow {
    let ui = window(&Memory::default());
    ui.set_ui_rtl(rtl);
    ui.invoke_action(Command::Table);
    ui.set_ui_rtl(false);
    ui.set_inspector_open(false);
    assert!(ui.get_selection().table);
    ui
}

#[test]
fn the_lines_of_a_table_are_dragged() {
    let ui = new_table(false);
    let was = ui.get_selection();
    let (x, y) = (was.left, was.top);
    let (column, row) = (was.w / 3., was.h / 3.);
    // Between two columns: the table stays as wide as it is.
    drag(&ui, x + column, y + 20., 30., 0.);
    let s = ui.get_selection();
    near(s.column_width, column + 30.);
    assert_eq!((s.left, s.top, s.h), (was.left, was.top, was.h));
    near(s.w, was.w);
    // Below a row: the table gets higher.
    drag(&ui, x + 20., y + row, 0., 25.);
    let s = ui.get_selection();
    near(s.row_height, row + 25.);
    near(s.h, was.h + 25.);
    // The last line: the table gets wider.
    drag(&ui, x + was.w, y + 20., 40., 0.);
    let s = ui.get_selection();
    near(s.w, was.w + 40.);
    assert_eq!(s.left, was.left);
    // Each was one step.
    for _ in 0..3 {
        ui.invoke_action(Command::Undo);
    }
    let s = ui.get_selection();
    assert_eq!((s.w, s.h, s.column_width), (was.w, was.h, was.column_width));
    // No column gets narrower than it can be.
    drag(&ui, x + column, y + 20., -400., 0.);
    let s = ui.get_selection();
    assert_eq!(s.column_width, 16.);
    near(s.w, was.w);
    assert_eq!(ui.get_error(), "");
}

#[test]
fn the_lines_of_an_arabic_table_go_with_the_pointer() {
    let ui = new_table(true);
    let was = ui.get_selection();
    let column = was.w / 3.;
    // The first column is at the right side.
    drag(&ui, was.left + 2. * column, was.top + 20., 30., 0.);
    let s = ui.get_selection();
    near(s.column_width, column - 30.);
    near(s.w, was.w);
    near(s.left, was.left);
    // The last line is at the left side, and the right side stays.
    drag(&ui, was.left, was.top + 20., -40., 0.);
    let s = ui.get_selection();
    near(s.w, was.w + 40.);
    near(s.left, was.left - 40.);
}

/// Rows so low that every place in them is near a line.
#[test]
fn a_table_of_low_rows_is_still_moved() {
    let row = TableRow {
        origin: Default::default(),
        height: 7.,
        cells: vec![TableCell::text("", false); 3],
    };
    let kind = ElementKind::Table {
        style: Default::default(),
        rtl: false,
        col_widths: vec![100.; 3],
        rows: vec![row; 3],
    };
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    deck.add_element(0, Box2::new(200., 200., 300., 21.), kind)
        .unwrap();
    let ui = open(deck, &Memory::default());
    ui.invoke_hit(240., 210.5);
    assert!(ui.get_selection().table);
    drag(&ui, 240., 210.5, 40., 0.);
    let s = ui.get_selection();
    assert!(s.left > 220., "{}", s.left);
    assert_eq!((s.w, s.h), (300., 21.));
}

#[test]
fn a_click_on_a_line_chooses_the_cell_there() {
    let ui = new_table(false);
    let was = ui.get_selection();
    drag(&ui, was.left + was.w / 3. + 2., was.top + 20., 0., 0.);
    let s = ui.get_selection();
    assert_eq!(s.cell, "1 × 2");
    assert_eq!((s.left, s.w), (was.left, was.w));
    // Away from the lines, the table itself moves.
    drag(&ui, was.left + 40., was.top + 20., 33., 0.);
    assert!(ui.get_selection().left > was.left + 20.);
    assert_eq!(ui.get_selection().w, was.w);
}

#[test]
fn keyboard_selects_siblings_and_returns_to_the_group() {
    let ui = window(&Memory::default());
    three(&ui);
    ctrl(&ui, "a");
    ctrl(&ui, "g");
    ui.invoke_focus_canvas();
    press(&ui, &[Key::Alt.into(), Key::DownArrow.into()]);
    assert_eq!(ui.get_selection().group_depth, 1);
    near(ui.get_selection().left, 100.);
    press(&ui, &[Key::Tab.into()]);
    near(ui.get_selection().left, 300.);
    press(&ui, &[Key::RightArrow.into()]);
    near(ui.get_selection().left, 308.);
    press(&ui, &[Key::Alt.into(), Key::UpArrow.into()]);
    assert!(ui.get_selection().grouped);
    assert_eq!(ui.get_selection().group_depth, 0);
    near(ui.get_selection().w, 600.);
}

#[test]
fn keyboard_and_inspector_describe_one_group_or_object() {
    let ui = window(&Memory::default());
    three(&ui);
    ctrl(&ui, "a");
    ctrl(&ui, "g");
    press(&ui, &[Key::F8.into()]);
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(10));
    assert!(ui.get_inspector_open());
    press(&ui, &["A".into()]);
    assert_eq!(ui.get_object_name(), "A");
    ui.invoke_describe("١٢ سفينة".into());
    assert!(ui.get_description_rtl());
    ui.invoke_mark_decorative(true);
    assert!(ui.get_decorative());
    ui.invoke_action(Command::Undo);
    assert!(!ui.get_decorative());
    ui.invoke_action(Command::Redo);
    assert!(ui.get_decorative());
    ui.invoke_focus_canvas();
    ui.invoke_hit(150., 130.);
    ui.invoke_settle(150., 130.);
    assert!(ui.get_object_name().is_empty());
    ui.set_ui_rtl(true);
    ui.invoke_describe("Boats في الميناء".into());
    assert!(!ui.get_description_rtl());
    ui.invoke_hit(900., 500.);
    ui.invoke_hit(150., 130.);
    assert_eq!(ui.get_object_name(), "A");
    assert_eq!(ui.get_description(), "١٢ سفينة");
}

fn deck_view(ui: &EditorWindow, digit: &str) {
    press(ui, &[Key::Control.into(), Key::Alt.into(), digit.into()]);
}

#[test]
fn sorter_keyboard_selection_and_clipboard_between_windows() {
    let memory = Memory::default();
    let ui = window(&memory);
    for _ in 0..8 {
        ui.invoke_action(Command::Blank);
    }
    ui.invoke_navigate(0);
    deck_view(&ui, "2");
    assert_eq!(ui.get_deck_view(), 1);
    let columns = ui.get_grid_columns();
    assert!(columns >= 2);
    press(&ui, &[Key::DownArrow.into()]);
    assert_eq!(ui.get_current(), columns);
    press(&ui, &[Key::Home.into()]);
    press(&ui, &[Key::Shift.into(), Key::RightArrow.into()]);
    press(&ui, &[Key::Shift.into(), Key::RightArrow.into()]);
    assert_eq!(ui.get_mark_count(), 3);
    press(&ui, &[Key::Shift.into(), Key::LeftArrow.into()]);
    assert_eq!(ui.get_mark_count(), 2);
    ctrl(&ui, "c");
    let other = window(&memory);
    deck_view(&other, "2");
    ctrl(&other, "v");
    assert_eq!(other.get_count(), 3);
    assert_eq!(other.get_mark_count(), 2);
    ctrl(&other, "d");
    assert_eq!(other.get_count(), 5);
    press(&other, &[Key::Delete.into()]);
    assert_eq!(other.get_count(), 3);
    ctrl(&ui, "x");
    assert_eq!(ui.get_count(), 7);
    ctrl(&ui, "z");
    assert_eq!(ui.get_count(), 9);
    ctrl(&ui, "a");
    assert_eq!(ui.get_mark_count(), 9);
    press(&ui, &[Key::Escape.into()]);
    assert_eq!(ui.get_deck_view(), 0);
}

#[test]
fn arabic_sorter_moves_left_and_announces_selection() {
    let ui = window(&Memory::default());
    ui.invoke_action(Command::Blank);
    ui.invoke_action(Command::Blank);
    ui.invoke_navigate(0);
    ui.set_ui_rtl(true);
    // Synthetic Windows events lack text_without_modifiers. Slint interprets
    // Ctrl+Alt with non-ASCII text as AltGr and strips the modifiers there.
    // Exercise the digit mapping independently of that backend heuristic.
    for (mode, digit) in "١٢٣٤٥٦٧".chars().enumerate() {
        assert_eq!(ui.invoke_view_digit(digit.to_string().into()), mode as i32);
    }
    press(&ui, &["٢".into()]);
    assert_eq!(
        ui.get_deck_view(),
        0,
        "typing a digit alone must not switch views"
    );
    deck_view(&ui, if cfg!(windows) { "2" } else { "٢" });
    assert_eq!(ui.get_deck_view(), 1);
    assert!(ui.get_canvas_has_focus());
    press(&ui, &[Key::LeftArrow.into()]);
    assert_eq!(ui.get_current(), 1);
    press(&ui, &[Key::RightArrow.into()]);
    assert_eq!(ui.get_current(), 0);
    press(&ui, &[Key::LeftArrow.into()]);
    assert_eq!(ui.get_current(), 1);
    press(&ui, &[Key::Control.into(), Key::LeftArrow.into()]);
    assert_eq!(ui.get_grid_cursor(), 2);
    ctrl(&ui, " ");
    assert_eq!(ui.get_mark_count(), 2);
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "فارز الشرائح · الشريحة 3 / 3 · المحددة 2")
            .any(|e| e.size().width > 0.)
    );
    ui.invoke_drop_selection(2, 0);
    assert_eq!(ui.get_current(), 0);
    assert_eq!(ui.get_mark_count(), 2);
}

#[test]
fn outline_keyboard_and_notes_share_the_active_slide() {
    let ui = window(&Memory::default());
    deck_view(&ui, "3");
    assert_eq!(ui.get_deck_view(), 2);
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "Slide title").any(|e| e.size().width > 0.)
    );
    press(&ui, &["A".into()]);
    press(&ui, &[Key::Return.into()]);
    press(&ui, &["B".into()]);
    press(&ui, &[Key::Tab.into()]);
    let rows = ui.get_outline_rows();
    assert_eq!(rows.row_data(0).unwrap().words, "A");
    let bullet = rows.row_data(1).unwrap();
    assert_eq!(bullet.words, "B");
    assert_eq!(bullet.level, 2);
    press(&ui, &[Key::Shift.into(), Key::Tab.into()]);
    assert_eq!(ui.get_outline_rows().row_data(1).unwrap().level, 1);
    deck_view(&ui, "4");
    assert!(
        ElementHandle::find_by_accessible_label(&ui, "Notes page speaker notes")
            .any(|e| e.size().width > 0.)
    );
    press(&ui, &["N".into()]);
    assert_eq!(ui.get_notes(), "N");
    for mode in 4..=5 {
        deck_view(&ui, &(mode + 1).to_string());
        assert_eq!(ui.get_deck_view(), mode);
    }
    deck_view(&ui, "1");
    assert_eq!(ui.get_deck_view(), 0);
    assert_eq!(ui.get_notes(), "N");
    deck_view(&ui, "3");
    assert_eq!(ui.get_line_text(), "A");
}

#[test]
fn sorter_tiles_mirror_and_drag_moves_the_selected_slides() {
    let ui = window(&Memory::default());
    ui.invoke_notes_changed("A".into());
    for note in ["B", "C", "D"] {
        ui.invoke_action(Command::Blank);
        ui.invoke_notes_changed(note.into());
    }
    ui.invoke_navigate(0);
    deck_view(&ui, "2");
    let center = |label: &str| {
        let tile = ElementHandle::find_by_accessible_label(&ui, label)
            .find(|e| e.size().width > 0.)
            .unwrap();
        let pos = tile.absolute_position();
        let size = tile.size();
        LogicalPosition::new(pos.x + size.width / 2., pos.y + size.height / 2.)
    };
    assert!(center("Slide 1, selected").x < center("Slide 2").x);
    ui.set_ui_rtl(true);
    press(&ui, &[Key::Shift.into(), Key::LeftArrow.into()]);
    let start = center("الشريحة 1، محددة");
    let end = center("الشريحة 4");
    assert!(start.x > end.x);
    let button = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position: start },
        WindowEvent::PointerPressed {
            position: start,
            button,
        },
        WindowEvent::PointerMoved { position: end },
        WindowEvent::PointerReleased {
            position: end,
            button,
        },
    ] {
        ui.window().dispatch_event(event);
    }
    assert_eq!(ui.get_current(), 2);
    assert_eq!(ui.get_mark_count(), 2);
    for (i, note) in ["C", "D", "A", "B"].into_iter().enumerate() {
        ui.invoke_navigate(i as i32);
        assert_eq!(ui.get_notes(), note);
    }
}

#[test]
fn shifted_commands_take_precedence_in_sorter() {
    let ui = window(&Memory::default());
    deck_view(&ui, "2");
    let shifted = |key: &str| press(&ui, &[Key::Control.into(), Key::Shift.into(), key.into()]);
    let copied = Rc::new(std::cell::Cell::new(false));
    let signal = copied.clone();
    ui.on_copy_picture(move || signal.set(true));
    shifted("c");
    assert!(copied.get());
    assert_eq!(ui.get_deck_view(), 1);
    shifted("e");
    assert!(ui.get_pictures_open());
    press(&ui, &[Key::Escape.into()]);
    assert!(!ui.get_pictures_open());
    assert_eq!(ui.get_deck_view(), 1);
    shifted("m");
    assert_eq!(ui.get_count(), 1);
    assert_eq!(ui.get_deck_view(), 0);
    assert!(ui.get_comments_open());
}

#[test]
fn master_shortcut_leaves_outline_before_opening_the_popup() {
    let ui = window(&Memory::default());
    let opened = Rc::new(std::cell::Cell::new(false));
    let signal = opened.clone();
    let weak = ui.as_weak();
    ui.on_design_action(move |command, _| {
        if command == "open" {
            assert_eq!(weak.upgrade().unwrap().get_deck_view(), 0);
            signal.set(true);
        }
    });
    deck_view(&ui, "3");
    assert_eq!(ui.get_deck_view(), 2);
    deck_view(&ui, "7");
    assert!(opened.get());
    assert_eq!(ui.get_deck_view(), 0);
}

#[test]
fn painter_and_view_palette_commands_are_independent() {
    let ui = window(&Memory::default());
    ui.invoke_action(Command::TextBox);
    ui.invoke_palette_run(913);
    assert!(ui.get_painting());
    assert_eq!(ui.get_deck_view(), 0);
    ui.invoke_palette_run(922);
    assert_eq!(ui.get_deck_view(), 1);
    assert!(!ui.get_painting());
    ui.invoke_palette_run(923);
    assert_eq!(ui.get_deck_view(), 2);
    ui.invoke_palette_run(921);
    assert_eq!(ui.get_deck_view(), 0);
}

#[test]
fn sorter_selection_reaches_the_layout_command_in_normal_view() {
    let ui = window(&Memory::default());
    ui.invoke_action(Command::Blank);
    ui.invoke_action(Command::Blank);
    ui.invoke_navigate(0);
    deck_view(&ui, "2");
    press(&ui, &[Key::Shift.into(), Key::RightArrow.into()]);
    deck_view(&ui, "1");
    assert!(ui.invoke_marked(0) && ui.invoke_marked(1) && !ui.invoke_marked(2));
    ui.invoke_apply_layout(false, 1);
    assert_eq!(
        ui.get_error().as_str(),
        "Layout applied to the selected slides."
    );
    deck_view(&ui, "2");
    assert_eq!(ui.get_mark_count(), 2);
    press(&ui, &[Key::Return.into()]);
    assert!(!ui.invoke_marked(0));
}
