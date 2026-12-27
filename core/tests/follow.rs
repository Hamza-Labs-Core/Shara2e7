// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! What belongs to the opened file follows the edits, and what can't is named
//! before it is saved.
use samples::{Page, Parts, deck, line, pages, shape, text, unzip, zip_up};
use shara2e7_core::write::{PowerPointFormat, patch_powerpoint, write_powerpoint_bytes};
use shara2e7_core::{
    edit::{DeckSession, ElementKind, SlideAspect, SlideLayoutKind, TextParagraph},
    loss::{Loss, LossKind, message},
    open,
    write::{write_pptm_bytes, write_pptx_bytes},
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const SLIDE: &str = "ppt/slides/slide1.xml";
const MAIN: &str = "ppt/presentation.xml";
const TYPES: &str = "[Content_Types].xml";
const RELS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn file(pages: &[Page]) -> Parts {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    deck(&write_pptx_bytes(&blank).unwrap(), pages)
}

/// Whether all slides stay as they are, and the presentation.
fn read(parts: &Parts) -> (bool, DeckSession) {
    let deck = open(&zip_up(parts)).unwrap();
    let (session, _) = DeckSession::import(&deck, |_| Ok(samples::png(7))).unwrap();
    (session.slides().iter().all(|s| s.is_kept()), session)
}

fn kept(parts: &Parts) -> DeckSession {
    let (kept, session) = read(parts);
    assert!(kept);
    session
}

#[test]
fn show_and_template_round_trip_through_both_writers() {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let mut bytes = write_pptx_bytes(&blank).unwrap();
    for (format, kind) in [
        (PowerPointFormat::Show, "slideshow"),
        (PowerPointFormat::Template, "template"),
        (PowerPointFormat::Presentation, "presentation"),
    ] {
        let mut session = kept(&unzip(&bytes));
        let expected =
            format!("application/vnd.openxmlformats-officedocument.presentationml.{kind}.main+xml");
        let baseline = session.slides().to_vec();
        let patched = patch_powerpoint(&bytes, &baseline, &session, format).unwrap();
        session.set_slide_hidden(0, !baseline[0].hidden).unwrap();
        let edited = patch_powerpoint(&bytes, &baseline, &session, format).unwrap();
        bytes = write_powerpoint_bytes(&session, format).unwrap();
        for output in [&patched, &edited, &bytes] {
            let parts = unzip(output);
            let xml = std::str::from_utf8(&parts[TYPES]).unwrap();
            let doc = roxmltree::Document::parse(xml).unwrap();
            let main = doc
                .descendants()
                .find(|n| n.attribute("PartName") == Some("/ppt/presentation.xml"))
                .unwrap();
            assert_eq!(main.attribute("ContentType"), Some(expected.as_str()));
            assert_eq!(open(output).unwrap().len(), 1);
        }
        assert_eq!(
            kept(&unzip(&edited)).slides()[0].hidden,
            session.slides()[0].hidden
        );
    }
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

fn add(parts: &mut Parts, path: &str, kind: &str, data: &str) {
    parts.insert(path.into(), data.into());
    let entry = format!(r#"<Override PartName="/{path}" ContentType="{kind}"/></Types>"#);
    swap(parts, TYPES, "</Types>", &entry);
}

fn lead(parts: &mut Parts, rels: &str, kind: &str, target: &str) {
    let entry =
        format!(r#"<Relationship Id="rIdX" Type="{kind}" Target="{target}"/></Relationships>"#);
    swap(parts, rels, "</Relationships>", &entry);
}

fn whole(kind: LossKind) -> Loss {
    Loss {
        kind,
        slides: vec![],
    }
}

fn text_animations() -> Vec<Loss> {
    vec![Loss {
        kind: LossKind::TextAnimations,
        slides: vec![1],
    }]
}

/// "Appear" after a click, as PowerPoint writes it.
fn appear(id: usize, shape: u32, part: &str) -> String {
    let target = if part.is_empty() {
        format!(r#"<p:spTgt spid="{shape}"/>"#)
    } else {
        format!(r#"<p:spTgt spid="{shape}"><p:txEl>{part}</p:txEl></p:spTgt>"#)
    };
    let start = |delay: &str| {
        format!(r#"<p:stCondLst><p:cond delay="{delay}"/></p:stCondLst><p:childTnLst>"#)
    };
    format!(
        r#"<p:par><p:cTn id="{id}" fill="hold">{}<p:par><p:cTn id="{}" fill="hold">{}<p:par><p:cTn id="{}" presetID="1" presetClass="entr" presetSubtype="0" fill="hold" grpId="0" nodeType="clickEffect">{}<p:set><p:cBhvr><p:cTn id="{}" dur="1" fill="hold"/><p:tgtEl>{target}</p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>"#,
        start("indefinite"),
        id + 1,
        start("0"),
        id + 2,
        start("0"),
        id + 3,
    )
}

fn arabic(text: &str) -> String {
    format!(
        r#"<a:p><a:pPr algn="r" rtl="1"/><a:r><a:rPr lang="ar-SA"/><a:t>{text}</a:t></a:r></a:p>"#
    )
}

fn paragraph(from: usize, to: usize) -> String {
    format!(r#"<p:pRg st="{from}" end="{to}"/>"#)
}

/// A box that appears as a whole, and a list that appears step by step.
fn animated(steps: &[String]) -> Parts {
    let mut effects = appear(3, 2, "");
    for (i, step) in steps.iter().enumerate() {
        effects += &appear(7 + 4 * i, 3, step);
    }
    let after = format!(
        r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>{effects}</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst><p:bldLst><p:bldP spid="2" grpId="0"/><p:bldP spid="3" grpId="0" build="p"/></p:bldLst></p:timing>"#
    );
    let list = line("Tides") + &arabic("الميناء") + &line("Ferries") + &arabic("الجدول");
    file(&[Page {
        name: "steps",
        objects: shape(2, [60, 60, 200, 80], "", &line("Box"))
            + &shape(3, [60, 200, 600, 240], "", &list),
        after,
        ..Default::default()
    }])
}

fn by_paragraph() -> Parts {
    animated(&[0, 1, 2, 3].map(|i| paragraph(i, i)))
}

fn write_text(s: &mut DeckSession, slide: usize, text: &str) {
    let el = &s.slides()[slide].elements[1];
    let ElementKind::Shape { paragraphs, .. } = &el.kind else {
        panic!("{el:?}")
    };
    let new = TextParagraph::reconcile(paragraphs, text, 18., false).unwrap();
    let id = el.id;
    s.set_shape_paragraphs(slide, id, new).unwrap();
}

/// The paragraphs the steps are for, in their order.
fn steps(parts: &Parts, slide: &str) -> Vec<(usize, usize)> {
    let xml = text(parts, slide);
    let number = |rest: &str, i: usize| rest.split('"').nth(i).unwrap().parse().unwrap();
    xml.split("<p:pRg ")
        .skip(1)
        .map(|rest| (number(rest, 1), number(rest, 3)))
        .collect()
}

#[test]
fn steps_follow_their_paragraphs() {
    let parts = by_paragraph();
    let timing = |parts: &Parts| {
        let xml = text(parts, SLIDE);
        xml[xml.find("<p:timing>").unwrap()..].to_owned()
    };
    for (name, new, expected) in [
        (
            "other words",
            "Tides\nالميناء القديم\nFerries\nالجدول",
            vec![(0, 0), (1, 1), (2, 2), (3, 3)],
        ),
        (
            "one deleted",
            "Tides\nFerries\nالجدول",
            vec![(0, 0), (1, 1), (2, 2)],
        ),
        (
            "the first two deleted",
            "Ferries\nالجدول",
            vec![(0, 0), (1, 1)],
        ),
        (
            "one split",
            "Tides\nالمي\nناء\nFerries\nالجدول",
            vec![(0, 0), (1, 2), (3, 3), (4, 4)],
        ),
        (
            "a line added",
            "Tides\nالميناء\nFerries\nNew\nالجدول",
            vec![(0, 0), (1, 1), (2, 3), (4, 4)],
        ),
        ("nothing left", "", vec![(0, 0)]),
    ] {
        let mut s = kept(&parts);
        write_text(&mut s, 0, new);
        assert_eq!(s.losses(), [], "{name}");
        let saved = save(&format!("steps {name}.pptx"), &s);
        assert_eq!(steps(&saved, SLIDE), expected, "{name}");
        assert!(timing(&saved).contains(r#"<p:spTgt spid="2"/>"#), "{name}");
        assert_eq!(timing(&saved).matches("<p:bldP ").count(), 2, "{name}");
        if name == "other words" {
            assert_eq!(timing(&saved), timing(&parts));
        }
        // It opens again with the same steps.
        assert_eq!(save("again.pptx", &kept(&saved)), saved, "{name}");
    }
}

#[test]
fn a_build_goes_with_its_paragraphs_and_leaves_the_other_one() {
    // The last line appears with the list, and a second time by itself.
    let mut parts = animated(&[0, 1, 2, 3, 3].map(|i| paragraph(i, i)));
    let effect = |group: u32| {
        format!(
            r#"<p:cTn id="25" presetID="1" presetClass="entr" presetSubtype="0" fill="hold" grpId="{group}""#
        )
    };
    swap(&mut parts, SLIDE, &effect(0), &effect(1));
    let build = r#"<p:bldP spid="3" grpId="1" build="p"/></p:bldLst>"#;
    swap(&mut parts, SLIDE, "</p:bldLst>", build);
    let builds = |parts: &Parts| -> Vec<String> {
        let xml = text(parts, SLIDE);
        let all = xml.split("<p:bldP ").skip(1);
        all.map(|rest| rest.split("/>").next().unwrap().to_owned())
            .collect()
    };
    for (name, new, expected, left) in [
        (
            "gone",
            "Tides\nالميناء\nFerries",
            vec![(0, 0), (1, 1), (2, 2)],
            2,
        ),
        ("there", "Tides\nالجدول", vec![(0, 0), (1, 1), (1, 1)], 3),
    ] {
        let mut s = kept(&parts);
        write_text(&mut s, 0, new);
        assert_eq!(s.losses(), [], "{name}");
        let saved = save(&format!("second-build-{name}.pptx"), &s);
        assert_eq!(steps(&saved, SLIDE), expected, "{name}");
        assert_eq!(builds(&saved), builds(&parts)[..left], "{name}");
        assert_eq!(text(&saved, SLIDE).contains(r#"grpId="1""#), left == 3);
    }
}

#[test]
fn replaced_words_keep_their_steps() {
    let mut s = kept(&by_paragraph());
    let find = |text: &str| shara2e7_core::find::Find {
        text: text.into(),
        ..Default::default()
    };
    s.replace_all(&find("Ferries"), "Boats and ferries")
        .unwrap();
    s.replace_all(&find("الميناء"), "المرفأ").unwrap();
    assert_eq!(s.losses(), []);
    let saved = save("replaced-words.pptx", &s);
    assert_eq!(steps(&saved, SLIDE), [(0, 0), (1, 1), (2, 2), (3, 3)]);
}

#[test]
fn a_step_for_several_paragraphs_keeps_those_that_stay() {
    let parts = animated(&[paragraph(0, 2), paragraph(3, 3)]);
    let mut s = kept(&parts);
    write_text(&mut s, 0, "Tides\nFerries\nالجدول");
    assert_eq!(s.losses(), []);
    assert_eq!(steps(&save("range.pptx", &s), SLIDE), [(0, 1), (2, 2)]);
}

#[test]
fn a_step_that_cannot_be_matched_is_named() {
    let mut s = kept(&by_paragraph());
    // Two paragraphs with steps of their own become one.
    write_text(&mut s, 0, "Tides\nالميناءFerries\nالجدول");
    let losses = s.losses();
    assert_eq!(losses, text_animations());
    assert_eq!(
        message(&losses, 1, false),
        "• Animations of some edited paragraphs: slide 1"
    );
    assert_eq!(
        message(&losses, 1, true),
        "• حركات بعض الفقرات المعدَّلة: الشريحة 1"
    );
    let saved = save("joined.pptx", &s);
    assert_eq!(steps(&saved, SLIDE), [(0, 0), (1, 1), (2, 2)]);

    // Said once, but another one is said again.
    s.accept_losses();
    assert_eq!(s.losses(), []);
    write_text(&mut s, 0, "TidesالميناءFerries\nالجدول");
    assert_eq!(s.losses(), text_animations());
    // Undone, there is nothing to say.
    s.undo();
    s.undo();
    assert_eq!(s.losses(), []);
    assert_eq!(steps(&save("undone.pptx", &s), SLIDE).len(), 4);
}

#[test]
fn text_from_elsewhere_has_no_steps_and_no_leftovers() {
    let mut s = kept(&by_paragraph());
    let id = s.slides()[0].elements[1].id;
    let new = ["One", "Two"].map(|text| TextParagraph::plain(text, 18., false));
    s.set_shape_paragraphs(0, id, new.to_vec()).unwrap();
    assert_eq!(s.losses(), text_animations());
    let saved = save("replaced.pptx", &s);
    let xml = text(&saved, SLIDE);
    assert!(
        !xml.contains("<p:pRg") && !xml.contains(r#"spid="3""#),
        "{xml}"
    );
    assert!(xml.contains(r#"<p:bldP spid="2" grpId="0"/>"#));
    kept(&saved);
}

#[test]
fn steps_for_letters_stay_only_before_the_edit() {
    let parts = animated(&[r#"<p:charRg st="0" end="4"/>"#.into()]);
    let mut s = kept(&parts);
    write_text(&mut s, 0, "Tides\nالميناء\nFerries\nالجدول الجديد");
    assert_eq!(s.losses(), []);
    assert!(text(&save("letters.pptx", &s), SLIDE).contains(r#"<p:charRg st="0" end="4"/>"#));
    write_text(&mut s, 0, "The tides\nالميناء\nFerries\nالجدول الجديد");
    assert_eq!(s.losses(), text_animations());
    assert!(!text(&save("letters-gone.pptx", &s), SLIDE).contains("charRg"));
}

#[test]
fn a_copy_of_a_slide_has_its_own_steps() {
    let mut s = kept(&by_paragraph());
    s.duplicate_slide(0).unwrap();
    write_text(&mut s, 1, "Tides\nFerries\nالجدول");
    assert_eq!(s.losses(), []);
    let saved = save("copied-steps.pptx", &s);
    assert_eq!(steps(&saved, SLIDE).len(), 4);
    let copy = saved
        .keys()
        .find(|path| path.starts_with("ppt/slides/slide") && *path != SLIDE)
        .unwrap();
    assert_eq!(steps(&saved, copy), [(0, 0), (1, 1), (2, 2)]);
}

#[test]
fn newer_effects_beside_older_ones_follow_too() {
    let mut parts = by_paragraph();
    let xml = text(&parts, SLIDE);
    let at = xml.find("<p:timing>").unwrap();
    let end = xml.find("</p:timing>").unwrap() + "</p:timing>".len();
    let timing = &xml[at..end];
    let block = format!(
        r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" Requires="p14">{timing}</mc:Choice><mc:Fallback>{timing}</mc:Fallback></mc:AlternateContent>"#
    );
    parts.insert(
        SLIDE.into(),
        format!("{}{block}{}", &xml[..at], &xml[end..]).into(),
    );
    let mut s = kept(&parts);
    write_text(&mut s, 0, "Tides\nFerries\nالجدول");
    let expected = [(0, 0), (1, 1), (2, 2)].repeat(2);
    assert_eq!(steps(&save("choice.pptx", &s), SLIDE), expected);
}

const SETTINGS: &str = "ppt/presProps.xml";

/// Twelve slides, of which the show has the third to the ninth.
fn with_range() -> Parts {
    let mut parts = file(&pages());
    let office = "application/vnd.openxmlformats-officedocument.presentationml";
    add(
        &mut parts,
        SETTINGS,
        &format!("{office}.presProps+xml"),
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:presentationPr xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"><p:showPr showNarration="1"><p:present/><p:sldRg st="3" end="9"/></p:showPr></p:presentationPr>"#,
    );
    lead(
        &mut parts,
        "ppt/_rels/presentation.xml.rels",
        &format!("{RELS}/presProps"),
        "presProps.xml",
    );
    parts
}

#[test]
fn a_range_of_slides_shows_the_same_slides() {
    type Edit = fn(&mut DeckSession);
    let named = [whole(LossKind::ShowSettings)];
    let edits: [(&str, Edit, &str, &[Loss]); 8] = [
        (
            "before",
            |s| s.delete_slide(0).unwrap(),
            r#"st="2" end="8""#,
            &[],
        ),
        (
            "first",
            |s| s.delete_slide(2).unwrap(),
            r#"st="3" end="8""#,
            &[],
        ),
        (
            "last",
            |s| s.delete_slide(8).unwrap(),
            r#"st="3" end="8""#,
            &[],
        ),
        (
            "after",
            |s| s.delete_slide(10).unwrap(),
            r#"st="3" end="9""#,
            &[],
        ),
        (
            "added",
            |s| {
                s.add_slide(Some(0), SlideLayoutKind::Blank, true).unwrap();
            },
            r#"st="4" end="10""#,
            &[],
        ),
        (
            "inside",
            |s| s.move_slide(3, 5).unwrap(),
            r#"st="3" end="9""#,
            &[],
        ),
        (
            "out",
            |s| s.move_slide(4, 0).unwrap(),
            r#"st="3" end="9""#,
            &named,
        ),
        (
            "all",
            |s| (0..7).for_each(|_| s.delete_slide(2).unwrap()),
            "<p:sldAll/>",
            &named,
        ),
    ];
    let parts = with_range();
    assert_eq!(pages().len(), 12);
    let s = kept(&parts);
    assert_eq!(s.losses(), []);
    assert_eq!(save("show.pptx", &s), parts);
    for (name, edit, expected, losses) in edits {
        let mut s = kept(&parts);
        edit(&mut s);
        assert_eq!(s.losses(), losses, "{name}");
        let saved = save(&format!("show-{name}.pptx"), &s);
        let xml = text(&saved, SETTINGS);
        assert!(xml.contains(expected), "{name}: {xml}");
        s.accept_losses();
        assert_eq!(s.losses(), [], "{name}");
    }
}

#[test]
fn macros_and_signatures_are_named_and_the_rest_stays() {
    let plain = file(&pages());
    let mut parts = plain.clone();
    let main = "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
    swap(
        &mut parts,
        TYPES,
        main,
        "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
    );
    add(
        &mut parts,
        "ppt/vbaProject.bin",
        "application/vnd.ms-office.vbaProject",
        "macros",
    );
    lead(
        &mut parts,
        "ppt/_rels/presentation.xml.rels",
        "http://schemas.microsoft.com/office/2006/relationships/vbaProject",
        "vbaProject.bin",
    );
    let mut session = kept(&parts);
    assert_eq!(unzip(&write_pptm_bytes(&session).unwrap()), parts);
    assert!(
        shara2e7_core::write::with_original_slides(&zip_up(&parts), session.slides(), &session)
            .is_none()
    );
    session.set_slide_hidden(0, true).unwrap();
    let edited = unzip(&write_pptm_bytes(&session).unwrap());
    assert_ne!(edited[SLIDE], parts[SLIDE]);
    for (path, bytes) in &parts {
        if path != SLIDE {
            assert_eq!(&edited[path], bytes, "{path}");
        }
    }
    for format in [
        PowerPointFormat::Presentation,
        PowerPointFormat::Show,
        PowerPointFormat::Template,
    ] {
        let copy = unzip(&write_powerpoint_bytes(&session, format).unwrap());
        assert!(!copy.contains_key("ppt/vbaProject.bin"));
        assert!(!String::from_utf8_lossy(&copy[TYPES]).contains("macroEnabled"));
        assert!(
            !String::from_utf8_lossy(&copy["ppt/_rels/presentation.xml.rels"])
                .contains("vbaProject")
        );
    }
    session.accept_pptm_losses();
    assert_eq!(session.losses(), [whole(LossKind::Macros)]);
    let package = "http://schemas.openxmlformats.org/package/2006/relationships/digital-signature";
    let signature = "application/vnd.openxmlformats-package.digital-signature";
    add(
        &mut parts,
        "_xmlsignatures/origin.sigs",
        &format!("{signature}-origin"),
        "",
    );
    add(
        &mut parts,
        "_xmlsignatures/sig1.xml",
        &format!("{signature}-xmlsignature+xml"),
        r#"<Signature xmlns="http://www.w3.org/2000/09/xmldsig#"/>"#,
    );
    lead(
        &mut parts,
        "_rels/.rels",
        &format!("{package}/origin"),
        "_xmlsignatures/origin.sigs",
    );
    parts.insert(
        "_xmlsignatures/_rels/origin.sigs.rels".into(),
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{package}/signature" Target="sig1.xml"/></Relationships>"#
        )
        .into(),
    );
    let mut s = kept(&parts);
    let losses = s.losses();
    assert_eq!(
        losses,
        [whole(LossKind::Macros), whole(LossKind::Signature)]
    );
    assert_eq!(message(&losses, 12, false), "• Macros\n• Digital signature");
    assert_eq!(
        message(&losses, 12, true),
        "• وحدات الماكرو\n• التوقيع الرقمي"
    );
    let saved = save("no-macros.pptx", &s);
    // Nothing else is different from the file without them.
    assert_eq!(
        saved.keys().collect::<Vec<_>>(),
        plain.keys().collect::<Vec<_>>()
    );
    for (path, data) in &plain {
        if path != TYPES && !path.ends_with(".rels") {
            assert!(saved[path] == *data, "{path}");
        }
    }
    assert!(text(&saved, TYPES).contains(main));
    s.accept_losses();
    assert_eq!(s.losses(), []);
}

/// The names of the ISO standard, which "Strict Open XML Presentation" has.
fn strict(parts: &Parts) -> Parts {
    let mut parts = parts.clone();
    for data in parts.values_mut() {
        let Ok(xml) = std::str::from_utf8(data) else {
            continue;
        };
        let office = "http://schemas.openxmlformats.org";
        let iso = "http://purl.oclc.org/ooxml";
        *data = xml
            .replace(
                &format!("{office}/officeDocument/2006/relationships"),
                &format!("{iso}/officeDocument/relationships"),
            )
            .replace(
                &format!("{office}/presentationml/2006/main"),
                &format!("{iso}/presentationml/main"),
            )
            .replace(
                &format!("{office}/drawingml/2006/"),
                &format!("{iso}/drawingml/"),
            )
            .into_bytes();
    }
    swap(
        &mut parts,
        MAIN,
        "<p:presentation ",
        r#"<p:presentation conformance="strict" "#,
    );
    parts
}

#[test]
fn a_strict_file_is_never_written_anew_in_silence() {
    use LossKind::*;
    let parts = strict(&file(&pages()));
    let (kept, s) = read(&parts);
    assert!(!kept && s.slides().iter().all(|slide| !slide.is_kept()));
    let losses = s.losses();
    let on = |kind: LossKind, page: &str| {
        let slide = pages().iter().position(|p| p.name == page).unwrap() + 1;
        let known = losses.iter().find(|loss| loss.kind == kind);
        assert!(
            known.is_some_and(|loss| loss.slides.contains(&slide)),
            "{kind:?} on {page}: {losses:?}"
        );
    };
    on(Charts, "chart");
    on(SmartArt, "diagram");
    on(Animations, "animation");
    on(Transitions, "animation");
    on(Links, "layout");
    for page in pages() {
        if !["layout", "animation"].contains(&page.name) {
            on(Picture, page.name);
        }
    }
    for kind in [Design, Sections, Properties, NotesPages] {
        assert!(losses.contains(&whole(kind)), "{kind:?}: {losses:?}");
    }
    save("from-strict.pptx", &s);
}

fn alternate_slide_prefix() -> Parts {
    let mut parts = file(&pages());
    // The first slide has a link to this one.
    let path = "ppt/slides/slide5.xml";
    let xml = text(&parts, path)
        .replace("<p:", "<q:")
        .replace("</p:", "</q:")
        .replace("xmlns:p=", "xmlns:q=");
    parts.insert(path.into(), xml.into_bytes());
    parts
}

#[test]
fn alternate_slide_prefix_keeps_the_table_and_its_incoming_link() {
    let parts = alternate_slide_prefix();
    let s = kept(&parts);
    assert_eq!(s.losses(), []);
    let saved = save("alternate-prefix.pptx", &s);
    let reopened = kept(&saved);
    assert!(matches!(
        reopened.slides()[4].elements[0].kind,
        ElementKind::Table { .. }
    ));
    let rels = "ppt/slides/_rels/slide1.xml.rels";
    assert_eq!(saved[rels], parts[rels]);
    assert_eq!(saved[SLIDE], parts[SLIDE]);
}

#[test]
fn conflicting_slide_prefix_is_named_and_the_others_are_kept() {
    use LossKind::*;
    let mut parts = alternate_slide_prefix();
    // The writer cannot use its standard prefix for new objects here.
    swap(
        &mut parts,
        "ppt/slides/slide5.xml",
        "<q:sld ",
        r#"<q:sld xmlns:p="urn:other" "#,
    );
    let (_, mut s) = read(&parts);
    for (i, slide) in s.slides().iter().enumerate() {
        assert_eq!(slide.is_kept(), i != 4, "slide {}", i + 1);
    }
    let losses = s.losses();
    let at = |kind: LossKind| losses.iter().find(|loss| loss.kind == kind);
    assert_eq!(at(Picture).unwrap().slides, [5]);
    assert_eq!(at(Design).unwrap().slides, [5]);
    assert_eq!(at(Links).unwrap().slides, [1]);
    for loss in &losses {
        assert!(
            !loss.slides.is_empty() && loss.slides.iter().all(|n| [1, 5].contains(n)),
            "{loss:?}"
        );
    }
    let saved = save("one-unusual.pptx", &s);
    let chart = pages().iter().position(|p| p.name == "chart").unwrap() + 1;
    let path = format!("ppt/slides/slide{chart}.xml");
    assert!(saved[&path] == parts[&path]);
    // Without the slide, only the link is left to be named.
    s.delete_slide(4).unwrap();
    assert!(s.losses().iter().all(|loss| loss.slides == [1]));
}
