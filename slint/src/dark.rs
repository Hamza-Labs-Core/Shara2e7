// SPDX-License-Identifier: MPL-2.0
//! The dark page of the editing canvas and the slides pane. A slide whose
//! background is plain white, or that has none, is drawn on the dark page that
//! the user chose in Settings while the dark appearance is on. Screen only: the
//! show, saving and exporting always draw the slide itself.
use crate::{EditorWindow, Letters};
use maktab_kit::paper::{Paper, Rgb, THEMES, contrast};
use shara2e7_core::{
    Box2, Fill, FillRule, Item, PathBuilder, PresetPathFill, Shape, Slide, Transform, is_line_end,
    usvg::tiny_skia_path::Rect,
};
use slint::{ComponentHandle, Global};

/// "Dark page" or "White page" among the quick commands.
pub(crate) const COMMAND: i32 = 74;
const WHITE: Rgb = [255; 3];
/// Text stays at least this readable (WCAG AA); lines and small marks at 3.
const TEXT: f32 = 4.5;
const LINE: f32 = 3.;
/// Enough to tell what is behind a word, and cheap to draw.
const SAMPLE_EDGE: u32 = 480;

/// The dark page with this number in the shared settings, which is negative
/// while pages stay white. The soft one is the default of the Maktab apps.
pub(crate) fn paper(number: i32) -> Paper {
    let index = (number.unsigned_abs() as usize).saturating_sub(1);
    THEMES.get(index).copied().unwrap_or(THEMES[0])
}

fn rgb([r, g, b, _]: [u8; 4]) -> Rgb {
    [r, g, b]
}

/// The colour of a mark on the dark page, or on a shape there. A bright fill
/// that is no shading keeps its colour, and so does a mark on it.
pub(crate) fn on_page(paper: Paper, color: Rgb, fill: Option<[u8; 4]>) -> Rgb {
    let behind = match fill {
        None => paper.page,
        Some(c) if c[..3].iter().all(|v| *v > 180) => paper.shading(rgb(c)),
        Some(c) => rgb(c),
    };
    let readable = |c: &Rgb| contrast(*c, behind) >= TEXT;
    let ink = paper.ink(color);
    let best = [color, ink, WHITE, [16; 3]].into_iter().find(readable);
    best.unwrap_or(ink)
}

fn page_rect(b: Box2, color: Rgb) -> Option<Item> {
    let mut path = PathBuilder::new();
    path.push_rect(Rect::from_xywh(b.x, b.y, b.w, b.h)?);
    Some(Item::Shape(Shape {
        role: PresetPathFill::Normal,
        rule: FillRule::Winding,
        path: path.finish()?,
        fill: Some(Fill::Solid([color[0], color[1], color[2], 255])),
        stroke: None,
    }))
}

/// Something other than plain white fills the whole slide.
fn designed(items: &[Item], page: Rect, tr: Transform) -> bool {
    items.iter().any(|item| match item {
        Item::Group {
            items, transform, ..
        } => designed(items, page, tr.pre_concat(*transform)),
        // The box of a line across the slide is not filled.
        Item::Shape(shape) if is_text(shape) => false,
        Item::Shape(shape) => {
            let covers = shape.path.bounds().transform(tr).is_some_and(|b| {
                b.left() <= page.width() * 0.01
                    && b.top() <= page.height() * 0.01
                    && b.right() >= page.width() * 0.99
                    && b.bottom() >= page.height() * 0.99
            });
            covers
                && match &shape.fill {
                    None => false,
                    Some(Fill::Solid(c)) => c[3] != 0 && rgb(*c) != WHITE,
                    Some(_) => true,
                }
        }
        _ => false,
    })
}

/// Glyphs, line ends and translucent arrows are all marks without a preset layer.
fn is_text(shape: &Shape) -> bool {
    shape.role == PresetPathFill::None && shape.stroke.is_none()
}

/// Recolours the fills, in painting order.
struct Fills {
    paper: Paper,
    area: f32,
    /// What keeps its own colour; marks drawn on it do too.
    kept: Vec<Rect>,
}

impl Fills {
    fn walk(&mut self, items: &mut [Item], tr: Transform) {
        for item in items {
            match item {
                Item::Group {
                    items, transform, ..
                } => self.walk(items, tr.pre_concat(*transform)),
                Item::Shape(shape) if !is_text(shape) => {
                    let Some(b) = shape.path.bounds().transform(tr) else {
                        continue;
                    };
                    let (x, y) = ((b.left() + b.right()) / 2., (b.top() + b.bottom()) / 2.);
                    let on_kept = self.kept.iter().any(|k| {
                        x >= k.left() && x <= k.right() && y >= k.top() && y <= k.bottom()
                    });
                    match &mut shape.fill {
                        None => {}
                        Some(Fill::Solid(c)) if on_kept || c[3] == 0 => {}
                        Some(Fill::Solid(c)) => {
                            let small = b.width().min(b.height()) <= 4.
                                || b.width() * b.height() < self.area * 0.02;
                            let new = if c[..3].iter().all(|v| *v > 180) {
                                self.paper.shading(rgb(*c))
                            } else if small && contrast(rgb(*c), self.paper.page) < LINE {
                                self.paper.ink(rgb(*c))
                            } else {
                                self.kept.push(b);
                                continue;
                            };
                            c[..3].copy_from_slice(&new);
                        }
                        Some(Fill::Hatch { background, .. })
                            if background[..3].iter().all(|v| *v > 180) =>
                        {
                            let new = self.paper.shading(rgb(*background));
                            background[..3].copy_from_slice(&new);
                        }
                        Some(_) => self.kept.push(b),
                    }
                }
                _ => {}
            }
        }
    }
}

/// The slide without its text and lines, to look up what is behind them.
fn ground(items: &[Item]) -> Vec<Item> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Shape(shape) if is_text(shape) || shape.fill.is_none() => None,
            Item::Shape(shape) => Some(Item::Shape(Shape {
                stroke: None,
                ..shape.clone()
            })),
            Item::Connector { .. } => None,
            Item::Group {
                opacity,
                transform,
                clip,
                items,
            } => Some(Item::Group {
                opacity: *opacity,
                transform: *transform,
                clip: clip.clone(),
                items: ground(items),
            }),
            other => Some(other.clone()),
        })
        .collect()
}

struct Ground {
    pixels: shara2e7_render::Pixmap,
    scale: f32,
}

impl Ground {
    fn of(slide: &Slide) -> Option<Self> {
        let mut bare = slide.clone();
        bare.page.items = ground(&slide.page.items);
        let pixels = shara2e7_render::render(&bare, SAMPLE_EDGE).ok()?;
        Some(Self {
            scale: pixels.width() as f32 / slide.page.width,
            pixels,
        })
    }

    fn at(&self, (x, y): (f32, f32)) -> Rgb {
        let index = |v: f32, size: u32| ((v * self.scale).max(0.) as u32).min(size - 1) as usize;
        let (w, h) = (self.pixels.width(), self.pixels.height());
        let at = (index(y, h) * w as usize + index(x, w)) * 4;
        let p = &self.pixels.data()[at..at + 4];
        [p[0], p[1], p[2]]
    }
}

struct Marks<'a> {
    slide: &'a Slide,
    paper: Paper,
    before: Ground,
    after: Ground,
}

impl Marks<'_> {
    /// The colour of a mark over these points: its own while what is behind
    /// it did not change or it still reads well there.
    fn color(&self, own: Rgb, points: &[(f32, f32)], least: f32) -> Rgb {
        let before: Vec<Rgb> = points.iter().map(|p| self.before.at(*p)).collect();
        let after: Vec<Rgb> = points.iter().map(|p| self.after.at(*p)).collect();
        if before == after {
            return own;
        }
        let worst = |c: Rgb| {
            after
                .iter()
                .map(|g| contrast(c, *g))
                .fold(f32::MAX, f32::min)
        };
        if worst(own) >= least {
            return own;
        }
        let ink = self.paper.ink(own);
        if worst(ink) >= least {
            return ink;
        }
        // Part of it is on the page and part on a bright shape.
        [ink, self.paper.text, WHITE, [16; 3]]
            .into_iter()
            .max_by(|a, b| worst(*a).total_cmp(&worst(*b)))
            .unwrap_or(ink)
    }

    fn line(&self, color: &mut [u8; 4], points: &[(f32, f32)]) {
        let own = rgb(*color);
        // A white line between white cells was not meant to be seen.
        let new = match points.first() {
            Some(p) if own == WHITE && self.before.at(*p) == WHITE => self.after.at(*p),
            _ => self.color(own, points, LINE),
        };
        color[..3].copy_from_slice(&new);
    }

    fn walk(&self, items: &mut [Item], tr: Transform) {
        let place = |x: f32, y: f32| {
            let mut p = shara2e7_core::usvg::tiny_skia_path::Point::from_xy(x, y);
            tr.map_point(&mut p);
            (p.x, p.y)
        };
        // The old and new colour of the last line. Its ends have them as well.
        let mut last: Option<(Rgb, Rgb)> = None;
        for item in items {
            match item {
                Item::Group {
                    items, transform, ..
                } => self.walk(items, tr.pre_concat(*transform)),
                Item::Shape(shape) if is_line_end(shape) => {
                    let b = shape.path.bounds();
                    let middle = place(b.left() + b.width() / 2., b.top() + b.height() / 2.);
                    if let Some(Fill::Solid(c)) = &mut shape.fill {
                        let own = rgb(*c);
                        let new = match last {
                            Some((old, new)) if old == own => new,
                            _ => self.color(own, &[middle], LINE),
                        };
                        c[..3].copy_from_slice(&new);
                    }
                }
                Item::Shape(shape) if is_text(shape) => {
                    let b = shape.path.bounds();
                    if !self.slide.line_samples.is_empty()
                        && let Some(points) = self
                            .slide
                            .line_samples
                            .get(&shara2e7_core::outline_key(&shape.path))
                        && let Some(Fill::Solid(color)) = &mut shape.fill
                    {
                        let points: Vec<_> = points.iter().map(|&(x, y)| place(x, y)).collect();
                        tracing::trace!(
                            points = points.len(),
                            "sampling a translucent line on dark paper"
                        );
                        self.line(color, &points);
                        last = None;
                        continue;
                    }
                    // A highlight ends where its text does: look inside, not
                    // at the page beside it.
                    let edge = 2. / self.after.scale;
                    let (dx, dy) = (edge.min(b.width() / 2.), edge.min(b.height() / 2.));
                    let points: Vec<_> = (0..27)
                        .map(|i| {
                            place(
                                b.left() + dx + (b.width() - 2. * dx) * (i % 9) as f32 / 8.,
                                b.top() + dy + (b.height() - 2. * dy) * (i / 9) as f32 / 2.,
                            )
                        })
                        .collect();
                    if let Some(Fill::Solid(c)) = &mut shape.fill {
                        let new = self.color(rgb(*c), &points, TEXT);
                        c[..3].copy_from_slice(&new);
                    }
                }
                Item::Shape(shape) => {
                    if let Some(stroke) = &mut shape.stroke {
                        let points = shape.path.points();
                        let step = points.len().div_ceil(16).max(1);
                        let points: Vec<_> = points
                            .iter()
                            .step_by(step)
                            .map(|p| place(p.x, p.y))
                            .collect();
                        let old = rgb(stroke.color);
                        self.line(&mut stroke.color, &points);
                        last = Some((old, rgb(stroke.color)));
                    }
                }
                Item::Connector { points, stroke } => {
                    let points: Vec<_> = points.iter().map(|p| place(p.0, p.1)).collect();
                    let old = rgb(stroke.color);
                    self.line(&mut stroke.color, &points);
                    last = Some((old, rgb(stroke.color)));
                }
                _ => {}
            }
        }
    }
}

/// The slide on the dark page, or `None` when it has a background of its own
/// and keeps its real colours.
pub(crate) fn page(slide: &Slide, paper: Paper) -> Option<Slide> {
    let canvas = Box2::new(0., 0., slide.page.width, slide.page.height);
    let bounds = Rect::from_xywh(0., 0., canvas.w, canvas.h)?;
    if designed(&slide.page.items, bounds, Transform::identity()) {
        return None;
    }
    let mut before = slide.clone();
    before.page.items.insert(0, page_rect(canvas, WHITE)?);
    let mut after = before.clone();
    Fills {
        paper,
        area: canvas.w * canvas.h,
        kept: vec![],
    }
    .walk(&mut after.page.items, Transform::identity());
    Marks {
        slide,
        paper,
        before: Ground::of(&before)?,
        after: Ground::of(&after)?,
    }
    .walk(&mut after.page.items, Transform::identity());
    Some(after)
}

pub(crate) fn install(ui: &EditorWindow) {
    Letters::get(ui).on_is_nine(|text, rtl| maktab_kit::paper::is_nine(&text, rtl));
    let weak = ui.as_weak();
    ui.on_page_view_changed(move || {
        if let Some(ui) = weak.upgrade()
            && !ui.get_presenting()
        {
            ui.invoke_refresh();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use shara2e7_core::Stroke;
    use shara2e7_core::edit::{DeckSession, ElementKind, ShapeKind, SlideAspect, TextParagraph};
    use std::sync::Arc;

    const BLACK: [u8; 4] = [0, 0, 0, 255];

    #[test]
    fn the_caret_is_seen_on_what_is_behind_it() {
        for paper in THEMES {
            let black = [0; 3];
            assert_eq!(on_page(paper, black, Some([255, 226, 122, 255])), black);
            for fill in [None, Some([255; 4]), Some([231, 240, 253, 255])] {
                assert_ne!(on_page(paper, black, fill), black, "{fill:?}");
            }
            assert_eq!(on_page(paper, WHITE, Some([14, 90, 107, 255])), WHITE);
        }
    }

    /// A line of text in a filled box: left, width, fill and ink.
    type Boxed = (f32, f32, Option<[u8; 4]>, [u8; 4]);

    fn slide(boxes: &[Boxed], back: [u8; 4]) -> Arc<Slide> {
        crate::document_fonts().unwrap();
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        deck.set_slide_background(0, back).unwrap();
        for (i, (x, w, fill, ink)) in boxes.iter().enumerate() {
            let mut text = TextParagraph::plain("تقرير Report", 24., false);
            text.runs[0].color = *ink;
            deck.add_element(
                0,
                Box2::new(*x, 40. + 90. * i as f32, *w, 70.),
                ElementKind::Shape {
                    shape: ShapeKind::Rect,
                    fill: *fill,
                    stroke: None,
                    paragraphs: vec![text],
                },
            )
            .unwrap();
        }
        deck.to_deck().unwrap().slide(0).unwrap()
    }

    fn inks(slide: &Slide) -> Vec<Rgb> {
        fn walk(items: &[Item], out: &mut Vec<Rgb>) {
            for item in items {
                match item {
                    Item::Group { items, .. } => walk(items, out),
                    Item::Shape(shape) if is_text(shape) => {
                        if let Some(Fill::Solid(c)) = &shape.fill {
                            out.push(rgb(*c));
                        }
                    }
                    _ => {}
                }
            }
        }
        let mut out = vec![];
        walk(&slide.page.items, &mut out);
        out
    }

    #[test]
    fn only_a_slide_without_its_own_background_goes_dark() {
        let plain = slide(&[(40., 400., None, BLACK)], [255; 4]);
        let night = page(&plain, THEMES[0]).expect("a plain slide goes dark");
        let shown = shara2e7_render::render(&night, 480).unwrap();
        assert_eq!(shown.data()[..3], THEMES[0].page);
        assert!(!inks(&night).is_empty());
        // The slide itself is untouched.
        assert!(inks(&plain).iter().all(|c| *c == [0; 3]));
        for back in [[250, 244, 230, 255], [20, 40, 80, 255], BLACK] {
            assert!(page(&slide(&[], back), THEMES[0]).is_none(), "{back:?}");
        }
        // A picture or a coloured shape over the whole slide is a design too.
        let mut covered = (*plain).clone();
        let whole = Box2::new(0., 0., covered.page.width, covered.page.height);
        covered
            .page
            .items
            .push(page_rect(whole, [30, 90, 60]).unwrap());
        assert!(page(&covered, THEMES[0]).is_none());
    }

    /// A line that is seen through is one filled shape with its ends.
    #[test]
    fn a_line_across_the_slide_is_no_background() {
        let mut plain = (*slide(&[], [255; 4])).clone();
        let (w, h) = (plain.page.width, plain.page.height);
        let mut line = PathBuilder::new();
        line.move_to(0., 0.);
        line.line_to(20., 0.);
        line.line_to(w, h);
        line.line_to(w - 20., h);
        line.close();
        plain.page.items.push(Item::Shape(Shape {
            role: PresetPathFill::None,
            rule: FillRule::Winding,
            path: line.finish().unwrap(),
            fill: Some(Fill::Solid([0, 0, 0, 128])),
            stroke: None,
        }));
        let night = page(&plain, THEMES[0]).expect("the slide goes dark");
        let shown = shara2e7_render::render(&night, 480).unwrap();
        // The upper right corner is the page.
        assert_eq!(shown.data()[479 * 4..479 * 4 + 3], THEMES[0].page);
        let [.., Item::Shape(shape)] = &night.page.items[..] else {
            panic!("a line")
        };
        let Some(Fill::Solid(ink)) = shape.fill else {
            panic!("a colour")
        };
        assert_eq!(ink[3], 128);
        assert!(contrast(rgb(ink), THEMES[0].page) >= LINE, "{ink:?}");
    }

    #[test]
    fn a_translucent_arrow_ignores_a_bright_box_off_its_path() {
        use shara2e7_core::edit::{Decoration, Route};
        crate::document_fonts().unwrap();
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let mut rect = |bounds, fill| {
            deck.add_element(
                0,
                bounds,
                ElementKind::Shape {
                    shape: ShapeKind::Rect,
                    fill,
                    stroke: None,
                    paragraphs: vec![],
                },
            )
            .unwrap()
        };
        let from = rect(Box2::new(40., 40., 40., 40.), None);
        let to = rect(Box2::new(640., 400., 40., 40.), None);
        rect(Box2::new(460., 40., 200., 120.), Some([255, 230, 60, 255]));
        let id = deck.connect(0, from, to, Route::Straight, false).unwrap();
        let mut arrow = |alpha| {
            deck.set_shape_paint(0, id, None, Some(([0, 0, 0, alpha], 4.)))
                .unwrap();
            deck.decorate(0, id, Decoration::End(1)).unwrap();
            let plain = deck.to_deck().unwrap().slide(0).unwrap();
            let dark = page(&plain, THEMES[0]).unwrap();
            let Some(Item::Shape(Shape {
                fill: Some(Fill::Solid(c)),
                ..
            })) = dark.page.items.last()
            else {
                panic!("arrow head or combined arrow")
            };
            assert_eq!(c[3], alpha);
            rgb(*c)
        };
        let opaque = arrow(255);
        assert_ne!(opaque, [0; 3]);
        assert_eq!(arrow(128), opaque);
    }

    #[test]
    fn a_line_and_its_ends_have_one_colour_on_the_dark_page() {
        for ink in [BLACK, [120, 120, 120, 255], [200, 40, 40, 255], [255; 4]] {
            let mut plain = (*slide(&[], [255; 4])).clone();
            let mut arrow = PathBuilder::new();
            arrow.move_to(300., 100.);
            arrow.line_to(280., 90.);
            arrow.line_to(280., 110.);
            arrow.close();
            plain.page.items.push(Item::Connector {
                points: vec![(100., 100.), (290., 100.)],
                stroke: Stroke {
                    color: ink,
                    ..Default::default()
                },
            });
            plain.page.items.push(Item::Shape(Shape {
                role: PresetPathFill::None,
                rule: FillRule::EvenOdd,
                path: arrow.finish().unwrap(),
                fill: Some(Fill::Solid(ink)),
                stroke: None,
            }));
            let night = page(&plain, THEMES[0]).unwrap();
            let [
                ..,
                Item::Connector { stroke, .. },
                Item::Shape(
                    end @ Shape {
                        fill: Some(Fill::Solid(tip)),
                        ..
                    },
                ),
            ] = &night.page.items[..]
            else {
                panic!("a line and its end")
            };
            assert!(is_line_end(end));
            assert_eq!(stroke.color, *tip, "{ink:?}");
            if ink == BLACK {
                assert_ne!(*tip, ink);
            }
        }
    }

    #[test]
    fn text_stays_readable_on_the_dark_page() {
        let orange = [201, 74, 16, 255];
        let white = [255; 4];
        for ink in [
            BLACK,
            [35, 57, 82, 255],
            [85, 85, 85, 255],
            [0, 0, 200, 255],
            [150, 0, 0, 255],
        ] {
            // On the page, on a white box and on a pale one.
            for fill in [None, Some(white), Some([222, 235, 247, 255])] {
                let night = page(&slide(&[(40., 600., fill, ink)], white), THEMES[0]).unwrap();
                let ground = Ground::of(&night).unwrap().at((500., 80.));
                assert!(
                    contrast(ground, THEMES[0].page) < 1.5,
                    "{fill:?} {ground:?}"
                );
                for c in inks(&night) {
                    let ratio = contrast(c, ground);
                    assert!(ratio >= TEXT, "{ink:?} on {fill:?}: {c:?} {ratio}");
                }
            }
        }
        // A coloured box keeps its colour and its text.
        let boxes = [(40., 600., Some(orange), white), (40., 600., None, BLACK)];
        let night = page(&slide(&boxes, white), THEMES[0]).unwrap();
        assert_eq!(Ground::of(&night).unwrap().at((500., 80.)), rgb(orange));
        assert!(inks(&night).contains(&WHITE));
        assert!(!inks(&night).contains(&[0; 3]));
    }

    #[test]
    fn highlighted_text_and_its_lines_keep_one_colour() {
        crate::document_fonts().unwrap();
        for (words, rtl) in [
            ("High tide at مرافئ", false),
            ("المدّ العالي في Tideline", true),
        ] {
            let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
            let mut text = TextParagraph::plain(words, 42.5, rtl);
            let run = &mut text.runs[0];
            run.color = [0x0e, 0x5a, 0x6b, 255];
            run.highlight = Some([0xff, 0xe2, 0x7a, 255]);
            (run.underline, run.strike) = (true, true);
            let kind = ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: vec![text],
            };
            deck.add_element(0, Box2::new(100., 180., 700., 120.), kind)
                .unwrap();
            let night = page(&deck.to_deck().unwrap().slide(0).unwrap(), THEMES[0]).unwrap();
            let inks = inks(&night);
            assert!(inks.len() >= 6, "{inks:?}");
            assert!(inks.iter().all(|c| *c == [0x0e, 0x5a, 0x6b]), "{inks:?}");
        }
    }
}
