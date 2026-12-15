// SPDX-License-Identifier: MPL-2.0
//! Import Slides from viewer.slint for embedding, or bind a deck to ViewerWindow.
use anyhow::{Result, ensure};
use shara2e7_core::{Deck, Slide};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer, Timer, TimerMode};
use std::{
    cell::RefCell,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

slint::slint! {
 #[edition = "1.19"]
 import { Slides } from "src/viewer.slint";
 import { AboutSlint, Button } from "std-widgets.slint";
 export component Audience inherits Window {
    title: "شرائح";
    background: black;
    in property <image> frame;
    callback step(int);
    callback finish();callback boundary(bool);
    forward-focus: input;
    Image {source:root.frame;image-fit:contain;}
    input := FocusScope {
        key-pressed(event) => {
            if(event.text==Key.Home||event.text==Key.End){root.boundary(event.text==Key.End);return accept;}
            if(event.text==Key.Escape || event.text==Key.F5){root.finish();return accept;}
            if(event.text==Key.RightArrow || event.text==Key.PageDown || event.text==Key.DownArrow || event.text=="n" || event.text=="N" || event.text==Key.Return || event.text==" "){root.step(1);return accept;}
            if(event.text==Key.LeftArrow || event.text==Key.PageUp || event.text==Key.UpArrow || event.text=="p" || event.text=="P"){root.step(-1);return accept;}
            return reject;
        }
    }
 }
 export component ViewerWindow inherits Window {
    title: "شرائح  •  Shara2e7";
    preferred-width: 1120px;
    preferred-height: 740px;
    forward-focus: view;
    in property <image> frame;
    in property <image> preview;
    in property <string> notes;
    in property <string> error;
    in property <int> epoch;
    callback boundary(bool);
    callback display(image);
    callback cache(int,image);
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
    about := PopupWindow {
        x: (root.width - self.width)/2; y: (root.height - self.height)/2;
        width: min(460px,root.width); height: min(400px,root.height);
        Rectangle { background: white; }
        VerticalLayout {
            padding: 18px;
            Text { text: "حول شرائح"; font-size: 20px; horizontal-alignment: right; }
            AboutSlint {}
            Button { text: "إغلاق"; clicked => { about.close(); } }
        }
    }
    view := Slides {
        error:root.error;
        boundary(last) => { root.boundary(last); }
        about => { about.show(); }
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
    let buffer = buffer(slide, edge)?;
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
enum Task {
    Frame {
        index: usize,
        generation: u64,
        preview: Option<usize>,
    },
    Thumbnail(usize),
}
type Buffer = SharedPixelBuffer<Rgba8Pixel>;
fn buffer(slide: &Slide, edge: u32) -> Result<Buffer> {
    let pix = shara2e7_render::render(slide, edge)?;
    Ok(Buffer::clone_from_slice(
        pix.data(),
        pix.width(),
        pix.height(),
    ))
}
/// The host decides whether to open untrusted targets received through on_link.
pub fn viewer(deck: Deck) -> Result<ViewerWindow> {
    ensure!(!deck.slides.is_empty(), "empty presentation");
    let ui = ViewerWindow::new()?;
    let deck = Arc::new(deck);
    let (send, recv) = mpsc::channel();
    let latest = Arc::new(AtomicU64::new(0));
    let generation = latest.clone();
    let slides = deck.clone();
    let weak = ui.as_weak();
    std::thread::Builder::new()
        .name("slide rasterizer".into())
        .spawn(move || {
            while let Ok(job) = recv.recv() {
                match job {
                    Task::Frame {
                        index,
                        generation: id,
                        preview,
                    } => {
                        if generation.load(Ordering::Relaxed) != id {
                            continue;
                        }
                        let frame = buffer(&slides.slides[index], 2048);
                        let next = preview.and_then(|j| buffer(&slides.slides[j], 512).ok());
                        let guard = generation.clone();
                        if weak
                            .upgrade_in_event_loop(move |ui| {
                                if guard.load(Ordering::Relaxed) != id
                                    || ui.get_current() != index as i32
                                {
                                    return;
                                }
                                match frame {
                                    Ok(data) => {
                                        let image = Image::from_rgba8_premultiplied(data);
                                        ui.set_frame(image.clone());
                                        ui.invoke_display(image);
                                        ui.set_error(Default::default());
                                    }
                                    Err(e) => {
                                        ui.set_frame(Image::default());
                                        ui.invoke_display(Image::default());
                                        ui.set_error(e.to_string().into());
                                    }
                                }
                                ui.set_preview(
                                    next.map(Image::from_rgba8_premultiplied)
                                        .unwrap_or_default(),
                                );
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Task::Thumbnail(i) => {
                        let frame = buffer(&slides.slides[i], 160).ok();
                        if weak
                            .upgrade_in_event_loop(move |ui| {
                                ui.invoke_cache(
                                    i as i32,
                                    frame
                                        .map(Image::from_rgba8_premultiplied)
                                        .unwrap_or_default(),
                                )
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
        })?;
    let cache = Rc::new(RefCell::new(vec![None; deck.slides.len()]));
    let loaded = cache.clone();
    let weak = ui.as_weak();
    ui.on_cache(move |i, img| {
        if let Some(ui) = weak.upgrade() {
            if let Some(entry) = loaded.borrow_mut().get_mut(i as usize) {
                *entry = Some(img)
            }
            ui.set_epoch(ui.get_epoch().wrapping_add(1));
        }
    });
    let request = send.clone();
    let weak = ui.as_weak();
    ui.on_thumbnail(move |i| {
        if let Some(ui) = weak.upgrade() {
            let _ = ui.get_epoch();
        }
        let mut cache = cache.borrow_mut();
        let Some(entry) = cache.get_mut(i as usize) else {
            return Image::default();
        };
        entry
            .get_or_insert_with(|| {
                let _ = request.send(Task::Thumbnail(i as usize));
                Image::default()
            })
            .clone()
    });
    let slides = deck.clone();
    ui.on_hidden(move |i| slides.slides.get(i as usize).is_some_and(|s| s.hidden));
    ui.set_count(deck.slides.len() as i32);
    ui.set_notes(deck.slides[0].notes.as_str().into());
    let weak = ui.as_weak();
    let slides = deck.clone();
    ui.on_boundary(move |last| {
        if let Some(ui) = weak.upgrade() {
            let (from, step) = if last { (ui.get_count(), -1) } else { (-1, 1) };
            if let Some(i) = next(&slides, from, step, true) {
                ui.invoke_navigate(i)
            }
        }
    });
    let weak = ui.as_weak();
    let slides = deck.clone();
    ui.on_navigate(move |i| {
        if let Some(ui) = weak.upgrade() {
            let Some(slide) = slides.slides.get(i as usize) else {
                return;
            };
            if ui.get_presenting() && slide.hidden {
                return;
            }
            ui.set_current(i);
            ui.set_notes(slide.notes.as_str().into());
            let preview = if ui.get_presenting() {
                next(&slides, i, 1, true).map(|v| v as usize)
            } else {
                None
            };
            let generation = latest.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
            let _ = send.send(Task::Frame {
                index: i as usize,
                generation,
                preview,
            });
        }
    });
    // The event-loop proxy is ready once the host starts pumping events.
    let first = ui.as_weak();
    slint::Timer::single_shot(Duration::ZERO, move || {
        if let Some(ui) = first.upgrade() {
            ui.invoke_navigate(ui.get_current())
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
            let Some(slide) = slides.slides.get(ui.get_current() as usize) else {
                return;
            };
            let p = &slide.page;
            if let Some((_, idx)) = slide
                .jumps
                .iter()
                .rev()
                .find(|(r, _)| r.contains(x * p.width, y * p.height))
            {
                ui.invoke_navigate(*idx as i32);
                return;
            }
            if let Some(url) = p.hit(x * p.width, y * p.height) {
                ui.invoke_link(url.into())
            }
        }
    });
    let weak = ui.as_weak();
    let audience = Audience::new()?;
    let output = audience.as_weak();
    ui.on_display(move |image| {
        if let Some(a) = output.upgrade() {
            a.set_frame(image)
        }
    });
    let host = ui.as_weak();
    audience.on_boundary(move |last| {
        if let Some(ui) = host.upgrade() {
            ui.invoke_boundary(last)
        }
    });
    let host = ui.as_weak();
    audience.on_step(move |d| {
        if let Some(ui) = host.upgrade() {
            ui.invoke_step(d)
        }
    });
    let host = ui.as_weak();
    audience.on_finish(move || {
        if let Some(ui) = host.upgrade() {
            ui.invoke_present()
        }
    });
    let host = ui.as_weak();
    audience.window().on_close_requested(move || {
        if let Some(ui) = host.upgrade()
            && ui.get_presenting()
        {
            ui.invoke_present()
        }
        slint::CloseRequestResponse::HideWindow
    });
    let output = audience.as_weak();
    ui.window().on_close_requested(move || {
        if let Some(a) = output.upgrade() {
            let _ = a.hide();
        }
        slint::CloseRequestResponse::HideWindow
    });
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
            if active {
                audience.set_frame(if i == ui.get_current() && !ui.invoke_hidden(i) {
                    ui.get_frame()
                } else {
                    Image::default()
                });
                audience.window().set_fullscreen(true);
                if let Err(e) = audience.show() {
                    ui.set_presenting(false);
                    ui.set_error(e.to_string().into());
                    return;
                }
            } else {
                let _ = audience.hide();
            }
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
            jumps: vec![],
            truncated: false,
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

#[cfg(test)]
mod interaction {
    use super::*;
    fn ui() -> ViewerWindow {
        i_slint_backend_testing::init_no_event_loop();
        let deck = shara2e7_core::open(include_bytes!("../../docs/english.odp")).unwrap();
        let ui = viewer(deck).unwrap();
        ui.show().unwrap();
        ui
    }
    #[test]
    fn invalid_hit_is_ignored() {
        let ui = ui();
        for n in [-1, 3, i32::MAX] {
            ui.set_current(n);
            ui.invoke_hit(0.5, 0.5)
        }
    }
    #[test]
    fn clicker() {
        let ui = ui();
        for (key, want) in [
            (slint::platform::Key::RightArrow.into(), 1),
            ("N".into(), 2),
            ("p".into(), 1),
            (slint::platform::Key::Return.into(), 2),
        ] {
            ui.window()
                .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: key });
            assert_eq!(ui.get_current(), want);
        }
    }
    #[test]
    fn visible_ends() {
        i_slint_backend_testing::init_no_event_loop();
        let mut d = shara2e7_core::open(include_bytes!("../../docs/english.odp")).unwrap();
        d.slides[0].hidden = true;
        d.slides[2].hidden = true;
        let ui = viewer(d).unwrap();
        ui.show().unwrap();
        for k in [slint::platform::Key::Home, slint::platform::Key::End] {
            ui.window()
                .dispatch_event(slint::platform::WindowEvent::KeyPressed { text: k.into() });
            assert_eq!(ui.get_current(), 1);
        }
    }
    #[test]
    fn first_render_is_deferred() {
        assert_eq!(ui().get_frame().size().width, 0)
    }
}
