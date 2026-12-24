// SPDX-License-Identifier: MPL-2.0
//! What Shara2e7 shares with the other Maktab apps: the Settings window, whose
//! language, theme and dark page are one choice for all of them, and the help
//! window with the guide of `docs/guide`.
use crate::{EditorWindow, chrome::APP, dark, launch, reopen};
use maktab_kit::settings::{self, Look};
use maktab_kit::shared::{Choices, Language, Theme};
use slint::{Color, ComponentHandle};
use std::path::PathBuf;

/// The user guide, checked and embedded by `build.rs`.
static GUIDE: maktab_kit::guide::Source = include!(concat!(env!("OUT_DIR"), "/guide.rs"));

/// Where "Open online" finds the same guide.
const SITE: &str = "https://shara2e7.hamzalabs.dev";

/// Read the shared choices once. Tests keep theirs in memory and start in
/// Arabic and light, unless they name a folder of their own: they never see or
/// change the choices of the person at the computer.
fn start() {
    if settings::active() {
        return;
    }
    let testing = cfg!(any(test, feature = "test-settings"));
    if testing && std::env::var_os("MAKTAB_SETTINGS_DIR").is_none() {
        settings::start_in(
            None,
            Choices {
                language: Some(Language::Arabic),
                theme: Some(Theme::Light),
                ..Choices::default()
            },
        );
        return;
    }
    forget_default_page(&page_files());
    settings::start(Choices::default());
}

/// Where the versions before the shared settings kept the white page: the
/// folder of the app, and before 0.1.28 the one of the suite.
fn page_files() -> Vec<PathBuf> {
    let old = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
    };
    let own = launch::data_folder().map(|folder| folder.join("page-view"));
    let old = old.map(|folder| folder.join("Maktab").join("Shara2e7").join("page-view"));
    own.into_iter().chain(old).collect()
}

/// The Kit hands the page of these `files`, the newest first, over to the
/// shared settings. Going back from the white page wrote down the dark one,
/// which was the default: that is no choice for the other apps.
fn forget_default_page(files: &[PathBuf]) {
    let number = |file: &PathBuf| -> Option<i32> {
        let kept = std::fs::read_to_string(file).ok()?.trim().parse().ok()?;
        (-3..=3).contains(&kept).then_some(kept).filter(|n| *n != 0)
    };
    if files.iter().find_map(number) != Some(1) {
        return;
    }
    // The older one first: alone, it would count again.
    for file in files.iter().rev() {
        if let Err(error) = std::fs::remove_file(file)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return;
        }
    }
}

/// A version from before the shared settings closed for the update to this one
/// with these on screen. They count only where no Maktab app has a choice yet.
/// That version always started in Arabic and light, whatever the system said,
/// so only English and dark were chosen by someone.
pub(crate) fn hand_over(rtl: bool, dark: bool) {
    start();
    settings::start(Choices {
        language: (!rtl).then_some(Language::English),
        theme: dark.then_some(Theme::Dark),
        ..Choices::default()
    });
}

/// Give a window the shared Settings and help. From here on it follows the
/// shared choices.
pub(crate) fn install(ui: &EditorWindow) {
    start();
    ui.on_toggle_theme(|| {
        settings::toggle_theme();
    });
    ui.on_toggle_language(|| {
        settings::toggle_language();
    });
    ui.on_page_chosen(|white| {
        if let Some(look) = settings::look() {
            let page = look.page.abs();
            settings::choose_page(if white { -page } else { page });
        }
    });
    maktab_kit::install_settings! {
        ui: *ui, app: APP, types: crate, window: SettingsWindow,
        applied: |ui: &EditorWindow, look: &Look| {
            let [r, g, b] = dark::paper(look.page).page;
            ui.set_dark_paper(Color::from_rgb_u8(r, g, b));
            ui.set_dark_page(look.page.abs());
            ui.set_white_page(look.page < 0);
        },
    }
    let weak = ui.as_weak();
    maktab_kit::install_help! {
        ui: *ui, app: APP, types: crate, guide: &GUIDE,
        site: SITE,
        // The same question as for a link on a slide, in the window of the app.
        online: move |address: &str| {
            if let Some(ui) = weak.upgrade() {
                ui.invoke_ask_online(address.into());
                reopen::raise(ui.window());
            }
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_page_that_is_not_the_old_default_is_handed_over() {
        let dir = std::env::temp_dir().join(format!("shara2e7-pages-{}", std::process::id()));
        let files = [dir.join("own"), dir.join("old")];
        let read = |file: &PathBuf| std::fs::read_to_string(file).ok();
        for (own, old, left) in [
            // White stays, and so does what is not ours to judge.
            (Some("-1"), None, [Some("-1"), None]),
            (None, Some("-1"), [None, Some("-1")]),
            (Some("?"), Some("-1"), [Some("?"), Some("-1")]),
            // Dark again after white, and an older white that must not return.
            (Some("1"), None, [None, None]),
            (Some("1"), Some("-1"), [None, None]),
            (None, Some("1"), [None, None]),
            (None, None, [None, None]),
        ] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            for (file, text) in files.iter().zip([own, old]) {
                if let Some(text) = text {
                    std::fs::write(file, text).unwrap();
                }
            }
            forget_default_page(&files);
            let after = [read(&files[0]), read(&files[1])];
            assert_eq!(after, left.map(|t| t.map(String::from)), "{own:?} {old:?}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
