// SPDX-License-Identifier: MPL-2.0
//! Resolve only embedded assets. A show never fetches a linked sound or picture.
use crate::{Deck, DeckSource, Element, edit::media::Play, keep, ppt::clips};
use std::{collections::HashMap, sync::Arc};

/// One embedded sound, with the trim and volume its author chose.
#[derive(Clone)]
pub struct Sound {
    pub bytes: Arc<[u8]>,
    pub play: Play,
}
impl From<Arc<[u8]>> for Sound {
    fn from(bytes: Arc<[u8]>) -> Self {
        let play = Play {
            volume: 100_000,
            ..Default::default()
        };
        Self { bytes, play }
    }
}

#[derive(Default)]
pub struct PlaybackMedia {
    pub audio: Vec<Sound>,
    pub screen: Option<Arc<[u8]>>,
    pub gifs: Vec<(u64, Arc<[u8]>)>,
}

impl Deck {
    pub fn playback_media(&self, index: usize) -> PlaybackMedia {
        self.slide_media(index).unwrap_or_default()
    }

    fn slide_media(&self, index: usize) -> Option<PlaybackMedia> {
        let DeckSource::Pptx(src) = &self.inner.source else {
            return None;
        };
        let path = src.slides.get(index)?.as_ref()?;
        let parts = src.parts();
        let doc = keep::parse(parts, path).ok()?;
        let rels: HashMap<_, _> = keep::relations(parts, path)
            .ok()?
            .into_iter()
            .filter_map(|r| Some((r.id, parts.get(&r.part?)?)))
            .collect();
        let mut out = PlaybackMedia::default();
        for pic in doc.descendants().filter(|n| n.tag() == "pic") {
            let name = pic.child("nvPicPr").child("cNvPr");
            let audio = pic.find("audioFile").a("link");
            let media = pic.find("media").a("embed");
            let wave = pic.find("wavAudioFile").a("embed");
            if let Some(data) = rels
                .get(audio)
                .or_else(|| rels.get(wave))
                .or_else(|| rels.get(media))
                && (!audio.is_empty() || !wave.is_empty() || data.starts_with(b"RIFF"))
                && out.audio.len() < 8
            {
                out.audio.push(Sound {
                    bytes: Arc::clone(data),
                    play: clips::play(pic),
                });
            }
            if let Some(data) = rels.get(pic.child("blipFill").child("blip").a("embed"))
                && data.starts_with(b"GIF")
            {
                if name.a("name") == "Shara2e7 audience" {
                    out.screen = Some(Arc::clone(data));
                } else if let Ok(id) = name.a("id").parse() {
                    out.gifs.push((id, Arc::clone(data)));
                }
            }
        }
        Some(out)
    }
}

#[test]
fn narration_is_a_timed_powerpoint_media_object() -> anyhow::Result<()> {
    use crate::edit::{DeckSession, Recording, SlideAspect};
    let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
    session.duplicate_slide(0)?;
    let wav: Arc<[u8]> = Arc::from(&b"RIFF\x26\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\x3e\0\0\0\x7d\0\0\x02\0\x10\0data\x02\0\0\0\0\0"[..]);
    let take = Recording {
        wav: wav.clone(),
        screen: None,
    };
    session.record_show(vec![(0, 1234, take.clone())])?;
    // The voice is no picture. The slide still takes one.
    let poster = crate::edit::media::Clip::new("wav", wav.clone())?.icon()?;
    session.without_history().insert_picture(0, poster)?;
    let bytes = crate::write::write_pptx_bytes(&session)?;
    if let Some(dir) = std::env::var_os("PPTX_OUT") {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(std::path::PathBuf::from(dir).join("narration.pptx"), &bytes)?;
    }
    let saved = crate::open(&bytes)?;
    let parts = saved.parts().unwrap();
    assert_eq!(parts["ppt/media/narration_slide1.wav"], wav);
    let slide = keep::parse(parts, "ppt/slides/slide1.xml")?;
    let root = slide.root_element();
    assert_eq!(root.child("transition").a("advTm"), "1234");
    let audio = root.find("audio");
    assert!(audio.yes("isNarration"));
    assert_eq!(audio.find("cond").a("delay"), "0");
    assert_eq!(
        audio.find("spTgt").a("spid"),
        root.find("pic").find("cNvPr").a("id")
    );
    assert!(root.find("audioFile").is_element());
    let embedded = root.find("media");
    assert_eq!(
        embedded.parent().unwrap().a("uri"),
        "{DAA4B4D4-6D71-4841-9C94-3DE7FCFB9230}"
    );
    let rels = keep::relations(parts, "ppt/slides/slide1.xml")?;
    for id in [embedded.a("embed"), root.find("audioFile").a("link")] {
        assert!(
            rels.iter()
                .any(|r| r.id == id && r.part.as_deref() == Some("ppt/media/narration_slide1.wav"))
        );
    }
    assert!(saved.motion(0).effects.is_empty());
    let sounds = |deck: &Deck| -> Vec<_> {
        let audio = deck.playback_media(0).audio;
        assert!(audio.iter().all(|s| s.play.narrates()));
        audio.into_iter().map(|s| s.bytes).collect()
    };
    assert_eq!(sounds(&saved), vec![wav.clone()]);
    assert!(saved.playback_media(1).audio.is_empty());
    assert!(session.undo());
    assert_eq!(session.slides()[0].advance_ms, None);
    assert!(session.slides()[0].recording.is_none());
    let (mut reopened, _) =
        DeckSession::import(&saved, |_| anyhow::bail!("unexpected flattening"))?;
    // Animating the slide keeps the voice playing by itself, once.
    let mut animated = reopened.without_history();
    let id = animated.add_element(
        0,
        crate::Box2::new(10., 10., 50., 50.),
        crate::edit::ElementKind::Shape {
            shape: crate::edit::ShapeKind::Rect,
            fill: Some([255, 0, 0, 255]),
            stroke: None,
            paragraphs: vec![],
        },
    )?;
    let effect = crate::edit::Effect {
        target: id,
        kind: 1,
        ms: 400,
        ..Default::default()
    };
    animated.set_effects(0, vec![effect])?;
    let animated = animated.to_deck()?;
    assert_eq!(animated.motion(0).effects.len(), 1);
    assert_eq!(sounds(&animated), vec![wav.clone()]);
    let slide = keep::parse(animated.parts().unwrap(), "ppt/slides/slide1.xml")?;
    let count = |tag: &str| slide.descendants().filter(|n| n.tag() == tag).count();
    assert_eq!((count("cMediaNode"), count("cmd")), (1, 0));
    reopened.record_show(vec![(0, 1500, take)])?;
    let saved = reopened.to_deck()?;
    assert_eq!(saved.advance_ms(0), Some(1500));
    assert_eq!(sounds(&saved), vec![wav]);
    Ok(())
}
