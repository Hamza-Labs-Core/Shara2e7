// SPDX-License-Identifier: MPL-2.0
//! The fonts of this computer. A thread reads them once; until it is done,
//! slides show with the fonts the app brings.
use fontdb::{Database, Family, ID, Query, Stretch, Style, Weight};
use nosos_text::{Font, FontRegistry};
use std::{
    collections::{HashMap, HashSet},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

/// Files name their fonts, so the number of answers kept has an end.
const MAX_ANSWERS: usize = 1024;

static WANTED: AtomicBool = AtomicBool::new(false);
static FONTS: OnceLock<Database> = OnceLock::new();
type Answers = HashMap<(String, bool, bool), Option<Font>>;
static ANSWERS: LazyLock<Mutex<Answers>> = LazyLock::new(Default::default);
type Then = Box<dyn FnOnce() + Send>;
static WAITING: Mutex<Vec<Then>> = Mutex::new(vec![]);

/// Every font a person can choose in Office here.
pub fn system() -> Database {
    let mut fonts = Database::new();
    // What the parser can't take must not cost the fonts read before it.
    let _ = catch_unwind(AssertUnwindSafe(|| fonts.load_system_fonts()));
    // Office gets Aptos and others when a file asks for them, and keeps them
    // here instead of installing them.
    #[cfg(target_os = "windows")]
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        add(
            &mut fonts,
            PathBuf::from(local).join(r"Microsoft\FontCache\4\CloudFonts"),
        );
    }
    fonts
}

/// The fonts in a folder and those inside it. It may be missing, or hold
/// damaged files.
pub fn add(fonts: &mut Database, folder: PathBuf) {
    let mut seen = HashSet::new();
    add_dir(fonts, &folder, &mut seen, 0);
}

fn add_dir(fonts: &mut Database, dir: &Path, seen: &mut HashSet<PathBuf>, depth: usize) {
    if depth > 16 {
        return;
    }
    let Ok(canon) = std::fs::canonicalize(dir) else {
        return;
    };
    if !seen.insert(canon) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            add_dir(fonts, &path, seen, depth + 1);
        } else if meta.is_file()
            && path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                matches!(
                    e,
                    "ttf" | "ttc" | "otf" | "otc" | "TTF" | "TTC" | "OTF" | "OTC"
                )
            })
            && catch_unwind(AssertUnwindSafe(|| {
                let _ = fonts.load_font_file(path);
            }))
            .is_err()
        {
            tracing::debug!("isolated parser panic while scanning damaged font entry");
        }
    }
}

pub fn start(read: impl FnOnce() -> Database + Send + 'static) {
    if WANTED.swap(true, Ordering::Relaxed) {
        return;
    }
    let work = || {
        let fonts = catch_unwind(AssertUnwindSafe(read)).unwrap_or_default();
        let waiting = {
            let mut waiting = WAITING.lock().unwrap_or_else(|p| p.into_inner());
            let _ = FONTS.set(fonts);
            std::mem::take(&mut *waiting)
        };
        for then in waiting {
            then();
        }
    };
    let thread = std::thread::Builder::new().name("installed fonts".into());
    if thread.spawn(work).is_err() {
        // Without them, slides show as on a computer that has none.
        let _ = FONTS.set(Database::new());
    }
}

/// Whether slides are drawn with these fonts now.
pub fn ready() -> bool {
    fonts().is_some()
}

/// Nothing is left to wait for.
pub fn settled() -> bool {
    !WANTED.load(Ordering::Relaxed) || ready()
}

pub fn wait() {
    if WANTED.load(Ordering::Relaxed) {
        FONTS.wait();
    }
}

pub fn then(work: Then) {
    let mut waiting = WAITING.lock().unwrap_or_else(|p| p.into_inner());
    if !settled() {
        waiting.push(work);
    }
}

fn fonts() -> Option<&'static Database> {
    FONTS.get()
}

/// The families, by the names that files have for them.
pub fn names() -> Vec<String> {
    let faces = fonts().into_iter().flat_map(Database::faces);
    let mut names: Vec<_> = faces
        .filter_map(|face| Some(face.families.first()?.0.as_str()))
        // Fonts of the system itself, and those for vertical text.
        .filter(|name| !name.is_empty() && !name.starts_with(['.', '@']))
        .filter(|name| name.len() <= super::MAX_NAME)
        .collect();
    names.sort_unstable();
    names.dedup();
    names.into_iter().map(Into::into).collect()
}

/// This computer does not have the font. One that is here but can't be drawn
/// is not missing.
pub fn lacks(name: &str) -> bool {
    fonts().is_some_and(|fonts| !fonts.is_empty() && find(fonts, name, false, false).is_none())
}

pub fn font(name: &str, bold: bool, italic: bool) -> Option<Font> {
    if name.is_empty() {
        return None;
    }
    let fonts = fonts()?;
    let key = (name.to_lowercase(), bold, italic);
    if let Some(answer) = ANSWERS.lock().ok()?.get(&key) {
        return *answer;
    }
    let answer = load(fonts, name, bold, italic);
    let mut answers = ANSWERS.lock().ok()?;
    if answers.len() < MAX_ANSWERS {
        answers.insert(key, answer);
    }
    answer
}

fn load(fonts: &Database, name: &str, bold: bool, italic: bool) -> Option<Font> {
    let weight = |bold| if bold { 700 } else { 400 };
    let registry = FontRegistry::default();
    let mut failed = vec![];
    // Another style of the family is closer than another family.
    for (b, i) in [
        (bold, italic),
        (bold, false),
        (false, false),
        (true, false),
        (false, true),
        (true, true),
    ] {
        let Some((id, bold_face, italic_face)) = find(fonts, name, b, i) else {
            continue;
        };
        if failed.contains(&id) {
            continue;
        }
        let taken = fonts.with_face_data(id, |data, index| {
            let alone = alone(data, index);
            let (data, index) = alone.as_deref().map_or((data, index), |data| (data, 0));
            registry
                .register(name, weight(bold_face), italic_face, data, index)
                .is_ok()
        });
        if taken == Some(true) {
            return Some(registry.resolve(name, weight(bold), italic));
        }
        failed.push(id);
    }
    None
}

/// The face for a name, and whether it is bold and slanted itself.
fn find(fonts: &Database, name: &str, bold: bool, italic: bool) -> Option<(ID, bool, bool)> {
    let family = fonts
        .faces()
        .flat_map(|face| &face.families)
        .find(|(family, _)| family.eq_ignore_ascii_case(name));
    if let Some((family, _)) = family {
        let id = fonts.query(&Query {
            families: &[Family::Name(family)],
            weight: if bold { Weight::BOLD } else { Weight::NORMAL },
            stretch: Stretch::Normal,
            style: if italic { Style::Italic } else { Style::Normal },
        })?;
        let face = fonts.face(id)?;
        return Some((id, face.weight.0 >= 600, face.style != Style::Normal));
    }
    // "Segoe UI Semibold" is a style of "Segoe UI" for the font itself,
    // and a font of its own in Office.
    let plain = squash(name);
    let named = |wanted: &str| {
        fonts
            .faces()
            .find(|face| squash(&face.post_script_name) == wanted)
            .map(|face| face.id)
    };
    let style = match (bold, italic) {
        (false, false) => "regular",
        (true, false) => "bold",
        (false, true) => "italic",
        (true, true) => "bolditalic",
    };
    if let Some(id) = named(&format!("{plain}{style}")) {
        return Some((id, bold, italic));
    }
    named(&plain).map(|id| (id, false, false))
}

fn squash(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Tables that outlines are drawn without: pictures of the letters, and what
/// fits them to coarse pixels.
const UNUSED: [&[u8; 4]; 13] = [
    b"EBDT", b"EBLC", b"EBSC", b"CBDT", b"CBLC", b"sbix", b"SVG ", b"hdmx", b"VDMX", b"LTSH",
    b"fpgm", b"prep", b"cvt ",
];
/// Smaller files are taken as they are.
const LARGE: usize = 8 << 20;

/// One face of a large file by itself, without what is not used here. The
/// room for fonts is limited, and a file can hold several faces.
fn alone(data: &[u8], index: u32) -> Option<Vec<u8>> {
    let short = |at: usize| Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?));
    let long = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?));
    if data.len() < LARGE {
        return None;
    }
    let start = if data.starts_with(b"ttcf") {
        if index >= long(8)? {
            return None;
        }
        long(12 + 4 * index as usize)? as usize
    } else {
        0
    };
    let mut tables = vec![];
    for i in 0..usize::from(short(start.checked_add(4)?)?) {
        let at = start.checked_add(12 + 16 * i)?;
        let record = data.get(at..at.checked_add(16)?)?;
        if UNUSED.iter().any(|tag| record.starts_with(*tag)) {
            continue;
        }
        let from = long(at + 8)? as usize;
        let table = data.get(from..from.checked_add(long(at + 12)? as usize)?)?;
        tables.push((record, table));
    }
    let head = 12 + 16 * tables.len();
    let size = tables
        .iter()
        .map(|(_, table)| table.len() + 3)
        .sum::<usize>()
        + head;
    // Tables that overlap are damaged, and could grow without end.
    if size > data.len() + head + 3 * tables.len() {
        return None;
    }
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(data.get(start..start + 4)?);
    out.extend_from_slice(&(tables.len() as u16).to_be_bytes());
    // For a search among the tables that nothing here makes.
    out.extend_from_slice(&[0; 6]);
    let mut at = head;
    for (record, table) in &tables {
        out.extend_from_slice(&record[..8]);
        out.extend_from_slice(&(at as u32).to_be_bytes());
        out.extend_from_slice(&record[12..]);
        at += table.len().next_multiple_of(4);
    }
    for (_, table) in &tables {
        out.extend_from_slice(table);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

#[cfg(all(test, feature = "bundled-fonts"))]
mod tests {
    use super::*;
    use nosos_text::ttf_parser::Face;

    fn file(name: &str) -> &'static [u8] {
        let font = Font::resolve(name, false, false);
        font.try_face().unwrap().raw_face().data
    }

    /// A collection of one font, with a table of pictures of `extra` bytes.
    fn collection(font: &[u8], extra: usize) -> Vec<u8> {
        let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
        let moved = 16 + 16;
        let mut out = b"ttcf\x00\x01\x00\x00\x00\x00\x00\x01\x00\x00\x00\x10".to_vec();
        out.extend_from_slice(&font[..4]);
        out.extend_from_slice(&(count as u16 + 1).to_be_bytes());
        out.extend_from_slice(&font[6..12]);
        // Capitals come first in the order of tables.
        out.extend_from_slice(b"EBDT\0\0\0\0");
        out.extend_from_slice(&((font.len() + moved) as u32).to_be_bytes());
        out.extend_from_slice(&(extra as u32).to_be_bytes());
        for record in font[12..12 + 16 * count].chunks(16) {
            let at = u32::from_be_bytes(record[8..12].try_into().unwrap());
            out.extend_from_slice(&record[..8]);
            out.extend_from_slice(&(at + moved as u32).to_be_bytes());
            out.extend_from_slice(&record[12..]);
        }
        out.extend_from_slice(&font[12 + 16 * count..]);
        assert_eq!(out.len(), font.len() + moved);
        out.resize(out.len() + extra, 0);
        out
    }

    #[test]
    fn a_large_collection_gives_the_face_it_needs() {
        let font = file("Caladea");
        let large = collection(font, 17 << 20);
        let small = alone(&large, 0).unwrap();
        assert!(small.len() < 2 * font.len());
        let (was, now) = (
            Face::parse(font, 0).unwrap(),
            Face::parse(&small, 0).unwrap(),
        );
        for c in "Aéz9".chars() {
            let id = was.glyph_index(c).unwrap();
            assert_eq!(now.glyph_index(c), Some(id));
            assert_eq!(now.glyph_bounding_box(id), was.glyph_bounding_box(id));
            assert_eq!(now.glyph_hor_advance(id), was.glyph_hor_advance(id));
        }
        let mut fonts = Database::new();
        fonts.load_font_data(large.clone());
        assert!(load(&fonts, "Caladea", false, false).is_some());

        // Damaged ones are refused, wherever they end.
        assert!(alone(&large, 1).is_none());
        for end in [0, 3, 15, 17, 40] {
            let mut cut = large[..end].to_vec();
            cut.resize(LARGE, 0xff);
            assert!(alone(&cut, 0).is_none(), "{end}");
        }
    }

    #[test]
    fn a_font_that_does_not_fit_is_not_missing() {
        // Forty-five megabytes that can't be left out.
        let mut large = collection(file("Liberation Mono"), 45 << 20);
        large[28..32].copy_from_slice(b"BIG ");
        let mut fonts = Database::new();
        fonts.load_font_data(large);
        assert!(find(&fonts, "liberation mono", false, false).is_some());
        assert!(load(&fonts, "Liberation Mono", false, false).is_none());

        // Its bold face stands in, before another family does.
        let bold = Font::resolve("Liberation Mono", true, false);
        fonts.load_font_data(bold.try_face().unwrap().raw_face().data.to_vec());
        assert!(load(&fonts, "Liberation Mono", false, false).is_some());
    }

    #[test]
    fn a_folder_with_damaged_fonts_gives_the_others() {
        let dir = std::env::temp_dir().join(format!("shara2e7-fonts-{}", std::process::id()));
        let mut fonts = Database::new();
        add(&mut fonts, dir.clone());
        assert!(fonts.is_empty());

        let font = file("Caladea");
        let mono = file("Liberation Mono");
        let inner = dir.join("Caladea");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(dir.join("0.ttf"), b"").unwrap();
        std::fs::write(dir.join("1.ttf"), b"not a font").unwrap();
        std::fs::write(dir.join("2.ttf"), &font[..font.len() / 8]).unwrap();
        std::fs::write(dir.join("3.ttc"), b"ttcf\0\x01\0\0\xff\xff\xff\xff").unwrap();
        std::fs::write(dir.join("9_sibling.ttf"), mono).unwrap();
        std::fs::write(inner.join("4.ttf"), font).unwrap();
        add(&mut fonts, dir.clone());
        assert!(find(&fonts, "Caladea", false, false).is_some());
        assert!(find(&fonts, "Liberation Mono", false, false).is_some());
        assert!(find(&fonts, "Aptos", false, false).is_none());
        drop(fonts);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
