// SPDX-License-Identifier: MPL-2.0
//! SmartArt in the parts of a PowerPoint file: the outline, the picture other
//! programs show, and how PowerPoint lays the outline out again.
use super::{Family, Kept, MAX_LEVEL, MAX_NODES, Mark, Node, Part, SmartArt};
use crate::{Box2, Element, N, Parts, keep::escape, write::px_to_emu};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};

pub(crate) const NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const NS_DSP: &str = "http://schemas.microsoft.com/office/drawing/2008/diagram";
/// The relationship from a slide to the picture, which is Microsoft's own.
pub(crate) const DRAWING_RELATION: &str =
    "http://schemas.microsoft.com/office/2007/relationships/diagramDrawing";
/// The style and the colors new diagrams get.
const STYLE_ID: &str = "urn:microsoft.com/office/officeart/2005/8/quickstyle/simple1";
const COLORS_ID: &str = "urn:microsoft.com/office/officeart/2005/8/colors/accent1_2";
/// The number of the outline as a whole, which is nobody's label.
const DOCUMENT: usize = 1;
/// The number of its presentation, which knows the direction.
const PRESENTATION: usize = 2;

/// A style or a set of colors, as the outline names it.
pub(crate) struct Look {
    id: String,
    category: String,
}

impl Look {
    /// The one of a part, or None when it has no name.
    pub(crate) fn read(xml: &[u8]) -> Option<Self> {
        let options = roxmltree::ParsingOptions {
            nodes_limit: 100_000,
            ..Default::default()
        };
        let text = std::str::from_utf8(xml).ok()?;
        let doc = roxmltree::Document::parse_with_options(text, options).ok()?;
        let root = doc.root_element();
        let id = root.a("uniqueId");
        (!id.is_empty()).then(|| Self {
            id: id.to_owned(),
            category: root.child("catLst").child("cat").a("type").to_owned(),
        })
    }

    pub(crate) fn style() -> Self {
        Self {
            id: STYLE_ID.to_owned(),
            category: "simple".to_owned(),
        }
    }

    pub(crate) fn colors() -> Self {
        Self {
            id: COLORS_ID.to_owned(),
            category: "accent1".to_owned(),
        }
    }

    /// What the outline says of it. `kind` is "qs" or "cs".
    fn attributes(&self, kind: &str) -> String {
        let mut s = format!(r#" {kind}TypeId="{}""#, escape(&self.id));
        if !self.category.is_empty() {
            write!(s, r#" {kind}CatId="{}""#, escape(&self.category)).unwrap();
        }
        s
    }
}

/// The layout of a family that new diagrams get.
pub(super) fn layout_id(family: Family) -> &'static str {
    match family {
        Family::Hierarchy => "urn:microsoft.com/office/officeart/2005/8/layout/hierarchy1",
        Family::List => "urn:microsoft.com/office/officeart/2005/8/layout/vList2",
        Family::Process => "urn:microsoft.com/office/officeart/2005/8/layout/process1",
        Family::Cycle => "urn:microsoft.com/office/officeart/2005/8/layout/cycle2",
    }
}

/// The family a layout of PowerPoint belongs to, if it is one of ours.
fn family_of(id: &str) -> Option<Family> {
    let name = id
        .starts_with("urn:microsoft.com/office/officeart/")
        .then(|| id.rsplit_once("layout/"))??
        .1;
    let starts = |names: &[&str]| names.iter().any(|n| name.starts_with(n));
    if starts(&["hierarchy", "orgChart"]) || name.ends_with("OrganizationChart") {
        Some(Family::Hierarchy)
    } else if starts(&["process", "hProcess", "bProcess", "lProcess", "chevron"]) {
        Some(Family::Process)
    } else if name == "default" || starts(&["vList", "hList", "bList", "list"]) {
        Some(Family::List)
    } else if starts(&["cycle"]) {
        Some(Family::Cycle)
    } else {
        None
    }
}

/// Which relationship of the slide leads to the picture, as the outline says.
pub(crate) fn drawing_id<'a>(data: N<'a>) -> &'a str {
    data.find("dataModelExt").a("relId")
}

fn text_of(t: N) -> String {
    t.children()
        .filter(|n| n.tag() == "p")
        .map(|p| {
            p.children()
                .map(|n| match n.tag() {
                    "br" => "\n",
                    "r" | "fld" => n.child("t").text().unwrap_or(""),
                    _ => "",
                })
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

impl SmartArt {
    /// The diagram of an outline part. None when its layout is of another
    /// family, or when the outline says more than we could write again.
    pub(crate) fn read(parts: &Parts, data: &str, layout: &str) -> Option<Self> {
        let part = |path: &str| std::str::from_utf8(parts.get(path)?).ok();
        let options = || roxmltree::ParsingOptions {
            nodes_limit: 100_000,
            ..Default::default()
        };
        let layout = part(layout)?;
        let layout = roxmltree::Document::parse_with_options(layout, options()).ok()?;
        let layout = layout.root_element().attribute("uniqueId")?.to_owned();
        let family = family_of(&layout)?;
        let text = part(data)?;
        let doc = roxmltree::Document::parse_with_options(text, options()).ok()?;
        let root = doc.root_element();
        let points: HashMap<&str, N> = root
            .child("ptLst")
            .children()
            .filter(|n| n.tag() == "pt")
            .map(|n| (n.a("modelId"), n))
            .collect();
        let kind = |n: &N<'_>| match n.a("type") {
            "" => "node".to_owned(),
            kind => kind.to_owned(),
        };
        let start = points.iter().find(|(_, n)| kind(n) == "doc")?.0;
        let mut below: HashMap<&str, Vec<(u32, &str)>> = HashMap::new();
        for link in root
            .child("cxnLst")
            .children()
            .filter(|n| n.tag() == "cxn" && matches!(n.a("type"), "" | "parOf"))
        {
            below
                .entry(link.a("srcId"))
                .or_default()
                .push((link.a("srcOrd").parse().unwrap_or(0), link.a("destId")));
        }
        for children in below.values_mut() {
            children.sort_by_key(|(order, _)| *order);
        }
        let mut nodes = vec![];
        let mut seen = HashSet::from([*start]);
        let mut left: Vec<(usize, &str)> = below
            .get(start)?
            .iter()
            .rev()
            .map(|(_, id)| (0, *id))
            .collect();
        while let Some((level, id)) = left.pop() {
            // A label that is reached twice is no outline: it belongs to two others,
            // or leads back to itself.
            if nodes.len() >= MAX_NODES || level > MAX_LEVEL || !seen.insert(id) {
                return None;
            }
            let point = *points.get(id)?;
            let t = point.child("t");
            // Pictures and links in a diagram have no place in our outline.
            if point.descendants().any(|n| {
                matches!(
                    n.tag(),
                    "blipFill" | "blip" | "hlinkClick" | "hlinkHover" | "oMath" | "oMathPara"
                )
            }) {
                return None;
            }
            let words = text_of(t);
            // Only what can stand in a part of our own.
            let xml = text.get(t.range()).filter(|xml| {
                xml.starts_with("<dgm:t") && {
                    let whole = format!(r#"<x xmlns:dgm="{NS}" xmlns:a="{NS_A}">{xml}</x>"#);
                    roxmltree::Document::parse(&whole).is_ok()
                }
            });
            nodes.push(Node {
                kept: xml.map(|xml| {
                    std::sync::Arc::new(Kept {
                        text: words.clone(),
                        xml: xml.to_owned(),
                    })
                }),
                text: words,
                level,
                assistant: kind(&point) == "asst",
            });
            for (_, child) in below.get(id).into_iter().flatten().rev() {
                left.push((level + 1, *child));
            }
        }
        let labels = points
            .values()
            .filter(|n| matches!(kind(n).as_str(), "node" | "asst"))
            .count();
        if labels != nodes.len() {
            return None;
        }
        let whole = points
            .values()
            .find(|n| kind(n) == "pres" && n.find("dir").is_element());
        let rtl = whole.is_some_and(|n| n.find("dir").a("val") == "rev");
        let art = Self {
            family,
            nodes,
            rtl,
            layout,
            whole: whole
                .map_or(super::WHOLE, |n| n.child("prSet").a("presName"))
                .into(),
        };
        art.validate().ok()?;
        Some(art)
    }

    /// The outline part. `drawing` is the relationship from the slide to the
    /// picture.
    pub(crate) fn data_xml(&self, drawing: &str, style: &Look, colors: &Look) -> String {
        // Every label has a number, and so have the two gaps after it.
        let id = |i: usize| 10 + 3 * i;
        let category = self.family.id();
        let empty =
            r#"<dgm:t><a:bodyPr/><a:lstStyle/><a:p><a:endParaRPr lang="en-US"/></a:p></dgm:t>"#;
        let mut s = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><dgm:dataModel xmlns:dgm="{NS}" xmlns:a="{NS_A}"><dgm:ptLst><dgm:pt modelId="{DOCUMENT}" type="doc"><dgm:prSet loTypeId="{}" loCatId="{category}"{}{}/><dgm:spPr/>{empty}</dgm:pt>"#,
            escape(&self.layout),
            style.attributes("qs"),
            colors.attributes("cs")
        );
        for (i, node) in self.nodes.iter().enumerate() {
            let kind = if node.assistant {
                r#" type="asst""#
            } else {
                ""
            };
            write!(
                s,
                r#"<dgm:pt modelId="{}"{kind}><dgm:prSet/><dgm:spPr/>"#,
                id(i)
            )
            .unwrap();
            match &node.kept {
                Some(kept) if kept.text == node.text => s.push_str(&kept.xml),
                _ => {
                    s.push_str("<dgm:t><a:bodyPr/><a:lstStyle/>");
                    for line in node.text.split('\n') {
                        paragraph(&mut s, line, self.rtl, ("", ""), None);
                    }
                    s.push_str("</dgm:t>");
                }
            }
            s.push_str("</dgm:pt>");
            for (at, kind) in [(1, "parTrans"), (2, "sibTrans")] {
                write!(
                    s,
                    r#"<dgm:pt modelId="{}" type="{kind}" cxnId="{}"><dgm:prSet/><dgm:spPr/>{empty}</dgm:pt>"#,
                    id(i) + at,
                    id(self.nodes.len() + i)
                )
                .unwrap();
            }
        }
        let way = if self.rtl { "rev" } else { "norm" };
        write!(
            s,
            r#"<dgm:pt modelId="{PRESENTATION}" type="pres"><dgm:prSet presAssocID="{DOCUMENT}" presName="{}" presStyleCnt="0"><dgm:presLayoutVars><dgm:dir val="{way}"/><dgm:resizeHandles val="exact"/></dgm:presLayoutVars></dgm:prSet><dgm:spPr/></dgm:pt></dgm:ptLst><dgm:cxnLst>"#,
            escape(&self.whole)
        )
        .unwrap();
        // How many labels already belong to the last label of every level.
        let mut parents = vec![(DOCUMENT, 0)];
        for (i, node) in self.nodes.iter().enumerate() {
            parents.truncate(node.level + 1);
            if let Some((parent, order)) = parents.last_mut() {
                write!(
                    s,
                    r#"<dgm:cxn modelId="{}" srcId="{parent}" destId="{}" srcOrd="{order}" destOrd="0" parTransId="{}" sibTransId="{}"/>"#,
                    id(self.nodes.len() + i),
                    id(i),
                    id(i) + 1,
                    id(i) + 2
                )
                .unwrap();
                *order += 1;
            }
            parents.push((id(i), 0));
        }
        write!(
            s,
            r#"<dgm:cxn modelId="3" type="presOf" srcId="{DOCUMENT}" destId="{PRESENTATION}" srcOrd="0" destOrd="0" presId="{}"/></dgm:cxnLst><dgm:bg/><dgm:whole/><dgm:extLst><a:ext uri="http://schemas.microsoft.com/office/drawing/2008/diagram"><dsp:dataModelExt xmlns:dsp="{NS_DSP}" relId="{}" minVer="http://schemas.openxmlformats.org/drawingml/2006/diagram"/></a:ext></dgm:extLst></dgm:dataModel>"#,
            escape(&self.layout),
            escape(drawing)
        )
        .unwrap();
        s
    }

    /// The picture every program can show, for a frame of this size.
    pub(crate) fn drawing_xml(&self, w: f32, h: f32) -> String {
        let mut s = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><dsp:drawing xmlns:dgm="{NS}" xmlns:dsp="{NS_DSP}" xmlns:a="{NS_A}"><dsp:spTree><dsp:nvGrpSpPr><dsp:cNvPr id="0" name=""/><dsp:cNvGrpSpPr/></dsp:nvGrpSpPr><dsp:grpSpPr/>"#
        );
        for (i, part) in self.parts(w, h).iter().enumerate() {
            self.shape(&mut s, i, part);
        }
        s.push_str("</dsp:spTree></dsp:drawing>");
        s
    }

    fn shape(&self, s: &mut String, number: usize, part: &Part) {
        let place = |tag: &str, b: Box2, turn: f32| {
            let turn = if turn == 0. {
                String::new()
            } else {
                format!(r#" rot="{}""#, (turn * 60000.).round() as i64)
            };
            format!(
                r#"<{tag}{turn}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></{tag}>"#,
                px_to_emu(b.x),
                px_to_emu(b.y),
                px_to_emu(b.w),
                px_to_emu(b.h)
            )
        };
        let accent = |change: &str| {
            format!(
                r#"<a:solidFill><a:schemeClr val="accent1">{change}</a:schemeClr></a:solidFill>"#
            )
        };
        let (fill, line, ink) = match part.mark {
            Mark::Node => (
                accent(""),
                r#"<a:ln w="12700"><a:solidFill><a:schemeClr val="lt1"/></a:solidFill></a:ln>"#
                    .to_owned(),
                "lt1",
            ),
            Mark::Detail => (
                accent(r#"<a:tint val="20000"/>"#),
                "<a:ln><a:noFill/></a:ln>".to_owned(),
                "dk1",
            ),
            Mark::Arrow => (
                accent(r#"<a:tint val="60000"/>"#),
                "<a:ln><a:noFill/></a:ln>".to_owned(),
                "dk1",
            ),
            Mark::Line => (
                "<a:noFill/>".to_owned(),
                format!(
                    r#"<a:ln w="19050">{}</a:ln>"#,
                    accent(r#"<a:shade val="60000"/>"#)
                ),
                "dk1",
            ),
        };
        write!(
            s,
            r#"<dsp:sp modelId="{}"><dsp:nvSpPr><dsp:cNvPr id="0" name=""/><dsp:cNvSpPr/></dsp:nvSpPr><dsp:spPr>{}<a:prstGeom prst="{}"><a:avLst/></a:prstGeom>{fill}{line}</dsp:spPr>"#,
            1000 + number,
            place("a:xfrm", part.bounds, part.turn),
            part.shape
        )
        .unwrap();
        if !part.lines.is_empty() {
            let size = (part.size * 75.).round() as u32;
            s.push_str(r#"<dsp:txBody><a:bodyPr wrap="square" lIns="45720" tIns="45720" rIns="45720" bIns="45720" anchor="ctr" anchorCtr="0"><a:noAutofit/></a:bodyPr><a:lstStyle/>"#);
            for (node, level) in &part.lines {
                let bullet = part.mark == Mark::Detail || *level > 0;
                let step =
                    114300 + 114300 * level.saturating_sub(usize::from(part.mark == Mark::Node));
                let look = if part.mark == Mark::Detail {
                    format!(
                        r#" marL="{step}" indent="-114300" algn="{}""#,
                        if self.rtl { "r" } else { "l" }
                    )
                } else {
                    r#" algn="ctr""#.to_owned()
                };
                for line in self.nodes[*node].text.split('\n') {
                    let mark = if bullet && !line.is_empty() {
                        r#"<a:buChar char="•"/>"#
                    } else {
                        "<a:buNone/>"
                    };
                    paragraph(s, line, self.rtl, (&look, mark), Some((size, ink)));
                }
            }
            write!(
                s,
                "</dsp:txBody>{}",
                place("dsp:txXfrm", part.bounds, part.turn)
            )
            .unwrap();
        }
        s.push_str("</dsp:sp>");
    }
}

/// One line of a label: how it stands and its bullet, and the size and the
/// color of its letters.
fn paragraph(
    s: &mut String,
    text: &str,
    rtl: bool,
    (look, mark): (&str, &str),
    letters: Option<(u32, &str)>,
) {
    let arabic = crate::chart::arabic(text);
    let lang = if arabic { "ar-SA" } else { "en-US" };
    let (size, color) = letters.map_or_else(Default::default, |(size, ink)| {
        (
            format!(r#" sz="{size}""#),
            format!(r#"<a:solidFill><a:schemeClr val="{ink}"/></a:solidFill>"#),
        )
    });
    write!(
        s,
        r#"<a:p><a:pPr{look} rtl="{}">{mark}</a:pPr>"#,
        u8::from(rtl || arabic)
    )
    .unwrap();
    if text.is_empty() {
        write!(s, r#"<a:endParaRPr lang="{lang}"{size}/>"#).unwrap();
    } else {
        write!(
            s,
            r#"<a:r><a:rPr lang="{lang}"{size}>{color}</a:rPr><a:t>{}</a:t></a:r>"#,
            escape(text)
        )
        .unwrap();
    }
    s.push_str("</a:p>");
}

/// How text shrinks when a box gets too small for it.
const SHRINK: &str =
    r#"<dgm:ruleLst><dgm:rule type="primFontSz" val="5" fact="NaN" max="NaN"/></dgm:ruleLst>"#;
const NO_SHAPE: &str = "<dgm:shape><dgm:adjLst/></dgm:shape>";
const BOX: &str = r#"<dgm:shape type="roundRect"><dgm:adjLst/></dgm:shape>"#;

/// One of two ways to lay out, by the direction of the diagram.
fn directed(name: &str, kind: &str, forward: &str, back: &str) -> String {
    format!(
        r#"<dgm:choose name="{name}"><dgm:if name="{name}If" func="var" arg="dir" op="equ" val="norm"><dgm:alg type="{kind}">{forward}</dgm:alg></dgm:if><dgm:else name="{name}Else"><dgm:alg type="{kind}">{back}</dgm:alg></dgm:else></dgm:choose>"#
    )
}

impl SmartArt {
    /// How PowerPoint lays the outline out again when somebody edits it there.
    pub(crate) fn layout_xml(&self) -> String {
        let vars = r#"<dgm:varLst><dgm:dir/><dgm:resizeHandles val="exact"/></dgm:varLst>"#;
        let from = |side: &str| format!(r#"<dgm:param type="linDir" val="{side}"/>"#);
        // A box with a label and what belongs to it.
        let node = format!(
            r#"<dgm:layoutNode name="node" styleLbl="node1"><dgm:varLst><dgm:bulletEnabled val="1"/></dgm:varLst><dgm:alg type="tx"/>{BOX}<dgm:presOf axis="desOrSelf" ptType="node"/><dgm:constrLst/>{SHRINK}</dgm:layoutNode>"#
        );
        let arrows = format!(
            r#"<dgm:forEach name="arrows" axis="followSib" ptType="sibTrans" cnt="1"><dgm:layoutNode name="sibTrans" styleLbl="sibTrans2D1"><dgm:alg type="conn"><dgm:param type="begPts" val="auto"/><dgm:param type="endPts" val="auto"/></dgm:alg><dgm:shape type="conn"><dgm:adjLst/></dgm:shape><dgm:presOf axis="self"/><dgm:constrLst><dgm:constr type="h" refType="w" fact="0.62"/><dgm:constr type="connDist"/><dgm:constr type="begPad" refType="connDist" fact="0.25"/><dgm:constr type="endPad" refType="connDist" fact="0.22"/></dgm:constrLst><dgm:ruleLst/></dgm:layoutNode></dgm:forEach>"#
        );
        let even = r#"<dgm:constr type="primFontSz" for="ch" forName="node" op="equ" val="65"/>"#;
        let body = match self.family {
            Family::Process => format!(
                r#"<dgm:layoutNode name="diagram">{vars}{}{NO_SHAPE}<dgm:presOf/><dgm:constrLst><dgm:constr type="w" for="ch" forName="node" refType="w"/><dgm:constr type="h" for="ch" forName="node" refType="w" refFor="ch" refForName="node" fact="0.6"/>{even}<dgm:constr type="w" for="ch" forName="sibTrans" refType="w" refFor="ch" refForName="node" fact="0.4"/></dgm:constrLst><dgm:ruleLst/><dgm:forEach name="nodes" axis="ch" ptType="node">{node}{arrows}</dgm:forEach></dgm:layoutNode>"#,
                directed("flow", "lin", &from("fromL"), &from("fromR"))
            ),
            Family::Cycle => format!(
                r#"<dgm:layoutNode name="diagram">{vars}{}{NO_SHAPE}<dgm:presOf/><dgm:constrLst><dgm:constr type="w" for="ch" forName="node" refType="w"/><dgm:constr type="h" for="ch" forName="node" refType="w" refFor="ch" refForName="node" fact="0.6"/>{even}<dgm:constr type="sibSp" refType="w" refFor="ch" refForName="node" fact="0.5"/><dgm:constr type="w" for="ch" forName="sibTrans" refType="w" refFor="ch" refForName="node" fact="0.3"/></dgm:constrLst><dgm:ruleLst/><dgm:forEach name="nodes" axis="ch" ptType="node">{node}{arrows}</dgm:forEach></dgm:layoutNode>"#,
                directed(
                    "around",
                    "cycle",
                    r#"<dgm:param type="stAng" val="0"/><dgm:param type="spanAng" val="360"/>"#,
                    r#"<dgm:param type="stAng" val="0"/><dgm:param type="spanAng" val="-360"/>"#
                )
            ),
            Family::List => format!(
                r#"<dgm:layoutNode name="diagram">{vars}<dgm:alg type="lin">{}</dgm:alg>{NO_SHAPE}<dgm:presOf/><dgm:constrLst><dgm:constr type="w" for="ch" forName="node" refType="w"/><dgm:constr type="h" for="ch" forName="node" refType="h"/>{even}<dgm:constr type="h" for="ch" forName="space" refType="h" refFor="ch" refForName="node" fact="0.14"/></dgm:constrLst><dgm:ruleLst/><dgm:forEach name="nodes" axis="ch" ptType="node">{node}<dgm:forEach name="spaces" axis="followSib" ptType="sibTrans" cnt="1"><dgm:layoutNode name="space"><dgm:alg type="sp"/>{NO_SHAPE}<dgm:presOf/><dgm:constrLst/><dgm:ruleLst/></dgm:layoutNode></dgm:forEach></dgm:forEach></dgm:layoutNode>"#,
                from("fromT")
            ),
            Family::Hierarchy => {
                let children =
                    |name: &str| directed(name, "hierChild", &from("fromL"), &from("fromR"));
                format!(
                    r#"<dgm:layoutNode name="diagram">{vars}{}{NO_SHAPE}<dgm:presOf/><dgm:constrLst><dgm:constr type="w" for="des" forName="text" refType="w"/><dgm:constr type="h" for="des" forName="text" refType="w" refFor="des" refForName="text" fact="0.5"/><dgm:constr type="primFontSz" for="des" forName="text" op="equ" val="65"/><dgm:constr type="sibSp" refType="w" refFor="des" refForName="text" fact="0.14"/><dgm:constr type="sibSp" for="des" forName="below" refType="sibSp"/><dgm:constr type="sp" for="des" forName="branch" refType="h" refFor="des" refForName="text" fact="0.6"/></dgm:constrLst><dgm:ruleLst/><dgm:forEach name="repeat" axis="ch"><dgm:forEach name="lines" axis="self" ptType="parTrans" cnt="1"><dgm:layoutNode name="line" styleLbl="parChTrans1D2"><dgm:alg type="conn"><dgm:param type="dim" val="1D"/><dgm:param type="endSty" val="noArr"/><dgm:param type="connRout" val="bend"/><dgm:param type="bendPt" val="end"/><dgm:param type="begPts" val="bCtr"/><dgm:param type="endPts" val="tCtr"/><dgm:param type="srcNode" val="text"/><dgm:param type="dstNode" val="text"/></dgm:alg><dgm:shape type="conn" zOrderOff="-99999"><dgm:adjLst/></dgm:shape><dgm:presOf axis="self"/><dgm:constrLst><dgm:constr type="begPad"/><dgm:constr type="endPad"/></dgm:constrLst><dgm:ruleLst/></dgm:layoutNode></dgm:forEach><dgm:forEach name="branches" axis="self" ptType="node"><dgm:layoutNode name="branch"><dgm:alg type="hierRoot"/>{NO_SHAPE}<dgm:presOf/><dgm:constrLst/><dgm:ruleLst/><dgm:layoutNode name="text" styleLbl="node1"><dgm:alg type="tx"/>{BOX}<dgm:presOf axis="self"/><dgm:constrLst/>{SHRINK}</dgm:layoutNode><dgm:layoutNode name="below">{}{NO_SHAPE}<dgm:presOf/><dgm:constrLst/><dgm:ruleLst/><dgm:forEach name="again" ref="repeat"/></dgm:layoutNode></dgm:layoutNode></dgm:forEach></dgm:forEach></dgm:layoutNode>"#,
                    children("roots"),
                    children("children")
                )
            }
        };
        format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><dgm:layoutDef xmlns:dgm="{NS}" xmlns:a="{NS_A}" uniqueId="{}"><dgm:title val=""/><dgm:desc val=""/><dgm:catLst><dgm:cat type="{}" pri="1000"/></dgm:catLst>{body}</dgm:layoutDef>"#,
            escape(&self.layout),
            self.family.id()
        )
    }
}

/// What the style and the colors have to say about, by the names of parts.
const LABELS: [&str; 3] = ["node1", "sibTrans2D1", "parChTrans1D2"];

pub(crate) fn style_xml() -> String {
    let scene = r#"<dgm:scene3d><a:camera prst="orthographicFront"/><a:lightRig rig="threePt" dir="t"/></dgm:scene3d>"#;
    let black = r#"<a:scrgbClr r="0" g="0" b="0"/>"#;
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><dgm:styleDef xmlns:dgm="{NS}" xmlns:a="{NS_A}" uniqueId="{STYLE_ID}"><dgm:title val=""/><dgm:desc val=""/><dgm:catLst><dgm:cat type="simple" pri="10100"/></dgm:catLst>{scene}"#
    );
    for label in LABELS {
        let (line, fill) = match label {
            "node1" => (2, 1),
            "sibTrans2D1" => (0, 1),
            _ => (2, 0),
        };
        write!(
            s,
            r#"<dgm:styleLbl name="{label}">{scene}<dgm:sp3d/><dgm:txPr/><dgm:style><a:lnRef idx="{line}">{black}</a:lnRef><a:fillRef idx="{fill}">{black}</a:fillRef><a:effectRef idx="0">{black}</a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></dgm:style></dgm:styleLbl>"#
        )
        .unwrap();
    }
    s.push_str("</dgm:styleDef>");
    s
}

pub(crate) fn colors_xml() -> String {
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><dgm:colorsDef xmlns:dgm="{NS}" xmlns:a="{NS_A}" uniqueId="{COLORS_ID}"><dgm:title val=""/><dgm:desc val=""/><dgm:catLst><dgm:cat type="accent1" pri="11200"/></dgm:catLst>"#
    );
    for label in LABELS {
        let (fill, line) = match label {
            "node1" => ("", "lt1"),
            "sibTrans2D1" => (r#"<a:tint val="60000"/>"#, "accent1"),
            _ => ("", "accent1"),
        };
        write!(
            s,
            r#"<dgm:styleLbl name="{label}"><dgm:fillClrLst meth="repeat"><a:schemeClr val="accent1">{fill}</a:schemeClr></dgm:fillClrLst><dgm:linClrLst meth="repeat"><a:schemeClr val="{line}"/></dgm:linClrLst><dgm:effectClrLst/><dgm:txLinClrLst/><dgm:txFillClrLst/><dgm:txEffectClrLst/></dgm:styleLbl>"#
        )
        .unwrap();
    }
    s.push_str("</dgm:colorsDef>");
    s
}
