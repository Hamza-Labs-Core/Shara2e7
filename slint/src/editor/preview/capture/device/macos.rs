// SPDX-License-Identifier: MPL-2.0
//! Audio Toolbox delivers signed, packed PCM at the narration sample rate.
use super::{RATE, Result, Shared, append, failed};
use anyhow::{Context, ensure};
use std::{
    ffi::c_void,
    ptr::{NonNull, null, null_mut},
};

type Queue = *mut c_void;
#[repr(C)]
struct Format {
    rate: f64,
    id: u32,
    flags: u32,
    packet_bytes: u32,
    packet_frames: u32,
    frame_bytes: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}
// The prefix of AudioQueueBuffer shared between input and output queues.
#[repr(C)]
struct Buffer {
    capacity: u32,
    data: *mut i16,
    size: u32,
}
const INPUT_BYTES: u32 = 640;

impl Buffer {
    // Audio Toolbox reports lengths in bytes, while the PCM pointers and
    // sample counts below are for signed 16-bit values.
    fn pcm(&self, bytes: u32) -> Option<NonNull<i16>> {
        let data = NonNull::new(self.data)?;
        (data.is_aligned() && bytes <= self.capacity && bytes.is_multiple_of(2)).then_some(data)
    }
}

const PCM: Format = Format {
    rate: RATE as f64,
    id: u32::from_be_bytes(*b"lpcm"),
    flags: 12,
    packet_bytes: 2,
    packet_frames: 1,
    frame_bytes: 2,
    channels: 1,
    bits: 16,
    reserved: 0,
};

type InputCallback =
    unsafe extern "C" fn(*mut c_void, Queue, *mut Buffer, *const c_void, u32, *const c_void);
type OutputCallback = unsafe extern "C" fn(*mut c_void, Queue, *mut Buffer);

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioQueueNewInput(
        format: *const Format,
        callback: InputCallback,
        user: *mut c_void,
        run: *const c_void,
        mode: *const c_void,
        flags: u32,
        queue: *mut Queue,
    ) -> i32;
    fn AudioQueueNewOutput(
        format: *const Format,
        callback: OutputCallback,
        user: *mut c_void,
        run: *const c_void,
        mode: *const c_void,
        flags: u32,
        queue: *mut Queue,
    ) -> i32;
    fn AudioQueueAllocateBuffer(queue: Queue, size: u32, buffer: *mut *mut Buffer) -> i32;
    fn AudioQueueEnqueueBuffer(
        queue: Queue,
        buffer: *mut Buffer,
        n: u32,
        packets: *const c_void,
    ) -> i32;
    fn AudioQueueStart(queue: Queue, when: *const c_void) -> i32;
    fn AudioQueueDispose(queue: Queue, immediate: u8) -> i32;
}

struct Device(Queue);
impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: dispose synchronously before releasing the callback state.
        unsafe {
            AudioQueueDispose(self.0, 1);
        }
    }
}

unsafe extern "C" fn received(
    user: *mut c_void,
    queue: Queue,
    buffer: *mut Buffer,
    _: *const c_void,
    _: u32,
    _: *const c_void,
) {
    // SAFETY: the callback owns the buffer until it is re-enqueued. The
    // recording holds a live Arc to the mutex through queue disposal.
    unsafe {
        let Some(input) = user.cast::<std::sync::Mutex<super::Input>>().as_ref() else {
            return;
        };
        let Some(buf) = buffer.as_ref() else {
            return failed(input);
        };
        if queue.is_null() || buf.size > INPUT_BYTES {
            return failed(input);
        }
        let Some(data) = buf.pcm(buf.size) else {
            return failed(input);
        };
        append(
            input,
            std::slice::from_raw_parts(data.as_ptr(), buf.size as usize / 2),
        );
        if AudioQueueEnqueueBuffer(queue, buffer, 0, null()) != 0 {
            failed(input);
        }
    }
}

pub struct Microphone {
    _queue: Device,
    _input: Shared,
}
impl Microphone {
    pub(in super::super) fn start(input: Shared) -> Result<Self> {
        let mut queue = null_mut();
        let user = std::sync::Arc::as_ptr(&input).cast_mut().cast();
        // SAFETY: the format is an AudioStreamBasicDescription. Audio
        // Toolbox allocates and releases all queued PCM buffers.
        unsafe {
            ensure!(
                AudioQueueNewInput(&PCM, received, user, null(), null(), 0, &mut queue) == 0
                    && !queue.is_null(),
                "no microphone"
            );
            let mic = Self {
                _queue: Device(queue),
                _input: input,
            };
            for _ in 0..4 {
                let mut buffer = null_mut();
                ensure!(
                    AudioQueueAllocateBuffer(queue, INPUT_BYTES, &mut buffer) == 0,
                    "microphone buffer"
                );
                let buf = buffer.as_ref().context("missing microphone buffer")?;
                ensure!(buf.pcm(INPUT_BYTES).is_some(), "invalid microphone buffer");
                ensure!(
                    AudioQueueEnqueueBuffer(queue, buffer, 0, null()) == 0,
                    "cannot queue microphone buffer"
                );
            }
            ensure!(
                AudioQueueStart(queue, null()) == 0,
                "cannot start microphone"
            );
            Ok(mic)
        }
    }
}

unsafe extern "C" fn played(_: *mut c_void, _: Queue, _: *mut Buffer) {}

pub struct Playback {
    _queue: Device,
}
impl Playback {
    pub(super) fn new(samples: Vec<i16>) -> Result<Self> {
        let mut queue = null_mut();
        let bytes = u32::try_from(std::mem::size_of_val(samples.as_slice()))?;
        ensure!(bytes > 0, "empty audio");
        // SAFETY: copy into a queue-owned buffer of the exact sample size
        // before starting asynchronous playback.
        unsafe {
            ensure!(
                AudioQueueNewOutput(&PCM, played, null_mut(), null(), null(), 0, &mut queue) == 0
                    && !queue.is_null(),
                "no speaker"
            );
            let speaker = Self {
                _queue: Device(queue),
            };
            let mut buffer = null_mut();
            ensure!(
                AudioQueueAllocateBuffer(queue, bytes, &mut buffer) == 0,
                "speaker buffer"
            );
            let buf = buffer.as_mut().context("missing speaker buffer")?;
            let data = buf.pcm(bytes).context("invalid speaker buffer")?;
            std::ptr::copy_nonoverlapping(samples.as_ptr(), data.as_ptr(), samples.len());
            buf.size = bytes;
            ensure!(
                AudioQueueEnqueueBuffer(queue, buffer, 0, null()) == 0
                    && AudioQueueStart(queue, null()) == 0,
                "cannot play narration"
            );
            Ok(speaker)
        }
    }
}

#[test]
fn pcm_requires_storage_and_whole_samples_within_capacity() {
    let mut samples = [0i16; 2];
    let mut buf = Buffer {
        capacity: 4,
        data: null_mut(),
        size: 0,
    };
    assert!(buf.pcm(0).is_none());
    assert!(buf.pcm(4).is_none());
    buf.data = samples.as_mut_ptr();
    assert!(buf.pcm(4).is_some());
    assert!(buf.pcm(3).is_none());
    assert!(buf.pcm(6).is_none());
    buf.data = samples.as_mut_ptr().cast::<u8>().wrapping_add(1).cast();
    assert!(buf.pcm(2).is_none());
}
