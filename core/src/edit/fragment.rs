// SPDX-License-Identifier: MPL-2.0
//! Objects and slides on the clipboard. They travel as a small presentation
//! inside of HTML, so another window reads them with the same checks as a
//! file, and other apps get the text.
use super::{arrange::frame_of, *};
use crate::{
    keep::{Lost, Places},
    lists::{html_of, text_of},
    loss::{Found, LossKind},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use std::hash::{BuildHasher as _, RandomState};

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
/// What does not come along, as "0-10,2-4": the place of the slide, and the
/// number of the kind.
const MISSED: &str = "data-shara2e7-missed=\"";
/// What was copied, as it is in this session. The clipboard has a copy for
/// other windows, which leaves behind what belongs to the presentation.
pub(super) struct Clip {
    hasher: RandomState,
    mark: u64,
    slides: Vec<EditableSlide>,
    groups: Groups,
    missed: Missed,
}

/// What did not come along, by the place of the slide.
type Missed = Vec<(usize, LossKind)>;

fn missed_of(lost: &[Lost]) -> Missed {
    let lost = lost
        .iter()
        .filter_map(|lost| Some((lost.slide?, lost.kind)));
    lost.collect()
}

fn read_missed(tag: &str) -> Missed {
    let Some((_, list)) = tag.split_once(MISSED) else {
        return vec![];
    };
    let list = list.split('"').next().unwrap_or("");
    list.split(',')
        .filter_map(|item| {
            let (slide, kind) = item.split_once('-')?;
            Some((slide.parse().ok()?, LossKind::from_code(kind.parse().ok()?)))
        })
        .collect()
}

/// What an object can leave behind when it goes to another slide.
fn left_behind(kind: LossKind) -> bool {
    use LossKind::{Animations, Lists, TableStyles, TextAnimations, TextEffects};
    matches!(
        kind,
        Animations | TextAnimations | TableStyles | Lists | TextEffects
    )
}

/// What other apps get: as HTML, and as text.
fn texts(slide: &EditableSlide) -> Vec<(String, String)> {
    let mut lines = vec![];
    let both = |lines: &[TextParagraph]| (html_of(lines), text_of(lines));
    let plain = |rtl: bool, text: String| {
        let line = TextParagraph::plain(text, 18., rtl);
        (!line.plain_text().trim().is_empty()).then(|| both(&[line]))
    };
    for el in &slide.elements {
        match &el.kind {
            ElementKind::Shape { paragraphs, .. } => {
                let mut some = paragraphs.clone();
                some.retain(|line| !line.plain_text().trim().is_empty());
                if !some.is_empty() {
                    lines.push(both(&some));
                }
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
                    lines.extend(plain(*rtl, cells.join("\t")));
                }
            }
            ElementKind::Image { alt: name, .. }
            | ElementKind::Kept {
                name,
                hidden: false,
                ..
            } => lines.extend(plain(false, name.clone())),
            ElementKind::Chart(c) => lines.extend(plain(c.rtl, c.summary(c.rtl))),
            ElementKind::SmartArt(art) => {
                for node in art.nodes() {
                    lines.extend(plain(art.rtl, node.text.clone()));
                }
            }
            ElementKind::Kept { .. } => {}
        }
    }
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

/// The theme of the slide a new text comes to.
pub(super) fn theme_behind(slide: &EditableSlide) -> Option<crate::paint::Theme> {
    if let Some(layout) = slide.layout.get() {
        let read = || crate::ppt::theme_of_layout(layout.deck.parts()?, &layout.path).ok();
        return layout.theme.get(read);
    }
    let origin = slide.origin.get()?;
    let read = || crate::ppt::theme_of(origin.deck.parts()?, &origin.path).ok();
    origin.theme.get(read)
}

/// The theme of a presentation that is made here.
const OWN_COLORS: [[u8; 4]; 10] = [
    [0xff, 0xff, 0xff, 255],
    [0x1c, 0x20, 0x26, 255],
    [0xf1, 0xf5, 0xf9, 255],
    [0x33, 0x41, 0x55, 255],
    [0x25, 0x63, 0xeb, 255],
    [0x05, 0x96, 0x69, 255],
    [0xd9, 0x77, 0x06, 255],
    [0xdc, 0x26, 0x26, 255],
    [0x7c, 0x3a, 0xed, 255],
    [0x08, 0x91, 0xb2, 255],
];

impl DeckSession {
    /// The colours of the theme of a slide, as PowerPoint shows them: two for
    /// backgrounds, each followed by one for text, and six others.
    pub fn theme_colors(&self, index: usize) -> [[u8; 4]; 10] {
        let Some(theme) = self.slide(index).and_then(theme_behind) else {
            return self
                .theme
                .as_ref()
                .and_then(super::themes::Scheme::colors)
                .unwrap_or(OWN_COLORS);
        };
        [
            "bg1", "tx1", "bg2", "tx2", "accent1", "accent2", "accent3", "accent4", "accent5",
            "accent6",
        ]
        .map(|name| theme.scheme(name))
    }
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
                .map(|run| ((run.color, run.font.clone()), run.text.chars().count()))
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
        let (ink, font) = text.unwrap_or((ink_on(slide.background), TextFont::default()));
        let font = match theme_behind(slide) {
            Some(theme) => font.without_those_of(&theme),
            None => font,
        };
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
                run.font = self.font.clone();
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
                ElementKind::Chart(_)
                | ElementKind::SmartArt(_)
                | ElementKind::Image { .. }
                | ElementKind::Kept { .. } => {}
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
        for (tags, line) in slides.iter().flat_map(texts) {
            html.push_str(&tags);
            text.push_str(&line);
            text.push('\n');
        }
        deck.slides = slides.clone();
        deck.origin = self.origin.clone();
        deck.guides = self.guides.clone();
        deck.group_origins = self.group_origins.clone();
        let (package, lost) = crate::write::write_fragment(&deck, &crate::keep::places(self))?;
        let value = format!("{kind}:{}", STANDARD.encode(package));
        let mut missed = missed_of(&lost);
        for (i, slide) in slides.iter().enumerate() {
            missed.extend(slide.missed.iter().map(|(kind, _)| (i, *kind)));
        }
        // Here, what a save loses is known by the slide of the opened file.
        let mut told = missed.clone();
        let whole = kind == "slides";
        for (i, slide) in slides.iter().enumerate() {
            let opened = |(_, from): &&Found| from.is_some() && *from == slide.opened;
            // Which of its objects these are about is not known.
            let losses = self.losses.iter().filter(opened);
            let losses = losses.filter(|(kind, _)| whole || !left_behind(*kind));
            told.extend(losses.map(|(kind, _)| (i, *kind)));
        }
        told.sort_unstable();
        told.dedup();
        let told: Vec<_> = told
            .into_iter()
            .map(|(slide, kind)| format!("{slide}-{}", kind.code()))
            .collect();
        let told = if told.is_empty() {
            String::new()
        } else {
            format!(r#" {MISSED}{}""#, told.join(","))
        };
        text.truncate(text.trim_end().len());
        let html = format!(r#"<div {MARK}{value}"{told}>{html}</div>"#);
        let hasher = RandomState::new();
        let clip = Clip {
            mark: hasher.hash_one(&value),
            hasher,
            slides,
            groups: self.group_origins.clone(),
            missed,
        };
        *self.clip.lock().unwrap_or_else(|e| e.into_inner()) = Some(clip);
        Ok(Copied { html, text })
    }

    /// Copy objects of a slide, with their groups.
    pub fn copy_elements(&self, index: usize, ids: &[u64]) -> Result<Copied> {
        let slide = self.slide(index).context("slide index out of range")?;
        ensure!(!ids.is_empty(), "nothing chosen");
        let copy = EditableSlide {
            title_layout: false,
            layout_rtl: None,
            skip_title: false,
            motion: Default::default(),
            recording: None,
            advance_ms: None,
            fade: false,
            id: 0,
            opened: None,
            hidden: false,
            background: slide.background,
            background_fill: None,
            inherits_background: false,
            hide_master_graphics: false,
            notes: String::new(),
            comments: None,
            formatted_notes: None,
            elements: slide.lift(ids),
            // Titles and lists take their place and look from the slide.
            origin: slide.origin.clone(),
            layout: slide.layout.clone(),
            missed: vec![],
            moved: false,
            paint_order: Default::default(),
        };
        self.carry(vec![copy], "objects")
    }

    /// Copy whole slides, with their notes.
    pub fn copy_slides(&self, slides: &[usize]) -> Result<Copied> {
        ensure!(!slides.is_empty(), "nothing chosen");
        let copies = slides
            .iter()
            .map(|i| self.slide(*i).cloned().context("slide index out of range"))
            .collect::<Result<Vec<_>>>()?;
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
        let end = value.find('"').context("damaged clipboard")?;
        let (value, tag) = value.split_at(end);
        let tag = tag.split('>').next().unwrap_or("");
        let (kind, package) = value.split_once(':').context("damaged clipboard")?;
        let objects = kind == "objects";
        let own = self.own_clip(value);
        if let Some((mut slides, groups, _)) = own.clone()
            && self.fits(&slides, index, design, objects)
        {
            if objects && design == Design::Keep {
                let same = self.same_look(&slides[0], index);
                for el in &mut slides[0].elements {
                    el.keep_look |= !same;
                }
            }
            return self.arrive(index, kind, slides, &groups, (0., 0.), true);
        }
        let bytes = STANDARD.decode(package).context("damaged clipboard")?;
        let deck = crate::open_beside(&bytes, self.origin.as_ref())?;
        let (mut source, _) = Self::import(&deck, |_| bail!("not an editable slide"))?;
        let by = (
            (self.width - source.width) / 2.,
            (self.height - source.height) / 2.,
        );
        let (own, mut missed) = match own {
            Some((slides, _, missed)) => (Some(slides), missed),
            None => (None, read_missed(tag)),
        };
        match design {
            Design::Keep => self.keep_design(&mut source.slides, index)?,
            Design::Target => {
                let (dressed, lost) = self.take_design(source, index, objects)?;
                source = dressed;
                missed.extend(missed_of(&lost));
            }
        }
        if objects {
            // Comments and the rest of the slide were not copied with them.
            missed.retain(|(_, kind)| {
                matches!(kind, LossKind::Links | LossKind::Fields) || left_behind(*kind)
            });
        }
        missed.extend(self.replaced(own.as_deref().filter(|_| !objects).unwrap_or(&[])));
        missed.sort_unstable();
        missed.dedup();
        for (i, kind) in missed {
            let number = self.alloc_id();
            if let Some(slide) = source.slides.get_mut(i) {
                slide.missed.push((kind, number));
            }
        }
        // Their numbers are those of the copy.
        for (i, slide) in source.slides.iter_mut().enumerate() {
            slide.opened = own.as_ref().and_then(|own| own.get(i)?.opened);
        }
        self.share_pictures(&mut source.slides);
        self.arrive(index, kind, source.slides, &source.group_origins, by, false)
    }

    /// The slides and objects behind some copied HTML, when it is from here.
    fn own_clip(&self, value: &str) -> Option<(Vec<EditableSlide>, Groups, Missed)> {
        let clip = self.clip.lock().unwrap_or_else(|e| e.into_inner());
        let clip = clip.as_ref()?;
        (clip.hasher.hash_one(value) == clip.mark).then(|| {
            (
                clip.slides.clone(),
                clip.groups.clone(),
                clip.missed.clone(),
            )
        })
    }

    /// Whether what was copied here already has the design it is to have.
    fn fits(&self, slides: &[EditableSlide], index: usize, design: Design, objects: bool) -> bool {
        let here = self.slides[index].layout.get();
        design == Design::Keep
            || slides.iter().all(|slide| {
                let (Some(from), Some(to)) = (slide.layout.get(), here) else {
                    return false;
                };
                // This app writes colours out, so its slides are dressed.
                !crate::keep::generated(from)
                    && !crate::keep::generated(to)
                    && if objects {
                        self.same_look(slide, index)
                    } else {
                        crate::keep::same_master(from, to)
                    }
            })
    }

    /// What led to slides that were cut, and does not lead to the ones that
    /// come in their place in another design.
    fn replaced(&self, slides: &[EditableSlide]) -> Missed {
        let here: Places = crate::keep::places(self);
        let base = self.origin.as_ref().map(crate::Deck::key);
        let slides = slides.iter().enumerate();
        slides
            .filter_map(|(i, slide)| Some((i, slide.origin.get()?)))
            .filter(|(_, o)| base == Some(o.deck.key()))
            .filter(|(_, o)| !here.contains(&(o.deck.key(), o.path.clone())))
            .flat_map(|(i, o)| {
                let kinds = crate::keep::leading_to(self, &o.path);
                kinds.into_iter().map(move |kind| (i, kind))
            })
            .collect()
    }

    pub(super) fn arrive(
        &mut self,
        index: usize,
        kind: &str,
        mut slides: Vec<EditableSlide>,
        groups: &Groups,
        (dx, dy): (f32, f32),
        same_deck: bool,
    ) -> Result<Arrived> {
        match kind {
            "objects" => {
                let EditableSlide {
                    mut elements,
                    missed,
                    ..
                } = slides.swap_remove(0);
                ensure!(!elements.is_empty(), "nothing to paste");
                self.renumber(&mut elements, groups);
                self.together(|s| {
                    let ids = s.insert_elements(index, elements)?;
                    s.slides[index].missed.extend(missed);
                    Ok(Arrived::Objects(ids))
                })
            }
            "slides" => {
                let count = slides.len();
                for slide in &mut slides {
                    self.renumber(&mut slide.elements, groups);
                }
                self.together(|s| {
                    let mut targets = HashMap::new();
                    for (i, slide) in slides.into_iter().enumerate() {
                        let at = s.add_slide(Some(index + i), SlideLayoutKind::Blank, false)?;
                        // Only the original in-memory clip can reclaim a cut
                        // slide's identity. A second paste remains a new copy.
                        if same_deck && !s.slides.iter().any(|live| live.id == slide.id) {
                            s.slides[at].id = slide.id;
                        }
                        if let Some(Background::Picture { bytes, .. }) = &slide.background_fill {
                            ensure!(s.picture_fits(bytes), "media limit");
                        }
                        targets.insert(slide.id, s.slides[at].id);
                        s.slides[at].background = slide.background;
                        s.slides[at].background_fill = slide.background_fill;
                        s.slides[at].inherits_background = slide.inherits_background;
                        s.slides[at].hide_master_graphics = slide.hide_master_graphics;
                        s.set_slide_notes(at, slide.notes)?;
                        s.slides[at].formatted_notes = slide.formatted_notes;
                        if same_deck {
                            s.slides[at].comments = slide.comments;
                        }
                        s.set_slide_hidden(at, slide.hidden)?;
                        s.slides[at].layout_rtl = slide.layout_rtl;
                        s.slides[at].title_layout = slide.title_layout;
                        s.slides[at].skip_title = slide.skip_title;
                        s.slides[at].fade = slide.fade;
                        s.slides[at].advance_ms = slide.advance_ms;
                        s.slides[at].recording = slide.recording;
                        ensure!(s.media_fits(), "media limit");
                        s.slides[at].opened = slide.opened;
                        s.slides[at].missed = slide.missed;
                        s.slides[at].moved = true;
                        s.slides[at].origin = slide.origin;
                        s.slides[at].layout = slide.layout;
                        let old_ids: Vec<_> = slide.elements.iter().map(|el| el.id).collect();
                        let placed = s.place_elements(at, slide.elements, dx, dy)?;
                        let ids: HashMap<_, _> = old_ids.into_iter().zip(placed).collect();
                        if same_deck && s.slides[at].id == slide.id {
                            s.slides[at].paint_order =
                                arrange::renamed(&slide.paint_order, |id| ids.get(&id).copied());
                        }
                        let mut motion = slide.motion;
                        motion.remap(&ids);
                        s.slides[at].motion = motion;
                    }
                    for slide in &mut s.slides[index + 1..index + 1 + count] {
                        slide.motion.zooms.retain_mut(|z| {
                            if let Some(id) = targets.get(&z.destination) {
                                z.destination = *id;
                                true
                            } else {
                                same_deck
                            }
                        });
                    }
                    let remap = |link: &mut Option<Hyperlink>| {
                        if let Some(Hyperlink::Slide(id)) = link {
                            if let Some(new) = targets.get(id) {
                                *id = *new;
                            } else if !same_deck {
                                *link = Some(Hyperlink::Removed);
                            }
                        }
                    };
                    for el in s.slides[index + 1..index + 1 + count]
                        .iter_mut()
                        .flat_map(|s| &mut s.elements)
                    {
                        remap(&mut el.hyperlink);
                        if let ElementKind::Shape { paragraphs, .. } = &mut el.kind {
                            for run in paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
                                remap(&mut run.hyperlink);
                            }
                        }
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

    /// Whether the objects of a slide look the same on slide `index`.
    fn same_look(&self, slide: &EditableSlide, index: usize) -> bool {
        match (slide.layout.get(), self.slides[index].layout.get()) {
            (Some(from), Some(to)) => {
                crate::keep::same_design((&from.deck, &from.path), (&to.deck, &to.path))
            }
            (Some(from), None) => crate::keep::generated(from),
            (None, _) => true,
        }
    }

    fn keep_design(&self, slides: &mut [EditableSlide], index: usize) -> Result<()> {
        for slide in &mut *slides {
            let same = self.same_look(slide, index);
            for el in &mut slide.elements {
                el.keep_look = !same;
            }
        }
        self.share_layouts(slides)
    }

    /// Put slides or objects into the design of slide `index`: they are read
    /// again as they look there. Also tells what does not come along.
    fn take_design(
        &self,
        mut source: Self,
        index: usize,
        objects: bool,
    ) -> Result<(Self, Vec<Lost>)> {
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
        let (parts, lost) = crate::keep::build(&source, &Places::new())?;
        let deck = crate::from_parts(parts)?;
        let (mut source, _) = Self::import(&deck, |_| bail!("not an editable slide"))?;
        if by_hand {
            let look = Look::of(self, index);
            for slide in &mut source.slides {
                look.dress(&mut slide.elements);
                slide.background = look.background;
                slide.inherits_background = false;
                slide.background_fill = None;
            }
        }
        self.share_layouts(&mut source.slides)?;
        Ok((source, lost))
    }

    /// Pictures the deck already has are not stored twice.
    fn share_pictures(&self, slides: &mut [EditableSlide]) {
        let known = self
            .slides
            .iter()
            .flat_map(slide_pictures)
            .cloned()
            .collect::<Vec<_>>();
        for slide in &mut *slides {
            if let Some(Background::Picture { bytes, .. }) = &mut slide.background_fill
                && let Some(same) = known.iter().find(|old| **old == *bytes)
            {
                *bytes = same.clone();
            }
        }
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
        mut elements: Vec<SlideElement>,
    ) -> Result<Vec<u64>> {
        // Only an entire slide carries its placeholder roles. A copied
        // object must not introduce a second title on the destination.
        for el in &mut elements {
            el.binding = None;
            el.starter = None;
            el.title = false;
        }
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
        let old_ids: Vec<_> = elements.iter().map(|el| el.id).collect();
        self.renew_groups(&mut elements);
        // Older ones stay older: that tells the one of the file from a copy.
        let mut by_age: Vec<usize> = (0..elements.len()).collect();
        by_age.sort_by_key(|i| elements[*i].id);
        let mut ids = vec![];
        for el in elements {
            let b = el.bounds;
            let bounds = Box2::new(b.x + dx, b.y + dy, b.w, b.h);
            ids.push(self.add(index, SlideElement { bounds, ..el })?);
        }
        let mut placed = ids.clone();
        for (i, id) in by_age.into_iter().zip(ids) {
            placed[i] = id;
        }
        let elements = &mut self.slides[index].elements;
        let first = elements.len() - placed.len();
        for (el, id) in elements[first..].iter_mut().zip(&placed) {
            el.id = *id;
        }
        ready::remap(
            &mut elements[first..],
            &old_ids.into_iter().zip(placed.iter().copied()).collect(),
        );
        self.slides[index].fit_paint_order();
        self.refresh_fields();
        Ok(placed)
    }
}
