// SPDX-License-Identifier: MPL-2.0
//! Use the default ALSA PCM devices. No linking against distribution libraries.
use super::{RATE, Result, Shared, append, failed};
use anyhow::Context;
use std::{
    io::{Read, Write},
    process::{Child, Command, Stdio},
};

pub struct Microphone(Child);
pub struct Playback(Child);

fn device(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.args([
        "-q",
        "-t",
        "raw",
        "-f",
        "S16_LE",
        "-c",
        "1",
        "-r",
        &RATE.to_string(),
    ])
    .stderr(Stdio::null());
    cmd
}

impl Microphone {
    pub(in super::super) fn start(input: Shared) -> Result<Self> {
        let mut mic = Self(
            device("arecord")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let mut pipe = mic.0.stdout.take().context("missing capture pipe")?;
        std::thread::spawn(move || {
            let mut bytes = [0; 640];
            while pipe.read_exact(&mut bytes).is_ok() {
                let frames: [i16; 320] =
                    std::array::from_fn(|i| i16::from_le_bytes([bytes[2 * i], bytes[2 * i + 1]]));
                append(&input, &frames);
            }
            failed(&input);
        });
        Ok(mic)
    }
}

impl Playback {
    pub(super) fn new(samples: Vec<i16>) -> Result<Self> {
        let mut speaker = Self(
            device("aplay")
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn()?,
        );
        let mut pipe = speaker.0.stdin.take().context("missing speaker pipe")?;
        std::thread::spawn(move || {
            for chunk in samples.chunks(4096) {
                let bytes: Vec<_> = chunk.iter().flat_map(|s| s.to_le_bytes()).collect();
                if pipe.write_all(&bytes).is_err() {
                    break;
                }
            }
        });
        Ok(speaker)
    }
}

fn stop(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}
impl Drop for Microphone {
    fn drop(&mut self) {
        stop(&mut self.0);
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        stop(&mut self.0);
    }
}
