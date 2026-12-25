// SPDX-License-Identifier: MPL-2.0
//! PowerPoint slides with lines: dashes, ends, and connectors of all forms.
use std::io::{Cursor, Write};

pub const BLACK: &str = r#"<solidFill><srgbClr val="000000"/></solidFill>"#;
const BLUE: &str = r#"<solidFill><srgbClr val="1F4E9E"/></solidFill>"#;

/// A presentation of one slide of 1280 by 720 pixels with these objects.
pub fn deck(objects: &str) -> Vec<u8> {
    deck_of([1280., 720.], objects)
}

/// The same with a slide of this size.
pub fn deck_of(size: [f32; 2], objects: &str) -> Vec<u8> {
    let [width, height] = size.map(emu);
    let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, xml) in [
        (
            "ppt/presentation.xml",
            &format!(
                r#"<presentation xmlns:r="urn:r"><sldIdLst><sldId r:id="a"/></sldIdLst><sldSz cx="{width}" cy="{height}"/></presentation>"#
            ),
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships><Relationship Id="a" Target="slides/one.xml"/></Relationships>"#,
        ),
        ("ppt/slides/_rels/one.xml.rels", "<Relationships/>"),
        (
            "ppt/slides/one.xml",
            &format!(
                r#"<sld><cSld><bg><bgPr><solidFill><srgbClr val="FFFFFF"/></solidFill></bgPr></bg><spTree>{objects}</spTree></cSld></sld>"#
            ),
        ),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn emu(pixels: f32) -> i64 {
    (pixels * 9525.).round() as i64
}

fn properties(form: &str, turn: &str, [x, y, w, h]: [f32; 4], rest: &str) -> String {
    let [x, y, w, h] = [x, y, w, h].map(emu);
    format!(
        r#"<spPr><xfrm {turn}><off x="{x}" y="{y}"/><ext cx="{w}" cy="{h}"/></xfrm><prstGeom prst="{form}"/>{rest}</spPr>"#
    )
}

/// The outline of an object: attributes, width in pixels, and what comes in
/// it.
pub fn outline(attributes: &str, width: f32, inside: &str) -> String {
    format!(r#"<ln w="{}" {attributes}>{inside}</ln>"#, emu(width))
}

pub fn connector(form: &str, turn: &str, at: [f32; 4], line: &str) -> String {
    format!("<cxnSp>{}</cxnSp>", properties(form, turn, at, line))
}

/// A connector with values of its own for its corners.
pub fn adjusted(form: &str, guides: &str, at: [f32; 4], line: &str) -> String {
    connector(form, "", at, line).replace(
        &format!(r#"<prstGeom prst="{form}"/>"#),
        &format!(r#"<prstGeom prst="{form}"><avLst>{guides}</avLst></prstGeom>"#),
    )
}

/// A table of one cell with these borders.
pub fn table([x, y, w, h]: [f32; 4], borders: &str) -> String {
    let [x, y, w, h] = [x, y, w, h].map(emu);
    format!(
        r#"<graphicFrame><xfrm><off x="{x}" y="{y}"/><ext cx="{w}" cy="{h}"/></xfrm><graphic><graphicData><tbl><tblPr/><tblGrid><gridCol w="{w}"/></tblGrid><tr h="{h}"><tc><tcPr>{borders}</tcPr></tc></tr></tbl></graphicData></graphic></graphicFrame>"#
    )
}

pub fn shape(form: &str, at: [f32; 4], look: &str) -> String {
    format!("<sp>{}</sp>", properties(form, "", at, look))
}

fn label(x: f32, y: f32, text: &str) -> String {
    let place = properties("rect", "", [x, y, 150., 24.], "<noFill/>");
    format!(
        r#"<sp>{place}<txBody><bodyPr lIns="0" tIns="0" rIns="0" bIns="0"/><p><r><rPr sz="1000"/><t>{text}</t></r></p></txBody></sp>"#
    )
}

pub fn ends(kind: &str, size: &str) -> String {
    ["headEnd", "tailEnd"]
        .map(|end| format!(r#"<{end} type="{kind}" w="{size}" len="{size}"/>"#))
        .concat()
}

/// Everything next to each other, with or without words beside it.
pub fn everything(words: bool) -> Vec<u8> {
    let mut all = String::new();
    let say = |all: &mut String, x: f32, y: f32, text: &str| {
        if words {
            all.push_str(&label(x, y, text));
        }
    };
    let preset = |name: &str| format!(r#"<prstDash val="{name}"/>"#);
    let mut rows: Vec<(&str, &str, f32, String)> = [
        "solid",
        "dot",
        "dash",
        "lgDash",
        "dashDot",
        "lgDashDot",
        "lgDashDotDot",
        "sysDash",
        "sysDot",
        "sysDashDot",
        "sysDashDotDot",
    ]
    .map(|name| (name, "", 3., preset(name)))
    .into();
    let own = r#"<custDash><ds d="600000" sp="200000"/><ds d="200000" sp="200000"/></custDash>"#;
    rows.push(("custom 6 2 2 2", "", 3., own.into()));
    rows.push(("sysDot, round", r#"cap="rnd""#, 6., preset("sysDot")));
    rows.push(("dash, thin", "", 0.67, preset("dash")));
    for (i, (name, attributes, width, dash)) in rows.iter().enumerate() {
        let y = 40. + 36. * i as f32;
        say(&mut all, 40., y - 10., name);
        let line = outline(attributes, *width, &format!("{BLUE}{dash}"));
        all += &connector("line", "", [170., y, 230., 0.], &line);
    }
    let kinds = ["triangle", "stealth", "arrow", "diamond", "oval"];
    for (i, kind) in kinds.iter().enumerate() {
        let y = 50. + 48. * i as f32;
        say(&mut all, 450., y - 10., kind);
        for (j, size) in ["sm", "med", "lg"].iter().enumerate() {
            let line = outline("", 4., &format!("{BLUE}{}", ends(kind, size)));
            let at = [530. + 105. * j as f32, y, 85., 0.];
            all += &connector("straightConnector1", "", at, &line);
        }
    }
    for (i, width) in [0.67, 1.33, 4., 8., 14.].into_iter().enumerate() {
        let x = 450. + 78. * i as f32;
        let line = outline("", width, &format!(r#"{BLUE}<tailEnd type="triangle"/>"#));
        all += &connector("straightConnector1", "", [x, 320., 60., 90.], &line);
        let line = outline(
            "",
            width,
            &format!(r#"{BLUE}<prstDash val="sysDash"/><tailEnd type="arrow"/>"#),
        );
        let turn = r#"flipH="1""#;
        all += &connector("straightConnector1", turn, [x, 430., 60., 90.], &line);
    }
    let forms = [
        ("bentConnector2", "", ""),
        ("bentConnector3", "", "dash"),
        ("bentConnector3", r#"flipH="1""#, ""),
        ("bentConnector4", r#"flipV="1""#, "sysDot"),
        ("bentConnector5", "", ""),
        ("curvedConnector2", "", "dash"),
        ("curvedConnector3", "", ""),
        ("curvedConnector3", r#"flipV="1""#, "lgDashDot"),
        ("curvedConnector3", r#"rot="5400000""#, ""),
        ("curvedConnector4", r#"flipH="1""#, "sysDash"),
    ];
    for (i, (form, turn, dash)) in forms.into_iter().enumerate() {
        let at = [
            900. + 190. * (i % 2) as f32,
            50. + 100. * (i / 2) as f32,
            130.,
            60.,
        ];
        let inside = format!(
            r#"{BLUE}<prstDash val="{dash}"/><headEnd type="oval"/><tailEnd type="triangle"/>"#
        );
        all += &connector(form, turn, at, &outline("", 3., &inside));
    }
    let pale = r#"<solidFill><srgbClr val="DCE8F7"/></solidFill>"#;
    for (i, (form, dash)) in [
        ("rect", "dash"),
        ("ellipse", "sysDot"),
        ("roundRect", "lgDashDot"),
        ("star5", "sysDash"),
    ]
    .into_iter()
    .enumerate()
    {
        let line = outline("", 3., &format!(r#"{BLUE}<prstDash val="{dash}"/>"#));
        let at = [40. + 190. * i as f32, 580., 150., 100.];
        all += &shape(form, at, &format!("{pale}{line}"));
    }
    let line = outline("", 4., &format!("{BLUE}{}", ends("triangle", "med")));
    all += &shape("arc", [780., 580., 160., 160.], &line);
    let glass = r#"<solidFill><srgbClr val="1F4E9E"><alpha val="45000"/></srgbClr></solidFill>"#;
    for (i, kind) in ["triangle", "stealth", "arrow", "oval"].iter().enumerate() {
        let line = outline("", 10., &format!("{glass}{}", ends(kind, "med")));
        let at = [990., 580. + 34. * i as f32, 220., 0.];
        all += &connector("line", "", at, &line);
    }
    deck(&all)
}
