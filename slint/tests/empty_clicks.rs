// SPDX-License-Identifier: MPL-2.0
//! A click on an empty place leaves the keyboard where it was.
use i_slint_backend_testing::{ElementHandle, mock_elapsed_time};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{Command, EditorWindow, KitText, editor};
use slint::{
    ComponentHandle, LogicalPosition, PhysicalSize, SharedString,
    platform::{Key, PointerEventButton, WindowEvent},
};
use std::{cell::Cell, rc::Rc, time::Duration};

fn window() -> EditorWindow {
    // A thread has one backend for all its windows.
    thread_local!(static READY: Cell<bool> = const { Cell::new(false) });
    if !READY.replace(true) {
        i_slint_backend_testing::init_no_event_loop();
    }
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor(deck, None).unwrap();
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
    mock_elapsed_time(Duration::from_millis(1));
}

fn ctrl(ui: &EditorWindow, key: &str) {
    press(ui, &[Key::Control.into(), key.into()]);
}

fn click(ui: &EditorWindow, (x, y): (f32, f32)) {
    let position = LogicalPosition::new(x, y);
    let button = PointerEventButton::Left;
    for event in [
        WindowEvent::PointerMoved { position },
        WindowEvent::PointerPressed { position, button },
        WindowEvent::PointerReleased { position, button },
    ] {
        ui.window().dispatch_event(event);
    }
    // Two clicks in one place are not a double click.
    mock_elapsed_time(Duration::from_secs(1));
}

/// The middle of the ribbon, and the heading above the small slides.
fn empty_places(ui: &EditorWindow, rtl: bool) -> [(&'static str, (f32, f32)); 2] {
    let top = ui.get_workspace_y();
    let heading = if rtl { 1440. - 60. } else { 60. };
    [
        ("ribbon", (720., top + 23.)),
        ("Slides", (heading, top + 46. + 25.)),
    ]
}

#[test]
fn clicks_on_an_empty_place_leave_the_keys_to_the_slide() {
    let ui = window();
    let saves = Rc::new(Cell::new(0));
    // As with an opened file, which Ctrl+S writes without a question.
    ui.set_can_replace(true);
    ui.on_save_current({
        let saves = saves.clone();
        move |_| saves.set(saves.get() + 1)
    });
    for rtl in [false, true] {
        ui.set_ui_rtl(rtl);
        for (name, place) in empty_places(&ui, rtl) {
            // The first click can look right and the second one fail.
            for time in 0..4 {
                let at = format!("{name}, right to left {rtl}, click {time}");
                ui.invoke_action(Command::Blank);
                assert_eq!(ui.get_count(), 2, "{at}");
                click(&ui, place);
                ctrl(&ui, "z");
                assert_eq!(ui.get_count(), 1, "Ctrl+Z: {at}");
                click(&ui, place);
                ctrl(&ui, "y");
                assert_eq!(ui.get_count(), 2, "Ctrl+Y: {at}");
                ctrl(&ui, "z");
                click(&ui, place);
                let before = saves.get();
                ctrl(&ui, "s");
                assert_eq!(saves.get(), before + 1, "Ctrl+S: {at}");
                for (key, replacing) in [("f", false), ("h", true)] {
                    click(&ui, place);
                    ctrl(&ui, key);
                    assert!(ui.get_finding(), "Ctrl+{key}: {at}");
                    assert_eq!(ui.get_find_replacing(), replacing, "Ctrl+{key}: {at}");
                    // Out of the field, and once more.
                    click(&ui, place);
                    click(&ui, place);
                    press(&ui, &[Key::Escape.into()]);
                    assert!(!ui.get_finding(), "Escape after Ctrl+{key}: {at}");
                }
            }
        }
    }
}

#[test]
fn clicks_beside_the_command_field_leave_it_the_keys() {
    let ui = window();
    ctrl(&ui, "k");
    let label = ui.global::<KitText>().get_type_command();
    let written = || {
        ElementHandle::find_by_accessible_label(&ui, &label)
            .filter_map(|e| e.accessible_value())
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let mut text = String::new();
    for c in "find".chars() {
        press(&ui, &[c.into()]);
        text.push(c);
        assert!(written().contains(&text), "{text}: {:?}", written());
        // The magnifying glass beside the field.
        click(&ui, (517., 70.));
    }
}
