// SPDX-License-Identifier: MPL-2.0
//! The language of a text, and where its words are on a drawn slide, for the
//! one who checks the spelling.
use crate::{Box2, Slide, typography::TextLine};
use std::{fmt::Write as _, ops::Range, sync::Arc};

/// What a run says about its language (`lang` and `noProof` of `a:rPr`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proofing {
    /// As in the file, such as `ar-SA`. None when it does not say.
    pub language: Option<Arc<str>>,
    /// Do not check this text.
    pub off: bool,
}

/// Which letters a text has: Latin ones, and Arabic ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Letters {
    latin: bool,
    arabic: bool,
    /// Letters that are in the Arabic alphabet, and no others.
    standard: bool,
}

impl Letters {
    fn of(text: &str) -> Self {
        let mut has = Self {
            latin: false,
            arabic: false,
            standard: true,
        };
        for c in text.chars().filter(|c| c.is_alphabetic()) {
            match c {
                '\u{620}'..='\u{652}' | '\u{670}' => has.arabic = true,
                '\u{653}'..='\u{8ff}' | '\u{fb50}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}' => {
                    has.arabic = true;
                    has.standard = false;
                }
                c if c.is_ascii() || matches!(c, 'À'..='ɏ' | 'Ḁ'..='ỿ') => {
                    has.latin = true;
                    has.standard = false;
                }
                _ => has.standard = false,
            }
        }
        has.standard &= has.arabic;
        has
    }
}

/// Whether text has letters that are written as the languages of Europe.
pub fn has_latin(text: &str) -> bool {
    Letters::of(text).latin
}

/// Whether text has Arabic letters.
pub fn has_arabic(text: &str) -> bool {
    Letters::of(text).arabic
}

/// A language as a file can name it. Anything else is left where it is.
pub(crate) fn sane(tag: &str) -> bool {
    (2..=35).contains(&tag.len())
        && tag.starts_with(|c: char| c.is_ascii_alphabetic())
        && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// Whether a language is written in Arabic letters.
fn arabic_script(tag: &str) -> bool {
    let of = tag.split('-').next().unwrap_or_default();
    ["ar", "fa", "ur", "ps", "ckb", "ku", "ug", "sd", "prs", "dv"]
        .iter()
        .any(|known| of.eq_ignore_ascii_case(known))
        && !tag.to_ascii_lowercase().contains("-latn")
}

impl Proofing {
    /// From the attributes of a file.
    pub(crate) fn read(language: &str, off: &str) -> Self {
        Self {
            language: sane(language).then(|| language.into()),
            off: matches!(off, "1" | "true"),
        }
    }

    /// The language for Latin letters, and the one for Arabic ones. A file has
    /// one for both, so that it says nothing about the other.
    pub fn tags(&self) -> (Option<&str>, Option<&str>) {
        match self.language.as_deref() {
            Some(tag) if arabic_script(tag) => (None, Some(tag)),
            tag => (tag, None),
        }
    }

    /// Whether it says Arabic, of any country.
    pub fn is_arabic(&self) -> bool {
        let of = self
            .language
            .as_deref()
            .and_then(|tag| tag.split('-').next());
        of.is_some_and(|of| of.eq_ignore_ascii_case("ar"))
    }

    /// The language to save with a text. One that does not fit its letters is
    /// from the text that was there before. Arabic is known by its letters.
    /// English is not: nobody said of which country it is.
    pub(crate) fn saved(&self, text: &str) -> Option<&str> {
        let has = Letters::of(text);
        let fits = |tag: &str| match (has.latin, has.arabic) {
            (true, false) => !arabic_script(tag),
            (false, true) => arabic_script(tag),
            _ => true,
        };
        match self.language.as_deref() {
            Some(tag) if fits(tag) => Some(tag),
            _ => has.standard.then_some("ar-SA"),
        }
    }

    /// As attributes of a new `a:rPr`.
    pub(crate) fn attributes(&self, text: &str) -> String {
        let mut out = String::new();
        if let Some(tag) = self.saved(text) {
            let _ = write!(out, r#" lang="{tag}""#);
        }
        if self.off {
            out.push_str(r#" noProof="1""#);
        }
        out
    }
}

pub(crate) fn sections(fields: &[Range<usize>], len: usize) -> impl Iterator<Item = Range<usize>> {
    std::iter::once(0)
        .chain(fields.iter().map(|r| r.end))
        .zip(fields.iter().map(|r| r.start).chain(std::iter::once(len)))
        .map(|(start, end)| start..end)
}

/// Matching body sections on either side of dynamic fields. Word boundaries
/// are in UTF-8 bytes, just like the renderer's selection and hit testing.
pub struct ProofPlace {
    pub paragraph: usize,
    sections: Vec<(Range<usize>, Range<usize>)>,
}

impl ProofPlace {
    pub fn displayed(&self, word: &Range<usize>) -> Option<Range<usize>> {
        let (stored, drawn) = self
            .sections
            .iter()
            .find(|(r, _)| r.start <= word.start && word.end <= r.end)?;
        let start = drawn.start + (word.start - stored.start);
        Some(start..start + word.len())
    }

    pub fn stored(&self, at: usize) -> Option<usize> {
        let (stored, drawn) = self
            .sections
            .iter()
            .find(|(_, r)| !r.is_empty() && (r.start..=r.end).contains(&at))?;
        Some(stored.start + (at - drawn.start))
    }
}

impl Slide {
    /// Match from the back so identical text on the master stays out.
    pub fn proof_places(&self, passages: &[crate::edit::Passage]) -> Vec<Option<ProofPlace>> {
        let mut end = self.paragraphs.len();
        let mut places: Vec<_> = passages
            .iter()
            .rev()
            .map(|passage| {
                if passage.spot == crate::edit::Spot::Notes {
                    return None;
                }
                let paragraph = (0..end).rev().find(|&i| {
                    let p = &self.paragraphs[i];
                    let body = &p.text[p.bullet_end..];
                    sections(&p.fields, body.len())
                        .map(|r| &body[r])
                        .eq(passage.sections().map(|r| &passage.text[r]))
                })?;
                end = paragraph;
                let p = &self.paragraphs[paragraph];
                let sections = passage
                    .sections()
                    .zip(sections(&p.fields, p.text.len() - p.bullet_end))
                    .collect();
                Some(ProofPlace {
                    paragraph,
                    sections,
                })
            })
            .collect();
        places.reverse();
        places
    }

    /// Where each of these texts was drawn: its paragraph on this slide. They
    /// come in the order of the slide, and what a master shows was drawn
    /// before them. None for one that is not shown as it is.
    pub fn drawn(&self, texts: &[&str]) -> Vec<Option<usize>> {
        let mut end = self.paragraphs.len();
        let mut out: Vec<_> = texts
            .iter()
            .rev()
            .map(|text| {
                if text.trim().is_empty() {
                    return None;
                }
                let same = |i: &usize| {
                    let p = &self.paragraphs[*i];
                    p.text.get(p.bullet_end..) == Some(*text)
                };
                let at = (0..end).rev().find(same)?;
                end = at;
                Some(at)
            })
            .collect();
        out.reverse();
        out
    }

    fn lines_of(&self, paragraph: usize) -> impl Iterator<Item = &TextLine> {
        self.lines.iter().filter(move |l| l.paragraph == paragraph)
    }

    /// The upright boxes around a part of a drawn paragraph, one for each line.
    pub fn areas(&self, paragraph: usize, part: &Range<usize>) -> Vec<Box2> {
        self.lines_of(paragraph)
            .flat_map(|line| line.areas(part.clone()).collect::<Vec<_>>())
            .collect()
    }

    /// The paragraph below a point, and the place in it.
    pub fn letter_at(&self, x: f32, y: f32) -> Option<(usize, usize)> {
        self.lines.iter().rev().find_map(|line| {
            let (x, y) = line.inside(x, y)?;
            let on = (0. ..=line.line.width).contains(&x)
                && (line.top..=line.top + line.height).contains(&y);
            on.then(|| (line.paragraph, line.line.hit(x).byte))
        })
    }

    /// Add a wavy line under a part of a drawn paragraph to a path. It turns
    /// with the text.
    pub fn wave(&self, paragraph: usize, part: &Range<usize>, path: &mut String) {
        for line in self.lines_of(paragraph) {
            for (from, to, size) in line.under(part.clone()) {
                wave(from, to, size, path);
            }
        }
    }
}

/// A wavy line from one point to another under letters of a size.
pub fn wave((ax, ay): (f32, f32), (bx, by): (f32, f32), size: f32, path: &mut String) {
    let (dx, dy) = (bx - ax, by - ay);
    let length = dx.hypot(dy);
    if !(0.5..100_000.).contains(&length) || !size.is_finite() {
        return;
    }
    let high = (size * 0.045).clamp(0.8, 4.);
    // Half a wave, so that it ends on the line.
    let count = (length / (high * 2.)).round().clamp(1., 400.);
    let (sx, sy) = (dx / count, dy / count);
    // Down is where the feet of the letters point to.
    let (nx, ny) = (-dy / length * high * 2., dx / length * high * 2.);
    let _ = write!(path, "M{ax:.2} {ay:.2}");
    for i in 0..count as usize {
        let side = if i % 2 == 0 { 1. } else { -1. };
        let (x, y) = (ax + sx * i as f32, ay + sy * i as f32);
        let _ = write!(
            path,
            "Q{:.2} {:.2} {:.2} {:.2}",
            x + sx / 2. + nx * side,
            y + sy / 2. + ny * side,
            x + sx,
            y + sy
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(tag: &str) -> Proofing {
        Proofing::read(tag, "")
    }

    #[test]
    fn a_language_is_saved_only_where_it_fits() {
        assert_eq!(Proofing::default().saved("ميناء بحر"), Some("ar-SA"));
        assert_eq!(Proofing::default().saved("Port Said"), None);
        assert_eq!(Proofing::default().saved("ميناء Port"), None);
        // Letters of Persian, which Arabic does not have.
        assert_eq!(Proofing::default().saved("گچ"), None);
        assert_eq!(of("ar-EG").saved("ميناء"), Some("ar-EG"));
        assert_eq!(of("fa-IR").saved("ميناء"), Some("fa-IR"));
        assert_eq!(of("ar-EG").saved("Port"), None);
        assert_eq!(of("en-GB").saved("ميناء"), Some("ar-SA"));
        assert_eq!(of("en-GB").saved("Port ميناء"), Some("en-GB"));
        assert_eq!(of("ar-EG").saved("12"), Some("ar-EG"));
        assert_eq!(of("ja-JP").saved("港"), Some("ja-JP"));
        assert_eq!(of("en-US").attributes("a"), r#" lang="en-US""#);
        assert_eq!(Proofing::read("", "1").attributes("a"), r#" noProof="1""#);
    }

    #[test]
    fn only_what_can_be_a_language_is_read() {
        for bad in ["", "x", r#"en"/>"#, "en US", "1n-US", &"a".repeat(36)] {
            assert_eq!(of(bad), Proofing::default(), "{bad}");
        }
        assert_eq!(of("en-GB").tags(), (Some("en-GB"), None));
        assert_eq!(of("ar-SA").tags(), (None, Some("ar-SA")));
        assert_eq!(of("ku-Latn-TR").tags(), (Some("ku-Latn-TR"), None));
        assert_eq!(Proofing::default().tags(), (None, None));
    }

    #[test]
    fn a_wave_goes_from_end_to_end_at_any_angle() {
        for (a, b) in [((0., 0.), (30., 0.)), ((5., 5.), (5., -40.))] {
            let mut path = String::new();
            wave(a, b, 20., &mut path);
            assert!(path.starts_with(&format!("M{:.2} {:.2}Q", a.0, a.1)));
            assert!(path.ends_with(&format!(" {:.2} {:.2}", b.0, b.1)), "{path}");
        }
        let mut path = String::new();
        wave((0., 0.), (0., 0.), 20., &mut path);
        wave((0., 0.), (f32::NAN, 0.), 20., &mut path);
        assert!(path.is_empty());
    }
}
