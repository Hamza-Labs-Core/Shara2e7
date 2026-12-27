// SPDX-License-Identifier: MPL-2.0
use super::*;
use shara2e7_core::edit::{Brush, Decoration, Ink, SCHEME};

fn number(s: &str) -> Option<f32> {
    let s: String = s
        .trim()
        .chars()
        .map(|c| match c {
            '٠'..='٩' => char::from(b'0' + (c as u32 - 0x660) as u8),
            '۰'..='۹' => char::from(b'0' + (c as u32 - 0x6f0) as u8),
            '٫' | ',' => '.',
            _ => c,
        })
        .collect();
    s.parse::<f32>().ok().filter(|v| v.is_finite())
}

pub(super) fn opacity(s: &str) -> Option<u8> {
    let v = number(s.trim_end_matches(['%', '٪']))?;
    (0.0..=100.)
        .contains(&v)
        .then_some((v * 255. / 100.).round() as u8)
}
fn ink(s: &str) -> Option<Ink> {
    let s = s.trim();
    let (value, alpha) = match s.split_once('@') {
        Some((value, a)) => (value, opacity(a)?),
        None => (s, 255),
    };
    if let Some(i) = SCHEME
        .iter()
        .position(|name| name.eq_ignore_ascii_case(value))
    {
        return Some(Ink::Theme(i, alpha));
    }
    let hex = value.strip_prefix('#').unwrap_or(value);
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let n = u32::from_str_radix(hex, 16).ok()?;
    let [a, b, c, d] = n.to_be_bytes();
    match hex.len() {
        6 => Some(Ink::Rgb([b, c, d, alpha])),
        8 if !s.contains('@') => Some(Ink::Rgb([a, b, c, d])),
        _ => None,
    }
}

pub(super) fn read(key: &str, choice: i32, a: &str, b: &str, value: &str) -> Option<Decoration> {
    use Decoration::*;
    let i = usize::try_from(choice).ok()?;
    if let Some(property) = ["shadow", "glow", "reflection", "soft", "wordart", "warp"]
        .iter()
        .position(|k| *k == key)
    {
        return Some(Effect(property, i));
    }
    Some(match key {
        "solid" => Fill(Brush::Solid(Some(ink(a)?))),
        "angle" => Angle(number(value)?.round().rem_euclid(360.) as u16),
        "opacity" => PictureOpacity(opacity(value)?),
        "gradient" => {
            let angle = number(value)?.round().rem_euclid(360.) as u16;
            Fill(Brush::Linear(angle, vec![(0, ink(a)?), (100000, ink(b)?)]))
        }
        "pattern" => Fill(Brush::Pattern(i, ink(a)?, ink(b)?)),
        "style" if i < 3 => Style(i as u8 + 1, ink(a)?),
        "ink" => Outline(Some(ink(a)?)),
        "width" => Width(number(value)? * 4. / 3.),
        "dash" => Dash(i),
        "start" => Start(i),
        "end" => End(i),
        "cap" => Cap(i),
        "join" => Join(i),
        "compound" => Compound(i),
        _ => return None,
    })
}

impl State {
    pub(super) fn decorate(&mut self, edit: Decoration) -> Result<()> {
        let index = self.index;
        let ids: Vec<_> = self
            .current()
            .elements
            .iter()
            .filter(|el| {
                self.chosen.contains(&el.id)
                    && match edit {
                        Decoration::Effect(4 | 5, _) => matches!(&el.kind, ElementKind::Shape { paragraphs, .. } if paragraphs.iter().any(|p| !p.runs.is_empty())),
                        Decoration::Effect(..) => matches!(el.kind, ElementKind::Shape { .. } | ElementKind::Image {..}),
                        _ => el.kind.outline().is_some(),
                    }
                    && (!matches!(edit, Decoration::Fill(_))
                        || matches!(el.kind, ElementKind::Shape { .. }))
            })
            .map(|el| el.id)
            .collect();
        ensure!(!ids.is_empty(), "select a shape or line");
        self.deck.together(|deck| {
            ids.iter()
                .try_for_each(|id| deck.decorate(index, *id, edit.clone()))
        })?;
        tracing::info!(count = ids.len(), "shape appearance applied");
        Ok(())
    }
}

#[test]
fn physical_angles_and_opacity_in_both_languages() {
    assert_eq!(
        read("gradient", 0, "accent1@٥٠", "00ffaa00", "٣١٥"),
        read("gradient", 0, "accent1@50", "#00FFAA00", "-45")
    );
    assert_eq!(ink("accent6@٥٠٪"), Some(Ink::Theme(9, 128)));
    assert_eq!(ink("#00ffaa00"), Some(Ink::Rgb([0, 255, 170, 0])));
    assert_eq!(read("width", 0, "", "", "١٫٥"), Some(Decoration::Width(2.)));
    assert!(ink("accent7").is_none());
    assert!(opacity("NaN").is_none());
    assert!(read("gradient", 0, "accent1", "bad", "0").is_none());
}
