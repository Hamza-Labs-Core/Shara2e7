// SPDX-License-Identifier: MPL-2.0
//! Comments stay with their slide, and a copy of the slide has its own. Those
//! of older versions of PowerPoint are numbered for each writer. Newer ones
//! name the slide, the object and the text they are about.
use super::{
    package::{NS_P, PRESENTATION, Package, parse, plain, rel_ids, relations, role},
    patch::Patch,
};
use crate::{Element, N, Parts};
use anyhow::Result;
use roxmltree::Node;
use std::collections::{HashMap, HashSet};

const NS_COMMAND: &str = "http://schemas.microsoft.com/office/powerpoint/2013/main/command";

impl crate::edit::DeckSession {
    /// Messages on this slide, including replies and resolved threads.
    /// A slide pasted from another file leaves its comments behind.
    pub fn comment_count(&self, index: usize) -> usize {
        let Some(origin) = self.slide(index).and_then(|slide| slide.origin.get()) else {
            return 0;
        };
        if self
            .origin
            .as_ref()
            .is_none_or(|deck| deck.key() != origin.deck.key())
        {
            return 0;
        }
        *origin.comment_count.get_or_init(|| {
            let Some(parts) = origin.deck.parts() else {
                return 0;
            };
            relations(parts, &origin.path)
                .unwrap_or_default()
                .into_iter()
                .filter(|rel| role(&rel.kind) == "comments")
                .filter_map(|rel| rel.part)
                .filter_map(|path| parse(parts, &path).ok())
                .map(|doc| {
                    let root = doc.root_element();
                    root.descendants()
                        .filter(|n| {
                            matches!(n.tag(), "cm" | "reply")
                                && n.tag_name().namespace() == root.tag_name().namespace()
                        })
                        .count()
                })
                .sum()
        })
    }
}

/// Drop a writer list only when its last slide was removed. Legacy and
/// modern comments have separate lists, even in the same presentation.
pub(super) fn prune_authors(parts: &Parts, rels: &mut Vec<super::Rel>, gone: &[String]) {
    if gone.is_empty()
        || !rels
            .iter()
            .any(|r| matches!(role(&r.kind), "commentAuthors" | "authors"))
    {
        return;
    }
    let mut removed = HashSet::new();
    let mut kept = HashSet::new();
    for slide in rels.iter().filter(|r| role(&r.kind) == "slide") {
        let Some(path) = &slide.part else { continue };
        let Ok(links) = relations(parts, path) else {
            return;
        };
        let set = if gone.contains(&slide.id) {
            &mut removed
        } else {
            &mut kept
        };
        for link in links {
            if let Some(ns) = link.kind.strip_suffix("/comments") {
                set.insert(ns.to_owned());
            }
        }
    }
    rels.retain(|r| {
        let Some((ns, "commentAuthors" | "authors")) = r.kind.rsplit_once('/') else {
            return true;
        };
        !removed.contains(ns) || kept.contains(ns)
    });
}

/// The comments of one slide of the file.
pub(super) struct Remarks {
    pub(super) part: String,
    pub(super) slide: String,
    /// They came with a copy of their slide.
    pub(super) copied: bool,
    /// The numbers of what is on the slide now.
    pub(super) shapes: HashSet<String>,
    /// The objects with other text than before.
    pub(super) retold: HashMap<String, Retold>,
}

/// The text of an object before and after an edit, as comments count it: in
/// UTF-16, with a return after each paragraph and a line break as `\v`.
pub(super) struct Retold {
    was: Vec<u16>,
    now: Vec<u16>,
}

/// The text of each object of a slide.
fn words(slide: N) -> HashMap<String, Vec<u16>> {
    let mut out = HashMap::new();
    for n in slide.descendants() {
        if !matches!(n.tag(), "sp" | "graphicFrame") {
            continue;
        }
        let mut text = vec![];
        for (i, p) in n.descendants().filter(|n| n.tag() == "p").enumerate() {
            if i > 0 {
                text.push(0x0d);
            }
            for run in p.children() {
                match run.tag() {
                    "r" | "fld" => {
                        text.extend(run.child("t").text().unwrap_or("").encode_utf16());
                    }
                    "br" => text.push(0x0b),
                    _ => {}
                }
            }
        }
        let id = plain(n.find("cNvPr"), "id");
        out.entry(id.to_owned()).or_insert(text);
    }
    out
}

pub(super) fn retold(was: N, now: N) -> HashMap<String, Retold> {
    let mut now = words(now);
    let was = words(was).into_iter();
    was.filter_map(|(id, was)| {
        let now = now.remove(&id)?;
        (was != now).then_some((id, Retold { was, now }))
    })
    .collect()
}

/// The number a comment has for the text around it (MS-ODRAWXML 1.3.9.1).
fn hash(text: &[u16]) -> u32 {
    text.iter().fold(0, |hash: u32, unit| {
        hash.wrapping_mul(33).wrapping_add(u32::from(*unit))
    })
}

impl Retold {
    /// Where these characters are now. None when they were edited, or when
    /// the comment counts in a way that is not known.
    fn follow(&self, mark: N, patch: &mut Patch) -> Option<()> {
        let cp: usize = plain(mark, "cp").parse().ok()?;
        let len: usize = match plain(mark, "len") {
            "" => 0,
            len => len.parse().ok()?,
        };
        let end = cp.checked_add(len).filter(|end| *end <= self.was.len())?;
        let context = mark.child("context");
        let mut told = None;
        if context.is_element() {
            // Some count the end of the last paragraph too.
            let ways = [&[][..], &[0x0d][..]];
            let known = |text: &[u16], tail: &[u16]| {
                let all = [text, tail].concat();
                (all.len().to_string(), hash(&all).to_string())
            };
            let tail = ways.into_iter().find(|tail| {
                let (len, hash) = known(&self.was, tail);
                let counted = plain(context, "len");
                plain(context, "hash") == hash && (matches!(counted, "" | "0") || counted == len)
            })?;
            told = Some(known(&self.now, tail));
        }
        let both = self.was.len().min(self.now.len());
        let same =
            |a: &mut dyn Iterator<Item = (&u16, &u16)>| a.take_while(|(a, b)| a == b).count();
        let before = same(&mut self.was.iter().zip(&self.now));
        let after = same(&mut self.was.iter().rev().zip(self.now.iter().rev())).min(both - before);
        let at = if end <= before {
            cp
        } else if cp >= self.was.len() - after {
            cp + self.now.len() - self.was.len()
        } else {
            return None;
        };
        if at != cp {
            patch.attr(mark, "cp", Some(&at.to_string()));
        }
        if let Some((len, hash)) = told {
            if !matches!(plain(context, "len"), "" | "0") {
                patch.attr(context, "len", Some(&len));
            }
            patch.attr(context, "hash", Some(&hash));
        }
        Some(())
    }
}

/// A number that is always the same for the same words, and another one for
/// others.
fn number(words: &[&str]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for word in words {
        for byte in word.bytes().chain([0]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        }
    }
    // Words that differ only at their end get far numbers too.
    hash ^= hash >> 32;
    hash = hash.wrapping_mul(0xd6e8_feb8_6659_fd93);
    hash ^ hash >> 32
}

fn guid(words: &[&str]) -> String {
    let [a, b] = ["1", "2"].map(|half| number(&[&[half], words].concat()));
    format!(
        "{{{:08X}-{:04X}-4{:03X}-{:04X}-{:012X}}}",
        a >> 32,
        a >> 16 & 0xffff,
        a & 0xfff,
        b >> 48 & 0x3fff | 0x8000,
        b & 0xffff_ffff_ffff
    )
}

fn creation_id<'a>(slide: N<'a>) -> Option<N<'a>> {
    let list = slide.child("extLst").children().chain(
        // PowerPoint has it with the content of the slide.
        slide.child("cSld").child("extLst").children(),
    );
    list.flat_map(|ext| ext.children())
        .find(|n| n.tag() == "creationId")
}

/// Newer comments know their slide by a number of its own, so a copy at
/// `path` gets another one.
pub(super) fn renew(root: N, path: &str, patch: &mut Patch) {
    if let Some(n) = creation_id(root) {
        let new = number(&[path, plain(n, "val")]) as u32;
        patch.attr(n, "val", Some(&new.max(1).to_string()));
    }
}

/// Fit the comments to the slides as they are now. Every slide has its number
/// in the presentation when this is called.
pub(super) fn fit(package: &mut Package, all: Vec<Remarks>) -> Result<()> {
    if all.is_empty() {
        return Ok(());
    }
    let parts = package.parts.clone();
    let numbers = slide_numbers(&parts)?;
    let rels = relations(&parts, PRESENTATION)?;
    let authors = rels
        .into_iter()
        .find(|rel| role(&rel.kind) == "commentAuthors")
        .and_then(|rel| rel.part)
        .filter(|path| parts.contains_key(path));
    // The last number each writer has used, as the list of writers says.
    let mut before: HashMap<String, u32> = HashMap::new();
    if let Some(path) = &authors {
        for author in parse(&parts, path)?.root_element().children() {
            let used = plain(author, "lastIdx").parse().unwrap_or(0);
            before.insert(plain(author, "id").to_owned(), used);
        }
    }
    let mut last: HashMap<String, Used> = HashMap::new();
    for (id, used) in &before {
        last.entry(id.clone()).or_default().last = *used;
    }
    // The list can be wrong, and then the comments know better.
    if all.iter().any(|remarks| remarks.copied) {
        for slide in numbers.keys() {
            for rel in relations(&parts, slide)? {
                let part = rel.part.filter(|_| role(&rel.kind) == "comments");
                let Some(Ok(doc)) = part.map(|part| parse(&parts, &part)) else {
                    continue;
                };
                for n in doc.root_element().children().filter(|n| n.tag() == "cm") {
                    if let Ok(index) = plain(n, "idx").parse() {
                        let author = plain(n, "authorId").to_owned();
                        last.entry(author).or_default().add(index);
                    }
                }
            }
        }
    }
    let mut counted = HashSet::new();
    for remarks in all {
        // What can't be read stays as it is.
        let Ok(doc) = parse(&parts, &remarks.part) else {
            continue;
        };
        let root = doc.root_element();
        let mut patch = Patch::new(doc.input_text());
        if root.tag_name().namespace() == Some(NS_P) {
            if remarks.copied {
                renumber(root, &mut last, &mut counted, &mut patch);
            }
        } else {
            let own = parse(&parts, &remarks.slide)?;
            let own = creation_id(own.root_element()).map(|n| plain(n, "val").to_owned());
            let number = numbers.get(&remarks.slide).map(String::as_str);
            let slide = remarks
                .copied
                .then_some((own.as_deref().unwrap_or("0"), number.unwrap_or("0")));
            anchor(root, &remarks, slide, &mut patch);
        }
        if !patch.is_empty() {
            let xml = patch.finish(0..doc.input_text().len());
            package.parts.insert(remarks.part, xml.into_bytes().into());
        }
    }
    if let Some(path) = authors.filter(|_| !counted.is_empty()) {
        let doc = parse(&parts, &path)?;
        let mut patch = Patch::new(doc.input_text());
        for author in doc.root_element().children().filter(Node::is_element) {
            let id = plain(author, "id");
            if counted.contains(id) && last[id].last != before[id] {
                patch.attr(author, "lastIdx", Some(&last[id].last.to_string()));
            }
        }
        let xml = patch.finish(0..doc.input_text().len());
        package.parts.insert(path, xml.into_bytes().into());
    }
    Ok(())
}

fn slide_numbers(parts: &Parts) -> Result<HashMap<String, String>> {
    let rels = relations(parts, PRESENTATION)?;
    let doc = parse(parts, PRESENTATION)?;
    let list = doc.root_element().child("sldIdLst");
    let slides = list.children().filter(|n| n.tag() == "sldId");
    Ok(slides
        .filter_map(|n| {
            let id = rel_ids(n).next()?.1;
            let part = rels.iter().find(|rel| rel.id == id)?.part.clone()?;
            Some((part, plain(n, "id").to_owned()))
        })
        .collect())
}

/// The numbers one writer has used.
#[derive(Default)]
struct Used {
    last: u32,
    all: HashSet<u32>,
}

impl Used {
    fn add(&mut self, index: u32) {
        self.last = self.last.max(index);
        self.all.insert(index);
    }

    fn next(&mut self) -> u32 {
        let next = match self.last.checked_add(1) {
            Some(next) => next,
            // A damaged file can have the highest number there is.
            None => (1..).find(|n| !self.all.contains(n)).unwrap_or(1),
        };
        self.add(next);
        next
    }
}

/// Two older comments of one writer can't have the same number.
fn renumber<'a>(
    root: N<'a>,
    last: &mut HashMap<String, Used>,
    counted: &mut HashSet<String>,
    patch: &mut Patch,
) {
    let mut new: HashMap<(&'a str, &'a str), String> = HashMap::new();
    for n in root.children().filter(|n| n.tag() == "cm") {
        let author = plain(n, "authorId");
        let value = last.entry(author.to_owned()).or_default().next();
        counted.insert(author.to_owned());
        patch.attr(n, "idx", Some(&value.to_string()));
        new.insert((author, plain(n, "idx")), value.to_string());
    }
    for n in root.descendants().filter(|n| n.tag() == "parentCm") {
        if let Some(value) = new.get(&(plain(n, "authorId"), plain(n, "idx"))) {
            patch.attr(n, "idx", Some(value));
        }
    }
}

/// A comment on words that were edited is about their object now: it must not
/// point at other words, or beyond the text.
fn on_object(list: N, object: N, patch: &mut Patch) {
    let prefix = list
        .tag_name()
        .namespace()
        .and_then(|ns| list.lookup_prefix(ns))
        .map_or(String::new(), |prefix| format!("{prefix}:"));
    patch.rename(list, &format!("{prefix}deMkLst"));
    let after = object.next_siblings().skip(1);
    after.filter(Node::is_element).for_each(|n| patch.remove(n));
}

/// `slide` has the numbers of a copy: its own, and the one in the list.
fn anchor(root: N, remarks: &Remarks, slide: Option<(&str, &str)>, patch: &mut Patch) {
    let mut ids: HashMap<&str, String> = HashMap::new();
    if slide.is_some() {
        for n in root
            .descendants()
            .filter(|n| matches!(n.tag(), "cm" | "reply" | "event"))
        {
            let id = plain(n, "id");
            ids.insert(id, guid(&[&remarks.part, id]));
        }
        // Tasks name their comment, and a change that takes back another one
        // names that.
        for n in root.descendants() {
            if let Some(new) = ids.get(plain(n, "id")) {
                patch.attr(n, "id", Some(new));
            }
        }
    }
    let lists = root
        .children()
        .flat_map(|cm| cm.children())
        .filter(|n| matches!(n.tag(), "sldMkLst" | "deMkLst" | "txMkLst"));
    for list in lists {
        let page = list.child("sldMk");
        if let Some((own, number)) = slide
            && page.is_element()
        {
            patch.attr(page, "cId", Some(own));
            patch.attr(page, "sldId", Some(number));
        }
        // The groups around an object, and then the object.
        let marks: Vec<N> = list
            .children()
            .filter(|n| {
                matches!(
                    n.tag(),
                    "spMk" | "grpSpMk" | "graphicFrameMk" | "cxnSpMk" | "picMk" | "inkMk"
                )
            })
            .collect();
        let here = |n: &N| remarks.shapes.contains(plain(*n, "id"));
        if marks.last().is_none_or(here) {
            let object = marks.last().copied();
            marks
                .iter()
                .filter(|n| !here(n))
                .for_each(|n| patch.remove(*n));
            let retold = object.and_then(|n| Some((n, remarks.retold.get(plain(n, "id"))?)));
            if let Some((object, retold)) = retold.filter(|_| list.tag() == "txMkLst") {
                // Where the cells of a table are, the format does not say.
                let mark = list.child("txMk");
                let known = object.tag() == "spMk" && mark.is_element();
                if !known || retold.follow(mark, patch).is_none() {
                    on_object(list, object, patch);
                }
            }
        } else if page.is_element() {
            // Without its object, a comment is about the slide.
            let (own, number) = slide.unwrap_or((plain(page, "cId"), plain(page, "sldId")));
            patch.replace(
                list.range(),
                format!(
                    r#"<pc:sldMkLst xmlns:pc="{NS_COMMAND}"><pc:docMk/><pc:sldMk cId="{own}" sldId="{number}"/></pc:sldMkLst>"#
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_has_the_number_of_the_specification() {
        let units = |text: &str| text.encode_utf16().collect::<Vec<_>>();
        assert_eq!(hash(&units("")), 0);
        assert_eq!(hash(&units("ab")), 97 * 33 + 98);
        // It goes on past 32 bits.
        assert_eq!(hash(&units("Harbor boats")), {
            let all = units("Harbor boats").into_iter();
            all.fold(0_u64, |h, c| (h * 33 + u64::from(c)) % (1 << 32)) as u32
        });
    }

    #[test]
    fn numbers_run_out_without_harm() {
        let mut used = Used::default();
        used.add(1);
        used.add(u32::MAX);
        assert_eq!([used.next(), used.next()], [2, 3]);
    }

    #[test]
    fn new_ids_are_guids_and_differ() {
        let ids: HashSet<String> = (0..1000)
            .map(|i| guid(&["ppt/comments/comment2.xml", &i.to_string()]))
            .collect();
        assert_eq!(ids.len(), 1000);
        for id in ids {
            let form: String = id
                .chars()
                .map(|c| if c.is_ascii_hexdigit() { 'x' } else { c })
                .collect();
            assert_eq!(form, "{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}");
        }
    }
}
