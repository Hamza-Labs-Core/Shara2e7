// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! What an edit takes away without anybody asking is kept, or named.
use samples::{Page, Parts, deck, pages, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{DeckSession, Design, ElementKind, SlideAspect, Stack},
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const SLIDE: &str = "ppt/slides/slide1.xml";
const MAIN: &str = "ppt/presentation.xml";

fn file(pages: &[Page]) -> Parts {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    deck(&write_pptx_bytes(&blank).unwrap(), pages)
}

fn read(parts: &Parts) -> DeckSession {
    let deck = open(&zip_up(parts)).unwrap();
    let (s, _) = DeckSession::import(&deck, |_| panic!("a slide became a picture")).unwrap();
    assert!(s.slides().iter().all(|slide| slide.is_kept()));
    s
}

fn save(s: &DeckSession) -> Parts {
    unzip(&write_pptx_bytes(s).unwrap())
}

fn sample(name: &str) -> Page {
    pages().into_iter().find(|p| p.name == name).unwrap()
}

/// The numbers of the slides, in their order.
fn numbers(parts: &Parts) -> Vec<u32> {
    let xml = text(parts, MAIN);
    let ids = xml.split("<p:sldId ").skip(1);
    ids.map(|rest| rest.split('"').nth(1).unwrap().parse().unwrap())
        .collect()
}

#[test]
fn a_slide_number_stays_a_field_when_its_look_changes() {
    let body = r#"<a:p><a:fld id="{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}" type="slidenum"><a:rPr lang="en-US"/><a:t>1</a:t></a:fld></a:p>"#;
    let mut s = read(&file(&[Page {
        name: "number",
        objects: shape(2, [60, 60, 100, 40], "", body),
        ..Default::default()
    }]));
    let el = &s.slides()[0].elements[0];
    let ElementKind::Shape { paragraphs, .. } = &el.kind else {
        panic!()
    };
    let (id, mut lines) = (el.id, paragraphs.clone());
    lines[0].runs[0].bold = true;
    s.set_shape_paragraphs(0, id, lines).unwrap();
    let xml = text(&save(&s), SLIDE);
    assert!(xml.contains(r#"b="1""#), "{xml}");
    assert!(
        xml.contains(r#"type="slidenum""#) || !s.losses().is_empty(),
        "the slide number is plain text now: {xml}"
    );
}

#[test]
fn a_slide_that_is_cut_and_pasted_keeps_its_links_and_comments() {
    let mut parts = file(&pages());
    let rels = "ppt/slides/_rels/slide1.xml.rels";
    let comment = r#"<p:cmLst xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:cm authorId="0" dt="2026-01-01T00:00:00.000" idx="1"><p:pos x="10" y="10"/><p:text>Check the tides</p:text></p:cm></p:cmLst>"#;
    parts.insert("ppt/comments/comment1.xml".into(), comment.into());
    for (path, end, more) in [
        (
            rels,
            "</Relationships>",
            r#"<Relationship Id="rIdC" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="../comments/comment1.xml"/>"#,
        ),
        (
            "[Content_Types].xml",
            "</Types>",
            r#"<Override PartName="/ppt/comments/comment1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.comments+xml"/>"#,
        ),
    ] {
        let xml = text(&parts, path).replace(end, &format!("{more}{end}"));
        parts.insert(path.into(), xml.into());
    }
    let mut s = read(&parts);
    let html = s.copy_slides(&[0]).unwrap().html;
    s.delete_slide(0).unwrap();
    s.paste(0, &html, Design::Keep).unwrap();
    let saved = save(&s);
    let has = |what: &str| {
        let mut xml = saved.iter().filter(|(path, _)| path.ends_with(".xml"));
        xml.any(|(_, data)| String::from_utf8_lossy(data).contains(what))
    };
    let named = format!("{:?}", s.losses());
    assert!(
        has("hlinksldjump") || named.contains("Links"),
        "link: {named}"
    );
    assert!(
        has("Check the tides") || named.contains("Comments"),
        "comment: {named}"
    );
}

/// The second box appears after a click on the first one.
fn triggered() -> Page {
    let mut page = sample("animation");
    let effect = r#"<p:par><p:cTn id="3" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:set><p:cBhvr><p:cTn id="4" dur="1" fill="hold"/><p:tgtEl><p:spTgt spid="3"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set></p:childTnLst></p:cTn></p:par>"#;
    let click =
        r#"<p:cond evt="onClick" delay="0"><p:tgtEl><p:spTgt spid="2"/></p:tgtEl></p:cond>"#;
    page.after = format!(
        r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" restart="whenNotActive" fill="hold" evtFilter="cancelBubble" nodeType="interactiveSeq"><p:stCondLst>{click}</p:stCondLst><p:endSync evt="end" delay="0"><p:rtn val="all"/></p:endSync><p:childTnLst>{effect}</p:childTnLst></p:cTn><p:nextCondLst>{click}</p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#
    );
    page
}

#[test]
fn an_animation_goes_with_the_object_that_starts_it() {
    let parts = file(&[triggered()]);
    for (gone, named) in [(0, true), (1, false)] {
        let mut s = read(&parts);
        let id = s.slides()[0].elements[gone].id;
        s.delete_element(0, id).unwrap();
        let xml = text(&save(&s), SLIDE);
        assert!(!xml.contains("p:timing"), "{xml}");
        assert_eq!(!s.losses().is_empty(), named);
        s.undo();
        assert_eq!(s.losses(), []);
        assert_eq!(save(&s), parts);
    }
}

#[test]
fn a_copy_never_takes_the_place_of_the_original() {
    // An object: the copy goes behind the one with the animation.
    let mut s = read(&file(&[sample("animation")]));
    let id = s.slides()[0].elements[0].id;
    let copy = s.duplicate_elements(0, &[id]).unwrap();
    s.stack_elements(0, &copy, Stack::Back).unwrap();
    let xml = text(&save(&s), SLIDE);
    let animated = xml
        .split("<p:sp>")
        .find(|sp| sp.contains(r#"<p:cNvPr id="2""#))
        .unwrap();
    assert!(animated.contains(r#"<a:off x="571500""#), "{animated}");

    // A slide: the copy goes before the one the first slide links to.
    let mut s = read(&file(&pages()));
    let copy = s.duplicate_slide(4).unwrap();
    s.move_slide(copy, 4).unwrap();
    assert_eq!(numbers(&save(&s))[5], 305);
}

#[test]
fn objects_that_stay_keep_their_animation_or_it_is_named() {
    let timing = r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst><p:par><p:cTn id="3" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:set><p:cBhvr><p:cTn id="4" dur="1" fill="hold"/><p:tgtEl><p:spTgt spid="2"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#;
    // Number 2 is a title on the first page, and a group on the second.
    for name in ["layout", "groups"] {
        let mut page = sample(name);
        page.after = timing.into();
        let mut s = read(&file(&[page]));
        let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
        if name == "layout" {
            s.group_elements(0, &ids).unwrap();
        } else {
            s.ungroup_elements(0, &ids[..2]).unwrap();
        }
        let xml = text(&save(&s), SLIDE);
        assert!(
            xml.contains("<p:spTgt ") || !s.losses().is_empty(),
            "{name}: the animation is gone, and nobody was told"
        );
    }
}

#[test]
fn a_new_slide_has_a_number_powerpoint_accepts() {
    let mut parts = file(&pages()[1..3]);
    let xml = text(&parts, MAIN).replace(r#"id="302""#, r#"id="2147483647""#);
    parts.insert(MAIN.into(), xml.into());
    let mut s = read(&parts);
    s.duplicate_slide(0).unwrap();
    let mut numbers = numbers(&save(&s));
    assert!(
        numbers.iter().all(|n| (256..0x8000_0000).contains(n)),
        "{numbers:?}"
    );
    numbers.sort_unstable();
    numbers.dedup();
    assert_eq!(numbers.len(), 3);
}

#[test]
fn each_copy_of_a_chart_has_its_own_part() {
    let mut s = read(&file(&[sample("chart")]));
    let id = s.slides()[0].elements[0].id;
    s.duplicate_elements(0, &[id]).unwrap();
    s.duplicate_elements(0, &[id]).unwrap();
    let saved = save(&s);
    let charts = saved.keys().filter(|k| k.starts_with("ppt/charts/chart"));
    assert_eq!(charts.count(), 3);
}
