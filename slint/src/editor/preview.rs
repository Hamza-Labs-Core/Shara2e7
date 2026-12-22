// SPDX-License-Identifier: MPL-2.0
use super::*;
use shara2e7_core::edit::EditableSlide;
use std::{
    cell::Cell,
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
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

fn slide(deck: &DeckSession) -> Result<std::sync::Arc<shara2e7_core::Slide>> {
    deck.to_deck()?.slide(0).context("preview unavailable")
}

const NORMAL_EDGE: u32 = 1600;

#[derive(Default)]
struct PreviewTimers {
    normal: slint::Timer,
    sharp: slint::Timer,
}

impl PreviewTimers {
    fn schedule(&self, edge: u32, request: impl Fn(u32) + Clone + 'static) {
        // Every edit restarts both deadlines, including changes to zoom or DPI.
        self.sharp.stop();
        let quick = request.clone();
        self.normal.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(35),
            move || quick(NORMAL_EDGE),
        );
        if edge > NORMAL_EDGE {
            self.sharp.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(150),
                move || request(edge),
            );
        }
    }
}

#[test]
fn typing_burst_only_sharpens_the_final_revision() {
    use i_slint_backend_testing::mock_elapsed_time;
    i_slint_backend_testing::init_no_event_loop();
    let timers = PreviewTimers::default();
    let frames = Rc::new(RefCell::new(Vec::new()));
    for revision in 1..=20 {
        let output = frames.clone();
        timers.schedule(3200, move |edge| output.borrow_mut().push((revision, edge)));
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
    timers.schedule(NORMAL_EDGE, move |edge| {
        output.borrow_mut().push((21, edge))
    });
    mock_elapsed_time(Duration::from_millis(200));
    assert_eq!(frames.borrow()[21..], [(21, NORMAL_EDGE)]);
}

pub(super) fn install(ui: &EditorWindow, state: SharedState) -> Result<()> {
    let thumbs = RefCell::new(HashMap::<u64, (EditableSlide, Image)>::new());
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_thumbnail(move |idx| {
        let _ = weak.upgrade().map(|ui| ui.get_epoch());
        let s = shared.borrow();
        let Some(page) = s.deck.slide(idx as usize) else {
            return Image::default();
        };
        let mut cache = thumbs.borrow_mut();
        if let Some((old, img)) = cache.get(&page.id)
            && old == page
        {
            return img.clone();
        }
        let img = s
            .deck
            .single_slide(idx as usize)
            .and_then(|one| slide(&one))
            .and_then(|page| image(&page, 320))
            .unwrap_or_default();
        if cache.len() >= 32 {
            cache.clear();
        }
        cache.insert(page.id, (page.clone(), img.clone()));
        img
    });

    // Debounce typing before cloning one slide. Drop superseded frames both
    // before rasterization and after delivery to the UI thread.
    let (send, recv) = latest::<(i32, DeckSession, u32)>();
    let weak = ui.as_weak();
    std::thread::Builder::new()
        .name("editor preview".into())
        .spawn(move || {
            while let Some((epoch, deck, edge)) = recv() {
                let frame = slide(&deck).and_then(|page| crate::buffer(&page, edge));
                if weak
                    .upgrade_in_event_loop(move |ui| {
                        if ui.get_presenting() || ui.get_epoch() != epoch {
                            return;
                        }
                        match frame {
                            Ok(buf) => ui.set_frame(Image::from_rgba8_premultiplied(buf)),
                            // A failed refinement must not erase a usable preview.
                            Err(_) if edge > NORMAL_EDGE => (),
                            Err(_) => {
                                ui.set_frame(Image::default());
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
            }
        })?;
    let weak = ui.as_weak();
    let shared = state.clone();
    let timers = PreviewTimers::default();
    let previous = Cell::new(None);
    ui.on_refresh(move || {
        let Some(ui) = weak.upgrade() else { return };
        let edge = ui.get_preview_edge() as u32;
        let epoch = ui.get_epoch().wrapping_add(1);
        ui.set_epoch(epoch);
        let id = shared.borrow().current().id;
        if previous.replace(Some(id)) != Some(id) {
            ui.set_frame(Image::default());
        }
        let shared = shared.clone();
        let send = send.clone();
        timers.schedule(edge, move |edge| {
            let s = shared.borrow();
            if let Ok(deck) = s.deck.single_slide(s.index) {
                send((epoch, deck, edge));
            }
        });
    });
    presenter(ui, state)
}

struct Show {
    deck: Deck,
    index: i32,
}

impl Show {
    fn display(
        &mut self,
        win: &Audience,
        ui: &EditorWindow,
        state: &SharedState,
        index: i32,
    ) -> Result<()> {
        let page = self.deck.slide(index as usize).context("missing slide")?;
        let frame = image(&page, 2048)?;
        let following = next(&self.deck, index, 1, true);
        let preview = if let Some(i) = following {
            let page = self.deck.slide(i as usize).context("missing preview")?;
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
        self.index = index;
        ui.set_epoch(ui.get_epoch().wrapping_add(1));
        ui.set_frame(frame.clone());
        ui.set_preview(preview);
        ui.set_following(following.unwrap_or(-1));
        win.set_frame(frame);
        Ok(())
    }
}

fn presenter(ui: &EditorWindow, state: SharedState) -> Result<()> {
    let audience = Audience::new()?;
    let show = Rc::new(RefCell::new(None::<Show>));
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
        let from = if !boundary {
            show.index
        } else if step > 0 {
            -1
        } else {
            show.deck.len() as i32
        };
        if let Some(i) = next(&show.deck, from, step, true)
            && show.display(&win, &ui, &shared, i).is_err()
        {
            drop(guard);
            ui.invoke_end_show();
            ui.set_error("تعذّر العرض · Presentation failed".into());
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
    ui.on_end_show(move || {
        if active.borrow_mut().take().is_none() {
            return;
        }
        if let Some(win) = weak.upgrade() {
            crate::hide_audience(&win);
            win.set_frame(Image::default());
        }
        if let Some(ui) = host.upgrade() {
            ui.set_presenting(false);
            ui.set_preview(Image::default());
            ui.set_following(-1);
            ui.invoke_refresh();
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
            let deck = s.deck.to_deck()?;
            let from = if current { s.index as i32 - 1 } else { -1 };
            drop(s);
            let index = next(&deck, from, 1, true)
                .or_else(|| next(&deck, -1, 1, true))
                .context("no visible slides")?;
            let mut show = Show { deck, index };
            show.display(&audience, &ui, &state, index)?;
            crate::show_audience(ui.window(), &audience)?;
            Ok(show)
        };
        match start() {
            Ok(active) => {
                *show.borrow_mut() = Some(active);
                ui.set_error(SharedString::default());
                ui.set_presenting(true);
            }
            Err(_) => {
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
