// SPDX-License-Identifier: MPL-2.0
//! The guides people put on the slides themselves. They are for the whole
//! presentation, and PowerPoint keeps them in the file too.
use super::*;

/// How many guides a presentation can have.
pub const MAX_GUIDES: usize = 100;

/// A line across all slides that objects are pulled to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Guide {
    /// From the top to the bottom, or else from the left to the right.
    pub upright: bool,
    /// How far it is from the left or from the top.
    pub at: f32,
    /// Which one of the opened file it is.
    pub(crate) from: Option<usize>,
}

/// The guides, and whether they are shown.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Guides {
    pub(crate) lines: Vec<Guide>,
    pub(crate) shown: bool,
}

impl DeckSession {
    pub fn guides(&self) -> &[Guide] {
        &self.guides.lines
    }

    pub fn guides_shown(&self) -> bool {
        self.guides.shown
    }

    /// Show the guides or not. This is no edit, but it is saved with the next
    /// one, as in PowerPoint.
    pub fn show_guides(&mut self, shown: bool) {
        self.guides.shown = shown;
    }

    fn across_slide(&self, upright: bool) -> f32 {
        if upright { self.width } else { self.height }
    }

    /// Put a guide on the slides. It returns its place among the others.
    pub fn add_guide(&mut self, upright: bool, at: f32) -> Result<usize> {
        ensure!(self.guides.lines.len() < MAX_GUIDES, "too many guides");
        ensure!(
            (0. ..=self.across_slide(upright)).contains(&at),
            "a guide is on the slide"
        );
        self.push_undo();
        self.guides.lines.push(Guide {
            upright,
            at,
            from: None,
        });
        Ok(self.guides.lines.len() - 1)
    }

    /// Move a guide. One that is moved off the slide is deleted.
    pub fn move_guide(&mut self, which: usize, at: f32) -> Result<()> {
        ensure!(at.is_finite(), "invalid place");
        let guide = *self.guides.lines.get(which).context("no such guide")?;
        if !(0. ..=self.across_slide(guide.upright)).contains(&at) {
            return self.delete_guide(which);
        }
        if guide.at != at {
            self.push_undo();
            self.guides.lines[which].at = at;
        }
        Ok(())
    }

    pub fn delete_guide(&mut self, which: usize) -> Result<()> {
        ensure!(which < self.guides.lines.len(), "no such guide");
        self.push_undo();
        self.guides.lines.remove(which);
        Ok(())
    }
}
