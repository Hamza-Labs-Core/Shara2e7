// SPDX-License-Identifier: MPL-2.0
//! What a title or list has from its layout and master. On another slide or in
//! a group it is an ordinary text box, which has nobody to ask, so the
//! settings of its box and the looks of its levels go along with it.
use super::{
    package::{NS_A, rel_ids},
    patch::escape,
};
use crate::{Element, N, edit::TextParagraph, loss::LossKind};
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

/// The first places a level is asked about are in the object itself: the look
/// of the level, and the one of all levels.
const OWN: usize = 2;
const MARKS: [&str; 4] = ["buNone", "buAutoNum", "buChar", "buBlip"];

/// `bodies` has the text of an object, its layout and its master. `looks`
/// tells where a level gets its look from. Both have the closest first.
pub(crate) fn worn<'a>(
    bodies: [N<'a>; 3],
    looks: impl Fn(usize) -> Vec<N<'a>>,
    lines: Option<&[TextParagraph]>,
) -> Worn {
    let mut lost = vec![];
    let frames = bodies.map(|body| body.child("bodyPr"));
    let mut inside = children(&frames, 1, FRAME, false, &mut lost);
    let more = frames[0].child("extLst");
    if more.is_element() {
        inside.push_str(raw(more));
    }
    let frame = element("bodyPr", &frames, &inside);

    let mut levels = String::new();
    let all = bodies[0].child("lstStyle").child("defPPr");
    if all.is_element() {
        levels.push_str(raw(all));
    }
    for level in 0..9 {
        let looks = looks(level);
        let letters: Vec<_> = looks.iter().map(|look| look.child("defRPr")).collect();
        let mut left = vec![];
        let picture = leaves_picture(&looks);
        if picture {
            left.push(LossKind::Lists);
        }
        let mut inside = children(&looks, OWN, PARAGRAPH, picture, &mut left);
        if letters.iter().any(Node::is_element) {
            let paint = children(&letters, OWN, LETTERS, false, &mut left);
            inside.push_str(&element("defRPr", &letters, &paint));
        }
        if looks.iter().any(Node::is_element) {
            levels.push_str(&element(&format!("lvl{}pPr", level + 1), &looks, &inside));
        }
        // Nobody misses it on a level without a line that shows it.
        left.retain(|kind| {
            lines.is_none_or(|lines| {
                lines.iter().any(|line| {
                    usize::from(line.list.level()) == level
                        && (*kind != LossKind::Lists || line.list.inherits())
                        && !line.plain_text().trim().is_empty()
                })
            })
        });
        lost.append(&mut left);
    }
    lost.sort_unstable();
    lost.dedup();
    Worn {
        frame,
        levels: element("lstStyle", &[], &levels),
        lost,
    }
}

/// Whether the mark of a level is a picture that stays in another part.
fn leaves_picture(looks: &[N]) -> bool {
    let marks = looks.iter().enumerate().find_map(|(i, look)| {
        let mark = look.children().find(|n| MARKS.contains(&n.tag()))?;
        Some((i, mark))
    });
    marks.is_some_and(|(i, mark)| i >= OWN && mark.tag() == "buBlip" && leads_away(mark))
}

fn leads_away(n: N) -> bool {
    n.descendants().any(|n| rel_ids(n).next().is_some())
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
        // A line of a layout says on which level it is. A level does not.
        let new = a.name() != "lvl" && !known.contains(&a.name());
        if a.namespace().is_none() && new {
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

/// What is inside of an element. The first `own` layers are in the same part as
/// the object. With `bullet` it gets the usual one, whatever the layers say.
fn children(
    layers: &[N],
    own: usize,
    order: Order,
    bullet: bool,
    lost: &mut Vec<LossKind>,
) -> String {
    let mut out = String::new();
    for kinds in order {
        if bullet && kinds.contains(&"buFont") {
            out.push_str(r#"<a:buFont typeface="Arial"/>"#);
            continue;
        }
        if bullet && kinds.contains(&"buChar") {
            out.push_str(r#"<a:buChar char="•"/>"#);
            continue;
        }
        let found = layers.iter().enumerate().find_map(|(i, layer)| {
            let mut all = layer.children().filter(Node::is_element);
            Some((i, all.find(|n| kinds.contains(&n.tag()))?))
        });
        match found {
            // Its own is in the same part, with everything it leads to.
            Some((i, n)) if i < own => out.push_str(raw(n)),
            Some((_, n)) if leads_away(n) => lost.push(LossKind::TextEffects),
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
    use crate::keep::NS_R;
    use roxmltree::Document;

    /// Where a level is asked, without the examples of a layout.
    fn looks<'a>([own, layout, master, style]: [N<'a>; 4]) -> impl Fn(usize) -> Vec<N<'a>> {
        move |level| {
            let tag = format!("lvl{}pPr", level + 1);
            let list = own.child("lstStyle");
            let mut all = vec![list.child(&tag), list.child("defPPr")];
            all.extend([layout, master].map(|body| body.child("lstStyle").child(&tag)));
            all.push(style.child(&tag));
            all
        }
    }

    #[test]
    fn a_picture_bullet_of_the_master_becomes_the_usual_one() {
        let own = format!(
            r#"<a:b xmlns:a="{NS_A}"><a:bodyPr/><a:lstStyle><a:defPPr algn="r"><a:spcAft><a:spcPts val="3"/></a:spcAft></a:defPPr></a:lstStyle></a:b>"#
        );
        let style = format!(
            r#"<x:b xmlns:x="{NS_A}" xmlns:r="{NS_R}"><x:lvl1pPr algn="l"><x:buFont typeface="Wingdings"/><x:buBlip><x:blip r:embed="rId9"/></x:buBlip></x:lvl1pPr></x:b>"#
        );
        let none = format!(r#"<x:b xmlns:x="{NS_A}"/>"#);
        let files = [own, none, style];
        let docs = files.each_ref().map(|xml| Document::parse(xml).unwrap());
        let [own, none, style] = [0, 1, 2].map(|i| docs[i].root_element());
        let bodies = [own, none, none];
        let known = worn(bodies, looks([own, none, none, style]), None);
        assert!(known.levels.starts_with(
            r#"<a:lstStyle><a:defPPr algn="r"><a:spcAft><a:spcPts val="3"/></a:spcAft></a:defPPr><a:lvl1pPr algn="r"><a:spcAft><a:spcPts val="3"/></a:spcAft><a:buFont typeface="Arial"/><a:buChar char="•"/></a:lvl1pPr><a:lvl2pPr algn="r">"#
        ));
        assert_eq!(known.lost, [LossKind::Lists]);
        // Nobody sees it when no line is on that level.
        let unseen = worn(bodies, looks([own, none, none, style]), Some(&[]));
        assert_eq!((unseen.levels, unseen.lost), (known.levels, vec![]));
    }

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
        let chain = looks([own, layout, master, style]);
        let worn = worn([own, layout, master], chain, None);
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
