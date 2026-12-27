// SPDX-License-Identifier: MPL-2.0
//! Fonts by name, exact sizes and any colour for the text of an object.
use super::*;
use crate::{TextFormat, TypedColour};
use slint::{ComponentHandle, Global, ModelRc, VecModel};

/// The sizes a text can have, in points.
const SIZES: std::ops::RangeInclusive<f32> = 4.0..=400.0;

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    crate::screen::install(ui);
    let format = TextFormat::get(ui);
    format.on_hex(|c| hex(c).into());
    format.on_typed(|text| match colour(&text) {
        Some(colour) => TypedColour {
            valid: true,
            colour,
        },
        None => TypedColour::default(),
    });
    format.on_fonts(|query, _| {
        let found: Vec<SharedString> = closest(shara2e7_core::font_names(), &query)
            .into_iter()
            .map(Into::into)
            .collect();
        ModelRc::new(VecModel::from(found))
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    format.on_prepare(move || {
        let Some(ui) = weak.upgrade() else { return };
        let s = shared.borrow();
        let colours: Vec<_> = s.deck.theme_colors(s.index).map(color).into();
        TextFormat::get(&ui).set_theme(ModelRc::new(VecModel::from(colours)));
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    format.on_apply(move |kind, value| {
        let Some(ui) = weak.upgrade() else {
            return SharedString::default();
        };
        if ui.get_update_installing()
            || ui.get_read_only()
            || ui.get_presenting()
            || !ui.invoke_flush()
        {
            return SharedString::default();
        }
        let change = match Change::read(&kind, &value) {
            Ok(change) => change,
            Err(wrong) => return wrong.say(ui.get_ui_rtl()).into(),
        };
        update(&ui, &shared, true, |s| s.format(change));
        SharedString::default()
    });
}

enum Change {
    Latin(String),
    Arabic(String),
    Size(f32),
    Spacing(i32),
    Colour(Paint, Color),
}

#[derive(Debug, PartialEq)]
enum Wrong {
    Name,
    Size,
    Spacing,
    Colour,
}

impl Wrong {
    fn say(self, rtl: bool) -> &'static str {
        match (self, rtl) {
            (Self::Name, false) => "Type a font name of 1 to 100 characters.",
            (Self::Name, true) => "اكتب اسم خط من 1 إلى 100 حرف.",
            (Self::Spacing, false) => "Enter −4000 to 4000 pt with up to two decimal places.",
            (Self::Spacing, true) => {
                "أدخل قيمة بين سالب ٤٠٠٠ وموجب ٤٠٠٠ نقطة بمنزلتين عشريتين على الأكثر."
            }
            (Self::Size, false) => "Type a size from 4 to 400.",
            (Self::Size, true) => "اكتب حجمًا من 4 إلى 400.",
            (Self::Colour, false) => "Type a color such as #1D4ED8.",
            (Self::Colour, true) => "اكتب لونًا مثل ‎#1D4ED8.",
        }
    }
}

impl Change {
    fn read(kind: &str, value: &str) -> std::result::Result<Self, Wrong> {
        let name = || {
            let name = value.trim();
            let fits = (1..=100).contains(&name.chars().count());
            (fits && name.len() <= 128 && !name.chars().any(char::is_control))
                .then(|| name.to_owned())
                .ok_or(Wrong::Name)
        };
        let paint = |kind| Ok(Self::Colour(kind, colour(value).ok_or(Wrong::Colour)?));
        match kind {
            "spacing" => spacing(value).map(Self::Spacing).ok_or(Wrong::Spacing),
            "latin" => Ok(Self::Latin(name()?)),
            "arabic" => Ok(Self::Arabic(name()?)),
            "ink" => paint(Paint::Ink),
            "highlight" => paint(Paint::Highlight),
            "fill" => paint(Paint::Fill),
            "stroke" => paint(Paint::Stroke),
            "background" => paint(Paint::Background),
            _ => size(value).map(Self::Size).ok_or(Wrong::Size),
        }
    }
}

impl State {
    fn format(&mut self, change: Change) -> Result<()> {
        if let Change::Colour(kind, colour) = change {
            return self.recolour(kind, colour);
        }
        if let Change::Spacing(points) = &change {
            if !self.can_space() {
                return Ok(());
            }
            tracing::debug!(
                hundredths = *points,
                partial = self.part.is_some(),
                "apply letter spacing"
            );
        }
        self.letters(false, |lines| {
            for run in lines.iter_mut().flat_map(|p| &mut p.runs) {
                match &change {
                    Change::Latin(name) => run.font.latin = Some(name.as_str().into()),
                    Change::Arabic(name) => run.font.arabic = Some(name.as_str().into()),
                    Change::Spacing(points) => run.spacing = *points,
                    Change::Size(size) => run.font_size = *size,
                    Change::Colour(..) => {}
                }
            }
        })
    }
}

impl State {
    /// Another colour as see-through as the one it replaces.
    fn recolour(&mut self, kind: Paint, colour: Color) -> Result<()> {
        if kind == Paint::Fill
            && self
                .element()
                .is_ok_and(|el| el.kind.icon_color().is_some())
        {
            return self.paint(kind, colour);
        }
        let [r, g, b, _] = rgba(colour);
        let like = |old: Option<[u8; 4]>| {
            let alpha = old.map(|old| old[3]).filter(|alpha| *alpha != 0);
            [r, g, b, alpha.unwrap_or(255)]
        };
        let (index, slide) = (self.index, self.current());
        match kind {
            Paint::Background => {
                let value = like(Some(slide.background));
                self.deck.set_slide_background(index, value)
            }
            Paint::Ink | Paint::Highlight => self.letters(false, |lines| {
                for run in lines.iter_mut().flat_map(|p| &mut p.runs) {
                    match kind {
                        Paint::Ink => run.color = like(Some(run.color)),
                        _ => run.highlight = Some(like(run.highlight)),
                    }
                }
            }),
            Paint::Fill | Paint::Stroke => {
                let changes: Vec<_> = slide
                    .elements
                    .iter()
                    .filter(|el| self.chosen.contains(&el.id))
                    .filter_map(|el| {
                        let stroke = el.kind.outline()?;
                        let line = || {
                            let (old, width) = stroke.map_or((None, 2.), |s| (Some(s.0), s.1));
                            Some((like(old), width))
                        };
                        match &el.kind {
                            ElementKind::Shape { fill, .. } if kind == Paint::Fill => {
                                Some((el.id, Some(like(*fill)), stroke))
                            }
                            ElementKind::Shape { fill, .. } => Some((el.id, *fill, line())),
                            _ => (kind == Paint::Stroke).then(|| (el.id, None, line())),
                        }
                    })
                    .collect();
                ensure!(!changes.is_empty(), "expected shape");
                self.deck.together(|deck| {
                    changes.into_iter().try_for_each(|(id, fill, stroke)| {
                        deck.set_shape_paint(index, id, fill, stroke)
                    })
                })
            }
        }
    }
}

fn decimal(text: &str) -> String {
    text.trim()
        .chars()
        .map(|c| match c {
            '٠'..='٩' => char::from(b'0' + (u32::from(c) - 0x660) as u8),
            '۰'..='۹' => char::from(b'0' + (u32::from(c) - 0x6f0) as u8),
            '٫' | ',' => '.',
            '−' => '-',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

/// Signed hundredths, without rounding a third decimal or accepting exponents.
fn spacing(text: &str) -> Option<i32> {
    let plain = decimal(text);
    let number = plain.strip_suffix("pt").unwrap_or(&plain).trim_end();
    let digits = number.strip_prefix(['+', '-']).unwrap_or(number);
    let (whole, fraction) = digits.split_once('.').unwrap_or((digits, ""));
    if (whole.is_empty() && fraction.is_empty())
        || fraction.len() > 2
        || !whole
            .bytes()
            .chain(fraction.bytes())
            .all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let value: i32 = format!("{whole}{fraction:0<2}").parse().ok()?;
    (value <= 400_000).then_some(if number.starts_with('-') {
        -value
    } else {
        value
    })
}

/// A size as people type it, to a tenth of a point: 10.5, ١٠٫٥, "18 pt".
fn size(text: &str) -> Option<f32> {
    let plain = decimal(text);
    // The field shows a plus after the size when some letters are larger.
    let plain = plain.trim_end_matches('+').trim_end_matches("pt");
    let size: f32 = plain.trim_end().parse().ok()?;
    let size = (size * 10.).round() / 10.;
    SIZES.contains(&size).then_some(size)
}

fn hex(c: Color) -> String {
    format!("#{:02X}{:02X}{:02X}", c.red(), c.green(), c.blue())
}

/// `#1D4ED8`, `1d4ed8`, or `#14d`.
fn colour(text: &str) -> Option<Color> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let value = u32::from_str_radix(digits, 16).ok()?;
    let [r, g, b] = match digits.len() {
        6 => [value >> 16, value >> 8, value].map(|v| v as u8),
        3 => [value >> 8, value >> 4, value].map(|v| (v as u8 & 15) * 17),
        _ => return None,
    };
    Some(Color::from_rgb_u8(r, g, b))
}

/// The names with these letters in them. The very name comes first, then one
/// that starts with them, then one with a word that does.
fn closest(names: Vec<String>, query: &str) -> Vec<String> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return names;
    }
    let mut found: Vec<_> = names
        .into_iter()
        .filter_map(|name| {
            let low = name.to_lowercase();
            let at = low.find(&query)?;
            let rank = match at {
                0 if low == query => 0,
                0 => 1,
                _ if low[..at].ends_with(' ') => 2,
                _ => 3,
            };
            Some((rank, name))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, name)| name).collect()
}

#[test]
fn exact_spacing_in_hundredths() {
    for (text, expected) in [
        ("1.35", 135),
        ("-٠٫٨", -80),
        ("+۲,۲۵ PT", 225),
        ("−.01", -1),
        ("4000", 400_000),
        ("-4000.00", -400_000),
        ("0", 0),
    ] {
        assert_eq!(spacing(text), Some(expected), "{text}");
    }
    for text in [
        "",
        "—",
        ".",
        "-",
        "NaN",
        "1e2",
        "1.234",
        "1..2",
        "2ptpt",
        "4000.01",
        "-4001",
        "999999999999",
    ] {
        assert_eq!(spacing(text), None, "{text}");
    }
}

#[test]
fn sizes_and_colours_as_people_type_them() {
    for (text, value) in [
        ("18", 18.),
        (" 10.5 ", 10.5),
        ("10,5", 10.5),
        ("١٠٫٥", 10.5),
        ("24 pt", 24.),
        ("12.34", 12.3),
        ("400", 400.),
        ("20+", 20.),
    ] {
        assert_eq!(size(text), Some(value), "{text}");
    }
    for text in ["", "+", "3", "401", "NaN", "inf", "-12", "big", "1 2"] {
        assert_eq!(size(text), None, "{text}");
    }
    let blue = Color::from_rgb_u8(0x1d, 0x4e, 0xd8);
    assert_eq!(colour("#1D4ED8"), Some(blue));
    assert_eq!(colour(" 1d4ed8"), Some(blue));
    assert_eq!(colour("#14d"), Some(Color::from_rgb_u8(0x11, 0x44, 0xdd)));
    assert_eq!(hex(blue), "#1D4ED8");
    for text in ["", "#", "#12", "#1D4ED", "#1D4ED8FF", "blue", "+12345"] {
        assert_eq!(colour(text), None, "{text}");
    }
}

#[test]
fn the_closest_font_comes_first() {
    let names = [
        "Arabic Typesetting",
        "Comic Sans MS",
        "Noto Sans Arabic",
        "Sakkal",
    ];
    let found = closest(names.map(String::from).to_vec(), "ar");
    assert_eq!(found, ["Arabic Typesetting", "Noto Sans Arabic"]);
    let found = closest(names.map(String::from).to_vec(), "SA");
    assert_eq!(found, ["Sakkal", "Comic Sans MS", "Noto Sans Arabic"]);
    assert_eq!(closest(names.map(String::from).to_vec(), " ").len(), 4);
    let names = ["Amiri Quran", "Amiri"].map(String::from).to_vec();
    assert_eq!(closest(names, "amiri"), ["Amiri", "Amiri Quran"]);
}
