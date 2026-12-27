// SPDX-License-Identifier: MPL-2.0
//! Offline mono PCM for narration and the MP4 sound track.
use super::super::mp4::RATE;
use anyhow::{Context, Result, bail, ensure};
use shara2e7_core::{Sound, edit::MAX_DECK_MEDIA_BYTES};
use std::{
    io::{Read, Write},
    process::{Command, Stdio},
    sync::Arc,
};

pub(in super::super) fn wav(samples: &[i16]) -> Result<Arc<[u8]>> {
    let len = u32::try_from(samples.len())?
        .checked_mul(2)
        .context("WAV too long")?;
    let size = len.checked_add(36).context("WAV too long")?;
    let mut out = Vec::with_capacity(44 + len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(b"\x02\0\x10\0data");
    out.extend_from_slice(&len.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
    Ok(out.into())
}

fn pcm(bytes: &[u8]) -> Result<Vec<i16>> {
    let dword = |s: &[u8]| u32::from_le_bytes([s[0], s[1], s[2], s[3]]);
    let word = |s: &[u8]| u16::from_le_bytes([s[0], s[1]]);
    ensure!(
        bytes.len() >= 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WAVE",
        "invalid WAV"
    );
    let mut chunks = bytes[8..]
        .get(4..dword(&bytes[4..]) as usize)
        .context("short WAV")?;
    let mut format = None;
    let mut data = None;
    while !chunks.is_empty() {
        let header = chunks.split_off(..8).context("short WAV chunk")?;
        let len = dword(&header[4..]) as usize;
        let chunk = chunks.split_off(..len).context("short WAV chunk")?;
        match &header[..4] {
            b"fmt " => format = Some(chunk),
            b"data" => data = Some(chunk),
            _ => {}
        }
        if !len.is_multiple_of(2) && !chunks.is_empty() {
            chunks = &chunks[1..];
        }
    }
    let fmt = format
        .filter(|f| f.len() >= 16)
        .context("missing WAV format")?;
    let data = data.context("missing WAV data")?;
    let channels = usize::from(word(&fmt[2..]));
    let rate = dword(&fmt[4..]);
    let bits = word(&fmt[14..]);
    let mut tag = word(fmt);
    if tag == 0xfffe {
        ensure!(
            fmt.len() >= 40 && word(&fmt[16..]) >= 22,
            "short extended WAV format"
        );
        tag = word(&fmt[24..]);
    }
    ensure!(
        matches!((tag, bits), (1, 8 | 16 | 24 | 32) | (3, 32))
            && (1..=8).contains(&channels)
            && (8000..=192000).contains(&rate),
        "unsupported WAV format"
    );
    let sample = usize::from(bits / 8);
    let stride = channels * sample;
    ensure!(
        usize::from(word(&fmt[12..])) == stride && data.len().is_multiple_of(stride),
        "invalid WAV block"
    );
    let count = (data.len() / stride) as u64 * u64::from(RATE) / u64::from(rate);
    ensure!(count <= MAX_DECK_MEDIA_BYTES as u64, "sound too long");
    let mut mono = Vec::with_capacity(count as usize);
    let mut phase = 0;
    for frame in data.chunks_exact(stride) {
        let sum: i32 = frame
            .chunks_exact(sample)
            .map(|s| match *s {
                [a] => (i32::from(a) - 128) << 8,
                [a, b, c, d] if tag == 3 => {
                    (f32::from_le_bytes([a, b, c, d]).clamp(-1., 1.) * 32767.) as i32
                }
                [.., a, b] => i32::from(i16::from_le_bytes([a, b])),
                _ => unreachable!(),
            })
            .sum();
        phase += RATE;
        while phase >= rate {
            phase -= rate;
            mono.push((sum / channels as i32) as i16);
        }
    }
    Ok(mono)
}

#[derive(Debug)]
pub(in super::super) struct CompressedAudio;
impl std::fmt::Display for CompressedAudio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("cannot decode compressed audio with local FFmpeg")
    }
}

// Allow only the compressed formats supported by the presenter. Input
// comes from a package part on stdin. No URLs, playlists or file references.
fn compressed(bytes: &Arc<[u8]>) -> Result<Vec<i16>> {
    let format = if bytes.get(4..8) == Some(b"ftyp") {
        "mov"
    } else if bytes.starts_with(b"ID3") {
        "mp3"
    } else if bytes.starts_with(b"OggS") {
        "ogg"
    } else if bytes.starts_with(b"fLaC") {
        "flac"
    } else if let [0xff, b, ..] = **bytes
        && b & 0xe0 == 0xe0
    {
        if b & 6 == 0 { "aac" } else { "mp3" }
    } else {
        bail!("unsupported audio");
    };
    let mut command = Command::new("ffmpeg");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let mut child = command
        .args([
            "-v",
            "error",
            "-nostdin",
            "-protocol_whitelist",
            "cache,pipe",
            "-f",
            format,
            "-read_ahead_limit",
            "-1",
            "-i",
            "cache:pipe:0",
            "-map",
            "0:a:0",
            "-ac",
            "1",
            "-ar",
            &RATE.to_string(),
            "-f",
            "s16le",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("compressed audio requires local FFmpeg")?;
    let mut input = child.stdin.take().context("missing decoder input")?;
    let output = child.stdout.take().context("missing decoder output")?;
    let source = bytes.clone();
    let feed = std::thread::spawn(move || input.write_all(&source));
    let mut raw = Vec::new();
    let limit = MAX_DECK_MEDIA_BYTES * 2;
    let read = output.take(limit as u64 + 1).read_to_end(&mut raw);
    if read.is_err() || raw.len() > limit {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let _ = feed.join();
    read?;
    ensure!(
        status.success() && raw.len() <= limit && !raw.is_empty() && raw.len().is_multiple_of(2),
        "cannot decode embedded audio"
    );
    Ok(raw
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(i16::from_le_bytes)
        .collect())
}

/// Leave out what the author trimmed away. A movie must not leak it.
fn cut(samples: &mut Vec<i16>, sound: &Sound) {
    let p = &sound.play;
    let count = |ms: u32| ms as usize * (RATE / 1000) as usize;
    samples.truncate(samples.len().saturating_sub(count(p.tail)));
    samples.drain(..count(p.start).min(samples.len()));
    let len = samples.len();
    let (rise, fall) = (count(p.fade_in), count(p.fade_out));
    if p.volume == 100_000 && (rise, fall) == (0, 0) {
        return;
    }
    for (i, sample) in samples.iter_mut().enumerate() {
        let mut gain = p.volume as f32 / 100_000.;
        if i < rise {
            gain *= i as f32 / rise as f32;
        }
        if len - i < fall {
            gain *= (len - i) as f32 / fall as f32;
        }
        *sample = (f32::from(*sample) * gain) as i16;
    }
}

pub(in super::super) fn mix(sources: &[Sound]) -> Result<Vec<i16>> {
    let mut mixed = Vec::<i16>::new();
    for sound in sources {
        if sound.play.muted || sound.play.volume == 0 {
            continue;
        }
        let mut samples = if sound.bytes.starts_with(b"RIFF") {
            pcm(&sound.bytes)?
        } else {
            compressed(&sound.bytes).context(CompressedAudio)?
        };
        cut(&mut samples, sound);
        mixed.resize(mixed.len().max(samples.len()), 0);
        for (dest, sample) in mixed.iter_mut().zip(samples) {
            *dest = dest.saturating_add(sample);
        }
    }
    Ok(mixed)
}

#[test]
fn wave_chunks_resample_mix_and_reject_truncation() -> Result<()> {
    let input = wav(&[i16::MIN, -1, 0, i16::MAX])?;
    assert_eq!(
        mix(&[input.clone().into(), input.clone().into()])?,
        [i16::MIN, -2, 0, i16::MAX]
    );
    for len in 0..input.len() {
        assert!(pcm(&input[..len]).is_err());
    }
    let mut stereo = input.to_vec();
    stereo[22..24].copy_from_slice(&2u16.to_le_bytes());
    stereo[24..28].copy_from_slice(&8000u32.to_le_bytes());
    stereo[32..34].copy_from_slice(&4u16.to_le_bytes());
    stereo.splice(36..36, *b"JUNK\x01\0\0\0!\0");
    stereo[4..8].copy_from_slice(&54u32.to_le_bytes());
    assert_eq!(pcm(&stereo)?, [-16384, -16384, 16383, 16383]);
    Ok(())
}

#[test]
fn mixing_respects_trim_volume_fades_and_mute() -> Result<()> {
    // One value per millisecond, 1000 to 6000.
    let samples: Vec<i16> = (1..=6)
        .flat_map(|v| vec![v * 1000; (RATE / 1000) as usize])
        .collect();
    let mut sound = Sound::from(wav(&samples)?);
    sound.play.start = 1;
    sound.play.tail = 2;
    sound.play.volume = 50_000;
    let each = |mixed: Vec<i16>| -> Vec<i16> {
        mixed
            .iter()
            .step_by((RATE / 1000) as usize)
            .copied()
            .collect()
    };
    assert_eq!(each(mix(&[sound.clone()])?), [1000, 1500, 2000]);
    sound.play.fade_in = 2;
    sound.play.fade_out = 1;
    assert_eq!(each(mix(&[sound.clone()])?), [0, 750, 2000]);
    sound.play.muted = true;
    assert!(mix(&[sound])?.is_empty());
    Ok(())
}
