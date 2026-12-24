// SPDX-License-Identifier: MPL-2.0
//! The page a user chose before Shara2e7 shared its settings with the other
//! Maktab apps. Each start is a process of its own, with folders of its own.
use maktab_kit::shared::{Choices, DarkPage, Store, Theme};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use shara2e7_slint::editor;
use std::{path::Path, process::Command};

const CASE: &str = "SHARA2E7_TEST_WHITE";

#[test]
fn a_white_page_from_an_older_version_stays_white() {
    if let Ok(white) = std::env::var(CASE) {
        i_slint_backend_testing::init_no_event_loop();
        let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let ui = editor(deck, None).unwrap();
        assert_eq!(ui.get_white_page().to_string(), white);
        assert_eq!(ui.get_page_shade(), if white == "true" { 0 } else { 1 });
        return;
    }
    let home = std::env::temp_dir().join(format!("shara2e7-old-page-{}", std::process::id()));
    let dark = Choices {
        theme: Some(Theme::Dark),
        ..Choices::default()
    };
    let white = |white: bool| Choices {
        dark_page: Some(DarkPage::from_number(1).unwrap()),
        dark_pages: Some(!white),
        ..dark
    };
    for (kept, chosen, after) in [
        // White, dark again after white, a damaged file, and no file.
        (Some("-1"), dark, white(true)),
        (Some("1"), dark, dark),
        (Some("?"), dark, dark),
        (None, dark, dark),
        // Another app has a choice already.
        (Some("-1"), white(false), white(false)),
    ] {
        let _ = std::fs::remove_dir_all(&home);
        // The folder of the app's data, wherever this system has it.
        for base in ["", "Library/Application Support", ".local/share"] {
            let folder = home.join(base).join("Shara2e7");
            std::fs::create_dir_all(&folder).unwrap();
            if let Some(text) = kept {
                std::fs::write(folder.join("page-view"), text).unwrap();
            }
        }
        let shared = Store::at(home.join("shared"));
        shared.change(&chosen).unwrap();
        // The second start finds what the first one left.
        for _ in 0..2 {
            start(&home, after.dark_pages == Some(false));
            assert_eq!(shared.read().unwrap(), after, "the old file says {kept:?}");
        }
    }
    let _ = std::fs::remove_dir_all(&home);
}

fn start(home: &Path, white: bool) {
    let run = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "a_white_page_from_an_older_version_stays_white"])
        .env(CASE, white.to_string())
        .env("MAKTAB_SETTINGS_DIR", home.join("shared"))
        .env("HOME", home)
        .env("LOCALAPPDATA", home)
        .env("XDG_DATA_HOME", home)
        .env("APPDATA", home.join("roaming"))
        .env("XDG_CONFIG_HOME", home.join("roaming"))
        .status();
    assert!(run.unwrap().success());
}
