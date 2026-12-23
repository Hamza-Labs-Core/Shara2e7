// SPDX-License-Identifier: MPL-2.0
//! Small and capital letters of the chosen text, and the room between them.
use super::*;
use shara2e7_core::edit::{Case, can_space, has_case, next_case};

impl State {
    /// The texts of the chosen objects and cells.
    fn texts(&self) -> Vec<&[TextParagraph]> {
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

    /// Whether a letter of the chosen objects or cells can be small or
    /// capital. Arabic letters can't.
    pub(super) fn has_case(&self) -> bool {
        self.texts().into_iter().any(has_case)
    }

    /// Whether the chosen text has letters that can stand further apart.
    /// Arabic letters are joined.
    pub(super) fn can_space(&self) -> bool {
        self.texts().into_iter().any(can_space)
    }

    /// The room between the letters that a command gives, as in PowerPoint, in
    /// hundredths of a point.
    pub(super) fn spacing_of(cmd: Command) -> Option<i32> {
        Some(match cmd {
            Command::VeryTight => -300,
            Command::Tight => -150,
            Command::NormalSpacing => 0,
            Command::Loose => 300,
            Command::VeryLoose => 600,
            _ => return None,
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
            Command::NextCase => next_case(&self.texts()),
            _ => return None,
        })
    }
}
