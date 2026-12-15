// SPDX-License-Identifier: MPL-2.0
//! Bounded presentation import. All geometry is in CSS pixels.
use anyhow::{Context, Result, ensure};
pub use rosoom_core::*;
use roxmltree::{Document as Xml, Node};
use std::{
    collections::HashMap,
    io::{Cursor, Read},
};
mod odp;
mod paint;
mod ppt;
mod typography;
pub use typography::Paragraph;

#[derive(Default, Debug)]
pub struct Deck {
    pub slides: Vec<Slide>,
    pub external: Vec<String>,
}
#[derive(Debug, Clone)]
pub struct Slide {
    pub page: Page,
    pub notes: String,
    pub hidden: bool,
    pub paragraphs: Vec<Paragraph>,
    pub jumps: Vec<(Box2, usize)>,
    pub truncated: bool,
}
impl Slide {
    fn new(w: f32, h: f32, hidden: bool) -> Result<Self> {
        ensure!(
            (1.0..=32768.).contains(&w) && (1.0..=32768.).contains(&h),
            "invalid slide size"
        );
        Ok(Self {
            page: Page::new("", w, h),
            hidden,
            notes: String::new(),
            paragraphs: vec![],
            jumps: vec![],
            truncated: false,
        })
    }
    fn append_layer(&mut self, layer: &Slide) {
        self.page.items.extend_from_slice(&layer.page.items);
        self.page.links.extend_from_slice(&layer.page.links);
        self.paragraphs.extend_from_slice(&layer.paragraphs);
        self.jumps.extend_from_slice(&layer.jumps);
        self.truncated |= layer.truncated;
    }
    fn canvas(&self) -> Box2 {
        Box2::new(0., 0., self.page.width, self.page.height)
    }
}
const MIB: usize = 1024 * 1024;
pub const MAX_INPUT: usize = 32 * MIB;
type Parts = HashMap<String, Vec<u8>>;
#[derive(Default)]
struct Budget {
    pictures: paint::Pictures,
    retained: usize,
    processed: usize,
    deadline: Option<std::time::Instant>,
    shaped: usize,
    total_glyphs: usize,
    dropped_picture: bool,
    work: usize,
    pixels: usize,
    glyphs: usize,
}
impl Budget {
    fn exhausted(&self) -> bool {
        self.retained >= 256 * MIB
            || self.processed >= 1024 * MIB
            || self.shaped > 180_000
            || self.total_glyphs > 180_000
            || self
                .deadline
                .is_some_and(|end| std::time::Instant::now() >= end)
    }
    fn begin(&mut self) {
        self.dropped_picture = false;
        self.work = 32 * MIB;
        self.glyphs = 32768;
        self.pixels = 16 * MIB;
    }
    // Keep a separate ceiling on the display lists retained by an entire deck.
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
            + s.jumps.len() * 32
            + weight(&s.page.items)
            + s.paragraphs
                .iter()
                .map(|p| p.text.len() + p.spans.len() * 64 + 256)
                .sum::<usize>()
            + s.page
                .links
                .iter()
                .map(|(_, url)| url.len() + 64)
                .sum::<usize>()
    }
    fn retain(&mut self, s: &mut Slide) {
        s.truncated |= self.dropped_picture;
        let cost = Self::cost(s);
        if self.retained + cost > 256 * MIB {
            self.retained = 256 * MIB;
            s.notes = String::new();
            s.page.items = vec![];
            s.page.links = vec![];
            s.paragraphs = vec![];
            s.jumps = vec![];
            s.truncated = true;
        } else {
            self.retained += cost
        }
    }
    fn spend(&mut self, n: usize) -> Result<()> {
        ensure!(!self.exhausted(), "deck budget");
        self.processed = self.processed.saturating_add(n);
        ensure!(self.processed <= 1024 * MIB, "aggregate work cap");
        self.work = self
            .work
            .checked_sub(n)
            .context("presentation work limit")?;
        Ok(())
    }
}
pub fn open(bytes: &[u8]) -> Result<Deck> {
    ensure!(bytes.len() <= MAX_INPUT, "oversized input");
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1850);
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() <= 4096, "too many entries");
    let mut parts = Parts::new();
    let mut remaining = 64 * MIB;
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
        let limit = remaining.min(16 * MIB);
        ensure!(
            f.size() <= limit as u64 && f.size() <= f.compressed_size().saturating_mul(250),
            "part limit"
        );
        let mut data = vec![];
        (&mut f).take(limit as u64 + 1).read_to_end(&mut data)?;
        ensure!(
            data.len() <= limit && data.len() as u64 == f.size(),
            "invalid part size"
        );
        remaining -= data.len();
        ensure!(parts.insert(path, data).is_none(), "duplicate part");
    }
    let mut budget = Budget {
        deadline: Some(deadline),
        work: 32 * MIB,
        pixels: 16 * MIB,
        glyphs: 32768,
        ..Default::default()
    };
    let mut deck = if parts.contains_key("ppt/presentation.xml") {
        ppt::read(&parts, &mut budget)?
    } else {
        odp::read(&parts, &mut budget)?
    };
    ensure!(!deck.slides.is_empty(), "empty presentation");
    deck.external.sort();
    deck.external.dedup();
    Ok(deck)
}
fn xml<'a>(parts: &'a Parts, key: &str, b: &mut Budget) -> Result<Xml<'a>> {
    let bytes = parts.get(key).map(Vec::as_slice).unwrap_or(b"<empty/>");
    b.spend(bytes.len())?;
    ensure!(bytes.len() <= 6 * MIB, "XML size");
    let doc = Xml::parse_with_options(
        std::str::from_utf8(bytes)?,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 100_000,
            ..Default::default()
        },
    )?;
    for n in doc.descendants() {
        ensure!(n.attributes().len() <= 128, "attribute count");
        for attr in n.attributes() {
            ensure!(attr.value().len() <= 4096, "attribute length");
        }
        ensure!(n.ancestors().take(66).count() <= 64, "XML depth")
    }
    Ok(doc)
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
