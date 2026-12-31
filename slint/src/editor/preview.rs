// SPDX-License-Identifier: MPL-2.0
use super::opened::{Page, Target};
use super::*;
use crate::screen::displays;
use shara2e7_core::{
    Slide,
    edit::{EditableSlide, ShowSettings},
};
use std::{
    cell::Cell,
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Mutex,
        atomic::{AtomicI32, AtomicU32, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

// Only the wakeup crosses the channel. Replacing the slot drops the old
// session immediately, even while the worker is busy rasterizing a frame.
fn latest<T>() -> (impl Fn(T) + Clone, impl Fn() -> Option<T>) {
    let slot = Arc::new(Mutex::new(None));
    let pending = slot.clone();
    let (wake, wait) = mpsc::sync_channel(1);
    let send = move |job| {
        *pending.lock().unwrap() = Some(job);
        let _ = wake.try_send(());
    };
    let receive = move || {
        while wait.recv().is_ok() {
            if let Some(job) = slot.lock().unwrap().take() {
                return Some(job);
            }
        }
        None
    };
    (send, receive)
}

#[test]
fn queued_preview_is_replaced_immediately_and_disconnect_stops_worker() {
    let (send, receive) = latest();
    let first = Arc::new(0);
    send(first.clone());
    for epoch in 1..=1000 {
        send(Arc::new(epoch));
    }
    assert_eq!(Arc::strong_count(&first), 1);
    assert_eq!(*receive().unwrap(), 1000);
    drop(send);
    assert!(receive().is_none());
}

const NORMAL_EDGE: u32 = 1600;
/// The slide itself while the dark page is shown in its place.
const THUMBNAIL_EDGE: u32 = 640;

#[derive(Default)]
struct PreviewTimers {
    normal: slint::Timer,
    sharp: slint::Timer,
}

impl PreviewTimers {
    /// One frame, as sharp as it is going to be.
    fn at_once(&self, edge: u32, request: impl Fn(u32) + 'static) {
        self.sharp.stop();
        self.normal
            .start(slint::TimerMode::SingleShot, Duration::ZERO, move || {
                request(edge)
            });
    }

    /// `delay` before the first frame: none for a slide that shows nothing yet.
    fn schedule(&self, delay: Duration, edge: u32, request: impl Fn(u32) + Clone + 'static) {
        // Every edit restarts both deadlines, including changes to zoom or DPI.
        self.sharp.stop();
        let quick = request.clone();
        self.normal
            .start(slint::TimerMode::SingleShot, delay, move || {
                quick(NORMAL_EDGE)
            });
        if edge > NORMAL_EDGE {
            self.sharp.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(150),
                move || request(edge),
            );
        }
    }
}

const TYPING: Duration = Duration::from_millis(35);
/// A sharp frame that takes no longer is drawn for every letter, so that the
/// text does not change between blurred and sharp while people write.
const QUICK: u32 = 40;

#[test]
fn typing_burst_only_sharpens_the_final_revision() {
    use i_slint_backend_testing::mock_elapsed_time;
    i_slint_backend_testing::init_no_event_loop();
    let timers = PreviewTimers::default();
    let frames = Rc::new(RefCell::new(Vec::new()));
    for revision in 1..=20 {
        let output = frames.clone();
        timers.schedule(TYPING, 3200, move |edge| {
            output.borrow_mut().push((revision, edge))
        });
        mock_elapsed_time(Duration::from_millis(50));
    }
    mock_elapsed_time(Duration::from_millis(99));
    assert_eq!(
        *frames.borrow(),
        (1..=20).map(|i| (i, NORMAL_EDGE)).collect::<Vec<_>>()
    );
    mock_elapsed_time(Duration::from_millis(2));
    assert_eq!(frames.borrow().last(), Some(&(20, 3200)));
    assert_eq!(frames.borrow().len(), 21);

    let output = frames.clone();
    timers.schedule(TYPING, NORMAL_EDGE, move |edge| {
        output.borrow_mut().push((21, edge))
    });
    mock_elapsed_time(Duration::from_millis(200));
    assert_eq!(frames.borrow()[21..], [(21, NORMAL_EDGE)]);
}

const PANE_EDGE: u32 = 320;

/// The pictures that were used last. A long presentation must not fill the memory, and
/// scrolling through one must not take away those in view.
struct Recent<K, V> {
    most: usize,
    clock: u64,
    kept: HashMap<K, (u64, V)>,
}

impl<K: Copy + Eq + std::hash::Hash, V> Recent<K, V> {
    fn new(most: usize) -> Self {
        Self {
            most,
            clock: 0,
            kept: HashMap::new(),
        }
    }

    fn get(&mut self, key: K) -> Option<&V> {
        self.clock += 1;
        let (used, value) = self.kept.get_mut(&key)?;
        *used = self.clock;
        Some(value)
    }

    /// Gives the key that had to go for this one.
    fn insert(&mut self, key: K, value: V) -> Option<K> {
        self.clock += 1;
        let mut gone = None;
        if self.kept.len() >= self.most && !self.kept.contains_key(&key) {
            let oldest = self.kept.iter().min_by_key(|(_, (used, _))| *used);
            gone = oldest.map(|(key, _)| *key);
            if let Some(oldest) = &gone {
                self.kept.remove(oldest);
            }
        }
        self.kept.insert(key, (self.clock, value));
        gone
    }

    /// Only for a key that is still wanted. False for any other.
    fn replace(&mut self, key: K, value: V) -> bool {
        let Some((_, old)) = self.kept.get_mut(&key) else {
            return false;
        };
        *old = value;
        true
    }
}

/// The pictures to draw, with the one that was asked for last at the end. It is the next
/// one: the others may have been scrolled away. Those asked for first go when there are
/// too many.
struct Wanted<K, J> {
    most: usize,
    jobs: VecDeque<(K, J)>,
}

impl<K: Copy + Eq, J> Wanted<K, J> {
    fn new(most: usize) -> Self {
        Self {
            most,
            jobs: VecDeque::new(),
        }
    }

    fn ask(&mut self, key: K, job: J) {
        self.forget(key);
        if self.jobs.len() >= self.most {
            self.jobs.pop_front();
        }
        self.jobs.push_back((key, job));
    }

    /// It is in view again.
    fn raise(&mut self, key: K) {
        if let Some(job) = self.forget(key) {
            self.jobs.push_back((key, job));
        }
    }

    fn forget(&mut self, key: K) -> Option<J> {
        // Those in view are close to the end.
        let at = self.jobs.iter().rposition(|(other, _)| *other == key)?;
        self.jobs.remove(at).map(|(_, job)| job)
    }

    fn take(&mut self) -> Option<(K, J)> {
        self.jobs.pop_back()
    }
}

#[test]
fn pictures_in_view_are_drawn_before_those_that_were_scrolled_away() {
    let mut wanted = Wanted::new(4);
    for slide in 0..2048 {
        wanted.ask(slide, "");
        assert!(wanted.jobs.len() <= 4);
    }
    // Asked for again, it moves and is there once.
    wanted.ask(2045, "again");
    wanted.raise(2044);
    // Drawn already, or never asked for.
    wanted.raise(7);
    wanted.forget(2046);
    let order: Vec<_> = std::iter::from_fn(|| wanted.take()).collect();
    assert_eq!(order, [(2044, ""), (2045, "again"), (2047, "")]);
}

#[test]
fn thumbnails_in_view_stay_while_a_long_presentation_scrolls_by() {
    let mut pictures = Recent::new(8);
    for slide in 0..2048 {
        pictures.insert(slide, slide);
        assert_eq!(pictures.get(0), Some(&0));
        assert!(pictures.kept.len() <= 8);
    }
    assert_eq!(pictures.get(2047), Some(&2047));
    assert_eq!(pictures.get(2000), None);
    // One that is drawn too late takes no place.
    assert!(!pictures.replace(2000, 1));
    assert!(pictures.replace(2047, 1));
    assert_eq!(pictures.get(2000), None);
    assert_eq!(pictures.get(2047), Some(&1));
    // The one that was used least lately goes.
    assert_eq!(pictures.insert(2047, 2), None);
    assert_eq!(pictures.insert(3000, 3), Some(2041));
}

/// The slide on the dark page with this number. 0 is the white page.
fn on_dark_page(slide: &Slide, page: i32) -> Option<Slide> {
    (page > 0)
        .then(|| crate::dark::page(slide, crate::dark::paper(page)))
        .flatten()
}

/// The slide as the slides pane shows it: on the dark page when that is on and
/// the slide has no background of its own.
fn pane_picture(slide: &Slide, page: i32) -> Result<crate::Buffer> {
    match on_dark_page(slide, page) {
        Some(night) => crate::buffer(&night, PANE_EDGE),
        None => crate::buffer(slide, PANE_EDGE),
    }
}

/// Draw thumbnails of the opened slides off the UI thread. The returned
/// closure gives a finished one, or asks for it and gives an empty image, or
/// the picture on the other page while there is one.
fn opened_thumbnails(ui: &EditorWindow) -> Result<impl Fn(Deck, usize, i32) -> Image + 'static> {
    // Both pages of every slide that is kept.
    const MOST: usize = 256;
    type Key = (usize, i32, bool);
    let done = Rc::new(RefCell::new(Recent::<Key, Image>::new(MOST)));
    let wanted = Arc::new(Mutex::new(Wanted::<Key, Deck>::new(MOST)));
    let (wake, wait) = mpsc::sync_channel(1);
    let cache = done.clone();
    let weak = ui.as_weak();
    ui.on_thumbnail_ready(move |index, dark, fonts, picture| {
        let slide = (index as usize, dark, fonts);
        if cache.borrow_mut().replace(slide, picture)
            && let Some(ui) = weak.upgrade()
        {
            ui.set_thumbnail_epoch(ui.get_thumbnail_epoch().wrapping_add(1));
        }
    });
    let weak = ui.as_weak();
    let queue = wanted.clone();
    std::thread::Builder::new()
        .name("editor thumbnails".into())
        .spawn(move || {
            while wait.recv().is_ok() {
                loop {
                    let next = queue.lock().unwrap().take();
                    let Some(((index, dark, fonts), deck)) = next else {
                        break;
                    };
                    let Some(picture) = deck
                        .slide(index)
                        .and_then(|page| pane_picture(&page, dark).ok())
                    else {
                        continue;
                    };
                    let show = move |ui: EditorWindow| {
                        ui.invoke_thumbnail_ready(
                            index as i32,
                            dark,
                            fonts,
                            Image::from_rgba8_premultiplied(picture),
                        );
                    };
                    if weak.upgrade_in_event_loop(show).is_err() {
                        return;
                    }
                }
            }
        })?;
    Ok(move |deck, index, dark| {
        let mut done = done.borrow_mut();
        let fonts = shara2e7_core::fonts_are_read();
        let key = (index, dark, fonts);
        let drawn = done.get(key).map(|picture| picture.size().width > 0);
        match drawn {
            Some(true) => {}
            Some(false) => wanted.lock().unwrap().raise(key),
            None => {
                // Asked for once; an empty image stands for "not drawn yet".
                let gone = done.insert(key, Image::default());
                let mut wanted = wanted.lock().unwrap();
                if let Some(gone) = gone {
                    wanted.forget(gone);
                }
                wanted.ask(key, deck);
                let _ = wake.try_send(());
            }
        }
        // With other fonts it still says more than an empty place.
        [
            (dark, fonts),
            (!dark, fonts),
            (dark, !fonts),
            (!dark, !fonts),
        ]
        .into_iter()
        .find_map(|(page, fonts)| {
            let picture = done.get((index, page, fonts))?;
            (picture.size().width > 0).then(|| picture.clone())
        })
        .unwrap_or_default()
    })
}

// Convert only the preview raster. Keep premultiplied alpha intact.
fn monochrome(buf: &mut crate::Buffer, binary: bool) {
    for pixel in buf.make_mut_slice() {
        let y =
            (54 * u32::from(pixel.r) + 183 * u32::from(pixel.g) + 19 * u32::from(pixel.b) + 128)
                >> 8;
        let ink = if binary {
            if 2 * y >= u32::from(pixel.a) {
                pixel.a
            } else {
                0
            }
        } else {
            y as u8
        };
        pixel.r = ink;
        pixel.g = ink;
        pixel.b = ink;
    }
}

#[test]
fn preview_luminance_and_threshold_preserve_alpha() {
    let mut pixels = crate::Buffer::clone_from_slice(&[255u8, 0, 0, 255, 0, 128, 0, 128], 2, 1);
    monochrome(&mut pixels, false);
    assert_eq!(pixels.as_bytes(), &[54, 54, 54, 255, 92, 92, 92, 128]);
    monochrome(&mut pixels, true);
    assert_eq!(pixels.as_bytes(), &[0, 0, 0, 255, 128, 128, 128, 128]);
}

/// A slide to draw, and what to mark on it.
struct Job {
    view: i32,
    epoch: i32,
    page: Page,
    edge: u32,
    dark: i32,
    marking: Option<finder::Marking>,
    checking: Option<spelling::Checking>,
}

pub(super) fn install(
    ui: &EditorWindow,
    state: SharedState,
    mut drawn: Option<mpsc::Sender<()>>,
) -> Result<()> {
    let opened = opened_thumbnails(ui)?;
    let thumbs = RefCell::new(Recent::<(u64, i32, bool), (EditableSlide, Image)>::new(128));
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_thumbnail(move |idx| {
        let _ = weak.upgrade().map(|ui| ui.get_epoch());
        let _ = weak.upgrade().map(|ui| ui.get_thumbnail_epoch());
        let dark = weak.upgrade().map_or(0, |ui| ui.get_page_shade());
        let s = shared.borrow();
        if let Some(index) = usize::try_from(idx).ok().and_then(|i| s.unchanged(i))
            // Those of a restored copy have the numbers of other slides.
            && let Some(original) = s.original.as_ref().filter(|o| !o.restored)
        {
            return opened(original.deck.clone(), index, dark);
        }
        let Some(page) = s.deck.slide(idx as usize) else {
            return Image::default();
        };
        let mut cache = thumbs.borrow_mut();
        let key = (page.id, dark, shara2e7_core::fonts_are_read());
        if let Some((old, img)) = cache.get(key)
            && old == page
        {
            return img.clone();
        }
        let img = s
            .deck
            .single_slide(idx as usize)
            .and_then(|one| Page::Edited(Box::new(one)).slide())
            .and_then(|page| pane_picture(&page, dark))
            .map(Image::from_rgba8_premultiplied)
            .unwrap_or_default();
        cache.insert(key, (page.clone(), img.clone()));
        img
    });

    // Debounce typing before cloning one slide. Drop superseded frames both
    // before rasterization and after delivery to the UI thread.
    let (send, recv) = latest::<Job>();
    let weak = ui.as_weak();
    let mut lists = spelling::Lists::default();
    // How long the last sharp frame took, and since when this slide is shown.
    let pace = Arc::new(AtomicU32::new(u32::MAX));
    let since = Arc::new(AtomicI32::new(0));
    let (took, slide_since) = (pace.clone(), since.clone());
    std::thread::Builder::new()
        .name("editor preview".into())
        .spawn(move || {
            while let Some(job) = recv() {
                let Job {
                    view,
                    epoch,
                    page,
                    edge,
                    dark,
                    marking,
                    checking,
                } = job;
                let began = std::time::Instant::now();
                let source = page.slide();
                // On the dark page the slide itself is not on screen.
                let night = match &source {
                    Ok(slide) => {
                        on_dark_page(slide, dark).and_then(|page| crate::buffer(&page, edge).ok())
                    }
                    _ => None,
                };
                let frame = match &source {
                    Ok(slide) if night.is_some() => crate::buffer(slide, THUMBNAIL_EDGE),
                    Ok(slide) => crate::buffer(slide, edge),
                    Err(error) => Err(anyhow::anyhow!("{error}")),
                };
                let frame = frame.map(|mut buf| {
                    if view >= 4 {
                        monochrome(&mut buf, view == 5);
                    }
                    buf
                });
                let areas = match (&marking, &source) {
                    (Some(marking), Ok(slide)) => marking.areas(slide),
                    _ => vec![],
                };
                let wave = match (&checking, &source) {
                    (Some(checking), Ok(slide)) => {
                        checking.wave(slide, &mut |language| lists.ready(language, &weak))
                    }
                    _ => String::new(),
                };
                let notes_marks = checking
                    .as_ref()
                    .map(|checking| checking.notes(&mut |language| lists.ready(language, &weak)))
                    .unwrap_or_default();
                // The opened slide brings its size and notes with it.
                let facts = match (&page, &source) {
                    (Page::Original(..), Ok(s)) => {
                        Some((s.page.width, s.page.height, s.notes.clone()))
                    }
                    _ => None,
                };
                if edge > NORMAL_EDGE {
                    let time = began.elapsed().as_millis();
                    took.store(u32::try_from(time).unwrap_or(u32::MAX), Ordering::Relaxed);
                }
                let slide_since = slide_since.clone();
                if weak
                    .upgrade_in_event_loop(move |ui| {
                        // While people write, the frame before is better than
                        // none: letters can come faster than frames.
                        let late = ui.get_epoch() != epoch;
                        let known = ui.get_inline_open()
                            && epoch.wrapping_sub(slide_since.load(Ordering::Relaxed)) >= 0;
                        if ui.get_presenting() || (late && !known) {
                            return;
                        }
                        if let Some((width, height, notes)) = facts
                            && ui.get_read_only()
                        {
                            ui.set_page_width(width);
                            ui.set_page_height(height);
                            ui.set_notes(notes.into());
                        }
                        finder::show(&ui, areas);
                        spelling::show(&ui, &wave);
                        if !late {
                            spelling::show_notes(&ui, notes_marks);
                        }
                        match frame {
                            Ok(buf) => {
                                ui.set_frame(Image::from_rgba8_premultiplied(buf));
                                ui.set_night_frame(
                                    night
                                        .map(Image::from_rgba8_premultiplied)
                                        .unwrap_or_default(),
                                );
                            }
                            // A failed refinement must not erase a usable preview.
                            Err(_) if edge > NORMAL_EDGE => (),
                            Err(_) => {
                                ui.set_frame(Image::default());
                                ui.set_night_frame(Image::default());
                                ui.set_error(
                                    if ui.get_ui_rtl() {
                                        "تعذّرت معاينة الشريحة"
                                    } else {
                                        "Unable to preview this slide"
                                    }
                                    .into(),
                                );
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
                // The first slide is on its way: the import may take the CPU.
                if let Some(drawn) = drawn.take() {
                    let _ = drawn.send(());
                }
            }
        })?;
    let weak = ui.as_weak();
    let shared = state.clone();
    let timers = PreviewTimers::default();
    let previous = Cell::new(None);
    ui.on_refresh(move || {
        let Some(ui) = weak.upgrade() else { return };
        let edge = ui.get_preview_edge() as u32;
        let view = ui.get_deck_view();
        let dark = if view >= 3 { 0 } else { ui.get_page_shade() };
        let epoch = ui.get_epoch().wrapping_add(1);
        ui.set_epoch(epoch);
        let (id, adopted) = {
            let mut s = shared.borrow_mut();
            // The caret has a colour for each dark page.
            if ui.get_on_slide() {
                s.show_on_slide(&ui);
            }
            let id = if s.reading() {
                u64::MAX - s.index as u64
            } else {
                s.current().id
            };
            (id, std::mem::take(&mut s.adopted))
        };
        // The same slide keeps its picture when the editable one replaces it.
        let page_key = (id, if view >= 3 { view } else { 0 });
        let turned = previous.replace(Some(page_key)) != Some(page_key) && !adopted;
        if turned {
            since.store(epoch, Ordering::Relaxed);
            ui.set_frame(Image::default());
            finder::show(&ui, vec![]);
            spelling::show(&ui, "");
            spelling::show_notes(&ui, Default::default());
            ui.set_night_frame(Image::default());
        }
        let shared = shared.clone();
        let send = send.clone();
        let request = move |edge| {
            let s = shared.borrow();
            if let Ok(page) = s.page(s.index) {
                send(Job {
                    view,
                    epoch,
                    page,
                    edge,
                    dark,
                    marking: s.marking(),
                    checking: s.checking(),
                });
            }
        };
        let writing = ui.get_inline_open();
        if writing && edge > NORMAL_EDGE && pace.load(Ordering::Relaxed) <= QUICK {
            timers.at_once(edge, request);
            return;
        }
        let at_once = turned || writing;
        let delay = if at_once { Duration::ZERO } else { TYPING };
        timers.schedule(delay, edge, request);
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_fonts_read(move || {
        let Some(ui) = weak.upgrade() else { return };
        fonts::look(&ui, &shared.borrow().deck);
        let format = ui.global::<crate::TextFormat>();
        format.set_revision(format.get_revision().wrapping_add(1));
        ui.set_thumbnail_epoch(ui.get_thumbnail_epoch().wrapping_add(1));
        if ui.get_presenting() {
            ui.invoke_show_step(0, false);
        } else {
            ui.invoke_refresh();
        }
    });
    presenter(ui, state)
}

fn western_digit(c: char) -> char {
    match c {
        '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
        '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
        _ => c,
    }
}

fn custom_pages(value: &str) -> Result<Vec<usize>> {
    let digits: String = value.chars().map(western_digit).collect();
    digits
        .split([',', '،'])
        .map(|n| {
            n.trim()
                .parse::<usize>()?
                .checked_sub(1)
                .context("invalid slide")
        })
        .collect()
}

fn custom_options(ui: &EditorWindow, state: &SharedState) {
    let host = ui.as_weak();
    let shared = state.clone();
    ui.on_load_custom(move |index| {
        let Some(ui) = host.upgrade() else { return };
        let shows = shared.borrow().deck.custom_shows();
        let rtl = ui.get_ui_rtl();
        ui.set_custom_count(shows.len() as i32);
        if let Some(show) = shows.get(index as usize) {
            ui.set_custom_index(index);
            ui.set_custom_name(show.name.as_str().into());
            ui.set_custom_pages(
                show.slides
                    .iter()
                    .map(|i| (i + 1).to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
                    .into(),
            );
            ui.set_custom_message(format!("#{} · {}", show.id, show.name).into());
        } else {
            ui.set_custom_index(-1);
            ui.set_custom_name(Default::default());
            ui.set_custom_pages(Default::default());
            ui.set_custom_message(if rtl { "عرض جديد" } else { "New show" }.into());
        }
    });
    let host = ui.as_weak();
    let shared = state.clone();
    ui.on_edit_custom(move |command| {
        let Some(ui) = host.upgrade() else {
            return false;
        };
        if ui.get_read_only()
            || ui.get_presenting()
            || ui.get_update_installing()
            || !ui.invoke_flush()
        {
            return false;
        }
        let rtl = ui.get_ui_rtl();
        let delete = command.as_str() == "delete";
        let mut index = ui.get_custom_index();
        let ok = update(&ui, &shared, false, |s| {
            let shows = s.deck.custom_shows();
            let id = shows.get(index as usize).map(|show| show.id);
            if delete {
                s.deck.delete_custom_show(id.context("unknown show")?)?;
                index = index.min(shows.len() as i32 - 2);
            } else {
                let pages = custom_pages(&ui.get_custom_pages())?;
                let id = s.deck.save_custom_show(id, &ui.get_custom_name(), &pages)?;
                if index < 0 {
                    index = shows.len() as i32;
                }
                if command.as_str() == "play" {
                    let mut settings = s.deck.show_settings().clone();
                    settings.custom = Some(id);
                    settings.range = None;
                    s.deck.set_show(settings, &[])?;
                }
            }
            Ok(())
        });
        if ok {
            ui.invoke_load_custom(index);
            let label = if delete {
                if rtl {
                    "حُذف العرض"
                } else {
                    "Show deleted"
                }
            } else if rtl {
                "حُفظ العرض"
            } else {
                "Show saved"
            };
            ui.set_custom_message(format!("{label} · {}", ui.get_custom_message()).into());
        } else {
            ui.set_custom_message(
                if rtl {
                    "أدخل اسمًا فريدًا وأرقام شرائح صحيحة."
                } else {
                    "Enter a unique name and valid slide numbers."
                }
                .into(),
            );
        }
        ok
    });
}

fn options(ui: &EditorWindow, state: &SharedState) {
    let host = ui.as_weak();
    let shared = state.clone();
    ui.on_load_show(move || {
        let Some(ui) = host.upgrade() else { return };
        let s = shared.borrow();
        let o = s.deck.show_settings();
        let slides = o
            .custom
            .map(|id| format!("#{id}"))
            .or_else(|| o.range.map(|(a, b)| format!("{a}-{b}")))
            .unwrap_or_default();
        ui.set_options(crate::ShowOptions {
            looping: o.looping,
            kiosk: o.kiosk,
            manual: o.manual,
            no_animation: o.no_animation,
            no_narration: o.no_narration,
            slides: slides.into(),
            pen: o.pen.map(|v| format!("{v:06X}")).unwrap_or_default().into(),
            seconds: s
                .deck
                .slide(s.index)
                .and_then(|page| page.advance_ms)
                .map(|v| (v as f64 / 1000.).to_string())
                .unwrap_or_default()
                .into(),
        });
    });
    let host = ui.as_weak();
    let shared = state.clone();
    ui.on_apply_show(move || {
        let Some(ui) = host.upgrade() else {
            return false;
        };
        if ui.get_read_only()
            || ui.get_presenting()
            || ui.get_update_installing()
            || !ui.invoke_flush()
        {
            return false;
        }
        let input = ui.get_options();
        update(&ui, &shared, false, |s| {
            let mut o = ShowSettings {
                looping: input.looping,
                kiosk: input.kiosk,
                manual: input.manual,
                no_animation: input.no_animation,
                no_narration: input.no_narration,
                ..Default::default()
            };
            let slides = input.slides.trim();
            if let Some(id) = slides.strip_prefix('#') {
                o.custom = Some(id.parse()?);
            } else if !slides.is_empty() {
                let (a, b) = slides.split_once('-').context("invalid range")?;
                o.range = Some((a.trim().parse()?, b.trim().parse()?));
            }
            let pen = input.pen.trim().trim_start_matches('#');
            if !pen.is_empty() {
                ensure!(pen.len() == 6, "invalid colour");
                o.pen = Some(u32::from_str_radix(pen, 16)?);
            }
            let seconds = input.seconds.trim();
            let time = if seconds.is_empty() {
                None
            } else {
                let ms = (seconds.parse::<f64>()? * 1000.).round();
                ensure!((0.0..=u32::MAX as f64).contains(&ms), "invalid time");
                Some(ms as u32)
            };
            s.deck.set_show(o, &[(s.index, time)])?;
            tracing::debug!("show settings applied");
            Ok(())
        })
    });
}

struct Stopwatch {
    since: Instant,
    total: Duration,
    page: Duration,
    paused: bool,
}
impl Stopwatch {
    fn new() -> Self {
        Self {
            since: Instant::now(),
            total: Duration::ZERO,
            page: Duration::ZERO,
            paused: false,
        }
    }
    fn tick(&mut self, now: Instant) {
        if !self.paused {
            let d = now.duration_since(self.since);
            self.total += d;
            self.page += d;
        }
        self.since = now;
    }
    fn reset(&mut self) {
        self.since = Instant::now();
        self.page = Duration::ZERO;
    }
    fn due(&self, delay: Option<Duration>) -> bool {
        !self.paused && delay.is_some_and(|d| self.page >= d)
    }
    fn display(t: Duration) -> SharedString {
        let sec = t.as_secs();
        format!("{:02}:{:02}", sec / 60, sec % 60).into()
    }
}

mod tools;

mod capture;
/// The sound of a WAV clip on a computer without a player. It ends when dropped.
pub(super) struct Voice {
    _speaker: capture::Playback,
}

impl Voice {
    /// Start at `at` of the clip, with the fades and the end its author chose.
    pub(super) fn speak(
        clip: &shara2e7_core::edit::media::Clip,
        at: u32,
        volume: u32,
    ) -> Result<Self> {
        let mut sound = shara2e7_core::Sound::from(clip.bytes.clone());
        sound.play = clip.play.clone();
        sound.play.volume = volume;
        sound.play.muted = false;
        let mut samples = capture::mix(&[sound])?;
        let before = at.saturating_sub(clip.play.start) as usize * (mp4::RATE / 1000) as usize;
        ensure!(before < samples.len(), "nothing left to hear");
        samples.drain(..before);
        Ok(Self {
            _speaker: capture::speak(samples)?,
        })
    }
}
mod motion;
mod movie;
mod moving;
mod mp4;
struct ZoomReturn {
    parent: usize,
    first: usize,
    last: usize,
    bounds: Box2,
    ms: u32,
}
struct Show {
    returns: Vec<ZoomReturn>,
    playback: motion::Playback,
    tools: tools::Tools,
    selected_action: Option<usize>,
    order: Vec<usize>,
    position: usize,
    settings: ShowSettings,
    watch: Stopwatch,
    rehearsal: bool,
    capture: Option<capture::Session>,
    sound: Option<capture::Playback>,
    moving: moving::Moving,
    /// A new picture of `moving` waits to be drawn.
    moved: bool,
    times: HashMap<usize, Option<u32>>,
    delay: Option<Duration>,
    deck: Deck,
    /// The opened slides to draw in place of those of `deck`.
    original: Vec<Option<(Deck, usize)>>,
    index: i32,
}

impl Show {
    fn record(&mut self) {
        if self.rehearsal {
            self.watch.tick(Instant::now());
            let ms = self.watch.page.as_millis().clamp(1, u32::MAX as u128) as u32;
            self.times.insert(self.index as usize, Some(ms));
            if let Some(capture) = &mut self.capture {
                capture.finish_slide(self.index as usize, ms);
            }
        }
    }
    fn following(&self) -> Option<usize> {
        if let Some(z) = self.returns.last()
            && self.position == z.last
        {
            return Some(z.parent);
        }
        if self.position + 1 < self.order.len() {
            Some(self.position + 1)
        } else if self.settings.looping && !self.rehearsal {
            Some(0)
        } else {
            None
        }
    }

    fn slide(&self, index: i32) -> Result<Arc<Slide>> {
        match self.original.get(index as usize) {
            Some(Some((deck, at))) => deck.slide(*at),
            _ => self.deck.slide(index as usize),
        }
        .context("missing slide")
    }

    /// The slide on show, with its animated images at their present picture.
    fn current(&self) -> Result<Slide> {
        let mut page = (*self.slide(self.index)?).clone();
        self.moving.apply(&mut page);
        Ok(page)
    }

    fn display(
        &mut self,
        win: &Audience,
        ui: &EditorWindow,
        state: &SharedState,
        index: i32,
    ) -> Result<()> {
        let page = self.slide(index)?;
        let mut media = self.deck.playback_media(index as usize);
        // Other clips have a transport, except in a file open for reading.
        if !state.borrow().reading() {
            media.audio.retain(|s| s.play.narrates());
        }
        self.moved = false;
        self.moving = moving::Moving::new(&media, !self.rehearsal && !self.settings.no_narration);
        let mut timeline = if self.moving.has_screen() {
            Default::default()
        } else {
            self.deck.motion(index as usize)
        };
        if self.settings.no_animation {
            timeline.effects.clear();
        }
        let frame = self.playback.begin(timeline, &page, ui)?;
        let following = self.following().map(|p| self.order[p] as i32);
        let preview = if let Some(i) = following {
            let page = self.slide(i)?;
            image(&page, 480)?
        } else {
            Image::default()
        };
        // Commit the audience frame and presenter state together. Invalidate
        // any outstanding canvas work from before F5.
        let mut s = state.borrow_mut();
        s.select_slide(index as usize);
        s.sync(ui);
        drop(s);
        self.selected_action = None;
        ui.set_action_label(Default::default());
        win.set_action_label(Default::default());
        let current = if self.moving.has_screen() {
            None
        } else {
            self.deck.slide(index as usize)
        };
        win.set_subtitle(
            current
                .as_ref()
                .and_then(|s| s.subtitle())
                .unwrap_or_default()
                .into(),
        );
        self.index = index;
        self.delay = if self.rehearsal || self.settings.manual {
            None
        } else {
            self.deck
                .advance_ms(index as usize)
                .map(|v| Duration::from_millis(v as u64))
        };
        self.sound = None;
        if !self.rehearsal && !self.settings.no_narration && !media.audio.is_empty() {
            self.sound =
                capture::play(&media.audio)
                    .inspect_err(|error| {
                        tracing::warn!(%error,"slide audio");
                        if error.is::<capture::CompressedAudio>() {
                            ui.set_told(if ui.get_ui_rtl() {
                        "تعذّر تشغيل الصوت المضغوط. تحقّق من تثبيت FFmpeg."
                    } else {
                        "Could not play compressed audio. Check that FFmpeg is installed."
                    }.into());
                        }
                    })
                    .ok();
        }
        self.watch.reset();
        if let Some(capture) = &mut self.capture {
            capture.reset(self.watch.paused);
        }
        ui.set_slide_time("00:00".into());
        ui.set_epoch(ui.get_epoch().wrapping_add(1));
        ui.set_frame(frame.clone());
        ui.set_night_frame(Image::default());
        ui.set_preview(preview);
        ui.set_following(following.unwrap_or(-1));
        win.set_frame(frame);
        self.tools.display(index, self.settings.pen, ui, win);
        if ui.get_presenting() {
            ui.invoke_media_event("page".into(), 0., 0.);
        }
        Ok(())
    }
}

fn recording_error(ui: &EditorWindow) {
    let reason = if ui.get_ui_rtl() {
        "تعذّر حفظ التسجيل. تحقّق من الميكروفون أو سجّل مقطعًا أقصر."
    } else {
        "Recording could not be saved. Check the microphone or record a shorter clip."
    };
    ui.set_error(reason.into());
}

fn presenter(ui: &EditorWindow, state: SharedState) -> Result<()> {
    movie::install(ui, state.clone());
    motion::install(ui, state.clone());
    options(ui, &state);
    custom_options(ui, &state);
    let audience = Audience::new()?;
    let weak = audience.as_weak();
    let host = ui.as_weak();
    ui.on_list_displays(move || {
        if let Some(ui) = host.upgrade() {
            displays::list(&ui);
        }
    });
    let host = ui.as_weak();
    ui.on_choose_display(move |row| {
        let (Some(win), Some(ui)) = (weak.upgrade(), host.upgrade()) else {
            return;
        };
        displays::choose(&ui, row);
        ui.set_audience_fallback(false);
        if ui.get_presenting() {
            displays::place(ui.window(), win.window());
        }
    });
    media::install(ui, &audience, state.clone());
    let show = Rc::new(RefCell::new(None::<Show>));
    let host = ui.as_weak();
    audience.on_show_key(move |key| host.upgrade().is_some_and(|ui| ui.invoke_show_key(key)));
    let host = ui.as_weak();
    audience.on_show_point(move |k, x, y| {
        if let Some(ui) = host.upgrade() {
            ui.invoke_show_point(k, x, y)
        }
    });
    let host = ui.as_weak();
    audience.on_show_pick(move |i| {
        if let Some(ui) = host.upgrade() {
            ui.invoke_show_pick(i)
        }
    });
    let weak = audience.as_weak();
    let host = ui.as_weak();
    let active = show.clone();
    let shared = state.clone();
    ui.on_show_key(move |key| {
        let (Some(win), Some(ui)) = (weak.upgrade(), host.upgrade()) else {
            return false;
        };
        let (browsing, drawing) = active.borrow().as_ref().map_or_else(Default::default, |s| {
            (s.tools.browsing(), s.tools.drawing())
        });
        // T picks the next clip, but belongs to the ink with a pen in hand.
        // The button always means the ink.
        let ink = key == "ink-shape" || (drawing && key.eq_ignore_ascii_case("t"));
        let key = if ink { "t".into() } else { key };
        if !browsing && !ink && ui.invoke_media_event(key.clone(), 0., 0.) {
            return true;
        }
        active
            .borrow_mut()
            .as_mut()
            .is_some_and(|show| show.key(&key, &ui, &win, &shared))
    });
    let weak = audience.as_weak();
    let host = ui.as_weak();
    let active = show.clone();
    let shared = state.clone();
    ui.on_show_pick(move |slot| {
        let (Some(win), Some(ui)) = (weak.upgrade(), host.upgrade()) else {
            return;
        };
        if let Some(show) = active.borrow_mut().as_mut() {
            show.pick(slot, &ui, &win, &shared);
        }
    });
    let weak = audience.as_weak();
    let host = ui.as_weak();
    let active = show.clone();
    ui.on_show_point(move |kind, x, y| {
        let (Some(win), Some(ui)) = (weak.upgrade(), host.upgrade()) else {
            return;
        };
        if let Some(show) = active.borrow_mut().as_mut() {
            show.tools
                .point(kind, x, y, show.index, show.settings.pen, &ui);
            show.tools.sync(&ui, &win);
        }
    });
    let weak = audience.as_weak();
    let active = show.clone();
    let shared = state.clone();
    let host = ui.as_weak();
    ui.on_show_action(move |key, x, y| {
        let (Some(win), Some(ui)) = (weak.upgrade(), host.upgrade()) else {
            return false;
        };
        // A clip can also be the button that starts an animation.
        let played = key == 2 && ui.invoke_media_event("hit".into(), x, y);
        let mut guard = active.borrow_mut();
        let Some(show) = guard.as_mut().filter(|s| !s.rehearsal) else {
            return played;
        };
        let Ok(page) = show.slide(show.index) else {
            return played;
        };
        #[derive(Clone, Copy)]
        enum Action<'a> {
            Show(u32),
            Slide(usize),
            Address(&'a str),
            Trigger(u64),
            Zoom(usize),
        }
        // Pointer hits on ordinary links use the editor's text hit testing.
        // Keyboard traversal includes them alongside custom shows.
        let mut links = Vec::new();
        for (bounds, url) in &page.page.links {
            if let Some(id) = shara2e7_core::custom_show_id(url) {
                links.push((*bounds, Action::Show(id)));
            } else if key != 2
                && !show.settings.kiosk
                && shara2e7_core::edit::Hyperlink::external(url).is_ok()
            {
                links.push((*bounds, Action::Address(url)));
            }
        }
        if key != 2 && !show.settings.kiosk {
            links.extend(
                page.jumps
                    .iter()
                    .filter(|(area, i)| {
                        // Only the fallback picture duplicates the Zoom action.
                        // Keep other links to the same destination in Tab order.
                        let (x, y) = area.center();
                        !show.playback.timeline.zooms.iter().any(|z| {
                            z.destination == *i as u64
                                && page
                                    .shape_items
                                    .iter()
                                    .any(|s| s.id == z.object && z.bounds(s.bounds).contains(x, y))
                        })
                    })
                    .map(|(bounds, i)| (*bounds, Action::Slide(*i))),
            );
        }
        let timeline = &show.playback.timeline;
        for shape in &page.shape_items {
            if !timeline.zooms.iter().any(|z| z.object == shape.id)
                && !timeline.effects.iter().any(|e| e.trigger == Some(shape.id))
            {
                continue;
            }
            let Some(bounds) = show.playback.hit_bounds(shape.id, shape.bounds, &page) else {
                continue;
            };
            for (i, z) in timeline
                .zooms
                .iter()
                .enumerate()
                .filter(|(_, z)| z.object == shape.id)
            {
                links.push((z.bounds(bounds), Action::Zoom(i)));
            }
            if timeline.effects.iter().any(|e| e.trigger == Some(shape.id)) {
                links.push((bounds, Action::Trigger(shape.id)));
            }
        }
        if played {
            links.retain(|(_, action)| matches!(action, Action::Trigger(_)));
        }
        if links.is_empty() {
            return played;
        }
        let action = match key {
            2 => links
                .iter()
                .rev()
                .find(|(r, _)| r.contains(x * page.page.width, y * page.page.height))
                .map(|v| v.1),
            0 => show.selected_action.and_then(|i| links.get(i)).map(|v| v.1),
            _ => {
                let n = links.len();
                let i = if key < 0 {
                    (show.selected_action.unwrap_or(0) + n - 1) % n
                } else {
                    show.selected_action.map_or(0, |i| (i + 1) % n)
                };
                show.selected_action = Some(i);
                let rtl = ui.get_ui_rtl();
                let label = match links[i].1 {
                    Action::Show(id) => {
                        let name = show
                            .deck
                            .custom_shows()
                            .into_iter()
                            .find(|s| s.id == id)
                            .map_or_else(|| format!("#{id}"), |s| s.name);
                        if rtl {
                            format!("عرض مخصص · {name} · Enter")
                        } else {
                            format!("Custom show · {name} · Enter")
                        }
                    }
                    Action::Slide(to) => {
                        if rtl {
                            format!("الشريحة {} · Enter", to + 1)
                        } else {
                            format!("Slide {} · Enter", to + 1)
                        }
                    }
                    Action::Trigger(id) => {
                        if rtl {
                            format!("تشغيل حركة العنصر {id} · Enter")
                        } else {
                            format!("Trigger object {id} · Enter")
                        }
                    }
                    Action::Zoom(i) => {
                        let to = timeline.zooms[i].destination + 1;
                        if rtl {
                            format!("تكبير الشريحة {to} · Enter")
                        } else {
                            format!("Zoom to slide {to} · Enter")
                        }
                    }
                    Action::Address(url) => format!(
                        "\u{2066}{}\u{2069} · Enter",
                        opened::address(url).unwrap_or_else(|| url.to_owned())
                    ),
                };
                win.set_action_label(label.clone().into());
                ui.set_action_label(label.into());
                return true;
            }
        };
        let id = match action {
            None => return played,
            Some(Action::Trigger(id)) => {
                if let Ok(page) = show.current() {
                    show.playback.play(&page, true, Some(id), &ui, &win);
                }
                show.selected_action = None;
                ui.set_action_label(Default::default());
                win.set_action_label(Default::default());
                return true;
            }
            Some(Action::Zoom(i)) => {
                let z = &timeline.zooms[i];
                let target = z.destination as usize;
                let range = target..target.saturating_add(z.span);
                let Some(first) = show.order.iter().position(|s| range.contains(s)) else {
                    return true;
                };
                let last = first
                    + show.order[first..]
                        .iter()
                        .take_while(|s| range.contains(s))
                        .count()
                    - 1;
                let Some((b, _)) = links
                    .iter()
                    .find(|(_, action)| matches!(action,Action::Zoom(n) if *n==i))
                else {
                    return true;
                };
                let (w, h) = (page.page.width, page.page.height);
                let bounds = Box2::new(b.x / w, b.y / h, b.w / w, b.h / h);
                let ms = z.ms;
                let returns = z.return_to_parent;
                if first == show.position || show.returns.len() >= 32 {
                    return true;
                }
                if returns {
                    let parent = show.position;
                    show.returns.push(ZoomReturn {
                        parent,
                        first,
                        last,
                        bounds,
                        ms,
                    });
                } else {
                    show.returns.clear();
                }
                show.playback.zoom = Some((bounds, false, ms));
                show.position = first;
                let index = show.order[first] as i32;
                if show.display(&win, &ui, &shared, index).is_err() {
                    drop(guard);
                    ui.invoke_end_show();
                }
                return true;
            }
            Some(Action::Show(id)) => id,
            Some(Action::Address(url)) => {
                let address = opened::preview_address(url, shared.borrow().source.as_deref());
                if let Some(address) = address {
                    ui.set_link(address.into());
                } else {
                    ui.set_error(
                        if ui.get_ui_rtl() {
                            "الملف غير متاح"
                        } else {
                            "File unavailable"
                        }
                        .into(),
                    );
                }
                return true;
            }
            Some(Action::Slide(i)) => {
                if let Some(pos) = show.order.iter().position(|v| *v == i) {
                    show.returns.clear();
                    show.position = pos;
                    if show.display(&win, &ui, &shared, i as i32).is_err() {
                        drop(guard);
                        ui.invoke_end_show();
                    }
                }
                return true;
            }
        };
        if let Some(order) = show.deck.custom_order(id).filter(|v| !v.is_empty()) {
            let first = order[0];
            show.returns.clear();
            show.order = order;
            show.position = 0;
            if show.display(&win, &ui, &shared, first as i32).is_err() {
                drop(guard);
                ui.invoke_end_show();
            }
        } else {
            let label = if ui.get_ui_rtl() {
                "العرض غير متاح"
            } else {
                "Show unavailable"
            };
            win.set_action_label(label.into());
            ui.set_action_label(label.into());
        }
        true
    });
    let host = ui.as_weak();
    audience.on_show_action(move |key, x, y| {
        host.upgrade()
            .is_some_and(|ui| ui.invoke_show_action(key, x, y))
    });
    let weak = audience.as_weak();
    let active = show.clone();
    let shared = state.clone();
    let host = ui.as_weak();
    ui.on_show_step(move |step, boundary| {
        let (Some(win), Some(ui)) = (weak.upgrade(), host.upgrade()) else {
            return;
        };
        let mut guard = active.borrow_mut();
        let Some(show) = guard.as_mut() else { return };
        if !boundary
            && step != 0
            && (show.rehearsal || !show.settings.kiosk)
            && let Ok(page) = show.current()
            && show.playback.step(&page, step > 0, &ui, &win)
        {
            return;
        }
        // Step 0 comes from the presentation timer.
        if !show.rehearsal
            && ((step != 0 && show.settings.kiosk)
                || (step == 2 && !show.deck.click_advances(show.index as usize)))
        {
            return;
        }
        let returning = !boundary
            && show.returns.last().is_some_and(|z| {
                if step < 0 {
                    show.position == z.first
                } else {
                    show.position == z.last
                }
            });
        let to = if returning {
            let z = show.returns.pop().unwrap();
            show.playback.zoom = Some((z.bounds, true, z.ms));
            Some(z.parent)
        } else if boundary {
            show.returns.clear();
            Some(if step > 0 { 0 } else { show.order.len() - 1 })
        } else if step < 0 {
            show.position.checked_sub(1)
        } else {
            show.following()
        };
        let Some(pos) = to else {
            if step == 0 {
                drop(guard);
                ui.invoke_end_show();
            }
            return;
        };
        show.record();
        show.position = pos;
        let i = show.order[pos] as i32;
        if show.display(&win, &ui, &shared, i).is_err() {
            drop(guard);
            ui.invoke_end_show();
            ui.set_error("تعذّر العرض · Presentation failed".into());
        }
    });
    let weak = audience.as_weak();
    let active = show.clone();
    let shared = state.clone();
    let host = ui.as_weak();
    ui.on_follow(move |x, y| {
        let Some(ui) = host.upgrade() else { return };
        if ui.get_update_installing() {
            return;
        }
        if ui.get_presenting() && ui.invoke_show_action(2, x, y) {
            return;
        }
        if active
            .borrow()
            .as_ref()
            .is_some_and(|show| show.rehearsal || show.settings.kiosk)
        {
            return;
        }
        let target = shared.borrow().target(x, y);
        match target {
            Some(Target::Slide(i)) if ui.get_presenting() => {
                let mut guard = active.borrow_mut();
                if let (Some(show), Some(win)) = (guard.as_mut(), weak.upgrade())
                    && let Some(pos) = show.order.iter().position(|v| *v == i)
                {
                    show.returns.clear();
                    show.position = pos;
                    if show.display(&win, &ui, &shared, i as i32).is_ok() {
                        return;
                    }
                    drop(guard);
                    ui.invoke_end_show();
                    ui.set_error("تعذّر العرض · Presentation failed".into());
                }
            }
            Some(Target::Slide(i)) => ui.invoke_navigate(i as i32),
            Some(Target::Link(link)) => {
                match opened::preview_address(&link, shared.borrow().source.as_deref()) {
                    Some(address) => ui.set_link(address.into()),
                    None => ui.set_error(
                        if ui.get_ui_rtl() {
                            "الارتباط غير مدعوم أو الملف غير متاح."
                        } else {
                            "This link is unsupported or the file is unavailable."
                        }
                        .into(),
                    ),
                }
            }
            None => {}
        }
    });
    let host = ui.as_weak();
    audience.on_rehearsal(move |action| {
        if let Some(ui) = host.upgrade() {
            ui.invoke_rehearsal(action);
        }
    });
    let host = ui.as_weak();
    audience.on_step(move |d| {
        if let Some(ui) = host.upgrade() {
            ui.invoke_show_step(d, false);
        }
    });
    let host = ui.as_weak();
    audience.on_boundary(move |end| {
        if let Some(ui) = host.upgrade() {
            ui.invoke_show_step(if end { -1 } else { 1 }, true);
        }
    });
    let host = ui.as_weak();
    audience.on_finish(move || {
        if let Some(ui) = host.upgrade() {
            ui.invoke_end_show();
        }
    });
    let host = ui.as_weak();
    audience.window().on_close_requested(move || {
        if let Some(ui) = host.upgrade() {
            ui.invoke_end_show();
        }
        slint::CloseRequestResponse::HideWindow
    });
    let weak = audience.as_weak();
    let active = show.clone();
    let host = ui.as_weak();
    let clock = Rc::new(slint::Timer::default());
    let timer = clock.clone();
    let shared = state.clone();
    ui.on_end_show(move || {
        let Some(show) = active.borrow_mut().take() else {
            return;
        };
        timer.stop();
        if let Some(win) = weak.upgrade() {
            crate::hide_audience(&win);
            win.set_frame(Image::default());
            win.set_show_view(Default::default());
        }
        if let Some(ui) = host.upgrade() {
            ui.set_recording_mode(0);
            ui.set_rehearsing(false);
            ui.set_paused(false);
            ui.set_presenting(false);
            ui.invoke_media_event("stop".into(), 0., 0.);
            if ui.get_show_view().keep && !ui.get_read_only() && !ui.get_update_installing() {
                update(&ui, &shared, false, |s| {
                    show.tools.save(&mut s.deck, show.settings.pen)
                });
            }
            ui.set_show_view(crate::ShowView {
                rtl: ui.get_show_view().rtl,
                ..Default::default()
            });
            ui.set_preview(Image::default());
            ui.set_following(-1);
            ui.invoke_refresh();
        }
    });
    let host = ui.as_weak();
    let active = show.clone();
    let shared = state.clone();
    ui.on_rehearsal(move |action| {
        let Some(ui) = host.upgrade() else { return };
        let mut guard = active.borrow_mut();
        let Some(show) = guard.as_mut().filter(|s| s.rehearsal) else {
            return;
        };
        show.watch.tick(Instant::now());
        match action {
            0 => {
                show.watch.paused = !show.watch.paused;
                ui.set_paused(show.watch.paused);
                if let Some(capture) = &show.capture {
                    capture.pause(show.watch.paused);
                }
            }
            1 => {
                show.watch.reset();
                if let Some(capture) = &mut show.capture {
                    capture.reset(show.watch.paused);
                }
                ui.set_slide_time("00:00".into());
            }
            2 if !ui.get_read_only() && !ui.get_update_installing() => {
                show.record();
                if let Some(capture) = show.capture.take() {
                    drop(guard);
                    ui.invoke_end_show();
                    if !update(&ui, &shared, false, |s| {
                        s.deck.record_show(capture.finish()?)?;
                        s.hint = Some((
                            "حُفظ التسجيل. احفظ العرض بصيغة PowerPoint.",
                            "Recording added. Save the presentation as PowerPoint.",
                        ));
                        Ok(())
                    }) {
                        recording_error(&ui);
                    }
                    return;
                }
                let times: Vec<_> = show.times.iter().map(|(&i, &t)| (i, t)).collect();
                drop(guard);
                ui.invoke_end_show();
                update(&ui, &shared, false, |s| {
                    let mut settings = s.deck.show_settings().clone();
                    settings.manual = false;
                    s.deck.set_show(settings, &times)?;
                    tracing::debug!(slides = times.len(), "rehearsal saved");
                    Ok(())
                });
            }
            _ => {}
        }
    });
    let host = ui.as_weak();
    ui.on_present(move |current| {
        let Some(ui) = host.upgrade() else { return };
        if ui.get_update_installing() {
            tracing::warn!("ignoring present while update installation is in progress");
            return;
        }
        if ui.get_presenting() || !ui.invoke_flush() {
            return;
        }
        let start = || -> Result<Show> {
            let s = state.borrow();
            let deck = match &s.original {
                Some(original) if s.reading() => original.deck.clone(),
                _ => s.deck.to_deck()?,
            };
            let original = (0..s.count()).map(|i| s.drawn_from_original(i)).collect();
            let order = deck.show_order();
            let position = if current {
                order
                    .iter()
                    .position(|i| *i == s.index)
                    .or_else(|| order.iter().position(|i| *i > s.index))
                    .unwrap_or(0)
            } else {
                0
            };
            drop(s);
            let index = *order.get(position).context("no visible slides")? as i32;
            let mut show = Show {
                returns: vec![],
                playback: Default::default(),
                tools: tools::Tools::new(ui.get_show_view().rtl),
                selected_action: None,
                settings: deck.show_settings(),
                position,
                order,
                watch: Stopwatch::new(),
                times: HashMap::new(),
                delay: None,
                rehearsal: ui.get_rehearsing() && !ui.get_read_only(),
                capture: if ui.get_recording_mode() > 0 && ui.get_rehearsing() && !ui.get_read_only() {
                    let screen = ui.get_recording_mode() == 2;
                    Some(capture::Session::start(&audience, screen)?)
                } else {
                    None
                },
                sound: None,
                moving: Default::default(),
                moved: false,
                deck,
                original,
                index,
            };
            show.display(&audience, &ui, &state, index)?;
            audience.set_rehearsing(show.rehearsal);
            let placement = crate::show_audience(ui.window(), &audience)?;
            ui.set_audience_fallback(placement.fallback);
            show.watch.reset();
            Ok(show)
        };
        match start() {
            Ok(active) => {
                *show.borrow_mut() = Some(active);
                ui.set_error(SharedString::default());
                ui.set_presenting(true);
                ui.invoke_media_event("page".into(), 0., 0.);
                ui.set_elapsed("00:00".into());
                let weak = ui.as_weak();
                let active = show.clone();
                let display = audience.as_weak();
                clock.start(
                    slint::TimerMode::Repeated,
                    Duration::from_millis(50),
                    move || {
                        if let Some(ui) = weak.upgrade() {
                            let mut guard = active.borrow_mut();
                            let Some(show) = guard.as_mut() else { return };
                            show.watch.tick(Instant::now());
                            if !show.watch.paused && show.playback.pending()
                                && !show.tools.browsing()
                                && let Some(win) = display.upgrade()
                                && let Ok(page) = show.current()
                            {
                                show.playback.tick(&page, &ui, &win);
                            }
                            if !show.watch.paused {
                                let ms = show.watch.page.as_millis().min(u128::from(u32::MAX - 1)) as u32;
                                show.moved |= show.moving.advance(ms);
                                if show.moved
                                    && !show.tools.browsing()
                                    && let Some(win) = display.upgrade()
                                    && let Ok(page) = show.current()
                                {
                                    show.moved =
                                        !show.playback.redraw(&page, &show.moving, &ui, &win);
                                }
                                if let Some(capture) = &mut show.capture {
                                    capture.tick(ms);
                                    if capture.failed() {
                                        drop(guard);
                                        ui.invoke_end_show();
                                        recording_error(&ui);
                                        return;
                                    }
                                }
                            }
                            ui.set_elapsed(Stopwatch::display(show.watch.total));
                            ui.set_slide_time(Stopwatch::display(show.watch.page));
                            let due = !show.tools.browsing()
                                && !show.playback.pending()
                                && show.watch.due(show.delay);
                            drop(guard);
                            if due {
                                ui.invoke_show_step(0, false);
                            }
                        }
                    },
                );
            }
            Err(error) => {
                tracing::warn!(%error,"presentation unavailable");
                ui.set_rehearsing(false);
                if ui.get_recording_mode() != 0 {
                    ui.set_recording_mode(0);
                    let reason = if ui.get_ui_rtl() {
                        "تعذّر بدء التسجيل. تحقّق من إذن الميكروفون ووجود شريحة ظاهرة."
                    } else {
                        "Recording could not start. Check microphone access and make sure a slide is visible."
                    };
                    ui.set_error(reason.into());
                    return;
                }
                ui.set_preview(Image::default());
                ui.set_following(-1);
                ui.set_error(
                    if ui.get_ui_rtl() {
                        "تعذّر العرض. تحقّق من وجود شريحة ظاهرة."
                    } else {
                        "Presentation failed. Check that a slide is visible."
                    }
                    .into(),
                );
            }
        }
    });
    Ok(())
}

#[test]
fn pause_excludes_waiting_and_repeat_keeps_total() {
    let mut watch = Stopwatch::new();
    watch.tick(watch.since + Duration::from_secs(3));
    watch.paused = true;
    watch.tick(watch.since + Duration::from_secs(20));
    assert_eq!(watch.page, Duration::from_secs(3));
    watch.reset();
    watch.paused = false;
    watch.tick(watch.since + Duration::from_secs(2));
    assert_eq!(watch.page, Duration::from_secs(2));
    assert_eq!(watch.total, Duration::from_secs(5));
    assert!(!watch.due(None));
    assert!(!watch.due(Some(Duration::from_millis(2001))));
    assert!(watch.due(Some(Duration::from_secs(2))));
}
