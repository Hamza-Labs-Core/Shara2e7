// SPDX-License-Identifier: MPL-2.0
//! Pictures of the window as the app starts it, at twice the size, drawn by
//! the software renderer without opening a window:
//! `ONE_WINDOW_SHOTS=<folder> cargo test -p shara2e7-slint --test shots -- --ignored`
use i_slint_backend_testing::{TestingBackend, TestingBackendOptions};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{EditorWindow, editor, open_deck};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalSize};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn settle(ui: &EditorWindow) {
    let end = Instant::now() + Duration::from_secs(60);
    let (mut last, mut since) = (0, Instant::now());
    loop {
        slint::quit_event_loop().unwrap();
        slint::run_event_loop().unwrap();
        let width = ui.get_frame().size().width;
        if width != last {
            (last, since) = (width, Instant::now());
        }
        let imported = !ui.get_read_only() || ui.get_read_only_reason() != 0;
        let rail = (0..ui.get_count()).all(|i| ui.invoke_thumbnail(i).size().width > 0);
        if imported && rail && last > 0 && since.elapsed() > Duration::from_millis(500) {
            return;
        }
        assert!(Instant::now() < end, "the window did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "writes screenshots; needs its own process for the software renderer"]
fn starts() {
    let Some(dir) = std::env::var_os("ONE_WINDOW_SHOTS") else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        renderer_name: Some("software".into()),
        mock_time: false,
        threading: true,
    })))
    .unwrap();
    shara2e7_slint::document_fonts().unwrap();
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs");
    let limit = shara2e7_core::Deck::from_slides(vec![{
        let deck =
            shara2e7_core::open(&std::fs::read(docs.join("Tideline.pptx")).unwrap()).unwrap();
        let mut slide = (*deck.slide(0).unwrap()).clone();
        slide.truncated = true;
        slide
    }]);
    for (lang, file) in [("ar", "مرافئ.pptx"), ("en", "Tideline.pptx")] {
        let deck = shara2e7_core::open(&std::fs::read(docs.join(file)).unwrap()).unwrap();
        let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        for (name, ui) in [
            ("start", editor(blank, None).unwrap()),
            ("file", open_deck(deck, Some(docs.join(file))).unwrap()),
            (
                "reading",
                open_deck(limit.clone(), Some(docs.join(file))).unwrap(),
            ),
            (
                "about",
                editor(
                    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
                    None,
                )
                .unwrap(),
            ),
            (
                "question",
                editor(
                    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
                    None,
                )
                .unwrap(),
            ),
        ] {
            ui.set_ui_rtl(lang == "ar");
            ui.set_dark(true);
            ui.set_about_open(name == "about");
            let size = LogicalSize::new(1440., 900.);
            ui.window()
                .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2. });
            ui.window().set_size(size.to_physical(2.));
            ui.window().dispatch_event(WindowEvent::Resized { size });
            ui.show().unwrap();
            settle(&ui);
            if name == "question" {
                // An update waits for the user to save.
                ui.invoke_action(shara2e7_slint::Command::TextBox);
                ui.set_update_asking(true);
                ui.set_update_phase(shara2e7_slint::UpdatePhase::Waiting);
                ui.set_update_cancellable(true);
                ui.set_update_message(
                    if lang == "ar" {
                        "جارٍ الاستعداد للتحديث…"
                    } else {
                        "Getting ready to update…"
                    }
                    .into(),
                );
            }
            settle(&ui);
            let shot = ui.window().take_snapshot().unwrap();
            let mut pix = shara2e7_render::Pixmap::new(shot.width(), shot.height()).unwrap();
            pix.data_mut().copy_from_slice(shot.as_bytes());
            let path = Path::new(&dir).join(format!("{name}-{lang}-dark@2x.png"));
            std::fs::write(&path, pix.encode_png().unwrap()).unwrap();
            println!("{}", path.display());
            ui.hide().unwrap();
        }
    }
}
