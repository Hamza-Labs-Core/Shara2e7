//! Import Slides from viewer.slint for embedding, or bind a deck to ViewerWindow.
use anyhow::{Result, ensure};
use shara2e7_core::{Deck, Slide};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode};
use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

slint::slint! {
 #[edition = "1.19"]
 import { Slides } from "src/viewer.slint";
 export component ViewerWindow inherits Window {
    title: "شرائح  •  Shara2e7";
    preferred-width: 1120px;
    preferred-height: 740px;
    forward-focus: view;
    in property <image> frame;
    in property <image> preview;
    in property <string> notes;
    in property <string> elapsed;
    in property <int> current;
    in property <int> count;
    in property <bool> presenting;
    in-out property <bool> dark;
    callback navigate(int);
    callback step(int);
    callback present();
    callback hit(float,float);
    callback link(string);
    pure callback thumbnail(int) -> image;
    pure callback hidden(int) -> bool;
    view := Slides {
        frame: root.frame; preview: root.preview;
        notes: root.notes; elapsed: root.elapsed;
        current: root.current; count: root.count;
        presenting: root.presenting; dark <=> root.dark;
        navigate(i) => { root.navigate(i); }
        step(d) => { root.step(d); }
        present => { root.present(); }
        hit(x,y) => { root.hit(x,y); }
        thumbnail(i) => { return root.thumbnail(i); }
        hidden(i) => { return root.hidden(i); }
    }
 }
}
pub fn image(slide: &Slide, edge: u32) -> Result<Image> {
    let pix = shara2e7_render::render(slide, edge)?;
    let buffer =
        SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(pix.data(), pix.width(), pix.height());
    Ok(Image::from_rgba8_premultiplied(buffer))
}
fn next(deck: &Deck, from: i32, delta: i32, skip: bool) -> Option<i32> {
    let mut i = from;
    if delta == 0 {
        return None;
    }
    loop {
        i = i.checked_add(delta.signum())?;
        let slide = deck.slides.get(i as usize)?;
        if !skip || !slide.hidden {
            return Some(i);
        }
    }
}
fn select(ui: &ViewerWindow, deck: &Deck, i: i32) -> Result<()> {
    let Some(slide) = deck.slides.get(i as usize) else {
        return Ok(());
    };
    let frame = image(slide, 2048)?;
    let preview = if ui.get_presenting() {
        next(deck, i, 1, true).and_then(|j| image(&deck.slides[j as usize], 512).ok())
    } else {
        None
    };
    ui.set_frame(frame);
    ui.set_preview(preview.unwrap_or_default());
    ui.set_notes(slide.notes.as_str().into());
    ui.set_current(i);
    Ok(())
}
/// The host decides whether to open untrusted targets received through on_link.
pub fn viewer(deck: Deck) -> Result<ViewerWindow> {
    ensure!(!deck.slides.is_empty(), "empty presentation");
    let ui = ViewerWindow::new()?;
    let deck = Rc::new(deck);
    let cache = RefCell::new(vec![None; deck.slides.len()]);
    let slides = deck.clone();
    ui.on_thumbnail(move |i| {
        let mut cache = cache.borrow_mut();
        let Some(entry) = cache.get_mut(i as usize) else {
            return Image::default();
        };
        entry
            .get_or_insert_with(|| image(&slides.slides[i as usize], 160).unwrap_or_default())
            .clone()
    });
    let slides = deck.clone();
    ui.on_hidden(move |i| slides.slides.get(i as usize).is_some_and(|s| s.hidden));
    ui.set_count(deck.slides.len() as i32);
    select(&ui, &deck, 0)?;
    let weak = ui.as_weak();
    let slides = deck.clone();
    ui.on_navigate(move |i| {
        if let Some(ui) = weak.upgrade() {
            if ui.get_presenting() && ui.invoke_hidden(i) {
                return;
            }
            if let Err(e) = select(&ui, &slides, i) {
                ui.set_notes(e.to_string().into())
            }
        }
    });
    let weak = ui.as_weak();
    let slides = deck.clone();
    ui.on_step(move |d| {
        if let Some(ui) = weak.upgrade() {
            if let Some(i) = next(&slides, ui.get_current(), d, ui.get_presenting()) {
                ui.invoke_navigate(i)
            }
        }
    });
    let weak = ui.as_weak();
    let slides = deck.clone();
    ui.on_hit(move |x, y| {
        if let Some(ui) = weak.upgrade() {
            let p = &slides.slides[ui.get_current() as usize].page;
            if let Some(url) = p.hit(x * p.width, y * p.height) {
                ui.invoke_link(url.into())
            }
        }
    });
    let weak = ui.as_weak();
    let timer = Timer::default();
    ui.on_present(move || {
        if let Some(ui) = weak.upgrade() {
            let active = !ui.get_presenting();
            let mut i = ui.get_current();
            if active && ui.invoke_hidden(i) {
                let Some(j) = next(&deck, i, 1, true).or_else(|| next(&deck, -1, 1, true)) else {
                    return;
                };
                i = j;
            }
            ui.set_presenting(active);
            ui.window().set_fullscreen(active);
            if active {
                let weak = ui.as_weak();
                let start = Instant::now();
                ui.set_elapsed("00:00".into());
                timer.start(TimerMode::Repeated, Duration::from_secs(1), move || {
                    if let Some(ui) = weak.upgrade() {
                        let t = start.elapsed().as_secs();
                        ui.set_elapsed(format!("{:02}:{:02}", t / 60, t % 60).into())
                    }
                });
            } else {
                timer.stop()
            }
            ui.invoke_navigate(i);
        }
    });
    Ok(ui)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn slide(hidden: bool) -> Slide {
        Slide {
            page: shara2e7_core::Page::new("", 640., 360.),
            hidden,
            notes: String::new(),
            paragraphs: vec![],
        }
    }
    #[test]
    fn presenter_omits_hidden_slides_in_both_directions() {
        let deck = Deck {
            slides: vec![slide(false), slide(true), slide(false)],
            ..Deck::default()
        };
        assert_eq!(next(&deck, 0, 1, false), Some(1));
        assert_eq!(next(&deck, 0, 1, true), Some(2));
        assert_eq!(next(&deck, 2, -1, true), Some(0));
        assert_eq!(next(&deck, 0, -1, true), None);
        assert_eq!(next(&deck, 2, 1, true), None);
    }
}
