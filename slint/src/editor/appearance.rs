// SPDX-License-Identifier: MPL-2.0
use super::*;
use shara2e7_core::edit::{Brush, Decoration, Focus, Ink, Radial, Rings, SCHEME};

pub(super) fn background(
    s: &mut State,
    key: &str,
    choice: i32,
    a: &str,
    b: &str,
    value: &str,
) -> Result<()> {
    use shara2e7_core::edit::Background;
    let index = s.index;
    let slide = s.current();
    tracing::info!(index, action = key, all = key == "all", "slide background");
    if key == "master" {
        let hide = !slide.hide_master_graphics;
        s.deck.hide_background_graphics(index, hide, false)?;
        s.hint = Some(if hide {
            ("أُخفيت رسومات الخلفية", "Background graphics hidden")
        } else {
            ("ظهرت رسومات الخلفية", "Background graphics shown")
        });
        return Ok(());
    }
    let current = slide
        .background_fill
        .clone()
        .unwrap_or(Background::Solid(slide.background));
    let palette = s.deck.theme_colors(index);
    let color = |c: Ink| match c {
        Ink::Rgb(c) => c,
        Ink::Theme(i, alpha) => {
            let mut c = palette[i];
            c[3] = alpha;
            c
        }
    };
    let fill = if key == "all" {
        current
    } else if key == "fit" {
        use shara2e7_core::edit::PictureMode;
        let Background::Picture {
            format,
            bytes,
            opacity,
            ..
        } = current
        else {
            anyhow::bail!("choose a picture")
        };
        let mode = match choice {
            0 => PictureMode::Stretch,
            1 => PictureMode::Tile,
            2 => {
                let image = format.decode(&bytes)?;
                PictureMode::cover(
                    (image.width(), image.height()),
                    (s.deck.width(), s.deck.height()),
                )
            }
            _ => anyhow::bail!("unknown fit"),
        };
        Background::Picture {
            format,
            bytes,
            mode,
            opacity,
        }
    } else {
        match read(key, choice, a, b, value).context("invalid background")? {
            Decoration::Fill(Brush::Solid(Some(c))) => Background::Solid(color(c)),
            Decoration::Fill(Brush::Linear(angle, stops)) => Background::Linear {
                angle: u32::from(angle) * 60000,
                stops: stops.into_iter().map(|(at, c)| (at, color(c))).collect(),
            },
            Decoration::Fill(Brush::Radial(radial, stops)) => Background::Radial {
                radial,
                stops: stops.into_iter().map(|(at, c)| (at, color(c))).collect(),
            },
            Decoration::Fill(Brush::Pattern(preset, fg, bg)) => Background::Pattern {
                preset,
                foreground: color(fg),
                background: color(bg),
            },
            Decoration::Angle(angle) => {
                let Background::Linear { stops, .. } = current else {
                    anyhow::bail!("choose a gradient")
                };
                Background::Linear {
                    angle: u32::from(angle) * 60000,
                    stops,
                }
            }
            Decoration::PictureOpacity(opacity) => {
                let Background::Picture {
                    format,
                    bytes,
                    mode,
                    ..
                } = current
                else {
                    anyhow::bail!("choose a picture")
                };
                Background::Picture {
                    format,
                    bytes,
                    mode,
                    opacity,
                }
            }
            _ => anyhow::bail!("unknown background"),
        }
    };
    s.deck.set_background(index, fill, key == "all")?;
    s.hint = Some(if key == "all" {
        (
            "طُبّقت الخلفية على كل الشرائح",
            "Background applied to all slides",
        )
    } else {
        ("تغيّرت خلفية الشريحة", "Slide background changed")
    });
    Ok(())
}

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

/// The colours of a gradient at equal steps: the first, and those after it with ; between
/// them.
pub(super) fn stops(first: &str, others: &str) -> Option<Vec<(u32, Ink)>> {
    let colors = std::iter::once(first)
        .chain(others.split([';', '؛']).filter(|c| !c.trim().is_empty()))
        .map(ink)
        .collect::<Option<Vec<_>>>()?;
    let last = colors
        .len()
        .checked_sub(1)
        .filter(|n| (1..10).contains(n))?;
    let at = |i: usize| (i * 100000 / last) as u32;
    let placed = colors.into_iter().enumerate();
    Some(placed.map(|(i, color)| (at(i), color)).collect())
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
            Fill(Brush::Linear(angle, stops(a, b)?))
        }
        "radial" => {
            let radial = Radial {
                focus: *Focus::ALL.get(i % 5)?,
                rings: *Rings::ALL.get(i / 5)?,
            };
            Fill(Brush::Radial(radial, stops(a, b)?))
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
