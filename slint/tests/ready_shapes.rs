// SPDX-License-Identifier: MPL-2.0
//! The gallery of the ready shapes, and the yellow handles, with the pointer
//! and with the keyboard.
use i_slint_backend_testing::ElementHandle;
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{Command, EditorWindow, ReadyShapes, editor};
use slint::{
    ComponentHandle, LogicalPosition, Model, PhysicalSize, SharedString,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::time::Duration;

fn settle() {
    i_slint_backend_testing::mock_elapsed_time(Duration::from_secs(1));
}

fn window(rtl: bool) -> EditorWindow {
    i_slint_backend_testing::init_no_event_loop();
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor(deck, None).unwrap();
    ui.set_ui_rtl(rtl);
    ui.set_more_open(true);
    ui.show().unwrap();
    ui.window().set_size(PhysicalSize::new(1440, 840));
    ui.invoke_focus_canvas();
    settle();
    ui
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

fn write(ui: &EditorWindow, text: &str) {
    for letter in text.chars() {
        press(ui, &[letter.into()]);
    }
}

fn find(ui: &EditorWindow, label: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.size().width > 0.)
}

fn click(ui: &EditorWindow, label: &str) {
    find(ui, label)
        .unwrap_or_else(|| panic!("no {label}"))
        .invoke_accessible_default_action();
    settle();
}

fn form(ui: &EditorWindow) -> String {
    ui.get_selection().form.to_string()
}

/// The handles on the slide.
fn handles(ui: &EditorWindow) -> Vec<(f32, f32)> {
    let handles = ui.global::<ReadyShapes>().get_handles();
    handles.iter().map(|at| (at.x, at.y)).collect()
}

/// Where a place on the slide is in the window.
fn on_window(ui: &EditorWindow, (x, y): (f32, f32)) -> LogicalPosition {
    // The keyboard is on the handle, and so its frame is there.
    ui.invoke_palette_run(161);
    settle();
    let frame = find(ui, "Shape handle 1").unwrap();
    let (at, size) = (frame.absolute_position(), frame.size());
    let (left, top) = handles(ui)[0];
    let unit = unit(ui);
    LogicalPosition::new(
        at.x + size.width / 2. + (x - left) * unit,
        at.y + size.height / 2. + (y - top) * unit,
    )
}

/// How long one unit of the slide is.
fn unit(ui: &EditorWindow) -> f32 {
    let place = || find(ui, "Shape handle 1").unwrap().absolute_position().x;
    let (from, left) = (place(), handles(ui)[0].0);
    press(ui, &[Key::RightArrow.into()]);
    let unit = (place() - from) / (handles(ui)[0].0 - left);
    press(ui, &[Key::LeftArrow.into()]);
    unit
}

#[test]
fn the_gallery_finds_and_inserts_with_the_keyboard() {
    let ui = window(false);
    click(&ui, "Shape");
    // Only what is in sight can be found, and the list follows the keyboard.
    assert!(find(&ui, "Basic shapes").is_some() && find(&ui, "Callouts").is_none());
    for name in ["Arrows", "Flowchart", "Callouts", "Buttons"] {
        for _ in 0..40 {
            if find(&ui, name).is_none() {
                press(&ui, &[Key::DownArrow.into()]);
            }
        }
        assert!(find(&ui, name).is_some(), "{name}");
    }
    press(&ui, &[Key::Escape.into()]);
    assert!(find(&ui, "Find a shape").is_none());
    // The name of a family brings all of it.
    click(&ui, "Shape");
    write(&ui, "flowchart");
    assert!(find(&ui, "Flowchart").is_some() && find(&ui, "Basic shapes").is_none());
    press(&ui, &[Key::Escape.into()]);
    click(&ui, "Shape");
    write(&ui, "heart");
    assert!(find(&ui, "Heart").is_some() && find(&ui, "Cube").is_none());
    press(&ui, &[Key::Return.into()]);
    assert!(find(&ui, "Find a shape").is_none());
    assert_eq!(form(&ui), "heart");
    let s = ui.get_selection();
    assert!(s.reshapable && (s.w - s.h).abs() < 0.1);

    // The first of all is now the one that was used last.
    click(&ui, "Shape");
    assert!(find(&ui, "Recently used").is_some());
    press(&ui, &[Key::DownArrow.into()]);
    press(&ui, &[Key::Return.into()]);
    assert_eq!((form(&ui).as_str(), handles(&ui).len()), ("heart", 0));

    // Beside it and below it.
    click(&ui, "Shape");
    for key in [Key::DownArrow, Key::DownArrow, Key::RightArrow] {
        press(&ui, &[key.into()]);
    }
    press(&ui, &[" ".into()]);
    assert_eq!(form(&ui), "roundRect");
    ui.invoke_action(Command::Undo);
    click(&ui, "Shape");
    write(&ui, "no such shape");
    assert!(find(&ui, "No shape has this name.").is_some());
    press(&ui, &[Key::Return.into()]);
    assert!(find(&ui, "Find a shape").is_some());
    press(&ui, &[Key::Escape.into()]);
    assert!(find(&ui, "Find a shape").is_none());
}

#[test]
fn a_shape_gets_another_form() {
    let ui = window(false);
    ui.invoke_action(Command::Rounded);
    ui.invoke_text_changed("Port".into());
    ui.set_inspector_open(true);
    settle();
    click(&ui, "Change shape");
    write(&ui, "chevron");
    click(&ui, "Chevron");
    assert_eq!(form(&ui), "chevron");
    assert_eq!(ui.get_body(), "Port");
    assert_eq!(ui.get_error(), "");
    ui.invoke_action(Command::Undo);
    assert_eq!(form(&ui), "roundRect");
    // Neither a fill nor an outline: it says why nothing is seen.
    ui.invoke_action(Command::TextBox);
    ui.global::<ReadyShapes>().invoke_change("star5".into());
    assert_eq!(form(&ui), "star5");
    assert!(ui.get_error().contains("does not show"));
    // A table has no form.
    ui.invoke_action(Command::Table);
    assert!(!ui.get_selection().reshapable && handles(&ui).is_empty());
    ui.invoke_palette_run(160);
    settle();
    assert!(find(&ui, "Find a shape").is_none());
}

#[test]
fn a_yellow_handle_is_pulled_with_the_pointer() {
    let ui = window(false);
    ui.invoke_action(Command::Rounded);
    ui.invoke_bounds(300., 150., 240., 240.);
    settle();
    let was = handles(&ui);
    assert_eq!(was.len(), 1);
    assert!((was[0].0 - 340.).abs() < 0.1 && (was[0].1 - 150.).abs() < 0.1);
    let unit = {
        on_window(&ui, was[0]);
        unit(&ui)
    };
    let start = on_window(&ui, was[0]);
    ui.invoke_focus_canvas();
    let was = handles(&ui);
    let end = LogicalPosition::new(start.x + 30. * unit, start.y + 2.);
    let button = PointerEventButton::Left;
    let send = |event| ui.window().dispatch_event(event);
    for escape in [true, false] {
        send(WindowEvent::PointerMoved { position: start });
        send(WindowEvent::PointerPressed {
            position: start,
            button,
        });
        send(WindowEvent::PointerMoved { position: end });
        // Nothing is changed before the button is up.
        assert_eq!(handles(&ui), was);
        if escape {
            press(&ui, &[Key::Escape.into()]);
        }
        send(WindowEvent::PointerReleased {
            position: end,
            button,
        });
        settle();
        if escape {
            assert_eq!(handles(&ui), was);
        }
    }
    let now = handles(&ui);
    assert!((now[0].0 - was[0].0 - 30.).abs() < 1., "{was:?} {now:?}");
    let s = ui.get_selection();
    assert_eq!((s.left, s.top, s.w, s.h), (300., 150., 240., 240.));
    ui.invoke_action(Command::Undo);
    assert_eq!(handles(&ui), was);
}

#[test]
fn a_yellow_handle_leaves_the_size_handle_free() {
    let ui = window(false);
    let shapes = ui.global::<ReadyShapes>();
    shapes.invoke_insert("triangle".into());
    ui.invoke_bounds(300., 150., 240., 240.);
    let at = shapes.get_handles().row_data(0).unwrap();
    assert!((at.x - 420.).abs() < 0.1 && (at.y - 150.).abs() < 0.1);
    let (x, y) = (at.x, at.y);
    let shown = shapes.invoke_shown(at, 1.);
    assert!((shown.x - 420.).abs() < 0.1 && (shown.y - 163.).abs() < 0.1);
    assert_eq!(shapes.invoke_handle_at(x, y, 1.), -1);
    assert_eq!(shapes.invoke_handle_at(shown.x, shown.y, 1.), 0);
}

#[test]
fn a_yellow_handle_moves_with_the_keyboard() {
    let ui = window(false);
    ui.invoke_action(Command::Arrow);
    ui.invoke_bounds(300., 200., 240., 120.);
    let was = handles(&ui);
    assert_eq!(was.len(), 2);
    ui.invoke_palette_run(161);
    settle();
    let slider = |name: &str| find(&ui, name).unwrap();
    slider("Shape handle 1").invoke_accessible_increment_action();
    settle();
    assert_ne!(handles(&ui)[0], was[0]);
    assert_eq!(handles(&ui)[1], was[1]);
    press(&ui, &[Key::Tab.into()]);
    slider("Shape handle 2");
    press(&ui, &[Key::LeftArrow.into()]);
    let now = handles(&ui)[1];
    assert!((was[1].0 - now.0 - 8.).abs() < 0.1, "{was:?} {now:?}");
    press(&ui, &[Key::Control.into(), Key::RightArrow.into()]);
    assert!((handles(&ui)[1].0 - now.0 - 1.).abs() < 0.1);
    // Escape leaves the handle, and then the arrows move the shape.
    press(&ui, &[Key::Escape.into()]);
    assert_eq!(ui.get_selection().left, 300.);
    press(&ui, &[Key::RightArrow.into()]);
    assert!(ui.get_selection().left > 300.);
}

#[test]
fn arabic_names_and_arrows_that_are_not_mirrored() {
    let ui = window(true);
    click(&ui, "شكل");
    assert!(find(&ui, "أشكال أساسية").is_some());
    write(&ui, "سهم الى اليمين");
    click(&ui, "سهم إلى اليمين");
    assert_eq!(form(&ui), "rightArrow");
    // The head is on the right.
    let s = ui.get_selection();
    assert!(handles(&ui)[1].0 > s.left + s.w / 2.);
}

fn appearance(rtl: bool) {
    let ui = window(rtl);
    // The accessibility lookup skips controls clipped by the inspector.
    // Leave room below the swatches for the expanded gradient controls.
    ui.window().set_size(PhysicalSize::new(1440, 3000));
    ui.invoke_action(Command::Rounded);
    ui.set_inspector_open(true);
    settle();
    click(
        &ui,
        if rtl {
            "أنماط التعبئة والخط"
        } else {
            "Fill and line styles"
        },
    );
    click(&ui, if rtl { "تدرّج" } else { "Gradient" });
    assert_eq!(ui.get_error(), "");
    ui.invoke_decorate(
        "pattern".into(),
        5,
        "accent2@50".into(),
        "#332211".into(),
        "".into(),
    );
    assert_eq!(ui.get_error(), "");
    ui.invoke_decorate("dash".into(), 2, "".into(), "".into(), "".into());
    assert_eq!(ui.get_error(), "");
    ui.invoke_decorate(
        "gradient".into(),
        0,
        "invalid".into(),
        "#332211".into(),
        "90".into(),
    );
    assert!(!ui.get_error().is_empty());
}
#[test]
fn english_fill_and_line_controls() {
    appearance(false);
}
#[test]
fn arabic_fill_and_line_controls() {
    appearance(true);
}
