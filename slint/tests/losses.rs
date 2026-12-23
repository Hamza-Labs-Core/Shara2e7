// SPDX-License-Identifier: MPL-2.0
//! Saving a file that holds more than the editor keeps asks first, and says
//! what is lost. With `EDITOR_SNAPSHOTS=<folder>` the question is drawn there.
use i_slint_backend_testing::{ElementHandle, TestingBackend, TestingBackendOptions};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{Command, EditorWindow, editor};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, LogicalSize, SharedString};
use std::{
    io::{Cursor, Read, Write},
    path::Path,
    time::Duration,
};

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

/// The presentation with other names for its elements than PowerPoint gives
/// them. It is written anew when it is saved, and says what is lost.
fn unusual(bytes: &[u8]) -> Vec<u8> {
    let mut from = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut to = zip::ZipWriter::new(Cursor::new(vec![]));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for i in 0..from.len() {
        let mut file = from.by_index(i).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut data = vec![];
        file.read_to_end(&mut data).unwrap();
        if name == "ppt/presentation.xml" {
            data = String::from_utf8(data)
                .unwrap()
                .replace("<p:", "<q:")
                .replace("</p:", "</q:")
                .replace("xmlns:p=", "xmlns:q=")
                .into();
        }
        to.start_file(name, options).unwrap();
        to.write_all(&data).unwrap();
    }
    to.finish().unwrap().into_inner()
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

    // Neither has a file that keeps everything it has.
    let file = include_bytes!("../../docs/Tideline.pptx");
    let deck = shara2e7_core::open(file).unwrap();
    let ui = window(shara2e7_slint::import_deck(&deck).unwrap().0);
    ui.invoke_action(Command::Rectangle);
    save(&ui);
    assert_eq!(ui.get_losing(), "");
    ui.hide().unwrap();

    let deck = shara2e7_core::open(&unusual(file)).unwrap();
    let (session, _) = shara2e7_slint::import_deck(&deck).unwrap();
    let ui = window(session);
    save(&ui);
    let text = ui.get_losing();
    assert!(text.contains("Theme, slide masters and layouts"), "{text}");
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
