// SPDX-License-Identifier: MPL-2.0
//! Bounded presentation import. All geometry is in CSS pixels.
use anyhow::{Context, Result, ensure};
pub use nosos_text::{FontRegistry, register_alexandria};
pub use rosoom_core::*;
use roxmltree::{Document as Xml, Node};
use std::{
    collections::{HashMap, HashSet},
    io::{Cursor, Read},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};
pub mod chart;
#[doc(hidden)]
pub mod diagnostics;
pub mod diagram;
pub mod edit;
mod equation;
pub mod find;
mod fonts;
#[cfg(not(target_arch = "wasm32"))]
pub mod hub;
mod keep;
pub use keep::media::{PlaybackMedia, Sound};
mod line_ends;
mod lists;
pub mod loss;
pub mod markdown;
mod motion;
#[cfg(not(target_arch = "wasm32"))]
pub mod new_name;
mod odp;
mod paint;
mod paragraph;
mod ppt;
pub mod proofing;
#[cfg(not(target_arch = "wasm32"))]
pub mod protection;
mod ready_shapes;
pub mod recovery;
mod spacing;
pub mod text_frame;
mod typography;
pub mod write;
#[doc(hidden)]
pub mod writing;
pub use fonts::font_names;
#[cfg(not(target_arch = "wasm32"))]
pub use fonts::{
    fonts_are_read, use_fonts_of, use_installed_fonts, wait_for_fonts, when_fonts_are_read,
};
pub use line_ends::is_line_end;
pub use markdown::{open_markdown_deck, write_markdown_deck};
pub use nosos_text::Glyph;
pub use typography::{
    Paragraph, PlainLine, ShapedLine, TextLine, TextRun, outline_key, plain_lines,
};

/// Presentation container format detected on import or selected for saving.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeckFormat {
    Pptx,
    Ppt,
    Ppsx,
    Potx,
    Pptm,
    Odp,
    Otp,
    Fodp,
    Markdown,
}

impl DeckFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Pptx => "pptx",
            Self::Ppt => "ppt",
            Self::Ppsx => "ppsx",
            Self::Potx => "potx",
            Self::Pptm => "pptm",
            Self::Odp => "odp",
            Self::Otp => "otp",
            Self::Fodp => "fodp",
            Self::Markdown => "md",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Self> {
        match ext
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase()
            .as_str()
        {
            "pptx" => Some(Self::Pptx),
            "ppt" => Some(Self::Ppt),
            "ppsx" => Some(Self::Ppsx),
            "potx" => Some(Self::Potx),
            "pptm" => Some(Self::Pptm),
            "odp" => Some(Self::Odp),
            "otp" => Some(Self::Otp),
            "fodp" => Some(Self::Fodp),
            "md" | "markdown" => Some(Self::Markdown),
            _ => None,
        }
    }

    pub fn is_opendocument(self) -> bool {
        matches!(self, Self::Odp | Self::Otp | Self::Fodp)
    }

    pub fn is_template(self) -> bool {
        matches!(self, Self::Potx | Self::Otp)
    }
}

#[derive(Clone)]
pub struct Deck {
    pub external: Vec<String>,
    inner: Arc<DeckInner>,
}

impl Default for Deck {
    fn default() -> Self {
        Self::from_slides(vec![])
    }
}

impl std::fmt::Debug for Deck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Deck")
            .field("len", &self.len())
            .field("external", &self.external)
            .field("any_truncated", &self.any_truncated())
            .finish()
    }
}

struct DeckInner {
    format: Option<DeckFormat>,
    hidden: Vec<bool>,
    initially_truncated: bool,
    any_truncated: AtomicBool,
    source: DeckSource,
    cache: Mutex<DeckCache>,
}

enum DeckSource {
    Static(Vec<Arc<Slide>>),
    Pptx(ppt::PptxSource),
    Odp(odp::OdpSource),
    Markdown(markdown::MarkdownSource),
}

struct SlideCache {
    entries: HashMap<String, (u64, usize, Arc<Slide>)>,
    bytes: usize,
    tick: u64,
    max_entries: usize,
    max_bytes: usize,
}

impl Default for SlideCache {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            bytes: 0,
            tick: 0,
            max_entries: 16,
            max_bytes: 64 * MIB,
        }
    }
}

impl SlideCache {
    fn get(&mut self, key: &str) -> Option<Arc<Slide>> {
        let entry = self.entries.get_mut(key)?;
        self.tick = self.tick.wrapping_add(1);
        entry.0 = self.tick;
        Some(entry.2.clone())
    }
    fn insert(&mut self, key: String, slide: Arc<Slide>) {
        let cost = Budget::cost(&slide);
        if let Some((_, old_cost, _)) = self.entries.remove(&key) {
            self.bytes = self.bytes.saturating_sub(old_cost);
        }
        if cost > self.max_bytes {
            return;
        }
        while !self.entries.is_empty()
            && (self.entries.len() >= self.max_entries || self.bytes + cost > self.max_bytes)
        {
            if let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (t, _, _))| *t)
                .map(|(k, _)| k.clone())
            {
                if let Some((_, old_cost, _)) = self.entries.remove(&oldest) {
                    self.bytes = self.bytes.saturating_sub(old_cost);
                }
            } else {
                break;
            }
        }
        self.tick = self.tick.wrapping_add(1);
        self.bytes += cost;
        self.entries.insert(key, (self.tick, cost, slide));
    }
}

type ArtworkKey = (String, String, Vec<(String, String)>, usize);

struct BoundedMap<K, V> {
    entries: HashMap<K, (u64, V)>,
    tick: u64,
    cap: usize,
}

impl<K: Eq + std::hash::Hash + Clone, V: Clone> BoundedMap<K, V> {
    fn new(cap: usize) -> Self {
        Self {
            entries: HashMap::new(),
            tick: 0,
            cap,
        }
    }
    fn get(&mut self, key: &K) -> Option<V> {
        let entry = self.entries.get_mut(key)?;
        self.tick = self.tick.wrapping_add(1);
        entry.0 = self.tick;
        Some(entry.1.clone())
    }
    fn insert(&mut self, key: K, value: V) {
        if self.entries.len() >= self.cap
            && !self.entries.contains_key(&key)
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (t, _))| *t)
                .map(|(k, _)| k.clone())
        {
            self.entries.remove(&oldest);
        }
        self.tick = self.tick.wrapping_add(1);
        self.entries.insert(key, (self.tick, value));
    }
}

struct DeckCache {
    pictures: paint::Pictures,
    slides: SlideCache,
    ppt_artwork: BoundedMap<ArtworkKey, Arc<Slide>>,
    odp_masters: BoundedMap<String, Arc<Slide>>,
    themes: HashMap<String, paint::Theme>,
    failed_parts: HashSet<String>,
    /// Drawn with the fonts of this computer.
    installed: bool,
}

impl DeckCache {
    /// Slides drawn before the fonts of this computer were read are drawn
    /// again.
    fn look_at_fonts(&mut self) {
        let installed = fonts::installed_fonts();
        if self.installed != installed {
            self.installed = installed;
            self.slides = SlideCache::default();
            self.ppt_artwork.entries.clear();
            self.odp_masters.entries.clear();
        }
    }
}

impl Default for DeckCache {
    fn default() -> Self {
        Self {
            pictures: paint::Pictures::default(),
            slides: SlideCache::default(),
            ppt_artwork: BoundedMap::new(64),
            odp_masters: BoundedMap::new(64),
            themes: HashMap::new(),
            failed_parts: HashSet::new(),
            installed: false,
        }
    }
}

impl Deck {
    pub fn from_slides(slides: Vec<Slide>) -> Self {
        let hidden = slides.iter().map(|s| s.hidden).collect();
        let any_truncated = slides.iter().any(|s| s.truncated);
        let static_slides = slides.into_iter().map(Arc::new).collect();
        Self {
            external: vec![],
            inner: Arc::new(DeckInner {
                format: None,
                hidden,
                initially_truncated: any_truncated,
                any_truncated: AtomicBool::new(any_truncated),
                source: DeckSource::Static(static_slides),
                cache: Mutex::new(DeckCache::default()),
            }),
        }
    }

    fn from_source(
        external: Vec<String>,
        hidden: Vec<bool>,
        any_truncated: bool,
        failed_parts: HashSet<String>,
        source: DeckSource,
        format: Option<DeckFormat>,
    ) -> Self {
        let cache = DeckCache {
            failed_parts,
            ..Default::default()
        };
        Self {
            external,
            inner: Arc::new(DeckInner {
                format,
                hidden,
                initially_truncated: any_truncated,
                any_truncated: AtomicBool::new(any_truncated),
                source,
                cache: Mutex::new(cache),
            }),
        }
    }

    /// Source presentation format detected when this deck was opened.
    pub fn source_format(&self) -> Option<DeckFormat> {
        self.inner.format
    }

    pub(crate) fn set_source_format(&mut self, format: DeckFormat) {
        if let Some(inner) = Arc::get_mut(&mut self.inner) {
            inner.format = Some(format);
        }
    }

    /// The parts of a PowerPoint file.
    pub(crate) fn parts(&self) -> Option<&Parts> {
        match &self.inner.source {
            DeckSource::Pptx(source) => Some(source.parts()),
            _ => None,
        }
    }

    /// The same for all handles to one opened presentation.
    pub(crate) fn key(&self) -> usize {
        Arc::as_ptr(&self.inner) as usize
    }

    pub fn len(&self) -> usize {
        self.inner.hidden.len()
    }

    pub fn is_empty(&self) -> bool {
        self.inner.hidden.is_empty()
    }

    pub fn is_hidden(&self, index: usize) -> bool {
        self.inner.hidden.get(index).copied().unwrap_or(false)
    }

    pub fn any_truncated(&self) -> bool {
        self.inner.any_truncated.load(Ordering::Relaxed)
    }

    /// Call after registering fonts with [`FontRegistry`]. Imported slides and
    /// master artwork retain glyph outlines, so fetch the slides again after
    /// resetting. Previously returned slides and static decks are unchanged.
    pub fn reset_font_cache(&self) {
        if let DeckSource::Markdown(src) = &self.inner.source {
            src.rendered.reset_font_cache();
        }
        let mut cache = self.inner.cache.lock().unwrap_or_else(|p| p.into_inner());
        cache.slides = SlideCache::default();
        cache.ppt_artwork.entries.clear();
        cache.odp_masters.entries.clear();
        self.inner
            .any_truncated
            .store(self.inner.initially_truncated, Ordering::Relaxed);
    }

    /// Return a slide if it is already loaded in the cache without importing it.
    pub fn cached_slide(&self, index: usize) -> Option<Arc<Slide>> {
        match &self.inner.source {
            DeckSource::Static(slides) => slides.get(index).cloned(),
            DeckSource::Markdown(src) => src.rendered.cached_slide(index),
            DeckSource::Pptx(src) => {
                let key = src.cache_key(index)?;
                let mut cache = self.inner.cache.lock().unwrap_or_else(|p| p.into_inner());
                cache.look_at_fonts();
                cache.slides.get(&key)
            }
            DeckSource::Odp(src) => {
                if index >= src.slide_count {
                    return None;
                }
                let mut cache = self.inner.cache.lock().unwrap_or_else(|p| p.into_inner());
                cache.look_at_fonts();
                cache.slides.get(&index.to_string())
            }
        }
    }

    /// Re-evaluate PowerPoint fields at print time, including on moved slides.
    /// Keep the screen cache separate, since it uses the original position.
    pub fn slide_for_print(&self, index: usize, position: usize) -> Option<Arc<Slide>> {
        if let DeckSource::Markdown(src) = &self.inner.source {
            return src.rendered.slide_for_print(index, position);
        }
        let DeckSource::Pptx(src) = &self.inner.source else {
            return self.slide(index);
        };
        src.slides.get(index)?;
        let mut cache = self.inner.cache.lock().unwrap_or_else(|p| p.into_inner());
        cache.look_at_fonts();
        Some(Arc::new(src.build_slide(index, position, &mut cache)))
    }

    /// Lazily import (or fetch from LRU cache) a single slide using a fresh per-slide budget.
    pub fn slide(&self, index: usize) -> Option<Arc<Slide>> {
        if index >= self.len() {
            return None;
        }
        let mut cache = self.inner.cache.lock().unwrap_or_else(|p| p.into_inner());
        cache.look_at_fonts();
        let slide = match &self.inner.source {
            DeckSource::Static(slides) => return slides.get(index).cloned(),
            DeckSource::Markdown(src) => {
                drop(cache);
                let slide = src.rendered.slide(index)?;
                if slide.truncated {
                    self.inner.any_truncated.store(true, Ordering::Relaxed);
                }
                return Some(slide);
            }
            DeckSource::Pptx(src) => {
                let key = src.cache_key(index)?;
                if let Some(hit) = cache.slides.get(&key) {
                    return Some(hit);
                }
                let built = Arc::new(src.build_slide(index, index, &mut cache));
                cache.slides.insert(key, built.clone());
                built
            }
            DeckSource::Odp(src) => {
                let key = index.to_string();
                if let Some(hit) = cache.slides.get(&key) {
                    return Some(hit);
                }
                let built = Arc::new(src.build_slide(index, &mut cache));
                cache.slides.insert(key, built.clone());
                built
            }
        };
        if slide.truncated {
            self.inner.any_truncated.store(true, Ordering::Relaxed);
        }
        Some(slide)
    }
}

#[derive(Debug, Clone)]
pub struct Slide {
    pub page: Page,
    /// Points on the centre lines of translucent arrows, keyed by the
    /// outline of the combined fill. Coordinates are local to the shape.
    #[doc(hidden)]
    pub line_samples: HashMap<u64, Vec<(f32, f32)>>,
    #[doc(hidden)]
    pub shape_items: Vec<motion::ShapeItems>,
    pub notes: String,
    pub annotations: Vec<edit::Comment>,
    /// The languages of the notes, each with where it ends.
    #[doc(hidden)]
    pub languages: Vec<(usize, edit::Proofing)>,
    pub hidden: bool,
    pub paragraphs: Vec<Paragraph>,
    /// The text behind the outlines on the page.
    pub runs: Vec<TextRun>,
    pub jumps: Vec<(Box2, usize)>,
    /// An embedded object had no usable preview to draw.
    pub skipped_object: bool,
    pub truncated: bool,
    /// The lines of the paragraphs, as they were drawn.
    #[doc(hidden)]
    pub lines: Vec<typography::TextLine>,
}
impl Slide {
    fn new(w: f32, h: f32, hidden: bool) -> Result<Self> {
        ensure!(
            (1.0..=32768.).contains(&w) && (1.0..=32768.).contains(&h),
            "invalid slide size"
        );
        Ok(Self {
            shape_items: vec![],
            line_samples: Default::default(),
            page: Page::new("", w, h),
            hidden,
            notes: String::new(),
            annotations: vec![],
            languages: vec![],
            paragraphs: vec![],
            runs: vec![],
            jumps: vec![],
            lines: vec![],
            skipped_object: false,
            truncated: false,
        })
    }
    fn append_layer(&mut self, layer: &Slide) {
        self.line_samples.extend(layer.line_samples.clone());
        self.page.items.extend_from_slice(&layer.page.items);
        self.page.links.extend_from_slice(&layer.page.links);
        let first = self.paragraphs.len();
        self.lines
            .extend(layer.lines.iter().cloned().map(|mut line| {
                line.paragraph += first;
                line
            }));
        self.paragraphs.extend_from_slice(&layer.paragraphs);
        self.runs.extend_from_slice(&layer.runs);
        self.jumps.extend_from_slice(&layer.jumps);
        self.truncated |= layer.truncated;
    }
    fn canvas(&self) -> Box2 {
        Box2::new(0., 0., self.page.width, self.page.height)
    }
    /// About how many bytes of memory the slide takes, with its pictures.
    pub fn weight(&self) -> usize {
        fn pictures(items: &[Item]) -> usize {
            let of = |item: &Item| match item {
                Item::Shape(shape) => match &shape.fill {
                    Some(Fill::Image { rgba, .. }) => rgba.len(),
                    _ => 0,
                },
                Item::Group { items, .. } => pictures(items),
                _ => 0,
            };
            items.iter().map(of).sum()
        }
        Budget::cost(self) + pictures(&self.page.items)
    }
}
const MIB: usize = 1024 * 1024;
/// What a file may hold besides its sounds and videos.
pub const MAX_PLAIN_INPUT: usize = 32 * MIB;
/// What a file may be. Only clips can take more than [`MAX_PLAIN_INPUT`].
pub const MAX_INPUT: usize = MAX_PLAIN_INPUT + edit::MAX_DECK_MEDIA_BYTES;
pub const MAX_SLIDE_POINTS: usize = 16_384;
type Parts = HashMap<String, Arc<[u8]>>;

struct Budget<'a> {
    pictures: &'a mut paint::Pictures,
    dropped_picture: bool,
    work: usize,
    pixels: usize,
    glyphs: usize,
    points: usize,
    /// What drawing the dashes of its lines can cost.
    dashes: f32,
    /// How large the boxes around its lines that are seen through can be.
    glass: f32,
    line_samples: HashMap<u64, Vec<(f32, f32)>>,
    /// Where the object that is read now comes on the slide.
    placed: Transform,
}
impl<'a> Budget<'a> {
    fn for_slide(pictures: &'a mut paint::Pictures) -> Self {
        Self {
            pictures,
            dropped_picture: false,
            work: 32 * MIB,
            pixels: 32 * MIB,
            glyphs: 32_768,
            points: MAX_SLIDE_POINTS,
            dashes: 0.,
            glass: 0.,
            line_samples: HashMap::new(),
            placed: Transform::identity(),
        }
    }
    /// Lines are on a slide of this size. However small it is, its picture can
    /// be as large as that of any other.
    fn for_lines(&mut self, width: f32, height: f32) {
        self.dashes = line_ends::dash_work(width.max(height));
        self.glass = line_ends::GLASS * width * height;
    }
    fn for_open(pictures: &'a mut paint::Pictures) -> Self {
        Self {
            pictures,
            dropped_picture: false,
            work: 128 * MIB,
            pixels: 0,
            glyphs: 0,
            points: 0,
            dashes: 0.,
            glass: 0.,
            line_samples: HashMap::new(),
            placed: Transform::identity(),
        }
    }
    // Estimate memory weight of a retained slide display list.
    fn cost(s: &Slide) -> usize {
        fn weight(items: &[Item]) -> usize {
            items
                .iter()
                .map(|item| {
                    256 + match item {
                        Item::Shape(sh) => sh.path.points().len() * 12,
                        Item::Group { items, .. } => weight(items),
                        _ => 0,
                    }
                })
                .sum()
        }
        s.notes.len()
            + s.line_samples.len() * 256
            + s.jumps.len() * 32
            + s.lines.iter().map(|line| line.bytes()).sum::<usize>()
            + weight(&s.page.items)
            + s.paragraphs
                .iter()
                .map(|p| p.text.len() + p.spans.len() * 64 + 256)
                .sum::<usize>()
            + s.runs
                .iter()
                .map(|r| (r.glyphs.len() + 1) * size_of::<Glyph>() + r.line.text.len() + 64)
                .sum::<usize>()
            + s.page
                .links
                .iter()
                .map(|(_, url)| url.len() + 64)
                .sum::<usize>()
    }
    fn finalize(&mut self, s: &mut Slide) {
        s.line_samples.extend(self.line_samples.drain());
        s.truncated |= self.dropped_picture;
        if Self::cost(s) > 64 * MIB {
            s.notes = String::new();
            s.page.items = vec![];
            s.page.links = vec![];
            s.paragraphs = vec![];
            s.runs = vec![];
            s.jumps = vec![];
            s.line_samples = HashMap::new();
            s.lines = vec![];
            s.truncated = true;
        }
    }
    fn spend(&mut self, n: usize) -> Result<()> {
        self.work = self
            .work
            .checked_sub(n)
            .context("presentation work limit")?;
        Ok(())
    }
}
pub fn open(bytes: &[u8]) -> Result<Deck> {
    open_beside(bytes, None)
}

/// How much a file may hold.
struct Room {
    bytes: usize,
    /// The bytes of the file besides its clips.
    plain: usize,
    entries: usize,
    part: usize,
    total: usize,
    /// How far a part may be packed.
    ratio: u64,
    /// One sound or video, and all of them. They are not part of `total`.
    clip: usize,
    clips: usize,
}

/// How far a sound or video that is larger than any other part may be packed.
/// They are packed by their own formats, so more than that is an attack.
const CLIP_RATIO: u64 = 20;

/// Whether the part of a package is a sound or a video. The folders are those of
/// PowerPoint, and of LibreOffice and this app.
pub(crate) fn clip_part(path: &str) -> bool {
    let inside = path
        .strip_prefix("ppt/media/")
        .or_else(|| path.strip_prefix("Media/"));
    let kind = inside.and_then(|name| name.rsplit_once('.'));
    kind.is_some_and(|(_, kind)| {
        [
            "mp4", "m4v", "mov", "webm", "avi", "wmv", "mpg", "mpeg", "gif", "wav", "mp3", "m4a",
            "aac", "ogg", "flac", "wma",
        ]
        .iter()
        .any(|known| kind.eq_ignore_ascii_case(known))
    })
}

/// The parts of a file. A slide with notes has four, so this is room for the most slides
/// with a few pictures or charts on each.
pub(crate) const MAX_ENTRIES: usize = 16_384;

/// For a file from anywhere.
const USUAL: Room = Room {
    bytes: MAX_INPUT,
    plain: MAX_PLAIN_INPUT,
    entries: MAX_ENTRIES,
    part: 16 * MIB,
    total: 64 * MIB,
    ratio: 250,
    clip: edit::media::MAX_CLIP_BYTES,
    clips: edit::MAX_DECK_MEDIA_BYTES,
};

/// Open a recovery copy. This app wrote it, and a save would have refused to if it is
/// larger than a file may be.
pub(crate) fn open_roomy(bytes: &[u8]) -> Result<Deck> {
    let room = Room {
        bytes: 1536 * MIB,
        plain: 512 * MIB,
        entries: 65_535,
        part: 256 * MIB,
        total: 1024 * MIB,
        // Deflate reaches about 1000.
        ratio: 2000,
        clip: 256 * MIB,
        clips: 1024 * MIB,
    };
    from_parts(unpack(bytes, None, &room)?)
}

/// Open a presentation. Parts that `known` has as well are kept once.
pub(crate) fn open_beside(bytes: &[u8], known: Option<&Deck>) -> Result<Deck> {
    ensure!(bytes.len() <= MAX_INPUT, "oversized input");
    if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) {
        ensure!(bytes.len() <= MAX_PLAIN_INPUT, "oversized input");
        let converted = edit::legacy::convert(bytes)?;
        let mut deck = from_parts(unpack(&converted, None, &USUAL)?)?;
        deck.set_source_format(DeckFormat::Ppt);
        diagnostics::Event::OpenFormat {
            format: diagnostics::Format::Ppt,
            slides: deck.len(),
        }
        .record();
        return Ok(deck);
    }
    if bytes.starts_with(b"PK") {
        let deck = from_parts(unpack(bytes, known.and_then(Deck::parts), &USUAL)?)?;
        if let Some(fmt) = deck.source_format() {
            diagnostics::Event::OpenFormat {
                format: fmt.into(),
                slides: deck.len(),
            }
            .record();
        }
        return Ok(deck);
    }
    // Only a package has clips.
    ensure!(bytes.len() <= MAX_PLAIN_INPUT, "oversized input");
    if odp::looks_like_fodp(bytes) {
        return odp::open_fodp(bytes);
    }
    if markdown::looks_like_markdown_deck(bytes) {
        return markdown::open_markdown_deck(bytes);
    }
    from_parts(unpack(bytes, known.and_then(Deck::parts), &USUAL)?)
}

fn unpack(bytes: &[u8], known: Option<&Parts>, room: &Room) -> Result<Parts> {
    ensure!(bytes.len() <= room.bytes, "oversized input");
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() <= room.entries, "too many entries");
    let mut parts = Parts::new();
    let mut remaining = room.total;
    let mut clips = room.clips;
    let mut packed_clips = 0u64;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let path = f.name()?.into_owned();
        ensure!(
            f.enclosed_name().is_some()
                && !f.is_symlink()
                && path.len() <= 512
                && !path.contains(['\\', ':', '\0'])
                && !path.starts_with('/')
                && !path.split('/').any(|c| c == ".." || c == "."),
            "unsafe archive path"
        );
        if f.is_dir() {
            continue;
        }
        let (left, most) = if clip_part(&path) {
            packed_clips = packed_clips.saturating_add(f.compressed_size());
            (&mut clips, room.clip)
        } else {
            (&mut remaining, room.part)
        };
        let limit = (*left).min(most);
        let ratio = if f.size() > room.part as u64 {
            room.ratio.min(CLIP_RATIO)
        } else {
            room.ratio
        };
        ensure!(
            f.size() <= limit as u64 && f.size() <= f.compressed_size().saturating_mul(ratio),
            "part limit"
        );
        let mut data = vec![];
        (&mut f).take(limit as u64 + 1).read_to_end(&mut data)?;
        ensure!(
            data.len() <= limit && data.len() as u64 == f.size(),
            "invalid part size"
        );
        *left -= data.len();
        let same = known
            .and_then(|known| known.get(&path))
            .filter(|known| ***known == *data)
            .cloned();
        let data = same.unwrap_or_else(|| data.into());
        ensure!(parts.insert(path, data).is_none(), "duplicate part");
    }
    ensure!(
        (bytes.len() as u64).saturating_sub(packed_clips) <= room.plain as u64,
        "oversized input"
    );
    Ok(parts)
}

pub(crate) fn from_parts(parts: Parts) -> Result<Deck> {
    let mut deck = if parts.contains_key("ppt/presentation.xml") {
        ppt::open_deck(parts)?
    } else {
        odp::open_deck(parts)?
    };
    ensure!(!deck.is_empty(), "empty presentation");
    deck.external.sort();
    deck.external.dedup();
    Ok(deck)
}
fn xml<'a>(parts: &'a Parts, key: &str, b: &mut Budget) -> Result<Xml<'a>> {
    parse_xml(parts.get(key).map_or(&b"<empty/>"[..], |bytes| bytes), b)
}
/// What one XML part holds, and one slide in the part with all slides of an OpenDocument
/// file.
pub(crate) const MAX_XML_BYTES: usize = 6 * MIB;
pub(crate) const MAX_XML_NODES: usize = 100_000;

fn parse_xml<'a>(bytes: &'a [u8], b: &mut Budget) -> Result<Xml<'a>> {
    b.spend(bytes.len())?;
    ensure!(bytes.len() <= MAX_XML_BYTES, "XML size");
    let doc = Xml::parse_with_options(
        std::str::from_utf8(bytes)?,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_XML_NODES as u32,
            ..Default::default()
        },
    )?;
    check_nodes(&doc)?;
    Ok(doc)
}

/// Elements that go too deep, or have too many or too long attributes, are of no file
/// that somebody made.
fn check_nodes(doc: &Xml) -> Result<()> {
    for n in doc.descendants() {
        ensure!(n.attributes().len() <= 128, "attribute count");
        for attr in n.attributes() {
            ensure!(attr.value().len() <= 4096, "attribute length");
        }
        ensure!(n.ancestors().take(66).count() <= 64, "XML depth");
    }
    Ok(())
}
type N<'a> = Node<'a, 'a>;
trait Element<'a>: Copy {
    fn tag(self) -> &'a str;
    fn a(self, key: &str) -> &'a str;
    fn child(self, key: &str) -> Self;
    fn find(self, key: &str) -> Self;
    fn num(self, key: &str, d: f32) -> f32 {
        number(self.a(key), d)
    }
    /// DrawingML percentages in thousandths of a percent. Keep ordinary
    /// coordinates, angles and style indices on the numeric parser.
    fn pct(self, key: &str, default: f32) -> f32 {
        let value = self.a(key);
        let Some(percent) = value.strip_suffix('%') else {
            return number(value, default);
        };
        crate::diagnostics::Event::Percent.record();
        let scaled = number(percent, f32::NAN) * 1000.;
        if scaled.abs() < 1e10 { scaled } else { default }
    }
    fn px(self, key: &str) -> f32 {
        self.num(key, 0.) / 9525.
    }
    fn yes(self, key: &str) -> bool {
        matches!(self.a(key), "1" | "true")
    }
}
impl<'a> Element<'a> for N<'a> {
    fn tag(self) -> &'a str {
        self.tag_name().name()
    }
    fn a(self, k: &str) -> &'a str {
        self.attributes()
            .rev()
            .find(|a| a.name() == k)
            .map_or("", |a| a.value())
    }
    fn child(self, k: &str) -> Self {
        if self.is_root() {
            return self;
        }
        self.children()
            .find(|n| n.tag() == k)
            .unwrap_or(self.document().root())
    }
    fn find(self, k: &str) -> Self {
        if self.is_root() {
            self
        } else {
            self.descendants()
                .find(|n| n.tag() == k)
                .unwrap_or(self.document().root())
        }
    }
}
fn number(s: &str, d: f32) -> f32 {
    s.parse::<f32>()
        .ok()
        .filter(|x| x.is_finite() && x.abs() < 1e10)
        .unwrap_or(d)
}
fn resolve(base: &str, path: &str) -> Option<String> {
    if path.contains([':', '\\']) || path.starts_with("//") || path.len() > 2048 {
        return None;
    }
    let mut v: Vec<_> = if path.starts_with('/') {
        vec![]
    } else {
        base.split('/').collect()
    };
    v.pop();
    for c in path.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                v.pop()?;
            }
            _ => v.push(c),
        }
    }
    Some(v.join("/"))
}
fn content(n: N) -> String {
    n.descendants()
        .filter(|n| n.is_text())
        .filter_map(|n| n.text())
        .collect()
}

/// PowerPoint custom-show actions can carry additional query parameters.
pub fn custom_show_id(action: &str) -> Option<u32> {
    action
        .strip_prefix("ppaction://customshow?")?
        .split('&')
        .find_map(|pair| pair.strip_prefix("id=")?.parse().ok())
}
