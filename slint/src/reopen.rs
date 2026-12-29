// SPDX-License-Identifier: MPL-2.0
//! The window of a start of the app, and what comes back after an update.
//!
//! `maktab_kit::update::reopen` keeps one record for each window an update
//! closed: its file, and the view written by [`view`].
use crate::{
    EditorWindow, editor, editor::open_deck_with, editor_with_updater, launch, shared,
    update::UpdateInjection,
};
use anyhow::Result;
use maktab_kit::{
    store::{Document, restore_missing},
    update::{UpdateConfig, UpdateError, reopen},
};
use shara2e7_core::edit::{DeckSession, SlideAspect};
use slint::winit_030::{WinitWindowAccessor, winit::window::UserAttentionType};
use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

/// The window of a start of the app with `args`: on `file`, on a presentation
/// an update closed, or on a blank one. Only a start without arguments brings
/// presentations back; the Kit starts the app again for each further one.
///
/// A file that cannot be read gives a blank window that says so: whoever
/// opened it from the desktop or from another window sees no terminal. The
/// window then has no document path.
pub fn start_window(
    args: &[OsString],
    file: Option<PathBuf>,
    config: impl FnOnce() -> Result<UpdateConfig, UpdateError>,
    updates: Option<UpdateInjection>,
) -> Result<EditorWindow> {
    // A picture of a file is a command of the terminal, not a window.
    let picture = file
        .as_ref()
        .is_some_and(|file| args.last().is_none_or(|last| last != file.as_os_str()));
    let (closed, failed) = match (&file, args) {
        // The file opens now: it does not come back a second time.
        (Some(file), _) if !picture => reopen::plain_start(&[file], config),
        (None, []) => reopen::plain_start(args, config),
        _ => (None, false),
    };
    let ui = match file {
        // Read it before the window takes `updates`.
        Some(file) => match read(&file) {
            Ok((Some(deck), document)) => open_deck_with(deck, Some(file), document, updates)?,
            Ok((None, document)) => crate::editor::locked_file(file, document, updates)?,
            Err(error) if picture => return Err(error),
            Err(error) => {
                tracing::warn!(%error, "could not read the presentation");
                let ui = blank(updates)?;
                ui.set_unread_document(name(&file));
                ui
            }
        },
        None => {
            if let Some(spec) = args
                .first()
                .and_then(|a| a.to_str())
                .and_then(|s| s.strip_prefix("--window=template-"))
                && let Some((index, lang)) = spec.split_once('-')
            {
                let deck = DeckSession::from_template(
                    SlideAspect::Widescreen16x9,
                    index.parse()?,
                    lang == "ar",
                )?;
                fresh(deck, updates)?
            } else {
                bring_back(closed, failed, updates)?
            }
        }
    };
    launch::install(&ui);
    Ok(ui)
}

fn bring_back(
    closed: Option<(PathBuf, String)>,
    failed: bool,
    updates: Option<UpdateInjection>,
) -> Result<EditorWindow> {
    let Some((path, view)) = closed else {
        let ui = blank(updates)?;
        ui.set_lost_windows(failed);
        return Ok(ui);
    };
    // Before the window, which already says something in its language.
    let view = parse(&view);
    if let Some((rtl, dark)) = view.as_ref().and_then(|view| view.look) {
        shared::hand_over(rtl, dark);
    }
    // Read it before the window takes `updates`.
    let ui = match read(&path) {
        Ok((None, document)) => crate::editor::locked_file(path, document, updates)?,
        Ok((Some(deck), document)) => {
            let ui = open_deck_with(deck, Some(path), document, updates)?;
            if let Some(view) = view {
                restore(&ui, view);
            }
            ui
        }
        Err(error) => {
            tracing::warn!(%error, "a presentation did not come back after the update");
            let ui = blank(updates)?;
            ui.set_lost_document(name(&path));
            ui
        }
    };
    ui.set_lost_windows(failed);
    Ok(ui)
}

fn blank(updates: Option<UpdateInjection>) -> Result<EditorWindow> {
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
    fresh(deck, updates)
}
fn fresh(deck: DeckSession, updates: Option<UpdateInjection>) -> Result<EditorWindow> {
    match updates {
        Some(updates) => editor_with_updater(deck, None, updates),
        None => editor(deck, None),
    }
}

fn name(path: &Path) -> slint::SharedString {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().as_ref().into()
}

/// The presentation, and the bytes that Ctrl+S compares with the file.
fn read(path: &Path) -> Result<(Option<shara2e7_core::Deck>, Document)> {
    restore_missing(path);
    let mut data = vec![];
    File::open(path)?
        .take(shara2e7_core::MAX_INPUT as u64 + 1)
        .read_to_end(&mut data)?;
    if shara2e7_core::protection::encrypted(&data) {
        return Ok((None, Document::from_input(path, data)));
    }
    let deck = crate::editor::open_presentation_bytes(Some(path), &data)?;
    anyhow::ensure!(
        !deck.is_empty() && deck.slide(0).is_some(),
        "empty presentation"
    );
    Ok((Some(deck), Document::from_input(path, data)))
}

/// The slide, zoom and scroll of the window. Language and theme are in the
/// shared settings.
pub(crate) fn view(ui: &EditorWindow) -> String {
    format!(
        "2 {} {} {} {}",
        ui.get_current(),
        ui.get_zoom(),
        ui.get_pan_x(),
        ui.get_pan_y()
    )
}

struct View {
    slide: i32,
    zoom: i32,
    pan: [f32; 2],
    /// Whether the window was in Arabic, and dark: from a version before the
    /// shared settings.
    look: Option<(bool, bool)>,
}

fn parse(view: &str) -> Option<View> {
    let parts: Vec<&str> = view.split(' ').collect();
    let (place, look) = match parts[..] {
        ["1", ref place @ .., rtl, dark] => (place, Some((rtl.parse().ok()?, dark.parse().ok()?))),
        ["2", ref place @ ..] => (place, None),
        _ => return None,
    };
    let [slide, zoom, x, y] = *place else {
        return None;
    };
    Some(View {
        slide: slide.parse().ok()?,
        zoom: zoom.parse().ok()?,
        pan: [x.parse().ok()?, y.parse().ok()?],
        look,
    })
}

/// Go back to the view that [`view`] wrote down.
pub(crate) fn restore_view(ui: &EditorWindow, text: &str) {
    if let Some(view) = parse(text) {
        restore(ui, view);
    }
}

/// The presentation may have changed since: a slide or a place that is not
/// there any more gives the nearest one.
fn restore(ui: &EditorWindow, view: View) {
    ui.set_zoom(view.zoom.clamp(25, 300));
    let limit = |value: f32, size: f32| {
        if value.is_finite() {
            value.clamp(-size, size)
        } else {
            0.
        }
    };
    ui.set_pan_x(limit(view.pan[0], ui.get_page_width()));
    ui.set_pan_y(limit(view.pan[1], ui.get_page_height()));
    ui.invoke_navigate(view.slide.clamp(0, ui.get_count() - 1));
}

/// Another window asks this one to save. It may be minimized or covered.
pub(crate) fn raise(window: &slint::Window) {
    window.with_winit_window(|w| {
        w.set_minimized(false);
        w.focus_window();
        w.request_user_attention(Some(UserAttentionType::Informational));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use maktab_kit::{
        settings,
        shared::{Choices, Language, Store, Theme},
    };

    #[test]
    fn a_view_comes_back_and_a_damaged_one_is_ignored() {
        i_slint_backend_testing::init_no_event_loop();
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        for _ in 0..4 {
            deck.add_slide(None, shara2e7_core::edit::SlideLayoutKind::Blank, false)
                .unwrap();
        }
        deck.mark_clean();
        let open = || editor(deck.clone(), None).unwrap();
        let ui = open();
        ui.invoke_navigate(3);
        ui.set_zoom(175);
        ui.set_pan_x(-120.5);
        ui.set_pan_y(33.25);
        let saved = view(&ui);
        let back = open();
        restore(&back, parse(&saved).unwrap());
        assert_eq!(back.get_current(), 3);
        assert_eq!(back.get_zoom(), 175);
        assert_eq!((back.get_pan_x(), back.get_pan_y()), (-120.5, 33.25));
        assert!(!back.get_dirty());

        // The presentation got shorter, or the text is not one of ours.
        let old = parse("1 900 9000 1e30 NaN true false").unwrap();
        assert_eq!(old.look, Some((true, false)));
        restore(&back, old);
        assert_eq!((back.get_current(), back.get_zoom()), (4, 300));
        assert_eq!((back.get_pan_x(), back.get_pan_y()), (960., 0.));
        for text in [
            "",
            "2 0 100 0 0 true true",
            "3 0 100 0 0",
            "2 0 100 0",
            "1 0 100 0 0 true",
            "1 x 1 1 1 1 1",
        ] {
            assert!(parse(text).is_none(), "{text:?}");
        }
    }

    /// Start after an update, with `chosen` in the shared settings and `view`
    /// from the window the old version closed. Returns whether the window is
    /// in Arabic, whether it is dark, and what the settings say then.
    fn start_after_update(name: &str, chosen: Choices, view: &str) -> (bool, bool, Choices) {
        let home = std::env::temp_dir().join(format!("shara2e7-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let (folder, view) = (home.clone(), view.to_string());
        // Settings are kept per thread, so each start is a thread of its own.
        let seen = std::thread::spawn(move || {
            i_slint_backend_testing::init_no_event_loop();
            let store = Store::at(&folder);
            if !chosen.is_empty() {
                store.change(&chosen).unwrap();
            }
            settings::start_in(Some(Store::at(&folder)), Choices::default());
            // The file is gone: its window also says something.
            let ui = bring_back(Some((folder.join("gone.pptx"), view)), false, None).unwrap();
            assert_eq!(ui.get_lost_document(), "gone.pptx");
            let kept = store.read().unwrap_or_default();
            (ui.get_ui_rtl(), ui.get_dark(), kept)
        })
        .join()
        .unwrap();
        let _ = std::fs::remove_dir_all(&home);
        seen
    }

    fn choices(language: Option<Language>, theme: Option<Theme>) -> Choices {
        Choices {
            language,
            theme,
            ..Choices::default()
        }
    }

    #[test]
    fn only_what_differs_from_the_old_defaults_is_handed_over() {
        let none = Choices::default();
        let (rtl, dark, kept) = start_after_update("both", none, "1 0 100 0 0 false true");
        assert!(!rtl && dark);
        assert_eq!(kept, choices(Some(Language::English), Some(Theme::Dark)));
        // Arabic and light were on screen whatever the system said.
        let (_, _, kept) = start_after_update("neither", none, "1 0 100 0 0 true false");
        assert_eq!(kept, none);
        let (_, dark, kept) = start_after_update("dark", none, "1 0 100 0 0 true true");
        assert!(dark);
        assert_eq!(kept, choices(None, Some(Theme::Dark)));
        // From this version on, a window on screen says nothing about choices.
        let (_, _, kept) = start_after_update("later", none, "2 0 100 0 0");
        assert_eq!(kept, none);
    }

    #[test]
    fn a_shared_choice_wins_over_an_older_version() {
        let chosen = choices(Some(Language::Arabic), Some(Theme::Light));
        let old = "1 0 100 0 0 false true";
        assert_eq!(
            start_after_update("chosen", chosen, old),
            (true, false, chosen)
        );
        // Only one of the two is chosen: the other is handed over.
        let light = choices(None, Some(Theme::Light));
        let both = choices(Some(Language::English), Some(Theme::Light));
        assert_eq!(
            start_after_update("light", light, old),
            (false, false, both)
        );
    }
}
