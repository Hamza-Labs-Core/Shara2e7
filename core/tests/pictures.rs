// SPDX-License-Identifier: MPL-2.0
//! Pictures survive a save: the file, the crop, the frame and the description.
use shara2e7_core::{
    edit::{
        Crop, DeckSession, ElementKind, ImageFormat, Mask, Picture, PictureEffects, Recolor,
        SlideAspect,
    },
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

#[test]
fn adjustments_render_and_survive_both_save_paths_and_one_step_reset() {
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let picture =
        Picture::from_rgba(4, 2, [255, 255, 255, 255, 180, 60, 30, 255].repeat(4)).unwrap();
    let source = picture.bytes.clone();
    let id = s.insert_picture(0, picture).unwrap();
    let bounds = s.slides()[0].elements[0].bounds;
    let effects = PictureEffects {
        brightness: 10,
        contrast: -15,
        saturation: 25,
        transparency: 50,
        recolor: Recolor::Grayscale,
        background: Some([255; 3]),
        mask: Mask::Oval,
        border: 3,
        border_color: [60, 10, 95],
    };
    assert!(
        s.set_picture_effects(
            0,
            id,
            PictureEffects {
                transparency: 101,
                ..effects
            }
        )
        .is_err()
    );
    s.set_picture_effects(0, id, effects).unwrap();
    let saved = write_pptx_bytes(&s).unwrap();
    assert_eq!(
        part(&saved, "ppt/media/image1.png").as_slice(),
        source.as_ref()
    );
    publish("picture-adjustments.pptx", &saved);
    let deck = open(&saved).unwrap();
    let slide = deck.slide(0).unwrap();
    let pixels = slide
        .page
        .items
        .iter()
        .find_map(|item| {
            if let shara2e7_core::Item::Shape(shape) = item
                && let Some(shara2e7_core::Fill::Image { rgba, .. }) = &shape.fill
            {
                Some(rgba)
            } else {
                None
            }
        })
        .unwrap();
    assert_eq!(&pixels[..4], &[0; 4]);
    assert_eq!(pixels[7], 128);
    assert_eq!(pixels[4], pixels[5]);
    assert_eq!(pixels[5], pixels[6]);
    let (mut again, flat) = DeckSession::import(&deck, |_| panic!("flattened")).unwrap();
    assert!(!flat);
    assert_eq!(
        again.slides()[0].elements[0].kind,
        s.slides()[0].elements[0].kind
    );
    let id = again.slides()[0].elements[0].id;
    let next = PictureEffects {
        recolor: Recolor::Duotone([12, 20, 40], [255, 240, 196]),
        brightness: -25,
        ..effects
    };
    again.set_picture_effects(0, id, next).unwrap();
    again
        .set_picture_crop(
            0,
            id,
            Crop {
                left: 0.25,
                ..Default::default()
            },
        )
        .unwrap();
    let modified = write_pptx_bytes(&again).unwrap();
    let reopened = open(&modified).unwrap();
    let (copy, _) = DeckSession::import(&reopened, |_| panic!("flattened")).unwrap();
    assert_eq!(
        copy.slides()[0].elements[0].kind,
        again.slides()[0].elements[0].kind
    );
    again.reset_picture(0, id).unwrap();
    assert_eq!(again.slides()[0].elements[0].bounds, bounds);
    assert!(again.undo());
    assert_eq!(
        again.slides()[0].elements[0].kind,
        copy.slides()[0].elements[0].kind
    );
    assert!(again.redo());
    let reset = write_pptx_bytes(&again).unwrap();
    let xml = String::from_utf8(part(&reset, "ppt/slides/slide1.xml")).unwrap();
    for name in [
        "<a:lum ",
        "<a:hsl ",
        "<a:duotone",
        "<a:alphaModFix",
        "<a:clrChange",
        "ellipse",
        "<a:srcRect",
        "<a:ln ",
    ] {
        assert!(!xml.contains(name), "{name}");
    }
    assert_eq!(
        part(&reset, "ppt/media/image1.png").as_slice(),
        source.as_ref()
    );
}

#[test]
fn extended_formats_keep_the_original_and_draw_editably() {
    // A window extent, rectangle and EOF in a standard WMF.
    let wmf = [
        1u16, 9, 0x300, 24, 0, 1, 7, 0, 0, 5, 0, 0x20c, 50, 100, 7, 0, 0x41b, 45, 95, 5, 5, 3, 0, 0,
    ]
    .into_iter()
    .flat_map(u16::to_le_bytes)
    .collect();
    // EMR_HEADER, EMR_RECTANGLE, EMR_EOF.
    let emf = [
        1u32, 88, 0, 0, 100, 50, 0, 0, 2540, 1270, 0x464d4520, 0x10000, 132, 3, 1, 0, 0, 0, 100,
        50, 25, 13, 43, 24, 5, 5, 95, 45, 14, 20, 0, 0, 20,
    ]
    .into_iter()
    .flat_map(u32::to_le_bytes)
    .collect();
    let svg=br#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><rect width="100" height="50" fill="red"/></svg>"#.to_vec();
    for (bytes, format, ext) in [
        (svg, ImageFormat::Svg, "svg"),
        (wmf, ImageFormat::Wmf, "wmf"),
        (emf, ImageFormat::Emf, "emf"),
        (
            photo(100, 50, image::ImageFormat::Tiff),
            ImageFormat::Tiff,
            "tiff",
        ),
        (
            photo(100, 50, image::ImageFormat::WebP),
            ImageFormat::WebP,
            "webp",
        ),
    ] {
        let picture = Picture::read(&bytes).unwrap();
        assert_eq!(picture.format, format);
        let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        session.insert_picture(0, picture).unwrap();
        let saved = write_pptx_bytes(&session).unwrap();
        assert_eq!(part(&saved, &format!("ppt/media/image1.{ext}")), bytes);
        let deck = open(&saved).unwrap();
        let slide = deck.slide(0).unwrap();
        assert!(!slide.truncated, "{ext}");
        assert!(slide.page.items.iter().any(|i|matches!(i,shara2e7_core::Item::Shape(s) if matches!(&s.fill,Some(shara2e7_core::Fill::Image{..})))),"{ext}");
        let (again, flat) = DeckSession::import(&deck, |_| panic!("flattened {ext}")).unwrap();
        assert!(!flat);
        assert_eq!(
            again.slides()[0].elements[0].kind,
            session.slides()[0].elements[0].kind
        );
    }
}
