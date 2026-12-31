// SPDX-License-Identifier: MPL-2.0
//! What the container of a clip says about it: how long it is, how large its
//! picture is and which kinds of streams it has. No codec and no other program is
//! needed for that. The file can be from anywhere, so each read is checked
//! against the bytes there are and each walk goes only forwards.
use super::*;

/// The longest clip: one day.
const MAX_CLIP_MS: u64 = 86_400_000;
/// No film of today is larger than that. A larger number is damage.
const MAX_FRAME_EDGE: u32 = 32_768;
/// The boxes looked at in one box of an MP4 file, and the elements in the header of a
/// WebM file.
const MAX_BOXES: usize = 65_536;
/// The blocks of a WebM file that does not say how long it is: more than a day of sound
/// and pictures has in 128 MiB.
const MAX_BLOCKS: usize = 1 << 23;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ClipInfo {
    /// In milliseconds, never 0.
    pub duration: u32,
    /// The size a player shows, after a turn of the camera. 0 for sound, or when
    /// the file does not say it.
    pub width: u32,
    pub height: u32,
    pub video: bool,
    pub audio: bool,
}

impl Clip {
    /// Read the headers of MP4, M4A, WebM, WAV and GIF. The other kinds of sound
    /// have no length in a header; a decoder must read them.
    pub fn inspect(&self) -> Result<ClipInfo> {
        let bytes = self.bytes.as_ref();
        let info = match self.extension {
            "mp4" | "m4a" => mp4(bytes),
            "webm" => webm(bytes),
            "wav" => wav(bytes),
            "gif" => gif(bytes),
            _ => bail!("no container header"),
        }?;
        ensure!(
            if self.audio() { info.audio } else { info.video },
            "missing stream"
        );
        Ok(info)
    }

    /// A still for a film whose pictures nothing here can decode: a play mark on
    /// a dark card with the shape of the film. A sound gets its icon.
    pub fn poster(&self, info: &ClipInfo) -> Result<Picture> {
        if self.audio() {
            return self.icon();
        }
        let (w, h) = if info.width == 0 || info.height == 0 {
            (640, 360)
        } else {
            let long = info.width.max(info.height);
            let fit = |edge: u32| {
                let edge = u64::from(edge) * u64::from(long.min(640)) / u64::from(long);
                (edge as usize).max(16)
            };
            (fit(info.width), fit(info.height))
        };
        let radius = (w.min(h) / 5) as i32;
        let mut rgba = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let y = y as i32 - h as i32 / 2;
            for x in 0..w {
                let x = x as i32 - w as i32 / 2;
                let mark = 4 * x >= -radius && x + 2 * y.abs() <= radius / 2;
                rgba.extend(if mark {
                    [255; 4]
                } else if x * x + y * y <= radius * radius {
                    [25, 60, 105, 255]
                } else {
                    [22, 25, 30, 255]
                });
            }
        }
        Ok(Picture::from_rgba(w, h, rgba)?)
    }
}

fn whole(data: &[u8], at: usize, len: usize) -> Option<u64> {
    let bytes = data.get(at..at.checked_add(len)?)?;
    Some(bytes.iter().fold(0, |n, b| (n << 8) | u64::from(*b)))
}

fn little(data: &[u8], at: usize, len: usize) -> Option<u64> {
    let bytes = data.get(at..at.checked_add(len)?)?;
    Some(bytes.iter().rev().fold(0, |n, b| (n << 8) | u64::from(*b)))
}

/// `units` at `rate` in a second, as the milliseconds of a clip.
fn length(units: u64, rate: u64) -> Result<u32> {
    ensure!(rate > 0, "no clock");
    let ms = (u128::from(units) * 1000 + u128::from(rate) / 2) / u128::from(rate);
    ensure!(
        (1..=u128::from(MAX_CLIP_MS)).contains(&ms),
        "duration out of range"
    );
    Ok(ms as u32)
}

fn edges(width: u64, height: u64) -> (u32, u32) {
    let good = 1..=u64::from(MAX_FRAME_EDGE);
    if good.contains(&width) && good.contains(&height) {
        (width as u32, height as u32)
    } else {
        (0, 0)
    }
}

/// The boxes of an MP4 file, or of one of its boxes. It ends at the first that
/// goes past the end.
fn boxes(mut data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let kind = data.get(4..8)?;
        let (head, size) = match whole(data, 0, 4)? {
            0 => (8, data.len()),
            1 => (16, usize::try_from(whole(data, 8, 8)?).ok()?),
            size => (8, size as usize),
        };
        let body = data.get(head..size)?;
        data = &data[size..];
        Some((kind, body))
    })
    .take(MAX_BOXES)
}

fn inner<'a>(data: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(data).find(|(k, _)| *k == kind).map(|(_, body)| body)
}

fn mp4(data: &[u8]) -> Result<ClipInfo> {
    let film = inner(data, b"moov").context("no film header")?;
    let head = inner(film, b"mvhd").context("no film duration")?;
    // The second version has times of 8 bytes.
    let long = head.first() == Some(&1);
    let (rate, mut units) = if long {
        (whole(head, 20, 4), whole(head, 24, 8))
    } else {
        (whole(head, 12, 4), whole(head, 16, 4))
    };
    if units == Some(0)
        && let Some(whole_film) = inner(film, b"mvex").and_then(|b| inner(b, b"mehd"))
    {
        // A film in fragments has its length elsewhere.
        let wide = whole_film.first() == Some(&1);
        units = whole(whole_film, 4, if wide { 8 } else { 4 });
    }
    let mut info = ClipInfo {
        duration: length(
            units.context("short header")?,
            rate.context("short header")?,
        )?,
        ..Default::default()
    };
    for (_, track) in boxes(film).filter(|(kind, _)| *kind == b"trak") {
        let handler = inner(track, b"mdia")
            .and_then(|media| inner(media, b"hdlr"))
            .and_then(|body| body.get(8..12));
        match handler {
            Some(b"soun") => info.audio = true,
            Some(b"vide") => {
                info.video = true;
                let Some(head) = inner(track, b"tkhd").filter(|_| info.width == 0) else {
                    continue;
                };
                let matrix = if head.first() == Some(&1) { 52 } else { 40 };
                // Both edges are 16.16 numbers behind the matrix.
                let edge = |at: usize| whole(head, matrix + at, 4).unwrap_or(0) >> 16;
                let (w, h) = edges(edge(36), edge(40));
                // A quarter turn: a phone was held upright.
                let turned = whole(head, matrix, 4) == Some(0)
                    && whole(head, matrix + 16, 4) == Some(0)
                    && whole(head, matrix + 4, 4).is_some_and(|b| b != 0);
                (info.width, info.height) = if turned { (h, w) } else { (w, h) };
            }
            _ => {}
        }
    }
    Ok(info)
}

/// A number of EBML at `at`: its value and where it ends. An ID keeps the bit
/// that marks its length.
fn variable(data: &[u8], at: usize, id: bool) -> Option<(u64, usize)> {
    let first = *data.get(at)?;
    let len = first.leading_zeros() as usize + 1;
    let longest = if id { 4 } else { 8 };
    if len > longest {
        return None;
    }
    let raw = whole(data, at, len)?;
    if id {
        return Some((raw, at + len));
    }
    let all = (1u64 << (7 * len)) - 1;
    // All ones: whoever wrote it did not know yet.
    let value = if raw & all == all {
        u64::MAX
    } else {
        raw & all
    };
    Some((value, at + len))
}

/// The elements of `data`, and those inside of the ones `open` names. Another one that has
/// no size, as in a film that was recorded live, is the last: nobody knows where it ends,
/// and what looks like an element in it can be a part of a picture.
fn elements(data: &[u8], open: impl Fn(u64) -> bool) -> impl Iterator<Item = (u64, &[u8])> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let (id, next) = variable(data, at, true)?;
        let (size, start) = variable(data, next, false)?;
        let rest = data.get(start..)?;
        if open(id) || size == u64::MAX {
            at = if open(id) { start } else { data.len() };
            return Some((id, rest.get(..size.min(rest.len() as u64) as usize)?));
        }
        let body = rest.get(..usize::try_from(size).ok()?)?;
        at = start + body.len();
        Some((id, body))
    })
}

fn webm(data: &[u8]) -> Result<ClipInfo> {
    const HEADER: u64 = 0x1a45_dfa3;
    const SEGMENT: u64 = 0x1853_8067;
    const INFO: u64 = 0x1549_a966;
    const SCALE: u64 = 0x2a_d7b1;
    const DURATION: u64 = 0x4489;
    const TRACKS: u64 = 0x1654_ae6b;
    const TRACK: u64 = 0xae;
    const KIND: u64 = 0x83;
    const VIDEO: u64 = 0xe0;
    const WIDTH: u64 = 0xb0;
    const HEIGHT: u64 = 0xba;
    const CLUSTER: u64 = 0x1f43_b675;
    const TIME: u64 = 0xe7;
    const GROUP: u64 = 0xa0;
    const BLOCK: u64 = 0xa1;
    const SIMPLE: u64 = 0xa3;
    let number = |body: &[u8]| whole(body, 0, body.len().min(8)).unwrap_or(0);

    let mut info = ClipInfo::default();
    // Nanoseconds in one unit of time.
    let mut scale = 1_000_000;
    let mut units = None;
    let (mut width, mut height) = (0, 0);
    let head = elements(data, |id| {
        matches!(id, SEGMENT | INFO | TRACKS | TRACK | VIDEO)
    });
    for (i, (id, body)) in head.take(MAX_BOXES).enumerate() {
        ensure!(i > 0 || id == HEADER, "not a WebM file");
        match id {
            SCALE => scale = number(body),
            DURATION => {
                units = match body.len() {
                    4 => whole(body, 0, 4).map(|bits| f64::from(f32::from_bits(bits as u32))),
                    8 => whole(body, 0, 8).map(f64::from_bits),
                    _ => None,
                };
            }
            KIND => match number(body) {
                1 => info.video = true,
                2 => info.audio = true,
                _ => {}
            },
            WIDTH if width == 0 => width = number(body),
            HEIGHT if height == 0 => height = number(body),
            _ => {}
        }
    }
    (info.width, info.height) = edges(width, height);
    let units = match units.filter(|units| units.is_finite() && *units > 0.) {
        Some(units) => units,
        None => {
            // A browser that records does not know the length when it writes the
            // header. The last block tells when it comes.
            let mut cluster = 0u64;
            let mut last = 0u64;
            let blocks = elements(data, |id| matches!(id, SEGMENT | CLUSTER | GROUP));
            for (i, (id, body)) in blocks.enumerate() {
                ensure!(i < MAX_BLOCKS, "too many blocks");
                match id {
                    TIME => cluster = number(body),
                    BLOCK | SIMPLE => {
                        let at = variable(body, 0, false).and_then(|(_, at)| whole(body, at, 2));
                        let after = at.map_or(0, |at| i64::from(at as u16 as i16));
                        last = last.max(cluster.saturating_add_signed(after));
                    }
                    _ => {}
                }
            }
            last as f64
        }
    };
    let ms = units * scale as f64 / 1_000_000.;
    ensure!(
        (1.0..=MAX_CLIP_MS as f64).contains(&ms),
        "duration out of range"
    );
    info.duration = ms.round() as u32;
    Ok(info)
}

fn wav(data: &[u8]) -> Result<ClipInfo> {
    ensure!(
        data.starts_with(b"RIFF") && data.get(8..12) == Some(b"WAVE"),
        "not a WAV file"
    );
    let mut rest = &data[12..];
    let mut speed = None;
    while let (Some(kind), Some(size)) = (rest.get(..4), little(rest, 4, 4)) {
        let body = &rest[8..];
        // A recorder that was stopped leaves a size that is not true.
        let size = (size as usize).min(body.len());
        match kind {
            b"fmt " => speed = little(&body[..size], 8, 4),
            b"data" => {
                return Ok(ClipInfo {
                    duration: length(size as u64, speed.context("missing WAV format")?)?,
                    audio: true,
                    ..Default::default()
                });
            }
            _ => {}
        }
        rest = body.get(size + size % 2..).unwrap_or_default();
    }
    bail!("missing WAV data")
}

fn gif(data: &[u8]) -> Result<ClipInfo> {
    ensure!(
        data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a"),
        "not a GIF file"
    );
    let colors = |flags: u8| match flags & 0x80 {
        0 => 0,
        _ => 6usize << (flags & 7),
    };
    // Where the blocks of data that start at `at` end.
    let past = |mut at: usize| -> Option<usize> {
        loop {
            let len = usize::from(*data.get(at)?);
            at += 1 + len;
            if len == 0 {
                return Some(at);
            }
        }
    };
    let short = "short GIF";
    let (width, height) = edges(
        little(data, 6, 2).context(short)?,
        little(data, 8, 2).context(short)?,
    );
    let mut at = 13 + colors(*data.get(10).context(short)?);
    let (mut frames, mut total, mut delay) = (0usize, 0u64, 0u64);
    // A file cut off after a whole frame still shows that frame.
    while let Some(kind) = data.get(at) {
        let next = match kind {
            0x21 => {
                if data.get(at + 1) == Some(&0xf9) {
                    delay = little(data, at + 4, 2).unwrap_or(0) * 10;
                }
                past(at + 2)
            }
            0x2c => data.get(at + 9).and_then(|flags| {
                let end = past(at + 11 + colors(*flags))?;
                frames += 1;
                // The player gives each frame at least that long.
                total += delay.max(10);
                delay = 0;
                Some(end)
            }),
            _ => None,
        };
        let Some(next) = next else { break };
        at = next;
    }
    ensure!(frames > 0, "no GIF frames");
    Ok(ClipInfo {
        duration: length(total, 1000)?,
        width,
        height,
        video: true,
        audio: false,
    })
}
