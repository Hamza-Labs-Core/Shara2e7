// SPDX-License-Identifier: MPL-2.0
//! The computer shuts down while a presentation is open. With unsaved work the
//! window asks and stays, with none it holds nothing up. Real windows on Windows
//! and macOS, with the messages of the system.
mod system;

use maktab_kit::settings;
use maktab_kit::shared::{Choices, Language};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{
    Command, EditorWindow, PrintState, TextFormat, editor, keep_unsaved_work_in,
    leaving::hear_the_end,
};
use slint::{
    ComponentHandle, SharedString,
    platform::{Key, WindowEvent},
};
use std::path::{Path, PathBuf};
use system::{end, has_copy, later, log};

fn copies(folder: &Path) -> PathBuf {
    folder.join("recovery")
}

fn child(case: &str, folder: &Path) {
    // No display there. The signal needs none.
    #[cfg(target_os = "linux")]
    i_slint_backend_testing::init_integration_test_with_system_time();
    // In English, whatever the system speaks, and kept nowhere. The reason on
    // the screen of the system is in the language of these settings.
    settings::start_in(
        None,
        Choices {
            language: Some(Language::English),
            ..Choices::default()
        },
    );
    let copies = copies(folder);
    keep_unsaved_work_in(Some(copies.clone()));
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor(deck, None).unwrap();
    // Something to work on, which is saved.
    ui.invoke_action(Command::TextBox);
    ui.invoke_text_changed("Plan".into());
    let file = folder.join("plan.pptx");
    assert!(ui.invoke_save_to(file.to_string_lossy().as_ref().into(), false));
    // As the app does it.
    hear_the_end(&ui);
    ui.show().unwrap();
    ui.invoke_focus_canvas();

    let (weak, case) = (ui.as_weak(), case.to_owned());
    later(3000, move || {
        let ui = weak.unwrap();
        let changes = matches!(case.as_str(), "changed" | "arabic" | "kept");
        match case.as_str() {
            _ if changes => ui.invoke_action(Command::TextBox),
            // A size that no text can have.
            "refused" => ui.global::<TextFormat>().set_waiting_size("900".into()),
            // On its way to the printer, for as long as this program runs.
            "job" => {
                ui.global::<PrintState>().set_open(true);
                ui.global::<PrintState>().set_printing(true);
            }
            _ => {}
        }
        assert_eq!(ui.get_dirty(), changes);
        // Chosen while the window is open: the reason has to follow.
        if case == "arabic" {
            settings::toggle_language();
        }
        assert_eq!(ui.get_ui_rtl(), case == "arabic", "the language");
        log("ready");
        let weak = ui.as_weak();
        let keeps = case == "kept";
        later(2500, move || see(&weak.unwrap(), &copies, keeps));
        let reason = match case.as_str() {
            "job" => "being printed",
            "arabic" => "تغييرات غير محفوظة",
            _ => "unsaved changes",
        };
        end(ui.window(), reason);
    });
    slint::run_event_loop().unwrap();
    log("left");
}

/// What is on screen some time later, for a program that is still there.
fn see(ui: &EditorWindow, copies: &Path, keeps: bool) {
    assert!(ui.window().is_visible());
    if ui.get_unsaved_open() {
        assert!(has_copy(copies, "pptx"), "no recovery copy");
        log("asks");
        if keeps {
            return keep_editing(ui, copies.to_owned());
        }
        // Closed by the answer, the last window ends the loop.
        return ui.invoke_discard();
    }
    log(if ui.global::<PrintState>().get_asking() {
        "asks about the print job"
    } else if !ui.get_error().is_empty() {
        "says what is wrong"
    } else {
        "goes on"
    });
    slint::quit_event_loop().unwrap();
}

/// The other answer, with Escape. The session goes on, and so does the work,
/// and the next shutdown asks again.
fn keep_editing(ui: &EditorWindow, copies: PathBuf) {
    let text = SharedString::from(Key::Escape);
    let window = ui.window();
    window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    window.dispatch_event(WindowEvent::KeyReleased { text });
    let weak = ui.as_weak();
    later(1500, move || {
        let ui = weak.unwrap();
        assert!(ui.window().is_visible() && ui.get_dirty());
        assert!(!ui.get_unsaved_open());
        log("goes on");
        let weak = ui.as_weak();
        later(2500, move || see(&weak.unwrap(), &copies, false));
        end(ui.window(), "unsaved changes");
    });
}

fn main() {
    if let Some((case, folder)) = system::case() {
        return child(&case, &folder);
    }
    let cases: &[(&str, &[&str])] = if cfg!(windows) {
        &[
            ("clean", &["ready", "may end", "goes on", "left"]),
            ("changed", &["ready", "not yet", "asks", "left"]),
            ("arabic", &["ready", "not yet", "asks", "left"]),
            (
                "kept",
                &[
                    "ready", "not yet", "asks", "goes on", "not yet", "asks", "left",
                ],
            ),
            (
                "refused",
                &["ready", "not yet", "says what is wrong", "left"],
            ),
            (
                "job",
                &["ready", "not yet", "asks about the print job", "left"],
            ),
        ]
    } else if cfg!(target_os = "macos") {
        // Without a question the system ends the program at once.
        &[
            ("clean", &["ready"]),
            ("changed", &["ready", "asks", "left"]),
            ("kept", &["ready", "asks", "goes on", "asks", "left"]),
            ("refused", &["ready", "says what is wrong", "left"]),
            ("job", &["ready", "asks about the print job", "left"]),
        ]
    } else {
        &[("clean", &["ready"]), ("changed", &["ready"])]
    };
    system::check(cases, |case, folder| {
        // On Linux the copy is all there is.
        if cfg!(target_os = "linux") {
            let copies = copies(folder);
            assert_eq!(has_copy(&copies, "pptx"), case == "changed", "{case}");
        }
    });
}
