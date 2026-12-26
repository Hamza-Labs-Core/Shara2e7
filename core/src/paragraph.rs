// SPDX-License-Identifier: MPL-2.0
//! The space between the lines of a paragraph, and before and after it.
use crate::{Element, N, keep::Patch, number};
use std::fmt::Write as _;

/// As much as the format allows: 1584 points, and 13200 percent.
const MOST_POINTS: f32 = 158_400.;
const MOST_PERCENT: f32 = 13_200_000.;

/// A space as a file has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    /// In thousandths of a percent of the line.
    Percent(i32),
    /// In hundredths of a point.
    Points(i32),
}

impl Space {
    /// In the pixels of a slide, for letters of this size.
    pub(crate) fn px(self, size: f32) -> f32 {
        match self {
            Self::Percent(part) => size * part as f32 / 100_000.,
            Self::Points(points) => points as f32 / 75.,
        }
    }

    fn read(n: N) -> Option<Self> {
        let value = |name| {
            let n = n.child(name);
            let value = number(n.a("val"), f32::NAN);
            (n.is_element() && value.is_finite()).then_some(value)
        };
        if let Some(points) = value("spcPts") {
            return Some(Self::Points(points.clamp(0., MOST_POINTS) as i32));
        }
        // DrawingML percentages may also be decimal strings with a percent sign.
        let raw = n.child("spcPct").a("val");
        let part = if let Some(percent) = raw.strip_suffix('%') {
            (percent.parse::<f64>().ok()? * 1000.).round() as f32
        } else {
            value("spcPct")?
        };
        part.is_finite()
            .then(|| Self::Percent(part.clamp(0., MOST_PERCENT) as i32))
    }

    fn xml(self, name: &str) -> String {
        let (kind, value) = match self {
            Self::Percent(part) => ("spcPct", part),
            Self::Points(points) => ("spcPts", points),
        };
        format!(r#"<a:{name}><a:{kind} val="{value}"/></a:{name}>"#)
    }
}

/// How far the lines of a paragraph are from each other, and how far it is
/// from the ones around it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spacing {
    pub lines: Space,
    pub before: Space,
    pub after: Space,
}

impl Default for Spacing {
    fn default() -> Self {
        Self {
            lines: Space::Percent(100_000),
            before: Space::Points(0),
            after: Space::Points(0),
        }
    }
}

/// The parts of the properties of a paragraph as they follow each other.
const ORDER: [&str; 17] = [
    "lnSpc",
    "spcBef",
    "spcAft",
    "buClrTx",
    "buClr",
    "buSzTx",
    "buSzPct",
    "buSzPts",
    "buFontTx",
    "buFont",
    "buNone",
    "buAutoNum",
    "buChar",
    "buBlip",
    "tabLst",
    "defRPr",
    "extLst",
];

impl Spacing {
    /// Use the same units and limits in the viewer and the editor.
    pub(crate) fn apply(self, p: &mut crate::typography::Paragraph) {
        p.before = self.before.px(p.size);
        p.after = self.after.px(p.size);
        match self.lines {
            Space::Percent(part) => {
                p.spacing = None;
                p.leading = part as f32 / 100_000.;
            }
            exact => p.spacing = Some(exact.px(p.size)),
        }
    }

    fn parts(self) -> [Space; 3] {
        [self.lines, self.before, self.after]
    }

    /// The parts that are not as in another one.
    fn unlike(self, other: Self) -> impl Iterator<Item = (&'static str, Space)> {
        let both = self.parts().into_iter().zip(other.parts());
        ORDER
            .into_iter()
            .zip(both)
            .filter(|(_, (now, was))| now != was)
            .map(|(name, (now, _))| (name, now))
    }
}

/// `props` are the places the look of a paragraph comes from, its own first.
pub(crate) fn read(props: &[N]) -> Spacing {
    let of = |name| {
        let mut all = props.iter().map(|n| n.child(name));
        all.find(|n| n.is_element()).and_then(Space::read)
    };
    let usual = Spacing::default();
    Spacing {
        lines: of("lnSpc").unwrap_or(usual.lines),
        before: of("spcBef").unwrap_or(usual.before),
        after: of("spcAft").unwrap_or(usual.after),
    }
}

/// What a paragraph says that was another one, or that gets nothing from a
/// layout: for the start of its properties.
pub(crate) fn fresh(now: Spacing, was: Spacing) -> String {
    let mut out = String::new();
    for (name, space) in now.unlike(was) {
        let _ = write!(out, "{}", space.xml(name));
    }
    out
}

/// Change the spaces of a paragraph that has properties in the file.
pub(crate) fn patch(patch: &mut Patch, pr: N, now: Spacing, was: Spacing) {
    for (name, space) in now.unlike(was) {
        let old = pr.child(name);
        if old.is_element() {
            patch.replace(old.range(), space.xml(name));
            continue;
        }
        let at = ORDER.iter().position(|known| *known == name).unwrap_or(0);
        patch.insert(pr, &ORDER[at + 1..], &space.xml(name));
    }
}

/// Whether a file that is made again says the same with this space.
pub(crate) fn is_written(n: N) -> bool {
    n.parent().is_some_and(|pr| pr.tag() == "pPr")
        && if n.tag() == "tabLst" {
            n.children()
                .filter(|c| c.is_element())
                .enumerate()
                .all(|(i, c)| i < MAX_TAB_STOPS && tab(c).is_some())
        } else {
            Space::read(n).is_some()
        }
}

/// DrawingML allows up to 32 stops per paragraph.
pub const MAX_TAB_STOPS: usize = 32;

/// A DrawingML tab stop in English metric units, from the paragraph origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TabStop {
    pub position: i32,
    pub alignment: TabAlignment,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabAlignment {
    Left,
    Center,
    Right,
    Decimal,
}

fn tab(n: N) -> Option<TabStop> {
    if n.tag() != "tab" {
        return None;
    }
    let position = n.a("pos").parse().ok()?;
    let alignment = match n.a("algn") {
        "l" | "" => TabAlignment::Left,
        "ctr" => TabAlignment::Center,
        "r" => TabAlignment::Right,
        "dec" => TabAlignment::Decimal,
        _ => return None,
    };
    Some(TabStop {
        position,
        alignment,
    })
}

pub(crate) fn tabs(props: &[N]) -> std::sync::Arc<[TabStop]> {
    props
        .iter()
        .map(|p| p.child("tabLst"))
        .find(|n| n.is_element())
        .map(|n| n.children().filter_map(tab).take(MAX_TAB_STOPS).collect())
        .unwrap_or_default()
}

pub(crate) fn tabs_xml(stops: &[TabStop]) -> String {
    let mut out = String::from("<a:tabLst>");
    for stop in stops {
        let alignment = match stop.alignment {
            TabAlignment::Left => "l",
            TabAlignment::Center => "ctr",
            TabAlignment::Right => "r",
            TabAlignment::Decimal => "dec",
        };
        let _ = write!(
            out,
            r#"<a:tab pos="{}" algn="{alignment}"/>"#,
            stop.position
        );
    }
    out.push_str("</a:tabLst>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use roxmltree::Document;

    const NS: &str = r#"xmlns:a="a""#;

    fn changed(inside: &str, change: impl Fn(&mut Spacing)) -> String {
        let xml = if inside.is_empty() {
            format!("<a:pPr {NS}/>")
        } else {
            format!("<a:pPr {NS}>{inside}</a:pPr>")
        };
        let doc = Document::parse(&xml).unwrap();
        let pr = doc.root_element();
        let was = read(&[pr]);
        let mut now = was;
        change(&mut now);
        let mut edits = Patch::new(&xml);
        patch(&mut edits, pr, now, was);
        let out = edits.finish(0..xml.len());
        assert_eq!(read(&[Document::parse(&out).unwrap().root_element()]), now);
        out.replace(&format!(" {NS}"), "")
    }

    #[test]
    fn the_spaces_stand_in_the_order_of_the_format() {
        let all = |s: &mut Spacing| {
            *s = Spacing {
                lines: Space::Percent(150_000),
                before: Space::Points(600),
                after: Space::Percent(20_000),
            }
        };
        let lines = r#"<a:lnSpc><a:spcPct val="150000"/></a:lnSpc>"#;
        let before = r#"<a:spcBef><a:spcPts val="600"/></a:spcBef>"#;
        let after = r#"<a:spcAft><a:spcPct val="20000"/></a:spcAft>"#;
        let old = r#"<a:spcBef><a:spcPts val="100"/></a:spcBef>"#;
        let sign = r#"<a:buClr/><a:buChar char="x"/>"#;
        for (inside, rest) in [("", ""), (old, ""), (sign, sign)] {
            assert_eq!(
                changed(inside, all),
                format!("<a:pPr>{lines}{before}{after}{rest}</a:pPr>"),
            );
        }
        let both = format!("{old}{sign}");
        assert_eq!(
            changed(&both, |s| s.after = Space::Percent(20_000)),
            format!("<a:pPr>{old}{after}{sign}</a:pPr>"),
        );
        assert_eq!(changed(&both, |_| {}), format!("<a:pPr>{both}</a:pPr>"));
    }

    #[test]
    fn a_space_that_says_nothing_is_the_usual_one() {
        for inside in [
            "",
            "<a:lnSpc/>",
            r#"<a:lnSpc><a:spcPct val="x"/></a:lnSpc>"#,
        ] {
            let xml = format!("<a:pPr {NS}>{inside}</a:pPr>");
            let doc = Document::parse(&xml).unwrap();
            assert_eq!(read(&[doc.root_element()]), Spacing::default());
        }
    }
}
