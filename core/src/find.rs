// SPDX-License-Identifier: MPL-2.0
//! Finding text the way people type it: without the marks, the stretched
//! lines and the kinds of alef that Arabic is written with, unless asked for.
use crate::{Slide, typography::TextLine};
use rosoom_core::Box2;
use std::{ops::Range, sync::Arc};

/// Text kept in the original file, outside editable paragraphs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Source {
    Chart,
    SmartArt,
    Picture,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Region {
    pub text: String,
    pub source: Source,
    pub relative: Box2,
}

#[derive(Default)]
pub(crate) struct Regions(pub Vec<Region>);
impl Regions {
    pub fn add(&mut self, source: Source, text: &str, frame: Box2, b: Box2, room: &mut usize) {
        if text.trim().is_empty() {
            return;
        }
        let Some(left) = room.checked_sub(text.len() + std::mem::size_of::<Region>()) else {
            return;
        };
        *room = left;
        let mut relative = Box2::new(
            (b.x - frame.x) / frame.w,
            (b.y - frame.y) / frame.h,
            b.w / frame.w,
            b.h / frame.h,
        );
        if !(relative.x >= 0.
            && relative.y >= 0.
            && relative.w > 0.
            && relative.h > 0.
            && relative.x + relative.w <= 1.001
            && relative.y + relative.h <= 1.001)
        {
            relative = Box2::new(0., 0., 1., 1.);
        }
        self.0.push(Region {
            text: text.into(),
            source,
            relative,
        });
    }
}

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
pub(crate) fn is_mark(c: char) -> bool {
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

/// Signs that choose between two looks of the letter before them.
fn is_variant(c: char) -> bool {
    matches!(c, '\u{FE00}'..='\u{FE0F}')
}

/// Signs that make another letter or picture of the one before them.
fn joins(c: char) -> bool {
    is_mark(c)
        || is_variant(c)
        || matches!(c,
            '\u{0300}'..='\u{034E}' | '\u{0350}'..='\u{036F}'
            | '\u{1AB0}'..='\u{1AFF}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{20D0}'..='\u{20FF}'
            | '\u{FE20}'..='\u{FE2F}'
            | '\u{1F3FB}'..='\u{1F3FF}')
}

/// Whether a picture made of several, like a family, goes on across `at`.
/// Between Arabic or Indian letters the joiner only shapes them.
fn in_joined_picture(text: &str, at: usize) -> bool {
    const JOINER: char = '\u{200D}';
    let (before, after) = text.split_at(at);
    let before = before.strip_suffix(JOINER);
    let after = match before {
        Some(_) => Some(after),
        None => after.strip_prefix(JOINER),
    };
    let picture = |c: Option<char>| c.is_some_and(|c| !c.is_alphanumeric() && !c.is_whitespace());
    after.is_some_and(|after| {
        picture(before.unwrap_or(&text[..at]).chars().next_back()) && picture(after.chars().next())
    })
}

fn is_letter(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The one sign for a letter and the hamza written over it as its own sign.
fn with_hamza(c: char, after: &str) -> char {
    let hamza = || {
        let mut marks = after.chars().take_while(|c| is_mark(*c));
        marks.any(|c| c == '\u{0654}')
    };
    match c {
        'و' if hamza() => 'ؤ',
        'ي' | 'ى' | 'ی' if hamza() => 'ئ',
        c => c,
    }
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
            let c = if find.exact {
                c
            } else {
                same_letter(with_hamza(c, &text[at + c.len_utf8()..]))
            };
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
                        .take_while(|c| is_mark(*c) || is_variant(*c))
                        .map(char::len_utf8)
                        .sum::<usize>();
                }
                place
            });
            let fits = |place: &Range<usize>| {
                !self.splits(text, place) && (!self.find.whole_words || is_word(text, place))
            };
            match place.filter(fits) {
                Some(place) => {
                    out.push(place);
                    from = end;
                }
                // Inside of a longer word there can be a later one.
                None => {
                    let mut rest = folded.text[at..].char_indices().skip(1);
                    // A whole word does not start inside of this one.
                    let words = self.find.whole_words && self.text.starts_with(is_letter);
                    let next = rest.find(|(_, c)| !words || !is_letter(*c));
                    from = next.map_or(folded.text.len(), |(step, _)| at + step);
                }
            }
        }
        out
    }

    /// Whether a place has only a part of a written letter or picture. Marks
    /// that are looked for themselves can be taken off their letters.
    fn splits(&self, text: &str, place: &Range<usize>) -> bool {
        (!self.find.text.ends_with(joins) && text[place.end..].starts_with(joins))
            || in_joined_picture(text, place.start)
            || in_joined_picture(text, place.end)
    }
}

fn is_word(text: &str, place: &Range<usize>) -> bool {
    let letter = |c: Option<char>| c.is_some_and(is_letter);
    !letter(text[..place.start].chars().rev().find(|c| !is_silent(*c)))
        && !letter(text[place.end..].chars().find(|c| !is_silent(*c)))
}

/// Found text on a drawn slide.
#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    /// The text it is in, without a bullet or number before it.
    pub text: Arc<str>,
    /// Where it starts in this text.
    pub start: usize,
    /// End of the match in the original text, before folding.
    pub end: usize,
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
            let shared: Arc<str> = text.into();
            for place in needle.places(text) {
                let areas: Vec<_> = lines
                    .iter()
                    .flat_map(|line| line.areas(place.clone()))
                    .collect();
                if !areas.is_empty() {
                    out.push(Mark {
                        text: shared.clone(),
                        start: place.start,
                        end: place.end,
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
    fn a_match_never_leaves_a_mark_behind() {
        assert!(places("cafe\u{301}", &find("cafe")).is_empty());
        let whole = Find {
            whole_words: true,
            ..find("cafe")
        };
        assert!(places("cafe\u{301}", &whole).is_empty());
        assert_eq!(places("cafe\u{301} cafe", &whole), ["cafe"]);
        assert_eq!(places("cafe\u{301}", &find("cafe\u{301}")).len(), 1);
        let exact = |text: &str| Find {
            exact: true,
            ..find(text)
        };
        assert!(places("علم\u{64C}", &exact("علم")).is_empty());
        assert_eq!(places("علم\u{64C}", &exact("علم\u{64C}")).len(), 1);
        // Marks alone can still be taken out.
        assert_eq!(places("ع\u{64E}ل\u{64E}م", &exact("\u{64E}")).len(), 2);
        // Without exact letters the mark goes with its word.
        assert_eq!(places("علم\u{64C}", &find("علم")), ["علم\u{64C}"]);
    }

    #[test]
    fn hamza_as_its_own_sign_is_the_same_letter() {
        let (waw, yeh) = ("سو\u{654}ال", "بي\u{654}ر");
        assert_eq!(places(waw, &find("سؤال")), [waw]);
        assert_eq!(places("سؤال", &find(waw)), ["سؤال"]);
        assert_eq!(places(yeh, &find("بئر")), [yeh]);
        // With a vowel sign between them, in the order files have it.
        assert_eq!(places("و\u{64F}\u{654}", &find("ؤ")).len(), 1);
        assert!(places(waw, &find("و")).is_empty());
        assert!(places("ؤ", &find("و")).is_empty());
        assert_eq!(places("ا\u{654}حمد", &find("أحمد")).len(), 1);
    }

    #[test]
    fn pictures_made_of_several_stay_whole() {
        let astronaut = "👩\u{200D}🚀";
        assert!(places(astronaut, &find("👩")).is_empty());
        assert!(places(astronaut, &find("🚀")).is_empty());
        assert_eq!(places(astronaut, &find(astronaut)), [astronaut]);
        assert!(places("👩\u{1F3FD}", &find("👩")).is_empty());
        assert!(places("❤\u{FE0F}\u{200D}🔥", &find("❤")).is_empty());
        assert_eq!(places("❤\u{FE0F} 👩", &find("❤")), ["❤\u{FE0F}"]);
        assert_eq!(places("👩🚀", &find("👩")), ["👩"]);
        // Between letters the joiner is only about their shape.
        assert_eq!(places("ه\u{200D} م", &find("ه")), ["ه"]);
        assert_eq!(places("ن\u{200D}م", &find("م")), ["م"]);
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
        let whole = Find {
            whole_words: true,
            ..find(&"a".repeat(30_000))
        };
        let start = std::time::Instant::now();
        assert!(places(&"a".repeat(60_000), &whole).is_empty());
        assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
    }
}
