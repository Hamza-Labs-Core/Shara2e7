// SPDX-License-Identifier: MPL-2.0
//! New presentations, copies and Ctrl+S on a USB stick, through the window.
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::{Command, editor};
use slint::ComponentHandle;
use std::fs;
use std::path::{Path, PathBuf};

/// CI runs this again with STICK_DIR on real exFAT and FAT32 drives.
fn folder() -> PathBuf {
    let stick = std::env::var_os("STICK_DIR").map(PathBuf::from);
    let place = stick
        .clone()
        .unwrap_or_else(|| env!("CARGO_TARGET_TMPDIR").into());
    let folder = place.join(format!("usb-stick-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    if stick.is_some() {
        let one = folder.join("one");
        fs::write(&one, "one").unwrap();
        let link = fs::hard_link(&one, folder.join("two"));
        assert!(link.is_err(), "a drive with hard links proves nothing");
        fs::remove_file(one).unwrap();
    }
    folder
}

/// What is in the folder, without the files where macOS keeps its marks.
fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .filter(|name| !name.starts_with("._"))
        .collect();
    names.sort();
    names
}

#[test]
fn a_presentation_is_saved_and_exported() {
    i_slint_backend_testing::init_no_event_loop();
    let folder = folder();
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ui = editor(deck, None).unwrap();
    ui.set_ui_rtl(false);
    ui.show().unwrap();
    let text = |name: &str| slint::SharedString::from(folder.join(name).to_str().unwrap());
    // A path that was typed, one from the system's window, and a copy.
    assert!(
        ui.invoke_save_to(text("typed.pptx"), false),
        "{}",
        ui.get_error()
    );
    assert!(
        ui.invoke_save_over(text("copy.pptx"), true),
        "{}",
        ui.get_error()
    );
    assert!(
        ui.invoke_save_over(text("deck.pptx"), false),
        "{}",
        ui.get_error()
    );
    assert!(!ui.get_dirty());
    let all = ["copy.pptx", "deck.pptx", "typed.pptx"];
    assert_eq!(names(&folder), all);
    // Ctrl+S goes on in the new file, more than once.
    let file = folder.join("deck.pptx");
    for _ in 0..3 {
        let before = fs::read(&file).unwrap();
        ui.invoke_action(Command::TextBox);
        assert!(ui.get_dirty());
        ui.invoke_save_current(false);
        assert!(
            !ui.get_dirty(),
            "{}{}",
            ui.get_error(),
            ui.get_save_warning()
        );
        let after = fs::read(&file).unwrap();
        assert_ne!(after, before);
        shara2e7_core::open(&after).unwrap();
        assert_eq!(names(&folder), all);
    }
    // And a new name can replace a file.
    assert!(
        ui.invoke_save_over(text("copy.pptx"), false),
        "{}",
        ui.get_error()
    );
    assert_eq!(
        fs::read(folder.join("copy.pptx")).unwrap(),
        fs::read(&file).unwrap()
    );
    assert_eq!(names(&folder), all);
    fs::remove_dir_all(folder).unwrap();
}
