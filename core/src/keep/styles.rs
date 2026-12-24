// SPDX-License-Identifier: MPL-2.0
//! The styles of tables that come from another presentation. A table only
//! names its style, and the presentation has the list of them.
use super::{
    Copies, Package, office,
    package::{PRESENTATION, Rel, next_id, parse, plain, rel_ids, relations, role},
    patch::Patch,
    slide::recolor,
};
use crate::{Deck, Element, N, loss::LossKind, paint::Theme};
use anyhow::{Context, Result};
use std::ops::Range;

const LIST_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml";
/// "No Style, No Grid" and "No Style, Table Grid". They only use the colour
/// of the text, which any other text without a colour takes from the slide too.
const PLAIN: [&str; 2] = [
    "{2D5ABB26-0587-4C30-8999-92F81FD0307C}",
    "{5940675A-B579-460E-94D1-54222C63F5DA}",
];

/// Where some XML names the styles of its tables. It can be a part of a file,
/// without the names that are declared around it.
fn named(xml: &str) -> Vec<Range<usize>> {
    const TAG: &str = "tableStyleId";
    let mut out = vec![];
    for (at, _) in xml.match_indices(TAG) {
        let open = xml[..at]
            .rfind('<')
            .map_or("/", |start| &xml[start + 1..at]);
        // Words of a text, or the end of the element.
        if !(open.is_empty() || open.ends_with(':')) || open.contains(['/', '>', ' ']) {
            continue;
        }
        let rest = at + TAG.len();
        let Some(close) = xml[rest..].find('>').map(|i| rest + i) else {
            continue;
        };
        let start = close + 1;
        let Some(end) = xml[start..].find('<').map(|i| start + i) else {
            continue;
        };
        let id = xml[start..end].trim();
        if xml[rest..close].ends_with('/') || id.is_empty() {
            continue;
        }
        let from = start + xml[start..end].find(id).unwrap_or(0);
        out.push(from..from + id.len());
    }
    out
}

/// A number for a style, always the same for the same style.
fn number(style: &str) -> String {
    let mut n: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    for byte in style.bytes() {
        n = (n ^ u128::from(byte)).wrapping_mul(0x0100_0000_0000_0000_0000_013b);
    }
    // The bits that say that it is made up.
    n = n & !(0xf << 76) | 4 << 76;
    n = n & !(0b11 << 62) | 0b10 << 62;
    let hex = format!("{n:032X}");
    let [a, b, c, d, e] = [0..8, 8..12, 12..16, 16..20, 20..32].map(|part| &hex[part]);
    format!("{{{a}-{b}-{c}-{d}-{e}}}")
}

/// Whether two elements say the same, with other prefixes maybe.
fn alike(a: N, b: N) -> bool {
    let inside = |n: N<'_>| {
        n.children()
            .filter(|n| n.is_element() || n.text().is_some_and(|text| !text.trim().is_empty()))
            .count()
    };
    let names = |n: N<'_>| {
        let mut all: Vec<_> = n
            .attributes()
            .map(|a| {
                (
                    a.namespace().unwrap_or("").to_owned(),
                    a.name().to_owned(),
                    a.value().to_owned(),
                )
            })
            .collect();
        all.sort_unstable();
        all
    };
    let real = |n: &N<'_>| n.is_element() || n.text().is_some_and(|text| !text.trim().is_empty());
    a.tag_name() == b.tag_name()
        && a.is_element() == b.is_element()
        && (a.is_element() || a.text() == b.text())
        && names(a) == names(b)
        && inside(a) == inside(b)
        && a.children()
            .filter(real)
            .zip(b.children().filter(real))
            .all(|(a, b)| alike(a, b))
}

fn find<'a>(list: N<'a>, id: &str) -> Option<N<'a>> {
    list.children()
        .find(|n| n.tag() == "tblStyle" && plain(*n, "styleId").eq_ignore_ascii_case(id))
}

/// Take a picture the file does not have out of a style: the whole filling, or
/// the part for other programs that names it.
fn without(patch: &mut Patch, n: N, style: N) {
    let outer = if n.tag() == "blip" { "fill" } else { "ext" };
    let whole = n
        .ancestors()
        .take_while(|up| *up != style)
        .find(|up| up.tag() == outer);
    match whole {
        Some(whole) => patch.remove(whole),
        None => {
            for a in n.attributes() {
                if a.namespace()
                    .is_some_and(|ns| ns.ends_with("/relationships"))
                {
                    patch.replace(a.range(), "");
                }
            }
        }
    }
}

/// A style with all the names it uses, for the list of another presentation.
fn alone(text: &str, style: N, patch: &mut Patch) {
    let tag = text[style.range()].split('>').next().unwrap_or("");
    for ns in style.namespaces() {
        let (declared, used) = match ns.name() {
            Some("xml") => continue,
            Some(name) => (
                tag.contains(&format!("xmlns:{name}=")),
                text[style.range()].contains(&format!("{name}:")),
            ),
            None => (tag.contains("xmlns="), true),
        };
        if used && !declared {
            patch.declare(style, ns.name(), ns.uri());
        }
    }
}

impl<'a> Package<'a> {
    /// The list of table styles of this presentation. One without it gets an
    /// empty one.
    fn style_list(&mut self) -> Result<String> {
        let mut rels = relations(&self.parts, PRESENTATION)?;
        let known = rels
            .iter()
            .find(|rel| role(&rel.kind) == "tableStyles")
            .and_then(|rel| rel.part.clone())
            .filter(|path| self.parts.contains_key(path));
        if let Some(path) = known {
            return Ok(path);
        }
        rels.retain(|rel| role(&rel.kind) != "tableStyles");
        let path = "ppt/tableStyles.xml".to_owned();
        if !self.parts.contains_key(&path) {
            let list = crate::write::no_table_styles();
            self.write(&path, list, LIST_TYPE);
        }
        rels.push(Rel {
            id: format!("rId{}", next_id(&rels)),
            kind: office("tableStyles"),
            target: String::new(),
            external: false,
            part: Some(path.clone()),
        });
        self.set_relations(PRESENTATION, &rels)?;
        Ok(path)
    }

    /// The tables in `xml`, which comes from `deck`, with the numbers their
    /// styles have in this presentation. With a `theme` the styles go on to
    /// look as they do there.
    pub(super) fn dress_tables(
        &mut self,
        xml: String,
        deck: &'a Deck,
        theme: Option<(&str, &Theme)>,
    ) -> Result<String> {
        if self.is_base(deck) && theme.is_none() {
            return Ok(xml);
        }
        let mut out = String::new();
        let mut at = 0;
        for range in named(&xml) {
            let id = &xml[range.clone()];
            let key = (
                deck.key(),
                theme.map_or(String::new(), |(path, _)| path.to_owned()),
                id.to_ascii_uppercase(),
            );
            let new = match self.styles.get(&key) {
                Some(known) => known.clone(),
                None => {
                    let new = self.bring_style(deck, id, theme.map(|(_, theme)| theme))?;
                    self.styles.insert(key, new.clone());
                    new
                }
            };
            out.push_str(&xml[at..range.start]);
            match new {
                Some(new) => out.push_str(&new),
                None => {
                    // PowerPoint knows this one by its number, and gives it the
                    // colours of the theme it is in.
                    if theme.is_some() && !PLAIN.iter().any(|known| known.eq_ignore_ascii_case(id))
                    {
                        self.lose(LossKind::TableStyles, format!("style {id}"));
                    }
                    out.push_str(id);
                }
            }
            at = range.end;
        }
        out.push_str(&xml[at..]);
        Ok(out)
    }

    /// A number for a relationship of a part, which nothing in it names yet.
    fn free_id(&self, path: &str, rels: &[Rel]) -> String {
        let text = self.parts.get(path).map_or("".into(), |bytes| {
            String::from_utf8_lossy(bytes).into_owned()
        });
        let used =
            |id: &String| text.contains(&format!("\"{id}\"")) || text.contains(&format!("'{id}'"));
        (next_id(rels)..)
            .map(|n| format!("rId{n}"))
            .find(|id| !used(id))
            .unwrap_or_default()
    }

    /// Put a style of `deck` into the list, and tell its number here. None when
    /// the file does not say how it looks.
    fn bring_style(
        &mut self,
        deck: &'a Deck,
        id: &str,
        theme: Option<&Theme>,
    ) -> Result<Option<String>> {
        let from = deck.parts().context("not a PowerPoint presentation")?;
        let list = relations(from, PRESENTATION)?
            .into_iter()
            .find(|rel| role(&rel.kind) == "tableStyles")
            .and_then(|rel| rel.part)
            .unwrap_or_else(|| "ppt/tableStyles.xml".into());
        if !from.contains_key(&list) {
            return Ok(None);
        }
        let doc = self.doc(deck, &list)?;
        let Some(style) = find(doc.root_element(), id) else {
            return Ok(None);
        };
        let here = self.style_list()?;

        let mut patch = Patch::new(doc.input_text());
        alone(doc.input_text(), style, &mut patch);
        // The background of a table can be a picture. A damaged list of
        // relationships leads nowhere.
        let theirs = relations(from, &list).unwrap_or_default();
        let mut rels = relations(&self.parts, &here).unwrap_or_default();
        let base = self.is_base(deck);
        for n in style.descendants() {
            for (range, id) in rel_ids(n) {
                let found = theirs.iter().find(|rel| rel.id == id);
                let part = match found {
                    Some(rel) => self.place(deck, rel, &mut Copies::new())?,
                    None => None,
                };
                let Some(rel) = found.filter(|rel| rel.external || part.is_some()) else {
                    // Here the number could lead to another picture.
                    if !base {
                        without(&mut patch, n, style);
                    }
                    continue;
                };
                let known = rels
                    .iter()
                    .find(|known| known.kind == rel.kind && known.part == part);
                let id = match known {
                    Some(known) if part.is_some() => known.id.clone(),
                    _ => {
                        let id = self.free_id(&here, &rels);
                        rels.push(Rel {
                            id: id.clone(),
                            part,
                            ..rel.clone()
                        });
                        id
                    }
                };
                patch.replace(range, id);
            }
        }
        if let Some(theme) = theme {
            recolor(&mut patch, style, theme);
        }
        let xml = patch.finish(style.range());

        let parts = self.parts.clone();
        let own = parse(&parts, &here)?;
        let root = own.root_element();
        let new = roxmltree::Document::parse(&xml)?;
        let new = new.root_element();
        let own_colors = theme.is_some()
            && style
                .descendants()
                .any(|n| n.tag() == "schemeClr" && plain(n, "val") != "phClr");
        let same = find(root, id);
        let (id, xml) = match same {
            Some(same) if alike(same, new) => {
                return Ok(Some(plain(same, "styleId").to_owned()));
            }
            // PowerPoint has its own idea of the styles it knows by number, so
            // one in other colours needs another.
            None if !own_colors => (id.to_owned(), xml),
            _ => {
                let number = number(&xml);
                if find(root, &number).is_some() {
                    return Ok(Some(number));
                }
                let mut patch = Patch::new(&xml);
                patch.attr(new, "styleId", Some(&number));
                let xml = patch.finish(0..xml.len());
                (number, xml)
            }
        };
        let mut patch = Patch::new(own.input_text());
        patch.append(root, &xml);
        let list = patch.finish(0..own.input_text().len());
        self.write(&here, list, LIST_TYPE);
        self.set_relations(&here, &rels)?;
        Ok(Some(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_are_named_by_elements_only() {
        let xml = "<a:tblPr><a:tableStyleId>{A}</a:tableStyleId></a:tblPr><a:t>a tableStyleId</a:t>\
                   <tableStyleId x=\"1\"> {B}\n</tableStyleId><a:tableStyleId/><a:t>:tableStyleId></a:t>";
        let found: Vec<_> = named(xml).into_iter().map(|range| &xml[range]).collect();
        assert_eq!(found, ["{A}", "{B}"]);
    }

    #[test]
    fn numbers_are_guids_and_differ() {
        let mut all: Vec<_> = (0..200).map(|i| number(&format!("<s n='{i}'/>"))).collect();
        assert_eq!(all[0], number("<s n='0'/>"));
        for id in &all {
            let parts: Vec<_> = id.trim_matches(['{', '}']).split('-').collect();
            assert_eq!(
                parts.iter().map(|p| p.len()).collect::<Vec<_>>(),
                [8, 4, 4, 4, 12]
            );
            assert!(parts[2].starts_with('4') && parts[3].starts_with(['8', '9', 'A', 'B']));
        }
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 200);
    }

    #[test]
    fn the_same_style_can_be_written_in_two_ways() {
        let read = |xml| roxmltree::Document::parse(xml).unwrap();
        let a = read("<a:s xmlns:a='u' x='1' y='2'>\n <a:b/></a:s>");
        let b = read("<s xmlns='u' y='2' x='1'><b/></s>");
        let c = read("<s xmlns='u' y='2' x='1'><b z='1'/></s>");
        assert!(alike(a.root_element(), b.root_element()));
        assert!(!alike(a.root_element(), c.root_element()));
    }
}
