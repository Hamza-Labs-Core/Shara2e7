// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! What an edit takes away without anybody asking is kept, or named.
use samples::{Page, Parts, deck, pages, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{Arrived, DeckSession, Design, ElementKind, SlideAspect, Stack},
    find::Find,
    loss::LossKind,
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

/// The same, and with `PPTX_OUT` set, CI checks it with the Open XML SDK.
fn publish(name: &str, s: &DeckSession) -> Parts {
    let bytes = write_pptx_bytes(s).unwrap();
    if let Some(dir) = std::env::var_os("PPTX_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(name), &bytes).unwrap();
    }
    unzip(&bytes)
}

/// What a save would leave out, and on which slides.
fn named(s: &DeckSession) -> Vec<(LossKind, Vec<usize>)> {
    let losses = s.losses().into_iter();
    losses.map(|loss| (loss.kind, loss.slides)).collect()
}

/// The numbers of the objects and groups of a slide.
fn shapes(xml: &str) -> Vec<&str> {
    let ids = xml.split("<p:cNvPr id=\"").skip(1);
    ids.map(|rest| rest.split('"').next().unwrap()).collect()
}

fn no_twins(xml: &str) {
    let mut ids = shapes(xml);
    let all = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), all, "{xml}");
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
    let parts = file(&[Page {
        name: "number",
        objects: shape(2, [60, 60, 100, 40], "", body),
        ..Default::default()
    }]);
    let mut s = read(&parts);
    let el = &s.slides()[0].elements[0];
    let ElementKind::Shape { paragraphs, .. } = &el.kind else {
        panic!()
    };
    let (id, mut lines) = (el.id, paragraphs.clone());
    lines[0].runs[0].bold = true;
    s.set_shape_paragraphs(0, id, lines.clone()).unwrap();
    let xml = text(&publish("field.pptx", &s), SLIDE);
    let field = xml.split(r#"type="slidenum">"#).nth(1).unwrap();
    let field = field.split("</a:fld>").next().unwrap();
    assert!(field.contains(r#"b="1""#), "{xml}");
    assert!(field.ends_with("<a:t>1</a:t>"), "{xml}");
    assert_eq!(named(&s), []);

    // Another text is no slide number, and that is said.
    lines[0].runs[0].text = "12".into();
    s.set_shape_paragraphs(0, id, lines.clone()).unwrap();
    assert!(!text(&save(&s), SLIDE).contains("a:fld"));
    assert_eq!(named(&s), [(LossKind::Fields, vec![1])]);
    s.accept_losses();
    assert_eq!(named(&s), []);

    // Further typing after the agreed save loses nothing new.
    lines[0].runs[0].text = "123".into();
    s.set_shape_paragraphs(0, id, lines.clone()).unwrap();
    assert_eq!(named(&s), []);
    s.accept_losses();
    while s.undo() {}
    assert!(text(&save(&s), SLIDE).contains("a:fld"));
    s.accept_losses();
    lines[0].runs[0].text = "12".into();
    s.set_shape_paragraphs(0, id, lines.clone()).unwrap();
    assert_eq!(named(&s), [(LossKind::Fields, vec![1])]);
    s.accept_losses();

    // Deleting it is what the person wanted.
    lines[0].runs.clear();
    s.set_shape_paragraphs(0, id, lines).unwrap();
    assert_eq!(named(&s), []);
    while s.undo() {}
    assert_eq!(save(&s), parts);
}

fn find(text: &str) -> Find {
    Find {
        text: text.into(),
        ..Default::default()
    }
}

#[test]
fn replaced_text_changes_nothing_else() {
    let parts = file(&pages());
    let mut s = read(&parts);
    let (cover, table) = (text(&parts, SLIDE), "ppt/slides/slide5.xml");
    // One is in a link, one in a cell with borders, one in the notes.
    let changes = [
        ("tides", "waves"),
        ("April", "May"),
        ("Welcome", "Good morning"),
    ];
    let mut expected = parts.clone();
    for (from, to) in changes {
        assert!(s.replace_all(&find(from), to).unwrap() > 0, "{from}");
        for (path, part) in &mut expected {
            if path.starts_with("ppt/slides/slide") || path.starts_with("ppt/notesSlides/notes") {
                let xml = String::from_utf8(part.clone()).unwrap();
                *part = xml.replace(from, to).into_bytes();
            }
        }
    }
    assert_eq!(named(&s), []);
    let saved = publish("replaced-text.pptx", &s);
    assert!(text(&saved, SLIDE) != cover && text(&saved, table).contains("May"));
    for path in [SLIDE, table] {
        assert_eq!(text(&saved, path), text(&expected, path));
    }
    let notes = |parts: &Parts| -> Vec<String> {
        let paths = parts.keys().filter(|p| p.starts_with("ppt/notesSlides/n"));
        paths.map(|path| text(parts, path)).collect()
    };
    assert!(notes(&saved).iter().any(|xml| xml.contains("Good morning")));
    while s.undo() {}
    assert_eq!(save(&s), parts);
}

#[test]
fn a_link_or_field_lost_to_a_replacement_is_named() {
    let mut s = read(&file(&pages()));
    // Only a part of the words with the link: the rest keeps it.
    s.replace_all(&find("See the"), "Read the").unwrap();
    assert_eq!(named(&s), []);
    s.undo();
    s.replace_all(&find("See the tides"), "Read the news")
        .unwrap();
    assert_eq!(named(&s), [(LossKind::Links, vec![1])]);
    let saved = publish("replaced-link.pptx", &s);
    assert!(text(&saved, SLIDE).contains("Read the news"));
    s.undo();
    // Taken out, it is gone on purpose.
    s.replace_all(&find("See the tides"), "").unwrap();
    assert_eq!(named(&s), []);

    let body = r#"<a:p><a:r><a:rPr lang="en-US"/><a:t>Page </a:t></a:r><a:fld id="{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}" type="slidenum"><a:rPr lang="en-US"/><a:t>1</a:t></a:fld></a:p>"#;
    let mut s = read(&file(&[Page {
        name: "number",
        objects: shape(2, [60, 60, 100, 40], "", body),
        ..Default::default()
    }]));
    s.replace_all(&find("page"), "Slide").unwrap();
    assert_eq!(named(&s), []);
    assert!(text(&publish("replaced-field.pptx", &s), SLIDE).contains(r#"type="slidenum""#));
    s.replace_all(&find("slide 1"), "Sheet 1").unwrap();
    assert_eq!(named(&s), [(LossKind::Fields, vec![1])]);
    assert!(!text(&save(&s), SLIDE).contains("a:fld"));
    s.undo();
    s.replace_all(&find("1"), "one").unwrap();
    assert_eq!(named(&s), [(LossKind::Fields, vec![1])]);
    s.undo();
    assert_eq!(named(&s), []);
}

/// The sample with a remark on its first slide, and a show of that slide.
fn discussed() -> Parts {
    const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
    const NS: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
    const KIND: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    let mut parts = file(&pages());
    let comment = format!(
        r#"{HEAD}<p:cmLst xmlns:p="{NS}"><p:cm authorId="0" dt="2026-01-01T00:00:00.000" idx="1"><p:pos x="10" y="10"/><p:text>Check the tides</p:text></p:cm></p:cmLst>"#
    );
    let authors = format!(
        r#"{HEAD}<p:cmAuthorLst xmlns:p="{NS}"><p:cmAuthor id="0" name="A" initials="A" lastIdx="1" clrIdx="0"/></p:cmAuthorLst>"#
    );
    parts.insert("ppt/comments/comment1.xml".into(), comment.into());
    parts.insert("ppt/commentAuthors.xml".into(), authors.into());
    let rels = "ppt/_rels/presentation.xml.rels";
    let list = text(&parts, rels);
    let slide = list
        .split("<Relationship ")
        .find(|rel| rel.contains("slides/slide1.xml"))
        .unwrap();
    let id = slide.split("Id=\"").nth(1).unwrap();
    let id = id.split('"').next().unwrap();
    let show = format!(
        r#"<p:custShowLst><p:custShow name="Short" id="0"><p:sldLst><p:sld r:id="{id}"/></p:sldLst></p:custShow></p:custShowLst>"#
    );
    let kind = "application/vnd.openxmlformats-officedocument.presentationml";
    for (path, end, more) in [
        (
            "ppt/slides/_rels/slide1.xml.rels",
            "</Relationships>",
            format!(
                r#"<Relationship Id="rIdC" Type="{KIND}/comments" Target="../comments/comment1.xml"/>"#
            ),
        ),
        (
            rels,
            "</Relationships>",
            format!(
                r#"<Relationship Id="rIdA" Type="{KIND}/commentAuthors" Target="commentAuthors.xml"/>"#
            ),
        ),
        (
            "[Content_Types].xml",
            "</Types>",
            format!(
                r#"<Override PartName="/ppt/comments/comment1.xml" ContentType="{kind}.comments+xml"/><Override PartName="/ppt/commentAuthors.xml" ContentType="{kind}.commentAuthors+xml"/>"#
            ),
        ),
        (MAIN, "<p:extLst>", show),
    ] {
        let xml = text(&parts, path).replacen(end, &format!("{more}{end}"), 1);
        parts.insert(path.into(), xml.into());
    }
    parts
}

#[test]
fn guide_changes_cannot_reuse_the_unchanged_file() {
    let parts = file(&pages());
    let mut s = read(&parts);
    s.show_guides(!s.guides_shown());
    assert!(shara2e7_core::write::with_original_slides(&zip_up(&parts), s.slides(), &s).is_none());
}

#[test]
fn an_arabic_correction_leaves_every_other_byte_alone() {
    let mut parts = discussed();
    let rels = "ppt/_rels/presentation.xml.rels";
    let office = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    for (id, role, target, kind, data) in [
        (
            "rFont",
            format!("{office}/font"),
            "ppt/fonts/font1.fntdata",
            "application/x-fontdata",
            vec![0, 255, 1],
        ),
        (
            "rXml",
            format!("{office}/customXml"),
            "customXml/item1.xml",
            "application/xml",
            b"<company/>".to_vec(),
        ),
        (
            "rExtra",
            "urn:vendor:extra".into(),
            "ppt/vendor.dat",
            "application/x-vendor",
            vec![255, 0, 2],
        ),
    ] {
        let entry = format!(
            r#"<Relationship Id="{id}" Type="{role}" Target="/{target}"/></Relationships>"#
        );
        parts.insert(
            rels.into(),
            text(&parts, rels)
                .replace("</Relationships>", &entry)
                .into(),
        );
        let entry = format!(r#"<Override PartName="/{target}" ContentType="{kind}"/></Types>"#);
        let types = "[Content_Types].xml";
        parts.insert(
            types.into(),
            text(&parts, types).replace("</Types>", &entry).into(),
        );
        parts.insert(target.into(), data);
    }
    let font = r#"<p:embeddedFontLst><p:embeddedFont><p:font typeface="Company"/><p:regular r:id="rFont"/></p:embeddedFont></p:embeddedFontLst>"#;
    parts.insert(
        MAIN.into(),
        text(&parts, MAIN)
            .replace("<p:custShowLst>", &format!("{font}<p:custShowLst>"))
            .into(),
    );
    assert!(text(&parts, MAIN).contains("rFont"));
    let unknown = r#"  <!-- company marker --> <v:widget xmlns:v="urn:vendor" flag="keep" />"#;
    let xml = text(&parts, SLIDE).replace("</p:spTree>", &format!("{unknown}</p:spTree>"));
    assert!(xml.contains(unknown) && xml.contains(r#"rtl="1""#));
    parts.insert(SLIDE.into(), xml.clone().into());
    let mut s = read(&parts);
    assert_eq!(save(&s), parts);
    assert_eq!(s.replace_all(&find("جدول"), "تقرير").unwrap(), 1);
    parts.insert(SLIDE.into(), xml.replace("الجدول", "التقرير").into());
    assert_eq!(save(&s), parts);
    assert_eq!(named(&s), []);
}

fn has(parts: &Parts, what: &str) -> bool {
    let mut xml = parts.iter().filter(|(path, _)| path.ends_with(".xml"));
    xml.any(|(_, data)| String::from_utf8_lossy(data).contains(what))
}

#[test]
fn a_slide_that_is_cut_and_pasted_keeps_its_links_and_comments() {
    let parts = discussed();
    let mut s = read(&parts);
    assert!(save(&s) == parts, "an unedited file is saved as it was");
    let html = s.copy_slides(&[0]).unwrap().html;
    s.delete_slide(0).unwrap();
    s.paste(0, &html, Design::Keep).unwrap();
    let saved = publish("cut-slide.pptx", &s);
    assert!(has(&saved, "hlinksldjump"));
    assert!(has(&saved, "Check the tides"));
    assert!(text(&saved, MAIN).contains("<p:sld r:id="), "the show");
    assert_eq!(numbers(&saved)[..3], [302, 301, 303]);
    assert_eq!(saved[SLIDE], parts[SLIDE]);
    assert_eq!(named(&s), []);

    // Pasted once more, it is a copy, with a remark of its own.
    s.paste(1, &html, Design::Keep).unwrap();
    let saved = publish("cut-slide-twice.pptx", &s);
    assert_eq!(numbers(&saved)[..2], [302, 301]);
    let remarks = saved.keys().filter(|k| k.starts_with("ppt/comments/"));
    assert_eq!(remarks.count(), 2);
    assert_eq!(named(&s), []);

    // In the design of its own file, it is still the same slide.
    let mut s = read(&parts);
    let html = s.copy_slides(&[0]).unwrap().html;
    s.delete_slide(0).unwrap();
    s.paste(0, &html, Design::Target).unwrap();
    assert!(has(&save(&s), "Check the tides"));
    assert_eq!(named(&s), []);
}

#[test]
fn a_cut_slide_returns_to_each_position_in_an_edited_show() {
    let mut s = read(&discussed());
    s.save_custom_show(Some(0), "Short", &[0, 2, 0]).unwrap();
    let html = s.copy_slides(&[0]).unwrap().html;
    s.delete_slide(0).unwrap();
    assert_eq!(s.custom_shows()[0].slides, [1]);
    assert_eq!(read(&save(&s)).custom_shows()[0].slides, [1]);
    s.paste(0, &html, Design::Keep).unwrap();
    assert_eq!(s.custom_shows()[0].slides, [1, 2, 1]);
    assert!(s.undo());
    assert_eq!(s.custom_shows()[0].slides, [1]);
    assert!(s.redo());
    s.paste(1, &html, Design::Keep).unwrap();
    assert_eq!(s.custom_shows()[0].slides, [1, 3, 1]);
    assert_eq!(read(&save(&s)).custom_shows()[0].slides, [1, 3, 1]);
}

#[test]
fn a_slide_that_is_cut_and_pasted_in_another_design_says_what_is_gone() {
    let parts = discussed();
    let mut s = read(&parts);
    // The second slide comes from a presentation in other colours.
    let mut other = file(&pages()[1..3]);
    let theme = "ppt/theme/theme1.xml";
    let colours = text(&other, theme).replace("AA3366", "33AA66");
    assert_ne!(other[theme], colours.as_bytes());
    other.insert(theme.into(), colours.into());
    let html = read(&other).copy_slides(&[0]).unwrap().html;
    s.paste(0, &html, Design::Keep).unwrap();
    assert_eq!(named(&s), []);

    let html = s.copy_slides(&[0]).unwrap().html;
    s.delete_slide(0).unwrap();
    s.paste(0, &html, Design::Target).unwrap();
    let saved = publish("cut-slide-dressed.pptx", &s);
    assert!(!has(&saved, "Check the tides"));
    let lost = [LossKind::Comments, LossKind::Links, LossKind::CustomShows];
    assert_eq!(named(&s), lost.map(|kind| (kind, vec![2])));
    s.accept_losses();
    assert_eq!(named(&s), []);
    s.undo();
    s.undo();

    // With the slide still there, so is its remark.
    s.paste(1, &html, Design::Target).unwrap();
    assert!(has(&save(&s), "Check the tides"));
    let lost = [LossKind::Comments, LossKind::Links];
    assert_eq!(named(&s), lost.map(|kind| (kind, vec![3])));
    while s.undo() {}
    assert!(save(&s) == parts);
}

#[test]
fn slides_in_another_window_keep_their_links_to_each_other() {
    use LossKind::{Comments, Links};
    let from = read(&discussed());
    for design in [Design::Keep, Design::Target] {
        // The first slide links to the fifth.
        for (slides, lost) in [
            (&[0, 4][..], vec![(Comments, vec![3])]),
            (&[0][..], vec![(Comments, vec![3]), (Links, vec![3])]),
            (&[4][..], vec![]),
        ] {
            let html = from.copy_slides(slides).unwrap().html;
            let mut to = read(&file(&pages()[1..3]));
            to.paste(1, &html, design).unwrap();
            assert_eq!(named(&to), lost, "{slides:?} {design:?}");
            let saved = publish(&format!("linked-{}-{design:?}.pptx", slides.len()), &to);
            assert_eq!(has(&saved, "hlinksldjump"), slides.len() == 2);
            if slides.len() == 2 {
                let xml = text(&saved, "ppt/slides/_rels/slide3.xml.rels");
                assert!(xml.contains(r#"Target="slide4.xml""#), "{xml}");
            }
            // Undone, there is nothing to say.
            while to.undo() {}
            assert_eq!(named(&to), []);
        }
        // Objects bring their links to other pages, but not to slides.
        let ids: Vec<_> = from.slides()[0].elements.iter().map(|el| el.id).collect();
        let html = from.copy_elements(0, &ids).unwrap().html;
        let mut to = read(&file(&pages()[1..3]));
        to.paste(0, &html, design).unwrap();
        assert_eq!(named(&to), [(Links, vec![1])], "{design:?}");
    }
}

#[test]
fn a_cut_object_comes_back_with_its_animation() {
    let parts = file(&[sample("animation")]);
    let mut s = read(&parts);
    let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
    let html = s.copy_elements(0, &ids).unwrap().html;
    s.delete_elements(0, &ids).unwrap();
    s.paste(0, &html, Design::Keep).unwrap();
    assert_eq!(save(&s), parts);
}

#[test]
fn an_animation_that_stays_behind_is_named() {
    let animations = |slide| vec![(LossKind::Animations, vec![slide])];
    let from = read(&file(&[sample("animation"), sample("layout")]));
    let ids: Vec<_> = from.slides()[0].elements.iter().map(|el| el.id).collect();
    let html = from.copy_elements(0, &ids[..1]).unwrap().html;

    // On another slide of the same presentation, cut or copied.
    for cut in [false, true] {
        let mut s = from.clone();
        if cut {
            s.delete_elements(0, &ids[..1]).unwrap();
            assert_eq!(named(&s), []);
        }
        let Arrived::Objects(new) = s.paste(1, &html, Design::Keep).unwrap() else {
            panic!("no object")
        };
        assert_eq!(named(&s), animations(2), "cut {cut}");
        let saved = publish(&format!("animation-pasted-{cut}.pptx"), &s);
        assert!(!text(&saved, "ppt/slides/slide2.xml").contains("spTgt"));
        // Copied on from there, it still comes without.
        let again = s.copy_elements(1, &new).unwrap().html;
        let mut other = read(&file(&[sample("layout")]));
        other.paste(0, &again, Design::Keep).unwrap();
        assert_eq!(named(&other), animations(1));
        // Without the object there is nothing to say.
        s.delete_elements(1, &new).unwrap();
        assert_eq!(named(&s), []);
    }

    // In another window.
    for design in [Design::Keep, Design::Target] {
        let mut s = read(&file(&[sample("layout")]));
        s.paste(0, &html, design).unwrap();
        assert_eq!(named(&s), animations(1), "{design:?}");
        s.undo();
        assert_eq!(named(&s), []);
    }

    // A copy beside the original leaves it as it is.
    let mut s = from.clone();
    s.duplicate_elements(0, &ids[..1]).unwrap();
    assert_eq!(named(&s), []);
}

#[test]
fn an_object_that_only_starts_others_has_no_animation_of_its_own() {
    let from = read(&file(&[triggered(), sample("layout")]));
    for (at, named_there) in [(0, false), (1, true)] {
        let id = from.slides()[0].elements[at].id;
        let html = from.copy_elements(0, &[id]).unwrap().html;
        let mut s = from.clone();
        s.paste(1, &html, Design::Keep).unwrap();
        assert_eq!(!named(&s).is_empty(), named_there);
    }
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
        // The title page has a link to the fifth one.
        let mut all = pages();
        all[0] = page;
        let mut s = read(&file(&all));
        let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
        if name == "layout" {
            s.group_elements(0, &ids).unwrap();
        } else {
            s.ungroup_elements(0, &ids[..2]).unwrap();
        }
        let xml = text(&publish(&format!("animated-{name}.pptx"), &s), SLIDE);
        no_twins(&xml);
        if name == "layout" {
            assert!(xml.contains(r#"<p:spTgt spid="2"/>"#), "{xml}");
            assert!(shapes(&xml).contains(&"2") && !xml.contains(r#"<p:ph type="title""#));
            assert_eq!(named(&s), []);
        } else {
            assert!(!xml.contains("<p:spTgt "), "{xml}");
            assert_eq!(named(&s), [(LossKind::Animations, vec![1])]);
        }
        s.undo();
        assert_eq!(named(&s), []);
        // Gone with everything in it, there is nothing to say.
        let gone = if name == "layout" { 1 } else { 2 };
        s.delete_elements(0, &ids[..gone]).unwrap();
        assert_eq!(named(&s), []);
        assert!(!text(&save(&s), SLIDE).contains("p:timing"));
    }
}

#[test]
fn a_copied_group_and_the_loose_original_have_numbers_of_their_own() {
    for group_first in [false, true] {
        let mut s = read(&file(&[sample("groups")]));
        let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
        let copy = s.duplicate_elements(0, &ids[..2]).unwrap();
        s.ungroup_elements(0, &ids[..2]).unwrap();
        if group_first {
            s.stack_elements(0, &copy, Stack::Back).unwrap();
        }
        let xml = text(&publish(&format!("loose-{group_first}.pptx"), &s), SLIDE);
        no_twins(&xml);
        assert_eq!(xml.matches("In a group").count(), 2);
    }
}

#[test]
fn a_frame_without_a_place_gets_one_of_its_own_kind() {
    // The second version, for older apps, has an empty place.
    let mut page = sample("chart");
    let start = page.objects.find("<p:graphicFrame>").unwrap();
    let end = page.objects.find("</p:graphicFrame>").unwrap() + "</p:graphicFrame>".len();
    let frame = page.objects[start..end].to_owned();
    let from = frame.find("<p:xfrm>").unwrap();
    let to = frame.find("</p:xfrm>").unwrap() + "</p:xfrm>".len();
    let bare = format!("{}<p:xfrm/>{}", &frame[..from], &frame[to..]);
    page.objects.replace_range(
        start..end,
        &format!(
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:c14="http://schemas.microsoft.com/office/drawing/2007/8/2/chart" Requires="c14">{frame}</mc:Choice><mc:Fallback>{bare}</mc:Fallback></mc:AlternateContent>"#
        ),
    );
    let mut s = read(&file(&[page]));
    let id = s.slides()[0].elements[0].id;
    s.move_elements(0, &[id], 10., 0.).unwrap();
    let xml = text(&publish("frame.pptx", &s), SLIDE);
    assert_eq!(xml.matches("<p:xfrm><a:off ").count(), 2, "{xml}");
    assert!(!xml.contains("<a:xfrm"), "{xml}");
}

#[test]
fn a_new_slide_has_a_number_powerpoint_accepts() {
    let mut parts = file(&pages()[1..3]);
    let xml = text(&parts, MAIN).replace(r#"id="302""#, r#"id="2147483647""#);
    parts.insert(MAIN.into(), xml.into());
    let mut s = read(&parts);
    s.duplicate_slide(0).unwrap();
    let mut numbers = numbers(&publish("numbers.pptx", &s));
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
    let saved = publish("charts.pptx", &s);
    let charts = saved.keys().filter(|k| k.starts_with("ppt/charts/chart"));
    assert_eq!(charts.count(), 3);
}
