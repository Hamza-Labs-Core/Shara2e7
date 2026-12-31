// SPDX-License-Identifier: MPL-2.0
//! The picture is the poster. Its sound or movie shares the same lifetime,
//! transform, clipboard and undo history. No path, URL or decoder in the deck.
use super::*;

mod inspect;
pub use inspect::ClipInfo;

/// One sound or video. The deck has [a limit](MAX_DECK_MEDIA_BYTES) for all.
pub const MAX_CLIP_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_CAPTION_BYTES: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Clip {
    pub bytes: Arc<[u8]>,
    pub extension: &'static str,
    pub mime: &'static str,
    pub play: Play,
    pub captions: Option<Arc<Captions>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Play {
    /// As in PowerPoint both are amounts removed, in milliseconds.
    pub start: u32,
    pub tail: u32,
    pub fade_in: u32,
    pub fade_out: u32,
    /// Thousandths of one percent, like cMediaNode.
    pub volume: u32,
    pub muted: bool,
    pub automatic: bool,
    pub looping: bool,
    pub slides: u32,
    pub hide: bool,
    /// The recorded voice of the slide, not a clip the presenter starts.
    pub narration: bool,
    pub bookmarks: Vec<(u32, String)>,
}

impl Default for Play {
    fn default() -> Self {
        Self {
            start: 0,
            tail: 0,
            fade_in: 0,
            fade_out: 0,
            volume: 80000,
            muted: false,
            automatic: false,
            looping: false,
            slides: 1,
            hide: false,
            narration: false,
            bookmarks: vec![],
        }
    }
}

impl Play {
    /// Speaks by itself for as long as its slide shows, without a transport.
    pub fn narrates(&self) -> bool {
        self.narration && self.automatic
    }

    pub fn range(&self, duration: u32) -> Result<std::ops::Range<u32>> {
        let end = duration.saturating_sub(self.tail);
        ensure!(
            self.start < end && self.fade_in.max(self.fade_out) <= end - self.start,
            "invalid trim or fade"
        );
        ensure!(
            self.bookmarks.iter().all(|(at, _)| *at <= duration),
            "bookmark outside clip"
        );
        Ok(self.start..end)
    }
}

impl Clip {
    pub fn new(extension: &str, bytes: Arc<[u8]>) -> Result<Self> {
        ensure!(
            !bytes.is_empty() && bytes.len() <= MAX_CLIP_BYTES,
            "clip size"
        );
        let (extension, mime) = match extension.to_ascii_lowercase().as_str() {
            "mp4" => ("mp4", "video/mp4"),
            "webm" => ("webm", "video/webm"),
            "gif" => ("gif", "image/gif"),
            "wav" => ("wav", "audio/wav"),
            "mp3" => ("mp3", "audio/mpeg"),
            "ogg" => ("ogg", "audio/ogg"),
            "flac" => ("flac", "audio/flac"),
            "m4a" => ("m4a", "audio/mp4"),
            _ => bail!("unsupported media"),
        };
        Ok(Self {
            bytes,
            extension,
            mime,
            play: Play::default(),
            captions: None,
        })
    }
    pub fn audio(&self) -> bool {
        self.mime.starts_with("audio/")
    }
    pub(crate) fn payloads(&self) -> impl Iterator<Item = &Arc<[u8]>> {
        std::iter::once(&self.bytes).chain(self.captions.iter().map(|c| &c.vtt))
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            Self::new(self.extension, self.bytes.clone())?.mime == self.mime,
            "clip type"
        );
        let p = &self.play;
        ensure!(
            p.volume <= 100000
                && p.slides > 0
                && p.bookmarks.len() <= 256
                && p.bookmarks.iter().all(|(_, name)| !name.trim().is_empty()
                    && name.len() <= 256
                    && !name.contains(char::is_control)),
            "invalid playback settings"
        );
        Ok(())
    }

    /// A poster for sound and for movies without a preview in the package.
    pub fn icon(&self) -> Result<Picture> {
        let mut rgba = vec![0u8; 96 * 96 * 4];
        for (i, pixel) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let x = (i % 96) as i32 - 48;
            let y = (i / 96) as i32 - 48;
            let r = x * x + y * y;
            if r > 46 * 46 {
                continue;
            }
            let mark = if self.audio() {
                ((-26..=-15).contains(&x) && y.abs() < 10)
                    || ((-16..=0).contains(&x) && y.abs() < 25 + x)
                    || (x > 6
                        && x > y.abs()
                        && ((200..340).contains(&r) || (620..840).contains(&r)))
            } else {
                x >= -12 && x + 2 * y.abs() <= 25
            };
            pixel.copy_from_slice(if mark { &[255; 4] } else { &[25, 60, 105, 255] });
        }
        Ok(Picture::from_rgba(96, 96, rgba)?)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Cue {
    start: u32,
    end: u32,
    text: String,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Captions {
    /// SRT is normalized to WebVTT so the package has a single, portable track.
    pub(crate) vtt: Arc<[u8]>,
    cues: Vec<Cue>,
}

fn timestamp(s: &str) -> Option<u32> {
    let (time, ms) = s.split_once(['.', ','])?;
    let mut parts = time.rsplit(':');
    let sec = parts.next()?.parse::<u32>().ok()?;
    let min = parts.next()?.parse::<u32>().ok()?;
    let h = parts.next().unwrap_or("0").parse::<u32>().ok()?;
    if parts.next().is_some() || ms.len() != 3 || sec >= 60 || min >= 60 {
        return None;
    }
    h.checked_mul(3600000)?
        .checked_add(min * 60000 + sec * 1000 + ms.parse::<u32>().ok()?)
}

fn clock(ms: u32) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        ms / 3600000,
        ms / 60000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

impl Captions {
    pub fn parse(bytes: &[u8]) -> Result<Arc<Self>> {
        ensure!(bytes.len() <= MAX_CAPTION_BYTES, "caption size");
        let text = std::str::from_utf8(bytes)?
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        let mut cues = vec![];
        let mut vtt = String::from("WEBVTT\n\n");
        for block in text.split("\n\n") {
            let mut lines = block.trim().lines();
            let Some(first) = lines.next() else { continue };
            if matches!(
                first.split_whitespace().next(),
                Some("WEBVTT" | "NOTE" | "STYLE" | "REGION")
            ) {
                continue;
            }
            let timing = if first.contains("-->") {
                first
            } else {
                lines.next().context("missing timing")?
            };
            let (a, b) = timing.split_once("-->").context("missing cue")?;
            let start = timestamp(a.trim()).context("cue start")?;
            let end = timestamp(b.split_whitespace().next().unwrap_or("")).context("cue end")?;
            let raw = lines.collect::<Vec<_>>().join("\n");
            ensure!(
                start < end && !raw.is_empty() && raw.len() <= 4096 && cues.len() < 4096,
                "invalid cue"
            );
            vtt.push_str(&format!("{} --> {}\n{raw}\n\n", clock(start), clock(end)));
            let mut tag = false;
            let plain = raw
                .chars()
                .filter(|c| match c {
                    '<' => {
                        tag = true;
                        false
                    }
                    '>' => {
                        tag = false;
                        false
                    }
                    _ => !tag,
                })
                .collect::<String>()
                .replace("&lt;", "<")
                .replace("&gt;", ">")
                .replace("&amp;", "&");
            cues.push(Cue {
                start,
                end,
                text: plain,
            });
        }
        ensure!(
            !cues.is_empty() && vtt.len() <= MAX_CAPTION_BYTES,
            "empty or oversized track"
        );
        cues.sort_by_key(|c| c.start);
        Ok(Arc::new(Self {
            vtt: vtt.into_bytes().into(),
            cues,
        }))
    }

    pub fn at(&self, ms: u32) -> String {
        fn directed(line: &str) -> String {
            let first = line.chars().find(|c| c.is_alphabetic());
            let rtl = first.is_some_and(|c| {
                matches!(c,
                    '\u{0590}'..='\u{08ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'
                )
            });
            if rtl {
                format!("\u{200f}{line}")
            } else {
                line.to_owned()
            }
        }
        self.cues
            .iter()
            .take_while(|c| c.start <= ms)
            .filter(|c| ms < c.end)
            .take(8)
            .flat_map(|c| c.text.lines())
            .map(directed)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl DeckSession {
    pub fn insert_clip(
        &mut self,
        index: usize,
        mut clip: Clip,
        poster: Picture,
        alt: String,
    ) -> Result<u64> {
        clip.validate()?;
        clip.bytes = self.shared(clip.bytes);
        clip.captions = clip.captions.map(|track| self.shared_track(track));
        ensure!(alt.len() <= MAX_ALT_TEXT_BYTES, "clip name");
        ensure!(
            unique_media_bytes(
                self.slides
                    .iter()
                    .flat_map(slide_media)
                    .chain(clip.payloads())
                    .chain([&poster.bytes])
            ) <= MAX_DECK_MEDIA_BYTES
                && self.picture_fits(&poster.bytes),
            "media limit"
        );
        self.together(|deck| {
            let id = deck.insert_picture(index, poster)?;
            deck.set_picture_alt(index, id, alt)?;
            deck.slides[index].element_mut(id)?.clip = Some(Arc::new(clip));
            Ok(id)
        })
    }

    /// The track with the bytes that the deck has already, if they are the same.
    fn shared_track(&self, mut track: Arc<Captions>) -> Arc<Captions> {
        let vtt = self.shared(track.vtt.clone());
        if !Arc::ptr_eq(&vtt, &track.vtt) {
            Arc::make_mut(&mut track).vtt = vtt;
        }
        track
    }

    pub fn set_playback(
        &mut self,
        index: usize,
        id: u64,
        play: Play,
        captions: Option<Arc<Captions>>,
    ) -> Result<()> {
        let old = self
            .slide(index)
            .and_then(|s| s.element(id))
            .and_then(|el| el.clip.as_ref())
            .context("select media")?;
        let mut next = Clip {
            play,
            captions,
            ..(**old).clone()
        };
        next.validate()?;
        if old.as_ref() == &next {
            return Ok(());
        }
        if let Some(track) = next.captions.take() {
            let track = self.shared_track(track);
            // The old track makes room for this one.
            let gone = |i: usize| (i == index).then_some(Gone::Captions(id));
            let (_, media) = self.bytes_after(gone, &track.vtt);
            ensure!(media <= MAX_DECK_MEDIA_BYTES, "caption limit");
            next.captions = Some(track);
        }
        self.push_undo();
        self.slides[index].element_mut(id)?.clip = Some(Arc::new(next));
        self.trim_history();
        Ok(())
    }
}

impl SlideElement {
    pub fn clip(&self) -> Option<&Arc<Clip>> {
        self.clip.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::write::{write_odp_bytes, write_pptx_bytes};

    fn sample(ext: &str) -> Result<Clip> {
        let mut clip = Clip::new(ext, format!("embedded-{ext}").into_bytes().into())?;
        clip.play = Play {
            start: 1200,
            tail: 900,
            fade_in: 200,
            fade_out: 400,
            volume: 25000,
            muted: false,
            automatic: true,
            looping: true,
            slides: 5,
            hide: true,
            narration: false,
            bookmarks: vec![(2000, "هنا & now".into())],
        };
        clip.captions = Some(Captions::parse(
            "1\r\n00:00:01,200 --> 00:00:02,800\r\nمرحبًا\r\n".as_bytes(),
        )?);
        Ok(clip)
    }

    fn reopen(bytes: &[u8]) -> Result<DeckSession> {
        let deck = crate::open(bytes)?;
        let (s, flat) = DeckSession::import(&deck, |_| bail!("poster was flattened"))?;
        assert!(!flat);
        Ok(s)
    }
    fn part<'a>(deck: &'a crate::Deck, key: &str) -> &'a str {
        let parts = match &deck.inner.source {
            crate::DeckSource::Odp(od) => &od.parts,
            _ => deck.parts().unwrap(),
        };
        std::str::from_utf8(&parts[key]).unwrap()
    }

    #[test]
    fn srt_and_webvtt_use_absolute_clip_time() -> Result<()> {
        let clip = sample("mp4")?;
        assert_eq!(clip.play.range(5000)?, 1200..4100);
        assert!(clip.play.range(2100).is_err());
        let track = clip.captions.unwrap();
        assert_eq!(track.at(1199), "");
        assert_eq!(track.at(1200), "\u{200f}مرحبًا");
        assert_eq!(track.at(2800), "");
        assert_eq!(Captions::parse(&track.vtt)?, track);
        let vtt=Captions::parse(b"\xef\xbb\xbfWEBVTT\n\ncue\n00:01.000 --> 00:03.000 align:start\n<i>A</i>\nB\n\n00:02.000 --> 00:04.000\nC")?;
        assert_eq!(vtt.at(2000), "A\nB\nC");
        assert_eq!(vtt.at(3000), "C");
        assert!(Captions::parse(b"WEBVTT\n\n00:02.000 --> 00:01.500\nX").is_err());
        assert!(Captions::parse(&vec![0; MAX_CAPTION_BYTES + 1]).is_err());
        assert!(Clip::new("m3u8", Arc::from([0])).is_err());
        Ok(())
    }

    #[test]
    fn captioned_clip_counts_only_its_poster_toward_image_pixels() -> Result<()> {
        let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
        let clip = sample("wav")?;
        let poster = clip.icon()?;
        let pixels = u64::from(poster.width) * u64::from(poster.height);
        let bytes =
            poster.bytes.len() + clip.bytes.len() + clip.captions.as_ref().unwrap().vtt.len();
        session.insert_clip(0, clip, poster.clone(), "sound".into())?;
        assert_eq!(slide_image_pixels(&session.slides()[0])?, pixels);
        assert_eq!(session.total_media_bytes(), bytes);

        // Reusing the same picture draws it twice but keeps one copy of its bytes.
        session.insert_picture(0, poster)?;
        assert_eq!(slide_image_pixels(&session.slides()[0])?, 2 * pixels);
        assert_eq!(session.retained_media_bytes(), bytes);
        Ok(())
    }

    #[test]
    fn embedded_media_survives_powerpoint_and_opendocument() -> Result<()> {
        let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
        let clips = ["mp4", "webm", "gif", "mp3", "wav", "m4a", "flac", "ogg"]
            .map(|ext| sample(ext).unwrap());
        for clip in &clips {
            session.insert_clip(0, clip.clone(), clip.icon()?, clip.extension.into())?;
        }
        let pptx = write_pptx_bytes(&session)?;
        let deck = crate::open(&pptx)?;
        let slide = part(&deck, "ppt/slides/slide1.xml");
        assert_eq!(slide.matches("<a:audioFile ").count(), 5);
        assert_eq!(slide.matches("<a:videoFile ").count(), 3);
        assert_eq!(slide.matches("<p14:media ").count(), 8);
        assert!(slide.contains(r#"<p14:trim st="1200" end="900"/>"#));
        assert!(slide.contains(r#"<p14:fade in="200" out="400"/>"#));
        assert!(slide.contains(r#"<p14:bmk name="هنا &amp; now" time="2000"/>"#));
        assert!(slide.contains(r#"showWhenStopped="0""#));
        assert!(slide.contains(r#"repeatCount="indefinite""#));
        assert!(deck.motion(0).effects.is_empty());
        assert!(deck.motion(0).hides_posters());
        let rels = part(&deck, "ppt/slides/_rels/slide1.xml.rels");
        assert!(rels.contains("office/2007/relationships/media"));
        assert!(!rels.contains("External"));
        let types = part(&deck, "[Content_Types].xml");
        for clip in &clips {
            assert!(types.contains(clip.mime));
        }
        assert!(types.contains("text/vtt"));
        let odp = write_odp_bytes(&session, None)?;
        let od = crate::open(&odp)?;
        assert_eq!(part(&od, "content.xml").matches("<draw:plugin ").count(), 8);
        assert!(part(&od, "META-INF/manifest.xml").contains("Media/"));
        for bytes in [&pptx, &odp] {
            let opened = reopen(bytes)?;
            let actual: Vec<_> = opened.slides()[0]
                .elements
                .iter()
                .filter_map(|e| e.clip.as_deref())
                .collect();
            assert_eq!(actual, clips.iter().collect::<Vec<_>>());
        }
        Ok(())
    }

    #[test]
    fn authored_animations_and_clip_playback_share_one_timeline() -> Result<()> {
        let effect = |target, trigger| crate::edit::Effect {
            target,
            trigger,
            kind: 1,
            ms: 400,
            ..Default::default()
        };
        for main in [false, true] {
            let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
            let clip = sample("wav")?;
            for _ in 0..2 {
                session.insert_clip(0, clip.clone(), clip.icon()?, "clip".into())?;
            }
            let ids: Vec<_> = session.slides()[0]
                .elements
                .iter()
                .filter(|e| e.clip.is_some())
                .map(|e| e.id)
                .collect();
            // The first clip is also the button that shows the second.
            let mut effects = vec![effect(ids[1], Some(ids[0]))];
            if main {
                effects.push(effect(ids[0], None));
            }
            session.set_effects(0, effects.clone())?;
            let bytes = write_pptx_bytes(&session)?;
            let deck = crate::open(&bytes)?;
            let xml = part(&deck, "ppt/slides/slide1.xml");
            for (mark, count) in [
                ("<p:timing>", 1),
                (r#"nodeType="mainSeq""#, 1),
                (r#"nodeType="interactiveSeq""#, 3),
                ("<p:cMediaNode ", 2),
                (r#"cmd="playFrom(0.0)""#, 2),
                (r#"cmd="togglePause""#, 2),
            ] {
                assert_eq!(xml.matches(mark).count(), count, "{mark}");
            }
            let doc = roxmltree::Document::parse(xml)?;
            let numbers: Vec<_> = doc
                .descendants()
                .filter(|n| n.tag_name().name() == "cTn")
                .map(|n| n.attribute("id").unwrap())
                .collect();
            let unique: std::collections::HashSet<_> = numbers.iter().collect();
            assert_eq!(unique.len(), numbers.len());
            let motion = deck.motion(0);
            assert_eq!(motion.effects.len(), effects.len());
            assert!(motion.effects[0].trigger.is_some());
            // Hidden icons stay hidden, also once their entrance has run.
            let page = deck.slide(0).unwrap();
            let last = vec![Some(1.); effects.len()];
            for frame in [motion.frame(&page, 0), motion.sample(&page, &last)] {
                let icons: Vec<_> = frame
                    .shape_items
                    .iter()
                    .filter(|s| motion.hidden_posters.contains(&s.id))
                    .collect();
                assert_eq!(icons.len(), 2);
                assert!(icons.iter().all(|s| s.items.is_empty()));
            }
            let mut again = reopen(&bytes)?;
            let id = again.slides()[0]
                .elements
                .iter()
                .find(|e| e.clip.is_some())
                .unwrap()
                .id;
            let quiet = Play {
                volume: 0,
                ..clip.play.clone()
            };
            again.set_playback(0, id, quiet, None)?;
            let edited = crate::open(&write_pptx_bytes(&again)?)?;
            assert_eq!(edited.motion(0).effects, motion.effects);
        }
        Ok(())
    }

    #[test]
    fn edit_reopened_media_undo_and_keep_the_other_slide() -> Result<()> {
        let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
        let clip = sample("wav")?;
        session.insert_clip(0, clip.clone(), clip.icon()?, "صوت".into())?;
        session.add_slide(None, SlideLayoutKind::Blank, false)?;
        let before = write_pptx_bytes(&session)?;
        let mut opened = reopen(&before)?;
        let el = opened.slides()[0]
            .elements
            .iter()
            .find(|e| e.clip.is_some())
            .unwrap();
        let id = el.id;
        let next = Play {
            start: 2500,
            volume: 0,
            muted: true,
            ..Default::default()
        };
        opened.set_playback(0, id, next.clone(), None)?;
        assert!(opened.undo());
        assert_eq!(
            opened.slides()[0].element(id).unwrap().clip.as_deref(),
            Some(&clip)
        );
        assert!(opened.redo());
        let after = write_pptx_bytes(&opened)?;
        let changed = reopen(&after)?;
        let film = changed.slides()[0]
            .elements
            .iter()
            .find_map(SlideElement::clip)
            .unwrap();
        assert_eq!(film.play, next);
        assert!(film.captions.is_none());
        assert_eq!(film.bytes, clip.bytes);
        let first = crate::open(&before)?;
        let last = crate::open(&after)?;
        let untouched = "ppt/slides/slide2.xml";
        assert_eq!(part(&first, untouched), part(&last, untouched));
        assert!(part(&last, untouched).ends_with("</p:sld>"));
        assert_eq!(
            part(&last, "ppt/slides/slide1.xml")
                .matches("<p:cMediaNode ")
                .count(),
            1
        );
        Ok(())
    }
}
