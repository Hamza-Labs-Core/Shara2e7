// SPDX-License-Identifier: MPL-2.0
//! Checks on editable content. Reading order is the order in the shape tree.
use super::*;
use crate::proofing::has_arabic;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    Title,
    Description,
    Contrast,
    Order,
    Header,
    Arabic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finding {
    pub index: usize,
    pub object: Option<u64>,
    pub problem: Problem,
}

type Colour = [u8; 4];

fn over(fg: Colour, bg: Colour) -> Colour {
    let a = u32::from(fg[3]);
    let mut result = [255; 4];
    for i in 0..3 {
        result[i] = ((u32::from(fg[i]) * a + u32::from(bg[i]) * (255 - a) + 127) / 255) as u8;
    }
    result
}

fn luminance(c: Colour) -> f32 {
    let [r, g, b, _] = c.map(|v| {
        let v = f32::from(v) / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn ink(bg: Colour) -> Colour {
    if luminance(bg) > 0.179 {
        [0, 0, 0, 255]
    } else {
        [255; 4]
    }
}

fn weak(run: &TextRun, bg: Colour) -> bool {
    let a = luminance(bg) + 0.05;
    let b = luminance(over(run.color, bg)) + 0.05;
    let minimum = if run.font_size >= 18. || (run.bold && run.font_size >= 14.) {
        3.
    } else {
        4.5
    };
    a.max(b) / a.min(b) < minimum
}

fn arabic(run: &TextRun) -> bool {
    run.proofing.language.as_deref().is_some_and(|tag| {
        tag.split('-')
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("ar"))
    })
}

#[derive(Default)]
struct Checks {
    contrast: bool,
    arabic: bool,
}

impl Checks {
    fn text(&mut self, paragraphs: &[TextParagraph], bg: Colour) {
        for p in paragraphs {
            for r in &p.runs {
                if r.text.trim().is_empty() {
                    continue;
                }
                self.contrast |= weak(r, over(r.highlight.unwrap_or_default(), bg));
                self.arabic |= has_arabic(&r.text) && (!p.rtl || !arabic(r));
            }
        }
    }
}

impl SlideElement {
    pub fn description(&self) -> &str {
        match &self.kind {
            ElementKind::Image { alt, .. } => alt,
            _ => &self.info.description,
        }
    }
    pub fn object_name(&self) -> &str {
        self.info.name.as_deref().unwrap_or_default()
    }
    fn read_aloud(&self) -> bool {
        !self.kind.is_hidden()
            && !self.info.hidden
            && !self.info.decorative
            && !self
                .group_info
                .iter()
                .any(|group| group.hidden || group.decorative)
    }
    pub fn is_title(&self) -> bool {
        let ElementKind::Shape { paragraphs, .. } = &self.kind else {
            return false;
        };
        self.title
            && paragraphs
                .iter()
                .flat_map(|p| &p.runs)
                .any(|r| !r.text.trim().is_empty())
    }
}

impl DeckSession {
    pub fn accessibility(&self) -> Vec<Finding> {
        use Problem::*;
        let mut result = vec![];
        for (index, slide) in self.slides.iter().enumerate() {
            let mut report = |object, problem| {
                result.push(Finding {
                    index,
                    object,
                    problem,
                })
            };
            if !slide
                .elements
                .iter()
                .any(|e| e.read_aloud() && e.is_title())
            {
                report(None, Title);
            }
            let mut previous: Option<&SlideElement> = None;
            for el in slide
                .elements
                .iter()
                .filter(|e| e.read_aloud() && e.footer.is_none())
            {
                let mut checks = Checks::default();
                let id = Some(el.id);
                let bg = slide.background;
                match &el.kind {
                    ElementKind::Shape {
                        shape,
                        fill,
                        paragraphs,
                        ..
                    } => {
                        if !el.title
                            && *shape != ShapeKind::TextBox
                            && el.description().trim().is_empty()
                        {
                            report(id, Description);
                        }
                        checks.text(paragraphs, over(fill.unwrap_or_default(), bg));
                    }
                    ElementKind::Image { alt, .. } if alt.trim().is_empty() => {
                        report(id, Description)
                    }
                    ElementKind::Table { style, rows, .. } => {
                        if !style.flags[0] {
                            report(id, Header);
                        }
                        for cell in rows.iter().flat_map(|row| &row.cells) {
                            checks.text(&cell.paragraphs, over(cell.fill.unwrap_or_default(), bg));
                        }
                    }
                    _ => {}
                }
                if checks.contrast {
                    report(id, Contrast);
                }
                if checks.arabic {
                    report(id, Arabic);
                }
                if let Some(prev) = previous
                    && (el.is_title()
                        || (!prev.is_title() && el.bounds.y + el.bounds.h <= prev.bounds.y))
                {
                    report(id, Order);
                }
                previous = Some(el);
            }
        }
        result
    }

    /// Apply a finding returned by the current scan.
    pub fn repair(&mut self, f: Finding, value: &str) -> Result<u64> {
        use Problem::*;
        let i = f.index;
        let slide = self.slide(i).context("missing slide")?;
        if f.problem == Title {
            let text = value.trim();
            ensure!(!text.is_empty(), "empty title");
            let rtl = has_arabic(text);
            let mut p = TextParagraph::plain(text, 32., rtl);
            p.runs[0].color = ink(slide.background);
            if rtl {
                p.runs[0].proofing.language = Some("ar-SA".into());
            }
            if let Some(el) = slide.elements.iter().find(|e| {
                e.title
                    && e.read_aloud()
                    && !e.is_title()
                    && matches!(e.kind, ElementKind::Shape { .. })
            }) {
                let id = el.id;
                self.set_shape_paragraphs(i, id, vec![p])?;
                return Ok(id);
            }
            let id = self.add_element(
                i,
                Box2::new(
                    self.width() * 0.05,
                    self.height() * 0.03,
                    self.width() * 0.9,
                    self.height() * 0.14,
                ),
                ElementKind::Shape {
                    shape: ShapeKind::TextBox,
                    fill: None,
                    stroke: None,
                    paragraphs: vec![p],
                },
            )?;
            let elements = &mut self.slides[i].elements;
            elements.rotate_right(1);
            elements[0].title = true;
            self.slides[i].paint_outermost(&HashSet::from([id]), false);
            return Ok(id);
        }
        let id = f.object.context("missing object")?;
        let el = slide.element(id).context("missing object")?;
        let bg = slide.background;
        match f.problem {
            Title => unreachable!(),
            Order => self.stack_elements(
                i,
                &[id],
                if el.is_title() {
                    Stack::Back
                } else {
                    Stack::Backward
                },
            )?,
            Header => {
                ensure!(
                    matches!(&el.kind, ElementKind::Table { style, .. } if !style.flags[0]),
                    "expected table without header"
                );
                self.edit_table(i, id, TableEdit::Toggle("firstRow"))?;
            }
            Description => {
                let text = value.trim();
                ensure!(
                    !text.is_empty() && text.len() <= MAX_ALT_TEXT_BYTES,
                    "invalid description"
                );
                let mut info = el.object_info();
                info.description = text.into();
                self.set_object_info(i, &[id], info)?;
            }
            Contrast | Arabic => {
                ensure!(
                    matches!(
                        el.kind,
                        ElementKind::Shape { .. } | ElementKind::Table { .. }
                    ),
                    "no editable text"
                );
                self.push_undo();
                let correct = |ps: &mut [TextParagraph], fill: Option<Colour>| {
                    let bg = over(fill.unwrap_or_default(), bg);
                    for p in ps {
                        for r in &mut p.runs {
                            if f.problem == Arabic && has_arabic(&r.text) {
                                p.rtl = true;
                                if !arabic(r) {
                                    r.proofing.language = Some("ar-SA".into());
                                }
                            } else if f.problem == Contrast && !r.text.trim().is_empty() {
                                let paper = over(r.highlight.unwrap_or_default(), bg);
                                if weak(r, paper) {
                                    r.color = ink(paper);
                                }
                            }
                        }
                    }
                };
                match &mut self.slides[i].element_mut(id)?.kind {
                    ElementKind::Shape {
                        paragraphs, fill, ..
                    } => correct(paragraphs, *fill),
                    ElementKind::Table { rows, .. } => {
                        for cell in rows.iter_mut().flat_map(|row| &mut row.cells) {
                            correct(&mut cell.paragraphs, cell.fill);
                        }
                    }
                    _ => bail!("no text"),
                }
            }
        }
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Problem::*;

    fn shape(deck: &mut DeckSession) -> u64 {
        deck.add_element(
            0,
            Box2::new(50., 300., 200., 80.),
            ElementKind::Shape {
                shape: ShapeKind::Ellipse,
                fill: Some([255; 4]),
                stroke: None,
                paragraphs: vec![TextParagraph::plain("مرحبا", 16., false)],
            },
        )
        .unwrap()
    }
    fn find(deck: &DeckSession, kind: Problem) -> Finding {
        deck.accessibility()
            .into_iter()
            .find(|f| f.problem == kind)
            .unwrap()
    }

    #[test]
    fn checker_uses_inspector_metadata_and_skips_decorative_objects() {
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let id = shape(&mut deck);
        let mut info = deck.slides()[0].object_info(&[id]).unwrap();
        info.name = Some("Overview".into());
        info.decorative = true;
        deck.set_object_info(0, &[id], info.clone()).unwrap();
        assert!(deck.accessibility().iter().all(|f| f.object != Some(id)));
        info.decorative = false;
        deck.set_object_info(0, &[id], info).unwrap();
        let finding = find(&deck, Description);
        deck.repair(finding, "Diagram").unwrap();
        let saved = deck.slides()[0].object_info(&[id]).unwrap();
        assert_eq!(saved.name.as_deref(), Some("Overview"));
        assert_eq!(saved.description, "Diagram");
        assert!(deck.undo());
        assert_eq!(find(&deck, Description).object, Some(id));
    }

    #[test]
    fn check_and_fix_slide_and_table() {
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let id = shape(&mut deck);
        let mut arabic = TextParagraph::plain("العربية", 16., true);
        arabic.runs[0].color = [201, 201, 201, 255];
        deck.set_shape_paragraphs(0, id, vec![arabic]).unwrap();
        let mut style = TableStyle::default();
        style.flags[0] = false;
        let table = deck
            .add_element(
                0,
                Box2::new(50., 160., 200., 80.),
                ElementKind::Table {
                    style,
                    rtl: true,
                    col_widths: vec![200.],
                    rows: vec![TableRow {
                        origin: Default::default(),
                        height: 80.,
                        cells: vec![TableCell::text("Header", false)],
                    }],
                },
            )
            .unwrap();
        assert_eq!(find(&deck, Order).object, Some(table));
        for (problem, value) in [
            (Title, "مقدمة"),
            (Description, "دائرة"),
            (Contrast, ""),
            (Arabic, ""),
            (Header, ""),
            (Order, ""),
        ] {
            let f = find(&deck, problem);
            deck.repair(f, value).unwrap();
        }
        assert!(deck.accessibility().is_empty());
        let mut p = TextParagraph::plain("نص", 18., false);
        p.runs[0].proofing.language = Some("ar-EG".into());
        deck.set_shape_paragraphs(0, id, vec![p]).unwrap();
        assert_eq!(find(&deck, Arabic).object, Some(id));
    }

    #[test]
    #[cfg(any(feature = "bundled-fonts", not(target_arch = "wasm32")))]
    fn descriptions_title_and_order_survive_both_save_paths() {
        #[cfg(not(feature = "bundled-fonts"))]
        crate::write::common::register_test_font();
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let shape = shape(&mut deck);
        let picture = deck
            .insert_picture(0, Picture::from_rgba(2, 2, vec![255; 16]).unwrap())
            .unwrap();
        let title = find(&deck, Title);
        deck.repair(title, "Introduction").unwrap();
        for (object, text) in [(shape, "شكل & مثال"), (picture, "A \"picture\"")] {
            let f = find(&deck, Description);
            assert_eq!(f.object, Some(object));
            deck.repair(f, text).unwrap();
        }
        deck.stack_elements(0, &[picture], Stack::Backward).unwrap();
        let reopen = |d: &DeckSession| {
            let bytes = crate::write::write_pptx_bytes(d).unwrap();
            let source = crate::open(&bytes).unwrap();
            DeckSession::import(&source, |_| bail!("unexpected flattening"))
                .unwrap()
                .0
        };
        let mut opened = reopen(&deck);
        let elements = &opened.slides()[0].elements;
        assert!(elements[0].is_title());
        assert_eq!(elements[1].description(), "A \"picture\"");
        assert_eq!(elements[2].description(), "شكل & مثال");
        let id = elements[2].id;
        let name = elements[2].object_name().to_owned();
        opened
            .repair(
                Finding {
                    index: 0,
                    object: Some(id),
                    problem: Description,
                },
                "Updated & saved",
            )
            .unwrap();
        opened.stack_elements(0, &[id], Stack::Backward).unwrap();
        let saved = reopen(&opened);
        let first = &saved.slides()[0].elements[1];
        assert_eq!(first.description(), "Updated & saved");
        assert_eq!(first.object_name(), name);
    }
}
