// SPDX-License-Identifier: MPL-2.0
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hyperlink {
    External(Arc<str>),
    Slide(u64),
    First,
    Last,
    Next,
    Previous,
    /// Suppress a click action retained in the original XML.
    Removed,
}
impl Hyperlink {
    pub fn external(value: &str) -> Result<Self> {
        let value = value.trim();
        ensure!(
            !value.is_empty()
                && value.len() <= 4096
                && !value.chars().any(|c| c.is_control()
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
            "invalid link"
        );
        let lower = value.to_ascii_lowercase();
        let web = ["https://", "http://", "mailto:"]
            .iter()
            .any(|&s| lower.strip_prefix(s).is_some_and(|tail| !tail.is_empty()));
        let drive = value
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic)
            && (value.get(1..3) == Some(":\\") || value.get(1..3) == Some(":/"));
        ensure!(
            web || ((!value.contains(':') || drive && !value[2..].contains(':'))
                && !value.starts_with(['\\', '-'])
                && !value.starts_with("//")),
            "unsupported link"
        );
        Ok(Self::External(value.into()))
    }
    pub fn destination(&self, deck: &DeckSession, at: usize) -> Option<usize> {
        let i = match self {
            Self::Slide(id) => deck.slides.iter().position(|s| s.id == *id)?,
            Self::First => 0,
            Self::Last => deck.slide_count().checked_sub(1)?,
            Self::Next => at.checked_add(1)?,
            Self::Previous => at.checked_sub(1)?,
            _ => return None,
        };
        (i < deck.slide_count()).then_some(i)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResizeMode {
    Fit,
    Maximize,
    Keep,
}

impl DeckSession {
    pub fn set_shape_link(&mut self, index: usize, id: u64, link: Hyperlink) -> Result<()> {
        let el = self
            .slide(index)
            .and_then(|s| s.element(id))
            .context("missing shape")?;
        if el.hyperlink.as_ref() != Some(&link) {
            self.push_undo();
            self.slides[index].element_mut(id)?.hyperlink = Some(link);
        }
        Ok(())
    }
    pub fn resize_slides(&mut self, aspect: SlideAspect, mode: ResizeMode) -> Result<()> {
        let (w, h) = aspect.dimensions()?;
        if (w, h) == (self.width, self.height) {
            return Ok(());
        }
        let (sx, sy) = (w / self.width, h / self.height);
        let scale = match mode {
            ResizeMode::Fit => sx.min(sy),
            ResizeMode::Maximize => sx.max(sy),
            ResizeMode::Keep => 1.,
        };
        let (dx, dy) = (
            (w - self.width * scale) / 2.,
            (h - self.height * scale) / 2.,
        );
        let text = |lines: &mut [TextParagraph]| {
            for run in lines.iter_mut().flat_map(|p| &mut p.runs) {
                run.font_size = (run.font_size * scale).clamp(4., 400.);
            }
        };
        self.push_undo();
        (self.width, self.height) = (w, h);
        for guide in &mut self.guides.lines {
            guide.at = guide.at * scale + if guide.upright { dx } else { dy };
        }
        for el in self.slides.iter_mut().flat_map(|s| &mut s.elements) {
            let b = el.bounds;
            el.bounds = Box2::new(b.x * scale + dx, b.y * scale + dy, b.w * scale, b.h * scale);
            if scale == 1. {
                continue;
            }
            for m in &mut el.text_frame.margins {
                *m = (*m as f32 * scale).round() as i32;
            }
            match &mut el.kind {
                ElementKind::Shape {
                    paragraphs, stroke, ..
                } => {
                    text(paragraphs);
                    if let Some((_, width)) = stroke {
                        *width *= scale;
                    }
                }
                ElementKind::Table {
                    col_widths, rows, ..
                } => {
                    for width in col_widths {
                        *width *= scale;
                    }
                    for row in rows {
                        row.height *= scale;
                        for cell in &mut row.cells {
                            text(&mut cell.paragraphs);
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Result<DeckSession> {
        #[cfg(all(not(feature = "bundled-fonts"), not(target_arch = "wasm32")))]
        crate::write::common::register_test_font();
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
        deck.add_slide(None, SlideLayoutKind::Blank, false)?;
        let mut line = TextParagraph::plain("Read", 20., false);
        line.runs[0].hyperlink = Some(Hyperlink::external("https://example.test/a?x=1&y=2")?);
        line.runs.push(TextRun::plain(" more", 20.));
        let id = deck.add_element(
            0,
            Box2::new(80., 40., 240., 80.),
            ElementKind::Shape {
                shape: ShapeKind::Rect,
                fill: None,
                stroke: None,
                paragraphs: vec![line],
            },
        )?;
        deck.set_shape_link(0, id, Hyperlink::Slide(deck.slides()[1].id))?;
        Ok(deck)
    }

    #[test]
    fn blank_slide_has_no_transition_or_trailing_markup() -> Result<()> {
        let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
        let parts = crate::keep::assemble(&deck)?;
        let xml = std::str::from_utf8(&parts["ppt/slides/slide1.xml"])?;
        assert!(xml.ends_with("</p:cSld></p:sld>"));
        Ok(())
    }

    #[test]
    fn resizing_blank_slides_requires_rewriting_presentation_properties() -> Result<()> {
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
        let baseline = deck.slides().to_vec();
        let bytes = crate::write::write_pptx_bytes(&deck)?;
        deck.resize_slides(SlideAspect::Standard4x3, ResizeMode::Keep)?;
        assert_eq!(deck.slides(), baseline);
        assert!(crate::write::with_original_slides(&bytes, &baseline, &deck).is_none());
        Ok(())
    }

    #[test]
    fn schemes_and_misleading_addresses() {
        for invalid in [
            "javascript:alert(1)",
            " VBscript:msgbox(1)",
            "data:text/html,hello",
            "shell:run",
            "file://server/share",
            "//server/share",
            r"\\server\example",
            "https:\n//example.test",
            "ab\u{202e}cd",
            "",
        ] {
            assert!(Hyperlink::external(invalid).is_err(), "{invalid}");
        }
        for value in [
            "http://example.test",
            "https://example.test",
            "mailto:name@example.test",
            "../notes.pdf",
            r"C:\work\notes.pdf",
        ] {
            assert!(Hyperlink::external(value).is_ok(), "{value}");
        }
    }

    #[test]
    fn resizing_is_one_edit() -> Result<()> {
        for (mode, expected) in [
            (ResizeMode::Fit, Box2::new(60., 97.5, 180., 60.)),
            (ResizeMode::Maximize, Box2::new(-40., 40., 240., 80.)),
            (ResizeMode::Keep, Box2::new(-40., 40., 240., 80.)),
        ] {
            let mut deck = sample()?;
            let before = deck.slides().to_vec();
            deck.resize_slides(SlideAspect::Standard4x3, mode)?;
            assert_eq!(deck.slides()[0].elements[0].bounds, expected);
            assert!(deck.undo());
            assert_eq!(deck.width(), 960.);
            assert_eq!(deck.slides(), before);
            assert!(deck.redo());
            assert_eq!(deck.width(), 720.);
            assert_eq!(deck.slides()[0].elements[0].bounds, expected);
            let invalid = SlideAspect::Custom {
                width: f32::NAN,
                height: 100.,
            };
            assert!(deck.resize_slides(invalid, mode).is_err());
            assert!(deck.undo());
            assert_eq!(deck.width(), 960.);
        }
        Ok(())
    }

    #[test]
    fn links_and_page_size_survive_both_packages() -> Result<()> {
        let mut deck = sample()?;
        deck.set_footers(
            0,
            true,
            footer::Footers {
                number: true,
                ..Default::default()
            },
            true,
        )?;
        for odp in [false, true] {
            let bytes = if odp {
                crate::write::write_odp_bytes(&deck, None)?
            } else {
                crate::write::write_pptx_bytes(&deck)?
            };
            let source = crate::open(&bytes)?;
            let (mut again, _) = DeckSession::import(&source, |_| anyhow::bail!("flattened"))?;
            let el = &again.slides()[0].elements[0];
            assert_eq!(el.hyperlink, Some(Hyperlink::Slide(again.slides()[1].id)));
            let ElementKind::Shape { paragraphs, .. } = &el.kind else {
                panic!("lost text")
            };
            assert_eq!(
                paragraphs[0].runs[0].hyperlink,
                Some(Hyperlink::external("https://example.test/a?x=1&y=2")?)
            );
            assert!(paragraphs[0].runs[1].hyperlink.is_none());
            assert!(again.footers(0).number);
            let baseline = again.slides().to_vec();
            again.resize_slides(
                SlideAspect::Custom {
                    width: 540.,
                    height: 960.,
                },
                ResizeMode::Fit,
            )?;
            let saved = if odp {
                crate::write::write_odp_bytes(&again, Some((&bytes, &baseline)))?
            } else {
                crate::write::write_pptx_bytes(&again)?
            };
            let slide = crate::open(&saved)?.slide(0).unwrap();
            assert!((slide.page.width - 540.).abs() < 0.01);
            assert!((slide.page.height - 960.).abs() < 0.01);
        }
        Ok(())
    }

    #[test]
    fn time_and_title_visibility_reopen() -> Result<()> {
        let mut deck = sample()?;
        deck.set_footers(
            0,
            true,
            footer::Footers {
                number: true,
                include_time: true,
                date: Some(String::new()),
                skip_title: true,
                ..Default::default()
            },
            true,
        )?;
        let saved = deck.to_deck()?;
        let (deck, _) = DeckSession::import(&saved, |_| anyhow::bail!("flattened"))?;
        let settings = deck.footers(1);
        assert!(settings.include_time && settings.skip_title && settings.number);
        Ok(())
    }

    #[test]
    fn slide_jump_tracks_reorder_and_removal() -> Result<()> {
        let mut deck = sample()?;
        deck.move_slide(1, 0)?;
        let el = &deck.slides()[1].elements[0];
        let id = el.id;
        assert_eq!(
            el.hyperlink.as_ref().unwrap().destination(&deck, 1),
            Some(0)
        );
        for (link, to) in [
            (Hyperlink::First, 0),
            (Hyperlink::Last, 1),
            (Hyperlink::Previous, 0),
        ] {
            deck.set_shape_link(1, id, link)?;
            assert!(
                deck.to_deck()?
                    .slide(1)
                    .unwrap()
                    .jumps
                    .iter()
                    .any(|(_, i)| *i == to)
            );
        }
        deck.set_shape_link(1, id, Hyperlink::Removed)?;
        assert!(deck.to_deck()?.slide(1).unwrap().jumps.is_empty());
        assert!(deck.undo());
        assert_eq!(
            deck.slides()[1].elements[0].hyperlink,
            Some(Hyperlink::Previous)
        );
        Ok(())
    }
}
