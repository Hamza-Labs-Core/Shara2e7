// SPDX-License-Identifier: MPL-2.0
use anyhow::Result;
use shara2e7_core::{
    Box2,
    edit::{
        DeckSession, ElementKind, ImageFormat, ShapeKind, SlideAspect, SlideLayoutKind,
        TextParagraph,
        compare::{Kind, Review},
    },
    open,
    write::{PowerPointFormat, patch_powerpoint, write_pptx_bytes},
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;

// Synthetic CFB v3, all three streams inside the mini stream. Its document
// has one master, a listed Windows-1256 title, UTF-16 ellipse, PNG, OfficeArt
// table group and notes page. No dependency on a local Office installation.
const BINARY: &[u8] = include_bytes!("fixtures/legacy.ppt");
fn read(bytes: &[u8]) -> Result<DeckSession> {
    // Converting a binary deck validates text layout during the initial open.
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let (session, flattened) =
        DeckSession::import(&open(bytes)?, |_| anyhow::bail!("unexpected raster"))?;
    assert!(!flattened);
    Ok(session)
}

fn sdk(name: &str, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = std::env::var_os("PPTX_OUT") {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(std::path::Path::new(&dir).join(name), bytes)?;
    }
    Ok(())
}

#[test]
fn legacy_to_editable_ooxml() -> Result<()> {
    let mut session = read(BINARY)?;
    assert_eq!((session.width(), session.height()), (960., 720.));
    let s = &session.slides()[0];
    assert_eq!(s.notes, "Speaker notes");
    assert_eq!(s.background, [0xe2, 0xf1, 0xfe, 255]);
    assert!(
        matches!(&s.elements[0].kind,ElementKind::Shape{paragraphs,..} if paragraphs[0].rtl && paragraphs[0].plain_text()=="مرحبا")
    );
    assert!(
        matches!(&s.elements[1].kind,ElementKind::Shape{paragraphs,shape:ShapeKind::Ellipse,..} if paragraphs[0].plain_text()=="نص عربي")
    );
    assert!(matches!(
        s.elements[2].kind,
        ElementKind::Image {
            format: ImageFormat::Png,
            ..
        }
    ));
    assert!(matches!(&s.elements[3].kind,ElementKind::Table{rows,..} if rows[0].cells.len()==2));
    assert!(
        patch_powerpoint(
            BINARY,
            session.slides(),
            &session,
            PowerPointFormat::Presentation
        )
        .is_none()
    );
    session.set_slide_notes(0, "Updated".into())?;
    let zip = write_pptx_bytes(&session)?;
    assert!(zip.starts_with(b"PK"));
    sdk("converted-legacy.pptx", &zip)?;
    let edited = read(&zip)?;
    assert_eq!(edited.slides()[0].notes, "Updated");
    assert_eq!(edited.slides()[0].elements.len(), 4);
    Ok(())
}

#[test]
fn truncated_cyclic_and_overlong_input_is_refused() -> Result<()> {
    // A failure unrelated to the mutations must not make this test pass.
    read(BINARY)?;
    for len in (0..BINARY.len()).step_by(31) {
        assert!(open(&BINARY[..len]).is_err());
    }
    for (offset, value) in [
        (516, 1),         // FAT directory chain points back to itself.
        (1536, 0),        // Current User mini chain points to itself.
        (3433, 1177),     // UserEditAtom.offsetLastEdit points to itself.
        (2244, u32::MAX), // DocumentContainer extent.
        (2252, u32::MAX), // Nested DocumentAtom extent.
        (44, u32::MAX),   // FAT count.
    ] {
        let mut input = BINARY.to_vec();
        input[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        assert!(open(&input).is_err(), "corruption at byte {offset}");
    }
    Ok(())
}

fn sample(names: &[&str]) -> Result<DeckSession> {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let mut d = DeckSession::new_blank(SlideAspect::Standard4x3)?;
    for (i, name) in names.iter().enumerate() {
        if i > 0 {
            d.add_slide(None, SlideLayoutKind::Blank, false)?;
        }
        d.add_element(
            i,
            Box2::new(20., 20., 250., 100.),
            ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: vec![TextParagraph::plain(*name, 18., true)],
            },
        )?;
    }
    d.mark_clean();
    Ok(d)
}
#[test]
fn compare_normalizes_only_marks_and_each_edit_undoes() -> Result<()> {
    let mut d = sample(&["سَلام", "Second"])?;
    let mut other = sample(&["سلام", "Second"])?;
    assert_eq!(
        Review::new(&d, other.clone(), false).changes()[0].kind,
        Kind::Text
    );
    assert!(Review::new(&d, other.clone(), true).changes().is_empty());
    other.set_slide_notes(1, "speaker".into())?;
    other.set_slide_hidden(1, true)?;
    other.move_slide(1, 0)?;
    let mut changes = Review::new(&d, other, true);
    let kinds: Vec<_> = changes.changes().iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [Kind::MoveSlide, Kind::Notes, Kind::Visibility]);
    changes.accept(&mut d, 0)?;
    changes.accept(&mut d, 1)?;
    // Reject the third proposal by leaving it unapplied.
    assert!(!d.slides()[0].hidden);
    assert!(d.undo());
    assert!(d.slides()[0].notes.is_empty());
    assert!(d.redo());
    let zip = write_pptx_bytes(&d)?;
    sdk("reviewed.pptx", &zip)?;
    let saved = read(&zip)?;
    assert_eq!(saved.slides()[0].notes, "speaker");
    assert!(!saved.slides()[0].hidden);
    Ok(())
}
#[test]
fn additions_do_not_make_every_later_slide_move() -> Result<()> {
    let mut d = sample(&["First", "Second"])?;
    let mut other = sample(&["First", "Middle", "Second"])?;
    let id = other.slides()[2].elements[0].id;
    other.move_element(2, id, 12., 0.)?;
    let mut diff = Review::new(&d, other, false);
    let kinds: Vec<_> = diff.changes().iter().map(|c| c.kind).collect();
    assert_eq!(kinds, [Kind::InsertSlide, Kind::Object]);
    diff.accept(&mut d, 0)?;
    diff.accept(&mut d, 1)?;
    assert_eq!(d.slides()[2].elements[0].bounds.x, 32.);
    assert_eq!(read(&write_pptx_bytes(&d)?)?.slide_count(), 3);
    let mut deletion = Review::new(&d, sample(&["First", "Second"])?, false);
    let remove = deletion
        .changes()
        .iter()
        .position(|c| c.kind == Kind::RemoveSlide)
        .unwrap();
    deletion.accept(&mut d, remove)?;
    assert_eq!(d.slide_count(), 2);
    assert!(d.undo());
    assert_eq!(d.slide_count(), 3);
    Ok(())
}

#[test]
fn review_objects_and_background_independently() -> Result<()> {
    use shara2e7_core::edit::Stack;
    let mut deck = sample(&["First"])?;
    let text_id = deck.slides()[0].elements[0].id;
    let mut proposal = deck.clone();
    let shape = proposal.add_element(
        0,
        Box2::new(180., 120., 60., 40.),
        ElementKind::Shape {
            shape: ShapeKind::Ellipse,
            fill: Some([24, 60, 100, 255]),
            stroke: None,
            paragraphs: vec![],
        },
    )?;
    proposal.set_slide_background(0, [12, 34, 56, 255])?;
    let mut review = Review::new(&deck, proposal.clone(), false);
    assert_eq!(review.changes()[0].kind, Kind::Backdrop);
    assert_eq!(review.changes()[1].kind, Kind::InsertObject);
    review.accept(&mut deck, 1)?;
    assert_ne!(deck.slides()[0].background, proposal.slides()[0].background);
    assert!(deck.undo());
    assert_eq!(deck.slides()[0].elements.len(), 1);
    assert!(deck.redo());
    review.accept(&mut deck, 0)?;

    proposal.stack_elements(0, &[shape], Stack::Back)?;
    let mut order = Review::new(&deck, proposal.clone(), false);
    assert_eq!(order.changes().len(), 1);
    assert_eq!(order.changes()[0].kind, Kind::MoveObject);
    order.accept(&mut deck, 0)?;
    assert_eq!(deck.slides()[0].elements[1].id, text_id);

    proposal.set_shape_paragraphs(0, text_id, vec![TextParagraph::plain("Revised", 18., true)])?;
    let mut words = Review::new(&deck, proposal.clone(), false);
    assert_eq!(words.changes()[0].kind, Kind::Text);
    words.accept(&mut deck, 0)?;
    assert!(
        Review::new(&deck, proposal.clone(), false)
            .changes()
            .is_empty()
    );
    proposal.delete_element(0, shape)?;
    let mut remove = Review::new(&deck, proposal, false);
    assert_eq!(remove.changes()[0].kind, Kind::RemoveObject);
    remove.accept(&mut deck, 0)?;
    let bytes = write_pptx_bytes(&deck)?;
    sdk("reviewed-objects.pptx", &bytes)?;
    let saved = read(&bytes)?;
    assert_eq!(saved.slides()[0].elements.len(), 1);
    assert_eq!(saved.slides()[0].background, [12, 34, 56, 255]);
    assert!(
        matches!(&saved.slides()[0].elements[0].kind,ElementKind::Shape{paragraphs,..} if paragraphs[0].plain_text()=="Revised")
    );
    Ok(())
}
