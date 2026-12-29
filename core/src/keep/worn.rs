// SPDX-License-Identifier: MPL-2.0
//! What a title or list has from its layout and master. On another slide or in
//! a group it is an ordinary text box, which has nobody to ask, so the
//! settings of its box and the looks of its levels go along with it.
use super::{
    package::{NS_A, rel_ids},
    patch::{Patch, escape},
};
use crate::{Element, N, edit::TextParagraph, loss::LossKind};
use anyhow::Result;
use roxmltree::{Document, Node};
use std::fmt::Write as _;

pub(crate) struct Worn {
    /// The `bodyPr`: margins, position, fit, columns, turned text.
    pub(super) frame: String,
    /// The `lstStyle`: spacing, indents, bullets and letters of each level.
    pub(super) levels: String,
    /// The whole outline, when the layout or master says something about it:
    /// its dashes, corners and ends.
    pub(super) line: Option<String>,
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

/// The mutually exclusive choices of an outline, in schema order.
const LINE: Order = &[
    &["noFill", "solidFill", "gradFill", "pattFill"],
    &["prstDash", "custDash"],
    &["round", "bevel", "miter"],
    &["headEnd"],
    &["tailEnd"],
];

const MARKS: [&str; 4] = ["buNone", "buAutoNum", "buChar", "buBlip"];

/// `bodies` has the text of an object, its layout and its master, and `style`
/// is what the master says about all texts of that kind.
/// `edited` is what somebody changed in its box since it was opened.
pub(crate) fn worn<'a>(
    bodies: [N<'a>; 3],
    style: N<'a>,
    lines: Option<&[TextParagraph]>,
    (mut edited, fit): (Vec<(&str, String)>, Option<String>),
) -> Worn {
    let mut lost = vec![];
    let frames = bodies.map(|body| body.child("bodyPr"));
    let mut inside = children(&frames, &FRAME[..1], false, &mut lost);
    match fit {
        Some(fit) => inside.push_str(&fit),
        None => inside.push_str(&children(&frames, &FRAME[1..2], false, &mut lost)),
    }
    inside.push_str(&children(&frames, &FRAME[2..], false, &mut lost));
    let more = frames[0].child("extLst");
    if more.is_element() {
        inside.push_str(raw(more));
    }
    // Office does not know these two. What the object says itself is kept.
    let anchor = frames.iter().position(|n| !n.a("anchor").is_empty());
    if let Some(from) = anchor.filter(|from| *from > 0)
        && matches!(frames[from].a("anchor"), "just" | "dist")
        && !edited.iter().any(|(name, _)| *name == "anchor")
    {
        edited.push(("anchor", "t".into()));
    }
    let frame = element_with("bodyPr", &edited, &frames, &inside);

    let [own, layout, master] = bodies.map(|body| body.child("lstStyle"));
    let lists = [own, layout, master, style];
    let mut levels = String::new();
    // What is said about all levels, and then about each.
    for level in [None].into_iter().chain((0..9).map(Some)) {
        let tag = level.map_or("defPPr".into(), |i: usize| format!("lvl{}pPr", i + 1));
        let looks = lists.map(|list| list.child(&tag));
        if !looks.iter().any(Node::is_element) {
            continue;
        }
        let mut left = vec![];
        let picture = leaves_picture(&looks);
        if picture {
            left.push(LossKind::Lists);
        }
        let mut inside = children(&looks, PARAGRAPH, picture, &mut left);
        let letters = looks.map(|look| look.child("defRPr"));
        if letters.iter().any(Node::is_element) {
            let paint = children(&letters, LETTERS, false, &mut left);
            inside.push_str(&element("defRPr", &letters, &paint));
        }
        levels.push_str(&element(&tag, &looks, &inside));
        // Nobody misses it on a level without a line that shows it.
        left.retain(|kind| {
            lines.is_none_or(|lines| {
                lines.iter().any(|line| {
                    level.is_none_or(|level| usize::from(line.list.level()) == level)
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
        line: None,
        lost,
    }
}

impl Worn {
    /// `lines` has the outline of an object, of its layout and of its master.
    pub(crate) fn dress_line(
        &mut self,
        lines: [N; 3],
        stroke: Option<([u8; 4], f32)>,
        same_ink: bool,
    ) {
        let gradient = lines
            .iter()
            .flat_map(|line| line.children())
            .find(|n| LINE[0].contains(&n.tag()))
            .is_some_and(|n| n.tag() == "gradFill")
            && same_ink;
        if !gradient && !lines[1..].iter().any(Node::is_element) {
            return;
        }
        let width = stroke.map(|(_, width)| ("w", crate::write::line_width(width).to_string()));
        let mut inside = if gradient {
            tracing::trace!("keeping a placeholder outline gradient");
            children(&lines, &LINE[..1], false, &mut self.lost)
        } else {
            super::content::line_paint(stroke)
        };
        inside.push_str(&children(&lines, &LINE[1..], false, &mut self.lost));
        let more = lines[0].child("extLst");
        if more.is_element() {
            inside.push_str(raw(more));
        }
        self.line = Some(element_with("ln", width.as_slice(), &lines, &inside));
    }
}

/// Solid lines already get their colour from the object's line reference.
/// Keep an explicit absence of paint or a gradient with its stop transforms.
pub(crate) fn line_of_theme(line: N) -> String {
    let order = if line.child("solidFill").is_element() {
        &LINE[1..]
    } else {
        LINE
    };
    let inside = children(&[none(line), line], order, false, &mut vec![]);
    let name = [("xmlns:a", NS_A.to_owned())];
    element_with("ln", &name, &[line], &inside)
}

fn none(n: N<'_>) -> N<'_> {
    n.document().root()
}

/// Write what the lines of its theme say about the lines of an object: how
/// wide they are, their dashes, corners and ends. In another theme the same
/// number stands for another line. What an object says itself stays.
pub(super) fn keep_theme_lines(
    patch: &mut Patch,
    object: N,
    theme: &[String],
    colours: &crate::paint::Theme,
) -> Result<()> {
    for n in object.descendants() {
        let reference = n.child("style").child("lnRef");
        let named = reference.num("idx", 0.);
        let pr = n.child("spPr");
        let Some(xml) = (named >= 1.)
            .then(|| theme.get(named as usize - 1))
            .flatten()
        else {
            continue;
        };
        if !pr.is_element() {
            continue;
        }
        let doc = Document::parse(xml)?;
        let mut line = doc.root_element();
        let own = pr.child("ln");
        let resolved;
        let painted;
        if line.child("gradFill").is_element() || line.child("pattFill").is_element() {
            // The patch for the object cannot reach XML inserted by this patch.
            let mut paint = Patch::new(xml);
            super::slide::recolor(&mut paint, line, colours);
            if let Some([r, g, b, a]) = colours.color(reference) {
                for stop in line
                    .descendants()
                    .filter(|n| n.tag() == "schemeClr" && n.a("val") == "phClr")
                {
                    paint.rename(stop, "a:srgbClr");
                    paint.attr(stop, "val", Some(&format!("{r:02X}{g:02X}{b:02X}")));
                    if a != 255 {
                        let alpha = (u32::from(a) * 100000 + 127) / 255;
                        let xml = format!(r#"<a:alpha val="{alpha}"/>"#);
                        if let Some(first) = stop.children().find(Node::is_element) {
                            paint.before(first, &xml);
                        } else {
                            paint.append(stop, &xml);
                        }
                    }
                }
            }
            resolved = paint.finish(line.range());
            painted = Document::parse(&resolved)?;
            line = painted.root_element();
        }
        tracing::trace!(
            own = own.is_element(),
            "carrying source theme line into pasted object"
        );
        if !own.is_element() {
            let inside = children(&[line], LINE, false, &mut vec![]);
            let whole = element("ln", &[line], &inside);
            patch.insert(pr, &super::content::AFTER_LINE, &whole);
            continue;
        }
        for a in line.attributes() {
            if own.attribute(a.name()).is_none() {
                patch.attr(own, a.name(), Some(a.value()));
            }
        }
        for (i, kinds) in LINE.iter().enumerate() {
            if !own.children().any(|n| kinds.contains(&n.tag())) {
                let xml = children(&[line], &LINE[i..=i], false, &mut vec![]);
                let later = [&LINE[i + 1..].concat()[..], &["extLst"]].concat();
                if !xml.is_empty() {
                    patch.insert(own, &later, &xml);
                }
            }
        }
    }
    Ok(())
}

/// Whether the mark of a level is a picture that stays in another part.
fn leaves_picture(looks: &[N]) -> bool {
    let marks = looks.iter().enumerate().find_map(|(i, look)| {
        let mark = look.children().find(|n| MARKS.contains(&n.tag()))?;
        Some((i, mark))
    });
    marks.is_some_and(|(i, mark)| i > 0 && mark.tag() == "buBlip" && leads_away(mark))
}

fn leads_away(n: N) -> bool {
    n.descendants().any(|n| rel_ids(n).next().is_some())
}

fn raw<'a>(n: N<'a>) -> &'a str {
    &n.document().input_text()[n.range()]
}

/// An element with the attributes of all layers. The closest one decides.
fn element(tag: &str, layers: &[N], inside: &str) -> String {
    element_with(tag, &[], layers, inside)
}

/// The same with some attributes that come before those of the layers.
fn element_with(tag: &str, own: &[(&str, String)], layers: &[N], inside: &str) -> String {
    let mut out = format!("<a:{tag}");
    let mut known = vec![];
    for (name, value) in own {
        known.push(*name);
        let _ = write!(out, r#" {name}="{}""#, escape(value));
    }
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

/// What is inside of an element. The first layer is in the same part as the
/// object. With `bullet` it gets the usual one, whatever the layers say.
fn children(layers: &[N], order: Order, bullet: bool, lost: &mut Vec<LossKind>) -> String {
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
            Some((0, n)) => out.push_str(raw(n)),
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
        let known = worn(bodies, style, None, (vec![], None));
        // What the object says about all levels does not come before the level.
        assert_eq!(
            known.levels,
            r#"<a:lstStyle><a:defPPr algn="r"><a:spcAft><a:spcPts val="3"/></a:spcAft></a:defPPr><a:lvl1pPr algn="l"><a:buFont typeface="Arial"/><a:buChar char="•"/></a:lvl1pPr></a:lstStyle>"#
        );
        assert_eq!(known.lost, [LossKind::Lists]);
        // Nobody sees it when no line is on that level.
        let unseen = worn(bodies, style, Some(&[]), (vec![], None));
        assert_eq!((unseen.levels, unseen.lost), (known.levels, vec![]));
    }

    #[test]
    fn a_position_that_office_does_not_know_does_not_go_along() {
        let own = format!(r#"<a:b xmlns:a="{NS_A}"><a:bodyPr/></a:b>"#);
        let from = own.replace("<a:bodyPr/>", r#"<a:bodyPr anchor="dist"/>"#);
        let docs = [&own, &from].map(|xml| Document::parse(xml).unwrap());
        let [own, from] = docs.each_ref().map(Document::root_element);
        let frame = |bodies| worn(bodies, own, None, (vec![], None)).frame;
        assert_eq!(frame([own, from, own]), r#"<a:bodyPr anchor="t"/>"#);
        assert_eq!(frame([from, own, own]), r#"<a:bodyPr anchor="dist"/>"#);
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
        let worn = worn([own, layout, master], style, None, (vec![], None));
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
