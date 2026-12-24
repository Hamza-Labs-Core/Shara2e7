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

/// The comments of one slide of the file.
pub(super) struct Remarks {
    pub(super) part: String,
    pub(super) slide: String,
    /// They came with a copy of their slide.
    pub(super) copied: bool,
    /// The numbers of what is on the slide now.
    pub(super) shapes: HashSet<String>,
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
    // The last number each writer has used.
    let mut last: HashMap<String, u64> = HashMap::new();
    if let Some(path) = &authors {
        for author in parse(&parts, path)?.root_element().children() {
            let used = plain(author, "lastIdx").parse().unwrap_or(0);
            last.insert(plain(author, "id").to_owned(), used);
        }
    }
    let before = last.clone();
    for remarks in all {
        // What can't be read stays as it is.
        let Ok(doc) = parse(&parts, &remarks.part) else {
            continue;
        };
        let root = doc.root_element();
        let mut patch = Patch::new(doc.input_text());
        if root.tag_name().namespace() == Some(NS_P) {
            if remarks.copied {
                renumber(root, &mut last, &mut patch);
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
    if let Some(path) = authors.filter(|_| last != before) {
        let doc = parse(&parts, &path)?;
        let mut patch = Patch::new(doc.input_text());
        for author in doc.root_element().children().filter(Node::is_element) {
            let id = plain(author, "id");
            if last.get(id) != before.get(id) {
                patch.attr(author, "lastIdx", Some(&last[id].to_string()));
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

/// Two older comments of one writer can't have the same number.
fn renumber<'a>(root: N<'a>, last: &mut HashMap<String, u64>, patch: &mut Patch) {
    let comments = || root.children().filter(|n| n.tag() == "cm");
    let index = |n: N| plain(n, "idx").parse::<u64>().unwrap_or(0);
    for n in comments() {
        let used = last.entry(plain(n, "authorId").to_owned()).or_default();
        *used = index(n).max(*used);
    }
    let mut new: HashMap<(&'a str, &'a str), String> = HashMap::new();
    for n in comments() {
        let author = plain(n, "authorId");
        if let Some(used) = last.get_mut(author) {
            *used += 1;
            let value = used.to_string();
            patch.attr(n, "idx", Some(&value));
            new.insert((author, plain(n, "idx")), value);
        }
    }
    for n in root.descendants().filter(|n| n.tag() == "parentCm") {
        if let Some(value) = new.get(&(plain(n, "authorId"), plain(n, "idx"))) {
            patch.attr(n, "idx", Some(value));
        }
    }
}

/// `slide` has the numbers of a copy: its own, and the one in the list.
fn anchor(root: N, remarks: &Remarks, slide: Option<(&str, &str)>, patch: &mut Patch) {
    let mut ids: HashMap<&str, String> = HashMap::new();
    if slide.is_some() {
        for n in root
            .descendants()
            .filter(|n| matches!(n.tag(), "cm" | "reply"))
        {
            let id = plain(n, "id");
            ids.insert(id, guid(&[&remarks.part, id]));
        }
        // Tasks name their comment too.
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
            marks
                .into_iter()
                .filter(|n| !here(n))
                .for_each(|n| patch.remove(n));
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
