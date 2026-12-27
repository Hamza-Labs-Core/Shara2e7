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
use shara2e7_core::{Deck, Slide, edit::Motion};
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
                let done = snapshot.and_then(|deck| save(&deck, &path, gif));
                let _ = host.upgrade_in_event_loop(move |ui| result(&ui, done));
            });
        }) {
            result(&ui, Err(anyhow::anyhow!("save dialog busy")));
        }
    });
}

fn save(deck: &Deck, path: &Path, gif: bool) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("missing folder")?)?;
    encode(deck, temp.as_file_mut(), gif, if gif { 720 } else { 1280 })?;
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

/// When one effect runs. Its whole click group becomes active at `group`.
struct Cue {
    effect: usize,
    group: u32,
    start: u32,
    end: u32,
}
struct Sequence {
    /// The slide transition ends here.
    entered: u32,
    cues: Vec<Cue>,
}
/// Time the groups as the presenter does. Without a presenter, distribute the
/// clicks over the slide. Triggered groups follow the main sequence, so what
/// they reveal is not missing from the movie.
fn sequence(m: &Motion, ms: u32) -> Sequence {
    let mut entered = match m.transition.kind {
        0 | 5 => 0,
        _ => m.transition.ms.min(ms),
    };
    let mut triggers = vec![None];
    for e in &m.effects {
        if !triggers.contains(&e.trigger) {
            triggers.push(e.trigger);
        }
    }
    let mut cues: Vec<Cue> = Vec::new();
    // The number of clicks before each cue.
    let mut clicks = Vec::new();
    let mut count = 0;
    let mut at = entered;
    for trigger in triggers {
        let (mut group, mut began, mut end) = (at, at, at);
        let mut first = true;
        for (effect, e) in m.effects.iter().enumerate() {
            if e.trigger != trigger {
                continue;
            }
            if e.start == 0 || (first && trigger.is_some()) {
                count += 1;
                (group, began, end) = (at, at, at);
            }
            first = false;
            began = if e.start == 2 { end } else { began } + e.delay;
            end = began + e.ms;
            at = at.max(end);
            cues.push(Cue {
                effect,
                group,
                start: began,
                end,
            });
            clicks.push(count);
        }
    }
    let wait = ms.saturating_sub(at) / (count + 1);
    let fit = |v: u32, clicks: u32| {
        if at >= ms {
            (u64::from(v) * u64::from(ms.saturating_sub(1)) / u64::from(at.max(1))) as u32
        } else {
            v + wait * clicks
        }
    };
    entered = fit(entered, 0);
    for (cue, clicks) in cues.iter_mut().zip(clicks) {
        cue.group = fit(cue.group, clicks);
        cue.start = fit(cue.start, clicks);
        cue.end = fit(cue.end, clicks);
    }
    Sequence { entered, cues }
}
impl Sequence {
    fn progress(&self, ms: u32) -> Vec<Option<f32>> {
        let mut progress = vec![None; self.cues.len()];
        for cue in self.cues.iter().filter(|c| c.group <= ms) {
            progress[cue.effect] = Some(if ms >= cue.end {
                1.
            } else {
                ms.saturating_sub(cue.start) as f32 / (cue.end - cue.start) as f32
            });
        }
        progress
    }
    /// How long a frame drawn at `ms` stays right.
    fn until(&self, ms: u32) -> u32 {
        let running = |start: u32, end: u32| (start..end).contains(&ms);
        let next = self
            .cues
            .iter()
            .flat_map(|c| [c.group, c.start, c.end])
            .chain([self.entered])
            .filter(|t| *t > ms)
            .min()
            .unwrap_or(u32::MAX);
        if running(0, self.entered) || self.cues.iter().any(|c| running(c.start, c.end)) {
            next.min(ms + 80)
        } else {
            next
        }
    }
}

struct Scene<'a> {
    page: &'a Slide,
    timeline: Motion,
    sequence: Sequence,
    edge: u32,
    previous: Buffer,
    /// The slide before, as it was last drawn, for Morph.
    before: Option<Slide>,
    drawn: Option<Slide>,
    moving: Moving,
}
impl Scene<'_> {
    fn at(&mut self, ms: u32, end: u32) -> Result<(Buffer, u32)> {
        self.moving.advance(ms);
        let mut until = end.min(self.moving.next()).min(ms + 600_000);
        let (w, h) = (self.previous.width(), self.previous.height());
        if let Some(frame) = self.moving.screen(w, h) {
            self.drawn = None;
            return Ok((frame, until));
        }
        until = until.min(self.sequence.until(ms));
        let mut slide = self.page.clone();
        self.moving.apply(&mut slide);
        slide.draw_subtitle()?;
        let scene = self.timeline.sample(&slide, &self.sequence.progress(ms));
        let next = crate::buffer(&scene, self.edge)?;
        let frame = if ms < self.sequence.entered {
            let p = ms as f32 / self.sequence.entered as f32;
            let p = p * p * (3. - 2. * p);
            let t = self.timeline.transition;
            if t.kind == 6
                && let Some(before) = &self.before
            {
                let pix = shara2e7_render::morph(before, &scene, p, self.edge)?;
                Buffer::clone_from_slice(pix.data(), pix.width(), pix.height())
            } else {
                motion::blend(&self.previous, &next, t, p)
            }
        } else {
            next
        };
        self.drawn = Some(scene);
        Ok((frame, until))
    }
}

fn encode<W: Write + Seek>(deck: &Deck, writer: &mut W, gif: bool, edge: u32) -> Result<()> {
    let order = deck.show_order();
    let first = deck
        .slide(*order.first().context("no visible slides")?)
        .context("missing slide")?;
    let initial = crate::buffer(&first, edge)?;
    let size = (initial.width(), initial.height());
    let mut previous = Buffer::new(size.0, size.1);
    let mut before = None;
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
            let sequence = sequence(&timeline, ms);
            let moving = Moving::new(&media, !options.no_narration);
            let mut scene = Scene {
                page: &page,
                timeline,
                sequence,
                edge,
                previous,
                before,
                drawn: None,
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
            before = scene.drawn;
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
    use shara2e7_core::edit::{DeckSession, Recording, SlideAspect, Transition};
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
    encode(&deck, &mut file, true, 160)?;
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
    encode(&deck, &mut movie, false, 160)?;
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
            ..Default::default()
        });
    }
    let steps = sequence(&m, 3000);
    let c = &steps.cues;
    assert_eq!(c.len(), 4);
    assert_eq!((c[0].start, c[0].end), (c[1].start, c[1].end));
    assert_eq!(c[1].end, c[2].start);
    assert!(c[2].end < c[3].start);
    assert_eq!(
        steps.progress(c[0].start),
        [Some(0.), Some(0.), Some(0.), None]
    );
    assert_eq!(steps.progress(3000), [Some(1.); 4]);
    assert!(sequence(&m, 300).cues.iter().all(|c| c.end <= 300));

    // A delay holds its own effect back, and a triggered one comes last.
    m.effects[1].delay = 200;
    m.effects[0].trigger = Some(7);
    let c = sequence(&m, 10_000).cues;
    let order: Vec<_> = c.iter().map(|c| c.effect).collect();
    assert_eq!(order, [1, 2, 3, 0]);
    assert_eq!((c[0].group, c[0].start), (0, 200));
    assert_eq!(c[1].start, c[0].end);
    assert!(c[2].end < c[3].start && c[3].end <= 10_000);
}

#[test]
fn a_movie_morphs_from_the_slide_before() -> Result<()> {
    use image::AnimationDecoder;
    use shara2e7_core::{
        Box2,
        edit::{DeckSession, ElementKind, ShapeKind, SlideAspect, Transition},
    };
    let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
    let (w, h) = (session.width(), session.height());
    let id = session.add_element(
        0,
        Box2::new(0., 0., w / 4., h),
        ElementKind::Shape {
            shape: ShapeKind::Rect,
            fill: Some([255, 0, 0, 255]),
            stroke: None,
            paragraphs: vec![],
        },
    )?;
    // A name that starts with !! pairs the two bars.
    let mut info = session.slides()[0].object_info(&[id]).unwrap();
    info.name = Some("!!bar".into());
    session.set_object_info(0, &[id], info)?;
    session.duplicate_slide(0)?;
    let id = session.slides()[1].elements[0].id;
    session.move_elements(1, &[id], w * 0.75, 0.)?;
    let morph = Transition {
        kind: 6,
        direction: 0,
        ms: 400,
    };
    session.set_transition(1, morph, false)?;
    let mut settings = session.show_settings().clone();
    settings.manual = false;
    session.set_show(settings, &[(0, Some(100)), (1, Some(500))])?;
    let mut file = std::io::Cursor::new(Vec::new());
    encode(&session.to_deck()?, &mut file, true, 160)?;
    let decoder = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(file.get_ref()))?;
    // The bar passes the middle, where neither slide has it.
    let mut passed = false;
    for frame in decoder.into_frames() {
        let p = frame?.into_buffer().get_pixel(80, 45).0;
        passed |= p[0] > 200 && p[1] < 60;
    }
    assert!(passed);
    Ok(())
}
