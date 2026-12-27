// SPDX-License-Identifier: MPL-2.0
//! The texts of the slides for the one who checks the spelling, and a word in
//! place of another one.
use super::find::lines;
use super::{DeckSession, EditableSlide, Found, Proofing, Spot, TextParagraph, TextRun};
use crate::{
    keep::{Languages, languages},
    proofing::has_latin,
};
use anyhow::{Context, Result, ensure};
use std::{cell::OnceCell, ops::Range, sync::Arc};

/// The language of Latin letters, and that of Arabic ones, for text that does
/// not say its own.
type Usual = [Option<Arc<str>>; 2];

/// A paragraph, or the notes of a slide.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Passage {
    pub slide: usize,
    pub spot: Spot,
    /// The paragraph of the object; notes are one text.
    pub paragraph: usize,
    pub text: String,
    /// The languages, each with where it ends.
    languages: Languages,
    fields: Vec<Range<usize>>,
    usual: Usual,
}

impl Passage {
    fn of(slide: usize, spot: Spot, paragraph: usize, p: &TextParagraph, usual: Usual) -> Self {
        let mut end = 0;
        let mut own_languages = vec![];
        let mut fields = vec![];
        for run in &p.runs {
            if run.origin.is_field() {
                fields.push(end..end + run.text.len());
            }
            if run.text.is_empty() {
                continue;
            }
            end += run.text.len();
            let mut own = run.proofing.clone();
            // The file fills it in by itself.
            own.off |= run.origin.is_field();
            languages::add(&mut own_languages, end, own);
        }
        Self {
            slide,
            spot,
            paragraph,
            text: p.plain_text(),
            languages: own_languages,
            fields,
            usual,
        }
    }

    /// Ordinary text between fields. Even an empty field separates words.
    pub fn sections(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        crate::proofing::sections(&self.fields, self.text.len())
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

    /// The language for Latin letters, and the one for Arabic ones. What a
    /// text does not say is as in the text around it.
    pub fn tags<'a>(&'a self, own: &'a Proofing) -> (Option<&'a str>, Option<&'a str>) {
        let (latin, arabic) = own.tags();
        let [usual_latin, usual_arabic] = &self.usual;
        (
            latin.or(usual_latin.as_deref()),
            arabic.or(usual_arabic.as_deref()),
        )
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

fn runs(slide: &EditableSlide) -> impl Iterator<Item = &TextRun> {
    let paragraphs = lines(slide).flat_map(|(_, paragraphs)| paragraphs);
    paragraphs.flat_map(|p| &p.runs)
}

/// The languages that most of a text is in.
fn usual<'a>(runs: impl Iterator<Item = &'a TextRun>) -> Usual {
    let mut counts: [Vec<(Arc<str>, usize)>; 2] = Default::default();
    for run in runs {
        let Some(tag) = &run.proofing.language else {
            continue;
        };
        let arabic = run.proofing.tags().1.is_some();
        // Text that is not in this language says nothing about it.
        if !arabic && !has_latin(&run.text) {
            continue;
        }
        let known = &mut counts[usize::from(arabic)];
        match known.iter_mut().find(|(other, _)| other == tag) {
            Some((_, count)) => *count += run.text.len(),
            None => known.push((tag.clone(), run.text.len())),
        }
    }
    counts.map(|known| Some(known.into_iter().max_by_key(|(_, count)| *count)?.0))
}

/// What the first ones do not know is as in the others.
fn or(first: Usual, others: &Usual) -> Usual {
    let [latin, arabic] = first;
    [
        latin.or_else(|| others[0].clone()),
        arabic.or_else(|| others[1].clone()),
    ]
}

/// The languages of the notes of a slide.
fn of_notes(slide: &EditableSlide) -> Languages {
    match slide.origin.get() {
        Some(was) if was.notes == slide.notes => was.languages.clone(),
        Some(was) => languages::follow_on(&was.notes, &was.languages, &slide.notes),
        None => vec![],
    }
}

/// The part of `was` that is another one in `with`, and what is there. It has
/// at least one letter, so that new ones look like the letter beside them.
fn changed<'a>(was: &str, with: &'a str) -> (Range<usize>, &'a str) {
    let same = |(a, b): &(char, char)| a == b;
    let length = |c: (char, char)| c.0.len_utf8();
    let start: usize = was
        .chars()
        .zip(with.chars())
        .take_while(same)
        .map(length)
        .sum();
    let end: usize = was[start..]
        .chars()
        .rev()
        .zip(with[start..].chars().rev())
        .take_while(same)
        .map(length)
        .sum();
    let (mut start, mut last) = (start, was.len() - end);
    let mut tail = end;
    if start == last && was != with {
        if let Some(before) = was[..start].chars().next_back() {
            start -= before.len_utf8();
        } else if let Some(after) = was[last..].chars().next() {
            last += after.len_utf8();
            tail -= after.len_utf8();
        }
    }
    (start..last, &with[start..with.len() - tail])
}

impl DeckSession {
    /// The texts of a slide: first the objects from back to front, then the
    /// notes. Empty ones are left out.
    pub fn passages(&self, index: usize) -> Vec<Passage> {
        self.passages_of(index..index + 1, true)
    }

    /// The texts of a slide without its notes.
    pub fn shown_passages(&self, index: usize) -> Vec<Passage> {
        self.passages_of(index..index + 1, false)
    }

    /// The texts of all slides, with the notes.
    pub fn all_passages(&self) -> Vec<Passage> {
        self.passages_of(0..self.slide_count(), true)
    }

    fn passages_of(&self, slides: Range<usize>, notes: bool) -> Vec<Passage> {
        // Only a slide that does not know has to ask the others.
        let whole = OnceCell::new();
        let whole = || {
            whole.get_or_init(|| {
                let most = usual(self.slides().iter().flat_map(runs));
                let mut origins = self.slides().iter().filter_map(|slide| slide.origin.get());
                let language = origins.find_map(|origin| origin.language.clone());
                let new = Proofing {
                    language,
                    off: false,
                };
                let (latin, arabic) = new.tags();
                or(most, &[latin.map(Arc::from), arabic.map(Arc::from)])
            })
        };
        let mut out = vec![];
        for index in slides {
            let Some(slide) = self.slide(index) else {
                continue;
            };
            let mut own = usual(runs(slide));
            if own.iter().any(Option::is_none) {
                own = or(own, whole());
            }
            for (spot, paragraphs) in lines(slide) {
                let texts = paragraphs.iter().enumerate();
                out.extend(texts.map(|(i, p)| Passage::of(index, spot, i, p, own.clone())));
            }
            if notes && !slide.notes.is_empty() {
                out.push(Passage {
                    slide: index,
                    spot: Spot::Notes,
                    paragraph: 0,
                    text: slide.notes.clone(),
                    languages: of_notes(slide),
                    fields: vec![],
                    usual: own,
                });
            }
        }
        out.retain(|passage| !passage.text.trim().is_empty());
        out
    }

    /// Put a word in place of another one, as one step. It has to be there
    /// still. Letters that stay keep their look.
    pub fn correct(&mut self, found: &Found, was: &str, with: &str) -> Result<()> {
        let text = self.text_around(found).context("text not found")?;
        ensure!(text.get(found.range.clone()) == Some(was), "text not found");
        let (part, with) = changed(was, with);
        let start = found.range.start;
        let part = Found {
            range: start + part.start..start + part.end,
            ..found.clone()
        };
        self.put(&[part], with)
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_letters_that_differ_change() {
        for (was, with, part, new) in [
            ("harbuor", "harbour", 4..6, "ou"),
            ("harbor", "harbour", 4..5, "ou"),
            ("arbour", "harbour", 0..1, "ha"),
            ("harbourr", "harbour", 7..8, ""),
            ("aa", "a", 1..2, ""),
            ("a", "aa", 0..1, "aa"),
            ("cafe", "café", 3..4, "é"),
            ("السفيننة", "السفينة", 12..14, ""),
            ("same", "same", 4..4, ""),
            ("teh", "The", 0..3, "The"),
        ] {
            assert_eq!(changed(was, with), (part, new), "{was} {with}");
            let mut now = was.to_owned();
            let (part, new) = changed(was, with);
            now.replace_range(part, new);
            assert_eq!(now, with);
        }
    }
}
