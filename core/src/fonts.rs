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

    pub(crate) fn of(&self, script: Script) -> Option<&str> {
        match script {
            Script::Latin => self.latin.as_deref(),
            Script::Complex => self.arabic.as_deref().or(self.latin.as_deref()),
            Script::Asian => self.asian.as_deref().or(self.latin.as_deref()),
        }
    }

    /// The font of the first letters of a text.
    pub fn shown(&self, text: &str, rtl: bool) -> Option<&str> {
        let first = parts(text, rtl).first().map(|(_, script)| *script);
        self.of(first.unwrap_or(if rtl { Script::Complex } else { Script::Latin }))
    }

    /// The names as the file has them: the element and its font, in order.
    pub(crate) fn elements(&self) -> [(&'static str, Option<&Arc<str>>); 3] {
        [
            ("latin", self.latin.as_ref()),
            ("ea", self.asian.as_ref()),
            ("cs", self.arabic.as_ref()),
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
    Font::resolve(similar(name), bold, italic)
}

/// Draw with the fonts of this computer from now on. Reading them takes a
/// moment, so a thread starts on it at once.
#[cfg(not(target_arch = "wasm32"))]
pub fn use_installed_fonts() {
    installed::start();
}

/// Whether text in this font looks different here.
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
    /// computer. Empty until [`use_installed_fonts`].
    pub fn missing_fonts(&self) -> Vec<String> {
        let mut found = BTreeMap::new();
        let mut look = |lines: &[TextParagraph]| {
            for line in lines {
                for run in &line.runs {
                    for (range, script) in parts(&run.text, line.rtl) {
                        if let Some(name) = run.font.of(script)
                            && !run.text[range].trim().is_empty()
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

#[cfg(not(target_arch = "wasm32"))]
mod installed {
    use fontdb::{Database, Family, ID, Query, Stretch, Style, Weight};
    use nosos_text::{Font, FontRegistry};
    use std::{
        collections::HashMap,
        sync::{
            LazyLock, Mutex, OnceLock,
            atomic::{AtomicBool, Ordering},
        },
    };

    /// Files name their fonts, so the number of answers kept has an end.
    const MAX_ANSWERS: usize = 1024;

    static WANTED: AtomicBool = AtomicBool::new(false);
    static FONTS: OnceLock<Database> = OnceLock::new();
    type Answers = HashMap<(String, bool, bool), Option<Font>>;
    static ANSWERS: LazyLock<Mutex<Answers>> = LazyLock::new(Default::default);

    fn read() -> Database {
        let mut fonts = Database::new();
        fonts.load_system_fonts();
        fonts
    }

    pub fn start() {
        if !WANTED.swap(true, Ordering::Relaxed) {
            // Without the thread, the first text to draw reads the fonts.
            let _ = std::thread::Builder::new()
                .name("installed fonts".into())
                .spawn(|| {
                    FONTS.get_or_init(read);
                });
        }
    }

    fn fonts() -> Option<&'static Database> {
        WANTED
            .load(Ordering::Relaxed)
            .then(|| FONTS.get_or_init(read))
    }

    pub fn lacks(name: &str) -> bool {
        fonts().is_some() && font(name, false, false).is_none()
    }

    pub fn font(name: &str, bold: bool, italic: bool) -> Option<Font> {
        if name.is_empty() {
            return None;
        }
        let fonts = fonts()?;
        let key = (name.to_lowercase(), bold, italic);
        if let Some(answer) = ANSWERS.lock().ok()?.get(&key) {
            return *answer;
        }
        let answer = load(fonts, name, bold, italic);
        let mut answers = ANSWERS.lock().ok()?;
        if answers.len() < MAX_ANSWERS {
            answers.insert(key, answer);
        }
        answer
    }

    fn load(fonts: &Database, name: &str, bold: bool, italic: bool) -> Option<Font> {
        let (id, bold_face, italic_face) = find(fonts, name, bold, italic)?;
        let weight = |bold| if bold { 700 } else { 400 };
        let registry = FontRegistry::default();
        fonts
            .with_face_data(id, |data, index| {
                registry.register(name, weight(bold_face), italic_face, data, index)
            })?
            .ok()?;
        Some(registry.resolve(name, weight(bold), italic))
    }

    /// The face for a name, and whether it is bold and slanted itself.
    fn find(fonts: &Database, name: &str, bold: bool, italic: bool) -> Option<(ID, bool, bool)> {
        let family = fonts
            .faces()
            .flat_map(|face| &face.families)
            .find(|(family, _)| family.eq_ignore_ascii_case(name));
        if let Some((family, _)) = family {
            let id = fonts.query(&Query {
                families: &[Family::Name(family)],
                weight: if bold { Weight::BOLD } else { Weight::NORMAL },
                stretch: Stretch::Normal,
                style: if italic { Style::Italic } else { Style::Normal },
            })?;
            let face = fonts.face(id)?;
            return Some((id, face.weight.0 >= 600, face.style != Style::Normal));
        }
        // "Segoe UI Semibold" is a style of "Segoe UI" for the font itself,
        // and a font of its own in Office.
        let plain = squash(name);
        let named = |wanted: &str| {
            fonts
                .faces()
                .find(|face| squash(&face.post_script_name) == wanted)
                .map(|face| face.id)
        };
        let style = match (bold, italic) {
            (false, false) => "regular",
            (true, false) => "bold",
            (false, true) => "italic",
            (true, true) => "bolditalic",
        };
        if let Some(id) = named(&format!("{plain}{style}")) {
            return Some((id, bold, italic));
        }
        named(&plain).map(|id| (id, false, false))
    }

    fn squash(name: &str) -> String {
        name.chars()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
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
