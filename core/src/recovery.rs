// SPDX-License-Identifier: MPL-2.0
//! A copy of a presentation with unsaved changes, for the case that the app does not get
//! to close. It is a PowerPoint file, whatever the presentation was opened from.
//!
//! A save may refuse: the new file would be too large to open again, or it cannot be put
//! together. A copy never does for these reasons. It then holds what the editor holds, and
//! names the rest.
use crate::{
    edit::{DeckSession, EditableSlide, KeptKind},
    loss::LossKind,
    write::{with_original_slides, write_pptx_bytes, write_roomy},
};
use anyhow::{Context, Result};
use std::panic::{AssertUnwindSafe, catch_unwind};

/// A copy of unsaved work.
#[derive(Debug, Clone)]
pub struct WorkCopy {
    pub bytes: Vec<u8>,
    /// What the opened file has and the copy has not. Empty if that is nothing the user
    /// has not accepted already.
    pub lost: Vec<LossKind>,
}

/// The opened file, and its slides as they were imported.
#[derive(Debug, Clone)]
pub struct Source {
    pub bytes: Vec<u8>,
    pub slides: Vec<EditableSlide>,
}

/// A mistake in the writer is no reason to lose the work either.
fn tried<T>(what: impl FnOnce() -> Result<T>) -> Result<T> {
    catch_unwind(AssertUnwindSafe(what)).unwrap_or_else(|_| Err(anyhow::anyhow!("it failed")))
}

/// Write a copy of `session`. `source` is there while a save would start from it.
pub fn write(session: &DeckSession, source: Option<&Source>) -> Result<WorkCopy> {
    if let Some(source) = source
        && let Ok(bytes) = tried(|| {
            with_original_slides(&source.bytes, &source.slides, session).context("not possible")
        })
    {
        let lost = vec![];
        return Ok(WorkCopy { bytes, lost });
    }
    let kinds = |session: &DeckSession| -> Vec<LossKind> {
        let losses = tried(|| Ok(session.losses()));
        // What cannot be told may be missing.
        losses.map_or(vec![LossKind::Other], |losses| {
            losses.iter().map(|loss| loss.kind).collect()
        })
    };
    // As a save writes it, or else without the limits of a save. What nobody can read
    // again is no copy.
    let whole = tried(|| write_pptx_bytes(session)).or_else(|_| tried(|| readable(session)));
    if let Ok(bytes) = whole {
        let lost = kinds(session);
        return Ok(WorkCopy { bytes, lost });
    }
    // Without what belongs to the opened file.
    let (plain, kept) = session.apart();
    let mut lost = kinds(session);
    lost.extend([LossKind::Design, LossKind::Other]);
    lost.extend(kept.into_iter().map(|kind| match kind {
        KeptKind::Chart => LossKind::Charts,
        KeptKind::Diagram => LossKind::SmartArt,
        KeptKind::Media => LossKind::Video,
        _ => LossKind::Other,
    }));
    lost.sort_unstable();
    lost.dedup();
    let bytes = tried(|| readable(&plain))?;
    Ok(WorkCopy { bytes, lost })
}

fn readable(session: &DeckSession) -> Result<Vec<u8>> {
    let bytes = write_roomy(session)?;
    open(&bytes)?;
    Ok(bytes)
}

/// Read a copy again. It is our own file, and may be larger than one that a save writes.
pub fn open(bytes: &[u8]) -> Result<crate::Deck> {
    crate::open_roomy(bytes)
}

/// The name of a loss in the note beside a copy. It never changes.
pub fn loss_name(kind: LossKind) -> String {
    format!("{kind:?}")
}

/// The loss with this name. One that only another version knows is [`LossKind::Other`].
pub fn loss_named(name: &str) -> LossKind {
    let mut known = LossKind::ALL.iter().copied();
    known
        .find(|kind| loss_name(*kind) == name)
        .unwrap_or(LossKind::Other)
}

/// Say what a copy does not have. Empty if it has everything.
pub fn message(lost: &[LossKind], rtl: bool) -> String {
    let missing = lost.iter().filter(|kind| **kind != LossKind::Picture);
    let missing: Vec<_> = missing.map(|kind| kind.name(rtl)).collect();
    let mut out = vec![];
    if !missing.is_empty() {
        let names = missing.join(" · ");
        out.push(if rtl {
            format!("ليس في النسخة كل ما في العرض. ينقصها: {names}")
        } else {
            format!("The copy does not have everything. Missing: {names}")
        });
    }
    if lost.contains(&LossKind::Picture) {
        out.push(
            if rtl {
                "بعض شرائح النسخة صور."
            } else {
                "Some slides are pictures in the copy."
            }
            .into(),
        );
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_presentation_can_be_written_without_the_file_it_is_from() {
        let deck = crate::open(include_bytes!("../../docs/Tideline.pptx")).unwrap();
        let picture = |_: &crate::Slide| anyhow::bail!("no slide of it becomes a picture");
        let (session, _) = DeckSession::import(&deck, picture).unwrap();
        let (plain, gone) = session.apart();
        let kept = session.slides().iter().flat_map(|slide| &slide.elements);
        let all = kept.count();
        let copy = open(&readable(&plain).unwrap()).unwrap();
        let (again, _) = DeckSession::import(&copy, picture).unwrap();
        assert_eq!(again.slide_count(), session.slide_count());
        let here = again.slides().iter().flat_map(|slide| &slide.elements);
        assert_eq!(here.count(), all - gone.len());
        for (a, b) in session.slides().iter().zip(again.slides()) {
            assert_eq!((&a.notes, a.hidden), (&b.notes, b.hidden));
        }
    }

    #[test]
    fn every_loss_has_a_name_of_its_own() {
        for kind in LossKind::ALL {
            assert_eq!(loss_named(&loss_name(kind)), kind);
        }
        assert_eq!(loss_named("Holograms"), LossKind::Other);
        let said = message(&[LossKind::Picture, LossKind::Macros], false);
        assert_eq!(
            said,
            "The copy does not have everything. Missing: Macros\nSome slides are pictures in the copy."
        );
        assert_eq!(message(&[], true), "");
    }
}
