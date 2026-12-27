// SPDX-License-Identifier: MPL-2.0
//! A format sample owns no slide, selection, attachment or image target.
use super::*;
use std::ops::Range;

#[derive(Clone)]
pub struct Formatting {
    text: Option<TextParagraph>,
    paragraph: bool,
    surface: Surface,
}

#[derive(Clone)]
enum Surface {
    Text,
    Shape(Option<[u8; 4]>, Option<([u8; 4], f32)>, Box<Appearance>),
    Line(Option<([u8; 4], f32)>, Box<Appearance>),
    Picture(PictureEffects, Box<Appearance>),
    Cell(CellFormat, Option<[u8; 4]>),
    Clear,
}

fn whole(lines: &[TextParagraph], part: &Range<usize>) -> bool {
    let mut at = 0;
    let mut start = false;
    for line in lines {
        start |= at == part.start;
        at += line.text_bytes();
        if start && (part.end == at || part.end == at + 1) {
            return true;
        }
        at += 1;
    }
    false
}

impl Formatting {
    pub fn clear() -> Self {
        Self {
            text: None,
            paragraph: true,
            surface: Surface::Clear,
        }
    }

    pub fn copy(
        el: &SlideElement,
        cell: (usize, usize),
        part: Option<&Range<usize>>,
    ) -> Option<Self> {
        let appearance = || {
            Box::new(if part.is_some() {
                Appearance::default()
            } else {
                el.sampled_appearance()
            })
        };
        let (surface, lines) = match &el.kind {
            ElementKind::Shape {
                shape: ShapeKind::Line,
                stroke,
                ..
            }
            | ElementKind::Kept {
                what: KeptKind::Connector,
                hidden: false,
                stroke,
                ..
            } => (Surface::Line(*stroke, appearance()), None),
            ElementKind::Shape {
                fill,
                stroke,
                paragraphs,
                ..
            } => (
                Surface::Shape(*fill, *stroke, appearance()),
                Some(paragraphs),
            ),
            ElementKind::Image { effects, .. } => (Surface::Picture(*effects, appearance()), None),
            ElementKind::Table { rows, .. } => {
                let cell = rows.get(cell.0)?.cells.get(cell.1)?;
                (
                    Surface::Cell(cell.format, cell.fill),
                    Some(&cell.paragraphs),
                )
            }
            _ => return None,
        };
        let mut sample = Self {
            text: None,
            paragraph: true,
            surface,
        };
        if let Some(lines) = lines {
            let mut line = if let Some(part) = part {
                sample.surface = Surface::Text;
                sample.paragraph = whole(lines, part);
                if part.is_empty() {
                    if lines.is_empty() {
                        return None;
                    }
                    let mut line = lines.get(lines_of(lines, part).start)?.clone();
                    line.runs = look_at(lines, part.start).into_iter().collect();
                    line
                } else {
                    part_of(lines, part).into_iter().next()?
                }
            } else {
                lines
                    .first()
                    .cloned()
                    .unwrap_or_else(|| TextParagraph::plain("", 22., false))
            };
            line.runs.truncate(1);
            if let Some(run) = line.runs.first_mut() {
                run.text = String::new();
                run.hyperlink = None;
                run.origin = Source::default();
                run.proofing = Proofing::default();
            }
            line.origin = Source::default();
            sample.text = Some(line);
        }
        Some(sample)
    }

    fn paint_text(
        &self,
        lines: &mut [TextParagraph],
        part: Option<&Range<usize>>,
        size: f32,
        ink: [u8; 4],
    ) {
        if lines.is_empty() {
            return;
        }
        let paragraph = self.paragraph && part.is_none_or(|p| whole(lines, p));
        let paint = |lines: &mut [TextParagraph]| {
            for line in lines {
                let clean;
                let style = if let Some(style) = &self.text {
                    style
                } else {
                    clean = TextParagraph::plain("", size, line.rtl);
                    &clean
                };
                if paragraph {
                    line.rtl = style.rtl;
                    line.align = style.align;
                    line.list = style.list;
                    line.space = style.space;
                    line.tabs = style.tabs.clone();
                }
                if let Some(first) = style.runs.first() {
                    for run in &mut line.runs {
                        *run = TextRun {
                            text: std::mem::take(&mut run.text),
                            hyperlink: run.hyperlink.take(),
                            origin: run.origin,
                            proofing: run.proofing.clone(),
                            color: if self.text.is_some() {
                                first.color
                            } else {
                                ink
                            },
                            ..first.clone()
                        };
                    }
                }
            }
        };
        if let Some(part) = part {
            if paragraph || part.is_empty() {
                let on = lines_of(lines, part);
                paint(&mut lines[on]);
            } else {
                change_part(lines, part, |inside| paint(inside));
            }
        } else {
            paint(lines);
        }
    }
}

// Missing overrides on an imported destination would inherit that object's
// original line and effects. Make the sampled defaults explicit there.
fn replace_appearance(el: &mut SlideElement, sample: &Appearance) {
    let mut look = sample.clone();
    if el.origin.get().is_some() {
        if el.kind.outline().flatten().is_some() && look.line_style.is_none() {
            look.dash.get_or_insert(0);
            for end in &mut look.ends {
                end.get_or_insert(0);
            }
        }
        if look.original_fx.is_none() {
            for effect in &mut look.effects[..4] {
                effect.get_or_insert(0);
            }
        }
        if let ElementKind::Shape { fill, .. } = el.kind {
            look.fill.get_or_insert(Brush::Solid(fill.map(Ink::Rgb)));
        }
    }
    el.appearance = look;
}

impl DeckSession {
    /// Apply to one object or a range of cells in one history step. A text
    /// selection restricts even an object sample to its text attributes.
    pub fn apply_formatting(
        &mut self,
        index: usize,
        id: u64,
        cells: &[(usize, usize)],
        part: Option<&Range<usize>>,
        sample: &Formatting,
    ) -> Result<()> {
        self.together(|deck| {
            let el = deck
                .slide(index)
                .and_then(|s| s.element(id))
                .context("missing target")?;
            let ink = deck.theme_colors(index)[1];
            let text = sample.text.is_some() || matches!(sample.surface, Surface::Clear);
            let surface = part.is_none();
            match &el.kind {
                ElementKind::Image { .. } => {
                    let Surface::Picture(effects, appearance) = &sample.surface else {
                        bail!("expected picture format")
                    };
                    deck.set_picture_effects(index, id, *effects)?;
                    replace_appearance(deck.slides[index].element_mut(id)?, appearance);
                }
                ElementKind::Kept {
                    what: KeptKind::Connector,
                    hidden: false,
                    ..
                }
                | ElementKind::Shape {
                    shape: ShapeKind::Line,
                    ..
                } => {
                    let Surface::Line(stroke, appearance) = &sample.surface else {
                        bail!("expected line format")
                    };
                    deck.set_shape_paint(index, id, None, *stroke)?;
                    replace_appearance(deck.slides[index].element_mut(id)?, appearance);
                }
                ElementKind::Shape { paragraphs, .. } => {
                    ensure!(text, "expected shape or text format");
                    let size = match el.starter {
                        Some(Starter::CenteredTitle) => 40.,
                        Some(Starter::Title) => 32.,
                        Some(Starter::Body(_)) => 20.,
                        _ if el.title => 32.,
                        _ => 22.,
                    };
                    let mut lines = paragraphs.clone();
                    if !lines.is_empty() {
                        sample.paint_text(&mut lines, part, size, ink);
                        deck.set_shape_paragraphs(index, id, lines)?;
                    }
                    if surface && matches!(sample.surface, Surface::Clear) {
                        let target = deck.slides[index].element_mut(id)?;
                        let imported = target.origin.get().is_some();
                        target.appearance.effects[4..].fill(imported.then_some(0));
                        if let Some(fx) = &mut target.appearance.original_fx {
                            let fx = Arc::make_mut(fx);
                            fx.runs.clear();
                            fx.body.clear();
                        }
                    }
                    if surface && let Surface::Shape(fill, stroke, appearance) = &sample.surface {
                        if let Some(brush @ Brush::Picture(..)) = &appearance.fill {
                            deck.decorate(index, id, Decoration::Fill(brush.clone()))?;
                        }
                        deck.set_shape_paint(index, id, *fill, *stroke)?;
                        replace_appearance(deck.slides[index].element_mut(id)?, appearance);
                    }
                }
                ElementKind::Table { rows, .. } => {
                    ensure!(text && !cells.is_empty(), "expected cell or text format");
                    let mut changes = Vec::new();
                    for &(r, c) in cells {
                        let mut lines = rows
                            .get(r)
                            .and_then(|row| row.cells.get(c))
                            .context("missing cell")?
                            .paragraphs
                            .clone();
                        sample.paint_text(&mut lines, part, 14., ink);
                        changes.push(((r, c), lines));
                    }
                    deck.set_table_cells(index, id, changes)?;
                    if surface && let Surface::Cell(format, fill) = &sample.surface {
                        let ElementKind::Table { rows, .. } =
                            &mut deck.slides[index].element_mut(id)?.kind
                        else {
                            unreachable!()
                        };
                        for &(r, c) in cells {
                            let cell = &mut rows[r].cells[c];
                            cell.format = *format;
                            cell.fill = *fill;
                        }
                    }
                }
                _ => bail!("unsupported target"),
            }
            Ok(())
        })
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    fn deck() -> DeckSession {
        #[cfg(not(feature = "bundled-fonts"))]
        crate::write::common::register_test_font();
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
    }
    fn shape(d: &mut DeckSession, x: f32, source: bool) -> u64 {
        let mut p = TextParagraph::plain(if source { "مرحبا" } else { "Target" }, 20., source);
        p.runs[0].bold = source;
        d.add_element(
            0,
            Box2::new(x, 50., 180., 90.),
            ElementKind::Shape {
                shape: ShapeKind::Rect,
                fill: source.then_some([10, 20, 30, 255]),
                stroke: source.then_some(([20, 30, 40, 255], 3.)),
                paragraphs: vec![p],
            },
        )
        .unwrap()
    }
    fn get(d: &DeckSession, id: u64) -> &SlideElement {
        d.slides()[0].element(id).unwrap()
    }
    fn line(el: &SlideElement) -> &TextParagraph {
        let ElementKind::Shape { paragraphs, .. } = &el.kind else {
            panic!()
        };
        &paragraphs[0]
    }
    #[test]
    fn painting_and_clearing_keep_the_target_link() {
        let mut d = deck();
        let a = shape(&mut d, 20., true);
        let b = shape(&mut d, 300., false);
        for (id, link) in [(a, Hyperlink::First), (b, Hyperlink::Last)] {
            let mut p = line(get(&d, id)).clone();
            p.runs[0].hyperlink = Some(link);
            d.set_shape_paragraphs(0, id, vec![p]).unwrap();
        }
        let painted = Formatting::copy(get(&d, a), (0, 0), Some(&(0..10))).unwrap();
        for style in [painted, Formatting::clear()] {
            d.apply_formatting(0, b, &[], Some(&(0..6)), &style)
                .unwrap();
            assert_eq!(line(get(&d, b)).runs[0].hyperlink, Some(Hyperlink::Last));
        }
    }

    #[test]
    fn arabic_source_and_destination_boundaries() {
        let mut d = deck();
        let a = shape(&mut d, 20., true);
        let b = shape(&mut d, 300., false);
        for (end, to, rtl) in [(4, 6, false), (10, 3, false), (10, 6, true)] {
            let style = Formatting::copy(get(&d, a), (0, 0), Some(&(0..end))).unwrap();
            d.apply_formatting(0, b, &[], Some(&(0..to)), &style)
                .unwrap();
            let p = line(get(&d, b));
            assert_eq!(p.rtl, rtl);
            assert_eq!(
                p.align,
                if rtl {
                    TextAlign::Right
                } else {
                    TextAlign::Left
                }
            );
            assert!(p.runs[0].bold);
            assert_eq!(p.runs.last().unwrap().bold, to == 6);
            assert_eq!(p.plain_text(), "Target");
            assert!(d.undo());
        }
    }
    #[test]
    fn shapes_and_text_round_trip_and_clear() {
        let mut d = deck();
        let a = shape(&mut d, 20., true);
        let b = shape(&mut d, 300., false);
        d.decorate(0, a, Decoration::Effect(0, 1)).unwrap();
        let before = get(&d, b).clone();
        let style = Formatting::copy(get(&d, a), (0, 0), None).unwrap();
        d.apply_formatting(0, b, &[], None, &style).unwrap();
        assert_eq!(get(&d, b).appearance, get(&d, a).appearance);
        assert!(d.undo());
        assert_eq!(get(&d, b), &before);
        assert!(d.redo());
        for bytes in [
            crate::write::write_pptx_bytes(&d).unwrap(),
            crate::write::write_odp_bytes(&d, None).unwrap(),
        ] {
            let opened = crate::open(&bytes).unwrap();
            let (saved, _) = DeckSession::import(&opened, |_| bail!("unexpected raster")).unwrap();
            let target = &saved.slides()[0].elements[1];
            let p = line(target);
            assert_eq!(p.plain_text(), "Target");
            assert!(p.rtl && p.runs[0].bold);
            assert!(matches!(
                target.kind,
                ElementKind::Shape {
                    fill: Some([10, 20, 30, 255]),
                    ..
                }
            ));
        }
        d.apply_formatting(0, b, &[], Some(&(1..4)), &Formatting::clear())
            .unwrap();
        let p = line(get(&d, b));
        assert_eq!(p.plain_text(), "Target");
        assert!(p.rtl && p.runs[0].bold && !p.runs[1].bold && p.runs[2].bold);
        assert!(d.undo());
        assert!(d.redo());
    }
    #[test]
    fn custom_path_keeps_its_points_when_painted_and_cleared() {
        let mut d = deck();
        let source = shape(&mut d, 20., true);
        let mut outline = paths::Outline::default();
        for point in [[300., 150.], [375., 50.], [460., 150.]] {
            assert!(outline.add(point));
        }
        assert!(outline.edit(0, "close", [0.; 2]));
        let target = d.draw_path(0, outline, false).unwrap();
        d.set_shape_paragraphs(0, target, vec![TextParagraph::plain("Path", 22., false)])
            .unwrap();
        let before = get(&d, target).clone();
        let points = before.points().unwrap();
        let sample = Formatting::copy(get(&d, source), (0, 0), None).unwrap();
        d.apply_formatting(0, target, &[], None, &sample).unwrap();
        let painted = get(&d, target);
        assert_eq!(painted.points().unwrap(), points);
        assert!(line(painted).runs[0].bold);
        assert_eq!(painted.kind.outline(), get(&d, source).kind.outline());
        assert!(matches!(
            painted.kind,
            ElementKind::Shape {
                shape: ShapeKind::Custom(_),
                fill: Some([10, 20, 30, 255]),
                ..
            }
        ));
        d.apply_formatting(0, target, &[], None, &Formatting::clear())
            .unwrap();
        assert_eq!(get(&d, target).points().unwrap(), points);
        assert!(!line(get(&d, target)).runs[0].bold);
        assert!(d.undo());
        assert!(d.undo());
        assert_eq!(get(&d, target), &before);
    }

    #[test]
    fn picture_style_does_not_replace_media() {
        let mut d = deck();
        let mut image = |v| {
            d.insert_picture(0, Picture::from_rgba(2, 2, vec![v; 16]).unwrap())
                .unwrap()
        };
        let a = image(200);
        let b = image(255);
        let effects = PictureEffects {
            border: 4,
            transparency: 35,
            contrast: 10,
            ..Default::default()
        };
        d.set_picture_effects(0, a, effects).unwrap();
        let mut expected = get(&d, b).clone();
        if let ElementKind::Image {
            effects: target, ..
        } = &mut expected.kind
        {
            *target = effects;
        }
        let style = Formatting::copy(get(&d, a), (0, 0), None).unwrap();
        d.apply_formatting(0, b, &[], None, &style).unwrap();
        assert_eq!(&expected, get(&d, b));
        assert!(d.undo());
        assert_ne!(&expected, get(&d, b));
        assert!(d.redo());
        assert_eq!(&expected, get(&d, b));
        let saved = odp(&d);
        let ElementKind::Image {
            effects: actual, ..
        } = &saved.slides()[0].elements[1].kind
        else {
            panic!()
        };
        assert_eq!(*actual, effects);
    }

    fn odp(deck: &DeckSession) -> DeckSession {
        let bytes = crate::write::write_odp_bytes(deck, None).unwrap();
        let opened = crate::open(&bytes).unwrap();
        DeckSession::import(&opened, |_| bail!("unexpected raster"))
            .unwrap()
            .0
    }
    #[test]
    fn connector_keeps_attachments() {
        let mut d = deck();
        let a = shape(&mut d, 20., true);
        let b = shape(&mut d, 300., false);
        let c = shape(&mut d, 600., false);
        let from = d.connect(0, a, b, Route::Straight, false).unwrap();
        let to = d.connect(0, b, c, Route::Straight, false).unwrap();
        let before = get(&d, to).clone();
        for change in [
            Decoration::Width(5.),
            Decoration::Dash(2),
            Decoration::End(1),
        ] {
            d.decorate(0, from, change).unwrap();
        }
        let style = Formatting::copy(get(&d, from), (0, 0), None).unwrap();
        d.apply_formatting(0, to, &[], None, &style).unwrap();
        assert_eq!(get(&d, to).connector, before.connector);
        assert_eq!(get(&d, to).appearance, get(&d, from).appearance);
        assert!(d.undo());
        assert_eq!(get(&d, to), &before);
        assert!(d.redo());
        let bytes = crate::write::write_pptx_bytes(&d).unwrap();
        let opened = crate::open(&bytes).unwrap();
        let (pptx, _) = DeckSession::import(&opened, |_| bail!("unexpected raster")).unwrap();
        let imported = pptx.slides()[0]
            .elements
            .last()
            .unwrap()
            .sampled_appearance();
        assert_eq!(imported.dash, Some(2));
        assert_eq!(imported.ends[1], Some(1));
        let saved = odp(&d);
        let target = saved.slides()[0].elements.last().unwrap();
        assert_eq!(target.appearance.dash, Some(2));
        assert_eq!(target.appearance.ends[1], Some(1));
    }
    #[test]
    fn range_of_cells_is_one_edit() {
        let mut d = deck();
        let mut source = TableCell::text("أ", true);
        source.fill = Some([4, 5, 6, 255]);
        source.format.borders[0] = Some((12700, [8, 8, 8, 255]));
        let id = d
            .add_element(
                0,
                Box2::new(40., 180., 450., 80.),
                ElementKind::Table {
                    style: Default::default(),
                    rtl: false,
                    col_widths: vec![150.; 3],
                    rows: vec![TableRow {
                        origin: Source::default(),
                        height: 80.,
                        cells: vec![
                            source.clone(),
                            TableCell::text("B", false),
                            TableCell::text("C", false),
                        ],
                    }],
                },
            )
            .unwrap();
        let before = get(&d, id).clone();
        let style = Formatting::copy(&before, (0, 0), None).unwrap();
        d.apply_formatting(0, id, &[(0, 1), (0, 2)], None, &style)
            .unwrap();
        let ElementKind::Table { rows, .. } = &get(&d, id).kind else {
            panic!()
        };
        for (cell, text) in rows[0].cells[1..].iter().zip(["B", "C"]) {
            assert_eq!(cell.format, source.format);
            assert_eq!(cell.fill, source.fill);
            assert!(cell.paragraphs[0].rtl);
            assert_eq!(cell.paragraphs[0].plain_text(), text);
        }
        assert!(d.undo());
        assert_eq!(get(&d, id), &before);
        assert!(d.redo());
        let saved = odp(&d);
        let ElementKind::Table { rows, .. } = &saved.slides()[0].elements[0].kind else {
            panic!()
        };
        assert_eq!(rows[0].cells[2].format.borders, source.format.borders);
        assert_eq!(rows[0].cells[2].fill, source.fill);
    }
}
