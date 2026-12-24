// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! The spacing of lines and paragraphs, and the margins, position and fit of
//! text in its box: they stay when the text is edited, and go along with a
//! title or list that leaves its place in the layout.
use samples::{Page, Parts, deck, line, pages, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{Arrived, DeckSession, Design, ElementKind, SlideAspect, TextParagraph},
    loss::LossKind,
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const SLIDE: &str = "ppt/slides/slide1.xml";
const OTHER: &str = "ppt/slides/slide2.xml";
const LAYOUT: &str = "ppt/slideLayouts/slideLayout1.xml";
const MASTER: &str = "ppt/slideMasters/slideMaster1.xml";

/// Everything a box can say about its text.
const BOX: &str = r#"<a:bodyPr rot="0" vert="vert270" wrap="square" lIns="182880" tIns="0" rIns="36576" bIns="91440" numCol="2" spcCol="274320" rtlCol="1" anchor="ctr" anchorCtr="1"><a:normAutofit fontScale="92500" lnSpcReduction="10000"/></a:bodyPr>"#;
/// Exact and relative spacing, before and after.
const SPACED: [&str; 2] = [
    r#"<a:pPr marL="342900" indent="-342900" algn="just"><a:lnSpc><a:spcPct val="150000"/></a:lnSpc><a:spcBef><a:spcPts val="1200"/></a:spcBef><a:spcAft><a:spcPct val="20000"/></a:spcAft><a:buNone/><a:tabLst><a:tab pos="914400" algn="l"/></a:tabLst></a:pPr>"#,
    r#"<a:pPr algn="r" rtl="1"><a:lnSpc><a:spcPts val="3600"/></a:lnSpc><a:spcAft><a:spcPts val="600"/></a:spcAft></a:pPr>"#,
];

fn file(pages: &[Page]) -> Parts {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    deck(&write_pptx_bytes(&blank).unwrap(), pages)
}

fn read(parts: &Parts) -> DeckSession {
    let deck = open(&zip_up(parts)).unwrap();
    DeckSession::import(&deck, |_| panic!("a slide became a picture"))
        .unwrap()
        .0
}

fn save(name: &str, s: &DeckSession) -> Parts {
    let bytes = write_pptx_bytes(s).unwrap();
    if let Some(dir) = std::env::var_os("PPTX_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(name), &bytes).unwrap();
    }
    unzip(&bytes)
}

fn swap(parts: &mut Parts, path: &str, from: &str, to: &str) {
    let xml = text(parts, path);
    assert!(xml.contains(from), "{path} has no {from}");
    parts.insert(path.into(), xml.replacen(from, to, 1).into_bytes());
}

fn say(s: &mut DeckSession, slide: usize, id: u64, text: &str) {
    let object = s.slides()[slide].element(id).unwrap();
    let ElementKind::Shape { paragraphs, .. } = &object.kind else {
        panic!("no text")
    };
    let new = TextParagraph::reconcile(paragraphs, text, 18., false).unwrap();
    s.set_shape_paragraphs(slide, id, new).unwrap();
}

/// A slide with a title and a list, and an empty one. The layout and the
/// master say how the title stands in its box and how the list is spaced.
fn designed() -> Parts {
    designed_beside("empty")
}

/// The same, with the name of the empty slide. One that is called "layout" has
/// the layout of the first slide, and any other has another one.
fn designed_beside(name: &'static str) -> Parts {
    let all = pages();
    let mut title = all[0].clone();
    title.links = vec![];
    title.notes = "";
    title.objects = title
        .objects
        .replace(r#"<a:hlinkClick r:id="rId2"/>"#, "")
        .replace(
            r#"<a:hlinkClick r:id="rId3" action="ppaction://hlinksldjump"/>"#,
            "",
        );
    let empty = Page {
        name,
        objects: shape(2, [700, 400, 80, 40], "", &line("Beside")),
        ..Default::default()
    };
    let mut parts = file(&[title, empty]);
    // The title has its box from the layout.
    swap(&mut parts, LAYOUT, "<a:bodyPr/>", BOX);
    let spaced = r#"<a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:spcBef><a:spcPts val="1000"/></a:spcBef><a:buFont typeface="Arial"/><a:buChar char="&#8226;"/>"#;
    let second = r#"<a:lvl2pPr marL="685800" indent="-228600" algn="r" rtl="1"><a:spcBef><a:spcPct val="50000"/></a:spcBef><a:buAutoNum type="arabicPeriod"/><a:defRPr sz="2000" cap="small"><a:solidFill><a:schemeClr val="accent1"/></a:solidFill></a:defRPr></a:lvl2pPr></p:bodyStyle>"#;
    swap(&mut parts, MASTER, r#"<a:buChar char="&#8226;"/>"#, spaced);
    swap(&mut parts, MASTER, "</p:bodyStyle>", second);
    parts
}

/// The objects of a slide with some text.
fn object<'a>(xml: &'a str, words: &str) -> &'a str {
    let mut all = xml.split("<p:sp>").skip(1);
    all.find(|sp| sp.contains(words)).unwrap()
}

#[test]
fn an_edit_leaves_the_box_and_the_spacing_alone() {
    let paragraphs: String = ["Tides", "المدّ والجزر"]
        .iter()
        .zip(SPACED)
        .map(|(words, pr)| line(words).replacen("<a:p>", &format!("<a:p>{pr}"), 1))
        .collect();
    let objects = shape(2, [60, 60, 400, 200], "", &paragraphs).replacen("<a:bodyPr/>", BOX, 1);
    let parts = file(&[Page {
        name: "spaced",
        objects,
        ..Default::default()
    }]);
    for (name, words, spaced) in [
        ("typed", &["Tides and boats\nالمدّ والجزر"][..], [1, 1]),
        (
            "split",
            &["Ti\ndes\nالمدّ والجزر", "Ti\ndes\nالمدّ\nوالجزر"],
            [2, 2],
        ),
        (
            "replaced",
            &["Ferries\nالمدّ والجزر", "Ferries\nالعبّارات"],
            [1, 1],
        ),
        ("joined", &["Tidesالمدّ والجزر"], [1, 0]),
    ] {
        let mut s = read(&parts);
        let id = s.slides()[0].elements[0].id;
        for words in words {
            say(&mut s, 0, id, words);
        }
        s.move_element(0, id, 20., 10.).unwrap();
        assert_eq!(s.losses(), [], "{name}");
        let xml = text(&save(&format!("spaced-{name}.pptx"), &s), SLIDE);
        assert!(xml.contains(BOX), "{name} {xml}");
        assert_eq!(
            SPACED.map(|pr| xml.matches(pr).count()),
            spaced,
            "{name} {xml}"
        );
    }
}

/// What the title and the list have to say for themselves now.
fn on_their_own(xml: &str, accent: &str) {
    let title = object(xml, "Spring results");
    assert!(title.contains(BOX), "{title}");
    assert!(!title.contains("<p:ph"), "{title}");
    let list = object(xml, "the tides");
    let first = r#"<a:lvl1pPr algn="l"><a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:spcBef><a:spcPts val="1000"/></a:spcBef><a:buFont typeface="Arial"/><a:buChar char="•"/><a:defRPr sz="2400">"#;
    let second = format!(
        r#"<a:lvl2pPr marL="685800" indent="-228600" algn="r" rtl="1"><a:spcBef><a:spcPct val="50000"/></a:spcBef><a:buAutoNum type="arabicPeriod"/><a:defRPr sz="2000" cap="small"><a:solidFill>{accent}</a:solidFill></a:defRPr></a:lvl2pPr>"#
    );
    assert!(list.contains(first), "{list}");
    assert!(list.contains(&second), "{list}");
}

const ACCENT: &str = r#"<a:schemeClr val="accent1"/>"#;

#[test]
fn a_title_and_a_list_take_their_look_to_another_slide() {
    // With another layout, the colours no longer depend on the design.
    let written = r#"<a:srgbClr val="AA3366"/>"#;
    for (name, accent) in [("layout", ACCENT), ("empty", written)] {
        let parts = designed_beside(name);
        let mut s = read(&parts);
        let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
        let html = s.copy_elements(0, &ids).unwrap().html;
        s.paste(1, &html, Design::Keep).unwrap();
        let saved = save(&format!("title-beside-{name}.pptx"), &s);
        on_their_own(&text(&saved, OTHER), accent);
        assert_eq!(saved[SLIDE], parts[SLIDE]);
        // Opened again, it looks as before.
        let (was, now) = (read(&parts), read(&saved));
        for (old, new) in was.slides()[0]
            .elements
            .iter()
            .zip(&now.slides()[1].elements[1..])
        {
            let (
                ElementKind::Shape {
                    paragraphs: old, ..
                },
                ElementKind::Shape {
                    paragraphs: new, ..
                },
            ) = (&old.kind, &new.kind)
            else {
                panic!("no text")
            };
            assert_eq!(old, new);
        }
        assert_eq!(save(&format!("title-beside-{name}-2.pptx"), &now), saved);
    }
}

#[test]
fn a_title_and_a_list_take_their_look_to_another_presentation() {
    let from = read(&designed());
    let ids: Vec<_> = from.slides()[0].elements.iter().map(|el| el.id).collect();
    let html = from.copy_elements(0, &ids).unwrap().html;
    let mut parts = file(&[Page {
        name: "other",
        objects: shape(2, [700, 400, 80, 40], "", &line("Beside")),
        ..Default::default()
    }]);
    swap(&mut parts, "ppt/theme/theme1.xml", "AA3366", "33AA66");
    let mut s = read(&parts);
    s.paste(0, &html, Design::Keep).unwrap();
    // The colours are those of the design they come from.
    let xml = text(&save("title-other-file.pptx", &s), SLIDE);
    on_their_own(&xml, r#"<a:srgbClr val="AA3366"/>"#);
}

#[test]
fn a_title_in_a_group_keeps_its_look() {
    let parts = designed();
    let mut s = read(&parts);
    let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
    s.group_elements(0, &ids).unwrap();
    on_their_own(&text(&save("title-grouped.pptx", &s), SLIDE), ACCENT);
    s.undo();
    assert_eq!(save("title-undone.pptx", &s), parts);
    // One that stays a title goes on to ask its layout.
    say(&mut s, 0, ids[0], "Summer results");
    let xml = text(&save("title-edited.pptx", &s), SLIDE);
    let title = object(&xml, "Summer results");
    assert!(title.contains("<p:ph") && title.contains("<a:bodyPr/><a:lstStyle/>"));
}

#[test]
fn its_own_settings_come_before_those_of_the_layout() {
    let mut parts = designed();
    let own = r#"<a:bodyPr lIns="0" anchor="b"><a:noAutofit/></a:bodyPr><a:lstStyle><a:lvl1pPr><a:lnSpc><a:spcPct val="70000"/></a:lnSpc></a:lvl1pPr></a:lstStyle>"#;
    swap(&mut parts, SLIDE, "<a:bodyPr/><a:lstStyle/>", own);
    let mut s = read(&parts);
    let id = s.slides()[0].elements[0].id;
    let html = s.copy_elements(0, &[id]).unwrap().html;
    let Arrived::Objects(new) = s.paste(1, &html, Design::Keep).unwrap() else {
        panic!("no object")
    };
    let xml = text(&save("title-own.pptx", &s), OTHER);
    let title = object(&xml, "Spring results");
    for part in [
        r#"<a:bodyPr lIns="0" anchor="b" "#,
        r#"rIns="36576""#,
        r#"numCol="2""#,
        "><a:noAutofit/></a:bodyPr>",
        r#"<a:lvl1pPr algn="l"><a:lnSpc><a:spcPct val="70000"/></a:lnSpc><a:buNone/><a:defRPr sz="4000">"#,
    ] {
        assert!(title.contains(part), "{part} {title}");
    }
    assert_eq!(title.matches("Autofit").count(), 1);
    assert_eq!(s.losses(), []);
    s.delete_elements(1, &new).unwrap();
    assert_eq!(save("title-gone.pptx", &s)[SLIDE], parts[SLIDE]);
}

#[test]
fn a_picture_used_as_a_bullet_of_the_master_is_named() {
    let mut parts = designed();
    let picture = r#"<a:buBlip><a:blip r:embed="rId9"/></a:buBlip>"#;
    swap(&mut parts, MASTER, r#"<a:buChar char="&#8226;"/>"#, picture);
    parts.insert("ppt/media/bullet.png".into(), samples::png(5));
    swap(
        &mut parts,
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        "</Relationships>",
        r#"<Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/bullet.png"/></Relationships>"#,
    );
    let types = text(&parts, "[Content_Types].xml");
    if !types.contains(r#"Extension="png""#) {
        let png = r#"<Default Extension="png" ContentType="image/png"/></Types>"#;
        swap(&mut parts, "[Content_Types].xml", "</Types>", png);
    }
    let mut s = read(&parts);
    let id = s.slides()[0].elements[1].id;
    assert_eq!(s.losses(), []);
    let html = s.copy_elements(0, &[id]).unwrap().html;
    s.paste(1, &html, Design::Keep).unwrap();
    let saved = save("bullet-picture.pptx", &s);
    assert!(!text(&saved, OTHER).contains("buBlip"));
    let losses = s.losses();
    assert_eq!(losses.len(), 1);
    assert_eq!(
        (losses[0].kind, &losses[0].slides[..]),
        (LossKind::Lists, &[2][..])
    );
}
