// SPDX-License-Identifier: MPL-2.0
//! Files with many or large pictures still open for editing.
use shara2e7_core::{edit::*, open, write::write_pptx_bytes};
use std::io::{Cursor, Read, Write};

fn jpeg(w: u32, h: u32) -> Vec<u8> {
    let img =
        image::RgbImage::from_fn(w, h, |x, y| image::Rgb([(x / 9) as u8, (y / 9) as u8, 120]));
    let mut out = Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

#[test]
fn a_slide_of_cropped_photos_does_not_lock_the_presentation() {
    let small = Picture::read(&jpeg(210, 150)).unwrap();
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let crop = Crop {
        left: 0.25,
        right: 0.25,
        ..Default::default()
    };
    for _ in 0..11 {
        let id = s.insert_picture(0, small.clone()).unwrap();
        s.set_picture_crop(0, id, crop).unwrap();
    }
    let bytes = write_pptx_bytes(&s).unwrap();
    let large = jpeg(2100, 1500);
    let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut part = vec![];
        file.read_to_end(&mut part).unwrap();
        if name.starts_with("ppt/media/") {
            part = large.clone();
        }
        out.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(&part).unwrap();
    }
    let deck = open(&out.finish().unwrap().into_inner()).unwrap();
    // The viewer is fine with it.
    assert!(!deck.slide(0).unwrap().truncated);
    let mut png = Cursor::new(vec![]);
    image::RgbImage::new(4, 4)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let (mut session, flat) =
        DeckSession::import(&deck, |_| panic!("became a picture")).expect("opens for editing");
    assert!(!flat);
    assert_eq!(session.slides()[0].elements.len(), 11);
    assert!(session.losses().is_empty());
    session.set_slide_notes(0, "new".into()).unwrap();
    write_pptx_bytes(&session).expect("saves");
    // A file that can't be put together again.
    let (session, flat) = DeckSession::import_apart(&deck, |_| Ok(png.get_ref().clone()))
        .expect("the presentation opens for editing");
    assert!(flat);
    // Only the flat picture is on the slide, and a save says so.
    assert_eq!(session.slides()[0].elements.len(), 1);
    assert!(!session.losses().is_empty());
}

#[test]
fn a_replaced_picture_comes_back_in_a_full_presentation() {
    // Almost three megabytes each, eight of them.
    let bmp = |shade: u8| {
        let img = image::RgbImage::from_pixel(1100, 900, image::Rgb([shade; 3]));
        let mut out = Cursor::new(vec![]);
        img.write_to(&mut out, image::ImageFormat::Bmp).unwrap();
        Picture::read(&out.into_inner()).unwrap()
    };
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let mut id = 0;
    for shade in 0..8 {
        id = s.insert_picture(0, bmp(shade)).unwrap();
    }
    let before = s.slides().to_vec();
    s.replace_picture(0, id, bmp(200)).unwrap();
    assert!(s.can_undo());
    s.undo();
    assert_eq!(s.slides(), before);
    assert!(s.can_undo());
}
