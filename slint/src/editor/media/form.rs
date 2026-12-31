// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::picker::{self, Choice, Owner};
use shara2e7_core::edit::MAX_PICTURE_FILE_BYTES;
use std::io::Read;

fn digits(text: &str) -> String {
    text.trim()
        .chars()
        .map(|c| match c {
            '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
            '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
            '٫' => '.',
            _ => c,
        })
        .collect()
}

fn value(text: &str) -> Result<u32> {
    Ok(digits(text).parse()?)
}

fn local(text: &str, limit: usize) -> Result<Vec<u8>> {
    let name = text.trim().trim_matches('"');
    ensure!(
        !name.contains("://") && !name.starts_with("//") && !name.starts_with(r"\\"),
        "local files only"
    );
    let file = std::fs::File::open(name)?;
    ensure!(file.metadata()?.is_file(), "local files only");
    let mut bytes = vec![];
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "file too large");
    Ok(bytes)
}

fn form(p: &Play, duration: u32) -> MediaForm {
    MediaForm {
        start: p.start.to_string().into(),
        end: if duration > 0 {
            duration.saturating_sub(p.tail).to_string().into()
        } else {
            Default::default()
        },
        fade_in: p.fade_in.to_string().into(),
        fade_out: p.fade_out.to_string().into(),
        volume: (p.volume as f64 / 1000.).to_string().into(),
        automatic: p.automatic,
        looping: p.looping,
        across: p.slides > 1,
        muted: p.muted,
        hide: p.hide,
        bookmarks: p
            .bookmarks
            .iter()
            .map(|(at, name)| format!("{at}={name}"))
            .collect::<Vec<_>>()
            .join(" | ")
            .into(),
        ..Default::default()
    }
}

fn settings(f: &MediaForm, duration: u32, old: &Play) -> Result<Play> {
    let volume = digits(&f.volume).parse::<f64>()?;
    ensure!((0.0..=100.).contains(&volume), "volume");
    let end = if f.end.trim().is_empty() {
        duration
    } else {
        value(&f.end)?
    };
    let mut bookmarks = f
        .bookmarks
        .split('|')
        .filter(|v| !v.trim().is_empty())
        .map(|item| {
            let (time, name) = item.split_once('=').context("bookmark name")?;
            Ok((value(time)?, name.trim().to_owned()))
        })
        .collect::<Result<Vec<_>>>()?;
    bookmarks.sort_by_key(|b| b.0);
    let p = Play {
        start: value(&f.start)?,
        tail: duration.checked_sub(end).context("end after clip")?,
        fade_in: value(&f.fade_in)?,
        fade_out: value(&f.fade_out)?,
        volume: (volume * 1000.).round() as u32,
        muted: f.muted,
        automatic: f.automatic,
        looping: f.looping,
        slides: if !f.across {
            1
        } else if old.slides > 1 {
            old.slides
        } else {
            999
        },
        hide: f.hide,
        narration: old.narration,
        bookmarks,
    };
    p.range(duration)?;
    Ok(p)
}

fn apply(ui: &EditorWindow, s: &mut State, f: MediaForm) -> Result<()> {
    ensure!(
        !ui.get_read_only() && !ui.get_presenting() && !ui.get_update_installing(),
        "read only"
    );
    let inserting = ui.get_new_media();
    let path = ui.get_media_path();
    let file = Path::new(path.trim().trim_matches('"'));
    let mut clip = if inserting {
        let ext = file
            .extension()
            .and_then(|v| v.to_str())
            .context("file extension")?;
        Clip::new(ext, local(&path, MAX_CLIP_BYTES)?.into())?
    } else {
        s.element()?
            .clip()
            .context("select media")?
            .as_ref()
            .clone()
    };
    let source = decoder::Source::open(&clip)?;
    clip.play = settings(&f, source.duration, &clip.play)?;
    let track = ui.get_track_path();
    if !track.trim().is_empty() {
        clip.captions = Some(Captions::parse(&local(&track, MAX_CAPTION_BYTES)?)?);
    } else if f.remove_captions {
        clip.captions = None;
    }
    let poster = ui.get_poster_path();
    let picture = if !poster.trim().is_empty() {
        Some(Picture::read(&local(&poster, MAX_PICTURE_FILE_BYTES)?)?)
    } else if inserting || f.first_frame {
        Some(source.poster(&clip, clip.play.start)?)
    } else {
        None
    };
    let index = s.index;
    if inserting {
        let name = file
            .file_name()
            .context("file name")?
            .to_string_lossy()
            .into_owned();
        let id = s
            .deck
            .insert_clip(index, clip, picture.context("poster")?, name)?;
        s.choose(vec![id]);
    } else {
        let id = s.element()?.id;
        let alt = if let ElementKind::Image { alt, .. } = &s.element()?.kind {
            alt.clone()
        } else {
            String::new()
        };
        s.deck.together(|deck| {
            deck.set_playback(index, id, clip.play, clip.captions)?;
            if let Some(picture) = picture {
                deck.replace_picture(index, id, picture)?;
                deck.set_picture_alt(index, id, alt)?;
            }
            Ok(())
        })?;
    }
    Ok(())
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let weak = ui.as_weak();
    ui.on_browse_media(move |target| {
        let Some(ui) = weak.upgrade() else { return };
        let (owner, rtl, host) = (Owner::current(), ui.get_ui_rtl(), ui.as_weak());
        std::thread::spawn(move || {
            let Choice::File(path) = picker::pick_media(owner, rtl) else {
                return;
            };
            let _ = host.upgrade_in_event_loop(move |ui| {
                if !ui.get_media_open() {
                    return;
                }
                let path = path.to_string_lossy().as_ref().into();
                match target {
                    0 => ui.set_media_path(path),
                    1 => ui.set_track_path(path),
                    _ => ui.set_poster_path(path),
                }
            });
        });
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_load_media(move |new| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        ui.set_media_path(Default::default());
        ui.set_track_path(Default::default());
        ui.set_poster_path(Default::default());
        ui.set_media_message(Default::default());
        ui.set_new_media(new);
        if new {
            ui.set_media_form(form(&Play::default(), 0));
        } else {
            let s = shared.borrow();
            let Some(clip) = s.element().ok().and_then(SlideElement::clip) else {
                ui.set_error(
                    if ui.get_ui_rtl() {
                        "حدّد مقطع فيديو أو صوت."
                    } else {
                        "Select a video or sound first."
                    }
                    .into(),
                );
                return false;
            };
            let Ok(source) = decoder::Source::open(clip) else {
                ui.set_error(
                    if ui.get_ui_rtl() {
                        "تعذّرت قراءة مدة المقطع. تحقّق من المقطع أو ثبّت FFmpeg لهذا النوع من الملفات."
                    } else {
                        "Cannot read the duration. Check the clip, or install FFmpeg for this kind of file."
                    }
                    .into(),
                );
                return false;
            };
            ui.set_media_form(form(&clip.play, source.duration));
            let label = if ui.get_ui_rtl() {
                "مدة المقطع"
            } else {
                "Duration"
            };
            ui.set_media_message(
                format!(
                    "{label} · {} ms{}{}",
                    source.duration,
                    if source.info.width > 0 {
                        format!(" · {}×{}", source.info.width, source.info.height)
                    } else {
                        String::new()
                    },
                    if clip.captions.is_some() {
                        " · CC"
                    } else {
                        ""
                    }
                )
                .into(),
            );
        }
        true
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_apply_media(move |f| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        let ok = update(&ui, &shared, true, |s| apply(&ui, s, f));
        if !ok {
            ui.set_media_message(
                if ui.get_ui_rtl() {
                    "تحقّق من الملفات والأوقات وحد الحجم (١٢٨ م.ب). تحتاج ملفات MP3 وOGG وFLAC إلى أدوات FFmpeg."
                } else {
                    "Check files, times and the 128 MiB limit. MP3, OGG and FLAC files need local FFmpeg tools."
                }
                .into(),
            );
        }
        ok
    });
}

#[test]
fn absolute_end_and_arabic_values_round_trip() -> Result<()> {
    let original = Play {
        start: 1200,
        tail: 900,
        fade_in: 200,
        fade_out: 400,
        volume: 65250,
        slides: 5,
        bookmarks: vec![(2000, "هنا".into())],
        ..Default::default()
    };
    let mut f = form(&original, 5000);
    assert_eq!(f.end, "4100");
    f.end = "٤١٠٠".into();
    assert_eq!(settings(&f, 5000, &original)?, original);
    f.end = "۱۰۰۰".into();
    assert!(settings(&f, 5000, &original).is_err());
    Ok(())
}
