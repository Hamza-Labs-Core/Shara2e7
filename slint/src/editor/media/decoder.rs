// SPDX-License-Identifier: MPL-2.0
//! A private seekable file for the embedded bytes. Neither a file name from
//! the package nor a user-supplied URL is passed to a player. Force a single
//! demuxer, disallow playlists and network protocols, and bound the frame queue.
//!
//! Without these programs a clip still goes into a presentation, and shows there:
//! the length and the shape are in its header, GIF and WAV need no other program,
//! and a film keeps its poster while its captions run.
use super::*;
use crate::editor::preview::Voice;
use shara2e7_core::{
    diagnostics::{ClipStep, Event},
    edit::media::ClipInfo,
};
use std::{
    cell::OnceCell,
    io::{Read, Write},
    process::{Child, Command as Process, Stdio},
    sync::mpsc::{self, Receiver, TryRecvError},
};
use tempfile::TempPath;

const WIDTH: u32 = 640;
const HEIGHT: u32 = 360;
const FRAME: usize = (WIDTH * HEIGHT * 4) as usize;
const SCALE: &str =
    "scale=640:360:force_original_aspect_ratio=decrease,pad=640:360:(ow-iw)/2:(oh-ih)/2";

fn command(program: &str, clip: &Clip) -> Process {
    let mut cmd = Process::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let format = match clip.extension {
        "mp4" | "m4a" => "mov",
        "webm" => "matroska",
        other => other,
    };
    cmd.stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::null())
        .args(["-v", "error", "-protocol_whitelist", "file", "-f", format]);
    cmd
}

// Wait for short operations without letting a damaged file block indefinitely.
fn output(cmd: &mut Process, limit: usize) -> Result<Vec<u8>> {
    let mut child = Job(cmd.stdout(Stdio::piped()).spawn()?);
    let pipe = child.0.stdout.take().context("missing pipe")?;
    let (send, read) = mpsc::channel();
    std::thread::spawn(move || {
        let mut data = vec![];
        if pipe.take(limit as u64 + 1).read_to_end(&mut data).is_ok() {
            let _ = send.send(data);
        }
    });
    let data = read.recv_timeout(Duration::from_secs(5))?;
    ensure!(
        data.len() <= limit && !data.is_empty(),
        "invalid decoder output"
    );
    Ok(data)
}

/// The first picture of a GIF that is too large to hold as a whole.
fn first_frame(clip: &Clip) -> Result<Picture> {
    use ::image::{AnimationDecoder, ImageDecoder, codecs::gif::GifDecoder};
    let gif = GifDecoder::new(std::io::Cursor::new(clip.bytes.as_ref()))?;
    let (w, h) = gif.dimensions();
    ensure!(
        u64::from(w) * u64::from(h) * 4 <= 64 * 1024 * 1024,
        "large animation"
    );
    let frame = gif.into_frames().next().context("no GIF frames")??;
    let frame = frame.into_buffer();
    Ok(Picture::from_rgba(
        frame.width() as usize,
        frame.height() as usize,
        frame.into_raw(),
    )?)
}

struct Animation {
    frames: Vec<(u32, ::image::RgbaImage)>,
}

impl Animation {
    fn read(clip: &Clip) -> Result<Source> {
        use ::image::{AnimationDecoder, ImageDecoder, codecs::gif::GifDecoder};
        let gif = GifDecoder::new(std::io::Cursor::new(clip.bytes.as_ref()))?;
        let (w, h) = gif.dimensions();
        let size = u64::from(w) * u64::from(h) * 4;
        ensure!(size > 0 && size <= 16 * 1024 * 1024, "large animation");
        let mut frames = vec![];
        let mut duration = 0u32;
        for frame in gif.into_frames() {
            ensure!(
                frames.len() < 2048 && (frames.len() as u64 + 1) * size <= 48 * 1024 * 1024,
                "stream larger GIFs"
            );
            let frame = frame?;
            let (ms, den) = frame.delay().numer_denom_ms();
            duration = duration
                .checked_add((ms / den.max(1)).max(10))
                .context("animation duration")?;
            frames.push((duration, frame.into_buffer()));
        }
        ensure!(!frames.is_empty(), "no GIF frames");
        Ok(Source {
            input: Input::Animation(Arc::new(Self { frames })),
            duration,
            info: ClipInfo {
                duration,
                width: w,
                height: h,
                video: true,
                audio: false,
            },
        })
    }
    fn at(&self, at: u32) -> &::image::RgbaImage {
        let i = self.frames.partition_point(|(end, _)| *end <= at);
        &self.frames[i.min(self.frames.len() - 1)].1
    }
}

/// The clip for another program. It is written when one first needs it.
struct Held {
    bytes: Arc<[u8]>,
    path: OnceCell<TempPath>,
}

impl Held {
    fn path(&self) -> Result<&Path> {
        if self.path.get().is_none() {
            let mut file = tempfile::NamedTempFile::new()?;
            file.write_all(&self.bytes)?;
            let _ = self.path.set(file.into_temp_path());
        }
        Ok(self.path.get().context("clip file")?)
    }
}

enum Input {
    Animation(Arc<Animation>),
    File(Held),
}

/// What of a clip that plays nobody sees or hears, for lack of a program.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Missing {
    pub picture: bool,
    pub sound: bool,
}

/// Only the kind of clip and what is missing. Never its name or a path.
fn without(clip: &Clip, step: ClipStep) {
    let kind = clip.extension;
    Event::ClipFallback { kind, step }.record();
}

/// The length and the streams as ffprobe sees them, for a kind of clip or a file
/// whose header does not tell.
fn probe(clip: &Clip, held: &Held) -> Result<ClipInfo> {
    let bytes = output(
        command("ffprobe", clip)
            .args([
                "-show_entries",
                "stream=codec_type:format=duration",
                "-of",
                "default=nw=1",
            ])
            .arg(held.path()?),
        8192,
    )
    .inspect_err(|_| without(clip, ClipStep::Probe))?;
    let info = std::str::from_utf8(&bytes)?;
    let duration = info
        .lines()
        .find_map(|l| l.strip_prefix("duration=")?.parse::<f64>().ok())
        .context("unknown duration")?;
    ensure!(duration > 0. && duration <= 86400., "duration out of range");
    let has = |kind: &str| info.lines().any(|s| s == kind);
    let (audio, video) = (has("codec_type=audio"), has("codec_type=video"));
    ensure!(if clip.audio() { audio } else { video }, "missing stream");
    Ok(ClipInfo {
        duration: (duration * 1000.).round() as u32,
        audio,
        video,
        ..Default::default()
    })
}

pub(super) struct Source {
    input: Input,
    pub duration: u32,
    pub info: ClipInfo,
}

impl Source {
    pub fn open(clip: &Clip) -> Result<Self> {
        if clip.extension == "gif"
            && let Ok(source) = Animation::read(clip)
        {
            return Ok(source);
        }
        let held = Held {
            bytes: clip.bytes.clone(),
            path: OnceCell::new(),
        };
        let native = clip.inspect();
        tracing::debug!(
            kind = clip.extension,
            bytes = clip.bytes.len(),
            native = native.is_ok(),
            "clip header"
        );
        let info = match native {
            Ok(info) => info,
            Err(_) => probe(clip, &held)?,
        };
        Ok(Self {
            input: Input::File(held),
            duration: info.duration,
            info,
        })
    }
    /// The picture for the slide. It never keeps a clip out of a presentation:
    /// what can't be decoded here gets a card with a play mark.
    pub fn poster(&self, clip: &Clip, at: u32) -> Result<Picture> {
        self.still(clip, at)
            .or_else(|_| {
                without(clip, ClipStep::Poster);
                ensure!(clip.extension == "gif", "no frame");
                first_frame(clip)
            })
            .or_else(|_| clip.poster(&self.info))
    }
    /// The picture at `at`, if it can be decoded.
    pub fn still(&self, clip: &Clip, at: u32) -> Result<Picture> {
        if clip.audio() {
            return clip.icon();
        }
        let path = match &self.input {
            Input::Animation(gif) => {
                let frame = gif.at(at);
                return Ok(Picture::from_rgba(
                    frame.width() as usize,
                    frame.height() as usize,
                    frame.as_raw().clone(),
                )?);
            }
            Input::File(held) => held.path()?,
        };
        let bytes = output(
            command("ffmpeg", clip)
                .args(["-nostdin", "-ss", &seconds(at), "-i"])
                .arg(path)
                .args([
                    "-an",
                    "-frames:v",
                    "1",
                    "-vf",
                    SCALE,
                    "-pix_fmt",
                    "rgba",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ]),
            FRAME,
        )?;
        Ok(Picture::from_rgba(WIDTH as usize, HEIGHT as usize, bytes)?)
    }
    pub fn play(&self, clip: &Clip, at: u32, volume: u32) -> Result<Stream> {
        let p = &clip.play;
        let range = p.range(self.duration)?;
        ensure!(range.contains(&at), "seek outside clip");
        let held = match &self.input {
            Input::Animation(gif) => {
                return Ok(Stream {
                    animation: Some((gif.clone(), at)),
                    ..Default::default()
                });
            }
            Input::File(held) => held,
        };
        let length = seconds(range.end - at);
        let offset = seconds(at);
        let mut stream = Stream {
            kind: clip.extension,
            length: range.end - at,
            only_sound: clip.audio(),
            ..Default::default()
        };
        if !clip.audio() {
            let video = command("ffmpeg", clip)
                .args(["-nostdin", "-ss", &offset, "-i"])
                .arg(held.path()?)
                .args([
                    "-t",
                    &length,
                    "-an",
                    "-vf",
                    &format!("fps=20,{SCALE}"),
                    "-pix_fmt",
                    "rgba",
                    "-f",
                    "rawvideo",
                    "pipe:1",
                ])
                .stdout(Stdio::piped())
                .spawn();
            if let Ok(video) = video {
                let mut video = Job(video);
                let mut pipe = video.0.stdout.take().context("frames")?;
                let (send, read) = mpsc::sync_channel(2);
                std::thread::spawn(move || {
                    loop {
                        let mut frame = vec![0; FRAME];
                        if pipe.read_exact(&mut frame).is_err() || send.send(frame).is_err() {
                            break;
                        }
                    }
                });
                stream.frames = Some(read);
                stream.picture = Some(video);
            } else {
                without(clip, ClipStep::Picture);
                stream.missing.picture = true;
            }
        }
        if !self.info.audio || volume == 0 {
            return Ok(stream);
        }
        // This app plays that kind itself. Another program is for one it can't read, or
        // when it finds no loudspeaker.
        let native = || Voice::speak(clip, at, volume);
        let program = || {
            let filter = audio_filter(p, at, range.end, volume);
            let player = command("ffplay", clip)
                .args([
                    "-nostats",
                    "-nodisp",
                    "-vn",
                    "-autoexit",
                    "-ss",
                    &offset,
                    "-t",
                    &length,
                    "-af",
                    &filter,
                ])
                .arg(held.path().ok()?)
                .spawn();
            player.ok().map(Job)
        };
        (stream.voice, stream.sound) = sound(clip.extension == "wav", native, program);
        if !stream.sounds() {
            without(clip, ClipStep::Sound);
            // A sound nobody hears is no playback.
            ensure!(!clip.audio(), "no local player");
            stream.missing.sound = true;
        }
        Ok(stream)
    }
}

/// The voice of this app for a clip that it can read, and else another program.
fn sound<V, J>(
    readable: bool,
    native: impl FnOnce() -> Result<V>,
    program: impl FnOnce() -> Option<J>,
) -> (Option<V>, Option<J>) {
    match readable.then(native) {
        Some(Ok(voice)) => (Some(voice), None),
        _ => (None, program()),
    }
}
fn seconds(ms: u32) -> String {
    format!("{:.3}", f64::from(ms) / 1000.)
}

fn audio_filter(p: &Play, at: u32, end: u32, volume: u32) -> String {
    // Use clip time for both ramps, including a seek partway through one.
    let mut gain = (f64::from(volume) / 100000.).to_string();
    if p.fade_in > 0 {
        gain.push_str(&format!(
            "*min(1,(t+{})/{})",
            seconds(at - p.start),
            seconds(p.fade_in)
        ));
    }
    if p.fade_out > 0 {
        gain.push_str(&format!(
            "*max(0,min(1,({}-t)/{}))",
            seconds(end - at),
            seconds(p.fade_out)
        ));
    }
    format!("asetpts=PTS-STARTPTS,volume='{gain}':eval=frame")
}

struct Job(Child);
impl Drop for Job {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Default)]
pub(super) struct Stream {
    animation: Option<(Arc<Animation>, u32)>,
    kind: &'static str,
    /// How long it goes on, if nothing stops it.
    length: u32,
    only_sound: bool,
    /// The programs that decode it.
    picture: Option<Job>,
    sound: Option<Job>,
    voice: Option<Voice>,
    pub missing: Missing,
    frames: Option<Receiver<Vec<u8>>>,
    /// No more of them come.
    dry: bool,
    frame: u32,
}
impl Stream {
    pub fn next(&mut self, elapsed: u32) -> Option<Image> {
        if let Some((gif, offset)) = &self.animation {
            let at = offset.saturating_add(elapsed);
            let index = gif.frames.partition_point(|(end, _)| *end <= at) as u32 + 1;
            if self.frame == index {
                return None;
            }
            self.frame = index;
            let image = gif.at(at);
            return Some(Image::from_rgba8(
                slint::SharedPixelBuffer::clone_from_slice(
                    image.as_raw(),
                    image.width(),
                    image.height(),
                ),
            ));
        }
        let frames = self.frames.as_ref()?;
        let mut latest = None;
        while self.frame <= elapsed / 50 {
            match frames.try_recv() {
                Ok(frame) => {
                    self.frame += 1;
                    latest = Some(frame);
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.dry = true;
                    break;
                }
            }
        }
        latest.map(|frame| {
            Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
                &frame, WIDTH, HEIGHT,
            ))
        })
    }

    /// What stopped by itself since the last time, with an error or long before the end. A
    /// damaged file does that to a program that is there. A film whose sound is shorter is no
    /// such one.
    pub fn lost(&mut self, elapsed: u32) -> Missing {
        let ended = |job: &mut Option<Job>| {
            let status = job.as_mut()?.0.try_wait().ok()??;
            *job = None;
            Some(status.success())
        };
        let mut lost = Missing::default();
        if self.dry
            && let Some(good) = ended(&mut self.picture)
        {
            lost.picture = self.frame == 0 || !good;
        }
        if let Some(good) = ended(&mut self.sound) {
            let early = elapsed.saturating_add(1000) < self.length;
            lost.sound = !good || (early && (self.only_sound || elapsed < 1000));
        }
        if lost != Missing::default() {
            let (kind, step) = (self.kind, ClipStep::Stopped);
            Event::ClipFallback { kind, step }.record();
        }
        self.missing.picture |= lost.picture;
        self.missing.sound |= lost.sound;
        lost
    }

    /// Whether there are still pictures to come.
    pub fn pictures(&self) -> bool {
        self.animation.is_some() || self.picture.is_some()
    }

    /// Whether anybody still hears it.
    pub fn sounds(&self) -> bool {
        self.sound.is_some() || self.voice.is_some()
    }
}

#[test]
fn seeking_preserves_fade_time() {
    let p = Play {
        start: 500,
        fade_in: 2000,
        fade_out: 300,
        ..Default::default()
    };
    let filter = audio_filter(&p, 750, 3500, 40000);
    assert!(filter.contains("t+0.250") && filter.contains("2.750-t") && filter.contains("0.4*"));
}

#[cfg(test)]
fn film(handler: &[u8; 4]) -> Vec<u8> {
    let atom = |kind: &[u8; 4], body: &[u8]| {
        let size = (body.len() as u32 + 8).to_be_bytes();
        [&size[..], &kind[..], body].concat()
    };
    let mut head = vec![0; 12];
    head.extend(1000u32.to_be_bytes());
    head.extend(4500u32.to_be_bytes());
    let mut track = vec![0; 76];
    // Not turned: the first number of the matrix is one.
    track[41] = 1;
    track.extend((1280u32 << 16).to_be_bytes());
    track.extend((720u32 << 16).to_be_bytes());
    let media = atom(b"hdlr", &[&[0; 8][..], &handler[..]].concat());
    let track = [atom(b"tkhd", &track), atom(b"mdia", &media)].concat();
    let moov = [atom(b"mvhd", &head), atom(b"trak", &track)].concat();
    [atom(b"moov", &moov), atom(b"mdat", &[3; 32])].concat()
}

// These pass with and without FFmpeg: no program finds a picture in such a file.
#[test]
fn a_film_goes_on_a_slide_by_its_header_alone() {
    let clip = Clip::new("mp4", film(b"vide").into()).unwrap();
    let source = Source::open(&clip).unwrap();
    assert_eq!(source.duration, 4500);
    assert_eq!((source.info.width, source.info.height), (1280, 720));
    assert!(source.still(&clip, 0).is_err());
    let poster = source.poster(&clip, 0).unwrap();
    assert_eq!((poster.width, poster.height), (640, 360));

    let sound = Clip::new("m4a", film(b"soun").into()).unwrap();
    let source = Source::open(&sound).unwrap();
    assert_eq!(source.duration, 4500);
    assert!(source.poster(&sound, 0).is_ok());
    // Muted, it runs for its captions and needs nobody.
    let stream = source.play(&sound, 0, 0).unwrap();
    assert_eq!(stream.missing, Missing::default());
    assert!(source.play(&sound, 4500, 0).is_err());
}

#[test]
fn a_program_that_ends_early_is_noticed_once() {
    // This program lists its tests and ends, without any picture.
    let ends = || {
        let mut cmd = Process::new(std::env::current_exe().unwrap());
        cmd.arg("--list").stdin(Stdio::null());
        Job(cmd.stdout(Stdio::null()).spawn().unwrap())
    };
    let (send, frames) = mpsc::channel();
    let mut stream = Stream {
        animation: None,
        kind: "mp4",
        length: 60_000,
        only_sound: false,
        picture: Some(ends()),
        sound: Some(ends()),
        voice: None,
        missing: Missing::default(),
        frames: Some(frames),
        dry: false,
        frame: 0,
    };
    assert!(stream.next(0).is_none());
    drop(send);
    let mut seen = [0, 0];
    let start = std::time::Instant::now();
    while seen != [1, 1] && start.elapsed() < Duration::from_secs(20) {
        assert!(stream.next(0).is_none());
        let lost = stream.lost(0);
        seen[0] += u32::from(lost.picture);
        seen[1] += u32::from(lost.sound);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(seen, [1, 1]);
    assert!(stream.missing.picture && stream.missing.sound);
    assert!(!stream.sounds());
    assert_eq!(stream.lost(0), Missing::default());
}

/// Set for the program that [`fails_when_its_input_ends`] is then.
#[cfg(test)]
const CHILD: &str = "SHARA2E7_TEST_CHILD";

#[test]
#[ignore = "a program for the test below"]
fn fails_when_its_input_ends() {
    if std::env::var_os(CHILD).is_some() {
        let _ = std::io::stdin().read_to_end(&mut vec![]);
        std::process::exit(3);
    }
}

#[test]
fn a_clip_ends_with_the_last_of_its_programs() {
    let (_, here) = module_path!().split_once("::").unwrap();
    let name = format!("{here}::fails_when_its_input_ends");
    let program = || {
        let mut cmd = Process::new(std::env::current_exe().unwrap());
        cmd.args(["--ignored", "--exact", &name]).env(CHILD, "1");
        cmd.stdin(Stdio::piped()).stdout(Stdio::null());
        let mut job = Job(cmd.stderr(Stdio::null()).spawn().unwrap());
        let input = job.0.stdin.take().unwrap();
        (job, input)
    };
    let clip = Clip::new("mp4", film(b"vide").into()).unwrap();
    for picture_first in [true, false] {
        let ((picture, for_picture), (sound, for_sound)) = (program(), program());
        let (send, frames) = mpsc::channel();
        drop(send);
        // Less than a second, of which some pictures were shown.
        let mut stream = Stream {
            kind: "mp4",
            length: 800,
            picture: Some(picture),
            sound: Some(sound),
            frames: Some(frames),
            frame: 3,
            ..Default::default()
        };
        assert!(stream.next(300).is_none());
        assert_eq!(stream.lost(300), Missing::default());
        assert!(stream.pictures() && stream.sounds());
        let (first, second) = if picture_first {
            (for_picture, for_sound)
        } else {
            (for_sound, for_picture)
        };
        for (input, picture, rest) in [
            (
                first,
                picture_first,
                if picture_first {
                    Rest::WithoutPicture
                } else {
                    Rest::WithoutSound
                },
            ),
            (second, !picture_first, Rest::Nothing),
        ] {
            drop(input);
            let start = Instant::now();
            let lost = loop {
                let lost = stream.lost(300);
                if lost != Missing::default() || start.elapsed() > Duration::from_secs(20) {
                    break lost;
                }
                std::thread::sleep(Duration::from_millis(5));
            };
            assert_eq!((lost.picture, lost.sound), (picture, !picture));
            assert_eq!(Rest::of(&clip, Some(&stream), lost), rest);
        }
        assert!(!stream.pictures() && !stream.sounds());
        assert!(stream.missing.picture && stream.missing.sound);
    }
}

#[test]
fn another_program_is_only_for_what_this_one_cannot_play() {
    let other = || -> Option<&str> { panic!("there is no need for it") };
    assert_eq!(sound(true, || Ok(1), other), (Some(1), None));
    // It finds no loudspeaker, or does not know the kind.
    let silent = || -> Result<i32> { anyhow::bail!("no loudspeaker") };
    assert_eq!(sound(true, silent, || Some("other")), (None, Some("other")));
    let unknown = || -> Result<i32> { panic!("it can't read this") };
    assert_eq!(
        sound(false, unknown, || Some("other")),
        (None, Some("other"))
    );
}

#[test]
fn what_no_header_explains_is_refused() {
    for kind in ["mp4", "webm", "wav", "gif", "mp3"] {
        let clip = Clip::new(kind, vec![1; 64].into()).unwrap();
        assert!(Source::open(&clip).is_err(), "{kind}");
    }
}
