// SPDX-License-Identifier: MPL-2.0
//! Only an explicit Record command opens a microphone. The audio callback
//! collects mono samples. Pause, repeat and slide boundaries use the same lock.

use crate::{Audience, Buffer};
use anyhow::{Context, Result, ensure};
mod audio;
mod device;
pub(super) use audio::{CompressedAudio, mix, wav};
pub(super) use device::{Playback, play, speak};
use shara2e7_core::edit::{GifFrames, MAX_IMAGE_BYTES, MAX_RECORDING_BYTES, Recording};
use slint::ComponentHandle;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

trait Capture {
    fn pause(&self, paused: bool);
    fn drain(&self) -> Result<Vec<i16>>;
    fn snapshot(&self) -> Result<Buffer>;
}

#[derive(Default)]
struct Input {
    samples: Vec<i16>,
    paused: bool,
    failed: bool,
}

struct Desktop {
    _stream: device::Microphone,
    input: Arc<Mutex<Input>>,
    window: slint::Weak<Audience>,
}

impl Capture for Desktop {
    fn pause(&self, paused: bool) {
        if let Ok(mut input) = self.input.lock() {
            input.paused = paused;
        }
    }
    fn drain(&self) -> Result<Vec<i16>> {
        let mut input = self
            .input
            .lock()
            .map_err(|_| anyhow::anyhow!("audio input"))?;
        ensure!(!input.failed, "microphone stopped or recording too large");
        Ok(std::mem::take(&mut input.samples))
    }
    fn snapshot(&self) -> Result<Buffer> {
        let window = self.window.upgrade().context("audience window closed")?;
        Ok(window.window().take_snapshot()?)
    }
}

pub(super) struct Session {
    device: Box<dyn Capture>,
    takes: HashMap<usize, (u32, Recording)>,
    screen: bool,
    clip: Option<GifFrames>,
    last: Option<(u32, image::RgbaImage)>,
    next_snapshot: u32,
    failed: bool,
}

impl Session {
    pub(super) fn start(win: &Audience, screen: bool) -> Result<Self> {
        let input = Arc::new(Mutex::new(Input {
            paused: true,
            ..Default::default()
        }));
        let stream = device::Microphone::start(input.clone())?;
        Ok(Self::new(
            Box::new(Desktop {
                _stream: stream,
                input,
                window: win.as_weak(),
            }),
            screen,
        ))
    }
    fn new(device: Box<dyn Capture>, screen: bool) -> Self {
        Self {
            device,
            takes: HashMap::new(),
            screen,
            clip: None,
            last: None,
            next_snapshot: 0,
            failed: false,
        }
    }
    pub(super) fn pause(&self, paused: bool) {
        self.device.pause(paused);
    }
    pub(super) fn reset(&mut self, paused: bool) {
        self.clip = None;
        self.last = None;
        self.next_snapshot = 0;
        self.failed |= self.device.drain().is_err();
        self.pause(paused || self.failed);
    }
    fn flush(&mut self, ms: u32) -> Result<()> {
        if let Some((start, pixels)) = self.last.take() {
            let delay = image::Delay::from_numer_denom_ms(ms.saturating_sub(start).max(10), 1);
            let clip = self.clip.as_mut().context("screen unavailable")?;
            ensure!(clip.push(pixels, delay)?, "screen recording too large");
        }
        Ok(())
    }
    pub(super) fn tick(&mut self, ms: u32) {
        if !self.screen || self.failed || ms < self.next_snapshot {
            return;
        }
        self.next_snapshot = ms.saturating_add(250);
        if self.picture(ms).is_err() {
            self.failed = true;
        }
    }
    fn picture(&mut self, ms: u32) -> Result<()> {
        let frame = self.device.snapshot()?;
        let img =
            image::RgbaImage::from_raw(frame.width(), frame.height(), frame.as_bytes().to_vec())
                .context("missing screen pixels")?;
        let rgb = image::imageops::resize(&img, 512, 288, image::imageops::FilterType::Triangle);
        if self.clip.is_none() {
            self.clip = Some(GifFrames::new(MAX_IMAGE_BYTES, None)?);
        }
        if let Some((start, old)) = &self.last
            && rgb == *old
            && ms - *start < 600_000
        {
            return Ok(());
        }
        let start = if self.last.is_none() { 0 } else { ms };
        self.flush(ms)?;
        self.last = Some((start, rgb));
        Ok(())
    }
    fn take(&mut self, at: usize, ms: u32) -> Result<()> {
        self.pause(true);
        let samples = self.device.drain()?;
        ensure!(!samples.is_empty() && !self.failed, "empty recording");
        let screen = if self.screen {
            if self.last.is_none() {
                self.picture(ms)?;
            }
            self.flush(ms)?;
            Some(
                self.clip
                    .take()
                    .context("missing clip")?
                    .finish()
                    .context("incomplete clip")?
                    .into(),
            )
        } else {
            None
        };
        self.takes.insert(
            at,
            (
                ms,
                Recording {
                    wav: wav(&samples)?,
                    screen,
                },
            ),
        );
        let size: usize = self
            .takes
            .values()
            .map(|(_, r)| r.wav.len() + r.screen.as_ref().map_or(0, |s| s.len()))
            .sum();
        ensure!(size <= MAX_RECORDING_BYTES, "recording too large");
        Ok(())
    }
    pub(super) fn failed(&self) -> bool {
        self.failed
    }
    pub(super) fn finish_slide(&mut self, at: usize, ms: u32) {
        if self.take(at, ms).is_err() {
            self.failed = true;
            self.pause(true);
        }
    }
    pub(super) fn finish(self) -> Result<Vec<(usize, u32, Recording)>> {
        ensure!(!self.failed, "recording failed");
        Ok(self
            .takes
            .into_iter()
            .map(|(i, (ms, r))| (i, ms, r))
            .collect())
    }
}

#[test]
fn mock_capture_splits_and_replaces_takes_without_devices() -> Result<()> {
    struct Mock;
    impl Capture for Mock {
        fn drain(&self) -> Result<Vec<i16>> {
            Ok(vec![1, 2, -1, 0])
        }
        fn pause(&self, _: bool) {}
        fn snapshot(&self) -> Result<Buffer> {
            Ok(Buffer::new(32, 18))
        }
    }
    let mut session = Session::new(Box::new(Mock), true);
    for (at, ms) in [(0, 100), (1, 200), (0, 300)] {
        session.reset(false);
        session.tick(0);
        session.finish_slide(at, ms);
    }
    let takes = session.finish()?;
    assert_eq!(takes.len(), 2);
    for (i, ms, r) in takes {
        assert_eq!(ms, if i == 0 { 300 } else { 200 });
        assert_eq!(mix(&[r.wav.into()])?, [1, 2, -1, 0]);
        assert!(r.screen.unwrap().starts_with(b"GIF"));
    }
    Ok(())
}
