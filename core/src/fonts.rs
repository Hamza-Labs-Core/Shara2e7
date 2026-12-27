// SPDX-License-Identifier: MPL-2.0
//! The fonts of a text by their names, and what draws them. A file names one
//! font for Latin letters, one for Arabic and the like, and one for East
//! Asian text. A font this computer has is drawn as it is. Another one is
//! drawn with a similar font, and keeps its name in the file.
use crate::{
    Element, N,
    edit::{DeckSession, ElementKind, TextFont, TextParagraph},
    paint::Theme,
    ppt::first,
};
use nosos_text::Font;
use std::{collections::BTreeMap, ops::Range, sync::Arc};

#[cfg(not(target_arch = "wasm32"))]
mod installed;
pub(crate) mod symbols;

/// No font has a longer name, and a broken file must not fill the memory.
const MAX_NAME: usize = 128;

/// The letters a font of a text is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Script {
    Latin,
    /// Arabic, and the other scripts that need their letters joined.
    Complex,
    Asian,
}

/// `None` for what goes with the letters around it: digits, spaces, marks.
fn script(c: char) -> Option<Script> {
    Some(match c {
        '\u{590}'..='\u{109f}'
        | '\u{1780}'..='\u{17ff}'
        | '\u{fb1d}'..='\u{fdff}'
        | '\u{fe70}'..='\u{fefc}' => Script::Complex,
        '\u{1100}'..='\u{11ff}'
        | '\u{2e80}'..='\u{9fff}'
        | '\u{a960}'..='\u{a97f}'
        | '\u{ac00}'..='\u{d7ff}'
        | '\u{f900}'..='\u{faff}'
        | '\u{fe30}'..='\u{fe4f}'
        | '\u{ff00}'..='\u{ffef}'
        | '\u{20000}'..='\u{3ffff}' => Script::Asian,
        c if c.is_alphabetic() => Script::Latin,
        _ => return None,
    })
}

/// The parts of a text that one font draws.
pub(crate) fn parts(text: &str, rtl: bool) -> Vec<(Range<usize>, Script)> {
    let mut out: Vec<(Range<usize>, Script)> = vec![];
    let start =
        text.chars()
            .find_map(script)
            .unwrap_or(if rtl { Script::Complex } else { Script::Latin });
    for (at, c) in text.char_indices() {
        let end = at + c.len_utf8();
        let before = out.last().map_or(start, |(_, script)| *script);
        let now = script(c).unwrap_or(before);
        match out.last_mut() {
            Some((range, script)) if *script == now => range.end = end,
            _ => out.push((at..end, now)),
        }
    }
    out
}

impl TextFont {
    /// One font for Latin and Arabic letters, as the font menu sets it.
    pub fn named(name: &str) -> Self {
        Self {
            latin: Some(name.into()),
            arabic: Some(name.into()),
            asian: None,
            symbol: None,
        }
    }

    /// The same for a text that has its fonts.
    pub fn set(&mut self, name: &str) {
        let asian = self.asian.take();
        *self = Self {
            asian,
            ..Self::named(name)
        };
    }

    /// Leave the fonts of the theme to the theme, so that text follows when
    /// another one is chosen.
    pub(crate) fn without_those_of(self, theme: &Theme) -> Self {
        let own = |name: Option<Arc<str>>, major: &str, minor: &str| {
            name.filter(|name| **name != *major && **name != *minor)
        };
        Self {
            latin: own(self.latin, &theme.major, &theme.minor),
            arabic: own(self.arabic, &theme.major_cs, &theme.minor_cs),
            asian: own(self.asian, &theme.major_ea, &theme.minor_ea),
            symbol: self.symbol,
        }
    }

    pub(crate) fn of(&self, script: Script) -> Option<&str> {
        match script {
            Script::Latin => self.latin.as_deref(),
            // Never the Latin one: Arabic letters without a font of their own
            // have that of the theme, whatever is chosen for the others.
            Script::Complex => self.arabic.as_deref(),
            Script::Asian => self.asian.as_deref().or(self.latin.as_deref()),
        }
    }

    /// Office can encode symbols either as bytes or in its private-use block.
    pub(crate) fn for_text(&self, script: Script, text: &str) -> Option<&str> {
        if text
            .chars()
            .any(|c| matches!(c, '!'..='ÿ' | '\u{f020}'..='\u{f0ff}'))
        {
            if let Some(name) = &self.symbol {
                return Some(name);
            }
            // A private-use character on its own has no script. In an RTL
            // paragraph PowerPoint still uses the run's Latin symbol face.
            if let Some(name) = &self.latin
                && symbols::known(name)
            {
                return Some(name);
            }
        }
        self.of(script)
    }

    /// The font of the first letters of a text.
    pub fn shown(&self, text: &str, rtl: bool) -> Option<&str> {
        let first = parts(text, rtl).first().map(|(_, script)| *script);
        self.of(first.unwrap_or(if rtl { Script::Complex } else { Script::Latin }))
    }

    /// The names as the file has them: the element and its font, in order.
    pub(crate) fn elements(&self) -> [(&'static str, Option<&Arc<str>>); 4] {
        [
            ("latin", self.latin.as_ref()),
            ("ea", self.asian.as_ref()),
            ("cs", self.arabic.as_ref()),
            ("sym", self.symbol.as_ref()),
        ]
    }
}

/// The fonts text goes by, from its own properties to those of the master.
pub(crate) fn names(theme: &Theme, props: &[N]) -> TextFont {
    let name = |tag, theme_font: &str| {
        let name = match first(props, tag).a("typeface") {
            "" => theme_font,
            name => theme.typeface(name),
        };
        (!name.is_empty() && name.len() <= MAX_NAME && !name.chars().any(char::is_control))
            .then(|| name.into())
    };
    TextFont {
        latin: name("latin", &theme.minor),
        arabic: name("cs", &theme.minor_cs),
        asian: name("ea", &theme.minor_ea),
        symbol: name("sym", ""),
    }
}

/// The font of the theme for Arabic letters that have none.
pub(crate) fn arabic_of<'a>(theme: &'a Theme, props: &[N]) -> &'a str {
    match first(props, "cs").a("typeface") {
        "+mj-cs" => &theme.major,
        _ => &theme.minor,
    }
}

/// A font as a text run names it.
pub(crate) fn element(tag: &str, name: &str) -> String {
    format!(r#"<a:{tag} typeface="{}"/>"#, crate::keep::escape(name))
}

/// Fonts the app brings itself.
fn bundled(name: &str) -> bool {
    [
        "Alexandria",
        "Noto Naskh Arabic",
        "Carlito",
        "Caladea",
        "Liberation Sans",
        "Liberation Serif",
        "Liberation Mono",
    ]
    .iter()
    .any(|own| own.eq_ignore_ascii_case(name))
}

/// Common fonts with a bundled twin: every letter is as wide, so that lines
/// break in the same places.
fn has_twin(name: &str) -> bool {
    [
        "Calibri",
        "Cambria",
        "Arial",
        "Times New Roman",
        "Courier New",
    ]
    .iter()
    .any(|known| known.eq_ignore_ascii_case(name))
}

/// The bundled font closest to one that is not here.
fn similar(name: &str) -> &str {
    if bundled(name) || has_twin(name) {
        return name;
    }
    let low = name.to_lowercase();
    let is = |words: &[&str]| words.iter().any(|word| low.contains(word));
    if is(&["mono", "consolas", "courier", "menlo", "lucida console"]) {
        "Liberation Mono"
    } else if is(&["sans", "helvetica", "verdana", "tahoma", "segoe"]) {
        "Liberation Sans"
    } else if is(&[
        "serif",
        "times",
        "georgia",
        "garamond",
        "palatino",
        "antiqua",
        "bookman",
        "century schoolbook",
        "baskerville",
        "didot",
    ]) {
        "Liberation Serif"
    } else {
        name
    }
}

pub(crate) fn resolve(name: &str, bold: bool, italic: bool) -> Font {
    #[cfg(not(target_arch = "wasm32"))]
    if !bundled(name)
        && let Some(font) = installed::font(name, bold, italic)
    {
        return font;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if symbols::known(name) {
        for family in [
            "Segoe UI Symbol",
            "Noto Sans Symbols 2",
            "Apple Symbols",
            "DejaVu Sans",
        ] {
            if let Some(font) = installed::font(family, bold, italic) {
                return font;
            }
        }
    }
    Font::resolve(similar(name), bold, italic)
}

/// Draw with the fonts of this computer. Reading them takes a moment, so a
/// thread does it, and slides look different when it is done: see
/// [`when_fonts_are_read`].
#[cfg(not(target_arch = "wasm32"))]
pub fn use_installed_fonts() {
    installed::start(installed::system);
}

/// The same with the fonts of a folder, for tests.
#[doc(hidden)]
#[cfg(not(target_arch = "wasm32"))]
pub fn use_fonts_of(folder: impl FnOnce() -> std::path::PathBuf + Send + 'static) {
    installed::start(|| {
        let mut fonts = Default::default();
        installed::add(&mut fonts, folder());
        fonts
    });
}

/// Whether slides look as they will: the fonts of this computer are read, or
/// nobody asked for them.
#[cfg(not(target_arch = "wasm32"))]
pub fn fonts_are_read() -> bool {
    installed::settled()
}

/// Do this on another thread once the fonts of this computer are read. When
/// they are already, there is nothing to do.
#[cfg(not(target_arch = "wasm32"))]
pub fn when_fonts_are_read(then: impl FnOnce() + Send + 'static) {
    installed::then(Box::new(then));
}

/// Wait until [`fonts_are_read`].
#[cfg(not(target_arch = "wasm32"))]
pub fn wait_for_fonts() {
    installed::wait();
}
#[cfg(target_arch = "wasm32")]
pub(crate) fn wait_for_fonts() {}

/// The fonts a person can choose, in the order of their names: those the app
/// brings, and those of this computer once they are read.
pub fn font_names() -> Vec<String> {
    let mut names: Vec<String> = ["Alexandria", "Noto Naskh Arabic"].map(String::from).into();
    #[cfg(not(target_arch = "wasm32"))]
    names.extend(installed::names());
    names.sort_by_cached_key(|name| name.to_lowercase());
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

/// Whether slides are drawn with the fonts of this computer now.
pub(crate) fn installed_fonts() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return installed::ready();
    #[cfg(target_arch = "wasm32")]
    false
}

/// Whether this computer does not have the font, nor a twin of it.
#[cfg(not(target_arch = "wasm32"))]
fn missing(name: &str) -> bool {
    !bundled(name) && !has_twin(name) && installed::lacks(name)
}
#[cfg(target_arch = "wasm32")]
fn missing(_: &str) -> bool {
    false
}

impl DeckSession {
    /// The fonts its text asks for that a similar one stands in for on this
    /// computer. Empty until the installed ones are read.
    pub fn missing_fonts(&self) -> Vec<String> {
        let mut found = BTreeMap::new();
        let mut look = |lines: &[TextParagraph]| {
            for line in lines {
                if let Some(name) = &line.bullet_font
                    && line.list.mark() != crate::lists::Mark::None
                {
                    found
                        .entry(name.to_lowercase())
                        .or_insert_with(|| name.to_string());
                }
                for run in &line.runs {
                    for (range, script) in parts(&run.text, line.rtl) {
                        let text = &run.text[range];
                        if let Some(name) = run.font.for_text(script, text)
                            && !text.trim().is_empty()
                            && !symbols::covered(name, text)
                        {
                            found
                                .entry(name.to_lowercase())
                                .or_insert_with(|| name.to_owned());
                        }
                    }
                }
            }
        };
        for el in self.slides().iter().flat_map(|slide| &slide.elements) {
            match &el.kind {
                ElementKind::Shape { paragraphs, .. } => look(paragraphs),
                ElementKind::Table { rows, .. } => {
                    for cell in rows.iter().flat_map(|row| &row.cells) {
                        look(&cell.paragraphs);
                    }
                }
                _ => {}
            }
        }
        found.into_values().filter(|name| missing(name)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_script_has_its_own_part() {
        let split = |text: &'static str, rtl| {
            parts(text, rtl)
                .into_iter()
                .map(|(range, script)| (&text[range], script))
                .collect::<Vec<_>>()
        };
        use Script::*;
        assert_eq!(split("Hello, 25%", false), [("Hello, 25%", Latin)]);
        assert_eq!(split("25%", false), [("25%", Latin)]);
        assert_eq!(split("25%", true), [("25%", Complex)]);
        assert_eq!(split("(مرحبا) 3", false), [("(مرحبا) 3", Complex)]);
        assert_eq!(
            split("تقرير Q3 عن 港口", true),
            [
                ("تقرير ", Complex),
                ("Q3 ", Latin),
                ("عن ", Complex),
                ("港口", Asian)
            ]
        );
        assert!(split("", true).is_empty());
    }

    /// Marks for the direction of a run go on through all of its parts.
    #[cfg(feature = "bundled-fonts")]
    #[test]
    fn a_run_in_parts_keeps_its_order() {
        use crate::typography::Paragraph;
        let font = Font::resolve("Alexandria", false, false);
        for text in [
            "\u{202b}تقرير Q3 عن المبيعات\u{202c}",
            "\u{202e}abc مرحبا 12\u{202c}",
            "\u{2067}Port ميناء 港\u{2069}!",
        ] {
            let places = |parts: Vec<Range<usize>>, rtl| {
                let mut p = Paragraph::new(20., rtl);
                p.push("First: ", font, 20., [0; 4], 1);
                for part in parts {
                    p.push(&text[part], font, 20., [0; 4], 2);
                }
                p.push(" and the last", font, 20., [0; 4], 3);
                let options = nosos_text::Options {
                    width: 2000.,
                    rtl: Some(rtl),
                    ..Default::default()
                };
                let lines = nosos_text::layout(&p.text, &p.spans, options).unwrap();
                let mut places: Vec<_> = lines[0].glyphs.iter().map(|g| (g.byte, g.x)).collect();
                places.sort_by(|a, b| a.partial_cmp(b).unwrap());
                places
            };
            for rtl in [false, true] {
                let split: Vec<_> = parts(text, rtl).into_iter().map(|(part, _)| part).collect();
                assert!(split.len() > 1);
                let whole = places(std::iter::once(0..text.len()).collect(), rtl);
                let split = places(split, rtl);
                assert_eq!(whole.len(), split.len());
                for (a, b) in whole.iter().zip(&split) {
                    assert!(
                        a.0 == b.0 && (a.1 - b.1).abs() < 0.5,
                        "{text:?} {a:?} {b:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_missing_font_gets_one_of_its_kind() {
        for (name, stand_in) in [
            ("Georgia", "Liberation Serif"),
            ("Consolas", "Liberation Mono"),
            ("Open Sans", "Liberation Sans"),
            ("Calibri", "Calibri"),
            ("Alexandria", "Alexandria"),
        ] {
            assert_eq!(similar(name), stand_in);
        }
    }
}
