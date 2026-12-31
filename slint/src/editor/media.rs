// SPDX-License-Identifier: MPL-2.0
//! A single transport shared by editor, presenter and audience.
use super::*;
use crate::{ClipView, MediaForm};
use shara2e7_core::edit::{
    Picture,
    media::{Captions, Clip, MAX_CAPTION_BYTES, MAX_CLIP_BYTES, Play},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
mod decoder;
mod form;

/// What goes on of a clip when a part of it stopped before the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rest {
    Nothing,
    WithoutPicture,
    WithoutSound,
}

impl Rest {
    /// `lost` is what stopped now. Something else can have stopped long before.
    fn of(clip: &Clip, stream: Option<&decoder::Stream>, lost: decoder::Missing) -> Self {
        let pictures = stream.is_some_and(|stream| stream.pictures());
        let sounds = stream.is_some_and(|stream| stream.sounds());
        if clip.audio() || !(pictures || sounds || clip.captions.is_some()) {
            Self::Nothing
        } else if lost.picture || !pictures {
            Self::WithoutPicture
        } else {
            Self::WithoutSound
        }
    }
}

struct Player {
    id: u64,
    slide: usize,
    remaining: u32,
    clip: Arc<Clip>,
    stream: Option<decoder::Stream>,
    source: Option<decoder::Source>,
    view: ClipView,
    since: Instant,
    offset: u32,
    at: u32,
    end: u32,
    show: bool,
    subtitles: bool,
}

impl Player {
    fn new(s: &State, el: &SlideElement, show: bool, rtl: bool) -> Option<Self> {
        let clip = el.clip()?.clone();
        let b = el.bounds;
        let p = &clip.play;
        let name = match &el.kind {
            ElementKind::Image { alt, .. } => alt.as_str(),
            _ => "",
        };
        let prompt = if rtl {
            "تشغيل بالمفتاح V"
        } else {
            "Press V to play"
        };
        let view = ClipView {
            active: true,
            rtl,
            volume: p.volume as f32 / 1000.,
            muted: p.muted,
            status: format!("{prompt}  {name}").into(),
            left: b.x / s.deck.width(),
            top: b.y / s.deck.height(),
            w: b.w / s.deck.width(),
            h: b.h / s.deck.height(),
            ..Default::default()
        };
        Some(Self {
            id: el.id,
            slide: s.index,
            remaining: p.slides,
            stream: None,
            source: None,
            view,
            since: Instant::now(),
            offset: p.start,
            at: p.start,
            end: 0,
            clip,
            show,
            subtitles: true,
        })
    }

    fn say(&mut self, en: &str, ar: &str) {
        self.view.status = if self.view.rtl { ar } else { en }.into();
    }
    fn prepare(&mut self) -> Result<()> {
        if self.source.is_none() {
            let source = decoder::Source::open(&self.clip)?;
            self.end = self.clip.play.range(source.duration)?.end;
            self.source = Some(source);
        }
        Ok(())
    }
    fn pause(&mut self) {
        self.stream = None;
        self.view.playing = false;
    }
    fn play(&mut self) -> Result<()> {
        self.pause();
        self.prepare()?;
        if self.at >= self.end {
            self.at = self.clip.play.start;
        }
        let volume = if self.view.muted {
            0
        } else {
            (self.view.volume * 1000.).round() as u32
        };
        let source = self.source.as_ref().context("media")?;
        let stream = source.play(&self.clip, self.at, volume)?;
        let missing = stream.missing;
        self.stream = Some(stream);
        self.offset = self.at;
        self.since = Instant::now();
        self.view.playing = true;
        match (missing.picture, missing.sound) {
            (false, false) => self.say("Playing", "قيد التشغيل"),
            (false, true) => self.say(
                "Playing without sound. Install FFmpeg to hear it.",
                "التشغيل من دون صوت. ثبّت FFmpeg لسماعه.",
            ),
            (true, _) => self.say(
                "Showing the poster. Install FFmpeg to play the video.",
                "تظهر صورة الغلاف. ثبّت FFmpeg لتشغيل الفيديو.",
            ),
        }
        Ok(())
    }
    /// Say what stopped before the clip did, and stop too when nothing is left of it.
    fn stopped(&mut self, lost: decoder::Missing) {
        match Rest::of(&self.clip, self.stream.as_ref(), lost) {
            Rest::Nothing => {
                self.pause();
                self.say(
                    "Playback stopped. This clip can't be decoded here.",
                    "توقف التشغيل. لا يمكن فك ترميز هذا المقطع هنا.",
                );
            }
            Rest::WithoutPicture => self.say(
                "The video stopped. It can't be decoded here.",
                "توقف الفيديو. لا يمكن فك ترميزه هنا.",
            ),
            Rest::WithoutSound => self.say(
                "Playing without sound. It can't be decoded here.",
                "التشغيل من دون صوت. لا يمكن فك ترميزه هنا.",
            ),
        }
    }
    fn position(&mut self) {
        if self.end == 0 {
            return;
        }
        let start = self.clip.play.start;
        self.view.time = format!(
            "{:.1} / {:.1} s",
            self.at as f64 / 1000.,
            self.end as f64 / 1000.
        )
        .into();
        self.view.progress = (self.at - start) as f32 / (self.end - start) as f32;
        self.view.caption = if self.subtitles && self.at < self.end {
            self.clip
                .captions
                .as_ref()
                .map(|c| c.at(self.at).into())
                .unwrap_or_default()
        } else {
            Default::default()
        };
    }
    fn tick(&mut self) -> Result<()> {
        let Some(stream) = &mut self.stream else {
            return Ok(());
        };
        let elapsed = self.since.elapsed().as_millis().min(u128::from(u32::MAX)) as u32;
        let old = self.at;
        self.at = self.offset.saturating_add(elapsed).min(self.end);
        if self.at >= self.end {
            if self.clip.play.looping {
                self.play()?;
            } else {
                self.pause();
                self.view.frame = Image::default();
                self.say("Finished", "انتهى التشغيل");
            }
        } else {
            let (frame, lost) = (stream.next(elapsed), stream.lost(elapsed));
            if let Some(frame) = frame
                && self.remaining == self.clip.play.slides
            {
                self.view.frame = frame;
            }
            if let Some((_, name)) = self
                .clip
                .play
                .bookmarks
                .iter()
                .find(|(ms, _)| *ms > old && *ms <= self.at)
            {
                self.view.status = name.as_str().into();
            }
            if lost != decoder::Missing::default() {
                self.stopped(lost);
            }
        }
        self.position();
        Ok(())
    }
    fn action(&mut self, key: &str, value: f32) -> Result<()> {
        match key {
            "v" if self.view.playing => {
                self.pause();
                self.say("Paused", "إيقاف مؤقت");
            }
            "v" => self.play()?,
            "m" | "volume" | "[" | "]" => {
                if key == "m" {
                    self.view.muted = !self.view.muted;
                } else {
                    self.view.volume = match key {
                        "[" => self.view.volume - 10.,
                        "]" => self.view.volume + 10.,
                        _ => value,
                    }
                    .clamp(0., 100.);
                    self.view.muted = false;
                }
                if self.view.playing {
                    self.play()?;
                }
                if self.view.muted {
                    self.say("Muted", "الصوت مكتوم");
                } else {
                    self.view.status = format!(
                        "{} {:.0}%",
                        if self.view.rtl {
                            "الصوت"
                        } else {
                            "Volume"
                        },
                        self.view.volume
                    )
                    .into();
                }
            }
            "seek" | "j" | "u" | "f" => {
                self.prepare()?;
                let p = &self.clip.play;
                self.at = match key {
                    "j" => self.at.saturating_sub(5000),
                    "u" => self.at.saturating_add(5000),
                    "f" => p
                        .bookmarks
                        .iter()
                        .map(|b| b.0)
                        .filter(|ms| *ms > self.at && *ms < self.end)
                        .min()
                        .unwrap_or(p.start),
                    _ => p.start + ((self.end - p.start) as f32 * value.clamp(0., 1.)) as u32,
                }
                .clamp(p.start, self.end - 1);
                if self.view.playing {
                    self.play()?;
                } else if !self.clip.audio()
                    && let Some(source) = &self.source
                    // Without a decoder the poster on the slide stays.
                    && let Ok(poster) = source.still(&self.clip, self.at)
                {
                    let frame = poster.format.decode(&poster.bytes)?.into_rgba8();
                    self.view.frame =
                        Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
                            frame.as_raw(),
                            frame.width(),
                            frame.height(),
                        ));
                }
                self.view.status = format!(
                    "{} {:.1} s",
                    if self.view.rtl {
                        "الموضع"
                    } else {
                        "Position"
                    },
                    self.at as f64 / 1000.
                )
                .into();
            }
            "c" => {
                self.subtitles = !self.subtitles;
                if self.subtitles {
                    self.say("Captions on", "الترجمة مفعّلة");
                } else {
                    self.say("Captions off", "الترجمة متوقفة");
                }
            }
            _ => {}
        }
        self.position();
        Ok(())
    }

    fn failed(&mut self) {
        self.pause();
        self.say(
            "Cannot play. Check the clip and local FFmpeg tools.",
            "تعذّر التشغيل. تحقّق من المقطع وأدوات FFmpeg المحلية.",
        );
    }
}

type Active = Rc<RefCell<Option<Player>>>;

fn publish(ui: &EditorWindow, win: &Audience, active: &Option<Player>) {
    let view = active.as_ref().map(|p| p.view.clone()).unwrap_or_default();
    win.set_clip_view(if active.as_ref().is_some_and(|p| p.show) {
        view.clone()
    } else {
        Default::default()
    });
    ui.set_clip_view(view);
}

/// The show itself plays a slide's narration in the background.
fn started(el: &SlideElement) -> bool {
    el.clip().is_some_and(|c| !c.play.narrates())
}

fn select(s: &State, show: bool, key: &str, x: f32, y: f32) -> Option<u64> {
    let elements = &s.deck.slide(s.index)?.elements;
    let mut clips = elements.iter().filter(|e| started(e));
    if !show {
        return s
            .element()
            .ok()
            .filter(|e| e.clip().is_some())
            .map(|e| e.id);
    }
    if key == "hit" {
        return clips
            .rev()
            .find(|el| {
                let b = el.bounds;
                (b.x..=b.x + b.w).contains(&(x * s.deck.width()))
                    && (b.y..=b.y + b.h).contains(&(y * s.deck.height()))
            })
            .map(|el| el.id);
    }
    if key == "page"
        && let Some(el) = clips
            .clone()
            .find(|el| el.clip().is_some_and(|c| c.play.automatic))
    {
        return Some(el.id);
    }
    clips.next().map(|el| el.id)
}

pub(super) fn install(ui: &EditorWindow, win: &Audience, state: SharedState) {
    form::install(ui, &state);
    let player: Active = Rc::default();
    let clock = Rc::new(slint::Timer::default());
    let host = ui.as_weak();
    win.on_media_event(move |key, x, y| {
        host.upgrade()
            .is_some_and(|ui| ui.invoke_media_event(key, x, y))
    });
    let host = ui.as_weak();
    let audience = win.as_weak();
    ui.on_media_event(move |key, x, y| {
        let (Some(ui), Some(win)) = (host.upgrade(), audience.upgrade()) else {
            return false;
        };
        let key = key.to_ascii_lowercase();
        let key = match key.as_str() {
            "t" | "ف" => "next",
            "ر" => "v",
            "ة" => "m",
            "ت" => "j",
            "ع" => "u",
            "ؤ" => "c",
            "ب" => "f",
            "ج" => "[",
            "د" => "]",
            other => other,
        };
        if !matches!(
            key,
            "stop"
                | "page"
                | "hit"
                | "v"
                | "m"
                | "volume"
                | "["
                | "]"
                | "j"
                | "u"
                | "seek"
                | "c"
                | "f"
                | "next"
        ) {
            return false;
        }
        let mut active = player.borrow_mut();
        if key == "stop" {
            clock.stop();
            *active = None;
            publish(&ui, &win, &active);
            return true;
        }
        let s = state.borrow();
        if s.reading() {
            return false;
        }
        let show = key == "page" || ui.get_presenting();
        if key == "page" {
            if let Some(p) = active
                .as_mut()
                .filter(|p| p.show && p.view.playing && p.remaining > 1)
            {
                p.remaining -= 1;
                p.view.frame = Image::default();
                publish(&ui, &win, &active);
                return true;
            }
            *active = None;
            clock.stop();
        }
        if active.is_none() || matches!(key, "hit" | "next") {
            let mut id = select(&s, show, key, x, y);
            if key == "next"
                && let Some(p) = active.as_ref()
            {
                id = s
                    .current()
                    .elements
                    .iter()
                    .skip_while(|e| e.id != p.id)
                    .skip(1)
                    .find(|e| started(e))
                    .map(|e| e.id)
                    .or(id);
            }
            let Some(id) = id else {
                if key == "page" {
                    publish(&ui, &win, &active);
                }
                return false;
            };
            if active
                .as_ref()
                .is_none_or(|p| p.id != id || p.slide != s.index)
            {
                *active = s
                    .current()
                    .element(id)
                    .and_then(|el| Player::new(&s, el, show, ui.get_ui_rtl()));
            }
        }
        drop(s);
        let Some(p) = active.as_mut() else {
            return false;
        };
        let action = match key {
            "page" if p.clip.play.automatic => "v",
            "hit" => "v",
            _ => key,
        };
        if p.action(action, x).is_err() {
            p.failed();
        }
        if p.view.playing && !clock.running() {
            let player = player.clone();
            let host = ui.as_weak();
            let audience = win.as_weak();
            let timer = Rc::downgrade(&clock);
            clock.start(
                slint::TimerMode::Repeated,
                Duration::from_millis(40),
                move || {
                    let (Some(ui), Some(win)) = (host.upgrade(), audience.upgrade()) else {
                        return;
                    };
                    let mut active = player.borrow_mut();
                    if let Some(p) = active.as_mut()
                        && p.tick().is_err()
                    {
                        p.failed();
                    }
                    if active.as_ref().is_none_or(|p| !p.view.playing)
                        && let Some(clock) = timer.upgrade()
                    {
                        clock.stop();
                    }
                    publish(&ui, &win, &active);
                },
            );
        } else if !p.view.playing {
            clock.stop();
        }
        publish(&ui, &win, &active);
        true
    });
}
