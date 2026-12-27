// SPDX-License-Identifier: MPL-2.0
//! Structural checks and bounded output for GIF insertion and screen recording.
use image::codecs::gif::{GifEncoder, Repeat};
use std::{
    cell::RefCell,
    io::{self, Write},
    rc::Rc,
};

pub struct GifInfo {
    pub frames: u64,
    /// Absent means play once. Zero means repeat forever.
    pub repeat: Option<u16>,
}

impl GifInfo {
    /// Check frame bounds and count without decompressing image data.
    /// The image decoder reports a missing loop extension as infinite.
    pub fn read(mut bytes: &[u8]) -> Option<Self> {
        fn palette(bytes: &mut &[u8], flags: u8) -> Option<()> {
            if flags & 128 != 0 {
                bytes.split_off(..(6 << (flags & 7)))?;
            }
            Some(())
        }
        fn block<'a>(bytes: &mut &'a [u8]) -> Option<&'a [u8]> {
            let size = usize::from(*bytes.split_off_first()?);
            bytes.split_off(..size)
        }
        let header = bytes.split_off(..13)?;
        if !matches!(&header[..6], b"GIF87a" | b"GIF89a") {
            return None;
        }
        let word = |b: &[u8]| u16::from_le_bytes([b[0], b[1]]);
        let width = word(&header[6..]);
        let height = word(&header[8..]);
        palette(&mut bytes, header[10])?;
        let mut info = Self {
            frames: 0,
            repeat: None,
        };
        loop {
            match *bytes.split_off_first()? {
                0x3b if info.frames != 0 => return Some(info),
                0x21 => {
                    let label = *bytes.split_off_first()?;
                    if label == 0xff {
                        let app = block(&mut bytes)?;
                        if matches!(app, b"NETSCAPE2.0" | b"ANIMEXTS1.0") {
                            let [1, lo, hi] = block(&mut bytes)? else {
                                return None;
                            };
                            info.repeat = Some(u16::from_le_bytes([*lo, *hi]));
                        }
                    }
                }
                0x2c => {
                    let d = bytes.split_off(..9)?;
                    let w = word(&d[4..]);
                    let h = word(&d[6..]);
                    if w == 0
                        || h == 0
                        || word(d).checked_add(w)? > width
                        || word(&d[2..]).checked_add(h)? > height
                    {
                        return None;
                    }
                    palette(&mut bytes, d[8])?;
                    bytes.split_off_first()?; // LZW code size
                    info.frames += 1;
                }
                _ => return None,
            }
            while !block(&mut bytes)?.is_empty() {}
        }
    }
}

// Reserve one extra byte to detect overflow, including the trailer written
// when the encoder drops. Never allocate the entire unbounded animation.
#[derive(Clone)]
struct Sink {
    bytes: Rc<RefCell<Vec<u8>>>,
    limit: usize,
}
impl Write for Sink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let mut bytes = self.bytes.borrow_mut();
        let room = self.limit.saturating_add(1).saturating_sub(bytes.len());
        bytes.extend_from_slice(&data[..room.min(data.len())]);
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub struct GifFrames {
    encoder: GifEncoder<Sink>,
    sink: Sink,
}
impl GifFrames {
    pub fn new(limit: usize, repeat: Option<u16>) -> image::ImageResult<Self> {
        let sink = Sink {
            bytes: Rc::default(),
            limit,
        };
        let mut encoder = GifEncoder::new_with_speed(sink.clone(), 15);
        if let Some(n) = repeat {
            encoder.set_repeat(if n == 0 {
                Repeat::Infinite
            } else {
                Repeat::Finite(n)
            })?;
        }
        Ok(Self { encoder, sink })
    }
    pub fn push(
        &mut self,
        pixels: image::RgbaImage,
        delay: image::Delay,
    ) -> image::ImageResult<bool> {
        self.encoder
            .encode_frame(image::Frame::from_parts(pixels, 0, 0, delay))?;
        Ok(self.sink.bytes.borrow().len() < self.sink.limit)
    }
    pub fn finish(self) -> Option<Vec<u8>> {
        drop(self.encoder);
        let bytes = self.sink.bytes.take();
        (bytes.len() <= self.sink.limit && bytes.last() == Some(&0x3b)).then_some(bytes)
    }
}
