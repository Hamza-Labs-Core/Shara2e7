// SPDX-License-Identifier: MPL-2.0
//! The texts of the slides for the one who checks the spelling, and a word in
//! place of another one.
use super::find::lines;
use super::{DeckSession, Found, Proofing, Spot, TextParagraph};
use anyhow::{Context, Result, ensure};
use std::ops::Range;

/// A paragraph, or the notes of a slide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passage {
    pub slide: usize,
    pub spot: Spot,
    /// The paragraph of the object; notes are one text.
    pub paragraph: usize,
    pub text: String,
    /// The languages, each with where it ends.
    languages: Vec<(usize, Proofing)>,
}

impl Passage {
    fn of(slide: usize, spot: Spot, paragraph: usize, p: &TextParagraph) -> Self {
        let mut end = 0;
        let mut languages: Vec<(usize, Proofing)> = vec![];
        for run in p.runs.iter().filter(|run| !run.text.is_empty()) {
            end += run.text.len();
            let mut own = run.proofing.clone();
            // The file fills it in by itself.
            own.off |= run.origin.is_field();
            match languages.last_mut() {
                Some(last) if last.1 == own => last.0 = end,
                _ => languages.push((end, own)),
            }
        }
        Self {
            slide,
            spot,
            paragraph,
            text: p.plain_text(),
            languages,
        }
    }

    /// The language of a word: that of its first letter. One that is not to be
    /// checked in a part of it is not checked at all.
    pub fn language(&self, word: &Range<usize>) -> Proofing {
        let first = self.languages.iter().position(|(end, _)| word.start < *end);
        let Some(first) = first else {
            return Proofing::default();
        };
        let mut language = self.languages[first].1.clone();
        for (i, (_, own)) in self.languages.iter().enumerate().skip(first + 1) {
            if self.languages[i - 1].0 >= word.end {
                break;
            }
            language.off |= own.off;
        }
        language
    }

    /// A place in this text.
    pub fn found(&self, range: Range<usize>) -> Found {
        Found {
            slide: self.slide,
            spot: self.spot,
            paragraph: self.paragraph,
            range,
        }
    }
}

impl DeckSession {
    /// The texts of a slide: first the objects from back to front, then the
    /// notes. Empty ones are left out.
    pub fn passages(&self, index: usize) -> Vec<Passage> {
        let Some(slide) = self.slide(index) else {
            return vec![];
        };
        let mut out = vec![];
        for (spot, paragraphs) in lines(slide) {
            let own = paragraphs.iter().enumerate();
            out.extend(own.map(|(i, p)| Passage::of(index, spot, i, p)));
        }
        out.push(Passage {
            slide: index,
            spot: Spot::Notes,
            paragraph: 0,
            text: slide.notes.clone(),
            languages: vec![],
        });
        out.retain(|passage| !passage.text.trim().is_empty());
        out
    }

    /// Put a word in place of another one, as one step. It has to be there
    /// still.
    pub fn correct(&mut self, found: &Found, was: &str, with: &str) -> Result<()> {
        let text = self.text_around(found).context("text not found")?;
        ensure!(text.get(found.range.clone()) == Some(was), "text not found");
        self.put(std::slice::from_ref(found), with)
    }
}
