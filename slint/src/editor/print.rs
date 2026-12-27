// SPDX-License-Identifier: MPL-2.0
//! Printing and "Save as PDF": the slides one to a sheet, with their notes, or
//! as handouts. Text stays text and shapes stay shapes, in their own colours,
//! whatever the window looks like.
use super::opened::{Page, address};
use super::{EditorWindow, State, print_window};
use maktab_kit::print::{
    Cancel, Error, Info, Pages, Printout, Result, Setup, Source, compose,
    pdf::{Bookmark, Canvas, Clusters, Glyph, Paint, Stroke},
    session::{Config, Extra, Outcome, Printers, System},
    setup::{Orientation, Paper as Sized, Scale},
};
use shara2e7_core::edit::DeckSession;
use shara2e7_core::{Box2, Color, Path as Shape, Slide, TextRun, Transform, plain_lines};
use shara2e7_render::{Ink, Pen, Surface, draw_slide};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// Points in one pixel of a slide.
const POINTS: f32 = 0.75;
/// The edge of a chosen paper, 10 mm, which most printers cannot print on.
const EDGE: f32 = 28.35;
/// The edge of notes and handouts, three quarters of an inch.
const PAGE_EDGE: f32 = 54.;
const NOTES: f32 = 12.;
const INK: Paint = Paint::Solid([31, 41, 55, 255]);
const FRAME: Paint = Paint::Solid([107, 114, 128, 255]);
/// Below a slide of a handout, for its number.
const CAPTION: f32 = 16.;
/// Slides are kept for the next choice up to this much memory. The rest is
/// built again when it is drawn.
const KEPT: usize = 256 * 1024 * 1024;
/// More sheets than this are a mistake.
const SHEETS: usize = 5000;

/// What the desktop does for the print window. Tests bring their own, so that
/// nothing reaches a real printer.
#[derive(Clone, Copy)]
pub struct Desktop {
    pub printers: fn() -> Arc<dyn Printers>,
}

impl Default for Desktop {
    fn default() -> Self {
        Self {
            printers: || Arc::new(System),
        }
    }
}

/// What the sheets are planned with, read once from every slide.
struct Outline {
    title: String,
    /// The slide in points.
    size: (f32, f32),
    notes: String,
    /// More of its text is Arabic.
    arabic: bool,
}

/// The slides that are built already, and their size in memory.
#[derive(Default)]
struct Kept {
    slides: HashMap<usize, Arc<Slide>>,
    bytes: usize,
}

/// The slides as they were when the print window opened.
pub struct Paper {
    pages: Vec<Page>,
    hidden: Vec<bool>,
    /// The slide on screen.
    current: usize,
    title: String,
    outlines: Vec<OnceLock<Outline>>,
    kept: Mutex<Kept>,
}

pub(super) fn slide_title(slide: &Slide) -> (String, i32) {
    // The title is the largest text, and the first of its size.
    let mut title = ("", 0.);
    let mut votes = 0;
    for p in &slide.paragraphs {
        let text = p.text.get(p.bullet_end..).unwrap_or_default().trim();
        if text.is_empty() {
            continue;
        }
        votes += if p.rtl { 1 } else { -1 };
        let size = p.spans.iter().map(|s| s.style.size).fold(0., f32::max);
        if size > title.1 && text.chars().any(char::is_alphabetic) {
            title = (text, size);
        }
    }
    (
        title.0.split_whitespace().collect::<Vec<_>>().join(" "),
        votes,
    )
}

impl Paper {
    // A one-slide projection cannot resolve relationships to other slides.
    // Use the full, current slide order only when those relationships matter.
    fn linked(deck: &DeckSession) -> bool {
        use shara2e7_core::edit::ElementKind;
        deck.slides().iter().flat_map(|s| &s.elements).any(|el| {
            el.hyperlink.is_some()
                || matches!(&el.kind, ElementKind::Shape { paragraphs, .. }
                if paragraphs.iter().flat_map(|p| &p.runs).any(|r| r.hyperlink.is_some()))
        })
    }

    pub(super) fn new(state: &State, title: impl Into<String>) -> anyhow::Result<Self> {
        if !state.reading() && Self::linked(&state.deck) {
            return Ok(Self::of(&state.deck.to_deck()?, title).at(state.index));
        }
        let count = state.count();
        let pages: anyhow::Result<_> = (0..count).map(|i| state.page(i)).collect();
        let hidden = (0..count).map(|i| state.is_hidden(i)).collect();
        Ok(Self::from(pages?, hidden, title.into()).at(state.index))
    }

    fn from(pages: Vec<Page>, hidden: Vec<bool>, title: String) -> Self {
        Self {
            outlines: pages.iter().map(|_| OnceLock::new()).collect(),
            pages,
            hidden,
            current: 0,
            title,
            kept: Mutex::default(),
        }
    }

    /// With this slide, counted from 0, on screen.
    #[must_use]
    pub fn at(self, current: usize) -> Self {
        Self { current, ..self }
    }

    /// Every slide of a presentation as if all of them were edited.
    #[doc(hidden)]
    pub fn of_edited(deck: &DeckSession, title: impl Into<String>) -> anyhow::Result<Self> {
        if Self::linked(deck) {
            return Ok(Self::of(&deck.to_deck()?, title));
        }
        let page = |i| Ok(Page::Edited(Box::new(deck.single_slide(i)?)));
        let pages: anyhow::Result<_> = (0..deck.slide_count()).map(page).collect();
        let hidden = deck.slides().iter().map(|slide| slide.hidden).collect();
        Ok(Self::from(pages?, hidden, title.into()))
    }

    /// Every slide of a presentation as it was opened.
    pub fn of(deck: &shara2e7_core::Deck, title: impl Into<String>) -> Self {
        let count = deck.len();
        let page = |i| Page::Original(deck.clone(), i);
        let hidden = (0..count).map(|i| deck.is_hidden(i)).collect();
        Self::from((0..count).map(page).collect(), hidden, title.into())
    }

    /// Another slide in the place of one, as if it came from the file.
    #[doc(hidden)]
    pub fn replace_slide(&self, index: usize, slide: Slide) {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.slides.insert(index, Arc::new(slide));
    }

    /// What the print window offers. A PDF starts with sheets as large as the
    /// slides, a printer with the paper it holds.
    pub fn config(&self, arabic: bool, pdf: bool) -> Config {
        let mut config = Config::new(arabic, self.title.clone());
        config.setup.paper = if pdf { Sized::Document } else { Sized::A4 };
        config.extras.push(Extra {
            id: "what",
            label: ("Print", "المطبوع"),
            choices: vec![
                ("Slides", "الشرائح"),
                ("Notes pages", "صفحات الملاحظات"),
                ("Handouts, 2 slides", "نشرات، شريحتان في الصفحة"),
                (
                    "Handouts, 3 slides and lines",
                    "نشرات، 3 شرائح وأسطر للكتابة",
                ),
                ("Handouts, 4 slides", "نشرات، 4 شرائح في الصفحة"),
                ("Handouts, 6 slides", "نشرات، 6 شرائح في الصفحة"),
                ("Handouts, 9 slides", "نشرات، 9 شرائح في الصفحة"),
            ],
        });
        config.extras.push(Extra {
            id: "direction",
            label: ("Handout direction", "اتجاه النشرات"),
            choices: vec![
                ("Automatic", "تلقائي"),
                ("Left to right", "من اليسار إلى اليمين"),
                ("Right to left", "من اليمين إلى اليسار"),
            ],
        });
        if self.pages.len() > 1 {
            config.extras.push(Extra {
                id: "which",
                label: ("Slides", "الشرائح"),
                choices: vec![
                    ("All slides", "كل الشرائح"),
                    ("Current slide", "الشريحة الحالية"),
                ],
            });
        }
        let hidden = self.hidden.iter().filter(|&&hidden| hidden).count();
        if hidden > 0 {
            config.extras.push(Extra {
                id: "hidden",
                label: hidden_label(hidden),
                choices: Vec::new(),
            });
            // What was hidden from the audience comes out only when asked for,
            // unless there is nothing else.
            let only = usize::from(hidden == self.pages.len());
            config.setup.options.insert("hidden", only);
        }
        config
    }

    /// A slide, built once while the window is open. An edited one takes a
    /// while, since its part of the presentation is written and read again.
    fn slide(&self, index: usize) -> Result<Arc<Slide>> {
        let kept = || self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(slide) = kept().slides.get(&index) {
            return Ok(Arc::clone(slide));
        }
        let slide = match &self.pages[index] {
            Page::Original(deck, at) => deck
                .slide_for_print(*at, index)
                .ok_or_else(|| Error::Document("preview unavailable".into()))?,
            // A single-slide session already carries its current starting number.
            page @ Page::Edited(_) => page
                .slide()
                .map_err(|error| Error::Document(format!("{error:#}")))?,
        };
        let bytes = slide.weight();
        let mut kept = kept();
        if kept.bytes + bytes <= KEPT && kept.slides.insert(index, Arc::clone(&slide)).is_none() {
            kept.bytes += bytes;
        }
        Ok(slide)
    }

    /// The slides to print, in the order they were asked for. The numbers the
    /// user writes are those of the slides, whatever goes on a sheet.
    fn chosen(&self, setup: &Setup) -> Result<Vec<usize>> {
        if setup.option("which") == 1 {
            return Ok(vec![self.current]);
        }
        let mut chosen = setup.selected(self.pages.len())?;
        if setup.option("hidden") == 0 {
            chosen.retain(|&index| !self.hidden[index]);
        }
        if chosen.is_empty() {
            return Err(Error::NoPages);
        }
        Ok(chosen)
    }

    fn outline(&self, index: usize) -> Result<&Outline> {
        if let Some(known) = self.outlines[index].get() {
            return Ok(known);
        }
        let slide = self.slide(index)?;
        let (title, votes) = slide_title(&slide);
        let made = Outline {
            title,
            size: (slide.page.width * POINTS, slide.page.height * POINTS),
            notes: slide.notes.trim().into(),
            arabic: votes > 0,
        };
        Ok(self.outlines[index].get_or_init(|| made))
    }
}

enum Part {
    /// A slide with its corner here, this many points to a pixel.
    Slide {
        index: usize,
        at: (f32, f32),
        scale: f32,
        framed: bool,
    },
    Text(TextRun, (f32, f32)),
    /// A line to write on.
    Rule((f32, f32), f32),
}

struct Leaf {
    size: (f32, f32),
    parts: Vec<Part>,
}

/// The number of a slide, in the middle around `x` and below `y`.
fn numbered(parts: &mut Vec<Part>, index: usize, (x, y): (f32, f32)) {
    let (lines, _) = plain_lines(&(index + 1).to_string(), 9., 100.);
    if let Some(line) = lines.into_iter().next() {
        let width: f32 = line.run.line.glyphs.iter().map(|g| g.advance).sum();
        let left = x - width / 2. - line.run.x;
        parts.push(Part::Text(line.run, (left, y)));
    }
}

/// How many hidden slides the switch adds. The words of the print window last
/// as long as the app, and there are only as many as there are slides.
fn hidden_label(count: usize) -> (&'static str, &'static str) {
    static KNOWN: Mutex<Vec<(usize, (&'static str, &'static str))>> = Mutex::new(Vec::new());
    let mut known = KNOWN.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((_, label)) = known.iter().find(|(n, _)| *n == count) {
        return *label;
    }
    let english = match count {
        1 => "Print the hidden slide".to_string(),
        n => format!("Print {n} hidden slides"),
    };
    let arabic = match (count, count % 100) {
        (1, _) => "طباعة الشريحة المخفية".to_string(),
        (2, _) => "طباعة الشريحتين المخفيتين".into(),
        (n, 3..=10) => format!("طباعة {n} شرائح مخفية"),
        (n, _) => format!("طباعة {n} شريحة مخفية"),
    };
    let label: (&'static str, &'static str) = (english.leak(), arabic.leak());
    known.push((count, label));
    label
}

/// What to tell when slides are missing, in English and Arabic.
fn left_out(missing: &[usize]) -> Option<(String, String)> {
    // More would fill the window.
    const SHOWN: usize = 12;
    let list = |comma: &str| {
        let shown = missing.iter().take(SHOWN);
        let numbers: Vec<_> = shown.map(|index| (index + 1).to_string()).collect();
        let more = if missing.len() > SHOWN { "…" } else { "" };
        numbers.join(comma) + more
    };
    match missing {
        [] => None,
        [_] => Some((
            format!("Slide {} could not be prepared and is left out.", list("")),
            format!("تعذّر تجهيز الشريحة {}، فتُركت.", list("")),
        )),
        _ => Some((
            format!(
                "Slides that could not be prepared are left out: {}.",
                list(", ")
            ),
            format!("تعذّر تجهيز هذه الشرائح، فتُركت: {}.", list("، ")),
        )),
    }
}

/// How large a slide is in a room, for the chosen scale.
fn scaled(slide: (f32, f32), room: (f32, f32), scale: Scale) -> f32 {
    let fit = (room.0 / slide.0).min(room.1 / slide.1);
    match scale {
        Scale::Fit | Scale::Width => fit,
        Scale::Actual => 1.,
        Scale::Percent(p) => f32::from(p.clamp(*Scale::RANGE.start(), *Scale::RANGE.end())) / 100.,
    }
}

struct Sheets<'a> {
    paper: &'a Paper,
    setup: &'a Setup,
    chosen: Vec<usize>,
    arabic: bool,
    skipped_object: Cell<bool>,
    partial: Cell<bool>,
    /// A slide is larger than its paper.
    cut: Cell<bool>,
    /// The slides that failed while they were drawn, and why the last one did.
    failed: RefCell<Vec<usize>>,
    error: RefCell<Option<Error>>,
}

impl Sheets<'_> {
    fn slides(&self, cancel: &Cancel) -> Result<Vec<Leaf>> {
        let mut leaves = Vec::with_capacity(self.chosen.len());
        for &index in &self.chosen {
            cancel.check()?;
            let slide = self.paper.outline(index)?.size;
            let margins = self.setup.margins.points();
            let Some(paper) = self.setup.paper.size() else {
                // The sheet is as large as the slide.
                let scale = match self.setup.scale {
                    Scale::Percent(_) => scaled(slide, slide, self.setup.scale),
                    _ => 1.,
                };
                let [top, right, bottom, left] = margins.unwrap_or_default();
                let size = (
                    slide.0 * scale + left + right,
                    slide.1 * scale + top + bottom,
                );
                leaves.push(Leaf {
                    size,
                    parts: vec![Part::Slide {
                        index,
                        at: (left, top),
                        scale: scale * POINTS,
                        framed: false,
                    }],
                });
                continue;
            };
            let size = match self.setup.orientation {
                Orientation::Document if slide.0 > slide.1 => Orientation::Landscape.apply(paper),
                chosen => chosen.apply(paper),
            };
            let [top, right, bottom, left] = room(margins, EDGE, size);
            let room = (size.0 - left - right, size.1 - top - bottom);
            let scale = scaled(slide, room, self.setup.scale);
            let over = |slide: f32, paper: f32| slide * scale > paper + 0.5;
            let cut = over(slide.0, size.0) || over(slide.1, size.1);
            self.cut.set(self.cut.get() | cut);
            leaves.push(Leaf {
                size,
                parts: vec![Part::Slide {
                    index,
                    at: (
                        left + (room.0 - slide.0 * scale) / 2.,
                        top + (room.1 - slide.1 * scale) / 2.,
                    ),
                    scale: scale * POINTS,
                    framed: false,
                }],
            });
        }
        Ok(leaves)
    }

    /// The paper of notes and handouts, which is upright unless asked for.
    fn page(&self) -> ((f32, f32), [f32; 4]) {
        let paper = self.setup.paper.size().unwrap_or((595.276, 841.89));
        let size = self.setup.orientation.apply(paper);
        let mut margins = room(self.setup.margins.points(), PAGE_EDGE, size);
        // The number stands below.
        margins[2] = margins[2].max(PAGE_EDGE);
        (size, margins)
    }

    fn notes(&self, cancel: &Cancel) -> Result<Vec<Leaf>> {
        let (size, [top, right, bottom, left]) = self.page();
        let width = size.0 - left - right;
        let foot = size.1 - bottom;
        let mut leaves: Vec<Leaf> = Vec::new();
        for &index in &self.chosen {
            cancel.check()?;
            let outline = self.paper.outline(index)?;
            // The upper part for the slide, the rest for what is said.
            let above = (width, (foot - top) * 0.45);
            let fit = scaled(outline.size, above, Scale::Fit);
            let scale = scaled(outline.size, above, self.setup.scale).min(fit);
            let mut parts = vec![Part::Slide {
                index,
                at: (left + (width - outline.size.0 * scale) / 2., top),
                scale: scale * POINTS,
                framed: true,
            }];
            let mut y = top + outline.size.1 * scale + 24.;
            let (lines, whole) = plain_lines(&outline.notes, NOTES, width);
            self.partial.set(self.partial.get() | !whole);
            let mut end = |parts: &mut Vec<Part>| {
                let mut parts = std::mem::take(parts);
                numbered(&mut parts, index, (size.0 / 2., size.1 - EDGE - 9.));
                leaves.push(Leaf { size, parts });
            };
            for line in lines {
                // Long notes go on over more sheets.
                if y + line.height > foot {
                    end(&mut parts);
                    y = top;
                }
                if !line.run.glyphs.is_empty() {
                    parts.push(Part::Text(line.run, (left, y)));
                }
                y += line.height;
            }
            end(&mut parts);
            if leaves.len() > SHEETS {
                return Err(Error::Document("too many sheets".into()));
            }
        }
        Ok(leaves)
    }

    fn handouts(&self, each: usize, cancel: &Cancel) -> Result<Vec<Leaf>> {
        let (size, [top, right, bottom, left]) = self.page();
        let rtl = match self.setup.option("direction") {
            1 => false,
            2 => true,
            _ => self.arabic,
        };
        let lined = each == 3;
        // Slides beside each other on the long side of the paper.
        let (mut cols, mut rows) = match each {
            2 => (1, 2),
            3 => (1, 3),
            4 => (2, 2),
            6 => (2, 3),
            _ => (3, 3),
        };
        if size.0 > size.1 && !lined {
            std::mem::swap(&mut cols, &mut rows);
        }
        const GAP: f32 = 18.;
        let width = size.0 - left - right;
        // Beside the three slides is as much room to write.
        let (cols, columns) = if lined { (1, 2) } else { (cols, cols) };
        let cell = (
            (width - GAP * (columns - 1) as f32) / columns as f32,
            (size.1 - top - bottom - GAP * (rows - 1) as f32) / rows as f32,
        );
        let mut leaves = Vec::new();
        for slides in self.chosen.chunks(each) {
            let mut parts = Vec::new();
            for (place, &index) in slides.iter().enumerate() {
                cancel.check()?;
                let slide = self.paper.outline(index)?.size;
                let (row, col) = (place / cols, place % cols);
                let side = |col: usize| if rtl { columns - 1 - col } else { col };
                let x = |col: usize| left + side(col) as f32 * (cell.0 + GAP);
                let y = top + row as f32 * (cell.1 + GAP);
                let room = (cell.0, cell.1 - CAPTION);
                let fit = scaled(slide, room, Scale::Fit);
                let scale = scaled(slide, room, self.setup.scale).min(fit);
                let drawn = (slide.0 * scale, slide.1 * scale);
                let above = y + (room.1 - drawn.1) / 2.;
                parts.push(Part::Slide {
                    index,
                    at: (x(col) + (cell.0 - drawn.0) / 2., above),
                    scale: scale * POINTS,
                    framed: true,
                });
                let below = (x(col) + cell.0 / 2., above + drawn.1 + 3.);
                numbered(&mut parts, index, below);
                if lined {
                    let step = 24.;
                    let first = above + step;
                    let mut at = first;
                    while at <= (first + drawn.1 - step).max(first + 4. * step) && at < y + cell.1 {
                        parts.push(Part::Rule((x(1), at), cell.0));
                        at += step;
                    }
                }
            }
            leaves.push(Leaf { size, parts });
        }
        Ok(leaves)
    }
}

/// The margins, unless they leave no room on this paper.
fn room(margins: Option<[f32; 4]>, usual: f32, size: (f32, f32)) -> [f32; 4] {
    let m = margins.unwrap_or([usual; 4]);
    if m[1] + m[3] > size.0 * 0.7 || m[0] + m[2] > size.1 * 0.7 {
        [EDGE / 2.; 4]
    } else {
        m
    }
}

struct PageLink {
    from: usize,
    to: usize,
    rect: [f32; 4],
}

// Kit 0.9.45 accepts URLs only. Append real destinations to its existing
// annotation arrays, preserving URI actions, outlines and text streams.
fn page_links(bytes: &[u8], links: &[PageLink]) -> anyhow::Result<Vec<u8>> {
    use lopdf::{Document, Object, dictionary};
    let mut doc = Document::load_mem(bytes)?;
    let pages: Vec<_> = doc.get_pages().into_values().collect();
    for link in links {
        let page = *pages
            .get(link.from)
            .ok_or_else(|| anyhow::anyhow!("missing PDF page"))?;
        let target = *pages
            .get(link.to)
            .ok_or_else(|| anyhow::anyhow!("missing PDF target"))?;
        let id = doc.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Link",
            "Rect" => link.rect.map(Object::Real).to_vec(),
            "Border" => vec![0.into(),0.into(),0.into()],
            "Dest" => vec![Object::Reference(target), "XYZ".into(), Object::Null, Object::Null, Object::Null],
        });
        let dict = doc.get_dictionary_mut(page)?;
        if !dict.has(b"Annots") {
            dict.set("Annots", Object::Array(Vec::new()));
        }
        let indirect = dict.get(b"Annots")?.as_reference().ok();
        let annotations = match indirect {
            Some(array) => doc.get_object_mut(array)?,
            None => doc.get_dictionary_mut(page)?.get_mut(b"Annots")?,
        };
        annotations.as_array_mut()?.push(Object::Reference(id));
    }
    let mut out = Vec::new();
    doc.save_to(&mut out)?;
    Ok(out)
}

struct Laid<'a> {
    sheets: &'a Sheets<'a>,
    leaves: Vec<Leaf>,
    destinations: HashMap<usize, usize>,
    links: RefCell<Vec<PageLink>>,
}

impl Pages for Laid<'_> {
    fn count(&self) -> usize {
        self.leaves.len()
    }

    fn size(&self, page: usize) -> (f32, f32) {
        self.leaves[page].size
    }

    fn draw(&self, page: usize, canvas: &mut Canvas<'_>, cancel: &Cancel) -> Result<()> {
        for part in &self.leaves[page].parts {
            match part {
                Part::Slide {
                    index,
                    at: (x, y),
                    scale,
                    framed,
                } => {
                    let drawn =
                        self.slide((page, *index), (*x, *y), *scale, *framed, canvas, cancel);
                    if let Err(error) = drawn {
                        cancel.check()?;
                        // The sheets are laid out again without it.
                        self.sheets.failed.borrow_mut().push(*index);
                        *self.sheets.error.borrow_mut() = Some(error);
                    }
                }
                Part::Text(run, (x, y)) => {
                    canvas.push_transform([1., 0., 0., 1., *x, *y]);
                    write(canvas, run, &INK);
                    canvas.pop();
                }
                Part::Rule((x, y), width) => {
                    canvas.line((*x, *y), (x + width, *y), &FRAME, &Stroke::new(0.5));
                }
            }
        }
        Ok(())
    }

    fn bookmarks(&self) -> Vec<Bookmark> {
        let mut marks = Vec::new();
        // Long notes and a slide that is printed twice are there once.
        let mut seen = HashSet::new();
        for (page, leaf) in self.leaves.iter().enumerate() {
            for part in &leaf.parts {
                let Part::Slide {
                    index,
                    at: (_, top),
                    ..
                } = part
                else {
                    continue;
                };
                if !seen.insert(*index) {
                    continue;
                }
                let title = match self.sheets.paper.outline(*index) {
                    Ok(o) if !o.title.is_empty() => o.title.clone(),
                    _ if self.sheets.arabic => format!("شريحة {}", index + 1),
                    _ => format!("Slide {}", index + 1),
                };
                marks.push(Bookmark {
                    title,
                    level: 1,
                    page,
                    top: *top,
                });
            }
        }
        // One slide needs no list of slides.
        if marks.len() < 2 { Vec::new() } else { marks }
    }
}

impl Laid<'_> {
    fn slide(
        &self,
        (sheet, index): (usize, usize),
        (x, y): (f32, f32),
        scale: f32,
        framed: bool,
        canvas: &mut Canvas<'_>,
        cancel: &Cancel,
    ) -> Result<()> {
        cancel.check()?;
        let slide = self.sheets.paper.slide(index)?;
        if slide.skipped_object {
            self.sheets.skipped_object.set(true);
        }
        let (w, h) = (slide.page.width, slide.page.height);
        canvas.push_transform([scale, 0., 0., scale, x, y]);
        canvas.push_clip_rect(0., 0., w, h);
        let drawn = draw_slide(&slide, &mut OnCanvas(canvas), &|| cancel.is_cancelled());
        for (b, target) in &slide.page.links {
            let (left, top) = (b.x.max(0.), b.y.max(0.));
            let (width, height) = ((b.x + b.w).min(w) - left, (b.y + b.h).min(h) - top);
            if width > 0.
                && height > 0.
                && let Some(target) = address(target)
            {
                canvas.link(left, top, width, height, &target);
            }
        }
        // compose uses document-sized sheets. Convert the same clipped slide
        // coordinates as the external links to bottom-left PDF coordinates.
        for (b, target) in &slide.jumps {
            let Some(&to) = self.destinations.get(target) else {
                continue;
            };
            let (sw, sh) = self.leaves[sheet].size;
            let left = (x + b.x.max(0.) * scale).max(0.);
            let right = (x + (b.x + b.w).min(w) * scale).min(sw);
            let top = (y + b.y.max(0.) * scale).max(0.);
            let bottom = (y + (b.y + b.h).min(h) * scale).min(sh);
            if left < right && top < bottom {
                self.links.borrow_mut().push(PageLink {
                    from: sheet,
                    to,
                    rect: [left, sh - bottom, right, sh - top],
                });
            }
        }
        canvas.pop();
        canvas.pop();
        cancel.check()?;
        let partial = drawn.map_err(|error| Error::Document(format!("{error:#}")))?;
        if framed {
            let (r, b) = (x + w * scale, y + h * scale);
            let line = Stroke::new(0.5);
            for (from, to) in [
                ((x, y), (r, y)),
                ((r, y), (r, b)),
                ((r, b), (x, b)),
                ((x, b), (x, y)),
            ] {
                canvas.line(from, to, &FRAME, &line);
            }
        }
        let before = self.sheets.partial.get();
        self.sheets.partial.set(before | partial);
        Ok(())
    }
}

impl Source for Paper {
    fn build(&self, setup: &Setup, cancel: &Cancel) -> Result<Printout> {
        let mut chosen = self.chosen(setup)?;
        cancel.check()?;
        // Paper must not show the fonts that stand in at the start.
        shara2e7_core::wait_for_fonts();
        let mut votes = 0;
        let mut missing = Vec::new();
        let mut failed = None;
        for &index in &chosen {
            cancel.check()?;
            match self.outline(index) {
                Ok(outline) => votes += if outline.arabic { 1 } else { -1 },
                // One damaged slide does not keep the others from the paper.
                Err(error) => {
                    tracing::warn!(slide = index + 1, %error, "a slide is left out");
                    missing.push(index);
                    failed = Some(error);
                }
            }
        }
        chosen.retain(|index| !missing.contains(index));
        if let Some(error) = failed.filter(|_| chosen.is_empty()) {
            return Err(error);
        }
        let arabic = votes > 0;
        loop {
            let sheets = Sheets {
                paper: self,
                setup,
                chosen: chosen.clone(),
                arabic,
                skipped_object: Cell::new(false),
                partial: Cell::new(false),
                cut: Cell::new(false),
                failed: RefCell::default(),
                error: RefCell::default(),
            };
            let mut printout = sheets.build(cancel)?;
            let failed = sheets.failed.take();
            if let Some(error) = sheets.error.take() {
                tracing::warn!(slides = ?failed, %error, "slides are left out");
                chosen.retain(|index| !failed.contains(index));
                if chosen.is_empty() {
                    return Err(error);
                }
                missing.extend(failed);
                continue;
            }
            // A slide can be there twice.
            missing.sort_unstable();
            missing.dedup();
            printout.partial |= sheets.partial.get() || !missing.is_empty();
            printout.notes.extend(left_out(&missing));
            if sheets.skipped_object.get() {
                printout.notes.push((
                    "Embedded objects without a preview picture were skipped.".into(),
                    "تم تخطي الكائنات المضمّنة التي لا تتوفر لها صورة معاينة.".into(),
                ));
            }
            if sheets.cut.get() {
                let (english, arabic) = CUT;
                printout.notes.push((english.into(), arabic.into()));
            }
            return Ok(printout);
        }
    }
}

const CUT: (&str, &str) = (
    "The slide is larger than the paper. Its edges are cut off.",
    "الشريحة أكبر من الورق، فتُقصّ حوافها.",
);

impl Sheets<'_> {
    fn build(&self, cancel: &Cancel) -> Result<Printout> {
        let (setup, arabic) = (self.setup, self.arabic);
        let leaves = match setup.option("what") {
            0 => self.slides(cancel)?,
            1 => self.notes(cancel)?,
            2 => self.handouts(2, cancel)?,
            3 => self.handouts(3, cancel)?,
            4 => self.handouts(4, cancel)?,
            5 => self.handouts(6, cancel)?,
            _ => self.handouts(9, cancel)?,
        };
        let info = Info {
            title: self.paper.title.clone(),
            // Latin letters are the letters of many languages.
            language: arabic.then(|| "ar".into()),
            app: "Shara2e7".into(),
        };
        // The sheets have their slides, size and margins already.
        let whole = Setup::default();
        // Keep the first occurrence when notes spill onto more sheets or
        // a range prints a slide twice. A retry builds a fresh map.
        let mut destinations = HashMap::new();
        for (page, leaf) in leaves.iter().enumerate() {
            for part in &leaf.parts {
                if let Part::Slide { index, .. } = part {
                    destinations.entry(*index).or_insert(page);
                }
            }
        }
        let laid = Laid {
            sheets: self,
            leaves,
            destinations,
            links: RefCell::default(),
        };
        let mut job = compose(&info, &laid, &whole, cancel)?;
        let links = laid.links.into_inner();
        if !links.is_empty() {
            cancel.check()?;
            job.pdf = page_links(&job.pdf, &links).map_err(|e| Error::Document(e.to_string()))?;
        }
        Ok(job)
    }
}

/// Part of a line, in the pixels it was shaped in.
fn write(canvas: &mut Canvas<'_>, run: &TextRun, paint: &Paint) {
    let line = &run.line;
    let clusters = Clusters::new(line.glyphs.iter().map(|g| g.byte), line.text.len());
    let glyphs: Vec<Glyph> = line.glyphs[run.glyphs.clone()]
        .iter()
        .filter_map(|g| {
            Some(Glyph {
                face: g.font.try_face()?,
                id: g.id,
                size: g.size,
                x: run.x + g.x,
                y: run.y + g.y,
                advance: g.advance,
                start: g.byte,
            })
        })
        .collect();
    canvas.text(&line.text, &glyphs, &clusters, paint);
}

/// A slide drawn on a sheet of the PDF.
struct OnCanvas<'a, 'b>(&'a mut Canvas<'b>);

fn paint(ink: &Ink) -> Paint {
    match ink {
        Ink::Solid(c) => Paint::Solid(*c),
        Ink::Linear { start, end, stops } => Paint::Linear {
            start: *start,
            end: *end,
            stops: stops.clone(),
        },
        Ink::Radial {
            center,
            radius,
            stops,
        } => Paint::Radial {
            center: *center,
            radius: *radius,
            stops: stops.clone(),
        },
    }
}

impl Surface for OnCanvas<'_, '_> {
    fn push_transform(&mut self, t: Transform) {
        self.0.push_transform([t.sx, t.ky, t.kx, t.sy, t.tx, t.ty]);
    }
    fn push_clip(&mut self, path: &Shape, even_odd: bool) {
        self.0.push_clip(path, even_odd);
    }
    fn push_opacity(&mut self, opacity: f32) {
        self.0.push_opacity(opacity);
    }
    fn pop(&mut self) {
        self.0.pop();
    }
    fn fill(&mut self, path: &Shape, ink: &Ink, even_odd: bool) {
        self.0.fill(path, &paint(ink), even_odd);
    }
    fn stroke(&mut self, path: &Shape, ink: &Ink, pen: &Pen) {
        let stroke = Stroke {
            width: pen.width,
            cap: pen.cap,
            join: pen.join,
            miter: pen.miter,
            dash: pen.dash.clone(),
            dash_offset: pen.dash_offset,
        };
        self.0.stroke(path, &paint(ink), &stroke);
    }
    fn text(&mut self, run: &TextRun, color: Color) {
        write(self.0, run, &Paint::Solid(color));
    }
    fn pixels(&mut self, rgba: &Arc<[u8]>, size: (u32, u32), b: Box2) {
        self.0.pixels(rgba, size, true, b.x, b.y, b.w, b.h);
    }
}

/// Opens the print window over the slides, or to save them as a PDF.
pub fn open(ui: &EditorWindow, paper: Paper, suggested: PathBuf, pdf: bool, desktop: Desktop) {
    let hooks = print_window::Hooks {
        suggest: Box::new(move |_| suggested.clone()),
        closed: Box::new(|ui, outcome| {
            if let Some(told) = told(&outcome, ui.get_ui_rtl()) {
                ui.set_told(told.into());
            }
            ui.invoke_focus_canvas();
        }),
        printers: (desktop.printers)(),
    };
    let config = paper.config(ui.get_ui_rtl(), pdf);
    print_window::open(ui, config, Arc::new(paper), hooks);
}

/// What to tell when the print window closed.
fn told(outcome: &Outcome, arabic: bool) -> Option<String> {
    let name = |path: &Path| {
        let name = path.file_name().unwrap_or_default();
        name.to_string_lossy().into_owned()
    };
    Some(match (outcome, arabic) {
        (Outcome::None, _) => return None,
        (Outcome::Printed, false) => "Sent to the printer.".into(),
        (Outcome::Printed, true) => "أُرسل العرض إلى الطابعة.".into(),
        (Outcome::Stopped, false) => {
            "Printing stopped. Some pages may already have been printed.".into()
        }
        (Outcome::Stopped, true) => "توقفت الطباعة. ربما طُبعت بعض الصفحات.".into(),
        (Outcome::Saved(path), false) => format!("Saved as {}", name(path)),
        (Outcome::Saved(path), true) => format!("حُفظ باسم \u{2068}{}\u{2069}", name(path)),
    })
}
