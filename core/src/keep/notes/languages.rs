// SPDX-License-Identifier: MPL-2.0
//! The languages of the notes of a slide, which the app keeps as plain text.
use super::{follow, lines_of};
use crate::{Element, N, edit::Proofing};

/// The languages of a text, each with where it ends.
pub(crate) type Languages = Vec<(usize, Proofing)>;

/// Say in which language a text is from the end of the last part up to here.
pub(crate) fn add(languages: &mut Languages, end: usize, own: Proofing) {
    match languages.last_mut() {
        Some(last) if last.1 == own => last.0 = end,
        _ => languages.push((end, own)),
    }
}

/// The text of these paragraphs, and its languages.
pub(crate) fn read<'a>(paragraphs: impl Iterator<Item = N<'a>>) -> (String, Languages) {
    let mut text = String::new();
    let mut languages = vec![];
    for (i, line) in paragraphs.flat_map(lines_of).enumerate() {
        if i > 0 {
            text.push('\n');
        }
        for (run, words) in line.runs {
            if words.is_empty() {
                continue;
            }
            text.push_str(&words);
            let look = run.child("rPr");
            let mut own = Proofing::read(look.a("lang"), look.a("noProof"));
            // The file fills in a field by itself.
            own.off |= run.tag() != "r";
            add(&mut languages, text.len(), own);
        }
    }
    (text, languages)
}

/// The languages of notes that were edited. Words that are still there keep
/// theirs, and new ones are in the language of the text before them.
pub(crate) fn follow_on(old: &str, languages: &[(usize, Proofing)], new: &str) -> Languages {
    let Some((_, first)) = languages.first() else {
        return vec![];
    };
    let mut parts = languages.iter().enumerate();
    let mut part = parts.next();
    let mut of = vec![];
    for (at, _) in old.char_indices() {
        while let Some((_, (end, _))) = part
            && at >= *end
        {
            part = parts.next();
        }
        of.push(part.map(|(i, _)| i));
    }
    let letters: Vec<char> = new.chars().collect();
    let was = follow::same_words(&old.chars().collect::<Vec<_>>(), &letters);
    let mut out = vec![];
    let mut now = first.clone();
    let mut end = 0;
    for (letter, was) in letters.into_iter().zip(was) {
        end += letter.len_utf8();
        let own = match was.and_then(|at| of[at]) {
            Some(i) => languages[i].1.clone(),
            // Nobody said that new words are not to be checked.
            None => Proofing {
                language: now.language.clone(),
                off: now.off && !letter.is_alphanumeric(),
            },
        };
        now = own.clone();
        add(&mut out, end, own);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(language: &str, off: &str) -> Proofing {
        Proofing::read(language, off)
    }

    #[test]
    fn new_words_are_in_the_language_of_those_before_them() {
        let old = "Bonjour à tous, dear all";
        let french = "Bonjour à tous, ".len();
        let was = vec![(french, of("fr-FR", "")), (old.len(), of("en-GB", "1"))];
        assert_eq!(follow_on(old, &was, old), was);
        let new = "Bonjour à vous tous, my dear all";
        let my = new.find("dear").unwrap();
        assert_eq!(
            follow_on(old, &was, new),
            [(my, of("fr-FR", "")), (new.len(), of("en-GB", "1"))]
        );
        // At the start there is nothing before them.
        let new = "Ah, dear all";
        let now = follow_on(old, &was, new);
        assert_eq!(now[0].1, of("fr-FR", ""));
        assert_eq!(now.last().unwrap(), &(new.len(), of("en-GB", "1")));
        assert!(follow_on("", &[], "Bonjour").is_empty());
        assert!(follow_on(old, &was, "").is_empty());
    }
}
