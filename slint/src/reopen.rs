// SPDX-License-Identifier: MPL-2.0
//! The window of a start of the app, and what comes back after an update.
//!
//! `maktab_kit::update::reopen` keeps one record for each window an update
//! closed: its file, and the view written by [`view`].
use crate::{
    EditorWindow, editor, editor::open_deck_with, editor_with_updater, launch,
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
/// an update closed, or on a blank one, with the look that [`launch::look`]
/// finds in the arguments. Only a start without arguments brings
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
            Ok((deck, document)) => open_deck_with(deck, Some(file), document, updates)?,
            Err(error) if picture => return Err(error),
            Err(error) => {
                tracing::warn!(%error, "could not read the presentation");
                let ui = blank(updates)?;
                ui.set_unread_document(name(&file));
                ui
            }
        },
        None => bring_back(closed, failed, updates)?,
    };
    if let (Some(look), _) = launch::look(args) {
        look.apply(&ui);
    }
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
    // Read it before the window takes `updates`.
    let ui = match read(&path) {
        Ok((deck, document)) => {
            let ui = open_deck_with(deck, Some(path), document, updates)?;
            restore(&ui, &view);
            ui
        }
        Err(error) => {
            tracing::warn!(%error, "a presentation did not come back after the update");
            let ui = blank(updates)?;
            restore_look(&ui, &view);
            ui.set_lost_document(name(&path));
            ui
        }
    };
    ui.set_lost_windows(failed);
    Ok(ui)
}

fn blank(updates: Option<UpdateInjection>) -> Result<EditorWindow> {
    let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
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
fn read(path: &Path) -> Result<(shara2e7_core::Deck, Document)> {
    restore_missing(path);
    let mut data = vec![];
    File::open(path)?
        .take(shara2e7_core::MAX_INPUT as u64 + 1)
        .read_to_end(&mut data)?;
    let deck = shara2e7_core::open(&data)?;
    anyhow::ensure!(
        !deck.is_empty() && deck.slide(0).is_some(),
        "empty presentation"
    );
    Ok((deck, Document::from_input(path, data)))
}

/// The slide, zoom, scroll, language and appearance of the window.
pub(crate) fn view(ui: &EditorWindow) -> String {
    format!(
        "1 {} {} {} {} {} {}",
        ui.get_current(),
        ui.get_zoom(),
        ui.get_pan_x(),
        ui.get_pan_y(),
        ui.get_ui_rtl(),
        ui.get_dark()
    )
}

struct View {
    slide: i32,
    zoom: i32,
    pan: [f32; 2],
    rtl: bool,
    dark: bool,
}

fn parse(view: &str) -> Option<View> {
    let parts: Vec<&str> = view.split(' ').collect();
    let ["1", slide, zoom, x, y, rtl, dark] = parts[..] else {
        return None;
    };
    Some(View {
        slide: slide.parse().ok()?,
        zoom: zoom.parse().ok()?,
        pan: [x.parse().ok()?, y.parse().ok()?],
        rtl: rtl.parse().ok()?,
        dark: dark.parse().ok()?,
    })
}

fn restore_look(ui: &EditorWindow, text: &str) -> Option<View> {
    let view = parse(text)?;
    ui.set_ui_rtl(view.rtl);
    ui.set_dark(view.dark);
    Some(view)
}

/// The presentation may have changed since: a slide or a place that is not
/// there any more gives the nearest one.
fn restore(ui: &EditorWindow, text: &str) {
    let Some(view) = restore_look(ui, text) else {
        return;
    };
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
        ui.set_ui_rtl(false);
        ui.set_dark(true);
        let saved = view(&ui);
        let back = open();
        back.set_ui_rtl(true);
        restore(&back, &saved);
        assert_eq!(back.get_current(), 3);
        assert_eq!(back.get_zoom(), 175);
        assert_eq!((back.get_pan_x(), back.get_pan_y()), (-120.5, 33.25));
        assert!(!back.get_ui_rtl() && back.get_dark() && !back.get_dirty());

        // The presentation got shorter, or the text is not one of ours.
        restore(&back, "1 900 9000 1e30 NaN true false");
        assert_eq!((back.get_current(), back.get_zoom()), (4, 300));
        assert_eq!((back.get_pan_x(), back.get_pan_y()), (960., 0.));
        let before = view(&back);
        for text in [
            "",
            "2 0 100 0 0 true true",
            "1 0 100 0 0 true",
            "1 x 1 1 1 1 1",
        ] {
            restore(&back, text);
            assert_eq!(view(&back), before, "{text:?}");
        }
    }
}
