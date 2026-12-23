// SPDX-License-Identifier: MPL-2.0
//! Pictures of the picture tools, at twice the size, drawn by the software
//! renderer without opening a window:
//! `PICTURE_SHOTS=<folder> cargo test -p shara2e7-slint --test picture_shots -- --ignored`
use i_slint_backend_testing::{TestingBackend, TestingBackendOptions};
use shara2e7_slint::{EditorWindow, open_deck};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalSize};
use std::{
    path::Path,
    time::{Duration, Instant},
};

fn settle(ui: &EditorWindow) {
    let end = Instant::now() + Duration::from_secs(60);
    let (mut epoch, mut since) = (-1, Instant::now());
    loop {
        slint::quit_event_loop().unwrap();
        slint::run_event_loop().unwrap();
        if ui.get_epoch() != epoch {
            (epoch, since) = (ui.get_epoch(), Instant::now());
        }
        let imported = !ui.get_read_only() || ui.get_read_only_reason() != 0;
        let rail = (0..ui.get_count()).all(|i| ui.invoke_thumbnail(i).size().width > 0);
        if imported
            && rail
            && ui.get_frame().size().width > 0
            && since.elapsed() > Duration::from_millis(1500)
        {
            return;
        }
        assert!(Instant::now() < end, "the window did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore = "writes screenshots; needs its own process for the software renderer"]
fn picture_tools() {
    let Some(dir) = std::env::var_os("PICTURE_SHOTS") else {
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
    for (lang, file) in [("ar", "مرافئ.pptx"), ("en", "Tideline.pptx")] {
        let source = docs.join(file);
        let deck = shara2e7_core::open(&std::fs::read(&source).unwrap()).unwrap();
        // The picture on the slide is a designed page of the same deck.
        let cover = shara2e7_render::render(&deck.slide(0).unwrap(), 1600)
            .unwrap()
            .encode_png()
            .unwrap();
        let picture = Path::new(&dir).join(format!("source-{lang}.png"));
        std::fs::write(&picture, cover).unwrap();
        let ui = open_deck(deck, Some(source)).unwrap();
        ui.set_ui_rtl(lang == "ar");
        ui.set_more_open(true);
        let size = LogicalSize::new(1440., 900.);
        ui.window()
            .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2. });
        ui.window().set_size(size.to_physical(2.));
        ui.window().dispatch_event(WindowEvent::Resized { size });
        ui.show().unwrap();
        settle(&ui);
        ui.invoke_action(shara2e7_slint::Command::Blank);
        assert!(
            ui.invoke_use_picture(picture.to_string_lossy().as_ref().into(), false),
            "{}",
            ui.get_error()
        );
        ui.invoke_describe(
            if lang == "ar" {
                "غلاف عرض مرافئ"
            } else {
                "The cover of the Tideline deck"
            }
            .into(),
        );
        let s = ui.get_selection();
        for name in ["picture", "crop", "objects", "find"] {
            if name == "objects" {
                ui.set_cropping(false);
                ui.invoke_bounds(80., 90., 380., 260.);
                for (shape, x) in [
                    (shara2e7_slint::Command::Rounded, 500.),
                    (shara2e7_slint::Command::Ellipse, 700.),
                ] {
                    ui.invoke_action(shape);
                    ui.invoke_bounds(x, 200., 170., 110.);
                }
                ui.invoke_sweep(0., 0., 960., 540., false);
                ui.invoke_action(shara2e7_slint::Command::ObjectMiddle);
            }
            if name == "find" {
                let (old, new) = if lang == "ar" {
                    ("مرافئ", "موانئ")
                } else {
                    ("tide", "Harbour")
                };
                ui.invoke_navigate(0);
                ui.set_find_text(old.into());
                ui.set_replace_text(new.into());
                ui.invoke_start_finding(true);
                assert!(ui.get_found_count() > 0);
            }
            if name == "crop" {
                ui.invoke_crop_to(s.left + 90., s.top + 60., s.w - 150., s.h - 100.);
                ui.set_cropping(true);
            }
            for dark in [true, false] {
                ui.set_dark(dark);
                settle(&ui);
                let shot = ui.window().take_snapshot().unwrap();
                let mut pix = shara2e7_render::Pixmap::new(shot.width(), shot.height()).unwrap();
                pix.data_mut().copy_from_slice(shot.as_bytes());
                let theme = if dark { "dark" } else { "light" };
                std::fs::write(
                    Path::new(&dir).join(format!("{name}-{lang}-{theme}@2x.png")),
                    pix.encode_png().unwrap(),
                )
                .unwrap();
            }
        }
        std::fs::remove_file(picture).unwrap();
        ui.hide().unwrap();
    }
}
