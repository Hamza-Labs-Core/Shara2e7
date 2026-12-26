// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! A copy of unsaved work is written even when a save would refuse, and gives back all
//! that the editor held.
use shara2e7_core::{
    Box2,
    edit::{DeckSession, ElementKind, ImageFormat, TextParagraph},
    loss::LossKind,
    open, recovery,
    write::write_pptx_bytes,
};

#[allow(dead_code)]
#[path = "common/package.rs"]
mod package;
use package::Package;

/// Bytes that no packing makes smaller.
fn noise(length: usize) -> Vec<u8> {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut out = Vec::with_capacity(length + 8);
    while out.len() < length {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.extend(state.to_le_bytes());
    }
    out.truncate(length);
    out
}

fn again(copy: &recovery::WorkCopy) -> DeckSession {
    let deck = recovery::open(&copy.bytes).unwrap();
    let picture = |_: &shara2e7_core::Slide| anyhow::bail!("no slide of it becomes a picture");
    DeckSession::import(&deck, picture).unwrap().0
}

fn write_text(session: &mut DeckSession, text: &str) {
    let slide = &session.slides()[1];
    let shape =
        |el: &&shara2e7_core::edit::SlideElement| matches!(el.kind, ElementKind::Shape { .. });
    let id = slide.elements.iter().find(shape).unwrap().id;
    let lines = vec![TextParagraph::plain(text, 20., false)];
    session.set_shape_paragraphs(1, id, lines).unwrap();
}

#[test]
fn a_copy_is_what_a_save_would_write() {
    let file = Package::plain();
    let mut session = file.import();
    write_text(&mut session, "Not saved yet");
    let copy = recovery::write(&session.without_history(), None).unwrap();
    assert_eq!(copy.bytes, write_pptx_bytes(&session).unwrap());
    assert!(copy.lost.is_empty());
    let back = again(&copy);
    assert_eq!(back.slide_count(), 3);
    let words = |session: &DeckSession| format!("{:?}", session.slides()[1].elements);
    assert!(words(&back).contains("Not saved yet"));

    // Only the background differs: the rest of the file is copied as it is.
    let mut session = file.import();
    let source = recovery::Source {
        bytes: file.bytes(),
        slides: session.slides().to_vec(),
    };
    session.set_slide_background(0, [12, 34, 56, 255]).unwrap();
    let copy = recovery::write(&session, Some(&source)).unwrap();
    let (before, after) = (Package::read(&source.bytes), Package::read(&copy.bytes));
    let differ = before
        .0
        .iter()
        .filter(|(path, data)| after.0.get(*path) != Some(*data));
    let differ: Vec<_> = differ.map(|(path, _)| path.as_str()).collect();
    assert_eq!(differ, ["ppt/slides/slide1.xml"]);
}

/// The bytes of the opened file are no good any more. The copy is made without them.
#[test]
fn a_file_that_cannot_be_read_is_no_start_for_a_copy() {
    let file = Package::plain();
    let mut session = file.import();
    let whole = file.bytes();
    let slides = session.slides().to_vec();
    session.set_slide_background(0, [12, 34, 56, 255]).unwrap();
    let mut without = Package::plain();
    without.0.remove("ppt/presentation.xml");
    for bytes in [whole[..whole.len() / 2].to_vec(), without.bytes(), vec![]] {
        let slides = slides.clone();
        let source = recovery::Source { bytes, slides };
        let copy = recovery::write(&session, Some(&source)).unwrap();
        let back = again(&copy);
        assert_eq!(back.slide_count(), 3);
        assert_eq!(back.slides()[0].background, [12, 34, 56, 255]);
    }
}

#[test]
fn a_presentation_that_is_too_large_to_save_still_has_a_copy() {
    let mut file = Package::plain();
    for name in ["one", "two"] {
        let part = noise(31 << 19);
        file.0.insert(format!("ppt/media/{name}.png"), part);
    }
    let mut session = file.import();
    let picture = image::RgbImage::from_raw(800, 800, noise(800 * 800 * 3)).unwrap();
    let mut png = std::io::Cursor::new(vec![]);
    picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let kind = ElementKind::Image {
        format: ImageFormat::Png,
        bytes: png.into_inner().into(),
        alt: "Noise".into(),
        crop: Default::default(),
        effects: Default::default(),
        lock_ratio: true,
    };
    session
        .add_element(0, Box2::new(10., 10., 90., 90.), kind)
        .unwrap();
    assert!(write_pptx_bytes(&session).is_err(), "too large for a file");

    let copy = recovery::write(&session, None).unwrap();
    assert!(open(&copy.bytes).is_err());
    assert!(copy.lost.is_empty());
    let back = again(&copy);
    let count = |session: &DeckSession| session.slides()[0].elements.len();
    assert_eq!(count(&back), count(&session));
}

#[test]
fn a_copy_names_what_it_has_not() {
    let main = "ppt/presentation.xml";
    let kind = "http://schemas.microsoft.com/office/2006/relationships/vbaProject";
    let file = Package::plain().part(main, "rIdMacros", kind, "ppt/vbaProject.bin", "macros");
    let mut session = file.import();
    write_text(&mut session, "Not saved yet");
    let copy = recovery::write(&session, None).unwrap();
    assert_eq!(copy.lost, [LossKind::Macros]);
    // Whoever has agreed to that once is not told again.
    session.accept_losses();
    let copy = recovery::write(&session, None).unwrap();
    assert!(copy.lost.is_empty());
}
