// SPDX-License-Identifier: MPL-2.0
//! The computer shuts down while a presentation is open. With unsaved work the
//! window asks and stays, with none it holds nothing up. Real windows on Windows
//! and macOS, with the messages of the system.
mod system;

use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{
    Command, EditorWindow, PrintState, TextFormat, editor, keep_unsaved_work_in,
    leaving::hear_the_end,
};
use slint::ComponentHandle;
use std::path::{Path, PathBuf};
use system::{end, has_copy, later, log};

fn copies(folder: &Path) -> PathBuf {
    folder.join("recovery")
}

fn child(case: &str, folder: &Path) {
    // No display there. The signal needs none.
    #[cfg(target_os = "linux")]
    i_slint_backend_testing::init_integration_test_with_system_time();
    let copies = copies(folder);
    keep_unsaved_work_in(Some(copies.clone()));
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor(deck, None).unwrap();
    ui.set_ui_rtl(false);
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
        match case.as_str() {
            "changed" => ui.invoke_action(Command::TextBox),
            // A size that no text can have.
            "refused" => ui.global::<TextFormat>().set_waiting_size("900".into()),
            // On its way to the printer, for as long as this program runs.
            "job" => {
                ui.global::<PrintState>().set_open(true);
                ui.global::<PrintState>().set_printing(true);
            }
            _ => {}
        }
        assert_eq!(ui.get_dirty(), case == "changed");
        log("ready");
        let weak = ui.as_weak();
        later(2500, move || see(&weak.unwrap(), &copies));
        let reason = if case == "job" {
            "being printed"
        } else {
            "unsaved changes"
        };
        end(ui.window(), reason);
    });
    slint::run_event_loop().unwrap();
    log("left");
}

/// What is on screen some time later, for a program that is still there.
fn see(ui: &EditorWindow, copies: &Path) {
    assert!(ui.window().is_visible());
    if ui.get_unsaved_open() {
        assert!(has_copy(copies, "pptx"), "no recovery copy");
        log("asks");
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

fn main() {
    if let Some((case, folder)) = system::case() {
        return child(&case, &folder);
    }
    let cases: &[(&str, &[&str])] = if cfg!(windows) {
        &[
            ("clean", &["ready", "may end", "goes on", "left"]),
            ("changed", &["ready", "not yet", "asks", "left"]),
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
