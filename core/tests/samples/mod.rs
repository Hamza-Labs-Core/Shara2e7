// SPDX-License-Identifier: MPL-2.0
//! A presentation like people make them in PowerPoint, with one slide for
//! each thing the editor has no tools of its own for.
use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
};

pub type Parts = BTreeMap<String, Vec<u8>>;

const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const NAMES: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
const ROOT: &str =
    r#"<p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>"#;

pub fn unzip(bytes: &[u8]) -> Parts {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut file = zip.by_index(i).unwrap();
            let name = file.name().unwrap().into_owned();
            let mut data = vec![];
            file.read_to_end(&mut data).unwrap();
            (name, data)
        })
        .collect()
}

pub fn zip_up(parts: &Parts) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(Cursor::new(vec![]));
    for (name, data) in parts {
        out.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .unwrap();
        out.write_all(data).unwrap();
    }
    out.finish().unwrap().into_inner()
}

pub fn text(parts: &Parts, name: &str) -> String {
    let data = parts
        .get(name)
        .unwrap_or_else(|| panic!("no {name} in {:?}", parts.keys()));
    String::from_utf8(data.clone()).unwrap()
}

pub fn png(seed: u8) -> Vec<u8> {
    let img = image::RgbImage::from_fn(32, 24, |x, y| {
        image::Rgb([seed, (x * 7) as u8, (y * 9) as u8])
    });
    let mut out = Cursor::new(vec![]);
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// One slide: its objects, what comes after them, and what it leads to.
#[derive(Clone, Default)]
pub struct Page {
    pub name: &'static str,
    pub objects: String,
    pub after: String,
    /// Role, target and whether it leaves the file; the first is rId2.
    pub links: Vec<(&'static str, String, bool)>,
    pub notes: &'static str,
}

fn page(name: &'static str, objects: impl Into<String>) -> Page {
    Page {
        name,
        objects: objects.into(),
        ..Default::default()
    }
}

fn xfrm(x: i32, y: i32, w: i32, h: i32) -> String {
    let [x, y, w, h] = [x, y, w, h].map(|v| i64::from(v) * 9525);
    format!(r#"<a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/>"#)
}

pub fn shape(id: u32, at: [i32; 4], look: &str, text: &str) -> String {
    let [x, y, w, h] = at;
    let look = if look.contains("Geom") {
        look.to_owned()
    } else {
        format!(r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>{look}"#)
    };
    let body = if text.is_empty() {
        String::new()
    } else {
        format!(r#"<p:txBody><a:bodyPr/><a:lstStyle/>{text}</p:txBody>"#)
    };
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="Shape {id}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm>{}</a:xfrm>{look}</p:spPr>{body}</p:sp>"#,
        xfrm(x, y, w, h)
    )
}

pub fn line(text: &str) -> String {
    format!(r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>{text}</a:t></a:r></a:p>"#)
}

fn holder(id: u32, kind: &str, place: &str, text: &str) -> String {
    let at = if place.is_empty() {
        String::new()
    } else {
        format!("<a:xfrm>{place}</a:xfrm>")
    };
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="Holder {id}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph {kind}/></p:nvPr></p:nvSpPr><p:spPr>{at}</p:spPr><p:txBody><a:bodyPr/><a:lstStyle/>{text}</p:txBody></p:sp>"#
    )
}

fn picture(id: u32, blip: &str, at: [i32; 4]) -> String {
    let [x, y, w, h] = at;
    format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="Picture {id}" descr="A pier"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill>{blip}<a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm>{}</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
        xfrm(x, y, w, h)
    )
}

pub fn frame(id: u32, name: &str, at: [i32; 4], uri: &str, inside: &str) -> String {
    let [x, y, w, h] = at;
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="{name}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm>{}</p:xfrm><a:graphic><a:graphicData uri="{uri}">{inside}</a:graphicData></a:graphic></p:graphicFrame>"#,
        xfrm(x, y, w, h)
    )
}

const STYLE: &str = r#"<p:style><a:lnRef idx="2"><a:schemeClr val="accent2"/></a:lnRef><a:fillRef idx="1"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="lt1"/></a:fontRef></p:style>"#;

fn effect(id: u32, target: u32) -> String {
    format!(
        r#"<p:par><p:cTn id="{id}" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:set><p:cBhvr><p:cTn id="{}" dur="1" fill="hold"/><p:tgtEl><p:spTgt spid="{target}"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set></p:childTnLst></p:cTn></p:par>"#,
        id + 1
    )
}

pub fn pages() -> Vec<Page> {
    let fill = r#"<a:solidFill><a:schemeClr val="accent3"/></a:solidFill>"#;
    let mut pages = vec![
        Page {
            links: vec![
                ("hyperlink", "https://example.com/tides".into(), true),
                ("slide", "slide5.xml".into(), false),
            ],
            notes: "Welcome\nملاحظة",
            ..page(
                "layout",
                holder(2, r#"type="title""#, "", &line("Spring results"))
                    + &holder(
                        3,
                        r#"idx="1""#,
                        "",
                        r#"<a:p><a:r><a:rPr lang="en-US" dirty="0"/><a:t>See </a:t></a:r><a:r><a:rPr lang="en-US" b="1"><a:hlinkClick r:id="rId2"/></a:rPr><a:t>the tides</a:t></a:r><a:r><a:rPr lang="en-US"/><a:t> today</a:t></a:r></a:p><a:p><a:pPr lvl="1" algn="r" rtl="1"/><a:r><a:rPr lang="ar-SA"><a:hlinkClick r:id="rId3" action="ppaction://hlinksldjump"/></a:rPr><a:t>الجدول</a:t></a:r><a:endParaRPr lang="ar-SA"/></a:p>"#,
                    ),
            )
        },
        page(
            "gradient",
            shape(
                2,
                [60, 60, 300, 120],
                r#"<a:gradFill rotWithShape="1"><a:gsLst><a:gs pos="0"><a:schemeClr val="accent1"/></a:gs><a:gs pos="100000"><a:srgbClr val="FFFFFF"/></a:gs></a:gsLst><a:lin ang="5400000" scaled="0"/></a:gradFill>"#,
                &line("Gradient"),
            ),
        ),
        page(
            "effects and lines",
            shape(
                2,
                [60, 60, 300, 120],
                &format!(
                    r#"{fill}<a:ln w="38100" cap="rnd"><a:solidFill><a:srgbClr val="102030"/></a:solidFill><a:prstDash val="dash"/><a:round/></a:ln><a:effectLst><a:outerShdw blurRad="50800" dist="38100" dir="2700000"><a:srgbClr val="000000"><a:alpha val="40000"/></a:srgbClr></a:outerShdw></a:effectLst>"#
                ),
                r#"<a:p><a:r><a:rPr lang="en-US"><a:highlight><a:srgbClr val="FFFF00"/></a:highlight></a:rPr><a:t>Marked</a:t></a:r></a:p>"#,
            ),
        ),
        page(
            "other outlines",
            shape(
                2,
                [60, 60, 200, 200],
                &format!(
                    r#"<a:prstGeom prst="star5"><a:avLst><a:gd name="adj" fmla="val 25000"/></a:avLst></a:prstGeom>{fill}"#
                ),
                &line("Star"),
            ) + &shape(
                3,
                [320, 60, 200, 100],
                &format!(
                    r#"<a:custGeom><a:avLst/><a:gdLst/><a:ahLst/><a:cxnLst/><a:rect l="0" t="0" r="r" b="b"/><a:pathLst><a:path w="100" h="50"><a:moveTo><a:pt x="0" y="50"/></a:moveTo><a:lnTo><a:pt x="50" y="0"/></a:lnTo><a:lnTo><a:pt x="100" y="50"/></a:lnTo><a:close/></a:path></a:pathLst></a:custGeom>{fill}"#
                ),
                "",
            ),
        ),
    ];
    let cell = |more: &str, inside: &str, look: &str| {
        format!(
            r#"<a:tc{more}><a:txBody><a:bodyPr/><a:lstStyle/>{inside}</a:txBody><a:tcPr>{look}</a:tcPr></a:tc>"#
        )
    };
    let empty = r#"<a:p><a:endParaRPr lang="en-US"/></a:p>"#;
    let border = r#"<a:lnB w="12700"><a:solidFill><a:schemeClr val="accent2"/></a:solidFill></a:lnB><a:solidFill><a:schemeClr val="accent4"/></a:solidFill>"#;
    let table = format!(
        r#"<a:tbl><a:tblPr firstRow="1"/><a:tblGrid><a:gridCol w="1905000"/><a:gridCol w="1905000"/></a:tblGrid><a:tr h="381000">{}{}</a:tr><a:tr h="381000">{}{}</a:tr></a:tbl>"#,
        cell(r#" gridSpan="2""#, &line("Sailings"), border),
        cell(r#" hMerge="1""#, empty, ""),
        cell("", &line("April"), border),
        cell("", &line("20"), ""),
    );
    pages.push(page(
        "merged table",
        frame(
            2,
            "Sailings",
            [60, 60, 400, 80],
            "http://schemas.openxmlformats.org/drawingml/2006/table",
            &table,
        ),
    ));
    pages.push(page(
        "connector and style",
        format!(
            r#"{}{}<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="4" name="Connector 4"/><p:cNvCxnSpPr><a:stCxn id="2" idx="3"/><a:endCxn id="3" idx="1"/></p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm>{}</a:xfrm><a:prstGeom prst="straightConnector1"><a:avLst/></a:prstGeom><a:ln><a:tailEnd type="triangle"/></a:ln></p:spPr>{STYLE}</p:cxnSp>"#,
            shape(2, [60, 100, 160, 80], "", &line("From"))
                .replace("</p:spPr>", &format!("</p:spPr>{STYLE}")),
            shape(3, [400, 100, 160, 80], "", &line("To"))
                .replace("</p:spPr>", &format!("</p:spPr>{STYLE}")),
            xfrm(220, 140, 180, 0),
        ),
    ));
    pages.push(Page {
        links: vec![("chart", "../charts/chart1.xml".into(), false)],
        ..page(
            "chart",
            frame(
                2,
                "Riders by quarter",
                [60, 60, 500, 300],
                "http://schemas.openxmlformats.org/drawingml/2006/chart",
                r#"<c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rId2"/>"#,
            ),
        )
    });
    pages.push(Page {
        links: vec![
            ("diagramData", "../diagrams/data1.xml".into(), false),
            ("diagramLayout", "../diagrams/layout1.xml".into(), false),
            ("diagramQuickStyle", "../diagrams/quickStyle1.xml".into(), false),
            ("diagramColors", "../diagrams/colors1.xml".into(), false),
        ],
        ..page(
            "diagram",
            frame(
                2,
                "Steps",
                [60, 60, 500, 300],
                "http://schemas.openxmlformats.org/drawingml/2006/diagram",
                r#"<dgm:relIds xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" r:dm="rId2" r:lo="rId3" r:qs="rId4" r:cs="rId5"/>"#,
            ),
        )
    });
    let group = |id: u32, more: &str, inside: &str| {
        let at = xfrm(60, 60, 400, 200);
        let child = xfrm(0, 0, 200, 100)
            .replace("a:off", "a:chOff")
            .replace("a:ext", "a:chExt");
        format!(
            r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{id}" name="Group {id}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm{more}>{at}{child}</a:xfrm></p:grpSpPr>{inside}</p:grpSp>"#
        )
    };
    pages.push(Page {
        links: vec![("image", "../media/image1.png".into(), false)],
        ..page(
            "groups",
            group(
                2,
                "",
                &(shape(3, [0, 0, 80, 40], fill, &line("In a group"))
                    + &picture(4, r#"<a:blip r:embed="rId2"/>"#, [100, 0, 100, 100])),
            ) + &group(
                5,
                r#" flipH="1""#,
                &(shape(6, [0, 0, 80, 40], fill, "") + &shape(7, [100, 50, 100, 50], fill, "")),
            ),
        )
    });
    pages.push(Page {
        links: vec![("image", "../media/image1.png".into(), false)],
        ..page(
            "recoloured picture",
            picture(
                2,
                r#"<a:blip r:embed="rId2"><a:grayscl/></a:blip>"#,
                [60, 60, 320, 240],
            ),
        )
    });
    pages.push(Page {
        after: format!(
            r#"<p:transition spd="med"><p:fade/></p:transition><p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>{}{}</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst><p:bldLst><p:bldP spid="2" grpId="0" animBg="1"/><p:bldP spid="3" grpId="0" animBg="1"/></p:bldLst></p:timing>"#,
            effect(3, 2),
            effect(5, 3)
        ),
        ..page(
            "animation",
            shape(2, [60, 60, 200, 80], fill, &line("First"))
                + &shape(3, [300, 60, 200, 80], fill, &line("Second")),
        )
    });
    pages.push(page(
        "hidden and choice",
        shape(2, [60, 60, 200, 80], fill, &line("Hidden"))
            .replacen(r#"name="Shape 2""#, r#"name="Shape 2" hidden="1""#, 1)
            + &format!(
                r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" Requires="p14">{0}</mc:Choice><mc:Fallback>{0}</mc:Fallback></mc:AlternateContent>"#,
                shape(3, [300, 60, 200, 80], fill, &line("Choice"))
            ),
    ));
    pages
}

const CHART: &str = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:layout/><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:varyColors val="0"/><c:ser><c:idx val="0"/><c:order val="0"/><c:val><c:numLit><c:formatCode>General</c:formatCode><c:ptCount val="2"/><c:pt idx="0"><c:v>10</c:v></c:pt><c:pt idx="1"><c:v>20</c:v></c:pt></c:numLit></c:val></c:ser><c:axId val="1"/><c:axId val="2"/></c:barChart><c:catAx><c:axId val="1"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="b"/><c:crossAx val="2"/></c:catAx><c:valAx><c:axId val="2"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="0"/><c:axPos val="l"/><c:crossAx val="1"/></c:valAx></c:plotArea><c:plotVisOnly val="1"/></c:chart></c:chartSpace>"#;
const DIAGRAM: &str = "http://schemas.openxmlformats.org/drawingml/2006/diagram";

fn rels(list: &[(&str, String, bool)], first: usize) -> String {
    let mut s = format!(
        r#"{HEAD}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#
    );
    for (i, (role, target, external)) in list.iter().enumerate() {
        let mode = if *external {
            r#" TargetMode="External""#
        } else {
            ""
        };
        s += &format!(
            r#"<Relationship Id="rId{}" Type="{OFFICE}/{role}" Target="{target}"{mode}/>"#,
            i + first
        );
    }
    s + "</Relationships>"
}

/// `generated` is an empty presentation of this app: its theme is complete,
/// and gets other colours here.
pub fn deck(generated: &[u8], pages: &[Page]) -> Parts {
    let blank = unzip(generated);
    let mut parts = Parts::new();
    let mut types = vec![
        ("ppt/presentation.xml".to_owned(), "presentation.main"),
        ("ppt/slideMasters/slideMaster1.xml".into(), "slideMaster"),
        ("ppt/slideLayouts/slideLayout1.xml".into(), "slideLayout"),
        ("ppt/slideLayouts/slideLayout2.xml".into(), "slideLayout"),
        ("ppt/tableStyles.xml".into(), "tableStyles"),
    ];
    let mut put = |name: &str, xml: String| {
        parts.insert(name.to_owned(), xml.into_bytes());
    };
    put(
        "ppt/theme/theme1.xml",
        text(&blank, "ppt/theme/theme1.xml")
            .replace("2563EB", "AA3366")
            .replace("name=\"Shara2e7\"", "name=\"Harbour\""),
    );
    put("ppt/tableStyles.xml", text(&blank, "ppt/tableStyles.xml"));
    put(
        "_rels/.rels",
        rels(&[("officeDocument", "ppt/presentation.xml".into(), false)], 1).replace(
            "</Relationships>",
            r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#,
        ),
    );
    put(
        "docProps/core.xml",
        format!(
            r#"{HEAD}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Harbour</dc:title></cp:coreProperties>"#
        ),
    );
    let level = |size: u32, bullet: &str| {
        format!(
            r#"<a:lvl1pPr algn="l">{bullet}<a:defRPr sz="{size}"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mn-lt"/></a:defRPr></a:lvl1pPr>"#
        )
    };
    put(
        "ppt/slideMasters/slideMaster1.xml",
        format!(
            r#"{HEAD}<p:sldMaster {NAMES}><p:cSld><p:bg><p:bgPr><a:solidFill><a:schemeClr val="bg2"/></a:solidFill><a:effectLst/></p:bgPr></p:bg><p:spTree>{ROOT}{}{}{}</p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/><p:sldLayoutId id="2147483650" r:id="rId2"/></p:sldLayoutIdLst><p:txStyles><p:titleStyle>{}</p:titleStyle><p:bodyStyle>{}</p:bodyStyle><p:otherStyle/></p:txStyles></p:sldMaster>"#,
            shape(
                2,
                [0, 0, 12, 540],
                r#"<a:solidFill><a:schemeClr val="accent1"/></a:solidFill>"#,
                ""
            ),
            holder(3, r#"type="title""#, &xfrm(60, 30, 840, 80), &line("Title")),
            holder(
                4,
                r#"type="body" idx="1""#,
                &xfrm(60, 130, 840, 360),
                &line("Text")
            ),
            level(4000, "<a:buNone/>"),
            level(2400, r#"<a:buChar char="&#8226;"/>"#),
        ),
    );
    put(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        rels(
            &[
                (
                    "slideLayout",
                    "../slideLayouts/slideLayout1.xml".into(),
                    false,
                ),
                (
                    "slideLayout",
                    "../slideLayouts/slideLayout2.xml".into(),
                    false,
                ),
                ("theme", "../theme/theme1.xml".into(), false),
            ],
            1,
        ),
    );
    for (i, kind, name, art) in [
        (
            1,
            "obj",
            "Title and Content",
            holder(2, r#"type="title""#, "", &line("Title"))
                + &holder(3, r#"idx="1""#, "", &line("Text")),
        ),
        (
            2,
            "blank",
            "Blank",
            shape(
                2,
                [900, 500, 40, 20],
                r#"<a:solidFill><a:schemeClr val="accent2"/></a:solidFill>"#,
                "",
            ),
        ),
    ] {
        put(
            &format!("ppt/slideLayouts/slideLayout{i}.xml"),
            format!(
                r#"{HEAD}<p:sldLayout {NAMES} type="{kind}" preserve="1"><p:cSld name="{name}"><p:spTree>{ROOT}{art}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"#
            ),
        );
        put(
            &format!("ppt/slideLayouts/_rels/slideLayout{i}.xml.rels"),
            rels(
                &[(
                    "slideMaster",
                    "../slideMasters/slideMaster1.xml".into(),
                    false,
                )],
                1,
            ),
        );
    }
    let mut leads = vec![
        (
            "slideMaster",
            "slideMasters/slideMaster1.xml".to_owned(),
            false,
        ),
        ("tableStyles", "tableStyles.xml".into(), false),
    ];
    let mut ids = String::new();
    let mut half = [String::new(), String::new()];
    for (i, page) in pages.iter().enumerate() {
        let n = i + 1;
        let mut links = vec![(
            "slideLayout",
            format!(
                "../slideLayouts/slideLayout{}.xml",
                if page.name == "layout" { 1 } else { 2 }
            ),
            false,
        )];
        links.extend(page.links.iter().cloned());
        // With fewer slides, a link leads to the last one.
        for (kind, target, _) in &mut links {
            if *kind == "slide" && !(1..=pages.len()).any(|n| *target == format!("slide{n}.xml")) {
                *target = format!("slide{}.xml", pages.len());
            }
        }
        if !page.notes.is_empty() {
            // Written by the app itself, with the master they need.
            links.push((
                "notesSlide",
                format!("../notesSlides/notesSlide{n}.xml"),
                false,
            ));
            let lines: String = page.notes.split('\n').map(line).collect();
            put(
                &format!("ppt/notesSlides/notesSlide{n}.xml"),
                format!(
                    r#"{HEAD}<p:notes {NAMES}><p:cSld><p:spTree>{ROOT}{}</p:spTree></p:cSld></p:notes>"#,
                    holder(2, r#"type="body" idx="1""#, "", &lines)
                ),
            );
            put(
                &format!("ppt/notesSlides/_rels/notesSlide{n}.xml.rels"),
                rels(
                    &[
                        (
                            "notesMaster",
                            "../notesMasters/notesMaster1.xml".into(),
                            false,
                        ),
                        ("slide", format!("../slides/slide{n}.xml"), false),
                    ],
                    1,
                ),
            );
            types.push((format!("ppt/notesSlides/notesSlide{n}.xml"), "notesSlide"));
        }
        put(
            &format!("ppt/slides/slide{n}.xml"),
            format!(
                r#"{HEAD}<p:sld {NAMES}><p:cSld name="{}"><p:spTree>{ROOT}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>{}</p:sld>"#,
                page.name, page.objects, page.after
            ),
        );
        put(
            &format!("ppt/slides/_rels/slide{n}.xml.rels"),
            rels(&links, 1),
        );
        types.push((format!("ppt/slides/slide{n}.xml"), "slide"));
        leads.push(("slide", format!("slides/slide{n}.xml"), false));
        ids += &format!(r#"<p:sldId id="{}" r:id="rId{}"/>"#, 300 + n, leads.len());
        half[usize::from(i >= pages.len() / 2)] += &format!(r#"<p14:sldId id="{}"/>"#, 300 + n);
    }
    let noted = pages.iter().any(|page| !page.notes.is_empty());
    let mut notes_master = String::new();
    if noted {
        leads.push(("notesMaster", "notesMasters/notesMaster1.xml".into(), false));
        notes_master = format!(
            r#"<p:notesMasterIdLst><p:notesMasterId r:id="rId{}"/></p:notesMasterIdLst>"#,
            leads.len()
        );
        put(
            "ppt/notesMasters/notesMaster1.xml",
            format!(
                r#"{HEAD}<p:notesMaster {NAMES}><p:cSld><p:spTree>{ROOT}{}</p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/></p:notesMaster>"#,
                holder(
                    2,
                    r#"type="body" idx="1""#,
                    &xfrm(72, 460, 576, 378),
                    &line("Notes")
                )
            ),
        );
        put(
            "ppt/notesMasters/_rels/notesMaster1.xml.rels",
            rels(&[("theme", "../theme/theme2.xml".into(), false)], 1),
        );
        put("ppt/theme/theme2.xml", text(&blank, "ppt/theme/theme1.xml"));
        types.push(("ppt/notesMasters/notesMaster1.xml".into(), "notesMaster"));
    }
    let [one, two] = half;
    put(
        "ppt/presentation.xml",
        format!(
            r#"{HEAD}<p:presentation {NAMES}><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>{notes_master}<p:sldIdLst>{ids}</p:sldIdLst><p:sldSz cx="9144000" cy="5143500"/><p:notesSz cx="6858000" cy="9144000"/><p:extLst><p:ext uri="{{521415D9-36F7-43E2-AB2F-B90AF26B5E84}}"><p14:sectionLst xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main"><p14:section name="Start" id="{{11111111-2222-3333-4444-555555555555}}"><p14:sldIdLst>{one}</p14:sldIdLst></p14:section><p14:section name="End" id="{{11111111-2222-3333-4444-666666666666}}"><p14:sldIdLst>{two}</p14:sldIdLst></p14:section></p14:sectionLst></p:ext></p:extLst></p:presentation>"#
        ),
    );
    put("ppt/_rels/presentation.xml.rels", rels(&leads, 1));

    let leads_to = |what: &str| {
        pages
            .iter()
            .any(|p| p.links.iter().any(|l| l.1.contains(what)))
    };
    let mut others = String::new();
    let mut over = |name: &str, kind: &str| {
        others += &format!(r#"<Override PartName="/{name}" ContentType="{kind}"/>"#);
    };
    let office = "application/vnd.openxmlformats-officedocument";
    over(
        "docProps/core.xml",
        "application/vnd.openxmlformats-package.core-properties+xml",
    );
    over("ppt/theme/theme1.xml", &format!("{office}.theme+xml"));
    if noted {
        over("ppt/theme/theme2.xml", &format!("{office}.theme+xml"));
    }
    if leads_to("chart1") {
        put("ppt/charts/chart1.xml", format!("{HEAD}{CHART}"));
        over(
            "ppt/charts/chart1.xml",
            &format!("{office}.drawingml.chart+xml"),
        );
    }
    if leads_to("data1") {
        for (name, xml) in [
            (
                "data",
                "<dgm:dataModel{}><dgm:ptLst/><dgm:cxnLst/><dgm:bg/><dgm:whole/></dgm:dataModel>",
            ),
            (
                "layout",
                r#"<dgm:layoutDef{} uniqueId="urn:steps"><dgm:layoutNode/></dgm:layoutDef>"#,
            ),
            (
                "quickStyle",
                r#"<dgm:styleDef{} uniqueId="urn:style"><dgm:styleLbl name="node0"/></dgm:styleDef>"#,
            ),
            ("colors", r#"<dgm:colorsDef{} uniqueId="urn:colors"/>"#),
        ] {
            let path = format!("ppt/diagrams/{name}1.xml");
            let names = format!(r#" xmlns:dgm="{DIAGRAM}""#);
            put(&path, format!("{HEAD}{}", xml.replacen("{}", &names, 1)));
            let kind = match name {
                "data" => "diagramData",
                "layout" => "diagramLayout",
                "quickStyle" => "diagramStyle",
                _ => "diagramColors",
            };
            over(&path, &format!("{office}.drawingml.{kind}+xml"));
        }
    }
    let mut list = format!(
        r#"{HEAD}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="png" ContentType="image/png"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>"#
    );
    for (name, kind) in types {
        list += &format!(
            r#"<Override PartName="/{name}" ContentType="{office}.presentationml.{kind}+xml"/>"#
        );
    }
    put("[Content_Types].xml", list + &others + "</Types>");
    if leads_to("image1") {
        parts.insert("ppt/media/image1.png".into(), png(90));
    }
    parts
}
