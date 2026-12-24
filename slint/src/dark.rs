// SPDX-License-Identifier: MPL-2.0
//! The dark page of the editing canvas and the slides pane. A slide whose
//! background is plain white, or that has none, is drawn on the kit's Graphite
//! page while the dark appearance is on. Screen only: the show, saving and
//! exporting always draw the slide itself.
use crate::{EditorWindow, Letters};
use maktab_kit::paper::{Paper, Rgb, THEMES, contrast};
use shara2e7_core::{
    Box2, Fill, FillRule, Item, PathBuilder, PresetPathFill, Shape, Slide, Stroke, Transform,
    usvg::tiny_skia_path::Rect, write::write_bytes_atomic,
};
use slint::{ComponentHandle, Global};
use std::path::{Path, PathBuf};

/// The soft dark page, the default of the Maktab apps.
pub(crate) const PAPER: Paper = THEMES[0];
/// "Dark page" or "White page" among the quick commands.
pub(crate) const COMMAND: i32 = 50;
const WHITE: Rgb = [255; 3];
/// Text stays at least this readable (WCAG AA); lines and small marks at 3.
const TEXT: f32 = 4.5;
const LINE: f32 = 3.;
/// Enough to tell what is behind a word, and cheap to draw.
const SAMPLE_EDGE: u32 = 480;

fn rgb([r, g, b, _]: [u8; 4]) -> Rgb {
    [r, g, b]
}

/// The colour of a mark on the dark page, or on a shape there. A bright fill
/// that is no shading keeps its colour, and so does a mark on it.
pub(crate) fn on_page(color: Rgb, fill: Option<[u8; 4]>) -> Rgb {
    let behind = match fill {
        None => PAPER.page,
        Some(c) if c[..3].iter().all(|v| *v > 180) => PAPER.shading(rgb(c)),
        Some(c) => rgb(c),
    };
    let readable = |c: &Rgb| contrast(*c, behind) >= TEXT;
    let ink = PAPER.ink(color);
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

/// Glyph outlines are the only solid shapes without a preset layer role.
fn is_text(shape: &Shape) -> bool {
    shape.role == PresetPathFill::None && shape.stroke.is_none()
}

/// Recolours the fills, in painting order.
struct Fills {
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
                                PAPER.shading(rgb(*c))
                            } else if small && contrast(rgb(*c), PAPER.page) < LINE {
                                PAPER.ink(rgb(*c))
                            } else {
                                self.kept.push(b);
                                continue;
                            };
                            c[..3].copy_from_slice(&new);
                        }
                        Some(Fill::Hatch { background, .. })
                            if background[..3].iter().all(|v| *v > 180) =>
                        {
                            let new = PAPER.shading(rgb(*background));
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

struct Marks {
    before: Ground,
    after: Ground,
}

impl Marks {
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
        let ink = PAPER.ink(own);
        if worst(ink) >= least {
            return ink;
        }
        // Part of it is on the page and part on a bright shape.
        [ink, PAPER.text, WHITE, [16; 3]]
            .into_iter()
            .max_by(|a, b| worst(*a).total_cmp(&worst(*b)))
            .unwrap_or(ink)
    }

    fn line(&self, stroke: &mut Stroke, points: &[(f32, f32)]) {
        let own = rgb(stroke.color);
        // A white line between white cells was not meant to be seen.
        let new = match points.first() {
            Some(p) if own == WHITE && self.before.at(*p) == WHITE => self.after.at(*p),
            _ => self.color(own, points, LINE),
        };
        stroke.color[..3].copy_from_slice(&new);
    }

    fn walk(&self, items: &mut [Item], tr: Transform) {
        let place = |x: f32, y: f32| {
            let mut p = shara2e7_core::usvg::tiny_skia_path::Point::from_xy(x, y);
            tr.map_point(&mut p);
            (p.x, p.y)
        };
        for item in items {
            match item {
                Item::Group {
                    items, transform, ..
                } => self.walk(items, tr.pre_concat(*transform)),
                Item::Shape(shape) if is_text(shape) => {
                    let b = shape.path.bounds();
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
                        self.line(stroke, &points);
                    }
                }
                Item::Connector { points, stroke } => {
                    let points: Vec<_> = points.iter().map(|p| place(p.0, p.1)).collect();
                    self.line(stroke, &points);
                }
                _ => {}
            }
        }
    }
}

/// The slide on the dark page, or `None` when it has a background of its own
/// and keeps its real colours.
pub(crate) fn page(slide: &Slide) -> Option<Slide> {
    let canvas = Box2::new(0., 0., slide.page.width, slide.page.height);
    let bounds = Rect::from_xywh(0., 0., canvas.w, canvas.h)?;
    if designed(&slide.page.items, bounds, Transform::identity()) {
        return None;
    }
    let mut before = slide.clone();
    before.page.items.insert(0, page_rect(canvas, WHITE)?);
    let mut after = before.clone();
    Fills {
        area: canvas.w * canvas.h,
        kept: vec![],
    }
    .walk(&mut after.page.items, Transform::identity());
    Marks {
        before: Ground::of(&before)?,
        after: Ground::of(&after)?,
    }
    .walk(&mut after.page.items, Transform::identity());
    Some(after)
}

/// Where the page choice was before version 0.1.28, outside the folder that
/// "Delete my data" removes.
fn old_choice() -> Option<PathBuf> {
    let root = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    }?;
    Some(root.join("Maktab").join("Shara2e7").join("page-view"))
}

/// Open with the page the user chose last, and remember the next choice in
/// `folder`, the one of this app's data. The format is that of the other Maktab
/// apps: a palette number, negative for the white page.
pub fn remember_page(ui: &EditorWindow, folder: Option<&Path>) {
    let Some(folder) = folder else { return };
    let file = folder.join("page-view");
    let file = match old_choice() {
        Some(old) => take_over(old, file),
        None => file,
    };
    remember_in(ui, file);
}

fn number(text: &[u8]) -> Option<i32> {
    std::str::from_utf8(text).ok()?.trim().parse().ok()
}

/// The number that `file` holds, if it holds one.
fn kept(file: &Path) -> Option<i32> {
    number(&std::fs::read(file).ok()?)
}

/// Whole or not at all: a full disk leaves what was there.
fn keep(file: &Path, choice: i32, replace: bool) -> anyhow::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    write_bytes_atomic(choice.to_string().as_bytes(), file, None, replace)
}

/// Move the choice from its old place to `file`, and say which one to use: the
/// old one as long as it cannot be moved. Otherwise nothing stays in the old
/// place: it would come back after the user deleted the data of the app.
fn take_over(old: PathBuf, file: PathBuf) -> PathBuf {
    let choice = match std::fs::read(&old) {
        Ok(text) => number(&text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return file,
        // Busy for a moment: it stays for the next start.
        Err(_) => return if kept(&file).is_some() { file } else { old },
    };
    // Half a file from an earlier version is replaced. A whole one never is,
    // not even one that another window writes right now.
    let now = std::fs::read(&file).ok().map(|text| number(&text));
    if !matches!(now, Some(Some(_)))
        && let Some(choice) = choice
        && let Err(error) = keep(&file, choice, now.is_some())
        && kept(&file).is_none()
    {
        tracing::warn!(%error, "could not move the page colour");
        return old;
    }
    let _ = std::fs::remove_file(&old);
    // Only an empty folder goes.
    let _ = old.parent().map(std::fs::remove_dir);
    file
}

fn remember_in(ui: &EditorWindow, file: PathBuf) {
    ui.set_white_page(kept(&file).is_some_and(|n| n < 0));
    ui.on_page_chosen(move |white| {
        if let Err(error) = keep(&file, if white { -1 } else { 1 }, true) {
            tracing::warn!(%error, "could not remember the page colour");
        }
    });
}

pub(crate) fn install(ui: &EditorWindow) {
    let [r, g, b] = PAPER.page;
    ui.set_dark_paper(slint::Color::from_rgb_u8(r, g, b));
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
    use shara2e7_core::edit::{DeckSession, ElementKind, ShapeKind, SlideAspect, TextParagraph};
    use std::sync::Arc;

    const BLACK: [u8; 4] = [0, 0, 0, 255];

    #[test]
    fn the_caret_is_seen_on_what_is_behind_it() {
        let black = [0; 3];
        assert_eq!(on_page(black, Some([255, 226, 122, 255])), black);
        for fill in [None, Some([255; 4]), Some([231, 240, 253, 255])] {
            assert_ne!(on_page(black, fill), black, "{fill:?}");
        }
        assert_eq!(on_page(WHITE, Some([14, 90, 107, 255])), WHITE);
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
        let night = page(&plain).expect("a plain slide goes dark");
        let shown = shara2e7_render::render(&night, 480).unwrap();
        assert_eq!(shown.data()[..3], PAPER.page);
        assert!(!inks(&night).is_empty());
        // The slide itself is untouched.
        assert!(inks(&plain).iter().all(|c| *c == [0; 3]));
        for back in [[250, 244, 230, 255], [20, 40, 80, 255], BLACK] {
            assert!(page(&slide(&[], back)).is_none(), "{back:?}");
        }
        // A picture or a coloured shape over the whole slide is a design too.
        let mut covered = (*plain).clone();
        let whole = Box2::new(0., 0., covered.page.width, covered.page.height);
        covered
            .page
            .items
            .push(page_rect(whole, [30, 90, 60]).unwrap());
        assert!(page(&covered).is_none());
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
                let night = page(&slide(&[(40., 600., fill, ink)], white)).unwrap();
                let ground = Ground::of(&night).unwrap().at((500., 80.));
                assert!(contrast(ground, PAPER.page) < 1.5, "{fill:?} {ground:?}");
                for c in inks(&night) {
                    let ratio = contrast(c, ground);
                    assert!(ratio >= TEXT, "{ink:?} on {fill:?}: {c:?} {ratio}");
                }
            }
        }
        // A coloured box keeps its colour and its text.
        let boxes = [(40., 600., Some(orange), white), (40., 600., None, BLACK)];
        let night = page(&slide(&boxes, white)).unwrap();
        assert_eq!(Ground::of(&night).unwrap().at((500., 80.)), rgb(orange));
        assert!(inks(&night).contains(&WHITE));
        assert!(!inks(&night).contains(&[0; 3]));
    }

    #[test]
    fn an_old_choice_moves_once_and_never_replaces_a_newer_one() {
        let dir = std::env::temp_dir().join(format!("shara2e7-moved-{}", std::process::id()));
        let old = dir.join("Maktab").join("Shara2e7").join("page-view");
        let file = dir.join("data").join("page-view");
        assert_eq!(take_over(old.clone(), file.clone()), file);
        assert!(!file.exists(), "there was none");
        for (kept, now) in [("-1", "-1"), ("1", "-1")] {
            std::fs::create_dir_all(old.parent().unwrap()).unwrap();
            std::fs::write(&old, kept).unwrap();
            assert_eq!(take_over(old.clone(), file.clone()), file);
            assert_eq!(std::fs::read_to_string(&file).unwrap(), now);
            assert!(!old.parent().unwrap().exists());
        }
        // Half a file from an earlier try counts as none.
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "1").unwrap();
        std::fs::write(&file, "").unwrap();
        assert_eq!(take_over(old.clone(), file.clone()), file);
        assert_eq!(kept(&file), Some(1));
        // Windows that start together all end on the new file.
        for _ in 0..20 {
            std::fs::remove_file(&file).unwrap();
            std::fs::create_dir_all(old.parent().unwrap()).unwrap();
            std::fs::write(&old, "-1").unwrap();
            let start = std::sync::Barrier::new(4);
            std::thread::scope(|threads| {
                for _ in 0..4 {
                    threads.spawn(|| {
                        start.wait();
                        assert_eq!(take_over(old.clone(), file.clone()), file);
                        assert_eq!(kept(&file), Some(-1));
                    });
                }
            });
            assert!(!old.exists());
        }
        // Another program holds the old file for a moment.
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            std::fs::create_dir_all(old.parent().unwrap()).unwrap();
            std::fs::write(&old, "1").unwrap();
            // Readable by nobody, but free to delete.
            let held = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(4)
                .open(&old)
                .unwrap();
            assert_eq!(take_over(old.clone(), file.clone()), file);
            assert!(old.exists(), "it was not read");
            std::fs::remove_file(&file).unwrap();
            assert_eq!(take_over(old.clone(), file.clone()), old);
            drop(held);
            assert_eq!(take_over(old.clone(), file.clone()), file);
            assert_eq!(kept(&file), Some(1));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_old_choice_stays_in_use_while_the_new_folder_cannot_be_written() {
        i_slint_backend_testing::init_no_event_loop();
        let dir = std::env::temp_dir().join(format!("shara2e7-stays-{}", std::process::id()));
        let old = dir.join("Maktab").join("Shara2e7").join("page-view");
        std::fs::create_dir_all(old.parent().unwrap()).unwrap();
        std::fs::write(&old, "-1").unwrap();
        // A file where the folder belongs, and a folder where the file does.
        std::fs::write(dir.join("data"), "").unwrap();
        std::fs::create_dir_all(dir.join("full").join("page-view").join("x")).unwrap();
        for folder in ["data", "full"] {
            let file = dir.join(folder).join("page-view");
            assert_eq!(take_over(old.clone(), file), old, "{folder}");
            assert_eq!(kept(&old), Some(-1), "{folder}");
        }
        let left = std::fs::read_dir(dir.join("full")).unwrap().count();
        assert_eq!(left, 1, "a temporary file stayed");
        let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let ui = crate::editor(deck, None).unwrap();
        remember_in(
            &ui,
            take_over(old.clone(), dir.join("data").join("page-view")),
        );
        ui.set_dark(true);
        assert!(!ui.get_page_dark(), "white is kept");
        ui.invoke_toggle_page();
        assert_eq!(kept(&old), Some(1), "the next choice is kept there too");
        std::fs::remove_dir_all(dir).unwrap();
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
            let night = page(&deck.to_deck().unwrap().slide(0).unwrap()).unwrap();
            let inks = inks(&night);
            assert!(inks.len() >= 6, "{inks:?}");
            assert!(inks.iter().all(|c| *c == [0x0e, 0x5a, 0x6b]), "{inks:?}");
        }
    }

    #[test]
    fn the_white_page_is_remembered() {
        i_slint_backend_testing::init_no_event_loop();
        let open = || {
            let deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
            crate::editor(deck, None).unwrap()
        };
        let dir = std::env::temp_dir().join(format!("shara2e7-page-{}", std::process::id()));
        let file = dir.join("Shara2e7").join("page-view");
        let ui = open();
        remember_in(&ui, file.clone());
        ui.set_dark(true);
        assert!(ui.get_page_dark(), "dark is the default");
        ui.invoke_toggle_page();
        assert!(!ui.get_page_dark());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "-1");
        let again = open();
        remember_in(&again, file.clone());
        again.set_dark(true);
        assert!(!again.get_page_dark(), "white is kept");
        again.invoke_toggle_page();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1");
        // The light appearance is always white, and changes nothing.
        again.set_dark(false);
        again.invoke_toggle_page();
        assert!(!again.get_page_dark() && !again.get_white_page());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
