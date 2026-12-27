// SPDX-License-Identifier: MPL-2.0
//! ISO BMFF with independent JPEG samples and optional mono PCM. One chunk
//! per video sample or slide of audio, with explicit durations for stills.
use crate::Buffer;
use anyhow::{Result, ensure};
use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};
use std::io::{Seek, SeekFrom, Write};

pub(super) const RATE: u32 = 16_000;
const MATRIX: [u32; 9] = [65536, 0, 0, 0, 65536, 0, 0, 0, 1 << 30];

#[derive(Default)]
struct Boxes(Vec<u8>);
impl Boxes {
    fn atom(&mut self, name: &[u8; 4], f: impl FnOnce(&mut Self)) {
        let start = self.0.len();
        self.words(&[0]);
        self.0.extend_from_slice(name);
        f(self);
        let len = (self.0.len() - start) as u32;
        self.0[start..start + 4].copy_from_slice(&len.to_be_bytes());
    }
    fn words(&mut self, v: &[u32]) {
        self.0.extend(v.iter().flat_map(|n| n.to_be_bytes()));
    }
    fn track(&mut self, size: Option<(u32, u32)>, chunks: &[Chunk], ms: u32) {
        let video = size.is_some();
        let (w, h) = size.unwrap_or_default();
        let rate = if video { 1000 } else { RATE };
        self.atom(b"trak", |b| {
            b.atom(b"tkhd", |b| {
                b.words(&[
                    7,
                    0,
                    0,
                    if video { 1 } else { 2 },
                    0,
                    ms,
                    0,
                    0,
                    0,
                    if video { 0 } else { 0x01000000 },
                ]);
                b.words(&MATRIX);
                b.words(&[w << 16, h << 16]);
            });
            b.atom(b"mdia", |b| {
                b.atom(b"mdhd", |b| {
                    b.words(&[0, 0, 0, rate, ms * (rate / 1000), 0x55c40000])
                });
                b.atom(b"hdlr", |b| {
                    b.words(&[0, 0]);
                    b.0.extend_from_slice(if video { b"vide" } else { b"soun" });
                    b.words(&[0; 3]);
                    b.0.push(0);
                });
                b.atom(b"minf", |b| {
                    if video {
                        b.atom(b"vmhd", |b| b.words(&[1, 0, 0]));
                    } else {
                        b.atom(b"smhd", |b| b.words(&[0, 0]));
                    }
                    b.atom(b"dinf", |b| {
                        b.atom(b"dref", |b| {
                            b.words(&[0, 1]);
                            b.atom(b"url ", |b| b.words(&[1]));
                        })
                    });
                    b.atom(b"stbl", |b| {
                        b.atom(b"stsd", |b| {
                            b.words(&[0, 1]);
                            if video {
                                b.atom(b"jpeg", |b| {
                                    b.words(&[
                                        0,
                                        1,
                                        0,
                                        0,
                                        0,
                                        0,
                                        (w << 16) | h,
                                        72 << 16,
                                        72 << 16,
                                        0,
                                    ]);
                                    b.0.extend([0, 1]);
                                    b.0.extend([0; 32]);
                                    b.words(&[0x0018ffff]);
                                });
                            } else {
                                b.atom(b"sowt", |b| {
                                    b.words(&[0, 1, 0, 0, 0x00010010, 0, RATE << 16])
                                });
                            }
                        });
                        let count = chunks.len() as u32;
                        let samples = if video { count } else { ms * (RATE / 1000) };
                        b.atom(b"stts", |b| {
                            if video {
                                b.words(&[0, count]);
                                for c in chunks {
                                    b.words(&[1, c.ms]);
                                }
                            } else {
                                b.words(&[0, 1, samples, 1]);
                            }
                        });
                        b.atom(b"stsc", |b| {
                            if video {
                                b.words(&[0, 1, 1, 1, 1]);
                            } else {
                                b.words(&[0, count]);
                                for (i, c) in chunks.iter().enumerate() {
                                    b.words(&[i as u32 + 1, c.bytes / 2, 1]);
                                }
                            }
                        });
                        b.atom(b"stsz", |b| {
                            b.words(&[0, if video { 0 } else { 2 }, samples]);
                            if video {
                                for c in chunks {
                                    b.words(&[c.bytes]);
                                }
                            }
                        });
                        b.atom(b"stco", |b| {
                            b.words(&[0, count]);
                            for c in chunks {
                                b.words(&[c.offset]);
                            }
                        });
                    });
                });
            });
        });
    }
}

struct Chunk {
    offset: u32,
    bytes: u32,
    ms: u32,
}

pub(super) struct Movie<W> {
    out: W,
    mdat: u32,
    size: (u32, u32),
    frames: Vec<Chunk>,
    audio: Vec<Chunk>,
    duration: u32,
}
impl<W: Write + Seek> Movie<W> {
    pub(super) fn new(mut out: W, size: (u32, u32)) -> Result<Self> {
        let mut header = Boxes::default();
        header.atom(b"ftyp", |b| b.0.extend(b"isom\0\0\x02\0isomiso2mp42qt  "));
        let mdat = header.0.len() as u32;
        header.atom(b"mdat", |_| {});
        out.write_all(&header.0)?;
        Ok(Self {
            out,
            mdat,
            size,
            frames: vec![],
            audio: vec![],
            duration: 0,
        })
    }
    fn chunk(&mut self, data: &[u8], ms: u32) -> Result<Chunk> {
        let offset = self.out.stream_position()?;
        ensure!(
            offset + data.len() as u64 <= u64::from(u32::MAX),
            "movie exceeds 4 GiB"
        );
        self.out.write_all(data)?;
        Ok(Chunk {
            offset: offset as u32,
            bytes: data.len() as u32,
            ms,
        })
    }
    pub(super) fn frame(&mut self, frame: &Buffer, ms: u32) -> Result<()> {
        ensure!(
            self.size == (frame.width(), frame.height()) && ms > 0,
            "invalid frame"
        );
        let rgb: Vec<_> = frame
            .as_bytes()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[r, g, b, a]| [r, g, b].map(|v| v.saturating_add(255 - a)))
            .collect();
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 88).encode(
            &rgb,
            self.size.0,
            self.size.1,
            ExtendedColorType::Rgb8,
        )?;
        let chunk = self.chunk(&jpeg, ms)?;
        self.frames.push(chunk);
        self.duration += ms;
        Ok(())
    }
    pub(super) fn sound(&mut self, pcm: &[i16], ms: u32) -> Result<()> {
        ensure!(
            pcm.len() == (ms * (RATE / 1000)) as usize,
            "invalid audio duration"
        );
        let data: Vec<_> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
        let chunk = self.chunk(&data, ms)?;
        self.audio.push(chunk);
        Ok(())
    }
    pub(super) fn finish(mut self) -> Result<()> {
        let len = u32::try_from(self.out.stream_position()?)? - self.mdat;
        self.out.seek(SeekFrom::Start(self.mdat.into()))?;
        self.out.write_all(&len.to_be_bytes())?;
        self.out.seek(SeekFrom::End(0))?;
        let mut end = Boxes::default();
        end.atom(b"moov", |b| {
            b.atom(b"mvhd", |b| {
                b.words(&[0, 0, 0, 1000, self.duration, 65536, 0x01000000, 0, 0]);
                b.words(&MATRIX);
                b.words(&[0, 0, 0, 0, 0, 0, 3]);
            });
            b.track(Some(self.size), &self.frames, self.duration);
            if !self.audio.is_empty() {
                b.track(None, &self.audio, self.duration);
            }
        });
        self.out.write_all(&end.0)?;
        self.out.flush()?;
        Ok(())
    }
}
