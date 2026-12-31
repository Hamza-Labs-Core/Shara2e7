// SPDX-License-Identifier: MPL-2.0
//! Device handles live exactly as long as the current recording or slide.
use super::super::mp4::RATE;
use super::{Input, MAX_RECORDING_BYTES, mix};
use anyhow::Result;
use std::sync::{Arc, Mutex};

#[cfg(windows)]
#[path = "device/windows.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "device/macos.rs"]
mod system;
#[cfg(not(any(windows, target_os = "macos")))]
#[path = "device/alsa.rs"]
mod system;

pub(super) use system::Microphone;
pub(in super::super) use system::Playback;
pub(in super::super) fn play(sources: &[shara2e7_core::Sound]) -> Result<Playback> {
    Playback::new(mix(sources)?)
}
/// Samples that are mixed already.
pub(in super::super) fn speak(samples: Vec<i16>) -> Result<Playback> {
    Playback::new(samples)
}

type Shared = Arc<Mutex<Input>>;

fn append(input: &Mutex<Input>, samples: &[i16]) {
    if let Ok(mut input) = input.lock()
        && !input.paused
        && !input.failed
    {
        if input.samples.len() + samples.len() > MAX_RECORDING_BYTES / 2 {
            input.failed = true;
        } else {
            input.samples.extend_from_slice(samples);
        }
    }
}

fn failed(input: &Mutex<Input>) {
    if let Ok(mut input) = input.lock() {
        input.failed = true;
    }
}
