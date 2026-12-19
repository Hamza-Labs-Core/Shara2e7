// SPDX-License-Identifier: MPL-2.0
//! Import Slides from viewer.slint for embedding, or bind a deck to ViewerWindow.
mod chrome;
mod editor;
pub use editor::{Command, EditorWindow, Paint, Selection, editor, import_deck};

use anyhow::{Result, ensure};
use shara2e7_core::{Deck, Slide};
use slint::winit_030::{WinitWindowAccessor, winit};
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
 import { Tokens } from "src/tokens.slint";
 import { TitleBar, ResizeFrame, PaletteItem } from "src/titlebar.slint";
 import { Button } from "std-widgets.slint";
 export { PaletteItem }
 import "../assets/fonts/Alexandria.ttf";
 export component Audience inherits Window {
    title: "شرائح";
    default-font-family: "Alexandria";
    icon: @image-url("../assets/logo.png");
    background: black;
    in property <image> frame;
    callback step(int);
    callback finish();callback boundary(bool);
    forward-focus: input;
    preferred-width: 720px; preferred-height: 405px;
    Image {width:100%;height:100%;source:root.frame;image-fit:contain;}
    TouchArea { clicked => { input.focus();root.step(1); } }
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
    // The app draws its own Maktab title bar, see titlebar.slint.
    no-frame: true;
    background: Tokens.base;
    default-font-family: "Alexandria";
    icon: @image-url("../assets/logo.png");
    preferred-width: 1120px;
    preferred-height: 740px;
    forward-focus: view;
    in property <image> frame;
    in property <image> preview;
    in property <string> notes;
    in property <string> error;
    in property <bool> slide-truncated;
    in property <bool> deck-truncated;
    in property <int> epoch;
    callback boundary(bool);
    callback display(image);
    callback cache(int,image);
    in property <string> elapsed;
    in property <int> current;
    in property <int> displayed: -1;
    in property <int> count;
    in property <bool> presenting;
    in-out property <bool> dark <=> Tokens.dark;
    in property <string> document-name: "شرائح";
    in property <bool> is-maximized;
    in property <[bool]> installed;
    callback chrome(string);
    callback launch(int);
    callback geometry-changed();
    pure callback filter-commands([PaletteItem], string) -> [PaletteItem];
    changed width => { geometry-changed(); }
    changed height => { geometry-changed(); }
    // Every entry is an existing command of the viewer; nothing here is new.
    private property <[PaletteItem]> palette: [
        { id: 0, ar: "بدء العرض أو إنهاؤه", en: "Start or end the show", keys: "F5" },
        { id: 1, ar: "الشريحة التالية", en: "Next slide", keys: "→" },
        { id: 2, ar: "الشريحة السابقة", en: "Previous slide", keys: "←" },
        { id: 3, ar: "أول شريحة", en: "First slide", keys: "Home" },
        { id: 4, ar: "آخر شريحة", en: "Last slide", keys: "End" },
        { id: 5, ar: "ملاءمة الشريحة", en: "Fit slide", keys: "" },
        { id: 6, ar: "تكبير العرض", en: "Zoom in", keys: "" },
        { id: 7, ar: "تصغير العرض", en: "Zoom out", keys: "" },
        { id: 8, ar: "حول شرائح", en: "About Shara2e7", keys: "" },
        { id: 9, ar: "تبديل المظهر الداكن والفاتح", en: "Switch dark and light appearance", keys: "" },
    ];
    function palette-run(id: int) {
        view.focus();
        if id == 0 { root.present(); }
        else if id == 1 { root.step(1); } else if id == 2 { root.step(-1); }
        else if id == 3 { root.boundary(false); } else if id == 4 { root.boundary(true); }
        else if id == 5 { view.fit(); } else if id == 6 { view.zoom-in(); } else if id == 7 { view.zoom-out(); }
        else if id == 8 { about.show(); } else if id == 9 { root.dark = !root.dark; }
    }
    callback navigate(int);
    callback step(int);
    callback present();
    callback hit(float,float);
    callback link(string);
    pure callback thumbnail(int) -> image;
    pure callback hidden(int) -> bool;
    about := PopupWindow {
        x: (root.width - self.width)/2; y: (root.height - self.height)/2;
        width: min(420px,root.width); height: min(220px,root.height);
        Rectangle { background: Tokens.popover; border-radius: 8px; border-width: 1px; border-color: Tokens.border-control; }
        VerticalLayout {
            padding: 18px;
            spacing: 12px;
            Text { text: "حول شرائح"; font-size: 20px; horizontal-alignment: right; color: Tokens.ink; }
            Text {
                text: "شرائح · عارض عروض تقديمية\nMade with Slint";
                color: Tokens.ink-secondary;
                font-size: 15px;
                horizontal-alignment: center;
                vertical-alignment: center;
                vertical-stretch: 1;
            }
            Button { text: "إغلاق"; clicked => { about.close(); } }
        }
    }
    shortcuts := FocusScope {
        key-pressed(e) => {
            if e.modifiers.control && (e.text == "k" || e.text == "K") && !root.presenting { titlebar.open-palette(); return accept; }
            return reject;
        }
    VerticalLayout {
    titlebar := TitleBar {
        document: root.document-name;
        can-save: false;
        can-switch-language: false;
        maximized: root.is-maximized;
        installed: root.installed;
        commands: root.palette;
        chrome(action) => { root.chrome(action); }
        toggle-theme => { root.dark = !root.dark; }
        launch(i) => { root.launch(i); }
        command(id) => { root.palette-run(id); }
        filter(items, query) => { return root.filter-commands(items, query); }
    }
    view := Slides {
        vertical-stretch: 1;
        error:root.error;
        slide-truncated: root.slide-truncated;
        deck-truncated: root.deck-truncated;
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
    ResizeFrame { enabled: !root.is-maximized; chrome(action) => { root.chrome(action); } }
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
/// The host decides whether to open untrusted targets received through on_link.
pub fn viewer(deck: Deck) -> Result<ViewerWindow> {
    ensure!(!deck.is_empty(), "empty presentation");
    let ui = ViewerWindow::new()?;
    chrome::install!(&ui, PaletteItem);
    let deck = Arc::new(deck);
    let (send, recv) = mpsc::channel();
    let latest = Arc::new(AtomicU64::new(0));
    let generation = latest.clone();
    let slides = deck.clone();
    let weak = ui.as_weak();
    std::thread::Builder::new()
        .name("slide rasterizer".into())
        .spawn(move || {
            let mut thumbnails = std::collections::VecDeque::new();
            loop {
                let mut frame = None;
                let first = if thumbnails.is_empty() {
                    match recv.recv() {
                        Ok(job) => Some(job),
                        Err(_) => break,
                    }
                } else {
                    None
                };
                for task in first.into_iter().chain(recv.try_iter()) {
                    match task {
                        Task::Frame { .. } => frame = Some(task),
                        Task::Thumbnail(i) => {
                            if !thumbnails.contains(&i) {
                                thumbnails.push_back(i)
                            }
                        }
                    }
                }
                let Some(job) = frame.or_else(|| thumbnails.pop_front().map(Task::Thumbnail))
                else {
                    continue;
                };

                match job {
                    Task::Frame {
                        index,
                        generation: id,
                        preview,
                    } => {
                        if generation.load(Ordering::Relaxed) != id {
                            continue;
                        }
                        let cancelled = || generation.load(Ordering::Relaxed) != id;
                        let Some(slide) = slides.slide(index) else {
                            continue;
                        };
                        if cancelled() {
                            continue;
                        }
                        let notes = slide.notes.clone();
                        let slide_truncated = slide.truncated;
                        let frame = raster(&slide, 2048, &cancelled);
                        if cancelled() {
                            continue;
                        }
                        let next_preview = preview.and_then(|j| {
                            let s = slides.slide(j)?;
                            raster(&s, 512, &cancelled).ok()
                        });
                        if cancelled() {
                            continue;
                        }
                        let deck_truncated = slides.any_truncated();
                        let guard = generation.clone();
                        if weak
                            .upgrade_in_event_loop(move |ui| {
                                if guard.load(Ordering::Relaxed) != id
                                    || ui.get_current() != index as i32
                                {
                                    return;
                                }
                                ui.set_notes(notes.into());
                                ui.set_slide_truncated(slide_truncated);
                                ui.set_deck_truncated(deck_truncated);
                                match frame {
                                    Ok(data) => {
                                        let image = Image::from_rgba8_premultiplied(data);
                                        ui.set_displayed(index as i32);
                                        ui.set_frame(image.clone());
                                        ui.invoke_display(image);
                                        ui.set_error(Default::default());
                                    }
                                    Err(e) => {
                                        ui.set_displayed(-1);
                                        ui.set_frame(Image::default());
                                        ui.invoke_display(Image::default());
                                        ui.set_error(e.to_string().into());
                                    }
                                }
                                ui.set_preview(
                                    next_preview
                                        .map(Image::from_rgba8_premultiplied)
                                        .unwrap_or_default(),
                                );
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Task::Thumbnail(i) => {
                        let id = generation.load(Ordering::Relaxed);
                        let cancelled = || generation.load(Ordering::Relaxed) != id;
                        let frame = slides
                            .slide(i)
                            .and_then(|s| raster(&s, 160, &cancelled).ok());
                        if cancelled() {
                            thumbnails.push_front(i);
                            continue;
                        }
                        let deck_truncated = slides.any_truncated();
                        if weak
                            .upgrade_in_event_loop(move |ui| {
                                ui.set_deck_truncated(deck_truncated);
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
    let cache = Rc::new(RefCell::new(vec![None; deck.len()]));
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
    ui.on_hidden(move |i| i >= 0 && slides.is_hidden(i as usize));
    ui.set_count(deck.len() as i32);
    ui.set_deck_truncated(deck.any_truncated());
    if let Some(first_slide) = deck.cached_slide(0) {
        ui.set_notes(first_slide.notes.as_str().into());
        ui.set_slide_truncated(first_slide.truncated);
    }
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
            if i < 0 || (i as usize) >= slides.len() {
                return;
            }
            if ui.get_presenting() && slides.is_hidden(i as usize) {
                return;
            }
            ui.set_current(i);
            ui.set_error(Default::default());
            if let Some(slide) = slides.cached_slide(i as usize) {
                ui.set_notes(slide.notes.as_str().into());
                ui.set_slide_truncated(slide.truncated);
            } else {
                ui.set_slide_truncated(false);
            }
            ui.set_deck_truncated(slides.any_truncated());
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
        if let Some(ui) = weak.upgrade()
            && let Some(i) = next(&slides, ui.get_current(), d, ui.get_presenting())
        {
            ui.invoke_navigate(i)
        }
    });
    let weak = ui.as_weak();
    let slides = deck.clone();
    ui.on_hit(move |x, y| {
        if let Some(ui) = weak.upgrade() {
            let displayed = ui.get_displayed();
            if displayed < 0 {
                return;
            }
            let Some(slide) = slides.cached_slide(displayed as usize) else {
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
    let host = ui.as_weak();
    ui.window().on_close_requested(move || {
        if let Some(ui) = host.upgrade()
            && ui.get_presenting()
        {
            ui.invoke_present();
        }
        slint::CloseRequestResponse::HideWindow
    });
    let timer = Timer::default();
    ui.on_present(move || {
        if let Some(ui) = weak.upgrade() {
            let active = !ui.get_presenting();
            let mut i = ui.get_current();
            if active && (i < 0 || (i as usize) >= deck.len()) {
                return;
            }
            if active && ui.invoke_hidden(i) {
                let Some(j) = next(&deck, i, 1, true).or_else(|| next(&deck, -1, 1, true)) else {
                    return;
                };
                i = j;
            }
            ui.set_presenting(active);
            if active {
                ui.invoke_display(if i == ui.get_displayed() && !ui.invoke_hidden(i) {
                    ui.get_frame()
                } else {
                    Image::default()
                });

                if let Err(e) = show_audience(ui.window(), &audience) {
                    ui.set_presenting(false);
                    ui.set_error(e.to_string().into());
                    return;
                }
            } else {
                hide_audience(&audience);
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
        let deck = Deck::from_slides(vec![slide(false), slide(true), slide(false)]);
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
        let d = shara2e7_core::open(include_bytes!("../../docs/english.odp")).unwrap();
        let mut slides: Vec<Slide> = (0..d.len())
            .map(|i| (*d.slide(i).unwrap()).clone())
            .collect();
        slides[0].hidden = true;
        slides[2].hidden = true;
        let ui = viewer(Deck::from_slides(slides)).unwrap();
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

#[cfg(test)]
mod review {
    use super::*;
    fn make() -> ViewerWindow {
        i_slint_backend_testing::init_no_event_loop();
        let d = shara2e7_core::open(include_bytes!("../../docs/english.odp")).unwrap();
        let mut slides: Vec<Slide> = (0..d.len())
            .map(|i| (*d.slide(i).unwrap()).clone())
            .collect();
        slides[0].hidden = true;
        slides[1].page.links.push((
            shara2e7_core::Box2::new(0., 0., 500., 500.),
            "https://example.test/".into(),
        ));
        viewer(Deck::from_slides(slides)).unwrap()
    }
    #[test]
    fn invalid_present() {
        let ui = make();
        ui.set_current(99);
        ui.invoke_present();
        assert!(!ui.get_presenting());
    }
    #[test]
    fn stale_hit() {
        let ui = make();
        ui.on_link(|_| panic!("hit requested slide before display"));
        ui.invoke_navigate(1);
        ui.invoke_hit(0.1, 0.1)
    }
    #[test]
    fn navigate_clears_error() {
        let ui = make();
        ui.set_error("old error".into());
        ui.invoke_navigate(1);
        assert!(ui.get_error().is_empty());
    }
    #[test]
    fn close_ends_show() {
        let ui = make();
        ui.show().unwrap();
        ui.invoke_present();
        ui.window()
            .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        assert!(!ui.get_presenting());
    }

    #[test]
    fn hidden_frame_is_not_reused() {
        let ui = make();
        ui.set_displayed(0);
        ui.set_frame(Image::from_rgba8_premultiplied(Buffer::new(2, 2)));
        ui.invoke_navigate(1);
        let width = Rc::new(std::cell::Cell::new(99));
        let output = width.clone();
        ui.on_display(move |image| output.set(image.size().width));
        ui.invoke_present();
        assert_eq!(width.get(), 0);
        ui.invoke_present();
    }

    #[test]
    fn embedded_viewer_has_no_about_slint() {
        let lib_src = include_str!("lib.rs");
        let code = lib_src.split("#[cfg(test)]").next().unwrap_or(lib_src);
        let ui_src = include_str!("viewer.slint");
        assert!(
            !code.contains("AboutSlint") && !ui_src.contains("AboutSlint"),
            "embedded viewer still references AboutSlint"
        );
    }

    #[test]
    fn viewer_exposes_truncation_info_bar() {
        let ui_src = include_str!("viewer.slint");
        assert!(
            ui_src.contains("slide-truncated")
                && ui_src.contains("deck-truncated")
                && ui_src.contains("Some content could not be shown"),
            "viewer.slint missing truncation info bar"
        );
        i_slint_backend_testing::init_no_event_loop();
        let make_slide = |truncated: bool| Slide {
            page: shara2e7_core::Page::new("", 640., 360.),
            hidden: false,
            notes: String::new(),
            paragraphs: vec![],
            jumps: vec![],
            truncated,
        };
        let ui = viewer(Deck::from_slides(vec![make_slide(true), make_slide(false)])).unwrap();
        assert!(ui.get_slide_truncated());
        assert!(ui.get_deck_truncated());
        ui.invoke_navigate(1);
        assert!(!ui.get_slide_truncated());
        assert!(ui.get_deck_truncated());

        let clean = viewer(Deck::from_slides(vec![make_slide(false)])).unwrap();
        assert!(!clean.get_slide_truncated());
        assert!(!clean.get_deck_truncated());
    }
}
