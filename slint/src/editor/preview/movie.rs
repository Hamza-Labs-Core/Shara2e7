// SPDX-License-Identifier: MPL-2.0
//! Offline export. Both containers consume the same variable-duration frames.
use super::{
    EditorWindow, SharedState, capture, motion,
    moving::Moving,
    mp4::{Movie, RATE},
};
use crate::Buffer;
use anyhow::{Context, Result, ensure};
use maktab_kit::files::{self, Answer, Save};
use shara2e7_core::{
    Deck, Slide,
    edit::{Motion, Transition},
};
use slint::{ComponentHandle, SharedString};
use std::{
    io::{Seek, Write},
    path::{Path, PathBuf},
};

fn label(ar: bool, gif: bool) -> &'static str {
    match (ar, gif) {
        (true, true) => "صورة GIF متحركة",
        (true, false) => "فيديو MP4",
        (false, true) => "Animated GIF",
        (false, false) => "MP4 video",
    }
}

fn result(ui: &EditorWindow, done: Result<()>) {
    let ar = ui.get_ui_rtl();
    if let Err(error) = done {
        tracing::warn!(%error,"movie export");
        let reason = if error.is::<capture::CompressedAudio>() {
            if ar {
                "تعذّرت قراءة الصوت المضغوط. تحقّق من تثبيت FFmpeg أو اختر العرض بدون سرد."
            } else {
                "Could not decode compressed audio. Check that FFmpeg is installed or choose Without narration."
            }
        } else if ar {
            "تعذّر التصدير. اختر اسمًا جديدًا وتحقّق من المساحة وحجم التسجيل."
        } else {
            "Export failed. Choose a new name and check the available space and recording length."
        };
        ui.set_error(reason.into());
    } else {
        ui.set_told(
            if ar {
                "تم تصدير العرض"
            } else {
                "Presentation exported"
            }
            .into(),
        );
    }
}

pub(super) fn install(ui: &EditorWindow, state: SharedState) {
    let weak = ui.as_weak();
    ui.on_export_movie(move |gif| {
        let Some(ui) = weak.upgrade() else { return };
        let ar = ui.get_ui_rtl();
        let source = PathBuf::from(ui.get_document_path().as_str());
        let ext = if gif { "gif" } else { "mp4" };
        let stem = source
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Presentation");
        let title = label(ar, gif);
        let ask = Save {
            title: title.into(),
            kinds: vec![(title.into(), vec![ext.into()])],
            folder: source
                .parent()
                .filter(|d| d.is_absolute())
                .map(Path::to_owned),
            name: format!("{stem}.{ext}"),
        };
        let host = ui.as_weak();
        let shared = state.clone();
        if !files::save(ui.window(), ask, move |answer| {
            let Some(ui) = host.upgrade() else { return };
            let mut path = match answer {
                Answer::Files(paths) => match paths.into_iter().next() {
                    Some(p) => p,
                    None => return,
                },
                Answer::Cancelled => return,
                Answer::Unavailable => {
                    return result(&ui, Err(anyhow::anyhow!("save dialog unavailable")));
                }
            };
            if !path
                .extension()
                .and_then(|v| v.to_str())
                .is_some_and(|v| v.eq_ignore_ascii_case(ext))
            {
                path.as_mut_os_string().push(format!(".{ext}"));
            }
            let state = shared.borrow();
            let snapshot = match &state.original {
                Some(original) if state.reading() => Ok(original.deck.clone()),
                _ => state.deck.to_deck(),
            };
            drop(state);
            let host = ui.as_weak();
            ui.set_error(SharedString::default());
            ui.set_told(
                if ar {
                    "جارٍ تصدير العرض…"
                } else {
                    "Exporting presentation…"
                }
                .into(),
            );
            std::thread::spawn(move || {
                let done = snapshot.and_then(|deck| save(&deck, &path, gif, ar));
                let _ = host.upgrade_in_event_loop(move |ui| result(&ui, done));
            });
        }) {
            result(&ui, Err(anyhow::anyhow!("save dialog busy")));
        }
    });
}

fn save(deck: &Deck, path: &Path, gif: bool, rtl: bool) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("missing folder")?)?;
    encode(
        deck,
        temp.as_file_mut(),
        gif,
        rtl,
        if gif { 720 } else { 1280 },
    )?;
    temp.persist_noclobber(path)?;
    Ok(())
}

enum Output<W: Write + Seek> {
    Movie(Movie<W>),
    Gif(image::codecs::gif::GifEncoder<W>),
}
impl<W: Write + Seek> Output<W> {
    fn frame(&mut self, pixels: &Buffer, ms: u32) -> Result<()> {
        match self {
            Self::Movie(movie) => movie.frame(pixels, ms)?,
            Self::Gif(encoder) => {
                let mut rgba = pixels.as_bytes().to_vec();
                for p in rgba.as_chunks_mut::<4>().0 {
                    let white = 255 - p[3];
                    for v in &mut p[..3] {
                        *v = v.saturating_add(white);
                    }
                    p[3] = 255;
                }
                let pixels = image::RgbaImage::from_raw(pixels.width(), pixels.height(), rgba)
                    .context("invalid frame size")?;
                let delay =
                    image::Delay::from_numer_denom_ms(((ms + 5) / 10).clamp(1, 65535) * 10, 1);
                encoder.encode_frame(image::Frame::from_parts(pixels, 0, 0, delay))?;
            }
        }
        Ok(())
    }
}

/// A click group starts together. In the absence of a presenter distribute
/// clicks over the slide, keeping after-previous effects in order.
struct Step {
    start: u32,
    end: u32,
    before: usize,
    after: usize,
    transition: Transition,
}
fn sequence(m: &Motion, ms: u32, rtl: bool) -> Vec<Step> {
    let mut steps = Vec::new();
    let mut at = 0;
    let t = m.transition;
    if (1..=4).contains(&t.kind) {
        at = t.ms.min(ms);
        steps.push(Step {
            start: 0,
            end: at,
            before: 0,
            after: 0,
            transition: t,
        });
    }
    let mut i = 0;
    while let Some(e) = m.effects.get(i) {
        let before = i;
        i += 1;
        let mut duration = e.ms;
        while let Some(next) = m.effects.get(i).filter(|e| e.start == 1) {
            duration = duration.max(next.ms);
            i += 1;
        }
        let kind = if e.phase == 1 {
            6
        } else {
            match e.kind {
                0 => 0,
                2 => 7,
                3 => 3,
                4 => 8,
                _ => 1,
            }
        };
        let transition = Transition {
            kind,
            direction: u8::from(rtl) + 2 * u8::from(e.phase == 2),
            ms: duration,
        };
        steps.push(Step {
            start: at,
            end: at + duration,
            before,
            after: i,
            transition,
        });
        at += duration;
    }
    let clicks = m.effects.iter().filter(|e| e.start == 0).count() as u32;
    let wait = ms.saturating_sub(at) / (clicks + 1);
    let mut pause = 0;
    for step in &mut steps {
        if step.after > 0 && m.effects[step.before].start == 0 {
            pause += wait
        }
        let fit = |v: u32| {
            if at >= ms {
                (u64::from(v) * u64::from(ms.saturating_sub(1)) / u64::from(at)) as u32
            } else {
                v + pause
            }
        };
        step.start = fit(step.start);
        step.end = fit(step.end);
    }
    steps
}

struct Scene<'a> {
    page: &'a Slide,
    timeline: Motion,
    steps: Vec<Step>,
    edge: u32,
    previous: Buffer,
    moving: Moving,
}
impl Scene<'_> {
    fn at(&mut self, ms: u32, end: u32) -> Result<(Buffer, u32)> {
        self.moving.advance(ms);
        let mut until = end.min(self.moving.next()).min(ms + 600_000);
        let (w, h) = (self.previous.width(), self.previous.height());
        if let Some(frame) = self.moving.screen(w, h) {
            return Ok((frame, until));
        }
        let mut slide = self.page.clone();
        self.moving.apply(&mut slide);
        slide.draw_subtitle()?;
        let step = self.steps.iter().find(|s| s.end > ms);
        let cursor = step.map_or(self.timeline.effects.len(), |s| {
            if ms < s.start { s.before } else { s.after }
        });
        let next = crate::buffer(&self.timeline.frame(&slide, cursor), self.edge)?;
        if let Some(s) = step {
            if ms < s.start {
                until = until.min(s.start);
            } else {
                until = until.min(s.end).min(ms + 80);
                if s.transition.kind != 0 {
                    let old = if s.after == 0 {
                        self.previous.clone()
                    } else if s.transition.kind == 6 {
                        let mut timeline = self.timeline.clone();
                        let mut hidden = timeline.effects[s.before];
                        hidden.phase = 2;
                        timeline.effects.insert(cursor, hidden);
                        crate::buffer(&timeline.frame(&slide, cursor + 1), self.edge)?
                    } else {
                        crate::buffer(&self.timeline.frame(&slide, s.before), self.edge)?
                    };
                    let p = (ms - s.start) as f32 / (s.end - s.start) as f32;
                    return Ok((motion::blend(&old, &next, s.transition, p), until));
                }
            }
        }
        Ok((next, until))
    }
}

fn encode<W: Write + Seek>(
    deck: &Deck,
    writer: &mut W,
    gif: bool,
    rtl: bool,
    edge: u32,
) -> Result<()> {
    let order = deck.show_order();
    let first = deck
        .slide(*order.first().context("no visible slides")?)
        .context("missing slide")?;
    let initial = crate::buffer(&first, edge)?;
    let size = (initial.width(), initial.height());
    let mut previous = Buffer::new(size.0, size.1);
    let options = deck.show_settings();
    let audio = !gif
        && !options.no_narration
        && order
            .iter()
            .any(|&i| !deck.playback_media(i).audio.is_empty());
    {
        let mut output = if gif {
            let mut encoder = image::codecs::gif::GifEncoder::new_with_speed(&mut *writer, 15);
            encoder.set_repeat(image::codecs::gif::Repeat::Infinite)?;
            Output::Gif(encoder)
        } else {
            Output::Movie(Movie::new(&mut *writer, size)?)
        };
        let mut total = 0u64;
        let mut frames = 0;
        for index in order {
            let page = deck.slide(index).context("missing slide")?;
            let media = deck.playback_media(index);
            let mut timeline = deck.motion(index);
            if options.no_animation {
                timeline.effects.clear();
            }
            let mut pcm = if audio {
                capture::mix(&media.audio)?
            } else {
                vec![]
            };
            let sound_ms = pcm.len().div_ceil((RATE / 1000) as usize) as u32;
            let ms = deck.advance_ms(index).unwrap_or(5000.max(sound_ms)).max(1);
            total += u64::from(ms);
            ensure!(total <= 10_800_000 && ms <= 1_800_000, "movie too long");
            let steps = sequence(&timeline, ms, rtl);
            let moving = Moving::new(&media, !options.no_narration);
            let mut scene = Scene {
                page: &page,
                timeline,
                steps,
                edge,
                previous,
                moving,
            };
            let mut at = 0;
            let mut last = None;
            while at < ms {
                frames += 1;
                ensure!(frames <= 150_000, "too many frames");
                let (frame, until) = scene.at(at, ms)?;
                let until = until.max(at + 1);
                output.frame(&frame, until - at)?;
                last = Some(frame);
                at = until;
            }
            previous = last.context("missing frame")?;
            if audio && let Output::Movie(movie) = &mut output {
                pcm.resize((ms * (RATE / 1000)) as usize, 0);
                movie.sound(&pcm, ms)?;
            }
        }
        match output {
            Output::Movie(movie) => movie.finish()?,
            Output::Gif(encoder) => drop(encoder),
        }
    }
    writer.flush()?;
    Ok(())
}

#[test]
fn offline_exports_have_timed_frames_and_synchronised_audio() -> Result<()> {
    use shara2e7_core::edit::{DeckSession, Recording, SlideAspect};
    use std::io::Cursor;
    crate::document_fonts()?;
    let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
    session.duplicate_slide(0)?;
    session.duplicate_slide(1)?;
    session.set_slide_hidden(1, true)?;
    session.set_slide_background(2, [0, 0, 255, 255])?;
    session.set_slide_notes(0, "ترجمة: مرحبا\nPrivate notes".into())?;
    session.set_transition(
        2,
        Transition {
            kind: 1,
            direction: 0,
            ms: 250,
        },
        false,
    )?;
    let take = Recording {
        wav: capture::wav(&[1234; 3200])?,
        screen: None,
    };
    session.record_show(vec![(0, 200, take)])?;
    let mut settings = session.show_settings().clone();
    settings.manual = false;
    session.set_show(settings, &[(2, Some(500))])?;
    let deck = session.to_deck()?;
    assert_eq!(deck.slide(0).unwrap().subtitle(), Some("مرحبا"));
    let mut file = Cursor::new(Vec::new());
    encode(&deck, &mut file, true, true, 160)?;
    use image::AnimationDecoder;
    assert_eq!(
        shara2e7_core::edit::GifInfo::read(file.get_ref())
            .unwrap()
            .repeat,
        Some(0)
    );
    let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(file.get_ref()))?;
    let mut delays = vec![];
    for frame in decoder.into_frames() {
        let (n, d) = frame?.delay().numer_denom_ms();
        delays.push((n / d / 10) as u16);
    }
    assert!(delays.len() > 3);
    assert_eq!(delays[0], 20);
    assert_eq!(delays.iter().sum::<u16>(), 70);
    let mut movie = Cursor::new(Vec::new());
    encode(&deck, &mut movie, false, true, 160)?;
    let bytes = movie.into_inner();
    assert_eq!(&bytes[4..8], b"ftyp");
    let offset = |kind: &[u8; 4]| bytes.windows(4).rposition(|v| v == kind).unwrap() + 4;
    let word = |at: usize| u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap());
    assert_eq!(word(offset(b"mvhd") + 16), 700);
    assert_eq!(word(offset(b"stsz") + 8), 11200);
    let audio = word(offset(b"stco") + 8) as usize;
    assert_eq!(&bytes[audio..audio + 2], &1234i16.to_le_bytes());
    let silence = word(offset(b"stco") + 12) as usize;
    assert!(bytes[silence..silence + 16000].iter().all(|v| *v == 0));
    if let Some(dir) = std::env::var_os("SHARA2E7_PRINT_OUT") {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(PathBuf::from(dir).join("show.mp4"), bytes)?;
    }
    Ok(())
}

#[test]
fn animation_groups_share_a_start_and_fit_the_slide() {
    use shara2e7_core::edit::Effect;
    let mut m = Motion::default();
    for start in [0, 1, 2, 0] {
        m.effects.push(Effect {
            target: 1,
            kind: 2,
            phase: 0,
            start,
            ms: 500,
        });
    }
    let steps = sequence(&m, 3000, true);
    assert_eq!(steps.len(), 3);
    assert_eq!(steps[0].after, 2);
    assert_eq!(steps[0].end, steps[1].start);
    assert!(steps[1].end < steps[2].start);
    assert_eq!(steps[0].transition.direction, 1);
    assert!(sequence(&m, 300, false).last().unwrap().end <= 300);
}
