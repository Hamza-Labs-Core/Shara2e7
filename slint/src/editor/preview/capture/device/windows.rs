// SPDX-License-Identifier: MPL-2.0
//! WinMM, using the default input device. Only the worker owns queued buffers.
use super::super::wav;
use super::{RATE, Result, Shared, append, failed};
use anyhow::ensure;
use std::{
    ffi::c_void,
    ptr::{NonNull, null_mut},
    sync::{Arc, mpsc},
    thread,
};

type Handle = *mut c_void;
#[repr(C)]
struct Format {
    tag: u16,
    channels: u16,
    rate: u32,
    bytes_per_second: u32,
    align: u16,
    bits: u16,
    extra: u16,
}
#[repr(C)]
struct Header {
    data: *mut i16,
    size: u32,
    recorded: u32,
    user: usize,
    flags: u32,
    loops: u32,
    next: *mut Header,
    reserved: usize,
}

#[link(name = "winmm")]
unsafe extern "system" {
    fn waveInOpen(
        h: *mut Handle,
        id: u32,
        format: *const Format,
        event: usize,
        context: usize,
        flags: u32,
    ) -> u32;
    fn waveInPrepareHeader(h: Handle, header: *mut Header, len: u32) -> u32;
    fn waveInUnprepareHeader(h: Handle, header: *mut Header, len: u32) -> u32;
    fn waveInAddBuffer(h: Handle, header: *mut Header, len: u32) -> u32;
    fn waveInStart(h: Handle) -> u32;
    fn waveInReset(h: Handle) -> u32;
    fn waveInClose(h: Handle) -> u32;
    fn PlaySoundW(data: *const u8, module: Handle, flags: u32) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(attributes: Handle, manual: i32, initial: i32, name: *const u16) -> Handle;
    fn WaitForSingleObject(event: Handle, ms: u32) -> u32;
    fn CloseHandle(h: Handle) -> i32;
}

pub struct Microphone {
    stop: mpsc::Sender<()>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Microphone {
    pub(in super::super) fn start(input: Shared) -> Result<Self> {
        let (stop, quit) = mpsc::channel();
        let (start, ready) = mpsc::channel();
        let worker = thread::spawn(move || {
            if capture(&input, quit, start).is_err() {
                failed(&input);
            }
        });
        let mic = Self {
            stop,
            worker: Some(worker),
        };
        ready.recv()?;
        Ok(mic)
    }
}
impl Drop for Microphone {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn capture(input: &Shared, quit: mpsc::Receiver<()>, start: mpsc::Sender<()>) -> Result<()> {
    const LEN: u32 = size_of::<Header>() as u32;
    const DONE: u32 = 1;
    const CALLBACK_EVENT: u32 = 0x50000;
    let format = Format {
        tag: 1,
        channels: 1,
        rate: RATE,
        bytes_per_second: RATE * 2,
        align: 2,
        bits: 16,
        extra: 0,
    };
    let mut h = null_mut();
    // SAFETY: an unnamed auto-reset event and a WAVEFORMATEX for PCM. The
    // event remains valid until waveInClose has finished using it.
    let event = unsafe { CreateEventW(null_mut(), 0, 0, std::ptr::null()) };
    ensure!(!event.is_null(), "cannot create microphone event");
    let status =
        unsafe { waveInOpen(&mut h, u32::MAX, &format, event as usize, 0, CALLBACK_EVENT) };
    if status != 0 || h.is_null() {
        unsafe {
            CloseHandle(event);
        }
        anyhow::bail!("cannot open microphone");
    }
    let mut data = [[0i16; 320]; 4];
    let buffers = data.each_mut().map(NonNull::from);
    let mut headers: [Header; 4] = std::array::from_fn(|i| Header {
        data: buffers[i].cast::<i16>().as_ptr(),
        size: 640,
        recorded: 0,
        user: 0,
        flags: 0,
        loops: 0,
        next: null_mut(),
        reserved: 0,
    });
    let mut prepared = 0;
    let slots = headers.each_mut().map(NonNull::from);
    // SAFETY: headers and their storage stay at fixed addresses on this
    // thread. The driver owns each buffer between enqueue and WHDR_DONE.
    // Reset returns every queued buffer before releasing any storage.
    let result = (|| unsafe {
        for header in &slots {
            ensure!(
                waveInPrepareHeader(h, header.as_ptr(), LEN) == 0,
                "microphone format"
            );
            prepared += 1;
            ensure!(
                waveInAddBuffer(h, header.as_ptr(), LEN) == 0,
                "microphone buffer"
            );
        }
        ensure!(waveInStart(h) == 0, "cannot start microphone");
        start.send(())?;
        let mut index = 0;
        while matches!(quit.try_recv(), Err(mpsc::TryRecvError::Empty)) {
            match WaitForSingleObject(event, 50) {
                0 => {}
                258 => continue,
                _ => anyhow::bail!("microphone unavailable"),
            }
            loop {
                let header = slots[index];
                // Only read the volatile completion flag while WinMM owns the
                // header. Borrow the original storage once it is returned.
                if (&raw const (*header.as_ptr()).flags).read_volatile() & DONE == 0 {
                    break;
                }
                let done = header.as_ref();
                let samples = buffers[index].as_ref();
                ensure!(
                    std::ptr::eq(done.data, samples.as_ptr())
                        && done.size as usize == std::mem::size_of_val(samples)
                        && done.recorded <= done.size
                        && done.recorded.is_multiple_of(2),
                    "invalid microphone buffer"
                );
                append(input, &samples[..done.recorded as usize / 2]);
                ensure!(
                    waveInAddBuffer(h, header.as_ptr(), LEN) == 0,
                    "microphone stopped"
                );
                index = (index + 1) % slots.len();
            }
        }
        Ok(())
    })();
    unsafe {
        waveInReset(h);
        for header in &slots[..prepared] {
            waveInUnprepareHeader(h, header.as_ptr(), LEN);
        }
        waveInClose(h);
        CloseHandle(event);
    }
    result
}

pub struct Playback {
    _wave: Arc<[u8]>,
}
impl Playback {
    pub(super) fn new(samples: Vec<i16>) -> Result<Self> {
        let wave = wav(&samples)?;
        // SAFETY: SND_MEMORY | SND_ASYNC | SND_NODEFAULT. Hold the bytes
        // until playback is stopped, including when a slide is skipped.
        ensure!(
            unsafe { PlaySoundW(wave.as_ptr(), null_mut(), 7) } != 0,
            "no speaker"
        );
        Ok(Self { _wave: wave })
    }
}
impl Drop for Playback {
    fn drop(&mut self) {
        unsafe {
            PlaySoundW(std::ptr::null(), null_mut(), 0);
        }
    }
}
