// SPDX-License-Identifier: MPL-2.0
//! Small and capital letters of the chosen text, and the room between them.
use super::*;
use shara2e7_core::edit::{Case, can_space, has_case, next_case};

impl State {
    /// Whether a letter of the chosen objects or cells can be small or
    /// capital. Arabic letters can't.
    pub(super) fn has_case(&self) -> bool {
        self.any_text(has_case)
    }

    /// Whether the chosen text has letters that can stand further apart.
    /// Arabic letters are joined.
    pub(super) fn can_space(&self) -> bool {
        self.any_text(can_space)
    }

    fn any_text(&self, is: fn(&[TextParagraph]) -> bool) -> bool {
        let slide = self.current();
        slide
            .elements
            .iter()
            .filter(|el| self.chosen.contains(&el.id))
            .any(|el| match &el.kind {
                ElementKind::Shape { paragraphs, .. } => is(paragraphs),
                ElementKind::Table { rows, .. } => self
                    .picked(el)
                    .into_iter()
                    .any(|(row, col)| is(&rows[row].cells[col].paragraphs)),
                _ => false,
            })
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
            Command::NextCase => next_case(self.first_text()?),
            _ => return None,
        })
    }
}
