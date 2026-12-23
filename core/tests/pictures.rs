// SPDX-License-Identifier: MPL-2.0
//! Pictures survive a save: the file, the crop, the frame and the description.
use shara2e7_core::{
    edit::{Crop, DeckSession, ElementKind, ImageFormat, Picture, SlideAspect},
    open,
    write::write_pptx_bytes,
};
use std::io::{Cursor, Read};

fn photo(w: u32, h: u32, format: image::ImageFormat) -> Vec<u8> {
    let img = image::RgbImage::from_fn(w, h, |x, y| {
        image::Rgb([(x * 5 % 256) as u8, (y * 7 % 256) as u8, 120])
    });
    let mut out = Cursor::new(vec![]);
    img.write_to(&mut out, format).unwrap();
    out.into_inner()
}

/// With `PPTX_OUT` set, CI checks the file with the Open XML SDK.
fn publish(name: &str, bytes: &[u8]) {
    if let Some(dir) = std::env::var_os("PPTX_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(name), bytes).unwrap();
    }
}

fn part(bytes: &[u8], name: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = vec![];
    zip.by_name(name).unwrap().read_to_end(&mut out).unwrap();
    out
}

#[test]
fn every_format_is_saved_byte_for_byte_and_opens_for_editing() {
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let files = [
        (image::ImageFormat::Png, ImageFormat::Png, "png"),
        (image::ImageFormat::Jpeg, ImageFormat::Jpeg, "jpg"),
        (image::ImageFormat::Gif, ImageFormat::Gif, "gif"),
        (image::ImageFormat::Bmp, ImageFormat::Bmp, "bmp"),
    ]
    .map(|(from, to, ext)| (photo(120, 80, from), to, ext));
    let mut ids = vec![];
    for (bytes, ..) in &files {
        ids.push(s.insert_picture(0, Picture::read(bytes).unwrap()).unwrap());
    }
    s.set_picture_alt(0, ids[0], "ميناء <عند> \"الفجر\" & the harbour".into())
        .unwrap();
    s.set_picture_crop(
        0,
        ids[1],
        Crop {
            left: 0.125,
            top: 0.25,
            right: 0.0625,
            bottom: 0.,
        },
    )
    .unwrap();
    s.rotate_element(0, ids[1], 30.).unwrap();
    s.set_picture_lock(0, ids[2], false).unwrap();
    let saved = write_pptx_bytes(&s).unwrap();
    publish("pictures.pptx", &saved);
    for (i, (bytes, _, ext)) in files.iter().enumerate() {
        assert_eq!(
            &part(&saved, &format!("ppt/media/image{}.{ext}", i + 1)),
            bytes
        );
    }

    let deck = open(&saved).unwrap();
    let (again, flattened) =
        DeckSession::import(&deck, |_| panic!("a picture slide was flattened")).unwrap();
    assert!(!flattened);
    let (was, now) = (&s.slides()[0].elements, &again.slides()[0].elements);
    assert_eq!(was.len(), now.len());
    for ((a, b), (_, format, _)) in was.iter().zip(now).zip(&files) {
        for (x, y) in [
            (a.bounds.x, b.bounds.x),
            (a.bounds.y, b.bounds.y),
            (a.bounds.w, b.bounds.w),
            (a.bounds.h, b.bounds.h),
            (a.rotation_deg, b.rotation_deg),
        ] {
            assert!((x - y).abs() < 0.001, "{x} is not {y}");
        }
        // The picture, its description, its crop and its lock.
        assert_eq!(a.kind, b.kind);
        assert!(matches!(&b.kind, ElementKind::Image { format: f, .. } if f == format));
    }
    // A second save writes the same slide.
    let twice = write_pptx_bytes(&again).unwrap();
    let slide = "ppt/slides/slide1.xml";
    assert_eq!(part(&saved, slide), part(&twice, slide));
}

#[test]
fn a_crop_shows_only_what_is_left() {
    // Left half red, right half blue.
    let img = image::RgbImage::from_fn(100, 50, |x, _| {
        image::Rgb(if x < 50 { [255, 0, 0] } else { [0, 0, 255] })
    });
    let mut out = Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let id = s
        .insert_picture(0, Picture::read(out.get_ref()).unwrap())
        .unwrap();
    s.set_picture_crop(
        0,
        id,
        Crop {
            left: 0.5,
            ..Default::default()
        },
    )
    .unwrap();
    let slide = s.to_deck().unwrap().slide(0).unwrap();
    let rgba = slide
        .page
        .items
        .iter()
        .find_map(|item| match item {
            shara2e7_core::Item::Shape(shape) => match &shape.fill {
                Some(shara2e7_core::Fill::Image { rgba, .. }) => Some(rgba.clone()),
                _ => None,
            },
            _ => None,
        })
        .expect("the picture is drawn");
    assert!(
        rgba.as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == [0, 0, 255, 255])
    );
}

#[test]
fn a_photo_album_fits_on_slides() {
    let photo = Picture::read(&photo(3000, 2000, image::ImageFormat::Jpeg)).unwrap();
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    for _ in 0..8 {
        s.insert_picture(0, photo.clone()).unwrap();
    }
    let deck = open(&write_pptx_bytes(&s).unwrap()).unwrap();
    assert!(!deck.slide(0).unwrap().truncated);
}
