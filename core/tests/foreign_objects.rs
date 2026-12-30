// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! What the editor has no tools for stays on its slide as it was written, at
//! its place in the order, whatever happens to the objects around it.
use samples::{Page, Parts, deck, line, shape, text, unzip, zip_up};
use shara2e7_core::{
    Box2,
    edit::{
        DeckSession, Design, EditableSlide, ElementKind, Hyperlink, KeptKind, MAX_UNDO_STEPS,
        ShapeKind, SlideAspect, Stack, TextParagraph, Transition,
        checker::Problem,
        media::{Captions, Clip},
    },
    loss::LossKind,
    open,
    write::{
        OdpFormat, PowerPointFormat, odp_rewrites, patch_powerpoint, write_odp_format_bytes,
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
type Names<'a> = &'a [&'a str];

#[test]
fn foreign_drawings_keep_their_place_between_edited_objects() {
    let cases: [(&str, Edit, &[&str]); 7] = [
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
            "to the back",
            |s| {
                let gamma = id(s, "Gamma");
                s.send_to_back(0, gamma).unwrap();
            },
            &[GAMMA, ALPHA, INK, BETA, BUTTON, STEPS, NOTES],
        ),
        (
            "added below",
            |s| {
                let delta = add(s, "Delta");
                s.send_to_back(0, delta).unwrap();
            },
            &["Delta", ALPHA, INK, BETA, BUTTON, GAMMA, STEPS, NOTES],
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

/// The same two objects in the same new order, and still another place for what is
/// between them: it depends on the one that was moved.
#[test]
fn a_foreign_drawing_stays_beside_the_object_that_was_not_moved() {
    let pages = format!(
        r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}{INK}{}</draw:page>"#,
        rect("Alpha", 1),
        rect("Beta", 7)
    );
    let cases: [(&str, Edit, &[&str]); 4] = [
        (
            "Alpha to the front",
            |s| {
                let alpha = id(s, "Alpha");
                s.bring_to_front(0, alpha).unwrap();
            },
            &[INK, BETA, ALPHA],
        ),
        (
            "Beta to the back",
            |s| {
                let beta = id(s, "Beta");
                s.send_to_back(0, beta).unwrap();
            },
            &[BETA, ALPHA, INK],
        ),
        (
            "Beta to the back, and undone",
            |s| {
                let beta = id(s, "Beta");
                s.send_to_back(0, beta).unwrap();
                assert!(s.undo());
                s.move_element(0, beta, 5., 9.).unwrap();
            },
            &[ALPHA, INK, BETA],
        ),
        (
            "Beta to the back, then to the front",
            |s| {
                let beta = id(s, "Beta");
                s.send_to_back(0, beta).unwrap();
                s.bring_to_front(0, beta).unwrap();
                s.move_element(0, beta, 5., 9.).unwrap();
            },
            &[ALPHA, INK, BETA],
        ),
    ];
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        let original = open_document(format, &pages, &[]);
        for (what, edit, expected) in &cases {
            let mut s = import(&original);
            let before = s.slides().to_vec();
            edit(&mut s);
            let (_, xml) = saved(&s, format, &original, &before);
            in_order(&xml, expected, &format!("{format:?}, {what}"));
        }
    }
}

/// Which side of a drawing an object is on depends on every step that led there, not on
/// the last one, and not on whether what it went past is still on the slide.
#[test]
fn a_foreign_drawing_stays_in_place_through_several_steps() {
    let slide = |objects: &[&str]| {
        format!(
            r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}</draw:page>"#,
            objects.concat()
        )
    };
    let [alpha, beta, gamma] = [("Alpha", 1), ("Beta", 7), ("Gamma", 13)].map(|(s, x)| rect(s, x));
    let early = slide(&[&alpha, INK, &beta, &gamma]);
    let late = slide(&[&alpha, &beta, INK, &gamma]);
    let cases: [(&str, &str, Edit, &[&str]); 11] = [
        (
            "to the back past one that is deleted",
            &early,
            |s| {
                let [alpha, beta] = ["Alpha", "Beta"].map(|name| id(s, name));
                s.send_to_back(0, beta).unwrap();
                s.delete_element(0, alpha).unwrap();
            },
            &[BETA, INK, GAMMA],
        ),
        (
            "to the front past one that is deleted",
            &late,
            |s| {
                let [beta, gamma] = ["Beta", "Gamma"].map(|name| id(s, name));
                s.bring_to_front(0, beta).unwrap();
                s.delete_element(0, gamma).unwrap();
            },
            &[ALPHA, INK, BETA],
        ),
        (
            "to the back and one step forward",
            &late,
            |s| {
                let beta = id(s, "Beta");
                s.send_to_back(0, beta).unwrap();
                s.stack_elements(0, &[beta], Stack::Forward).unwrap();
                s.move_element(0, beta, 5., 9.).unwrap();
            },
            &[ALPHA, BETA, INK, GAMMA],
        ),
        (
            "to the back and one step forward, one of them undone",
            &late,
            |s| {
                let beta = id(s, "Beta");
                s.send_to_back(0, beta).unwrap();
                s.stack_elements(0, &[beta], Stack::Forward).unwrap();
                assert!(s.undo());
            },
            &[BETA, ALPHA, INK, GAMMA],
        ),
        (
            "one step back",
            &early,
            |s| {
                let gamma = id(s, "Gamma");
                s.stack_elements(0, &[gamma], Stack::Backward).unwrap();
            },
            &[ALPHA, INK, GAMMA, BETA],
        ),
        (
            "one step forward",
            &late,
            |s| {
                let alpha = id(s, "Alpha");
                s.stack_elements(0, &[alpha], Stack::Forward).unwrap();
            },
            &[BETA, ALPHA, INK, GAMMA],
        ),
        (
            "a new one stays on top",
            &late,
            |s| {
                add(s, "Delta");
                let gamma = id(s, "Gamma");
                s.bring_to_front(0, gamma).unwrap();
            },
            &[ALPHA, BETA, INK, "Delta", GAMMA],
        ),
        (
            // The objects are in their old order, and the drawing is not.
            "to the back, one step forward and nothing else",
            &early,
            |s| {
                let beta = id(s, "Beta");
                s.send_to_back(0, beta).unwrap();
                s.stack_elements(0, &[beta], Stack::Forward).unwrap();
            },
            &[ALPHA, BETA, INK, GAMMA],
        ),
        (
            "one step up and down after one was deleted",
            &late,
            |s| {
                let [alpha, beta] = ["Alpha", "Beta"].map(|name| id(s, name));
                s.delete_element(0, beta).unwrap();
                s.stack_elements(0, &[alpha], Stack::Forward).unwrap();
                s.stack_elements(0, &[alpha], Stack::Backward).unwrap();
            },
            &[INK, ALPHA, GAMMA],
        ),
        (
            "one step up and down before one was deleted",
            &late,
            |s| {
                let [alpha, beta] = ["Alpha", "Beta"].map(|name| id(s, name));
                s.stack_elements(0, &[alpha], Stack::Forward).unwrap();
                s.stack_elements(0, &[alpha], Stack::Backward).unwrap();
                s.delete_element(0, beta).unwrap();
            },
            &[ALPHA, INK, GAMMA],
        ),
        (
            "one step up and down past a group",
            &early,
            |s| {
                let [alpha, beta, gamma] = ["Alpha", "Beta", "Gamma"].map(|name| id(s, name));
                s.group_elements(0, &[beta, gamma]).unwrap();
                s.stack_elements(0, &[alpha], Stack::Forward).unwrap();
                s.stack_elements(0, &[alpha], Stack::Backward).unwrap();
            },
            &[INK, ALPHA, BETA, GAMMA],
        ),
    ];
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        for (what, page, edit, expected) in &cases {
            let original = open_document(format, page, &[]);
            let mut s = import(&original);
            let before = s.slides().to_vec();
            edit(&mut s);
            let (first, xml) = saved(&s, format, &original, &before);
            in_order(&xml, expected, &format!("{format:?}, {what}"));
            // The steps before a save are in its file. They don't count again.
            let between = s.slides().to_vec();
            let top = s.slides()[0].elements.last().unwrap().id;
            s.move_element(0, top, 3., 3.).unwrap();
            let (_, xml) = saved(&s, format, &first, &between);
            in_order(&xml, expected, &format!("{format:?}, {what}, again"));
        }
    }
}

/// Undo can go back past a save. The next one goes over the file of the last one.
#[test]
fn a_foreign_drawing_goes_back_with_an_undo_past_a_save() {
    let page = format!(
        r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}{INK}{}</draw:page>"#,
        rect("Alpha", 1),
        rect("Beta", 7)
    );
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        let what = format!("{format:?}");
        let original = open_document(format, &page, &[]);
        let mut s = import(&original);
        let opened = s.slides().to_vec();
        let alpha = id(&s, "Alpha");
        s.bring_to_front(0, alpha).unwrap();
        let (first, xml) = saved(&s, format, &original, &opened);
        in_order(&xml, &[INK, BETA, ALPHA], &what);
        let before = s.slides().to_vec();
        assert!(s.undo());
        let (second, xml) = saved(&s, format, &first, &before);
        in_order(&xml, &[ALPHA, INK, BETA], &what);
        let before = s.slides().to_vec();
        assert!(s.redo());
        let (_, xml) = saved(&s, format, &second, &before);
        in_order(&xml, &[INK, BETA, ALPHA], &what);
    }
}

/// An object that is the outermost one for the editor can still have a drawing in front of
/// it or behind it. To the front and to the back go past that too.
#[test]
fn the_outermost_objects_go_past_foreign_drawings() {
    let [alpha, beta] = [rect("Alpha", 1), rect("Beta", 7)];
    let cases: [(Names, Names, Stack, Names); 4] = [
        (
            &[&alpha, &beta, INK],
            &["Beta"],
            Stack::Front,
            &[ALPHA, INK, BETA],
        ),
        (
            &[INK, &alpha, &beta],
            &["Alpha"],
            Stack::Back,
            &[ALPHA, INK, BETA],
        ),
        (
            &[&alpha, INK, &beta],
            &["Alpha", "Beta"],
            Stack::Front,
            &[INK, ALPHA, BETA],
        ),
        (
            &[&alpha, INK, &beta],
            &["Alpha", "Beta"],
            Stack::Back,
            &[ALPHA, BETA, INK],
        ),
    ];
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        for (objects, chosen, to, expected) in &cases {
            let what = format!("{format:?}, {chosen:?} {to:?}");
            let page = format!(
                r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}</draw:page>"#,
                objects.concat()
            );
            let original = open_document(format, &page, &[]);
            let mut s = import(&original);
            let before = s.slides().to_vec();
            let chosen: Vec<_> = chosen.iter().map(|name| id(&s, name)).collect();
            s.stack_elements(0, &chosen, *to).unwrap();
            assert_ne!(s.slides(), before, "{what}");
            let lost = odp_rewrites(&s, format, (&original, &before)).unwrap();
            assert!(lost.elements.is_empty(), "{what}: {lost:?}");
            assert!(!lost.embedded && !lost.rasterized && !lost.media, "{what}");
            let (bytes, xml) = saved(&s, format, &original, &before);
            in_order(&xml, expected, &what);
            // The next file has nothing left to go past.
            let mut again = import(&bytes);
            let opened = again.slides().to_vec();
            let chosen: Vec<_> = chosen_names(&s, &chosen)
                .iter()
                .map(|name| id(&again, name))
                .collect();
            again.stack_elements(0, &chosen, *to).unwrap();
            assert_eq!(again.slides(), opened, "{what}");
        }
    }
}

fn chosen_names(s: &DeckSession, ids: &[u64]) -> Vec<String> {
    let slide = &s.slides()[0];
    ids.iter()
        .map(|id| words(slide.element(*id).unwrap()))
        .collect()
}

/// The file with another text in this part, or in all of a flat file.
fn with_part(bytes: &[u8], part: &str, old: &str, new: &str) -> Vec<u8> {
    let edit = |xml: &str| {
        assert_eq!(xml.matches(old).count(), 1, "{old}");
        xml.replace(old, new).into_bytes()
    };
    if !bytes.starts_with(b"PK") {
        return edit(std::str::from_utf8(bytes).unwrap());
    }
    let mut parts = unzip(bytes);
    let edited = edit(&text(&parts, part));
    parts.insert(part.into(), edited);
    zip_up(&parts)
}

/// The file with an object on the master of its slide.
fn with_master(bytes: &[u8], object: &str) -> Vec<u8> {
    with_part(
        bytes,
        "styles.xml",
        r#" style:page-layout-name="L"/>"#,
        &format!(r#" style:page-layout-name="L">{object}</style:master-page>"#),
    )
}

/// The file with a page that does not show what is on its master.
fn with_hidden_master(bytes: &[u8]) -> Vec<u8> {
    let style = r#"<style:style style:name="dp1" style:family="drawing-page"><style:drawing-page-properties presentation:background-objects-visible="false"/></style:style>"#;
    let (gr, page) = (
        r#"<style:style style:name="gr1""#,
        r#"<draw:page draw:name="page1""#,
    );
    let bytes = with_part(bytes, "content.xml", gr, &format!("{style}{gr}"));
    let styled = format!(r#"{page} draw:style-name="dp1""#);
    with_part(&bytes, "content.xml", page, &styled)
}

fn all_words(s: &DeckSession) -> Vec<String> {
    s.slides()[0].elements.iter().map(words).collect()
}

/// The style of the only page of a file.
fn page_style(xml: &str) -> &str {
    let (_, name) = on_page(xml).split_once(r#"draw:style-name=""#).unwrap();
    let name = format!(r#"style:name="{}""#, name.split('"').next().unwrap());
    let (_, style) = xml.split_once(&name).unwrap();
    style.split("</style:style>").next().unwrap()
}

const HIDDEN: &str = r#"presentation:background-objects-visible="false""#;

/// The only page of a file.
fn on_page(xml: &str) -> &str {
    let start = xml.find("<draw:page ").unwrap();
    &xml[start..xml.rfind("</draw:page>").unwrap()]
}

/// What is on the master is behind all that is on the page. An object of it that goes past
/// something on the page has to be on the page itself.
#[test]
fn an_object_of_the_master_goes_past_what_is_on_the_page() {
    const MASTER: &str = r#"draw:name="Master""#;
    let [alpha, beta] = [rect("Alpha", 1), rect("Beta", 7)];
    let front: Edit = |s| {
        let master = id(s, "Master");
        s.bring_to_front(0, master).unwrap();
    };
    let back: Edit = |s| {
        let alpha = id(s, "Alpha");
        s.send_to_back(0, alpha).unwrap();
    };
    let cases: [(Names, Edit, Names); 3] = [
        (&[&alpha, INK, &beta], front, &[ALPHA, INK, BETA, MASTER]),
        (&[INK, &alpha], back, &[ALPHA, MASTER, INK]),
        // Past nothing that the editor shows.
        (&[INK], front, &[INK, MASTER]),
    ];
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        for (objects, edit, expected) in &cases {
            let what = format!("{format:?}, {expected:?}");
            let page = format!(
                r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}</draw:page>"#,
                objects.concat()
            );
            let original = with_master(&open_document(format, &page, &[]), &rect("Master", 13));
            let mut s = import(&original);
            assert_eq!(words(&s.slides()[0].elements[0]), "Master", "{what}");
            let before = s.slides().to_vec();
            // As long as it stays behind the others, it stays on the master.
            let last = s.slides()[0].elements.last().unwrap().id;
            if objects.len() > 1 {
                s.move_element(0, last, 3., 3.).unwrap();
                let (_, xml) = saved(&s, format, &original, &before);
                assert!(!on_page(&xml).contains(MASTER), "{what}");
                assert!(!xml.contains("background-objects-visible"), "{what}");
                assert!(s.undo());
            }

            edit(&mut s);
            let lost = odp_rewrites(&s, format, (&original, &before)).unwrap();
            let lost: Vec<_> = lost.elements.into_iter().map(words).collect();
            assert_eq!(lost, ["Master"], "{what}");
            let (first, xml) = saved(&s, format, &original, &before);
            in_order(on_page(&xml), expected, &what);
            assert!(page_style(&xml).contains(HIDDEN), "{what}");
            assert_eq!(all_words(&import(&first)), all_words(&s), "{what}");

            // Now it is on the page, and stays there as it is.
            let before = s.slides().to_vec();
            if objects.len() > 1 {
                s.move_element(0, last, 5., 9.).unwrap();
            }
            let page = on_page(&xml).to_owned();
            let (_, xml) = saved(&s, format, &first, &before);
            in_order(on_page(&xml), expected, &format!("{what}, again"));
            let tag = |page: &str| page[..page.find('>').unwrap()].to_owned();
            assert_eq!(tag(on_page(&xml)), tag(&page), "{what}");

            // Another background needs another style, and the master stays hidden.
            s.set_slide_background(0, [1, 2, 3, 255]).unwrap();
            let (_, xml) = saved(&s, format, &first, &before);
            in_order(on_page(&xml), expected, &format!("{what}, background"));
            assert_ne!(tag(on_page(&xml)), tag(&page), "{what}");
            assert!(page_style(&xml).contains(HIDDEN), "{what}");
        }
    }
}

/// A page can hide what is on its master. Then that is not on the slide either.
#[test]
fn hidden_objects_of_a_master_are_not_on_the_slide() {
    let misplaced = |s: &DeckSession| {
        let findings = s.accessibility().into_iter();
        findings.filter(|f| f.problem == Problem::Order).count()
    };
    let add_title = |s: &mut DeckSession| {
        let mut findings = s.accessibility().into_iter();
        let missing = findings.find(|f| f.problem == Problem::Title).unwrap();
        s.repair(missing, "Harbour").unwrap();
    };
    let page = format!(
        r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}</draw:page>"#,
        rect("Alpha", 1)
    );
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        let document = open_document(format, &page, &[]);
        // Lower than the object that would come after it.
        let low = rect("Master", 13).replace(r#"svg:y="2cm""#, r#"svg:y="10cm""#);
        let original = with_hidden_master(&with_master(&document, &low));
        let mut s = import(&original);
        assert_eq!(all_words(&s), ["Alpha"], "{format:?}");
        assert!(s.slides()[0].hide_master_graphics);
        assert_eq!(misplaced(&s), 0, "{format:?}");
        let before = s.slides().to_vec();
        add_title(&mut s);
        let (bytes, _) = saved(&s, format, &original, &before);
        let mut again = import(&bytes);
        assert_eq!(all_words(&again), ["Harbour", "Alpha"], "{format:?}");
        assert!(again.slides()[0].hide_master_graphics);
        assert_eq!(misplaced(&again), 0, "{format:?}");
        // It can be shown again.
        let before = again.slides().to_vec();
        again.hide_background_graphics(0, false, false).unwrap();
        let (bytes, _) = saved(&again, format, &bytes, &before);
        let shown = import(&bytes);
        assert_eq!(
            all_words(&shown),
            ["Master", "Harbour", "Alpha"],
            "{format:?}"
        );
        assert!(!shown.slides()[0].hide_master_graphics);

        // The new title is behind the object of the master, which then is on the page.
        let original = with_master(&document, &rect("Master", 13));
        let mut s = import(&original);
        assert_eq!(all_words(&s), ["Master", "Alpha"], "{format:?}");
        let before = s.slides().to_vec();
        add_title(&mut s);
        let (bytes, _) = saved(&s, format, &original, &before);
        let again = import(&bytes);
        assert_eq!(
            all_words(&again),
            ["Harbour", "Master", "Alpha"],
            "{format:?}"
        );
        assert!(again.slides()[0].hide_master_graphics);
        assert_eq!(misplaced(&again), 0, "{format:?}");
    }
}

/// The file of the last save hides the master, although the slide in the editor does not
/// say so. The next one does it as well.
#[test]
fn a_deleted_object_of_the_master_does_not_come_back() {
    let page = format!(
        r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}</draw:page>"#,
        rect("Alpha", 1)
    );
    let edits: [Edit; 3] = [
        |s| {
            let master = id(s, "Master");
            s.delete_element(0, master).unwrap();
        },
        |s| s.set_slide_background(0, [1, 2, 3, 255]).unwrap(),
        |s| {
            let transition = Transition {
                kind: 2,
                direction: 0,
                ms: 1000,
            };
            s.set_transition(0, transition, false).unwrap();
        },
    ];
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        let mut file = with_master(&open_document(format, &page, &[]), &rect("Master", 13));
        let mut s = import(&file);
        for (i, edit) in edits.iter().enumerate() {
            let what = format!("{format:?}, {i}");
            let before = s.slides().to_vec();
            edit(&mut s);
            let (bytes, xml) = saved(&s, format, &file, &before);
            assert!(page_style(&xml).contains(HIDDEN), "{what}");
            assert_eq!(all_words(&import(&bytes)), ["Alpha"], "{what}");
            let shown = open(&bytes).unwrap().slide(0).unwrap();
            let texts: Vec<_> = shown.paragraphs.iter().map(|p| p.text.as_str()).collect();
            assert_eq!(texts, ["Alpha"], "{what}");
            file = bytes;
        }
    }
}

/// A page can say itself whether it shows its master, without a style. That goes before
/// what the style says, so it can't stay when the page gets a new one.
#[test]
fn a_new_style_of_a_page_decides_whether_it_shows_its_master() {
    const ATTRIBUTE: &str = "background-objects-visible";
    let show: Edit = |s| s.hide_background_graphics(0, false, false).unwrap();
    let delete: Edit = |s| {
        let master = id(s, "Master");
        s.delete_element(0, master).unwrap();
    };
    let promote: Edit = |s| {
        let master = id(s, "Master");
        s.bring_to_front(0, master).unwrap();
    };
    let turn: Edit = |s| {
        let alpha = id(s, "Alpha");
        s.rotate_element(0, alpha, 30.).unwrap();
    };
    let paint: Edit = |s| s.set_slide_background(0, [1, 2, 3, 255]).unwrap();
    // What the page says, the edits with a save after each, whether the page has a new style
    // then, and what is on the slide.
    type Step<'a> = (Edit, bool, Names<'a>);
    let cases: [(&str, &[Step]); 4] = [
        ("false", &[(show, true, &["Master", "Alpha"])]),
        ("true", &[(delete, true, &["Alpha"])]),
        ("true", &[(promote, true, &["Alpha", "Master"])]),
        (
            "false",
            &[(turn, false, &["Alpha"]), (paint, true, &["Alpha"])],
        ),
    ];
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        for (visible, steps) in cases {
            let page = format!(
                r#"<draw:page draw:name="page1" draw:master-page-name="Default" presentation:{ATTRIBUTE}="{visible}">{}</draw:page>"#,
                rect("Alpha", 1)
            );
            let mut file = with_master(&open_document(format, &page, &[]), &rect("Master", 13));
            let mut s = import(&file);
            assert_eq!(s.slides()[0].hide_master_graphics, visible == "false");
            for (i, (edit, styled, expected)) in steps.iter().enumerate() {
                let what = format!("{format:?}, {visible}, {expected:?}, {i}");
                let before = s.slides().to_vec();
                edit(&mut s);
                let (bytes, xml) = saved(&s, format, &file, &before);
                let tag = on_page(&xml).split('>').next().unwrap();
                assert_eq!(tag.contains(ATTRIBUTE), !styled, "{what}: {tag}");
                let hidden = !expected.starts_with(&["Master"]);
                if *styled {
                    assert_eq!(page_style(&xml).contains(HIDDEN), hidden, "{what}");
                }
                let again = import(&bytes);
                assert_eq!(all_words(&again), *expected, "{what}");
                assert_eq!(again.slides()[0].hide_master_graphics, hidden, "{what}");
                let shown = open(&bytes).unwrap().slide(0).unwrap();
                let texts: Vec<_> = shown.paragraphs.iter().map(|p| p.text.as_str()).collect();
                assert_eq!(texts, *expected, "{what}");
                file = bytes;
            }
        }
    }
}

/// What the slide remembers of its order does not grow with every step.
#[test]
fn many_steps_take_no_more_room_than_a_few() {
    let page = format!(
        r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}{INK}{}{}</draw:page>"#,
        rect("Alpha", 1),
        rect("Beta", 7),
        rect("Gamma", 13)
    );
    let original = open_document(OdpFormat::Presentation, &page, &[]);
    let mut s = import(&original);
    let before = s.slides().to_vec();
    let beta = id(&s, "Beta");
    let turn = |s: &mut DeckSession| {
        s.send_to_back(0, beta).unwrap();
        s.bring_to_front(0, beta).unwrap();
    };
    let room = |s: &DeckSession| format!("{:?}", s.slides()).len();
    turn(&mut s);
    let few = room(&s);
    for _ in 1..1000 {
        turn(&mut s);
    }
    assert_eq!(room(&s), few);
    let expected = [ALPHA, INK, GAMMA, BETA];
    let (_, xml) = saved(&s, OdpFormat::Presentation, &original, &before);
    in_order(&xml, &expected, "2,000 steps");
    let mut undone = 0;
    while s.undo() {
        undone += 1;
    }
    assert_eq!(undone, MAX_UNDO_STEPS);
    let (_, xml) = saved(&s, OdpFormat::Presentation, &original, &before);
    in_order(&xml, &expected, "undone");
}

/// Comments are beside the drawings in the file. One that is written anew takes no
/// drawing's place, in this save and in the next one.
#[test]
fn comments_do_not_move_foreign_drawings() {
    let comment = r#"<office:annotation svg:x="1cm" svg:y="1cm"><dc:creator xmlns:dc="http://purl.org/dc/elements/1.1/">Mira</dc:creator><text:p>Tide</text:p></office:annotation>"#;
    let page = format!(
        r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}{comment}{INK}{}{BUTTON}{}</draw:page>"#,
        rect("Alpha", 1),
        rect("Beta", 7),
        rect("Gamma", 13)
    );
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        let what = format!("{format:?}");
        let original = open_document(format, &page, &[]);
        let mut s = import(&original);
        let before = s.slides().to_vec();
        let alpha = id(&s, "Alpha");
        s.bring_to_front(0, alpha).unwrap();
        s.edit_comment(0, 0, 0, "High water").unwrap();
        let (first, xml) = saved(&s, format, &original, &before);
        in_order(&xml, &[INK, BETA, BUTTON, GAMMA, ALPHA], &what);
        in_order(&xml, &["High water"], &what);
        assert!(!xml.contains("Tide"), "{what}: {xml}");

        // The comment stays now, and is written anew after that.
        let before = s.slides().to_vec();
        s.stack_elements(0, &[alpha], Stack::Backward).unwrap();
        let (second, xml) = saved(&s, format, &first, &before);
        in_order(&xml, &[INK, BETA, BUTTON, ALPHA, GAMMA], &what);
        in_order(&xml, &["High water"], &what);
        let before = s.slides().to_vec();
        s.edit_comment(0, 0, 0, "Low water").unwrap();
        s.stack_elements(0, &[alpha], Stack::Backward).unwrap();
        let (third, xml) = saved(&s, format, &second, &before);
        in_order(&xml, &[INK, ALPHA, BETA, BUTTON, GAMMA], &what);
        let again = import(&third);
        assert_eq!(again.comments(0).len(), 1, "{what}");
        assert_eq!(again.comments(0)[0].post.text, "Low water", "{what}");
    }
}

/// A page can say in which order it is painted. That is the order of the editor too, and
/// a page that is written anew has its objects in it and no old numbers.
#[test]
fn numbers_for_the_order_are_respected_and_not_left_behind() {
    let at = |xml: &str, z: u32| {
        xml.replacen(
            " draw:name=",
            &format!(r#" draw:z-index="{z}" draw:name="#),
            1,
        )
    };
    let pages = format!(
        r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}{}{}</draw:page>"#,
        at(&rect("Alpha", 1), 2),
        at(INK, 1),
        at(&rect("Beta", 7), 0)
    );
    let ink = r#"draw:name="Ink""#;
    let cases: [(&str, Edit, &[&str]); 3] = [
        (
            "moved",
            |s| {
                let beta = id(s, "Beta");
                s.move_element(0, beta, 5., 9.).unwrap();
            },
            &[BETA, ink, ALPHA],
        ),
        (
            "to the front",
            |s| {
                let beta = id(s, "Beta");
                s.bring_to_front(0, beta).unwrap();
            },
            &[ink, ALPHA, BETA],
        ),
        (
            "to the back",
            |s| {
                let alpha = id(s, "Alpha");
                s.send_to_back(0, alpha).unwrap();
            },
            &[ALPHA, BETA, ink],
        ),
    ];
    let order = |s: &DeckSession| -> Vec<_> { s.slides()[0].elements.iter().map(words).collect() };
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        let original = open_document(format, &pages, &[]);
        for (what, edit, expected) in &cases {
            let mut s = import(&original);
            assert_eq!(order(&s), ["Beta", "Alpha"]);
            let before = s.slides().to_vec();
            edit(&mut s);
            let (bytes, xml) = saved(&s, format, &original, &before);
            let what = format!("{format:?}, {what}");
            in_order(&xml, expected, &what);
            assert!(!xml.contains("z-index"), "{what}: {xml}");
            assert_eq!(order(&import(&bytes)), order(&s), "{what}");
        }
    }
}

/// The slides that the links in the texts and tables of a slide lead to.
fn links(s: &DeckSession, slide: usize) -> Vec<usize> {
    let mut found = vec![];
    for el in &s.slides()[slide].elements {
        let paragraphs: Vec<&TextParagraph> = match &el.kind {
            ElementKind::Shape { paragraphs, .. } => paragraphs.iter().collect(),
            ElementKind::Table { rows, .. } => rows
                .iter()
                .flat_map(|row| &row.cells)
                .flat_map(|cell| &cell.paragraphs)
                .collect(),
            _ => vec![],
        };
        for run in paragraphs.iter().flat_map(|p| &p.runs) {
            if let Some(Hyperlink::Slide(id)) = &run.hyperlink {
                let to = s.slides().iter().position(|slide| slide.id == *id);
                found.push(to.expect("a link to no slide"));
            }
        }
    }
    found
}

#[test]
fn links_in_texts_and_tables_lead_to_their_slides() {
    let page = |name: &str, to: &str| {
        let go = format!(
            r##"<text:p><text:a xlink:type="simple" xlink:href="#{to}">Go</text:a></text:p>"##
        );
        format!(
            r#"<draw:page draw:name="{name}" draw:master-page-name="Default"><draw:rect draw:name="Button" draw:style-name="gr1" svg:x="1cm" svg:y="2cm" svg:width="4cm" svg:height="2cm">{go}</draw:rect><draw:frame draw:name="Grid" svg:x="7cm" svg:y="2cm" svg:width="8cm" svg:height="2cm"><table:table xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0"><table:table-column/><table:table-row><table:table-cell>{go}</table:table-cell></table:table-row></table:table></draw:frame></draw:page>"#
        )
    };
    let pages = [
        page("one", "three"),
        page("two", "one"),
        page("three", "two"),
    ]
    .concat();
    for format in [OdpFormat::Presentation, OdpFormat::FlatXml] {
        let original = open_document(format, &pages, &[]);
        let mut s = import(&original);
        for (slide, to) in [(0, 2), (1, 0), (2, 1)] {
            assert_eq!(links(&s, slide), [to, to], "{format:?}, slide {slide}");
        }
        let before = s.slides().to_vec();
        for (slide, was) in before.iter().enumerate() {
            let ids: Vec<_> = was.elements.iter().map(|el| el.id).collect();
            s.move_elements(slide, &ids, 3., 4.).unwrap();
        }
        // The third one first.
        s.move_slide(2, 0).unwrap();
        let (bytes, _) = saved(&s, format, &original, &before);
        let again = import(&bytes);
        for (slide, to) in [(0, 2), (1, 0), (2, 1)] {
            assert_eq!(links(&s, slide), [to, to], "{format:?}, slide {slide}");
            assert_eq!(links(&again, slide), [to, to], "{format:?}, slide {slide}");
        }
    }
}

/// A flat file has no parts for sound and video. It has the picture of a clip, and no
/// link to a part that is not there.
#[test]
fn a_flat_file_has_no_links_to_clips_it_does_not_hold() {
    let mut s = blank();
    let mut clip = Clip::new("wav", b"a short sound".to_vec().into()).unwrap();
    let track = b"WEBVTT\n\n00:00.000 --> 00:01.000\nTide";
    clip.captions = Some(Captions::parse(track).unwrap());
    let poster = clip.icon().unwrap();
    s.insert_clip(0, clip, poster, "Sound".into()).unwrap();
    add(&mut s, "Alpha");
    let flat = |bytes: &[u8]| {
        let xml = std::str::from_utf8(bytes).unwrap();
        assert!(!xml.contains("Media/") && !xml.contains("draw:plugin"));
        let external = &open(bytes).unwrap().external;
        assert!(external.is_empty(), "{external:?}");
        let s = import(bytes);
        assert_eq!(clips(&s).len(), 0);
        assert_eq!(s.slides()[0].elements.len(), 2);
        let mut elements = s.slides()[0].elements.iter();
        assert!(elements.any(|el| matches!(el.kind, ElementKind::Image { .. })));
    };
    flat(&write_odp_format_bytes(&s, OdpFormat::FlatXml, None).unwrap());

    let packed = write_odp_format_bytes(&s, OdpFormat::Presentation, None).unwrap();
    let mut s = import(&packed);
    assert_eq!(clips(&s).len(), 1);
    let before = s.slides().to_vec();
    for edited in [false, true] {
        if edited {
            let alpha = id(&s, "Alpha");
            s.move_element(0, alpha, 5., 9.).unwrap();
        }
        let (bytes, _) = saved(&s, OdpFormat::Presentation, &packed, &before);
        assert_eq!(clips(&import(&bytes)).len(), 1);
        let (bytes, _) = saved(&s, OdpFormat::FlatXml, &packed, &before);
        flat(&bytes);
    }
}

fn clips(s: &DeckSession) -> Vec<&Clip> {
    let elements = s.slides()[0].elements.iter();
    elements
        .filter_map(|el| el.clip().map(AsRef::as_ref))
        .collect()
}

/// A frame can have a clip and no picture for it. The editor shows one, and that is what a
/// flat file has in its place.
#[test]
fn a_clip_without_a_picture_has_one_in_a_flat_file() {
    let sound = r#"<draw:frame draw:name="Sound" svg:x="1cm" svg:y="6cm" svg:width="2cm" svg:height="2cm"><draw:plugin xlink:href="Media/tide.wav" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad" draw:mime-type="application/vnd.sun.star.media"/></draw:frame>"#;
    let page = format!(
        r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}{INK}{sound}</draw:page>"#,
        rect("Alpha", 1)
    );
    let original = open_document(
        OdpFormat::Presentation,
        &page,
        &[("Media/tide.wav", b"a short sound")],
    );
    let mut s = import(&original);
    assert_eq!(clips(&s).len(), 1);
    let before = s.slides().to_vec();
    for edited in [false, true] {
        if edited {
            let alpha = id(&s, "Alpha");
            s.move_element(0, alpha, 5., 9.).unwrap();
        }
        // The package has room for it as it is.
        let (_, xml) = saved(&s, OdpFormat::Presentation, &original, &before);
        in_order(&xml, &[ALPHA, INK, sound], "package");
        let (bytes, xml) = saved(&s, OdpFormat::FlatXml, &original, &before);
        in_order(
            &xml,
            &[ALPHA, INK, r#"draw:name="Sound""#, "<office:binary-data>"],
            "flat",
        );
        assert!(!xml.contains("Media/") && !xml.contains("draw:plugin"));
        let again = import(&bytes);
        let elements = &again.slides()[0].elements;
        assert_eq!(elements.len(), 2);
        let ElementKind::Image { bytes: poster, .. } = &elements[1].kind else {
            panic!("{:?}", elements[1].kind);
        };
        let ElementKind::Image { bytes: icon, .. } = &before[0].elements[1].kind else {
            panic!("{:?}", before[0].elements[1].kind);
        };
        assert_eq!(poster, icon, "edited: {edited}");
    }
}

/// The picture of a clip can be missing in the package, or damaged. The editor shows another
/// one, and a flat file has that instead of a link to nothing.
#[test]
fn a_clip_with_a_broken_picture_has_a_whole_one_in_a_flat_file() {
    let cut = &samples::png(1)[..20];
    let linked = |name: &str| {
        format!(
            r#"<draw:image xlink:href="{name}" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/>"#
        )
    };
    let inline = |data: &str| {
        format!("<draw:image><office:binary-data>{data}</office:binary-data></draw:image>")
    };
    let good = samples::png(3);
    let (whole, malformed) = (linked("Pictures/good.png"), inline("!!!not-base64!!!"));
    // The name, or what else must not be in the flat file.
    let cases: [(&str, String, Option<&[u8]>); 8] = [
        ("Pictures/missing.png", linked("Pictures/missing.png"), None),
        (
            "Pictures/broken.png",
            linked("Pictures/broken.png"),
            Some(b"no picture at all"),
        ),
        ("Pictures/cut.png", linked("Pictures/cut.png"), Some(cut)),
        (
            "<office:binary-data/>",
            "<draw:image><office:binary-data/></draw:image>".into(),
            None,
        ),
        ("!!!not-base64!!!", malformed.clone(), None),
        // A frame can have several pictures. The reader of a flat file needs all of them.
        ("!!!not-base64!!!", format!("{whole}{malformed}"), None),
        ("!!!not-base64!!!", format!("{malformed}{whole}"), None),
        // "not a png"
        ("bm90IGEgcG5n", inline("bm90IGEgcG5n"), None),
    ];
    for (name, image, data) in cases {
        let sound = format!(
            r#"<draw:frame draw:name="Sound" svg:x="1cm" svg:y="6cm" svg:width="2cm" svg:height="2cm"><draw:plugin xlink:href="Media/tide.wav" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad" draw:mime-type="application/vnd.sun.star.media"/>{image}</draw:frame>"#
        );
        let page = format!(
            r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}{INK}{sound}</draw:page>"#,
            rect("Alpha", 1)
        );
        let mut extra: Vec<(&str, &[u8])> = vec![
            ("Media/tide.wav", b"a short sound"),
            ("Pictures/good.png", &good[..]),
        ];
        extra.extend(data.map(|data| (name, data)));
        let original = open_document(OdpFormat::Presentation, &page, &extra);
        let s = import(&original);
        assert_eq!(clips(&s).len(), 1, "{name}");
        let before = s.slides().to_vec();
        let (bytes, xml) = saved(&s, OdpFormat::FlatXml, &original, &before);
        in_order(
            &xml,
            &[ALPHA, INK, r#"draw:name="Sound""#, "<office:binary-data>"],
            name,
        );
        for gone in [name, "Media/", "draw:plugin"] {
            assert!(!xml.contains(gone), "{name}: {gone} in {xml}");
        }
        let external = &open(&bytes).unwrap().external;
        assert!(external.is_empty(), "{name}: {external:?}");
        let again = import(&bytes);
        let [shown, was] =
            [&again.slides()[0], &before[0]].map(|slide| match &slide.elements[1].kind {
                ElementKind::Image { bytes, .. } => bytes.clone(),
                other => panic!("{name}: {other:?}"),
            });
        assert_eq!(shown, was, "{name}");
    }
}

/// The editor still has a clip that the flat file it saved last has no place for. The next
/// package has it again.
#[test]
fn a_clip_comes_back_in_the_package_after_a_flat_file() {
    let mut s = blank();
    let mut clip = Clip::new("wav", b"a short sound".to_vec().into()).unwrap();
    let track = b"WEBVTT\n\n00:00.000 --> 00:01.000\nTide";
    clip.captions = Some(Captions::parse(track).unwrap());
    let poster = clip.icon().unwrap();
    s.insert_clip(0, clip, poster, "Sound".into()).unwrap();
    let packed = write_odp_format_bytes(&s, OdpFormat::Presentation, None).unwrap();
    let s = import(&packed);
    let before = s.slides().to_vec();
    let (flat, _) = saved(&s, OdpFormat::FlatXml, &packed, &before);
    for format in [OdpFormat::Presentation, OdpFormat::Template] {
        let (bytes, xml) = saved(&s, format, &flat, &before);
        assert_eq!(xml.matches("<draw:plugin").count(), 1, "{format:?}");
        let again = import(&bytes);
        assert_eq!(again.slides()[0].elements.len(), 1);
        let clips = clips(&again);
        assert_eq!(clips.len(), 1, "{format:?}");
        assert_eq!(&clips[0].bytes[..], b"a short sound");
        assert!(clips[0].captions.is_some(), "{format:?}");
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

/// A group of these objects and so many small shapes.
fn crowd(objects: &str, count: u32) -> String {
    let members: String = (0..count)
        .map(|i| shape(100 + i, [(i % 40) as i32 * 5, 100, 4, 4], "", ""))
        .collect();
    format!(
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="50" name="Crowd"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="952500"/><a:ext cx="1905000" cy="38100"/><a:chOff x="0" y="952500"/><a:chExt cx="1905000" cy="38100"/></a:xfrm></p:grpSpPr>{objects}{members}</p:grpSp>"#
    )
}

fn is_group(el: &shara2e7_core::edit::SlideElement) -> bool {
    matches!(
        el.kind,
        ElementKind::Kept {
            what: KeptKind::Group,
            ..
        }
    )
}

/// The objects beside a large group have their place on the slide, whether they come
/// before it or after it.
#[test]
fn a_large_group_leaves_room_for_the_objects_after_it() {
    let one = |i: u32| shape(3000 + i, [20, 20, 200, 60], "", &line(&format!("Side {i}")));
    let many: String = (0..30).map(one).collect();
    let (full, almost) = (crowd("", 1024), crowd("", 1000));
    let cases = [
        ("before", one(0) + &full, &full, 1),
        ("after", format!("{full}{}", one(0)), &full, 1),
        ("many after", format!("{almost}{many}"), &almost, 30),
    ];
    for (what, objects, group, beside) in cases {
        let parts = deck(
            &write_pptx_bytes(&blank()).unwrap(),
            &[Page {
                objects,
                ..Default::default()
            }],
        );
        let mut s = import(&zip_up(&parts));
        assert!(s.slides()[0].is_kept(), "{what}");
        let elements = &s.slides()[0].elements;
        assert_eq!(elements.len(), beside + 1, "{what}");
        assert_eq!(elements.iter().filter(|el| is_group(el)).count(), 1);
        let first = id(&s, "Side 0");
        let new = vec![TextParagraph::plain("Changed", 18., false)];
        s.set_shape_paragraphs(0, first, new).unwrap();
        let bytes = write_pptx_bytes(&s).unwrap_or_else(|e| panic!("{e:#}"));
        let xml = text(&unzip(&bytes), "ppt/slides/slide1.xml");
        assert_eq!(xml.matches(group.as_str()).count(), 1, "{what}");
        assert!(xml.contains("Changed"), "{what}");
    }
    // One that fits with them is still a group of objects.
    let parts = deck(
        &write_pptx_bytes(&blank()).unwrap(),
        &[Page {
            objects: crowd("", 994) + &many,
            ..Default::default()
        }],
    );
    let s = import(&zip_up(&parts));
    assert_eq!(s.slides()[0].elements.len(), 1024);
    assert!(!s.slides()[0].elements.iter().any(is_group));
}

/// Each of two groups fits by itself, and not both. The first one is a group of objects, and
/// the second one stays as it is in the file.
#[test]
fn the_second_of_two_groups_that_do_not_fit_together_stays_whole() {
    let first = crowd("", 600);
    let second = first.replace(" id=\"", " id=\"9");
    let side = shape(3000, [20, 20, 200, 60], "", &line("Side"));
    for (what, groups, objects) in [
        ("the first alone", first.clone(), 600),
        ("the second alone", second.clone(), 600),
        ("both", first.clone() + &second, 601),
    ] {
        let parts = deck(
            &write_pptx_bytes(&blank()).unwrap(),
            &[Page {
                objects: side.clone() + &groups,
                ..Default::default()
            }],
        );
        let mut s = import(&zip_up(&parts));
        let slide = &s.slides()[0];
        assert!(slide.is_kept(), "{what}");
        assert_eq!(slide.elements.len(), 1 + objects, "{what}");
        let whole = slide.elements.iter().filter(|el| is_group(el)).count();
        assert_eq!(whole, objects - 600, "{what}");
        assert_eq!(is_group(slide.elements.last().unwrap()), whole == 1);
        let new = vec![TextParagraph::plain("Changed", 18., false)];
        s.set_shape_paragraphs(0, id(&s, "Side"), new).unwrap();
        let bytes = write_pptx_bytes(&s).unwrap_or_else(|e| panic!("{e:#}"));
        let xml = text(&unzip(&bytes), "ppt/slides/slide1.xml");
        assert_eq!(xml.matches(&groups).count(), 1, "{what}");
        assert!(xml.contains("Changed"), "{what}");
    }
}

/// The pictures in a group that stays one object take nothing from the other slides
/// and objects.
#[test]
fn pictures_in_a_large_group_do_not_use_up_the_media() {
    let picture = |id: u32, link: u32| {
        format!(
            r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="Picture {id}"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="rId{link}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr><a:xfrm><a:off x="190500" y="952500"/><a:ext cx="190500" cy="38100"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#
        )
    };
    let large: String = (0..3).map(|i| picture(60 + i, 2 + i)).collect();
    let mut parts = deck(
        &write_pptx_bytes(&blank()).unwrap(),
        &[Page {
            objects: crowd(&large, 1100) + &picture(70, 5),
            links: (1..=4)
                .map(|i| ("image", format!("../media/large{i}.png"), false))
                .collect(),
            ..Default::default()
        }],
    );
    // Together, the first three are all that a presentation can have.
    for i in 1..=4 {
        let mut data = samples::png(i);
        if i < 4 {
            data.resize(8 * 1024 * 1024, 0);
        }
        parts.insert(format!("ppt/media/large{i}.png"), data);
    }
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(vec![]));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for (name, data) in &parts {
        out.start_file(name.as_str(), stored).unwrap();
        std::io::Write::write_all(&mut out, data).unwrap();
    }
    let s = import(&out.finish().unwrap().into_inner());
    let elements = &s.slides()[0].elements;
    assert_eq!(elements.len(), 2);
    assert!(is_group(&elements[0]));
    let top = &elements[1].kind;
    assert!(matches!(top, ElementKind::Image { .. }), "{top:?}");
}

/// What a save would take out of the file, and from which slides.
fn gone(s: &DeckSession) -> Vec<(LossKind, Vec<usize>)> {
    let deleted = s.deleted_objects().into_iter();
    deleted.map(|loss| (loss.kind, loss.slides)).collect()
}

/// Two slides with a diagram each.
fn diagrams() -> DeckSession {
    let uri = "http://schemas.openxmlformats.org/drawingml/2006/diagram";
    let pages = ["Team", "Steps"].map(|name| Page {
        objects: shape(2, [20, 20, 200, 60], "", &line(name))
            + &samples::frame(3, name, [20, 120, 200, 80], uri, "<a:relIds/>"),
        ..Default::default()
    });
    import(&zip_up(&deck(&write_pptx_bytes(&blank()).unwrap(), &pages)))
}

fn diagram(s: &DeckSession, slide: usize) -> u64 {
    let mut elements = s.slides()[slide].elements.iter();
    let found = elements.find(|el| {
        matches!(
            el.kind,
            ElementKind::Kept {
                what: KeptKind::Diagram,
                ..
            }
        )
    });
    found.expect("no diagram").id
}

#[test]
fn a_copy_of_another_diagram_does_not_hide_a_deleted_one() {
    let first = vec![(LossKind::SmartArt, vec![1])];
    let mut s = diagrams();
    assert!(gone(&s).is_empty());
    let team = diagram(&s, 0);
    s.delete_element(0, team).unwrap();
    assert_eq!(gone(&s), first);
    s.duplicate_slide(1).unwrap();
    assert_eq!(gone(&s), first, "beside a copy of the other one");
    let steps = diagram(&s, 1);
    s.duplicate_elements(1, &[steps]).unwrap();
    assert_eq!(gone(&s), first, "beside two copies of the other one");
    for _ in 0..2 {
        assert!(s.undo());
        assert_eq!(gone(&s), first);
    }
    assert!(s.undo());
    assert!(gone(&s).is_empty());
    assert!(s.redo());
    assert_eq!(gone(&s), first);
    // A shape in its place is not it.
    add(&mut s, "Team");
    assert_eq!(gone(&s), first);
}

#[test]
fn a_diagram_on_another_slide_is_not_deleted() {
    let mut s = diagrams();
    let team = diagram(&s, 0);
    let copied = s.copy_elements(0, &[team]).unwrap();
    s.delete_element(0, team).unwrap();
    s.paste(1, &copied.html, Design::Keep).unwrap();
    assert!(gone(&s).is_empty());
    // Now it is gone from there too.
    let first = s.slides()[1].elements.last().unwrap().id;
    s.delete_element(1, first).unwrap();
    assert_eq!(gone(&s), [(LossKind::SmartArt, vec![1])]);
    // A deleted slide takes what was on it along.
    s.delete_slide(0).unwrap();
    assert!(gone(&s).is_empty());
}

#[test]
fn one_of_two_equal_diagrams_on_a_slide_is_missed() {
    let mut s = diagrams();
    let team = diagram(&s, 0);
    let copy = s.duplicate_elements(0, &[team]).unwrap()[0];
    s.mark_clean();
    assert!(gone(&s).is_empty());
    s.delete_element(0, copy).unwrap();
    assert_eq!(gone(&s), [(LossKind::SmartArt, vec![1])]);
}

/// A group with more objects than a slide of the editor holds is one object.
/// It used to make every slide of the presentation pictures or plain shapes.
#[test]
fn a_group_too_large_to_open_stays_whole() {
    let group = crowd("", 1100);
    let mut parts = mixed();
    let path = "ppt/slides/slide1.xml";
    let xml = text(&parts, path).replacen("</p:spTree>", &format!("{group}</p:spTree>"), 1);
    parts.insert(path.into(), xml.into_bytes());
    let mut s = import(&zip_up(&parts));
    assert!(s.slides()[0].is_kept());
    let top = s.slides()[0].elements.last().unwrap();
    assert!(is_group(top), "{:?}", top.kind);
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
