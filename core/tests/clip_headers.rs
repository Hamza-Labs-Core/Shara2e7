// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! What the app knows of a clip without any other program, and how much of them a
//! presentation holds.
use samples::{png, text, unzip, zip_up};
use shara2e7_core::{
    MAX_INPUT,
    edit::{
        Background, DeckSession, DesignEdit, DesignObject, ElementKind, ImageFormat,
        MAX_DECK_MEDIA_BYTES, MAX_DECK_PICTURE_BYTES, Picture, PictureMode, SlideAspect,
        SlideLayoutKind,
        media::{Captions, Clip, ClipInfo, MAX_CLIP_BYTES},
    },
    open,
    write::{write_odp_bytes, write_pptx_bytes},
};
use std::{collections::HashSet, sync::Arc};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const MIB: usize = 1024 * 1024;

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn read(bytes: &[u8]) -> DeckSession {
    let deck = open(bytes).unwrap();
    DeckSession::import(&deck, |_| panic!("a slide became a picture"))
        .unwrap()
        .0
}

fn clip(kind: &str, bytes: Vec<u8>) -> Clip {
    Clip::new(kind, bytes.into()).unwrap()
}

fn info(kind: &str, bytes: &[u8]) -> ClipInfo {
    clip(kind, bytes.to_vec()).inspect().unwrap()
}

// MP4

fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = (body.len() as u32 + 8).to_be_bytes().to_vec();
    out.extend(kind);
    out.extend(body);
    out
}

/// The header of a film, in the first version or the one with long times.
fn film_head(long: bool, rate: u32, units: u64) -> Vec<u8> {
    let mut body = vec![u8::from(long), 0, 0, 0];
    body.extend(vec![0; if long { 16 } else { 8 }]);
    body.extend(rate.to_be_bytes());
    if long {
        body.extend(units.to_be_bytes());
    } else {
        body.extend((units as u32).to_be_bytes());
    }
    body.extend([0; 80]);
    atom(b"mvhd", &body)
}

fn track(long: bool, handler: &[u8; 4], [w, h]: [u32; 2], upright: bool) -> Vec<u8> {
    const ONE: u32 = 0x1_0000;
    let mut head = vec![u8::from(long), 0, 0, 0];
    head.extend(vec![0; if long { 48 } else { 36 }]);
    let matrix = if upright {
        [0, ONE, 0, ONE.wrapping_neg(), 0, 0, 0, 0, 1 << 30]
    } else {
        [ONE, 0, 0, 0, ONE, 0, 0, 0, 1 << 30]
    };
    head.extend(matrix.into_iter().flat_map(u32::to_be_bytes));
    head.extend((w << 16).to_be_bytes());
    head.extend((h << 16).to_be_bytes());
    let mut names = vec![0; 8];
    names.extend(handler);
    names.extend([0; 13]);
    let media = atom(b"mdia", &atom(b"hdlr", &names));
    atom(b"trak", &[atom(b"tkhd", &head), media].concat())
}

fn mp4(boxes: &[Vec<u8>]) -> Vec<u8> {
    [
        atom(b"ftyp", b"isom\0\0\x02\0isom"),
        // The film itself can come before its header.
        atom(b"mdat", &[7; 64]),
        atom(b"moov", &boxes.concat()),
    ]
    .concat()
}

#[test]
fn mp4_says_its_length_and_size() {
    for long in [false, true] {
        let film = mp4(&[
            film_head(long, 600, 3150),
            track(long, b"soun", [0, 0], false),
            track(long, b"vide", [1920, 1080], false),
        ]);
        let want = ClipInfo {
            duration: 5250,
            width: 1920,
            height: 1080,
            video: true,
            audio: true,
        };
        assert_eq!(info("mp4", &film), want, "{long}");
        // A phone that was held upright.
        let film = mp4(&[
            film_head(long, 1000, 900),
            track(long, b"vide", [1920, 1080], true),
        ]);
        let turned = info("mp4", &film);
        assert_eq!((turned.width, turned.height), (1080, 1920));
        assert!(!turned.audio);
    }
    let sound = mp4(&[
        film_head(false, 44_100, 88_200),
        track(false, b"soun", [0, 0], false),
    ]);
    assert_eq!(info("m4a", &sound).duration, 2000);
    // A film without a picture, and no film.
    assert!(clip("mp4", sound).inspect().is_err());
    assert!(
        clip("mp4", b"not a film at all".to_vec())
            .inspect()
            .is_err()
    );
}

#[test]
fn a_fragmented_mp4_has_its_length_elsewhere() {
    let mut length = vec![0; 4];
    length.extend(4200u32.to_be_bytes());
    let film = mp4(&[
        film_head(false, 1000, 0),
        track(false, b"vide", [640, 480], false),
        atom(b"mvex", &atom(b"mehd", &length)),
    ]);
    assert_eq!(info("mp4", &film).duration, 4200);
    let unknown = mp4(&[
        film_head(false, 1000, 0),
        track(false, b"vide", [640, 480], false),
    ]);
    assert!(clip("mp4", unknown).inspect().is_err());
}

// WebM

fn element(id: &[u8], body: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend((body.len() as u64 | (1 << 56)).to_be_bytes());
    out.extend(body);
    out
}

fn webm(length: Option<f64>, live: bool) -> Vec<u8> {
    let mut about = element(&[0x2a, 0xd7, 0xb1], &1_000_000u32.to_be_bytes());
    if let Some(ms) = length {
        about.extend(element(&[0x44, 0x89], &ms.to_be_bytes()));
    }
    let size = [
        element(&[0xb0], &854u16.to_be_bytes()),
        element(&[0xba], &480u16.to_be_bytes()),
    ]
    .concat();
    let picture = [element(&[0x83], &[1]), element(&[0xe0], &size)].concat();
    let tracks = [
        element(&[0xae], &picture),
        element(&[0xae], &element(&[0x83], &[2])),
    ]
    .concat();
    let cluster = |at: u16, after: i16| {
        let [high, low] = after.to_be_bytes();
        let body = [
            element(&[0xe7], &at.to_be_bytes()),
            element(&[0xa3], &[0x81, high, low, 0x80, 1, 2, 3]),
        ]
        .concat();
        element(&[0x1f, 0x43, 0xb6, 0x75], &body)
    };
    let inside = [
        element(&[0x15, 0x49, 0xa9, 0x66], &about),
        element(&[0x16, 0x54, 0xae, 0x6b], &tracks),
        cluster(0, 40),
        cluster(3000, 120),
        cluster(3500, -400),
    ]
    .concat();
    let mut out = element(&[0x1a, 0x45, 0xdf, 0xa3], &element(&[0x42, 0x82], b"webm"));
    let segment = [0x18, 0x53, 0x80, 0x67];
    if live {
        out.extend(segment);
        out.extend([1, 255, 255, 255, 255, 255, 255, 255]);
        out.extend(inside);
    } else {
        out.extend(element(&segment, &inside));
    }
    out
}

#[test]
fn webm_says_its_length_and_size() {
    let want = |duration| ClipInfo {
        duration,
        width: 854,
        height: 480,
        video: true,
        audio: true,
    };
    assert_eq!(info("webm", &webm(Some(7300.4), false)), want(7300));
    // Browsers record without a length. The last block is what there is.
    assert_eq!(info("webm", &webm(None, false)), want(3120));
    assert_eq!(info("webm", &webm(None, true)), want(3120));
    assert_eq!(info("webm", &webm(Some(f64::NAN), true)), want(3120));
}

// Sound and GIF

fn wav(bytes: usize) -> Vec<u8> {
    let mut out = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
    out.extend(8000u32.to_le_bytes());
    out.extend(16_000u32.to_le_bytes());
    out.extend([2, 0, 16, 0]);
    // A chunk of an odd size, with its extra byte.
    out.extend(b"LIST\x03\0\0\0abc\0");
    out.extend(b"data");
    out.extend((bytes as u32).to_le_bytes());
    out.extend(vec![0; bytes]);
    out
}

fn gif(delays: &[u32]) -> Vec<u8> {
    use image::{Delay, Frame, RgbaImage, codecs::gif::GifEncoder};
    let mut out = vec![];
    let mut encoder = GifEncoder::new(&mut out);
    for (i, ms) in delays.iter().enumerate() {
        let look = image::Rgba([40 * i as u8, 90, 160, 255]);
        let frame = RgbaImage::from_pixel(40, 30, look);
        let delay = Delay::from_numer_denom_ms(*ms, 1);
        encoder
            .encode_frame(Frame::from_parts(frame, 0, 0, delay))
            .unwrap();
    }
    drop(encoder);
    out
}

#[test]
fn wav_and_gif_say_their_length() {
    let sound = info("wav", &wav(24_000));
    assert_eq!(
        (sound.duration, sound.audio, sound.video),
        (1500, true, false)
    );
    // A recorder that was stopped wrote a size that never came.
    let mut cut = wav(24_000);
    cut.truncate(cut.len() - 8000);
    assert_eq!(info("wav", &cut).duration, 1000);

    let film = info("gif", &gif(&[200, 300, 500]));
    assert_eq!((film.duration, film.width, film.height), (1000, 40, 30));
    assert!(film.video && !film.audio);
    // The formats that need a decoder say so.
    for kind in ["mp3", "ogg", "flac"] {
        assert!(clip(kind, vec![1; 100]).inspect().is_err());
    }
}

#[test]
fn what_is_in_a_cluster_is_no_header() {
    // A live film: neither it nor its cluster has a size, and the bytes of a picture
    // look like a track with sound.
    let unknown = [1, 255, 255, 255, 255, 255, 255, 255];
    let film = |header: &[u8]| {
        let mut out = element(&[0x1a, 0x45, 0xdf, 0xa3], &element(&[0x42, 0x82], b"webm"));
        out.extend([0x18, 0x53, 0x80, 0x67]);
        out.extend(unknown);
        out.extend(header);
        out.extend([0x1f, 0x43, 0xb6, 0x75]);
        out.extend(unknown);
        out.extend(element(&[0x83], &[2]));
        out.extend(element(&[0xb0], &99u16.to_be_bytes()));
        out
    };
    let track = element(
        &[0x16, 0x54, 0xae, 0x6b],
        &element(&[0xae], &element(&[0x83], &[1])),
    );
    let length = element(
        &[0x15, 0x49, 0xa9, 0x66],
        &element(&[0x44, 0x89], &2500f64.to_be_bytes()),
    );
    let header = [length, track].concat();
    let want = ClipInfo {
        duration: 2500,
        width: 0,
        height: 0,
        video: true,
        audio: false,
    };
    assert_eq!(info("webm", &film(&header)), want);
    // A header behind more empty elements than any film has is not looked for.
    let padded = [[0xec, 0x80].repeat(70_000), header].concat();
    assert!(clip("webm", film(&padded)).inspect().is_err());
}

#[test]
fn a_short_wav_format_does_not_read_what_comes_after_it() {
    let mut sound = b"RIFF\0\0\0\0WAVEfmt \x04\0\0\0\x01\0\x01\0data\x10\0\0\0".to_vec();
    sound.extend([1; 16]);
    assert!(clip("wav", sound).inspect().is_err());
}

#[test]
fn damaged_headers_are_errors() {
    let film = mp4(&[
        film_head(true, 600, 3150),
        track(true, b"vide", [1920, 1080], false),
    ]);
    let mut drawn = HashSet::new();
    for (kind, bytes) in [
        ("mp4", film),
        ("webm", webm(None, true)),
        ("wav", wav(16)),
        ("gif", gif(&[100, 100])),
    ] {
        for end in 1..bytes.len() {
            let _ = clip(kind, bytes[..end].to_vec()).inspect();
        }
        for at in 0..bytes.len() {
            for value in [0, 0x7f, 0xff] {
                let mut broken = bytes.clone();
                broken[at] = value;
                let broken = clip(kind, broken);
                if let Ok(info) = broken.inspect() {
                    assert!(info.duration > 0 && info.width <= 32_768 && info.height <= 32_768);
                    if drawn.insert((info.width, info.height)) {
                        broken.poster(&info).unwrap();
                    }
                }
            }
        }
    }
}

#[test]
fn every_clip_has_a_poster_in_its_shape() {
    let film = |width, height| ClipInfo {
        duration: 1000,
        width,
        height,
        video: true,
        audio: false,
    };
    let video = clip("mp4", vec![1]);
    let look = |info: ClipInfo| -> Picture { video.poster(&info).unwrap() };
    for (size, want) in [
        ((1920, 1080), (640, 360)),
        ((1080, 1920), (360, 640)),
        ((320, 240), (320, 240)),
        ((0, 0), (640, 360)),
        ((32_768, 1), (640, 16)),
    ] {
        let poster = look(film(size.0, size.1));
        assert_eq!((poster.width, poster.height), want);
    }
    // The play mark is in the middle, on a dark card.
    let poster = look(film(640, 360));
    let pixels = image::load_from_memory(&poster.bytes).unwrap().to_rgba8();
    assert!(pixels.get_pixel(320, 180).0.iter().all(|v| *v > 240));
    assert!(pixels.get_pixel(5, 5).0[..3].iter().all(|v| *v < 60));
}

#[test]
fn a_long_clip_is_kept_once_and_leaves_the_pictures_their_room() {
    assert_eq!(MAX_CLIP_BYTES, 128 * MIB);
    assert_eq!(MAX_DECK_MEDIA_BYTES, 512 * MIB);
    const { assert!(MAX_INPUT >= MAX_DECK_MEDIA_BYTES) };
    // More than any other part of a file may have.
    let mut film = mp4(&[
        film_head(false, 1000, 60_000),
        track(false, b"vide", [1280, 720], false),
    ]);
    film.extend(atom(b"free", &vec![0; 17 * MIB]));
    let film = clip("mp4", film);
    let poster = film.poster(&film.inspect().unwrap()).unwrap();
    let mut s = blank();
    let id = s
        .insert_clip(0, film.clone(), poster.clone(), "film".into())
        .unwrap();
    let all = film.bytes.len() + poster.bytes.len();
    assert_eq!(s.total_media_bytes(), all);
    assert_eq!(
        s.remaining_media_bytes(),
        MAX_DECK_PICTURE_BYTES - poster.bytes.len()
    );
    // Steps to undo share the bytes, and so does the clip on another slide.
    for i in 0..12 {
        let mut play = film.play.clone();
        play.volume = 1000 * i;
        s.set_playback(0, id, play, None).unwrap();
    }
    s.duplicate_slide(0).unwrap();
    s.insert_clip(1, film.clone(), poster, "again".into())
        .unwrap();
    assert_eq!(s.total_media_bytes(), all);
    assert_eq!(s.retained_media_bytes(), all);

    let odp = write_odp_bytes(&s, None).unwrap();
    // One part for the film and one for its poster, however many slides show them.
    let parts = unzip(&odp);
    let manifest = text(&parts, "META-INF/manifest.xml");
    for folder in ["Media/", "Pictures/"] {
        let count = parts.keys().filter(|path| path.starts_with(folder)).count();
        assert_eq!(count, 1, "{folder}");
        assert_eq!(manifest.matches(folder).count(), 1, "{manifest}");
    }
    let pptx = write_pptx_bytes(&s).unwrap();
    for bytes in [&pptx, &odp] {
        let again = read(bytes);
        let clips: Vec<_> = again
            .slides()
            .iter()
            .flat_map(|slide| &slide.elements)
            .filter_map(|el| el.clip())
            .collect();
        assert_eq!(clips.len(), 3);
        assert!(clips.iter().all(|clip| clip.bytes == film.bytes));
        assert_eq!(again.total_media_bytes(), all);
    }

    // The same film packed until almost nothing is left is no film.
    let bomb = zip_up(&unzip(&pptx));
    assert!(bomb.len() < 2 * MIB);
    assert!(open(&bomb).is_err());
}

/// A picture whose file is much larger than what it shows.
fn heavy(seed: u8) -> Picture {
    let mut bytes = png(seed);
    bytes.resize(MAX_DECK_PICTURE_BYTES / 3 - 1000, 0);
    Picture {
        format: ImageFormat::Png,
        bytes: bytes.into(),
        width: 32,
        height: 24,
    }
}

#[test]
fn the_same_file_counts_once_whoever_read_it() {
    let film = || clip("mp4", vec![7; MIB]);
    let poster = |s: &Clip| {
        s.poster(&ClipInfo {
            duration: 1000,
            video: true,
            ..Default::default()
        })
        .unwrap()
    };
    let mut s = blank();
    for _ in 0..3 {
        let film = film();
        let poster = poster(&film);
        s.insert_clip(0, film, poster, "film".into()).unwrap();
    }
    let one = MIB + poster(&film()).bytes.len();
    assert_eq!(s.total_media_bytes(), one);
    assert_eq!(s.retained_media_bytes(), one);
    let held: Vec<_> = s.slides()[0]
        .elements
        .iter()
        .filter_map(|el| el.clip())
        .collect();
    assert_eq!(held.len(), 3);
    assert!(
        held.iter()
            .all(|clip| Arc::ptr_eq(&clip.bytes, &held[0].bytes))
    );
}

#[test]
fn a_full_deck_takes_a_picture_it_has_already() {
    let mut s = blank();
    let mut ids = vec![];
    for seed in 0..3 {
        if seed > 0 {
            s.add_slide(None, SlideLayoutKind::Blank, false).unwrap();
        }
        let at = usize::from(seed);
        ids.push(s.insert_picture(at, heavy(seed)).unwrap());
    }
    let full = 3 * heavy(0).bytes.len();
    assert_eq!(s.total_picture_bytes(), full);
    assert!(s.insert_picture(0, heavy(3)).is_err());
    // Read again from the disk, it is another copy of the same.
    s.insert_picture(1, heavy(0)).unwrap();
    assert_eq!(s.total_picture_bytes(), full);
    // The one that goes makes room, also when it is on no other slide.
    s.replace_picture(2, ids[2], heavy(3)).unwrap();
    assert_eq!(s.total_picture_bytes(), full);
    s.replace_picture(2, ids[2], heavy(1)).unwrap();
    assert_eq!(s.total_picture_bytes(), full / 3 * 2);
    // The first one is on two slides, so nothing goes with one of them.
    s.insert_picture(2, heavy(4)).unwrap();
    assert!(s.replace_picture(0, ids[0], heavy(5)).is_err());
    assert_eq!(s.total_media_bytes(), full);
}

/// The look of a slide with this picture, which is read again each time.
fn backdrop(seed: u8) -> Background {
    let picture = heavy(seed);
    Background::Picture {
        format: picture.format,
        bytes: picture.bytes,
        opacity: 255,
        mode: PictureMode::Stretch,
    }
}

fn behind(s: &DeckSession, index: usize) -> &Arc<[u8]> {
    match &s.slides()[index].background_fill {
        Some(Background::Picture { bytes, .. }) => bytes,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_background_makes_room_for_the_next_one() {
    let mut s = blank();
    for _ in 0..2 {
        s.add_slide(None, SlideLayoutKind::Blank, false).unwrap();
    }
    let one = heavy(0).bytes.len();
    s.set_background(0, backdrop(0), false).unwrap();
    s.set_background(1, backdrop(0), false).unwrap();
    assert!(Arc::ptr_eq(behind(&s, 0), behind(&s, 1)));
    assert_eq!(s.total_picture_bytes(), one);
    s.insert_picture(2, heavy(1)).unwrap();
    s.insert_picture(2, heavy(2)).unwrap();
    assert_eq!(s.total_picture_bytes(), 3 * one);
    // The old one is still on the other slide.
    assert!(s.set_background(0, backdrop(3), false).is_err());
    assert_eq!(s.total_picture_bytes(), 3 * one);
    // Now it goes from both, and then it is on one alone.
    s.set_background(0, backdrop(3), true).unwrap();
    let white = Background::Solid([255; 4]);
    s.set_background(1, white.clone(), false).unwrap();
    s.set_background(2, white, false).unwrap();
    s.set_background(0, backdrop(4), false).unwrap();
    assert_eq!(s.total_picture_bytes(), 3 * one);
    assert_eq!(**behind(&s, 0), *heavy(4).bytes);
    assert!(s.set_background(1, backdrop(5), false).is_err());
}

#[test]
fn captions_make_room_for_the_next_ones() {
    let track = |words: &str| {
        let cue = format!("1\n00:00:00,000 --> 00:00:01,000\n{words}\n");
        Captions::parse(cue.as_bytes()).unwrap()
    };
    let film = |seed: u8, size: usize| {
        let mut bytes = vec![0; size];
        bytes[0] = seed;
        clip("mp4", bytes)
    };
    let look = ClipInfo {
        duration: 1000,
        video: true,
        ..Default::default()
    };
    let small = film(9, 100);
    let poster = small.poster(&look).unwrap();
    let mut s = blank();
    let id = s
        .insert_clip(0, small.clone(), poster.clone(), "film".into())
        .unwrap();
    let without = s.total_media_bytes();
    let play = small.play.clone();
    s.set_playback(0, id, play.clone(), Some(track("Ebb")))
        .unwrap();
    let words = s.total_media_bytes() - without;

    // Four long films, their poster and one track are all that a deck can hold.
    let mut s = blank();
    let rest = MAX_CLIP_BYTES - poster.bytes.len() - words;
    let mut last = 0;
    for (seed, size) in [
        (1, MAX_CLIP_BYTES),
        (2, MAX_CLIP_BYTES),
        (3, MAX_CLIP_BYTES),
        (4, rest),
    ] {
        let film = film(seed, size);
        last = s
            .insert_clip(0, film, poster.clone(), "film".into())
            .unwrap();
    }
    for text in ["Ebb", "Low", "Sea"] {
        s.set_playback(0, last, play.clone(), Some(track(text)))
            .unwrap();
        assert_eq!(s.total_media_bytes(), MAX_DECK_MEDIA_BYTES, "{text}");
    }
    let longer = s.set_playback(0, last, play.clone(), Some(track("Tide")));
    assert!(longer.is_err());
    // Another film can have the same words, but no others.
    let first = s.slides()[0].elements.iter().find(|el| el.clip().is_some());
    let first = first.unwrap().id;
    s.set_playback(0, first, play.clone(), Some(track("Sea")))
        .unwrap();
    assert!(s.set_playback(0, first, play, Some(track("Ebb"))).is_err());
    assert_eq!(s.total_media_bytes(), MAX_DECK_MEDIA_BYTES);
}

#[test]
fn a_film_is_stored_once_however_often_its_file_is_saved() {
    let film = clip("mp4", vec![7; MIB]);
    let look = ClipInfo {
        duration: 1000,
        video: true,
        ..Default::default()
    };
    let poster = film.poster(&look).unwrap();
    let mut s = blank();
    s.insert_clip(0, film, poster, "film".into()).unwrap();
    let all = s.total_media_bytes();
    let words = b"1\n00:00:00,000 --> 00:00:01,000\nTide\n";
    let mut bytes = write_odp_bytes(&s, None).unwrap();
    let mut held = [1, 1];
    for volume in [20_000, 35_000, 50_000] {
        let mut s = read(&bytes);
        let before = s.slides().to_vec();
        let el = s.slides()[0].elements.iter().find(|el| el.clip().is_some());
        let el = el.unwrap();
        let (id, mut play) = (el.id, el.clip().unwrap().play.clone());
        play.volume = volume;
        // The words come with the second save, and are another part.
        let track = (volume > 20_000).then(|| Captions::parse(words).unwrap());
        if track.is_some() {
            held[0] = 2;
        }
        s.set_playback(0, id, play, track).unwrap();
        bytes = write_odp_bytes(&s, Some((&bytes, &before))).unwrap();
        let parts = unzip(&bytes);
        let manifest = text(&parts, "META-INF/manifest.xml");
        for (folder, count) in ["Media/", "Pictures/"].into_iter().zip(&held) {
            let paths: Vec<_> = parts.keys().filter(|p| p.starts_with(folder)).collect();
            assert_eq!(paths.len(), *count, "{volume}: {paths:?}");
            for path in paths {
                let entry = format!(r#"full-path="{path}""#);
                assert_eq!(manifest.matches(&entry).count(), 1, "{volume}: {manifest}");
            }
        }
        let again = read(&bytes);
        let clip = again.slides()[0].elements.iter().find_map(|el| el.clip());
        let clip = clip.unwrap();
        assert_eq!(clip.play.volume, volume);
        let captions = again.total_media_bytes() - all;
        assert_eq!(captions > 0, held[0] == 2, "{volume}: {captions}");
        assert!(captions < 100, "{volume}: {captions}");
    }
}

#[test]
fn slides_backgrounds_and_masters_share_a_picture_in_opendocument_files() {
    let mut s = blank();
    let designs = s.designs().unwrap();
    let logo = DesignObject {
        id: 0,
        kind: "logo".into(),
        name: "Crest".into(),
        bounds: [20., 20., 64., 48.],
        color: "195A93".into(),
        points: 14,
        rtl: false,
    };
    s.edit_design(&designs[0].path, DesignEdit::Logo(logo, png(9)))
        .unwrap();
    let picture = Picture::read(&png(9)).unwrap();
    let fill = Background::Picture {
        format: picture.format,
        bytes: picture.bytes.clone(),
        opacity: 255,
        mode: PictureMode::Stretch,
    };
    s.set_background(0, fill, false).unwrap();
    s.insert_picture(0, picture.clone()).unwrap();
    s.insert_picture(0, picture).unwrap();
    let bytes = write_odp_bytes(&s, None).unwrap();
    let parts = unzip(&bytes);
    let pictures = parts.keys().filter(|path| path.starts_with("Pictures/"));
    assert_eq!(pictures.count(), 1, "{:?}", parts.keys());
    let manifest = text(&parts, "META-INF/manifest.xml");
    assert_eq!(manifest.matches("Pictures/").count(), 1, "{manifest}");
    let again = read(&bytes);
    let shown = again.slides()[0].elements.iter();
    let shown = shown.filter(|el| matches!(el.kind, ElementKind::Image { .. }));
    assert_eq!(shown.count(), 2);
    assert!(matches!(
        again.slides()[0].background_fill,
        Some(Background::Picture { .. })
    ));
}

#[test]
fn a_clip_over_the_limit_is_refused() {
    assert!(Clip::new("mp4", vec![0; MAX_CLIP_BYTES + 1].into()).is_err());
}
