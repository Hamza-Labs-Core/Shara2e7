// SPDX-License-Identifier: MPL-2.0
//! What a title or list has from its layout and master. On another slide or in
//! a group it is an ordinary text box, which has nobody to ask, so the
//! settings of its box and the looks of its levels go along with it.
use super::{
    package::{NS_A, rel_ids},
    patch::escape,
};
use crate::{Element, N, loss::LossKind};
use roxmltree::Node;
use std::fmt::Write as _;

pub(crate) struct Worn {
    /// The `bodyPr`: margins, position, fit, columns, turned text.
    pub(super) frame: String,
    /// The `lstStyle`: spacing, indents, bullets and letters of each level.
    pub(super) levels: String,
    /// What leads to a part of the layout or master, and stays there.
    pub(super) lost: Vec<LossKind>,
}

/// Children in their order. Of several in one line, an element has one.
type Order = &'static [&'static [&'static str]];

const FRAME: Order = &[
    &["prstTxWarp"],
    &["noAutofit", "normAutofit", "spAutoFit"],
    &["scene3d"],
    &["sp3d", "flatTx"],
];

const PARAGRAPH: Order = &[
    &["lnSpc"],
    &["spcBef"],
    &["spcAft"],
    &["buClrTx", "buClr"],
    &["buSzTx", "buSzPct", "buSzPts"],
    &["buFontTx", "buFont"],
    &["buNone", "buAutoNum", "buChar", "buBlip"],
    &["tabLst"],
];

const LETTERS: Order = &[
    &["ln"],
    &[
        "noFill",
        "solidFill",
        "gradFill",
        "blipFill",
        "pattFill",
        "grpFill",
    ],
    &["effectLst", "effectDag"],
    &["highlight"],
    &["uLnTx", "uLn"],
    &["uFillTx", "uFill"],
    &["latin"],
    &["ea"],
    &["cs"],
    &["sym"],
];

/// The text bodies of an object, its layout and its master, the closest first,
/// and the style the master has for texts of this kind.
pub(crate) fn worn(bodies: [N; 3], style: N) -> Worn {
    let mut lost = vec![];
    let frames = bodies.map(|body| body.child("bodyPr"));
    let mut inside = children(&frames, FRAME, &mut lost);
    let more = frames[0].child("extLst");
    if more.is_element() {
        inside.push_str(raw(more));
    }
    let frame = element("bodyPr", &frames, &inside);

    let lists = bodies.map(|body| body.child("lstStyle"));
    let mut levels = String::new();
    for level in 1..=9 {
        let tag = format!("lvl{level}pPr");
        let looks = [lists[0], lists[1], lists[2], style].map(|list| list.child(&tag));
        let letters = looks.map(|look| look.child("defRPr"));
        let mut inside = children(&looks, PARAGRAPH, &mut lost);
        if letters.iter().any(Node::is_element) {
            let paint = children(&letters, LETTERS, &mut lost);
            inside.push_str(&element("defRPr", &letters, &paint));
        }
        if looks.iter().any(Node::is_element) {
            levels.push_str(&element(&tag, &looks, &inside));
        }
    }
    lost.dedup();
    Worn {
        frame,
        levels: element("lstStyle", &[], &levels),
        lost,
    }
}

fn raw<'a>(n: N<'a>) -> &'a str {
    &n.document().input_text()[n.range()]
}

/// An element with the attributes of all layers. The closest one decides.
fn element(tag: &str, layers: &[N], inside: &str) -> String {
    let mut out = format!("<a:{tag}");
    let mut known = vec![];
    let all = layers.iter().filter(|n| n.is_element());
    for a in all.flat_map(|n| n.attributes()) {
        if a.namespace().is_none() && !known.contains(&a.name()) {
            known.push(a.name());
            let _ = write!(out, r#" {}="{}""#, a.name(), escape(a.value()));
        }
    }
    if inside.is_empty() {
        out.push_str("/>");
    } else {
        let _ = write!(out, ">{inside}</a:{tag}>");
    }
    out
}

fn children(layers: &[N], order: Order, lost: &mut Vec<LossKind>) -> String {
    let mut out = String::new();
    for kinds in order {
        let found = layers.iter().enumerate().find_map(|(i, layer)| {
            let mut all = layer.children().filter(Node::is_element);
            Some((i, all.find(|n| kinds.contains(&n.tag()))?))
        });
        match found {
            // Its own is in the same part, with everything it leads to.
            Some((0, n)) => out.push_str(raw(n)),
            Some((_, n)) if n.descendants().any(|n| rel_ids(n).next().is_some()) => {
                lost.push(if n.tag() == "buBlip" {
                    LossKind::Lists
                } else {
                    LossKind::TextEffects
                });
            }
            Some((_, n)) => copy(&mut out, n),
            None => {}
        }
    }
    out
}

/// Write an element of another part, which can have other prefixes.
fn copy(out: &mut String, n: N) {
    let mut inside = String::new();
    for child in n.children() {
        if child.tag_name().namespace() == Some(NS_A) && child.tag() != "extLst" {
            copy(&mut inside, child);
        }
    }
    out.push_str(&element(n.tag(), &[n], &inside));
}

#[cfg(test)]
mod tests {
    use super::*;
    use roxmltree::Document;

    #[test]
    fn the_closest_layer_decides_about_each_thing() {
        let read = |inside: &str| format!(r#"<x:b xmlns:x="{NS_A}">{inside}</x:b>"#);
        let own = format!(
            r#"<a:b xmlns:a="{NS_A}"><a:bodyPr lIns="0"><a:noAutofit/></a:bodyPr><a:lstStyle><a:lvl1pPr algn="ctr"><a:spcBef><a:spcPts val="600"/></a:spcBef></a:lvl1pPr></a:lstStyle></a:b>"#
        );
        let layout = read(
            r#"<x:bodyPr lIns="5" anchor="ctr"><x:normAutofit/></x:bodyPr><x:lstStyle><x:lvl1pPr algn="l" marL="7"><x:lnSpc><x:spcPct val="90000"/></x:lnSpc><x:spcBef><x:spcPts val="1"/></x:spcBef><x:defRPr sz="4000"/></x:lvl1pPr></x:lstStyle>"#,
        );
        let master = read(r#"<x:bodyPr rIns="9" anchor="b"/><x:lstStyle/>"#);
        let style = read(
            r#"<x:lvl1pPr marL="8" indent="-8"><x:buChar char="&amp;"/><x:defRPr sz="10" b="1"><x:latin typeface="+mj-lt"/></x:defRPr></x:lvl1pPr><x:lvl2pPr rtl="1"/>"#,
        );
        let files = [own, layout, master, style];
        let docs: Vec<Document> = files
            .iter()
            .map(|xml| Document::parse(xml).unwrap())
            .collect();
        let [own, layout, master, style] = [0, 1, 2, 3].map(|i| docs[i].root_element());
        let worn = worn([own, layout, master], style);
        assert_eq!(
            worn.frame,
            r#"<a:bodyPr lIns="0" anchor="ctr" rIns="9"><a:noAutofit/></a:bodyPr>"#
        );
        assert_eq!(
            worn.levels,
            r#"<a:lstStyle><a:lvl1pPr algn="ctr" marL="7" indent="-8"><a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:spcBef><a:spcPts val="600"/></a:spcBef><a:buChar char="&amp;"/><a:defRPr sz="4000" b="1"><a:latin typeface="+mj-lt"/></a:defRPr></a:lvl1pPr><a:lvl2pPr rtl="1"/></a:lstStyle>"#
        );
        assert!(worn.lost.is_empty());
    }
}
