// SPDX-License-Identifier: MPL-2.0
//! The editor window of Shara2e7. Import Slides from viewer.slint to embed the
//! viewer in another app.
mod chrome;
pub mod clipboard;
mod composing;
pub mod dark;
mod download_mark;
mod editor;
#[cfg(test)]
mod icons_tests;
pub mod launch;
pub mod leaving;
mod picker;
pub mod reopen;
mod screen;
mod shared;
#[cfg(test)]
mod shots_tests;
use maktab_kit::store;
/// Put back a file that an interrupted save left without its name.
pub use maktab_kit::store::restore_missing;
#[cfg(test)]
mod titlebar_tests;
pub mod update;
mod words;
pub use editor::{
    editor, editor_with_clipboard, editor_with_updater, import_deck, keep_last_copy,
    keep_no_unsaved_work, keep_unsaved_work_in, open_deck, open_editor, open_file, print,
};

use anyhow::Result;
use shara2e7_core::{Deck, Slide};
use slint::winit_030::{WinitWindowAccessor, winit};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};

// The windows are compiled by build.rs from app.slint, with the Maktab-Kit
// chrome as the `@maktab-kit` library.
slint::include_modules!();

/// Register the UI font before reading presentations or starting layout workers.
pub fn document_fonts() -> anyhow::Result<()> {
    shara2e7_core::register_alexandria(&ALEXANDRIA)
        .map_err(|_| anyhow::anyhow!("invalid Alexandria font"))
}

pub fn image(slide: &Slide, edge: u32) -> Result<Image> {
    let buffer = buffer(slide, edge)?;
    Ok(Image::from_rgba8_premultiplied(buffer))
}
fn next(deck: &Deck, from: i32, delta: i32, skip: bool) -> Option<i32> {
    let mut i = from;
    if delta == 0 {
        return None;
    }
    let len = deck.len();
    loop {
        i = i.checked_add(delta.signum())?;
        if i < 0 || (i as usize) >= len {
            return None;
        }
        if !skip || !deck.is_hidden(i as usize) {
            return Some(i);
        }
    }
}
fn secondary<T: PartialEq>(current: Option<T>, mut monitors: impl Iterator<Item = T>) -> Option<T> {
    let here = current?;
    monitors.find(|m| m != &here)
}

fn show_audience(host: &slint::Window, audience: &Audience) -> Result<()> {
    audience.show()?;
    let other = host
        .with_winit_window(|w| secondary(w.current_monitor(), w.available_monitors()))
        .flatten();
    audience.window().with_winit_window(|w| {
        // With no distinct monitor the regular movable window stays visible.
        w.set_fullscreen(other.map(|m| winit::window::Fullscreen::Borderless(Some(m))));
        w.focus_window();
    });
    Ok(())
}

fn hide_audience(audience: &Audience) {
    audience.window().set_fullscreen(false);
    audience
        .window()
        .with_winit_window(|w| w.set_fullscreen(None));
    let _ = audience.hide();
}

#[test]
fn audience_fullscreen_requires_a_distinct_monitor() {
    assert_eq!(secondary(Some(1), [1, 2].into_iter()), Some(2));
    assert_eq!(secondary(Some(2), [1, 2].into_iter()), Some(1));
    assert_eq!(secondary(Some(1), [1].into_iter()), None);
    assert_eq!(secondary(None, [1, 2].into_iter()), None);
}

type Buffer = SharedPixelBuffer<Rgba8Pixel>;
fn buffer(slide: &Slide, edge: u32) -> Result<Buffer> {
    raster(slide, edge, &|| false)
}
fn raster(slide: &Slide, edge: u32, cancel: &dyn Fn() -> bool) -> Result<Buffer> {
    let pix = shara2e7_render::render_cancellable(slide, edge, cancel)?;
    Ok(Buffer::clone_from_slice(
        pix.data(),
        pix.width(),
        pix.height(),
    ))
}
#[test]
fn alexandria_has_one_backing_array() {
    document_fonts().unwrap();
    let binary = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    // Search for the complete face. Skip near-matches in unrelated resources.
    let mut copies = 0;
    for (i, &byte) in binary.iter().enumerate() {
        if byte == ALEXANDRIA[0] && binary[i..].starts_with(&ALEXANDRIA) {
            copies += 1;
        }
    }
    assert_eq!(copies, 1);
}
