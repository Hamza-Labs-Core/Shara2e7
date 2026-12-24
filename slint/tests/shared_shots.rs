// SPDX-License-Identifier: MPL-2.0
//! Pictures of Settings, help, the question before help opens the website and
//! the title bar, at twice the size, without opening a window:
//! `SHARED_SHOTS=<folder> cargo test -p shara2e7-slint --test shared_shots -- --ignored`
use i_slint_backend_testing::{TestingBackend, TestingBackendOptions};
use maktab_kit::{
    settings,
    shared::{Choices, Language, Theme},
};
use shara2e7_slint::{
    EditorWindow, HelpWindow, MaktabHelp, MaktabSettings, SettingsWindow, open_deck,
};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalSize};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn pump() {
    slint::quit_event_loop().unwrap();
    slint::run_event_loop().unwrap();
}

fn size(ui: &impl ComponentHandle, width: f32, height: f32) {
    let size = LogicalSize::new(width, height);
    ui.window()
        .dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 2. });
    ui.window().set_size(size.to_physical(2.));
    ui.window().dispatch_event(WindowEvent::Resized { size });
}

/// Draw the window, or only its first `rows`.
fn draw(ui: &impl ComponentHandle, rows: Option<u32>, file: &Path) {
    // A layout can take a frame to follow its text.
    for _ in 0..3 {
        ui.window().take_snapshot().unwrap();
        pump();
    }
    let shot = ui.window().take_snapshot().unwrap();
    let rows = rows.unwrap_or(shot.height());
    let mut pix = shara2e7_render::Pixmap::new(shot.width(), rows).unwrap();
    let bytes = pix.data_mut();
    let kept = bytes.len();
    bytes.copy_from_slice(&shot.as_bytes()[..kept]);
    std::fs::write(file, pix.encode_png().unwrap()).unwrap();
}

fn settle(ui: &EditorWindow) {
    let end = Instant::now() + Duration::from_secs(60);
    let (mut epoch, mut since) = (-1, Instant::now());
    loop {
        pump();
        if ui.get_epoch() != epoch {
            (epoch, since) = (ui.get_epoch(), Instant::now());
        }
        let rail = (0..ui.get_count()).all(|i| ui.invoke_thumbnail(i).size().width > 0);
        if !ui.get_read_only() && rail && since.elapsed() > Duration::from_millis(1500) {
            return;
        }
        assert!(Instant::now() < end, "the window did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// `{ar,en}-{dark,light}-{settings,help,help-online,title-bar}@2x.png`
#[test]
#[ignore = "writes screenshots; needs its own process for the software renderer"]
fn shared_windows() {
    let Some(dir) = std::env::var_os("SHARED_SHOTS").map(PathBuf::from) else {
        return;
    };
    std::fs::create_dir_all(&dir).unwrap();
    // The app has one window in a process, and help asks in it.
    let Ok(lang) = std::env::var("SHARED_SHOTS_LANGUAGE") else {
        for lang in ["ar", "en"] {
            let run = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--ignored", "--exact", "shared_windows"])
                .env("SHARED_SHOTS_LANGUAGE", lang)
                .status();
            assert!(run.unwrap().success(), "the pictures in {lang}");
        }
        return;
    };
    slint::platform::set_platform(Box::new(TestingBackend::new(TestingBackendOptions {
        renderer_name: Some("software".into()),
        mock_time: false,
        threading: true,
    })))
    .unwrap();
    shara2e7_slint::document_fonts().unwrap();
    let (language, sample) = if lang == "ar" {
        (Language::Arabic, "مرافئ.pptx")
    } else {
        (Language::English, "Tideline.pptx")
    };
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../docs")
        .join(sample);
    let deck = shara2e7_core::open(&std::fs::read(&file).unwrap()).unwrap();
    let ui = open_deck(deck, Some(file)).unwrap();
    size(&ui, 1440., 900.);
    ui.show().unwrap();
    for (name, theme) in [("dark", Theme::Dark), ("light", Theme::Light)] {
        settings::change(Choices {
            language: Some(language),
            theme: Some(theme),
            ..Choices::default()
        });
        settle(&ui);
        let file = |what: &str| dir.join(format!("{lang}-{name}-{what}@2x.png"));
        draw(&ui, Some(2 * 100), &file("title-bar"));

        ui.global::<MaktabSettings>().invoke_open();
        let window = settings::window::<SettingsWindow>().unwrap();
        size(&window, 560., 620.);
        draw(&window, None, &file("settings"));
        window.hide().unwrap();

        ui.global::<MaktabHelp>()
            .invoke_open("settings-and-themes".into());
        let window = settings::window::<HelpWindow>().unwrap();
        size(&window, 940., 640.);
        draw(&window, None, &file("help"));
        window.global::<MaktabHelp>().invoke_online();
        window.hide().unwrap();
        assert!(!ui.get_link().is_empty(), "the question shows");
        draw(&ui, None, &file("help-online"));
        ui.set_link("".into());
    }
    ui.hide().unwrap();
}
