// SPDX-License-Identifier: MPL-2.0
//! Saving a file that holds more than the editor keeps asks first, and says
//! what is lost. With `EDITOR_SNAPSHOTS=<folder>` the question is drawn there.
use i_slint_backend_testing::{
    AccessibleRole, ElementHandle, TestingBackend, TestingBackendOptions,
};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{Command, EditorWindow, editor};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalSize, SharedString};
use std::{path::Path, time::Duration};

fn press(ui: &EditorWindow, text: impl Into<SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

fn save(ui: &EditorWindow) {
    ui.window().dispatch_event(WindowEvent::KeyPressed {
        text: Key::Control.into(),
    });
    press(ui, "s");
    ui.window().dispatch_event(WindowEvent::KeyReleased {
        text: Key::Control.into(),
    });
    i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
}

fn labelled(ui: &EditorWindow, label: &str) -> bool {
    ElementHandle::find_by_accessible_label(ui, label).any(|e| e.size().width > 0.)
}

fn window(deck: DeckSession) -> EditorWindow {
    let ui = editor(deck, None).unwrap();
    ui.set_ui_rtl(false);
    ui.window()
        .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2. });
    let size = LogicalSize::new(1360., 840.);
    ui.window().set_size(size.to_physical(2.));
    ui.window().dispatch_event(WindowEvent::Resized { size });
    ui.show().unwrap();
    ui
}

#[test]
fn a_save_that_loses_content_asks_first() {
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        renderer_name: Some("software".into()),
        mock_time: true,
        threading: false,
    })))
    .unwrap();

    // A new presentation has nothing to lose: straight to the name.
    let ui = window(DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap());
    save(&ui);
    assert_eq!(ui.get_losing(), "");
    ui.hide().unwrap();

    // A PowerPoint file keeps what it has.
    let deck = shara2e7_core::open(include_bytes!("../../docs/Tideline.pptx")).unwrap();
    let (session, _) = shara2e7_slint::import_deck(&deck).unwrap();
    let ui = window(session);
    save(&ui);
    assert_eq!(ui.get_losing(), "");
    ui.hide().unwrap();

    let deck = shara2e7_core::open(include_bytes!("../../docs/arabic.odp")).unwrap();
    let (session, _) = shara2e7_slint::import_deck(&deck).unwrap();
    let ui = window(session);
    save(&ui);
    let text = ui.get_losing();
    assert!(text.contains("become pictures"), "{text}");
    assert!(labelled(&ui, "Save a copy") && labelled(&ui, "Cancel"));
    // The slide below takes no keys while the question is open.
    press(&ui, Key::PageDown);
    assert_eq!(ui.get_current(), 0);

    if let Some(dir) = std::env::var_os("EDITOR_SNAPSHOTS") {
        std::fs::create_dir_all(&dir).unwrap();
        for (name, rtl, dark) in [
            ("en-dark", false, true),
            ("en-light", false, false),
            ("ar-dark", true, true),
            ("ar-light", true, false),
        ] {
            press(&ui, Key::Escape);
            ui.set_ui_rtl(rtl);
            ui.set_dark(dark);
            save(&ui);
            let shot = ui.window().take_snapshot().unwrap();
            let mut pix = shara2e7_render::Pixmap::new(shot.width(), shot.height()).unwrap();
            pix.data_mut().copy_from_slice(shot.as_bytes());
            std::fs::write(
                Path::new(&dir).join(format!("losses-{name}@2x.png")),
                pix.encode_png().unwrap(),
            )
            .unwrap();
        }
        ui.set_ui_rtl(false);
    }

    // The question of an update asks too. Leaving the list goes back to it.
    press(&ui, Key::Escape);
    let answers = std::rc::Rc::new(std::cell::Cell::new(0));
    let given = answers.clone();
    ui.on_update_answer(move |_| given.set(given.get() + 1));
    ui.set_update_asking(true);
    let wait = || i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(1));
    wait();
    // The words on a button carry its label too, and pressing them does nothing.
    let button = ElementHandle::find_by_accessible_label(&ui, "Save")
        .filter(|e| e.accessible_role() == Some(AccessibleRole::Button))
        .last()
        .unwrap();
    button.invoke_accessible_default_action();
    assert_eq!(ui.get_losing(), text);
    press(&ui, Key::Escape);
    assert_eq!(ui.get_losing(), "");
    assert!(ui.get_update_asking() && answers.get() == 0);
    wait();
    assert!(labelled(&ui, "Discard changes"));
    ui.set_update_asking(false);
    wait();
    assert!(!ui.get_unsaved_open());
    save(&ui);

    // Escape, and Tab to Cancel, both leave without saving.
    press(&ui, Key::Escape);
    assert_eq!(ui.get_losing(), "");
    save(&ui);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(ui.get_losing(), "");
    assert!(!labelled(&ui, "Save a copy"));

    // Enter goes on to the name: "Save a copy" has the focus.
    save(&ui);
    press(&ui, Key::Return);
    assert_eq!(ui.get_losing(), "");
    let path = std::env::temp_dir().join(format!("shara2e7-losses-{}.pptx", std::process::id()));
    let _ = std::fs::remove_file(&path);
    assert!(ui.invoke_save_to(path.to_string_lossy().as_ref().into(), false));
    press(&ui, Key::Escape);
    std::fs::remove_file(&path).unwrap();

    // The saved file is the document now, and the user has been told.
    ui.invoke_action(Command::Rectangle);
    save(&ui);
    assert_eq!(ui.get_losing(), "");
}
