// SPDX-License-Identifier: MPL-2.0
//! Footer placeholders and the values cached in DrawingML field runs.
use super::*;
use chrono::{Datelike, Local, NaiveDate};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Footers {
    pub number: bool,
    pub include_time: bool,
    /// None hides the date. An empty string selects automatic updates.
    pub date: Option<String>,
    pub footer: Option<String>,
    pub skip_title: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Slot {
    Number,
    Date,
    Footer,
}
impl Slot {
    pub(crate) fn read(kind: &str) -> Option<Self> {
        match kind {
            "sldNum" => Some(Self::Number),
            "dt" => Some(Self::Date),
            "ftr" => Some(Self::Footer),
            _ => None,
        }
    }
    pub(crate) fn xml(self) -> &'static str {
        match self {
            Self::Number => "sldNum",
            Self::Date => "dt",
            Self::Footer => "ftr",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Number,
    Date(u8),
}
impl Field {
    pub(crate) fn read(kind: &str) -> Option<Self> {
        if kind == "slidenum" {
            return Some(Self::Number);
        }
        let suffix = kind.strip_prefix("datetime")?;
        let n = if suffix.is_empty() {
            1
        } else {
            suffix.parse().ok()?
        };
        (1..=13).contains(&n).then_some(Self::Date(n))
    }
    pub(crate) fn name(self) -> String {
        match self {
            Self::Number => "slidenum".into(),
            Self::Date(n) => format!("datetime{n}"),
        }
    }
    pub(crate) fn value(self, number: i64, rtl: bool) -> String {
        let text = match self {
            Self::Number => number.to_string(),
            Self::Date(n) => {
                let now = Local::now();
                let date = if rtl {
                    hijri(now.date_naive())
                } else {
                    now.format(match n {
                        2 => "%A, %B %e, %Y",
                        3 => "%e %B %Y",
                        4 => "%B %e, %Y",
                        5 => "%e-%b-%y",
                        6 => "%B %Y",
                        7 => "%b-%y",
                        _ => "%m/%d/%Y",
                    })
                    .to_string()
                };
                match n {
                    8 => format!("{date} {}", now.format("%H:%M")),
                    9 => format!("{date} {}", now.format("%I:%M %p")),
                    10 => now.format("%H:%M").to_string(),
                    11 => now.format("%H:%M:%S").to_string(),
                    12 => now.format("%I:%M %p").to_string(),
                    13 => now.format("%I:%M:%S %p").to_string(),
                    _ => date,
                }
            }
        };
        if rtl { digits(&text) } else { text }
    }
}

impl Source {
    pub(crate) fn with_field(mut self, kind: &str) -> Self {
        self.live = Field::read(kind);
        self.field = self.live.is_some() || self.at.is_some();
        self
    }
}

fn digits(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '0'..='9' => char::from_u32('٠' as u32 + c as u32 - '0' as u32).unwrap(),
            _ => c,
        })
        .collect()
}

// Civil Islamic calendar. The epoch is 19 July 622 Gregorian. Each cycle
// of 30 years has 11 leap days, added at the end of the last month.
fn hijri(date: NaiveDate) -> String {
    let days = i64::from(date.num_days_from_ce()) - 227015;
    let year = (30 * days + 10646).div_euclid(10631);
    let mut day = days - 354 * (year - 1) - (3 + 11 * year).div_euclid(30);
    let mut month = 1;
    while month < 12 {
        let length = 29 + month % 2;
        if day < length {
            break;
        }
        day -= length;
        month += 1;
    }
    digits(&format!("{:02}/{month:02}/{year}", day + 1))
}

// Formatting keeps a field. Text supplied by an editor must not become
// its next cached value. Automatic updates bypass these editing paths.
pub(super) fn detach_replacements(old: &[TextParagraph], new: &mut [TextParagraph]) {
    let previous: HashSet<_> = old
        .iter()
        .flat_map(|p| &p.runs)
        .filter(|r| r.origin.live.is_some())
        .map(|r| (r.origin.at(), r.text.as_str()))
        .collect();
    for run in new.iter_mut().flat_map(|p| &mut p.runs) {
        if run.origin.live.is_some() && !previous.contains(&(run.origin.at(), run.text.as_str())) {
            run.origin = run.origin.as_text();
        }
    }
}

impl SlideElement {
    pub(super) fn detach_number_if_replaced(&mut self) {
        if self.footer == Some(Slot::Number)
            && let ElementKind::Shape { paragraphs, .. } = &self.kind
            && !paragraphs
                .iter()
                .flat_map(|p| &p.runs)
                .any(|r| r.origin.live == Some(Field::Number))
        {
            self.footer = None;
        }
    }
}

fn refresh(paragraphs: &mut [TextParagraph], number: i64) {
    for p in paragraphs {
        for run in &mut p.runs {
            if let Some(field) = run.origin.live {
                let rtl = p.rtl || run.proofing.is_arabic();
                run.text = field.value(number, rtl);
            }
        }
    }
}

impl DeckSession {
    pub(super) fn refresh_fields(&mut self) {
        for (index, slide) in self.slides.iter_mut().enumerate() {
            let number = self.first_number + index as i64;
            for el in &mut slide.elements {
                match &mut el.kind {
                    ElementKind::Shape { paragraphs, .. } => {
                        if el.footer == Some(Slot::Number)
                            && !paragraphs
                                .iter()
                                .flat_map(|p| &p.runs)
                                .any(|r| r.origin.live.is_some())
                        {
                            if paragraphs.is_empty() {
                                paragraphs.push(TextParagraph::plain("", 12., false));
                            }
                            let p = &mut paragraphs[0];
                            if p.runs.is_empty() {
                                p.runs.push(TextRun::plain("", 12.));
                            }
                            let first = &mut p.runs[0];
                            first.origin = first.origin.with_field("slidenum");
                        }
                        refresh(paragraphs, number)
                    }
                    ElementKind::Table { rows, .. } => {
                        for cell in rows.iter_mut().flat_map(|row| &mut row.cells) {
                            refresh(&mut cell.paragraphs, number)
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn footers(&self, index: usize) -> Footers {
        let Some(slide) = self.slide(index) else {
            return Footers::default();
        };
        let mut result = Footers {
            skip_title: slide.skip_title,
            ..Default::default()
        };
        for el in &slide.elements {
            let (Some(slot), ElementKind::Shape { paragraphs, .. }) = (el.footer, &el.kind) else {
                continue;
            };
            let text = || {
                paragraphs
                    .iter()
                    .map(TextParagraph::plain_text)
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            match slot {
                Slot::Number => result.number = true,
                Slot::Date => {
                    result.include_time = paragraphs
                        .iter()
                        .flat_map(|p| &p.runs)
                        .any(|r| matches!(r.origin.live, Some(Field::Date(8..=13))));
                    result.date = Some(
                        if paragraphs
                            .iter()
                            .flat_map(|p| &p.runs)
                            .any(|r| matches!(r.origin.live, Some(Field::Date(_))))
                        {
                            String::new()
                        } else {
                            text()
                        },
                    )
                }
                Slot::Footer => result.footer = Some(text()),
            }
        }
        result
    }

    pub fn set_footers(
        &mut self,
        index: usize,
        all: bool,
        settings: Footers,
        rtl: bool,
    ) -> Result<()> {
        ensure!(index < self.slide_count(), "invalid slide");
        self.together(|deck| {
            for i in 0..deck.slide_count() {
                if !all && i != index {
                    continue;
                }
                let slide = &mut deck.slides[i];
                slide.skip_title = settings.skip_title;
                let hide = settings.skip_title && slide.title_layout;
                let current = deck.footers(i);
                for (slot, show, old, x, width) in [
                    (
                        Slot::Date,
                        settings.date.as_deref(),
                        current.date.as_deref(),
                        0.02,
                        0.27,
                    ),
                    (
                        Slot::Footer,
                        settings.footer.as_deref(),
                        current.footer.as_deref(),
                        0.29,
                        0.55,
                    ),
                    (
                        Slot::Number,
                        settings.number.then_some(""),
                        current.number.then_some(""),
                        0.84,
                        0.14,
                    ),
                ] {
                    let show = show.filter(|_| !hide);

                    let elements = &mut deck.slides[i].elements;
                    let Some(value) = show else {
                        elements.retain(|el| el.footer != Some(slot));
                        deck.slides[i].fit_paint_order();
                        continue;
                    };
                    let field = match slot {
                        Slot::Number => Some(Field::Number),
                        Slot::Date if value.is_empty() => {
                            Some(Field::Date(if settings.include_time { 8 } else { 1 }))
                        }
                        _ => None,
                    };
                    let mut p = TextParagraph::plain(
                        field.map_or_else(
                            || value.to_owned(),
                            |f| f.value(deck.first_number + i as i64, rtl),
                        ),
                        12.,
                        rtl,
                    );
                    p.align = match (slot, rtl) {
                        (Slot::Footer, _) => TextAlign::Center,
                        (Slot::Number, false) | (Slot::Date, true) => TextAlign::Right,
                        _ => TextAlign::Left,
                    };
                    if let Some(field) = field {
                        p.runs[0].origin = p.runs[0].origin.with_field(&field.name());
                        p.runs[0].proofing.language =
                            Some((if rtl { "ar-SA" } else { "en-US" }).into());
                    }
                    if let Some(el) = elements.iter_mut().find(|el| el.footer == Some(slot))
                        && let ElementKind::Shape { paragraphs, .. } = &mut el.kind
                    {
                        if old == show
                            && (slot != Slot::Date || current.include_time == settings.include_time)
                            && paragraphs.first().is_some_and(|p| p.rtl == rtl)
                        {
                            continue;
                        }
                        if let Some(run) = paragraphs.first().and_then(|p| p.runs.first()) {
                            let mut styled = run.clone();
                            styled.origin = p.runs[0].origin;
                            if field.is_some() {
                                styled.proofing = p.runs[0].proofing.clone();
                            }
                            styled.text = std::mem::take(&mut p.runs[0].text);
                            p.runs[0] = styled;
                        }
                        *paragraphs = vec![p];
                        validate_paragraphs(paragraphs)?;
                    } else {
                        let left = if rtl { 1. - x - width } else { x };
                        let bounds = Box2::new(
                            deck.width * left,
                            deck.height * 0.92,
                            deck.width * width,
                            deck.height * 0.08,
                        );
                        let id = deck.add_element(
                            i,
                            bounds,
                            ElementKind::Shape {
                                shape: ShapeKind::TextBox,
                                fill: None,
                                stroke: None,
                                paragraphs: vec![p],
                            },
                        )?;
                        deck.slides[i].element_mut(id)?.footer = Some(slot);
                    }
                }
                let slide = &deck.slides[i];
                ensure!(
                    slide.body_glyph_count() <= MAX_SLIDE_GLYPHS
                        && slide.body_text_bytes() <= MAX_SLIDE_BODY_TEXT_BYTES,
                    "slide text limit"
                );
            }
            ensure!(
                deck.total_text_bytes() <= MAX_DECK_TEXT_BYTES,
                "deck text limit"
            );
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(any(feature = "bundled-fonts", not(target_arch = "wasm32")))]
    fn live_after_reopen_and_move() -> Result<()> {
        use std::io::{Cursor, Read};
        #[cfg(all(not(feature = "bundled-fonts"), not(target_arch = "wasm32")))]
        crate::write::common::register_test_font();
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
        deck.add_slide(None, SlideLayoutKind::Blank, false)?;
        deck.set_footers(
            0,
            false,
            Footers {
                number: true,
                date: Some(String::new()),
                footer: Some("A & B".into()),
                ..Default::default()
            },
            false,
        )?;
        let bytes = crate::write::write_pptx_bytes(&deck)?;
        let (mut opened, _) =
            DeckSession::import(&crate::open(&bytes)?, |_| anyhow::bail!("flattened"))?;
        opened.move_slide(0, 1)?;
        let projected = opened.single_slide(1)?.to_deck()?.slide(0).unwrap();
        assert!(projected.paragraphs.iter().any(|p| p.text == "2"));
        assert_eq!(opened.footers(1).footer.as_deref(), Some("A & B"));
        let mut archive =
            zip::ZipArchive::new(Cursor::new(crate::write::write_pptx_bytes(&opened)?))?;
        let mut found = false;
        for i in 0..archive.len() {
            let mut file = archive.by_index(i)?;
            if !file.name()?.starts_with("ppt/slides/slide") {
                continue;
            }
            let mut xml = String::new();
            file.read_to_string(&mut xml)?;
            if xml.contains("slidenum") {
                found = true;
                for token in ["<a:fld", "datetime1", "sldNum", "ftr", "dt", "<a:t>2</a:t>"] {
                    assert!(xml.contains(token), "{token}");
                }
            }
        }
        assert!(found);

        // Overwriting the number must survive both reordering and reimport.
        let el = opened.slides()[1]
            .elements
            .iter()
            .find(|el| el.footer == Some(Slot::Number))
            .unwrap();
        let ElementKind::Shape { paragraphs, .. } = &el.kind else {
            panic!("missing number")
        };
        let mut changed = paragraphs.clone();
        changed[0].runs[0].text = "Manual".into();
        opened.set_shape_paragraphs(1, el.id, changed)?;
        opened.move_slide(1, 0)?;
        let saved = opened.to_deck()?;
        let (again, _) = DeckSession::import(&saved, |_| anyhow::bail!("flattened"))?;
        assert!(!again.footers(0).number);
        assert!(
            saved
                .slide(0)
                .unwrap()
                .paragraphs
                .iter()
                .any(|p| p.text == "Manual")
        );
        Ok(())
    }

    #[test]
    fn dialog_scope_title_and_history() -> Result<()> {
        let mut deck = DeckSession::new_with_layout(
            SlideAspect::Widescreen16x9,
            SlideLayoutKind::Title,
            false,
        )?;
        deck.add_slide(None, SlideLayoutKind::Blank, true)?;
        let settings = Footers {
            number: true,
            date: Some("fixed".into()),
            skip_title: true,
            ..Default::default()
        };
        deck.set_footers(1, true, settings, true)?;
        assert!(!deck.footers(0).number);
        assert_eq!(deck.footers(1).date.as_deref(), Some("fixed"));
        assert!(deck.undo());
        assert!(!deck.footers(1).number);
        assert!(deck.redo());
        assert!(deck.footers(1).number);
        deck.duplicate_slide(1)?;
        let number = |deck: &DeckSession, i: usize| {
            let el = deck.slides()[i]
                .elements
                .iter()
                .find(|el| el.footer == Some(Slot::Number))
                .unwrap();
            let ElementKind::Shape { paragraphs, .. } = &el.kind else {
                panic!("missing number")
            };
            paragraphs[0].plain_text()
        };
        assert_eq!(number(&deck, 2), "٣");
        deck.delete_slide(0)?;
        assert_eq!(number(&deck, 1), "٢");
        deck.set_footers(0, false, Footers::default(), true)?;
        assert!(!deck.footers(0).number);
        assert!(deck.footers(1).number);
        Ok(())
    }

    #[test]
    fn arabic_calendar_and_number() {
        assert_eq!(digits("120"), "١٢٠");
        assert_eq!(
            hijri(chrono::NaiveDate::from_ymd_opt(2024, 7, 8).unwrap()),
            "٠١/٠١/١٤٤٦"
        );
    }
}
