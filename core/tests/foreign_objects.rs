// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! What the editor has no tools for stays on its slide as it was written, at
//! its place in the order, whatever happens to the objects around it.
use samples::{Page, Parts, deck, line, shape, text, unzip, zip_up};
use shara2e7_core::{
    Box2,
    edit::{
        DeckSession, EditableSlide, ElementKind, KeptKind, ShapeKind, SlideAspect, TextParagraph,
    },
    open,
    write::{
        OdpFormat, PowerPointFormat, patch_powerpoint, write_odp_format_bytes,
        write_powerpoint_bytes, write_pptx_bytes,
    },
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn id(s: &DeckSession, name: &str) -> u64 {
    let found = s.slides()[0]
        .elements
        .iter()
        .find(|el| words(el) == name)
        .unwrap_or_else(|| panic!("no {name}"));
    found.id
}

fn words(el: &shara2e7_core::edit::SlideElement) -> String {
    match &el.kind {
        ElementKind::Shape { paragraphs, .. } => {
            paragraphs.iter().map(TextParagraph::plain_text).collect()
        }
        _ => String::new(),
    }
}

fn add(s: &mut DeckSession, text: &str) -> u64 {
    s.add_element(
        0,
        Box2::new(300., 300., 200., 60.),
        ElementKind::Shape {
            shape: ShapeKind::Rect,
            fill: Some([20, 90, 140, 255]),
            stroke: None,
            paragraphs: vec![TextParagraph::plain(text, 18., false)],
        },
    )
    .unwrap()
}

// OpenDocument

const NAMES: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:anim="urn:oasis:names:tc:opendocument:xmlns:animation:1.0" xmlns:vendor="urn:example:vendor""#;
/// Objects without a place of their own: the editor shows nothing for them.
const INK: &str = r#"<draw:g draw:name="Ink"><vendor:ink vendor:id="7"/></draw:g>"#;
const BUTTON: &str = r#"<draw:control draw:name="Button" draw:control="control1"/>"#;
const STEPS: &str = r#"<anim:par presentation:node-type="timing-root"><anim:seq presentation:node-type="main-sequence"/></anim:par>"#;
const NOTES: &str = r#"<presentation:notes draw:style-name="vendorNotes"><draw:frame presentation:class="notes" svg:width="10cm" svg:height="5cm"><draw:text-box><text:p>Remember</text:p></draw:text-box></draw:frame></presentation:notes>"#;
const FOOTER: &str =
    r#"<presentation:footer-decl presentation:name="ftr1">Harbour</presentation:footer-decl>"#;
const SETTINGS: &str = r#"<presentation:settings presentation:endless="true"/>"#;
const LAYOUTS: &str = r#"<style:page-layout style:name="L"><style:page-layout-properties fo:page-width="28cm" fo:page-height="15.75cm"/></style:page-layout>"#;
const MASTERS: &str = r#"<office:master-styles><style:master-page style:name="Default" style:page-layout-name="L"/></office:master-styles>"#;

fn rect(name: &str, x: i32) -> String {
    format!(
        r#"<draw:rect draw:name="{name}" draw:style-name="gr1" svg:x="{x}cm" svg:y="2cm" svg:width="4cm" svg:height="2cm"><text:p>{name}</text:p></draw:rect>"#
    )
}

/// One slide: Alpha, ink, Beta, a button, Gamma, its animation and its notes.
fn page() -> String {
    format!(
        r#"{FOOTER}<draw:page draw:name="page1" draw:master-page-name="Default" presentation:use-footer-name="ftr1">{}{INK}{}{BUTTON}{}{STEPS}{NOTES}</draw:page>{SETTINGS}"#,
        rect("Alpha", 1),
        rect("Beta", 7),
        rect("Gamma", 13)
    )
}

fn open_document(format: OdpFormat, pages: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    let gr = r##"<style:style style:name="gr1" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#336699" draw:stroke="none"/></style:style>"##;
    let mime = match format {
        OdpFormat::Template => "application/vnd.oasis.opendocument.presentation-template",
        _ => "application/vnd.oasis.opendocument.presentation",
    };
    let body =
        format!("<office:body><office:presentation>{pages}</office:presentation></office:body>");
    if format == OdpFormat::FlatXml {
        return format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><office:document {NAMES} office:mimetype="{mime}" office:version="1.3"><office:automatic-styles>{LAYOUTS}{gr}</office:automatic-styles>{MASTERS}{body}</office:document>"#
        )
        .into_bytes();
    }
    let mut parts = Parts::from([
        ("mimetype".to_owned(), mime.as_bytes().to_vec()),
        (
            "content.xml".to_owned(),
            format!(
                r#"<office:document-content {NAMES} office:version="1.3"><office:automatic-styles>{gr}</office:automatic-styles>{body}</office:document-content>"#
            )
            .into_bytes(),
        ),
        (
            "styles.xml".to_owned(),
            format!(
                r#"<office:document-styles {NAMES} office:version="1.3"><office:automatic-styles>{LAYOUTS}</office:automatic-styles>{MASTERS}</office:document-styles>"#
            )
            .into_bytes(),
        ),
    ]);
    for (name, data) in extra {
        parts.insert((*name).to_owned(), data.to_vec());
    }
    zip_up(&parts)
}

fn import(bytes: &[u8]) -> DeckSession {
    blank();
    let deck = open(bytes).unwrap_or_else(|e| panic!("{e:#}"));
    let (session, flat) =
        DeckSession::import(&deck, |_| Ok(samples::png(40))).unwrap_or_else(|e| panic!("{e:#}"));
    assert!(!flat);
    session
}

fn saved(
    s: &DeckSession,
    format: OdpFormat,
    original: &[u8],
    before: &[EditableSlide],
) -> (Vec<u8>, String) {
    let bytes = write_odp_format_bytes(s, format, Some((original, before)))
        .unwrap_or_else(|e| panic!("{e:#}"));
    let xml = if bytes.starts_with(b"PK") {
        text(&unzip(&bytes), "content.xml")
    } else {
        String::from_utf8(bytes.clone()).unwrap()
    };
    (bytes, xml)
}

/// Each of these is in the file once, one after the other.
fn in_order(xml: &str, expected: &[&str], what: &str) {
    let mut last = 0;
    for piece in expected {
        assert_eq!(xml.matches(piece).count(), 1, "{what}: {piece} in {xml}");
        let at = xml.find(piece).unwrap();
        assert!(at >= last, "{what}: {piece} is too early in {xml}");
        last = at;
    }
}

const ALPHA: &str = r#"draw:name="Alpha""#;
const BETA: &str = r#"draw:name="Beta""#;
const GAMMA: &str = r#"draw:name="Gamma""#;

type Edit = fn(&mut DeckSession);

#[test]
fn foreign_drawings_keep_their_place_between_edited_objects() {
    let cases: [(&str, Edit, &[&str]); 5] = [
        (
            "moved",
            |s| {
                let beta = id(s, "Beta");
                s.move_element(0, beta, 5., 9.).unwrap();
            },
            &[ALPHA, INK, BETA, BUTTON, GAMMA, STEPS, NOTES],
        ),
        (
            "added",
            |s| {
                add(s, "Delta");
            },
            &[ALPHA, INK, BETA, BUTTON, GAMMA, "Delta", STEPS, NOTES],
        ),
        (
            "to the front",
            |s| {
                let alpha = id(s, "Alpha");
                s.bring_to_front(0, alpha).unwrap();
            },
            &[INK, BETA, BUTTON, GAMMA, ALPHA, STEPS, NOTES],
        ),
        (
            "deleted",
            |s| {
                let beta = id(s, "Beta");
                s.delete_element(0, beta).unwrap();
            },
            &[ALPHA, INK, BUTTON, GAMMA, STEPS, NOTES],
        ),
        (
            "all deleted",
            |s| {
                for name in ["Alpha", "Beta", "Gamma"] {
                    let gone = id(s, name);
                    s.delete_element(0, gone).unwrap();
                }
            },
            &[INK, BUTTON, STEPS, NOTES],
        ),
    ];
    for format in [
        OdpFormat::Presentation,
        OdpFormat::Template,
        OdpFormat::FlatXml,
    ] {
        let original = open_document(format, &page(), &[]);
        for (what, edit, expected) in &cases {
            let mut s = import(&original);
            assert_eq!(s.slides()[0].elements.len(), 3);
            let before = s.slides().to_vec();
            edit(&mut s);
            let (bytes, xml) = saved(&s, format, &original, &before);
            let what = format!("{format:?}, {what}");
            in_order(&xml, expected, &what);
            // What the slide and the presentation say beside their objects.
            in_order(&xml, &[FOOTER, "<draw:page ", SETTINGS], &what);
            assert!(
                xml.contains(r#"presentation:use-footer-name="ftr1""#),
                "{what}"
            );
            let again = import(&bytes);
            let order =
                |s: &DeckSession| -> Vec<_> { s.slides()[0].elements.iter().map(words).collect() };
            assert_eq!(order(&again), order(&s), "{what}");
        }
    }
}

/// The base of the second save is the file of the first one.
#[test]
fn foreign_drawings_keep_their_place_when_saving_again() {
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        let original = open_document(format, &page(), &[]);
        let mut s = import(&original);
        let opened = s.slides().to_vec();
        let delta = add(&mut s, "Delta");
        s.send_to_back(0, delta).unwrap();
        let (first, _) = saved(&s, format, &original, &opened);
        let between = s.slides().to_vec();
        let alpha = id(&s, "Alpha");
        s.move_element(0, alpha, 5., 9.).unwrap();
        let (second, xml) = saved(&s, format, &first, &between);
        in_order(
            &xml,
            &["Delta", ALPHA, INK, BETA, BUTTON, GAMMA, STEPS, NOTES],
            &format!("{format:?}"),
        );
        let again = import(&second);
        let names: Vec<_> = again.slides()[0].elements.iter().map(words).collect();
        assert_eq!(names, ["Delta", "Alpha", "Beta", "Gamma"]);
        assert_eq!(
            again.slides()[0].elements[3].bounds,
            opened[0].elements[2].bounds
        );
    }
}

/// An embedded object the editor can only show stays the object, with its
/// file, when the one beside it is edited. A flat file has it inside.
#[test]
fn embedded_objects_are_not_made_pictures() {
    let ole = r#"<draw:frame draw:name="Sheet" svg:x="1cm" svg:y="6cm" svg:width="6cm" svg:height="4cm"><draw:object-ole xlink:href="./Object 1" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/></draw:frame>"#;
    let formula = r#"<draw:frame draw:name="Formula" svg:x="9cm" svg:y="6cm" svg:width="6cm" svg:height="4cm"><draw:object xlink:href="./Object 2" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/></draw:frame>"#;
    let math = r#"<math:math xmlns:math="http://www.w3.org/1998/Math/MathML"><math:mi>zeta</math:mi></math:math>"#;
    let pages = format!(
        r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}{ole}{formula}{}</draw:page>"#,
        rect("Alpha", 1),
        rect("Beta", 7)
    );
    let original = open_document(
        OdpFormat::Presentation,
        &pages,
        &[
            ("Object 1", b"opaque spreadsheet"),
            ("Object 2/content.xml", math.as_bytes()),
        ],
    );
    let mut s = import(&original);
    assert_eq!(s.slides()[0].elements.len(), 4);
    let before = s.slides().to_vec();
    let beta = id(&s, "Beta");
    s.bring_to_front(0, beta).unwrap();
    s.move_element(0, beta, 5., 9.).unwrap();
    for format in [OdpFormat::Presentation, OdpFormat::Template] {
        let (bytes, xml) = saved(&s, format, &original, &before);
        in_order(&xml, &[ALPHA, ole, formula, BETA], "embedded");
        let parts = unzip(&bytes);
        assert_eq!(parts["Object 1"], b"opaque spreadsheet");
        assert_eq!(text(&parts, "Object 2/content.xml"), math);
        assert!(!parts.keys().any(|name| name.starts_with("Pictures/")));
    }
    let (_, xml) = saved(&s, OdpFormat::FlatXml, &original, &before);
    in_order(
        &xml,
        &[
            ALPHA,
            r#"draw:name="Sheet""#,
            // The spreadsheet in base64.
            "b3BhcXVlIHNwcmVhZHNoZWV0",
            r#"draw:name="Formula""#,
            "<math:mi>zeta</math:mi>",
            BETA,
        ],
        "flat",
    );
    assert!(!xml.contains("./Object"), "{xml}");
}

// PowerPoint

const FOREIGN: [&str; 4] = [
    r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="10" name="Team"/><p:cNvGraphicFramePr/><p:nvPr><p:custDataLst><p:custData r:id="rId6"/></p:custDataLst></p:nvPr></p:nvGraphicFramePr><p:xfrm><a:off x="190500" y="1143000"/><a:ext cx="1905000" cy="762000"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/diagram"><dgm:relIds xmlns:dgm="http://schemas.openxmlformats.org/drawingml/2006/diagram" r:dm="rId2"/></a:graphicData></a:graphic></p:graphicFrame>"#,
    r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:am3d="http://schemas.microsoft.com/office/drawing/2017/model3d" Requires="am3d"><p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="11" name="Boat"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="2286000" y="1143000"/><a:ext cx="1905000" cy="762000"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.microsoft.com/office/drawing/2017/model3d"><am3d:model3d r:embed="rId3"/></a:graphicData></a:graphic></p:graphicFrame></mc:Choice><mc:Fallback><p:pic><p:nvPicPr><p:cNvPr id="11" name="Boat"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId4"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="2286000" y="1143000"/><a:ext cx="1905000" cy="762000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic></mc:Fallback></mc:AlternateContent>"#,
    r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="12" name="Sheet"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="4381500" y="1143000"/><a:ext cx="1905000" cy="762000"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/presentationml/2006/ole"><p:oleObj name="Sheet" r:id="rId5" imgW="100" imgH="100" progId="Excel.Sheet.12"><p:embed/></p:oleObj></a:graphicData></a:graphic></p:graphicFrame>"#,
    r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="13" name="Vendor"/><p:cNvGraphicFramePr/><p:nvPr><p:extLst><p:ext uri="{11111111-1111-1111-1111-111111111111}"><v:tag xmlns:v="urn:example:vendor" v:id="7"/></p:ext></p:extLst></p:nvPr></p:nvGraphicFramePr><p:xfrm><a:off x="6477000" y="1143000"/><a:ext cx="1905000" cy="762000"/></p:xfrm><a:graphic><a:graphicData uri="urn:example:vendor"><v:thing xmlns:v="urn:example:vendor"/></a:graphicData></a:graphic></p:graphicFrame>"#,
];

fn mixed() -> Parts {
    let [team, boat, sheet, vendor] = FOREIGN;
    let objects = [
        shape(2, [20, 20, 200, 60], "", &line("Alpha")).as_str(),
        team,
        boat,
        shape(3, [240, 20, 200, 60], "", &line("Beta")).as_str(),
        sheet,
        vendor,
        shape(4, [460, 20, 200, 60], "", &line("Gamma")).as_str(),
    ]
    .concat();
    let links = [
        ("diagramData", "../diagrams/data3.xml"),
        ("model3d", "../model3d/model1.glb"),
        ("image", "../media/image5.png"),
        ("package", "../embeddings/Sheet1.xlsx"),
        ("customXml", "../../customXml/item1.xml"),
    ];
    let mut parts = deck(
        &write_pptx_bytes(&blank()).unwrap(),
        &[Page {
            objects,
            links: links
                .map(|(role, to)| (role, to.to_owned(), false))
                .to_vec(),
            ..Default::default()
        }],
    );
    let targets: [(&str, &[u8]); 4] = [
        ("ppt/diagrams/data3.xml", b"<dataModel><ptLst/></dataModel>"),
        ("ppt/model3d/model1.glb", b"glTF opaque"),
        ("ppt/embeddings/Sheet1.xlsx", b"opaque workbook"),
        ("customXml/item1.xml", b"<tag/>"),
    ];
    for (name, data) in targets {
        parts.insert(name.to_owned(), data.to_vec());
    }
    parts.insert("ppt/media/image5.png".into(), samples::png(70));
    let types = text(&parts, "[Content_Types].xml").replace(
        "</Types>",
        r#"<Default Extension="glb" ContentType="model/gltf.binary"/><Default Extension="xlsx" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"/></Types>"#,
    );
    parts.insert("[Content_Types].xml".into(), types.into_bytes());
    parts
}

fn with_macros(mut parts: Parts) -> Parts {
    let types = text(&parts, "[Content_Types].xml")
        .replace(
            "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
            "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
        )
        .replace(
            "</Types>",
            r#"<Override PartName="/ppt/vbaProject.bin" ContentType="application/vnd.ms-office.vbaProject"/></Types>"#,
        );
    parts.insert("[Content_Types].xml".into(), types.into_bytes());
    let rels = "ppt/_rels/presentation.xml.rels";
    let xml = text(&parts, rels).replace(
        "</Relationships>",
        r#"<Relationship Id="rVba" Type="http://schemas.microsoft.com/office/2006/relationships/vbaProject" Target="vbaProject.bin"/></Relationships>"#,
    );
    parts.insert(rels.into(), xml.into_bytes());
    parts.insert("ppt/vbaProject.bin".into(), b"VBA".to_vec());
    parts
}

#[test]
fn powerpoint_objects_stay_verbatim_beside_edited_ones() {
    let [team, boat, sheet, vendor] = FOREIGN;
    let cases: [(&str, Edit, &[&str]); 5] = [
        (
            "reworded",
            |s| {
                let beta = id(s, "Beta");
                let new = vec![TextParagraph::plain("Changed", 18., false)];
                s.set_shape_paragraphs(0, beta, new).unwrap();
            },
            &[">Alpha<", team, boat, "Changed", sheet, vendor, ">Gamma<"],
        ),
        (
            "added",
            |s| {
                add(s, "Delta");
            },
            &[
                ">Alpha<", team, boat, ">Beta<", sheet, vendor, ">Gamma<", "Delta",
            ],
        ),
        (
            "to the front",
            |s| {
                let alpha = id(s, "Alpha");
                s.bring_to_front(0, alpha).unwrap();
            },
            &[team, boat, ">Beta<", sheet, vendor, ">Gamma<", ">Alpha<"],
        ),
        (
            "to the back",
            |s| {
                let gamma = id(s, "Gamma");
                s.send_to_back(0, gamma).unwrap();
            },
            &[">Gamma<", ">Alpha<", team, boat, ">Beta<", sheet, vendor],
        ),
        (
            "deleted",
            |s| {
                let beta = id(s, "Beta");
                s.delete_element(0, beta).unwrap();
            },
            &[">Alpha<", team, boat, sheet, vendor, ">Gamma<"],
        ),
    ];
    for (parts, format) in [
        (mixed(), PowerPointFormat::Presentation),
        (with_macros(mixed()), PowerPointFormat::MacroEnabled),
    ] {
        let original = zip_up(&parts);
        for (what, edit, expected) in &cases {
            let mut s = import(&original);
            let before = s.slides().to_vec();
            let kinds: Vec<_> = before[0]
                .elements
                .iter()
                .filter_map(|el| match el.kind {
                    ElementKind::Kept { what, .. } => Some(what),
                    _ => None,
                })
                .collect();
            assert_eq!(
                kinds,
                [
                    KeptKind::Diagram,
                    KeptKind::Model,
                    KeptKind::Ole,
                    KeptKind::Object
                ]
            );
            edit(&mut s);
            // The whole writer, and what Save takes when it can.
            let written = write_powerpoint_bytes(&s, format).unwrap_or_else(|e| panic!("{e:#}"));
            let patched = patch_powerpoint(&original, &before, &s, format);
            for bytes in [Some(written), patched].into_iter().flatten() {
                let now = unzip(&bytes);
                let xml = text(&now, "ppt/slides/slide1.xml");
                in_order(&xml, expected, what);
                for (path, data) in &parts {
                    let edited = matches!(
                        path.as_str(),
                        "ppt/slides/slide1.xml" | "[Content_Types].xml"
                    );
                    assert!(edited || now.get(path) == Some(data), "{what}: {path}");
                }
                assert_eq!(now.len(), parts.len(), "{what}: nothing became a picture");
            }
        }
    }
}

/// A group with more objects than a slide of the editor holds is one object.
/// It used to make every slide of the presentation pictures or plain shapes.
#[test]
fn a_group_too_large_to_open_stays_whole() {
    let members: String = (0..1100)
        .map(|i| shape(100 + i, [(i % 40) as i32 * 5, 100, 4, 4], "", ""))
        .collect();
    let group = format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="50" name="Crowd"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="952500"/><a:ext cx="1905000" cy="38100"/><a:chOff x="0" y="952500"/><a:chExt cx="1905000" cy="38100"/></a:xfrm></p:grpSpPr>{members}</p:grpSp>"#
    );
    let mut parts = mixed();
    let path = "ppt/slides/slide1.xml";
    let xml = text(&parts, path).replacen("</p:spTree>", &format!("{group}</p:spTree>"), 1);
    parts.insert(path.into(), xml.into_bytes());
    let mut s = import(&zip_up(&parts));
    assert!(s.slides()[0].is_kept());
    let top = s.slides()[0].elements.last().unwrap();
    assert!(
        matches!(
            &top.kind,
            ElementKind::Kept {
                what: KeptKind::Group,
                ..
            }
        ),
        "{:?}",
        top.kind
    );
    let beta = id(&s, "Beta");
    s.move_element(0, beta, 5., 5.).unwrap();
    let xml = text(&unzip(&write_pptx_bytes(&s).unwrap()), path);
    let [team, boat, sheet, vendor] = FOREIGN;
    in_order(&xml, &[team, boat, sheet, vendor, &group], "large group");
}

/// One slide that is more than the editor holds is no reason to take the
/// others apart.
#[test]
fn a_slide_too_large_to_open_leaves_the_others_whole() {
    let crowd: String = (0..1100)
        .map(|i| shape(100 + i, [(i % 40) as i32 * 5, 100, 4, 4], "", ""))
        .collect();
    let first = mixed();
    let mut parts = first.clone();
    // The second slide: one more like the first, with other objects.
    let one = text(&first, "ppt/slides/slide1.xml");
    let art = one.find("<p:grpSpPr/>").unwrap() + "<p:grpSpPr/>".len();
    let (start, rest) = one.split_at(art);
    let end = rest.find("</p:spTree>").unwrap();
    parts.insert(
        "ppt/slides/slide2.xml".into(),
        format!("{start}{crowd}{}", &rest[end..]).into_bytes(),
    );
    let layout = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout2.xml"/></Relationships>"#;
    parts.insert(
        "ppt/slides/_rels/slide2.xml.rels".into(),
        layout.as_bytes().to_vec(),
    );
    for (path, from, to) in [
        (
            "[Content_Types].xml",
            "</Types>",
            r#"<Override PartName="/ppt/slides/slide2.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/></Types>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            "</Relationships>",
            r#"<Relationship Id="rId99" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide2.xml"/></Relationships>"#,
        ),
        (
            "ppt/presentation.xml",
            "</p:sldIdLst>",
            r#"<p:sldId id="999" r:id="rId99"/></p:sldIdLst>"#,
        ),
    ] {
        let xml = text(&parts, path).replacen(from, to, 1);
        parts.insert(path.into(), xml.into_bytes());
    }
    blank();
    let deck = open(&zip_up(&parts)).unwrap();
    assert_eq!(deck.len(), 2);
    let drawn = std::cell::Cell::new(0);
    let (mut s, flat) = DeckSession::import(&deck, |_| {
        drawn.set(drawn.get() + 1);
        Ok(samples::png(40))
    })
    .unwrap_or_else(|e| panic!("{e:#}"));
    assert!(flat && drawn.get() == 1, "only the large one is a picture");
    assert!(s.slides()[0].is_kept() && !s.slides()[1].is_kept());
    let beta = id(&s, "Beta");
    s.move_element(0, beta, 5., 5.).unwrap();
    let xml = text(
        &unzip(&write_pptx_bytes(&s).unwrap()),
        "ppt/slides/slide1.xml",
    );
    in_order(&xml, &FOREIGN, "beside a large slide");
}
