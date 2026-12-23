// SPDX-License-Identifier: MPL-2.0
//! Finding text the way people type it: without the marks, the stretched
//! lines and the kinds of alef that Arabic is written with, unless asked for.
use crate::{Slide, typography::TextLine};
use rosoom_core::Box2;
use std::ops::Range;

/// What to look for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Find {
    pub text: String,
    pub match_case: bool,
    pub whole_words: bool,
    /// Letters only match when they are written the same, with their marks.
    pub exact: bool,
}

/// Signs written on, below or after a letter.
fn is_mark(c: char) -> bool {
    matches!(c,
        '\u{0610}'..='\u{061A}'
        | '\u{064B}'..='\u{065F}'
        | '\u{0670}'
        | '\u{06D6}'..='\u{06DC}'
        | '\u{06DF}'..='\u{06E4}'
        | '\u{06E7}' | '\u{06E8}'
        | '\u{06EA}'..='\u{06ED}'
        | '\u{08D3}'..='\u{08E1}'
        | '\u{08E3}'..='\u{08FF}')
}

/// Signs without a shape of their own, and the stretched line (tatweel).
fn is_silent(c: char) -> bool {
    is_mark(c)
        || matches!(c,
            '\u{0640}' | '\u{00AD}' | '\u{034F}' | '\u{061C}' | '\u{FEFF}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2069}')
}

fn same_letter(c: char) -> char {
    match c {
        'أ' | 'إ' | 'آ' | 'ٱ' | 'ٲ' | 'ٳ' => 'ا',
        // Persian and Urdu keyboards have their own signs for these.
        'ی' => 'ي',
        'ک' => 'ك',
        '٠'..='٩' => char::from(b'0' + (c as u32 - '٠' as u32) as u8),
        '۰'..='۹' => char::from(b'0' + (c as u32 - '۰' as u32) as u8),
        '\u{00A0}' | '\u{202F}' => ' ',
        '\u{2018}' | '\u{2019}' => '\'',
        '\u{201C}' | '\u{201D}' => '"',
        c => c,
    }
}

/// Text as it is compared, and where each letter of it comes from.
struct Folded {
    text: String,
    /// Where a letter starts here, and the letter of the text it comes from.
    letters: Vec<(usize, Range<usize>)>,
}

impl Folded {
    fn new(text: &str, find: &Find) -> Self {
        let mut out = Self {
            text: String::with_capacity(text.len()),
            letters: vec![],
        };
        for (at, c) in text.char_indices() {
            if !find.exact && is_silent(c) {
                continue;
            }
            out.letters.push((out.text.len(), at..at + c.len_utf8()));
            let c = if find.exact { c } else { same_letter(c) };
            if find.match_case {
                out.text.push(c);
            } else {
                // The two small sigmas are one letter.
                let lower = c.to_lowercase();
                out.text
                    .extend(lower.map(|c| if c == 'ς' { 'σ' } else { c }));
            }
        }
        out
    }

    /// The text behind a part of the folded text, if it is whole letters.
    fn source(&self, part: Range<usize>) -> Option<Range<usize>> {
        let at = |pos| self.letters.binary_search_by_key(&pos, |(at, _)| *at);
        let first = at(part.start).ok()?;
        let last = if part.end == self.text.len() {
            self.letters.len()
        } else {
            at(part.end).ok()?
        };
        Some(self.letters[first].1.start..self.letters.get(last.checked_sub(1)?)?.1.end)
    }
}

/// Something to find, ready to be looked for in many texts.
pub(crate) struct Needle<'a> {
    find: &'a Find,
    text: String,
}

impl<'a> Needle<'a> {
    /// None when there is nothing to look for.
    pub(crate) fn new(find: &'a Find) -> Option<Self> {
        let text = Folded::new(&find.text, find).text;
        (!text.is_empty()).then_some(Self { find, text })
    }

    /// The places in some text, from its start to its end.
    pub(crate) fn places(&self, text: &str) -> Vec<Range<usize>> {
        let folded = Folded::new(text, self.find);
        let mut out: Vec<Range<usize>> = vec![];
        let mut from = 0;
        while let Some(at) = folded.text[from..].find(&self.text) {
            let at = from + at;
            let end = at + self.text.len();
            let place = folded.source(at..end).map(|mut place| {
                // The marks of the last letter belong to it.
                if !self.find.exact {
                    let rest = text[place.end..].chars();
                    place.end += rest
                        .take_while(|c| is_mark(*c))
                        .map(char::len_utf8)
                        .sum::<usize>();
                }
                place
            });
            match place.filter(|place| !self.find.whole_words || is_word(text, place)) {
                Some(place) => {
                    out.push(place);
                    from = end;
                }
                // Inside of a longer word there can be a later one.
                None => {
                    let step = folded.text[at..].chars().next().map_or(1, char::len_utf8);
                    from = at + step;
                }
            }
        }
        out
    }
}

fn is_word(text: &str, place: &Range<usize>) -> bool {
    let letter = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    !letter(text[..place.start].chars().rev().find(|c| !is_silent(*c)))
        && !letter(text[place.end..].chars().find(|c| !is_silent(*c)))
}

/// Found text on a drawn slide.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    /// The text it is in, without a bullet or number before it.
    pub text: String,
    /// Where it starts in this text.
    pub start: usize,
    /// One box for each line and direction the found text runs in.
    pub areas: Vec<Box2>,
}

impl Slide {
    /// Where the slide shows the text, in the order it was drawn.
    pub fn marks(&self, find: &Find) -> Vec<Mark> {
        let Some(needle) = Needle::new(find) else {
            return vec![];
        };
        let mut out = vec![];
        for lines in self.lines.chunk_by(|a, b| a.paragraph == b.paragraph) {
            let TextLine {
                paragraph, start, ..
            } = lines[0];
            let Some(text) = self
                .paragraphs
                .get(paragraph)
                .and_then(|p| p.text.get(start..))
            else {
                continue;
            };
            for place in needle.places(text) {
                let areas: Vec<_> = lines
                    .iter()
                    .flat_map(|line| line.areas(place.clone()))
                    .collect();
                if !areas.is_empty() {
                    out.push(Mark {
                        text: text.to_owned(),
                        start: place.start,
                        areas,
                    });
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places<'a>(text: &'a str, find: &Find) -> Vec<&'a str> {
        let needle = Needle::new(find).unwrap();
        needle
            .places(text)
            .into_iter()
            .map(|place| &text[place])
            .collect()
    }
    fn find(text: &str) -> Find {
        Find {
            text: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn arabic_is_found_without_its_marks() {
        let text = "أَحْمَد وأحمد واحمد وأحـــمد";
        assert_eq!(
            places(text, &find("احمد")),
            ["أَحْمَد", "أحمد", "احمد", "أحـــمد"]
        );
        assert_eq!(places(text, &find("أحْمد")).len(), 4);
        let exact = Find {
            exact: true,
            ..find("أحمد")
        };
        assert_eq!(places(text, &exact), ["أحمد"]);
        // The marks of the last letter go with it.
        assert_eq!(places("كِتَابٌ جديد", &find("كتاب")), ["كِتَابٌ"]);
        // These are other words.
        assert!(places("على", &find("علي")).is_empty());
        assert!(places("مدرسه", &find("مدرسة")).is_empty());
        assert_eq!(places("کتاب ایران", &find("كتاب")), ["کتاب"]);
        assert_eq!(places("عام ٢٠٢٧", &find("2027")), ["٢٠٢٧"]);
        assert_eq!(places("عام 2027", &find("٢٠٢٧")), ["2027"]);
        // Direction signs do not split a word.
        assert_eq!(places("م\u{200F}رفأ", &find("مرفا")), ["م\u{200F}رفأ"]);
    }

    #[test]
    fn case_and_whole_words() {
        assert_eq!(places("Tide tides TIDE", &find("tide")).len(), 3);
        let case = Find {
            match_case: true,
            ..find("tide")
        };
        assert_eq!(places("Tide tides TIDE", &case), ["tide"]);
        let whole = Find {
            whole_words: true,
            ..find("tide")
        };
        assert_eq!(
            places("Tides, tide_1 tide. (TIDE)", &whole),
            ["tide", "TIDE"]
        );
        let whole = Find {
            whole_words: true,
            ..find("بحر")
        };
        assert_eq!(places("البحر بحرٌ بحرية", &whole), ["بحرٌ"]);
        assert_eq!(places("don\u{2019}t", &find("don't")), ["don\u{2019}t"]);
        assert_eq!(places("a\u{A0}b", &find("a b")), ["a\u{A0}b"]);
    }

    #[test]
    fn letters_that_change_their_length_stay_whole() {
        // The small form of this one is two letters.
        assert_eq!(places("İstanbul", &find("istanbul")).len(), 0);
        assert_eq!(places("İstanbul", &find("stanbul")), ["stanbul"]);
        assert_eq!(places("xİ", &find("i")), Vec::<&str>::new());
        assert_eq!(places("ΣΟΦΟΣ σοφος σοφός", &find("σοφοσ")).len(), 2);
        assert_eq!(places("👩‍🚀 up", &find("up")), ["up"]);
    }

    #[test]
    fn nothing_and_overlaps() {
        assert!(Needle::new(&find("")).is_none());
        assert!(Needle::new(&find("\u{64B}\u{640}")).is_none());
        let mark = Find {
            exact: true,
            ..find("\u{640}")
        };
        assert_eq!(places("مـــرفأ", &mark).len(), 3);
        assert_eq!(places("aaaa", &find("aa")).len(), 2);
        assert!(places("", &find("a")).is_empty());
        // Many near misses stay quick.
        let whole = Find {
            whole_words: true,
            ..find(&"a".repeat(200))
        };
        assert!(places(&"a".repeat(60_000), &whole).is_empty());
    }
}
