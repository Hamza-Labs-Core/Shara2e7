// SPDX-License-Identifier: MPL-2.0
//! Small and capital letters of the chosen text.
use super::*;
use shara2e7_core::edit::{Case, has_case, next_case};

impl State {
    /// Whether a letter of the chosen objects or cells can be small or
    /// capital. Arabic letters can't.
    pub(super) fn has_case(&self) -> bool {
        let slide = self.current();
        slide
            .elements
            .iter()
            .filter(|el| self.chosen.contains(&el.id))
            .any(|el| match &el.kind {
                ElementKind::Shape { paragraphs, .. } => has_case(paragraphs),
                ElementKind::Table { rows, .. } => self
                    .picked(el)
                    .into_iter()
                    .any(|(row, col)| has_case(&rows[row].cells[col].paragraphs)),
                _ => false,
            })
    }

    /// The case that a command gives to all of the chosen text.
    pub(super) fn case_of(&self, cmd: Command) -> Option<Case> {
        Some(match cmd {
            Command::SentenceCase => Case::Sentence,
            Command::LowerCase => Case::Lower,
            Command::UpperCase => Case::Upper,
            Command::WordCase => Case::Words,
            Command::ToggleCase => Case::Toggle,
            Command::NextCase => next_case(self.first_text()?),
            _ => return None,
        })
    }
}
