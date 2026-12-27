// SPDX-License-Identifier: MPL-2.0
//! Stream the GIF canvases. Hold only one composited frame per picture
//! between ticks, even when a file contains thousands of frames.
use crate::Buffer;
use image::{AnimationDecoder, Frames, ImageDecoder, codecs::gif::GifDecoder};
use shara2e7_core::{Fill, Item, PlaybackMedia, Slide};
use std::{io::Cursor, sync::Arc};

struct Player {
    id: Option<u64>,
    source: Arc<[u8]>,
    decoder: Frames<'static>,
    loops: Option<u16>,
    until: u32,
    pixels: Option<image::RgbaImage>,
}

impl Player {
    fn frames(source: &Arc<[u8]>) -> Option<Frames<'static>> {
        let mut reader = GifDecoder::new(Cursor::new(source.clone())).ok()?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(192 * 1024 * 1024);
        reader.set_limits(limits).ok()?;
        Some(reader.into_frames())
    }
    fn open(id: Option<u64>, source: &Arc<[u8]>, room: &mut u64) -> Option<Self> {
        let header = gif::DecodeOptions::new().read_info(&source[..]).ok()?;
        let area = u64::from(header.width()) * u64::from(header.height());
        if area == 0 {
            return None;
        }
        *room = room.checked_sub(area)?;
        let loops = match header.repeat() {
            gif::Repeat::Finite(n) => Some(n),
            gif::Repeat::Infinite => None,
        };
        let decoder = Self::frames(source)?;
        Some(Self {
            id,
            source: source.clone(),
            decoder,
            loops,
            until: 0,
            pixels: None,
        })
    }
    fn advance(&mut self, ms: u32) -> bool {
        let mut changed = false;
        for _ in 0..12 {
            if ms < self.until {
                break;
            }
            match self.decoder.next() {
                Some(Ok(frame)) => {
                    let (n, d) = frame.delay().numer_denom_ms();
                    self.until = self.until.saturating_add((n / d).max(10));
                    self.pixels = Some(frame.into_buffer());
                    changed = true;
                }
                None if self.loops != Some(0) && self.pixels.is_some() => {
                    if let Some(n) = &mut self.loops {
                        *n -= 1;
                    }
                    let Some(frames) = Self::frames(&self.source) else {
                        break;
                    };
                    self.decoder = frames;
                }
                _ => {
                    self.until = u32::MAX;
                    break;
                }
            }
        }
        changed
    }
}

#[derive(Default)]
pub(super) struct Moving(Vec<Player>);
impl Moving {
    pub(super) fn new(media: &PlaybackMedia, screen: bool) -> Self {
        let mut room = 16_777_216;
        if screen
            && let Some(data) = &media.screen
            && let Some(player) = Player::open(None, data, &mut room)
        {
            return Self(vec![player]);
        }
        Self(
            media
                .gifs
                .iter()
                .filter_map(|(id, data)| Player::open(Some(*id), data, &mut room))
                .take(32)
                .collect(),
        )
    }
    pub(super) fn advance(&mut self, ms: u32) -> bool {
        let mut changed = false;
        for p in &mut self.0 {
            changed |= p.advance(ms);
        }
        changed
    }
    pub(super) fn next(&self) -> u32 {
        self.0.iter().map(|p| p.until).min().unwrap_or(u32::MAX)
    }
    pub(super) fn has_screen(&self) -> bool {
        self.0.first().is_some_and(|p| p.id.is_none())
    }
    pub(super) fn screen(&self, w: u32, h: u32) -> Option<Buffer> {
        let pixels = self.0.first().filter(|p| p.id.is_none())?.pixels.as_ref()?;
        let full = image::imageops::resize(pixels, w, h, image::imageops::FilterType::Triangle);
        Some(Buffer::clone_from_slice(full.as_raw(), w, h))
    }
    pub(super) fn apply(&self, slide: &mut Slide) {
        fn replace(items: &mut [Item], pic: &image::RgbaImage) {
            for item in items {
                match item {
                    Item::Group { items, .. } => replace(items, pic),
                    Item::Shape(shara2e7_core::Shape {
                        fill:
                            Some(Fill::Image {
                                width,
                                height,
                                rgba,
                                ..
                            }),
                        ..
                    }) => {
                        let mut data = image::imageops::resize(
                            pic,
                            *width,
                            *height,
                            image::imageops::FilterType::Triangle,
                        )
                        .into_raw();
                        for [r, g, b, a] in data.as_chunks_mut::<4>().0 {
                            let scale = |v: u8| (u16::from(v) * u16::from(*a) / 255) as u8;
                            *r = scale(*r);
                            *g = scale(*g);
                            *b = scale(*b);
                        }
                        *rgba = data.into();
                    }
                    _ => {}
                }
            }
        }
        for p in &self.0 {
            if let (Some(id), Some(pic)) = (p.id, &p.pixels)
                && let Some((_, range)) = slide.shape_items.iter().find(|v| v.0 == id)
                && let Some(items) = slide.page.items.get_mut(range.clone())
            {
                replace(items, pic);
            }
        }
    }
}

#[test]
fn replay_uses_frame_delays_and_stops_after_the_last_repeat() -> anyhow::Result<()> {
    let mut bytes = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut bytes, 1, 1, &[255, 0, 0, 0, 0, 255])?;
        encoder.set_repeat(gif::Repeat::Finite(1))?;
        for i in [0, 1] {
            encoder.write_frame(&gif::Frame {
                width: 1,
                height: 1,
                delay: 10,
                buffer: vec![i].into(),
                ..Default::default()
            })?;
        }
    }
    let media = PlaybackMedia {
        screen: Some(bytes.into()),
        ..Default::default()
    };
    let mut clip = Moving::new(&media, true);
    for (time, red) in [
        (0, 255),
        (99, 255),
        (100, 0),
        (200, 255),
        (300, 0),
        (400, 0),
    ] {
        clip.advance(time);
        assert_eq!(clip.screen(1, 1).unwrap().as_bytes()[0], red);
    }
    assert_eq!(clip.next(), u32::MAX);
    Ok(())
}
