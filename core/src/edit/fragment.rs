// SPDX-License-Identifier: MPL-2.0
//! Objects and slides on the clipboard. They travel as a small presentation
//! inside of HTML, so another window reads them with the same checks as a
//! file, and other apps get the text.
use super::{arrange::frame_of, *};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::fmt::Write as _;

/// What pasted objects and slides look like.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Design {
    /// Their own colours and font.
    Keep,
    /// The colours and font of the slide they come to.
    Target,
}

/// What came in with a paste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Arrived {
    /// The new objects of the slide.
    Objects(Vec<u64>),
    /// The new slides: the first one, and how many.
    Slides(usize, usize),
}

/// Copied objects or slides, for the clipboard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copied {
    pub html: String,
    pub text: String,
}

/// The most a paste reads: a full presentation in base64, and its text.
const MAX_FRAGMENT_BYTES: usize = 48 * 1024 * 1024;
const MARK: &str = "data-shara2e7=\"";

fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' => out.push_str("<br>"),
            c => out.push(c),
        }
    }
}

fn texts(slide: &EditableSlide) -> Vec<(bool, String)> {
    let mut lines = vec![];
    for el in &slide.elements {
        match &el.kind {
            ElementKind::Shape { paragraphs, .. } => {
                lines.extend(paragraphs.iter().map(|p| (p.rtl, p.plain_text())));
            }
            ElementKind::Table { rtl, rows, .. } => {
                for row in rows {
                    let cells: Vec<_> = row
                        .cells
                        .iter()
                        .map(|cell| {
                            cell.paragraphs
                                .iter()
                                .map(TextParagraph::plain_text)
                                .collect::<Vec<_>>()
                                .join(" ")
                        })
                        .collect();
                    lines.push((*rtl, cells.join("\t")));
                }
            }
            ElementKind::Image { alt: name, .. }
            | ElementKind::Kept {
                name,
                hidden: false,
                ..
            } => lines.push((false, name.clone())),
            ElementKind::Kept { .. } => {}
        }
    }
    lines.retain(|(_, line)| !line.trim().is_empty());
    lines
}

fn light([r, g, b, _]: [u8; 4]) -> bool {
    0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b) > 140.
}

fn ink_on(ground: [u8; 4]) -> [u8; 4] {
    if light(ground) {
        [28, 32, 38, 255]
    } else {
        [255; 4]
    }
}

fn most<T: PartialEq + Clone>(values: impl Iterator<Item = (T, usize)>) -> Option<T> {
    let mut counts: Vec<(T, usize)> = vec![];
    for (value, weight) in values {
        match counts.iter_mut().find(|(known, _)| *known == value) {
            Some((_, count)) => *count += weight,
            None => counts.push((value, weight)),
        }
    }
    // The first of equals, so that the answer does not depend on the order
    // of a map.
    counts
        .into_iter()
        .rev()
        .max_by_key(|(_, count)| *count)
        .map(|(value, _)| value)
}

type Stroke = Option<([u8; 4], f32)>;

/// The look most of a slide has.
struct Look {
    background: [u8; 4],
    ink: [u8; 4],
    font: TextFont,
    paint: Option<(Option<[u8; 4]>, Stroke)>,
}

impl Look {
    fn of(deck: &DeckSession, index: usize) -> Self {
        let slide = &deck.slides[index];
        let runs = |slide: &EditableSlide| {
            slide
                .elements
                .iter()
                .filter_map(|el| match &el.kind {
                    ElementKind::Shape {
                        paragraphs,
                        fill: None,
                        ..
                    } => Some(paragraphs.clone()),
                    _ => None,
                })
                .flatten()
                .flat_map(|p| p.runs)
                .filter(|run| !run.text.trim().is_empty())
                .map(|run| ((run.color, run.font), run.text.chars().count()))
                .collect::<Vec<_>>()
        };
        let paints = |slide: &EditableSlide| {
            slide
                .elements
                .iter()
                .filter_map(|el| match &el.kind {
                    ElementKind::Shape { fill, stroke, .. }
                        if fill.is_some() || stroke.is_some() =>
                    {
                        Some(((*fill, *stroke), 1))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        // An empty slide looks like the others on the same background.
        let alike = || {
            deck.slides
                .iter()
                .filter(|other| other.background == slide.background)
        };
        let text = most(runs(slide).into_iter()).or_else(|| most(alike().flat_map(runs)));
        let (ink, font) = text.unwrap_or((ink_on(slide.background), TextFont::Inherited));
        Self {
            background: slide.background,
            ink,
            font,
            paint: most(paints(slide).into_iter()).or_else(|| most(alike().flat_map(paints))),
        }
    }

    fn dress(&self, elements: &mut [SlideElement]) {
        let write = |paragraphs: &mut [TextParagraph], ink| {
            for run in paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
                run.color = ink;
                run.font = self.font;
            }
        };
        for el in elements {
            match &mut el.kind {
                ElementKind::Shape {
                    fill,
                    stroke,
                    paragraphs,
                    ..
                } => {
                    if let Some((new_fill, new_stroke)) = self.paint {
                        if fill.is_some() && new_fill.is_some() {
                            *fill = new_fill;
                        }
                        if let (Some(old), Some(new)) = (stroke.as_mut(), new_stroke) {
                            old.0 = new.0;
                        }
                    }
                    let ink = fill.map_or(self.ink, ink_on);
                    write(paragraphs, ink);
                }
                ElementKind::Table { rows, .. } => {
                    for cell in rows.iter_mut().flat_map(|row| &mut row.cells) {
                        let ink = cell.fill.map_or(self.ink, ink_on);
                        write(&mut cell.paragraphs, ink);
                    }
                }
                ElementKind::Image { .. } | ElementKind::Kept { .. } => {}
            }
        }
    }
}

impl DeckSession {
    fn carry(&self, slides: Vec<EditableSlide>, kind: &str) -> Result<Copied> {
        let mut deck = Self::new_blank(SlideAspect::Custom {
            width: self.width,
            height: self.height,
        })?;
        let mut html = String::new();
        let mut text = String::new();
        for (rtl, line) in slides.iter().flat_map(texts) {
            let dir = if rtl { "rtl" } else { "ltr" };
            let _ = write!(html, r#"<p dir="{dir}">"#);
            escape(&mut html, &line);
            html.push_str("</p>");
            text.push_str(&line);
            text.push('\n');
        }
        deck.slides = slides;
        deck.origin = self.origin.clone();
        deck.group_origins = self.group_origins.clone();
        let package = STANDARD.encode(crate::write::write_fragment(&deck)?);
        text.truncate(text.trim_end().len());
        Ok(Copied {
            html: format!(r#"<div {MARK}{kind}:{package}">{html}</div>"#),
            text,
        })
    }

    /// Copy objects of a slide, with their groups.
    pub fn copy_elements(&self, index: usize, ids: &[u64]) -> Result<Copied> {
        let slide = self.slide(index).context("slide index out of range")?;
        ensure!(!ids.is_empty(), "nothing chosen");
        let copy = EditableSlide {
            id: 0,
            opened: None,
            hidden: false,
            background: slide.background,
            notes: String::new(),
            elements: slide.lift(ids),
            // Titles and lists take their place and look from the slide.
            origin: slide.origin.clone(),
            layout: slide.layout.clone(),
        };
        self.carry(vec![copy], "objects")
    }

    /// Copy whole slides, with their notes.
    pub fn copy_slides(&self, slides: &[usize]) -> Result<Copied> {
        ensure!(!slides.is_empty(), "nothing chosen");
        let copies = slides
            .iter()
            .map(|i| self.slide(*i).cloned().context("slide index out of range"))
            .collect::<Result<_>>()?;
        self.carry(copies, "slides")
    }

    /// Whether HTML from the clipboard holds objects or slides of this app.
    pub fn is_copied(html: &str) -> bool {
        html.contains(MARK)
    }

    /// Paste what `copy_elements` or `copy_slides` made: objects on the slide,
    /// slides after it.
    pub fn paste(&mut self, index: usize, html: &str, design: Design) -> Result<Arrived> {
        ensure!(index < self.slides.len(), "slide index out of range");
        ensure!(html.len() <= MAX_FRAGMENT_BYTES, "too much to paste");
        let start = html.find(MARK).context("nothing to paste")? + MARK.len();
        let value = &html[start..];
        let value = &value[..value.find('"').context("damaged clipboard")?];
        let (kind, package) = value.split_once(':').context("damaged clipboard")?;
        let bytes = STANDARD.decode(package).context("damaged clipboard")?;
        let deck = crate::open_beside(&bytes, self.origin.as_ref())?;
        let (mut source, _) = Self::import(&deck, |_| bail!("not an editable slide"))?;
        let from = (source.width, source.height);
        match design {
            Design::Keep => self.keep_design(&mut source.slides, index)?,
            Design::Target => source = self.take_design(source, index, kind == "objects")?,
        }
        self.share_pictures(&mut source.slides);
        match kind {
            "objects" => {
                let mut elements = source.slides.swap_remove(0).elements;
                ensure!(!elements.is_empty(), "nothing to paste");
                self.renumber(&mut elements, &source.group_origins);
                Ok(Arrived::Objects(self.insert_elements(index, elements)?))
            }
            "slides" => {
                let count = source.slides.len();
                let (dx, dy) = ((self.width - from.0) / 2., (self.height - from.1) / 2.);
                for slide in &mut source.slides {
                    self.renumber(&mut slide.elements, &source.group_origins);
                }
                self.together(|s| {
                    for (i, slide) in source.slides.into_iter().enumerate() {
                        let at = s.add_slide(Some(index + i), SlideLayoutKind::Blank, false)?;
                        s.set_slide_background(at, slide.background)?;
                        s.set_slide_notes(at, slide.notes)?;
                        s.set_slide_hidden(at, slide.hidden)?;
                        s.slides[at].origin = slide.origin;
                        s.slides[at].layout = slide.layout;
                        s.place_elements(at, slide.elements, dx, dy)?;
                    }
                    Ok(Arrived::Slides(index + 1, count))
                })
            }
            _ => bail!("damaged clipboard"),
        }
    }

    /// The presentations slides of this one come from.
    fn decks(&self) -> Vec<crate::Deck> {
        let mut decks: Vec<crate::Deck> = self.origin.iter().cloned().collect();
        for layout in self.slides.iter().filter_map(|slide| slide.layout.get()) {
            if !decks.iter().any(|deck| deck.key() == layout.deck.key()) {
                decks.push(layout.deck.clone());
            }
        }
        decks
    }

    /// Slides that already have a design of this presentation do not bring
    /// it again.
    fn share_layouts(&self, slides: &mut [EditableSlide]) -> Result<()> {
        let decks = self.decks();
        let mut known: HashMap<String, Origin<Layout>> = HashMap::new();
        for slide in slides {
            let Some(layout) = slide.layout.get() else {
                continue;
            };
            let same = match known.get(&layout.path) {
                Some(same) => same.clone(),
                None => {
                    let same = match crate::keep::known_layout(&decks, layout)? {
                        Some(same) => Origin::of(same),
                        None if self.origin.is_none() && crate::keep::generated(layout) => {
                            Origin::default()
                        }
                        None => slide.layout.clone(),
                    };
                    known.insert(layout.path.clone(), same.clone());
                    same
                }
            };
            slide.layout = same;
        }
        Ok(())
    }

    fn keep_design(&self, slides: &mut [EditableSlide], index: usize) -> Result<()> {
        let here = self.slides[index].layout.get();
        for slide in &mut *slides {
            let same = match (slide.layout.get(), here) {
                (Some(from), Some(to)) => {
                    crate::keep::same_design((&from.deck, &from.path), (&to.deck, &to.path))
                }
                (Some(from), None) => crate::keep::generated(from),
                (None, _) => true,
            };
            for el in &mut slide.elements {
                el.keep_look = !same;
            }
        }
        self.share_layouts(slides)
    }

    /// Put slides or objects into the design of slide `index`: they are read
    /// again as they look there.
    fn take_design(&self, mut source: Self, index: usize, objects: bool) -> Result<Self> {
        let here = &self.slides[index];
        let plain = |slide: &EditableSlide| slide.layout.get().is_none_or(crate::keep::generated);
        // This app writes colours out, so its slides are dressed by hand.
        let by_hand = plain(here) || source.slides.iter().any(plain);
        for slide in &mut source.slides {
            slide.layout = match (here.layout.get(), slide.layout.get()) {
                (Some(to), Some(from)) if !objects => {
                    crate::keep::similar_layout(&to.deck, &from.deck, &from.path)?
                        .map(Origin::of)
                        .unwrap_or_default()
                }
                _ => here.layout.clone(),
            };
            if objects {
                slide.origin = Origin::default();
            }
        }
        source.origin = self.origin.clone();
        let deck = source.to_deck()?;
        let (mut source, _) = Self::import(&deck, |_| bail!("not an editable slide"))?;
        if by_hand {
            let look = Look::of(self, index);
            for slide in &mut source.slides {
                look.dress(&mut slide.elements);
                slide.background = look.background;
            }
        }
        self.share_layouts(&mut source.slides)?;
        Ok(source)
    }

    /// Pictures the deck already has are not stored twice.
    fn share_pictures(&self, slides: &mut [EditableSlide]) {
        let pictures = |slides: &[EditableSlide]| {
            let kinds = slides.iter().flat_map(|slide| &slide.elements);
            kinds
                .filter_map(|el| match &el.kind {
                    ElementKind::Image { bytes, .. } => Some(bytes.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let known = pictures(&self.slides);
        for el in slides.iter_mut().flat_map(|slide| &mut slide.elements) {
            if let ElementKind::Image { bytes, .. } = &mut el.kind
                && let Some(same) = known.iter().find(|old| **old == *bytes)
            {
                *bytes = same.clone();
            }
        }
    }

    /// Put objects on the slide in front of the others, with their groups and
    /// angles. They stand beside equal ones instead of covering them.
    pub(super) fn insert_elements(
        &mut self,
        index: usize,
        elements: Vec<SlideElement>,
    ) -> Result<Vec<u64>> {
        const STEP: f32 = 16.;
        let slide = self.slide(index).context("slide index out of range")?;
        let covers = |by: f32| {
            elements.iter().any(|new| {
                slide.elements.iter().any(|old| {
                    (old.bounds.x - new.bounds.x - by).abs() < 0.5
                        && (old.bounds.y - new.bounds.y - by).abs() < 0.5
                        && (old.bounds.w - new.bounds.w).abs() < 0.5
                        && (old.bounds.h - new.bounds.h).abs() < 0.5
                })
            })
        };
        let mut by = 0.;
        while by < STEP * 40. && covers(by) {
            by += STEP;
        }
        // From a larger slide, they may lie outside of this one.
        let (mut dx, mut dy) = (by, by);
        if let Some(b) = frame_of(&elements) {
            if b.x + dx > self.width - STEP || b.x + b.w + dx < STEP {
                dx = (self.width - b.w) / 2. - b.x;
            }
            if b.y + dy > self.height - STEP || b.y + b.h + dy < STEP {
                dy = (self.height - b.h) / 2. - b.y;
            }
        }
        self.together(|s| s.place_elements(index, elements, dx, dy))
    }

    fn place_elements(
        &mut self,
        index: usize,
        mut elements: Vec<SlideElement>,
        dx: f32,
        dy: f32,
    ) -> Result<Vec<u64>> {
        self.renew_groups(&mut elements);
        let mut ids = vec![];
        for el in elements {
            let b = el.bounds;
            let bounds = Box2::new(b.x + dx, b.y + dy, b.w, b.h);
            ids.push(self.add(index, SlideElement { bounds, ..el })?);
        }
        Ok(ids)
    }
}
