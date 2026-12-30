// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! The show of a presentation from PowerPoint is the same after an edit:
//! its transitions, its animations and its timings.
use samples::{Page, Parts, deck, line, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{DeckSession, Design, SlideAspect, Stack, TextParagraph},
    open,
    write::write_pptx_bytes,
};
use std::collections::HashSet;

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const MC: &str = r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;
const P14: &str = r#"xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main""#;
const P159: &str = r#"xmlns:p159="http://schemas.microsoft.com/office/powerpoint/2015/09/main""#;

fn file(pages: &[Page]) -> Parts {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let mut parts = deck(&write_pptx_bytes(&blank).unwrap(), pages);
    let types = text(&parts, "[Content_Types].xml");
    let wav = r#"<Default Extension="wav" ContentType="audio/x-wav"/><Default Extension="xml""#;
    let types = types.replacen(r#"<Default Extension="xml""#, wav, 1);
    parts.insert("[Content_Types].xml".into(), types.into());
    parts.insert("ppt/media/bell.wav".into(), b"RIFF bell".to_vec());
    parts
}

fn read(parts: &Parts) -> DeckSession {
    let deck = open(&zip_up(parts)).unwrap();
    let (s, _) = DeckSession::import(&deck, |_| panic!("a slide became a picture")).unwrap();
    assert!(s.slides().iter().all(|slide| slide.is_kept()));
    s
}

/// With `PPTX_OUT` set, CI checks it with the Open XML SDK.
fn save(name: &str, s: &DeckSession) -> Parts {
    let bytes = write_pptx_bytes(s).unwrap();
    if let Some(dir) = std::env::var_os("PPTX_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(name), &bytes).unwrap();
    }
    unzip(&bytes)
}

/// The slides as they are shown: the XML of each, in order.
fn slides(parts: &Parts) -> Vec<(String, String)> {
    let rels = text(parts, "ppt/_rels/presentation.xml.rels");
    let main = text(parts, "ppt/presentation.xml");
    let ids = main.split("<p:sldId ").skip(1);
    ids.map(|rest| {
        let id = rest.split("r:id=\"").nth(1).unwrap();
        let id = id.split('"').next().unwrap();
        let rel = rels
            .split("<Relationship ")
            .find(|rel| rel.contains(&format!(r#"Id="{id}""#)))
            .unwrap();
        let target = rel.split("Target=\"").nth(1).unwrap();
        let path = format!("ppt/{}", target.split('"').next().unwrap());
        let xml = text(parts, &path);
        (path, xml)
    })
    .collect()
}

/// What a slide does in the show.
fn show(xml: &str) -> &str {
    xml.split("</p:clrMapOvr>").nth(1).unwrap()
}

fn values<'a>(xml: &'a str, before: &str) -> HashSet<&'a str> {
    let found = xml.split(before).skip(1);
    found.map(|rest| rest.split('"').next().unwrap()).collect()
}

/// Every step is for something that is on the slide, and waits only for steps
/// that are there.
fn sound(xml: &str) {
    let shapes = values(xml, "<p:cNvPr id=\"");
    for mark in [" spid=\"", " objId=\""] {
        let named = values(show(xml), mark);
        assert!(named.is_subset(&shapes), "{mark} {named:?} {xml}");
    }
    let steps = values(xml, "<p:cTn id=\"");
    let waited = values(xml, "<p:tn val=\"");
    assert!(waited.is_subset(&steps), "{waited:?} {xml}");
    for list in ["childTnLst", "stCondLst", "endCondLst", "bldLst"] {
        assert!(!xml.contains(&format!("<p:{list}></p:{list}>")), "{xml}");
    }
}

/// An effect as PowerPoint writes it. `wait` says when it starts.
fn effect(id: u32, spid: u32, node: &str, wait: &str) -> String {
    format!(
        r#"<p:par><p:cTn id="{id}" presetID="1" presetClass="entr" presetSubtype="0" fill="hold" grpId="0" nodeType="{node}"><p:stCondLst>{wait}</p:stCondLst><p:childTnLst><p:set><p:cBhvr><p:cTn id="{}" dur="1" fill="hold"/><p:tgtEl><p:spTgt spid="{spid}"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set></p:childTnLst></p:cTn></p:par>"#,
        id + 1
    )
}

const NOW: &str = r#"<p:cond delay="0"/>"#;

/// One click shows three boxes, the third once the second is there.
fn animated() -> Page {
    let after = r#"<p:cond evt="onEnd" delay="0"><p:tn val="7"/></p:cond>"#;
    let steps = effect(5, 2, "clickEffect", NOW)
        + &effect(7, 3, "withEffect", NOW)
        + &effect(9, 4, "afterEffect", after);
    let build: String = (2..5)
        .map(|id| format!(r#"<p:bldP spid="{id}" grpId="0" animBg="1"/>"#))
        .collect();
    let fill = r#"<a:solidFill><a:schemeClr val="accent3"/></a:solidFill>"#;
    Page {
        name: "animated",
        objects: (2..5)
            .map(|id| {
                shape(
                    id,
                    [id as i32 * 200 - 380, 60, 160, 80],
                    fill,
                    &line(&format!("Box {id}")),
                )
            })
            .collect(),
        after: format!(
            r#"<p:transition spd="slow" advClick="0" advTm="7000"><p:push dir="r"/><p:sndAc><p:stSnd><p:snd r:embed="rId2" name="bell.wav"/></p:stSnd></p:sndAc></p:transition><p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst><p:par><p:cTn id="3" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="4" fill="hold"><p:stCondLst>{NOW}</p:stCondLst><p:childTnLst>{steps}</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst><p:bldLst>{build}</p:bldLst></p:timing>"#
        ),
        links: vec![("audio", "../media/bell.wav".into(), false)],
        ..Default::default()
    }
}

fn mixed_timing() -> Page {
    // The rotation and the Fade share a target. Only the rotation waits for
    // a click on shape 3. A target-only match would edit the wrong duration.
    let mut page = animated();
    page.links.clear();
    page.after = concat!(
        r#"<p:timing><p:tnLst><p:par><p:cTn id="1" nodeType="tmRoot" dur="indefinite"><p:childTnLst>"#,
        r#"<p:seq><p:cTn id="2" nodeType="mainSeq"><p:childTnLst>"#,
        r#"<p:par><p:cTn id="3" presetClass="entr" presetID="10" nodeType="clickEffect"><p:childTnLst>"#,
        r#"<p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn id="4" dur="500"/><p:tgtEl><p:spTgt spid="2"/></p:tgtEl></p:cBhvr></p:animEffect>"#,
        "</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq>",
        r#"<p:seq><p:cTn id="8" nodeType="interactiveSeq" restart="whenNotActive">"#,
        r#"<p:stCondLst><p:cond evt="onClick" delay="0"><p:tgtEl><p:spTgt spid="3"/></p:tgtEl></p:cond></p:stCondLst>"#,
        r#"<p:childTnLst><p:par><p:cTn id="9" presetClass="emph" presetID="8" nodeType="clickEffect"><p:childTnLst>"#,
        r#"<p:animRot by="5400000"><p:cBhvr><p:cTn id="10" dur="500" autoRev="1"/><p:tgtEl><p:spTgt spid="2"/></p:tgtEl></p:cBhvr></p:animRot>"#,
        "</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq>",
        "</p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"
    ).into();
    page
}

#[test]
fn editing_a_fade_twice_preserves_the_interactive_rotation_verbatim() {
    let page = mixed_timing();
    let original = page.after.clone();
    let mut session = read(&file(&[page]));
    for ms in [850, 325] {
        let mut effects = session.slides()[0].motion.effects.clone();
        assert_eq!(effects[0].kind, 1);
        effects[0].ms = ms;
        session.set_effects(0, effects).unwrap();
        assert!(session.losses().is_empty());
        let saved = save("mixed-timing.pptx", &session);
        let xml = &slides(&saved)[0].1;
        sound(xml);
        assert!(xml.contains(&original.replacen("dur=\"500\"", &format!("dur=\"{ms}\""), 1)));
        session = read(&saved);
        let effects = &session.slides()[0].motion.effects;
        assert_eq!((effects[0].ms, effects[1].ms), (ms, 500));
        assert_eq!(effects[1].trigger, Some(session.slides()[0].elements[1].id));
    }
}

#[test]
fn rebuilding_mixed_timing_reports_the_loss_before_writing() {
    use shara2e7_core::loss::LossKind;
    let mut session = read(&file(&[mixed_timing()]));
    let mut effects = session.slides()[0].motion.effects.clone();
    effects.reverse();
    session.set_effects(0, effects).unwrap();
    assert!(
        session
            .losses()
            .iter()
            .any(|loss| loss.kind == LossKind::Animations && loss.slides == [1])
    );
}

#[test]
fn nested_clocks_and_overlapping_effect_owners_require_a_loss_warning() {
    use shara2e7_core::loss::LossKind;
    // Without a preset the nested behavior is folded into the outer Fade.
    // With a preset it has its own pane entry, inside the outer owner's XML.
    let preset = r#" presetClass="entr" presetID="10""#;
    for (owner, duration, edit) in [("", 500, 0), (preset, 250, 0), (preset, 250, 1)] {
        let mut page = mixed_timing();
        let nested = format!(
            r#"<p:seq><p:cTn id="500"><p:childTnLst><p:par><p:cTn id="501"{owner}><p:childTnLst>
            <p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn id="502" dur="{duration}"/>
            <p:tgtEl><p:spTgt spid="2"/></p:tgtEl></p:cBhvr></p:animEffect>
            </p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:seq>"#
        );
        page.after = page
            .after
            .replacen("</p:animEffect>", &format!("</p:animEffect>{nested}"), 1);
        let mut session = read(&file(&[page]));
        let mut effects = session.slides()[0].motion.effects.clone();
        assert_eq!(effects.len(), if owner.is_empty() { 2 } else { 3 });
        assert!(session.losses().is_empty());
        effects[edit].ms = 850;
        session.set_effects(0, effects).unwrap();
        assert!(
            session
                .losses()
                .iter()
                .any(|loss| loss.kind == LossKind::Animations && loss.slides == [1]),
            "nested duration {duration}, edited effect {edit}"
        );
        let saved = unzip(&write_pptx_bytes(&session).unwrap());
        let xml = &slides(&saved)[0].1;
        sound(xml);
        if edit == 0 {
            assert!(!xml.contains(r#"id="502" dur="850""#));
        }
    }
}

/// Morph, with a fade for older versions of PowerPoint.
fn morph() -> Page {
    Page {
        name: "morph",
        objects: shape(2, [60, 60, 200, 80], "", &line("كلمة")),
        after: format!(
            r#"<mc:AlternateContent {MC}><mc:Choice {P159} Requires="p159"><p:transition spd="slow" advTm="3000" {P14} p14:dur="2000"><p159:morph option="byObject"/></p:transition></mc:Choice><mc:Fallback><p:transition spd="slow" advTm="3000"><p:fade/></p:transition></mc:Fallback></mc:AlternateContent>"#
        ),
        ..Default::default()
    }
}

/// A transition of PowerPoint 2010, from the left.
fn vortex() -> Page {
    Page {
        name: "vortex",
        objects: shape(2, [60, 60, 200, 80], "", &line("Word")),
        after: format!(
            r#"<mc:AlternateContent {MC}><mc:Choice {P14} Requires="p14"><p:transition spd="slow" p14:dur="4000"><p14:vortex dir="l"/></p:transition></mc:Choice><mc:Fallback><p:transition spd="slow"><p:fade/></p:transition></mc:Fallback></mc:AlternateContent>"#
        ),
        ..Default::default()
    }
}

#[test]
fn an_edited_slide_is_shown_as_before() {
    let parts = file(&[animated(), morph(), vortex()]);
    let mut s = read(&parts);
    for i in 0..3 {
        let id = s.slides()[i].elements[0].id;
        s.move_element(i, id, 10., 10.).unwrap();
        s.set_slide_notes(i, "Notes".into()).unwrap();
    }
    let saved = save("show-edited.pptx", &s);
    for ((_, was), (_, now)) in slides(&parts).iter().zip(&slides(&saved)) {
        assert_ne!(was, now);
        assert_eq!(show(was), show(now));
    }
    assert!(s.losses().is_empty());
}

#[test]
fn moved_and_copied_slides_take_their_show_along() {
    let parts = file(&[animated(), morph(), vortex()]);
    let before = slides(&parts);
    let mut s = read(&parts);
    for i in [2, 1, 0] {
        s.duplicate_slide(i).unwrap();
    }
    // animated, animated, morph, morph, vortex, vortex
    s.move_slide(0, 5).unwrap();
    s.move_slide(1, 0).unwrap();
    let saved = save("show-copied.pptx", &s);
    let now = slides(&saved);
    for (i, was) in [1, 0, 1, 2, 2, 0].into_iter().enumerate() {
        assert_eq!(show(&now[i].1), show(&before[was].1), "slide {}", i + 1);
        sound(&now[i].1);
        if was == 0 {
            let file = now[i].0.rsplit('/').next().unwrap();
            let rels = text(&saved, &format!("ppt/slides/_rels/{file}.rels"));
            assert!(rels.contains("../media/bell.wav"), "{rels}");
        }
    }
    let sounds = saved.keys().filter(|path| path.ends_with(".wav"));
    assert_eq!(sounds.count(), 1);
    assert!(s.losses().is_empty());
}

#[test]
fn slides_take_their_show_to_another_presentation() {
    let parts = file(&[animated(), morph(), vortex()]);
    let html = read(&parts).copy_slides(&[0, 1, 2]).unwrap().html;
    for design in [Design::Keep, Design::Target] {
        let mut to = read(&file(&[vortex()]));
        to.paste(0, &html, design).unwrap();
        let saved = save(&format!("show-pasted-{design:?}.pptx"), &to);
        for (i, (_, was)) in slides(&parts).iter().enumerate() {
            let xml = &slides(&saved)[i + 1].1;
            assert_eq!(show(xml), show(was), "{design:?}");
            sound(xml);
        }
        assert!(to.losses().is_empty(), "{:?}", to.losses());
    }
}

#[test]
fn only_the_steps_of_a_deleted_object_go() {
    let parts = file(&[animated()]);
    for gone in 0..3 {
        let mut s = read(&parts);
        let id = s.slides()[0].elements[gone].id;
        s.delete_element(0, id).unwrap();
        let saved = save(&format!("show-without-{gone}.pptx"), &s);
        let (_, xml) = &slides(&saved)[0];
        sound(xml);
        for spid in 2..5 {
            let left = usize::from(spid != gone + 2);
            let target = format!(r#"<p:spTgt spid="{spid}"/>"#);
            let build = format!(r#"<p:bldP spid="{spid}""#);
            assert_eq!(xml.matches(&target).count(), left, "{xml}");
            assert_eq!(xml.matches(&build).count(), left, "{xml}");
        }
        assert!(xml.contains(r#"advTm="7000""#) && xml.contains("bell.wav"));
        assert!(s.losses().is_empty());
        s.undo();
        assert_eq!(save("show-undone.pptx", &s), parts);
    }
}

#[test]
fn a_copied_object_leaves_the_steps_to_the_first_one() {
    let parts = file(&[animated()]);
    let mut s = read(&parts);
    let id = s.slides()[0].elements[0].id;
    let copy = s.duplicate_elements(0, &[id]).unwrap();
    s.stack_elements(0, &copy, Stack::Back).unwrap();
    let saved = save("show-twin.pptx", &s);
    let (_, xml) = &slides(&saved)[0];
    assert_eq!(show(xml), show(&slides(&parts)[0].1));
    let names: Vec<_> = xml.split("<p:cNvPr id=\"").skip(2).collect();
    assert_eq!(names.len(), 4);
    assert!(!names[0].starts_with("2\""), "the copy has a new number");
    // Without the first one, the copy stands in for it, as after a cut and a
    // paste. Without both, their steps go.
    for (gone, left) in [(id, 3), (copy[0], 2)] {
        s.delete_element(0, gone).unwrap();
        let (_, xml) = &slides(&save(&format!("show-twin-{left}.pptx"), &s))[0];
        sound(xml);
        assert_eq!(xml.matches("<p:spTgt ").count(), left, "{xml}");
    }
}

/// Box 3 appears at a bookmark of the film in box 2, or at a click on box 4.
fn bookmarked() -> Page {
    let mark = r#"<p:cond evt="onMediaBookmark" delay="0"><p:tgtEl><p14:bmkTgt spid="2" bmkName="Tide"/></p:tgtEl></p:cond>"#;
    let click =
        r#"<p:cond evt="onClick" delay="0"><p:tgtEl><p:spTgt spid="4"/></p:tgtEl></p:cond>"#;
    let step = effect(4, 3, "clickEffect", NOW);
    Page {
        name: "bookmarked",
        after: format!(
            r#"<mc:AlternateContent {MC}><mc:Choice {P14} Requires="p14"><p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" restart="whenNotActive" fill="hold" evtFilter="cancelBubble" nodeType="interactiveSeq"><p:stCondLst>{mark}{click}</p:stCondLst><p:endSync evt="end" delay="0"><p:rtn val="all"/></p:endSync><p:childTnLst>{step}</p:childTnLst></p:cTn><p:nextCondLst>{mark}</p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing></mc:Choice><mc:Fallback/></mc:AlternateContent><p:extLst><p:ext uri="{{E180D4A7-C9FB-4DFB-919C-405C955672EB}}"><p14:showEvtLst {P14}><p14:playEvt time="100" objId="2"/><p14:stopEvt time="900" objId="2"/></p14:showEvtLst></p:ext></p:extLst>"#
        ),
        links: vec![],
        ..animated()
    }
}

#[test]
fn nothing_waits_for_a_film_that_is_gone() {
    let parts = file(&[bookmarked()]);
    let mut s = read(&parts);
    let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
    s.delete_element(0, ids[0]).unwrap();
    let (_, xml) = &slides(&save("show-no-film.pptx", &s))[0];
    sound(xml);
    // The click is still there, so the box still appears.
    assert!(xml.contains("onClick") && xml.contains(r#"<p:spTgt spid="3"/>"#));
    assert!(s.losses().is_empty());
    // Without both, nothing can start the step, and that is said.
    s.delete_element(0, ids[2]).unwrap();
    let (_, xml) = &slides(&save("show-no-start.pptx", &s))[0];
    sound(xml);
    assert!(!xml.contains("p:timing"), "{xml}");
    assert_eq!(s.losses().len(), 1);
}

#[test]
fn rehearsal_is_one_edit_and_preserves_transition_effects() {
    let parts = file(&[animated(), morph()]);
    let mut s = read(&parts);
    assert_eq!(s.slide(0).unwrap().advance_ms, Some(7000));
    assert_eq!(s.slide(1).unwrap().advance_ms, Some(3000));
    let mut options = s.show_settings().clone();
    options.kiosk = true;
    options.looping = true;
    options.range = Some((1, 2));
    options.pen = Some(0x123456);
    options.no_animation = true;
    options.no_narration = true;
    s.set_show(options.clone(), &[(0, Some(1250)), (1, Some(2300))])
        .unwrap();
    assert!(s.undo());
    assert_eq!(save("original-show.pptx", &s), parts);
    assert!(s.redo());
    let saved = save("rehearsal.pptx", &s);
    let pages = slides(&saved);
    assert!(pages[0].1.contains("bell.wav"));
    assert!(pages[0].1.contains(r#"advClick="0""#));
    assert_eq!(pages[1].1.matches(r#"advTm="2300""#).count(), 2);
    let mut again = read(&saved);
    assert_eq!(again.show_settings(), &options);
    assert_eq!(again.slide(0).unwrap().advance_ms, Some(1250));
    options.manual = true;
    again.set_show(options.clone(), &[(1, None)]).unwrap();
    let manual = read(&save("manual-show.pptx", &again));
    assert_eq!(manual.show_settings(), &options);
    assert_eq!(manual.slide(1).unwrap().advance_ms, None);
    assert_eq!(manual.slide(0).unwrap().advance_ms, Some(1250));
}

#[test]
fn new_deck_settings_are_related_and_invalid_edits_are_atomic() {
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    s.duplicate_slide(0).unwrap();
    let mut o = s.show_settings().clone();
    o.range = Some((2, 2));
    o.looping = true;
    assert!(s.set_show(o.clone(), &[(0, Some(100)), (2, None)]).is_err());
    assert_eq!(s.slide(0).unwrap().advance_ms, None);
    s.set_show(o.clone(), &[(1, Some(1250))]).unwrap();
    let bytes = write_pptx_bytes(&s.without_history()).unwrap();
    let deck = open(&bytes).unwrap();
    assert_eq!(deck.show_order(), vec![1]);
    assert_eq!(deck.show_settings(), o);
    assert_eq!(deck.advance_ms(1), Some(1250));
    assert_eq!(deck.advance_ms(0), None);
}

#[test]
fn selected_custom_show_keeps_order_and_repeated_slides() {
    let mut parts = file(&[animated(), morph()]);
    let path = "ppt/presentation.xml";
    let xml = text(&parts, path);
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let ids: Vec<_> = doc
        .descendants()
        .filter(|n| {
            n.has_tag_name("sldId") && n.parent().is_some_and(|p| p.has_tag_name("sldIdLst"))
        })
        .filter_map(|n| {
            n.attributes()
                .find(|a| a.namespace().is_some() && a.name() == "id")
                .map(|a| a.value())
        })
        .collect();
    let (a, b) = (ids[0], ids[1]);
    let shows = format!(
        r#"<p:custShowLst><p:custShow name="Lobby" id="7"><p:sldLst><p:sld r:id="{b}"/><p:sld r:id="{a}"/><p:sld r:id="{b}"/></p:sldLst></p:custShow></p:custShowLst><p:extLst>"#
    );
    parts.insert(path.into(), xml.replacen("<p:extLst>", &shows, 1).into());
    let mut s = read(&parts);
    let mut o = s.show_settings().clone();
    o.custom = Some(7);
    s.set_show(o, &[]).unwrap();
    let deck = s.to_deck().unwrap();
    assert_eq!(deck.show_order(), vec![1, 0, 1]);
    assert!(!deck.click_advances(0));
    s.set_slide_hidden(0, true).unwrap();
    assert_eq!(s.to_deck().unwrap().show_order(), vec![1, 1]);
}

#[test]
fn save_and_recovery_cannot_skip_a_show_only_edit() {
    use shara2e7_core::write::with_original_slides;
    let parts = file(&[animated()]);
    let bytes = zip_up(&parts);
    let mut s = read(&parts);
    let baseline = s.slides().to_vec();
    let mut settings = s.show_settings().clone();
    assert_eq!(with_original_slides(&bytes, &baseline, &s).unwrap(), bytes);
    settings.looping = true;
    s.set_show(settings, &[]).unwrap();
    assert!(with_original_slides(&bytes, &baseline, &s).is_none());
    assert!(s.undo());
    s.set_show(s.show_settings().clone(), &[(0, None)]).unwrap();
    assert!(with_original_slides(&bytes, &baseline, &s).is_none());
    let saved = save("cleared-time.pptx", &s);
    let pages = slides(&saved);
    assert!(!pages[0].1.contains("advTm="));
    assert!(pages[0].1.contains("bell.wav"));
    assert!(s.undo());
    assert_eq!(save("restored-time.pptx", &s), parts);
}

#[test]
fn rtl_text_edit_and_slide_copy_keep_the_show_direction() {
    let parts = file(&[animated(), morph(), vortex()]);
    let mut s = read(&parts);
    let id = s.slides()[0].elements[0].id;
    s.set_shape_paragraphs(0, id, vec![TextParagraph::plain("كلمة", 18., true)])
        .unwrap();
    s.duplicate_slide(0).unwrap();
    s.move_slide(0, 3).unwrap();
    let saved = save("rtl-show.pptx", &s);
    let before = slides(&parts);
    let after = slides(&saved);
    for (i, original) in [0, 1, 2, 0].into_iter().enumerate() {
        assert!(s.has_effects(i));
        assert_eq!(show(&after[i].1), show(&before[original].1));
        if original == 0 {
            assert!(after[i].1.contains(r#"dir="r""#));
            assert!(after[i].1.contains("كلمة"));
        }
    }
}

#[test]
fn independent_child_steps_follow_delete_undo_and_redo() {
    let mut page = animated();
    let first = effect(2, 2, "clickEffect", NOW);
    let second = effect(4, 3, "clickEffect", NOW);
    let timing = |steps: &str| {
        format!(
            r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst>{steps}</p:childTnLst></p:cTn></p:par></p:tnLst></p:timing>"#
        )
    };
    page.after = timing(&format!("{first}{second}"));
    let parts = file(&[page]);
    let mut s = read(&parts);
    let a = s.slides()[0].elements[0].id;
    let b = s.slides()[0].elements[1].id;
    s.delete_element(0, a).unwrap();
    let saved = save("independent-steps.pptx", &s);
    let xml = &slides(&saved)[0].1;
    sound(xml);
    assert!(xml.contains(&timing(&second)));
    assert!(s.has_effects(0));
    assert!(s.undo());
    assert_eq!(save("independent-undo.pptx", &s), parts);
    assert!(s.redo());
    assert_eq!(save("independent-redo.pptx", &s), saved);
    s.delete_element(0, b).unwrap();
    assert!(!s.has_effects(0));
    assert!(
        !slides(&save("independent-none.pptx", &s))[0]
            .1
            .contains("p:timing")
    );
    assert!(s.undo() && s.has_effects(0));
}

#[test]
fn custom_show_history_and_slide_identity_round_trip() {
    let parts = file(&[animated(), morph(), vortex()]);
    let mut s = read(&parts);
    let baseline = s.slides().to_vec();
    let id = s.save_custom_show(None, "قصير", &[2, 0]).unwrap();
    assert!(shara2e7_core::write::with_original_slides(&zip_up(&parts), &baseline, &s).is_none());
    assert!(s.undo());
    assert!(s.custom_shows().is_empty());
    assert!(s.redo());
    s.save_custom_show(Some(id), "أهلاً & مرحباً", &[0, 2, 0])
        .unwrap();
    assert!(s.undo());
    assert_eq!(s.custom_shows()[0].name, "قصير");
    assert!(s.redo());
    s.save_custom_show(None, "Long", &[0, 1, 2]).unwrap();
    assert!(s.save_custom_show(None, "Long", &[0]).is_err());
    assert!(s.save_custom_show(Some(id), "Bad", &[3]).is_err());
    let mut settings = s.show_settings().clone();
    settings.custom = Some(id);
    s.set_show(settings, &[]).unwrap();
    s.move_slide(2, 0).unwrap();
    s.duplicate_slide(0).unwrap();
    assert_eq!(s.to_deck().unwrap().show_order(), vec![2, 0, 2]);
    s.delete_slide(2).unwrap();
    assert_eq!(s.to_deck().unwrap().show_order(), vec![0]);
    assert!(s.undo());
    let saved = save("custom-shows.pptx", &s);
    assert!(text(&saved, "ppt/presentation.xml").contains("أهلاً &amp; مرحباً"));
    let mut again = read(&saved);
    assert_eq!(again.custom_shows(), s.custom_shows());
    assert_eq!(
        text(
            &save("custom-shows-unchanged.pptx", &again),
            "ppt/presentation.xml"
        ),
        text(&saved, "ppt/presentation.xml")
    );
    assert_eq!(again.to_deck().unwrap().show_order(), vec![2, 0, 2]);
    again.delete_custom_show(id).unwrap();
    assert_eq!(again.show_settings().custom, None);
    assert!(again.undo());
    assert_eq!(again.show_settings().custom, Some(id));
    assert!(again.redo());
    assert_eq!(again.to_deck().unwrap().custom_shows().len(), 1);
}

#[test]
fn a_custom_action_without_a_relationship_selects_the_linked_subset() {
    let mut page = animated();
    page.objects = page.objects.replace(
        r#"name="Shape 2"/>"#,
        r#"name="Shape 2"><a:hlinkClick r:id="" action="ppaction://customshow?id=0"/></p:cNvPr>"#,
    );
    let mut s = read(&file(&[page, morph(), vortex()]));
    s.save_custom_show(None, "مختصر", &[2, 1]).unwrap();
    let deck = open(&zip_up(&save("custom-action.pptx", &s))).unwrap();
    let slide = deck.slide(0).unwrap();
    let (bounds, url) = &slide.page.links[0];
    assert_eq!(
        slide
            .page
            .hit(bounds.x + bounds.w / 2., bounds.y + bounds.h / 2.),
        Some(url.as_str())
    );
    let id = shara2e7_core::custom_show_id(url).unwrap();
    assert_eq!(deck.custom_order(id), Some(vec![2, 1]));
    assert_eq!(deck.custom_order(99), None);
}

#[test]
fn motion_sequence_maps_package_numbers_and_respects_click_groups() {
    let parts = file(&[animated()]);
    let deck = open(&zip_up(&parts)).unwrap();
    let timeline = deck.motion(0);
    assert_eq!(
        (timeline.transition.kind, timeline.transition.direction),
        (2, 1)
    );
    assert_eq!(
        timeline
            .effects
            .iter()
            .map(|e| (e.target, e.start))
            .collect::<Vec<_>>(),
        [(2, 0), (3, 1), (4, 2)]
    );
    let page = deck.slide(0).unwrap();
    let items = |step| timeline.frame(&page, step).page.items.len();
    assert!(items(0) < items(2) && items(2) < items(3));
    assert_eq!(items(3), page.page.items.len());
    let session = read(&parts);
    assert_eq!(session.slides()[0].motion.effects.len(), 3);
    assert_eq!(
        show(&slides(&parts)[0].1),
        show(&slides(&save("motion-original.pptx", &session))[0].1)
    );
}

#[test]
fn motion_history_round_trip_and_clear() {
    use shara2e7_core::edit::{Effect, Transition};
    let parts = file(&[animated(), morph()]);
    let mut session = read(&parts);
    let initial = session.slides().to_vec();
    let transition = Transition {
        kind: 3,
        direction: 2,
        ms: 2000,
    };
    session.set_transition(0, transition, true).unwrap();
    assert!(
        session
            .slides()
            .iter()
            .all(|s| s.motion.transition == transition)
    );
    assert!(session.undo());
    assert_eq!(session.slides(), initial);
    assert!(session.redo());
    let target = session.slides()[0].elements[0].id;
    let effects: Vec<_> = (0..3)
        .map(|phase| Effect {
            target,
            kind: 1,
            phase,
            start: phase,
            ms: 1000,
            ..Default::default()
        })
        .collect();
    session.set_effects(0, effects.clone()).unwrap();
    let saved = save("motion-edited.pptx", &session);
    let mut again = read(&saved);
    let motion = &again.slides()[0].motion;
    assert_eq!(motion.transition, transition);
    assert_eq!(
        motion
            .effects
            .iter()
            .map(|e| (e.phase, e.start, e.ms))
            .collect::<Vec<_>>(),
        [(0, 0, 1000), (1, 1, 1000), (2, 2, 1000)]
    );
    assert!(
        again
            .set_effects(
                0,
                vec![Effect {
                    target: u64::MAX,
                    ..effects[0].clone()
                }]
            )
            .is_err()
    );
    again.set_effects(0, vec![]).unwrap();
    again
        .set_transition(0, Transition::default(), false)
        .unwrap();
    let xml = &slides(&save("motion-cleared.pptx", &again))[0].1;
    assert!(!xml.contains("<p:timing") && !xml.contains("<p:wipe"));
    assert!(xml.contains("advTm=\"7000\""));
}

#[test]
fn default_slide_has_no_empty_timeline() {
    let session = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let xml = &slides(&save("motion-blank.pptx", &session))[0].1;
    assert!(xml.ends_with("</p:cSld></p:sld>"));
}

#[test]
fn odp_preserves_push_direction_and_speed() {
    use shara2e7_core::{edit::Transition, write::write_odp_bytes};
    let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let transition = Transition {
        kind: 2,
        direction: 1,
        ms: 1000,
    };
    session.set_transition(0, transition, false).unwrap();
    let bytes = write_odp_bytes(&session, None).unwrap();
    let deck = open(&bytes).unwrap();
    let (again, _) = DeckSession::import(&deck, |_| panic!("blank page became a picture")).unwrap();
    assert_eq!(again.slides()[0].motion.transition, transition);
}

#[test]
fn arabic_builds_paths_and_click_triggers_round_trip_independently() {
    use shara2e7_core::edit::{Effect, Transition};
    let mut page = animated();
    page.objects = page
        .objects
        .replace("Box 2", "السَّلَامُ عليكم")
        .replace("en-US", "ar-SA");
    let mut session = read(&file(&[page, morph()]));
    let ids: Vec<_> = session.slides()[0]
        .elements
        .iter()
        .map(|el| el.id)
        .collect();
    let effects = vec![
        Effect {
            target: ids[0],
            kind: 1,
            delivery: 2,
            ms: 1400,
            delay: 125,
            ..Default::default()
        },
        Effect {
            target: ids[1],
            kind: 5,
            phase: 1,
            path: Effect::PATHS[1].into(),
            trigger: Some(ids[2]),
            ms: 800,
            delay: 50,
            ..Default::default()
        },
        Effect {
            target: ids[2],
            kind: 1,
            start: 1,
            delivery: 1,
            ms: 500,
            ..Default::default()
        },
        Effect {
            target: ids[0],
            kind: 1,
            phase: 2,
            start: 2,
            ms: 450,
            delay: 250,
            ..Default::default()
        },
    ];
    session.set_effects(0, effects.clone()).unwrap();
    session.paint_animations(0, ids[0], ids[1]).unwrap();
    assert_eq!(
        session.slides()[0]
            .motion
            .effects
            .iter()
            .filter(|e| e.target == ids[1])
            .count(),
        2
    );
    assert!(session.undo());
    assert_eq!(session.slides()[0].motion.effects, effects);
    session
        .set_transition(
            0,
            Transition {
                kind: 6,
                ms: 1300,
                direction: 0,
            },
            false,
        )
        .unwrap();
    let saved = save("arabic-trigger-motion.pptx", &session);
    let xml = &slides(&saved)[0].1;
    sound(xml);
    for mark in [
        "<p:animMotion",
        "interactiveSeq",
        r#"evt="onClick""#,
        r#"spid="4""#,
        r#"delay="125""#,
        r#"<p:iterate type="wd""#,
        r#"build="p""#,
        "<p159:morph",
        "<mc:Fallback>",
        r#"advClick="0""#,
        "<p:sndAc>",
    ] {
        assert!(xml.contains(mark), "{mark}");
    }
    assert!(!xml.contains(r#"type="lt""#));
    let deck = open(&zip_up(&saved)).unwrap();
    let motion = deck.motion(0);
    assert_eq!(motion.transition.kind, 6);
    assert_eq!(
        motion
            .effects
            .iter()
            .map(|e| (e.target, e.trigger, e.start, e.delivery, e.ms, e.delay))
            .collect::<Vec<_>>(),
        [
            (2, None, 0, 2, 1400, 125),
            (3, Some(4), 0, 0, 800, 50),
            (4, None, 1, 1, 500, 0),
            (2, None, 2, 0, 450, 250)
        ]
    );
    let page = deck.slide(0).unwrap();
    let target = page.shape_items.iter().find(|s| s.id == 2).unwrap();
    assert_eq!(page.paragraphs[target.paragraphs.start].text, "السَّلَامُ عليكم");
    let mut again = read(&saved);
    assert_eq!(again.slides()[0].motion.effects[1].path, Effect::PATHS[1]);
    let i = again.duplicate_slide(0).unwrap();
    let copy = &again.slides()[i];
    assert_eq!(copy.motion.effects[1].trigger, Some(copy.elements[2].id));
    let trigger = copy.elements[2].id;
    again.delete_element(i, trigger).unwrap();
    assert!(
        !again
            .to_deck()
            .unwrap()
            .motion(i)
            .effects
            .iter()
            .any(|e| e.trigger.is_some())
    );
}

#[test]
fn word_builds_change_only_at_whole_word_boundaries() {
    // The runtime-only fixture has one drawable glyph, U+0049. Keep the
    // paragraph RTL and exercise the same two word boundaries in both builds.
    let words = if cfg!(feature = "bundled-fonts") {
        "السَّلَامُ عليكم"
    } else {
        "II III"
    };
    let mut page = animated();
    let paragraph = format!(
        r#"<a:p><a:pPr rtl="1"/><a:r><a:rPr lang="ar-SA"><a:latin typeface="Carlito"/></a:rPr><a:t>{words}</a:t></a:r></a:p>"#
    );
    page.objects = page.objects.replace(&line("Box 2"), &paragraph);
    let mut session = read(&file(&[page]));
    let mut effect = session.slides()[0].motion.effects[0].clone();
    effect.delivery = 2;
    effect.kind = 1;
    effect.ms = 1400;
    session.set_effects(0, vec![effect]).unwrap();
    let deck = session.to_deck().unwrap();
    let motion = deck.motion(0);
    let page = deck.slide(0).unwrap();
    let target = page.shape_items.iter().find(|s| s.id == 2).unwrap();
    assert!(!target.runs.is_empty(), "the test font must draw the words");
    let sample = |p| motion.sample(&page, &[Some(p)]).page.items;
    assert_eq!(sample(0.1), sample(0.45));
    assert_ne!(sample(0.45), sample(0.85));
    assert_eq!(sample(0.85), sample(1.0));
}

#[test]
fn zoom_objects_use_real_presentation_ids_and_retarget_after_reopen() {
    use shara2e7_core::edit::{Picture, ZoomKind};
    let mut s = read(&file(&[morph(), vortex(), animated(), morph()]));
    let picture = || Picture::read(&samples::png(17)).unwrap();
    for (kind, to) in [
        (ZoomKind::Slide, 3),
        (ZoomKind::Section, 2),
        (ZoomKind::Summary, 2),
    ] {
        s.set_zoom(0, None, kind, to, true, picture()).unwrap();
    }
    let saved = save("slide-section-summary-zoom.pptx", &s);
    let xml = &slides(&saved)[0].1;
    for mark in [
        r#"<pslz:sldZmObj sldId="304""#,
        "<psez:sectionZmObj",
        "<psuz:summaryZmObj",
        "<psuz:fixedLayout/>",
        r#"returnToParent="1""#,
        "<p:grpSp>",
        "ppaction://hlinksldjump",
    ] {
        assert!(xml.contains(mark), "{mark}");
    }
    let deck = open(&zip_up(&saved)).unwrap();
    let page = deck.slide(0).unwrap();
    let motion = deck.motion(0);
    assert_eq!(motion.zooms.len(), 3);
    for z in &motion.zooms {
        assert!(page.shape_items.iter().any(|shape| shape.id == z.object));
    }
    assert_eq!(motion.zooms[1].span, 2);
    let mut again = read(&saved);
    let tile = again.slides()[0].motion.zooms[0].object;
    assert_eq!(
        again.slides()[0].motion.zooms[0].destination,
        again.slides()[3].id
    );
    again
        .set_zoom(0, Some(tile), ZoomKind::Slide, 1, false, picture())
        .unwrap();
    assert!(again.undo());
    assert_eq!(
        again.slides()[0].motion.zooms[0].destination,
        again.slides()[3].id
    );
    assert!(again.redo());
    again.move_slide(1, 3).unwrap();
    let updated = again.to_deck().unwrap().motion(0);
    let z = updated
        .zooms
        .iter()
        .find(|z| z.kind == ZoomKind::Slide)
        .unwrap();
    assert_eq!(z.destination, 3);
    assert!(!z.return_to_parent);
}

#[test]
fn a_native_summary_can_edit_one_destination_without_replacing_its_siblings() {
    use shara2e7_core::edit::{Picture, ZoomKind};
    let mut s = read(&file(&[morph(), vortex(), animated(), morph()]));
    s.set_zoom(
        1,
        None,
        ZoomKind::Summary,
        2,
        true,
        Picture::read(&samples::png(42)).unwrap(),
    )
    .unwrap();
    let mut parts = unzip(&write_pptx_bytes(&s).unwrap());
    let (path, xml) = &slides(&parts)[1];
    let start = xml.find("<psuz:summaryZmObj ").unwrap();
    let end = xml.find("<psuz:fixedLayout").unwrap();
    let second = xml[start..end].replace("4000-8000", "4000-8001");
    let mut xml = xml.clone();
    xml.insert_str(end, &second);
    let start = xml.find("<p:pic>").unwrap();
    let end = xml.find("</p:pic>").unwrap() + "</p:pic>".len();
    let pic = &xml[start..end];
    let id = pic
        .split_once("<p:cNvPr id=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    let copy = pic.replace(&format!("id=\"{id}\""), "id=\"700\"");
    xml.insert_str(end, &copy);
    parts.insert(path.clone(), xml.into_bytes());
    let mut s = read(&parts);
    let tile = s.slides()[1].motion.zooms[0].object;
    s.edit_summary_tile(1, tile, 1, 0, false).unwrap();
    let deck = s.to_deck().unwrap();
    let zooms = deck.motion(1).zooms;
    assert_eq!(zooms.len(), 2);
    assert_eq!((zooms[0].destination, zooms[0].return_to_parent), (2, true));
    assert_eq!(
        (zooms[1].destination, zooms[1].return_to_parent),
        (0, false)
    );
    assert_eq!(zooms[0].object, zooms[1].object);
}

#[test]
fn morph_prefers_explicit_names_and_aligns_rotated_objects() {
    use shara2e7_core::Item;
    let named = |id, x, w, angle| Page {
        objects: shape(
            id,
            [x, 20, w, 80],
            r#"<a:solidFill><a:srgbClr val="336699"/></a:solidFill>"#,
            "",
        )
        .replace(&format!("Shape {id}"), "!!title")
        .replace("<a:xfrm>", &format!(r#"<a:xfrm rot="{angle}">"#)),
        ..Default::default()
    };
    let deck = open(&zip_up(&file(&[
        named(2, 20, 80, 0),
        named(8, 300, 160, 5400000),
    ])))
    .unwrap();
    let a = deck.slide(0).unwrap();
    let b = deck.slide(1).unwrap();
    let mid = a.morph_towards(&b, 0.5);
    let Item::Group { transform, .. } = &mid.page.items[mid.shape_items[0].items.start] else {
        panic!("expected transformed matching object")
    };
    let mut center = shara2e7_core::usvg::tiny_skia_path::Point::from_xy(60., 60.);
    transform.map_point(&mut center);
    assert!((center.x - 220.).abs() < 0.01 && (center.y - 60.).abs() < 0.01);
    assert!((transform.sx - 1.5 * std::f32::consts::FRAC_1_SQRT_2).abs() < 0.01);
}
