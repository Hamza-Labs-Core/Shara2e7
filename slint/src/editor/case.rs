// SPDX-License-Identifier: MPL-2.0
//! Small and capital letters of the chosen text.
use super::*;
use shara2e7_core::edit::{has_case, next_case};

impl State {
    /// The texts of the chosen objects and cells.
    pub(super) fn texts(&self) -> Vec<&[TextParagraph]> {
        let slide = self.current();
        slide
            .elements
            .iter()
            .filter(|el| self.chosen.contains(&el.id))
            .flat_map(|el| match &el.kind {
                ElementKind::Shape { paragraphs, .. } => vec![&paragraphs[..]],
                ElementKind::Table { rows, .. } => self
                    .picked(el)
                    .into_iter()
                    .map(|(row, col)| &rows[row].cells[col].paragraphs[..])
                    .collect(),
                _ => vec![],
            })
            .collect()
    }

    /// Whether a letter of the chosen text can be small or capital. Arabic
    /// letters can't.
    pub(super) fn has_case(&self) -> bool {
        match self.cased_part() {
            Some(part) => has_case(&self.letters_of(&part)),
            None => self.texts().into_iter().any(has_case),
        }
    }

    /// The case that a command gives to all of the chosen text.
    pub(super) fn case_of(&self, cmd: Command) -> Option<Case> {
        Some(match cmd {
            Command::SentenceCase => Case::Sentence,
            Command::LowerCase => Case::Lower,
            Command::UpperCase => Case::Upper,
            Command::WordCase => Case::Words,
            Command::ToggleCase => Case::Toggle,
            Command::NextCase => match self.cased_part() {
                Some(part) => next_case(&[&self.letters_of(&part)]),
                None => next_case(&self.texts()),
            },
            _ => return None,
        })
    }
}
