// SPDX-License-Identifier: MPL-2.0
//! Only an explicit Record command opens a microphone. The audio callback
//! collects mono samples. Pause, repeat and slide boundaries use the same lock.
use super::mp4::RATE;
use crate::{Audience, Buffer};
use anyhow::{Context, Result, bail, ensure};
use cpal::{
    Device, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use shara2e7_core::edit::{MAX_DECK_MEDIA_BYTES, MAX_IMAGE_BYTES, Recording};
use slint::ComponentHandle;
use std::{
    collections::HashMap,
    io::Cursor,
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
    _stream: Stream,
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

fn microphone<T: SizedSample>(
    device: &Device,
    config: &StreamConfig,
    input: Arc<Mutex<Input>>,
) -> Result<Stream>
where
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let rate = config.sample_rate.0;
    let mut phase = 0;
    let errors = input.clone();
    Ok(device.build_input_stream(
        config,
        move |data: &[T], _| {
            let Ok(mut input) = input.lock() else { return };
            if input.paused || input.failed {
                return;
            }
            for frame in data.chunks_exact(channels) {
                phase += RATE;
                while phase >= rate {
                    phase -= rate;
                    if input.samples.len() >= MAX_DECK_MEDIA_BYTES / 2 {
                        input.failed = true;
                        return;
                    }
                    let mono =
                        frame.iter().map(|s| f32::from_sample(*s)).sum::<f32>() / channels as f32;
                    input.samples.push(i16::from_sample(mono.clamp(-1., 1.)));
                }
            }
        },
        move |_| {
            if let Ok(mut input) = errors.lock() {
                input.failed = true;
            }
        },
        None,
    )?)
}

pub(super) fn wav(samples: &[i16]) -> Result<Arc<[u8]>> {
    let mut out = Cursor::new(Vec::new());
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate: RATE,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::new(&mut out, spec)?;
    for &s in samples {
        writer.write_sample(s)?;
    }
    writer.finalize()?;
    Ok(out.into_inner().into())
}

pub(super) struct Session {
    device: Box<dyn Capture>,
    takes: HashMap<usize, (u32, Recording)>,
    screen: bool,
    clip: Option<gif::Encoder<Vec<u8>>>,
    last: Option<(u32, Vec<u8>)>,
    next_snapshot: u32,
    failed: bool,
}

impl Session {
    pub(super) fn start(win: &Audience, screen: bool) -> Result<Self> {
        let device = cpal::default_host()
            .default_input_device()
            .context("no microphone")?;
        let supported = device.default_input_config()?;
        let config = supported.config();
        ensure!(
            config.channels > 0 && config.sample_rate.0 > 0,
            "invalid microphone format"
        );
        let input = Arc::new(Mutex::new(Input {
            paused: true,
            ..Default::default()
        }));
        let stream = match supported.sample_format() {
            SampleFormat::I16 => microphone::<i16>(&device, &config, input.clone())?,
            SampleFormat::U16 => microphone::<u16>(&device, &config, input.clone())?,
            SampleFormat::I32 => microphone::<i32>(&device, &config, input.clone())?,
            SampleFormat::F32 => microphone::<f32>(&device, &config, input.clone())?,
            _ => bail!("unsupported microphone format"),
        };
        stream.play()?;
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
        if let Some((start, mut pixels)) = self.last.take() {
            let mut frame = gif::Frame::from_rgba_speed(512, 288, &mut pixels, 20);
            frame.delay = (ms.saturating_sub(start) / 10).clamp(1, 65535) as u16;
            let clip = self.clip.as_mut().context("screen unavailable")?;
            clip.write_frame(&frame)?;
            ensure!(
                clip.get_ref().len() < MAX_IMAGE_BYTES,
                "screen recording too large"
            );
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
        let rgb = image::imageops::resize(&img, 512, 288, image::imageops::FilterType::Triangle)
            .into_raw();
        if self.clip.is_none() {
            self.clip = Some(gif::Encoder::new(Vec::new(), 512, 288, &[])?);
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
                    .into_inner()?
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
        ensure!(size <= MAX_DECK_MEDIA_BYTES, "recording too large");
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

/// Only decode in-memory package parts. Resample to the movie timebase
/// and mix channels without retaining whole multichannel source buffers.
pub(super) fn mix(sources: &[Arc<[u8]>]) -> Result<Vec<i16>> {
    use symphonia::core::{audio::SampleBuffer, errors::Error, io::MediaSourceStream, probe::Hint};
    use symphonia::default::{get_codecs, get_probe};
    let mut mixed = Vec::<i16>::new();
    for bytes in sources {
        let stream =
            MediaSourceStream::new(Box::new(Cursor::new(bytes.clone())), Default::default());
        let mut source = get_probe()
            .format(
                &Hint::new(),
                stream,
                &Default::default(),
                &Default::default(),
            )?
            .format;
        let track = source
            .tracks()
            .iter()
            .find(|t| t.codec_params.sample_rate.is_some())
            .context("no embedded audio")?;
        let id = track.id;
        let mut decoder = get_codecs().make(&track.codec_params, &Default::default())?;
        let mut phase = 0;
        let mut at = 0;
        loop {
            let packet = match source.next_packet() {
                Ok(packet) => packet,
                Err(Error::IoError(error)) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                    break;
                }
                Err(error) => return Err(error.into()),
            };
            if packet.track_id() != id {
                continue;
            }
            let audio = decoder.decode(&packet)?;
            let spec = *audio.spec();
            let channels = spec.channels.count();
            ensure!(
                (1..=8).contains(&channels)
                    && (8000..=192000).contains(&spec.rate)
                    && audio.capacity() <= 1_000_000,
                "invalid sound"
            );
            let mut buffer = SampleBuffer::<f32>::new(audio.capacity() as u64, spec);
            buffer.copy_interleaved_ref(audio);
            for frame in buffer.samples().chunks_exact(channels) {
                let mono = frame.iter().sum::<f32>() / channels as f32;
                phase += RATE;
                while phase >= spec.rate {
                    phase -= spec.rate;
                    ensure!(at < MAX_DECK_MEDIA_BYTES, "sound too long");
                    if at == mixed.len() {
                        mixed.push(0);
                    }
                    mixed[at] = mixed[at].saturating_add(i16::from_sample(mono.clamp(-1., 1.)));
                    at += 1;
                }
            }
        }
    }
    Ok(mixed)
}

fn output<T: SizedSample + FromSample<i16>>(
    device: &Device,
    cfg: &StreamConfig,
    pcm: Vec<i16>,
) -> Result<Stream> {
    let channels = cfg.channels as usize;
    let rate = cfg.sample_rate.0 as u64;
    let mut t = 0u64;
    Ok(device.build_output_stream(
        cfg,
        move |out: &mut [T], _| {
            for frame in out.chunks_exact_mut(channels) {
                frame.fill(T::from_sample(
                    pcm.get((t / rate) as usize).copied().unwrap_or(0),
                ));
                t += u64::from(RATE);
            }
        },
        |_| {},
        None,
    )?)
}
pub(super) fn play(sources: &[Arc<[u8]>]) -> Result<Stream> {
    let pcm = mix(sources)?;
    let device = cpal::default_host()
        .default_output_device()
        .context("no speaker")?;
    let supported = device.default_output_config()?;
    let config = supported.config();
    let stream = match supported.sample_format() {
        SampleFormat::I16 => output::<i16>(&device, &config, pcm)?,
        SampleFormat::U16 => output::<u16>(&device, &config, pcm)?,
        SampleFormat::F32 => output::<f32>(&device, &config, pcm)?,
        _ => bail!("unsupported speaker format"),
    };
    stream.play()?;
    Ok(stream)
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
        assert_eq!(mix(&[r.wav])?, [1, 2, -1, 0]);
        assert!(r.screen.unwrap().starts_with(b"GIF"));
    }
    Ok(())
}
