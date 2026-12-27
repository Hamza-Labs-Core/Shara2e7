// SPDX-License-Identifier: MPL-2.0
use shara2e7_core::{
    edit::{DeckSession, OutlineEdit::*, SlideAspect, SlideLayoutKind},
    open,
    write::{write_odp_bytes, write_pptx_bytes},
};
#[cfg(not(feature = "bundled-fonts"))]
mod common;

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

#[test]
fn sparse_drop_is_stable_and_atomic() -> anyhow::Result<()> {
    let mut deck = blank();
    for i in 1..6 {
        deck.add_slide(Some(i - 1), SlideLayoutKind::Blank, false)?;
    }
    let ids = |d: &DeckSession| d.slides().iter().map(|s| s.id).collect::<Vec<_>>();
    let original = ids(&deck);
    let order = |indices: &[usize]| indices.iter().map(|i| original[*i]).collect::<Vec<_>>();
    assert_eq!(deck.drop_slides(&[1, 3], 5)?, 4);
    assert_eq!(ids(&deck), order(&[0, 2, 4, 5, 1, 3]));
    assert!(deck.undo());
    assert_eq!(ids(&deck), original);
    assert!(deck.redo());
    assert_eq!(deck.drop_slides(&[4, 5], 0)?, 0);
    assert_eq!(ids(&deck), order(&[1, 3, 0, 2, 4, 5]));
    let unchanged = ids(&deck);
    for invalid in [&[][..], &[0, 0], &[2, 1], &[6]] {
        assert!(deck.drop_slides(invalid, 0).is_err());
    }
    assert!(deck.drop_slides(&[1], 6).is_err());
    deck.drop_slides(&[1, 3], 3)?;
    assert_eq!(ids(&deck), unchanged);
    assert!(deck.undo());
    assert_eq!(ids(&deck), order(&[0, 2, 4, 5, 1, 3]));
    Ok(())
}

#[test]
fn outline_levels_moves_and_undo() -> anyhow::Result<()> {
    let mut deck = blank();
    deck.edit_outline(0, 0, Text("Title"), false)?;
    deck.edit_outline(0, 0, Insert, false)?;
    deck.edit_outline(0, 1, Text("One"), false)?;
    deck.edit_outline(0, 1, Insert, false)?;
    deck.edit_outline(0, 2, Text("Two"), false)?;
    for _ in 0..10 {
        deck.edit_outline(0, 2, Demote, false)?;
    }
    assert_eq!(deck.edit_outline(0, 2, Earlier, false)?, (0, 1));
    let line = |d: &DeckSession| d.slides()[0].outline_lines().nth(1).unwrap();
    assert_eq!(line(&deck), (9, "Two".into()));
    deck.edit_outline(0, 1, Promote, false)?;
    assert_eq!(line(&deck).0, 8);
    deck.edit_outline(0, 1, Remove, false)?;
    assert_eq!(line(&deck), (1, "One".into()));
    assert!(deck.undo());
    assert_eq!(line(&deck), (8, "Two".into()));
    assert!(deck.edit_outline(0, 99, Remove, false).is_err());
    Ok(())
}

#[test]
fn bilingual_outline_order_and_notes_reopen_in_both_formats() -> anyhow::Result<()> {
    let mut deck = blank();
    deck.edit_outline(0, 0, Text("Last"), false)?;
    deck.add_slide(Some(0), SlideLayoutKind::Blank, true)?;
    deck.edit_outline(1, 0, Text("عنوان"), true)?;
    deck.edit_outline(1, 0, Insert, true)?;
    deck.edit_outline(1, 1, Text("أولاً"), true)?;
    deck.edit_outline(1, 1, Insert, false)?;
    deck.edit_outline(1, 2, Text("Detail & example"), false)?;
    deck.edit_outline(1, 2, Demote, false)?;
    deck.set_slide_notes(1, "ملاحظات\nSpeaker & audience".into())?;
    assert_eq!(deck.edit_outline(1, 0, Earlier, true)?, (0, 0));
    for data in [write_pptx_bytes(&deck)?, write_odp_bytes(&deck, None)?] {
        let (read, flattened) =
            DeckSession::import(&open(&data)?, |_| panic!("unexpected raster"))?;
        assert!(!flattened);
        assert_eq!(read.slide_count(), 2);
        for (before, after) in deck.slides().iter().zip(read.slides()) {
            assert_eq!(before.notes, after.notes);
            assert_eq!(
                before.outline_lines().collect::<Vec<_>>(),
                after.outline_lines().collect::<Vec<_>>()
            );
        }
    }
    Ok(())
}

#[test]
fn default_slides_end_after_the_common_slide_data() -> anyhow::Result<()> {
    use std::io::{Cursor, Read};
    let mut deck = blank();
    deck.add_slide(Some(0), SlideLayoutKind::TitleAndContent, true)?;
    let mut pptx = zip::ZipArchive::new(Cursor::new(write_pptx_bytes(&deck)?))?;
    for name in ["ppt/slides/slide1.xml", "ppt/slides/slide2.xml"] {
        let mut xml = String::new();
        pptx.by_name(name)?.read_to_string(&mut xml)?;
        assert!(xml.ends_with("</p:cSld></p:sld>"), "{name}");
    }
    Ok(())
}
