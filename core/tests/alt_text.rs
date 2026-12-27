#![cfg(not(target_arch = "wasm32"))]
// SPDX-License-Identifier: MPL-2.0
use shara2e7_core::{edit::*, write::write_pptx_bytes};
#[path = "common/package.rs"]
#[allow(dead_code)]
mod package;
use package::Package;

#[test]
fn rebuilding_a_shape_preserves_its_accessible_properties() {
    let path = "ppt/slides/slide3.xml";
    let input = Package::plain().swap(path, r#"name="Shape 2"/>"#, r#"name="Port" descr="ميناء" title="Map"><a:extLst><a:ext uri="{C183D7F6-B498-43B3-948B-1728B52AA6E4}"><adec:decorative xmlns:adec="http://schemas.microsoft.com/office/drawing/2017/decorative" val="1"/></a:ext></a:extLst></p:cNvPr>"#);
    for deck in [input.import_apart(), input.import()] {
        let saved = Package::read(&write_pptx_bytes(&deck).unwrap());
        for value in [
            r#"name="Port""#,
            r#"descr="ميناء""#,
            r#"title="Map""#,
            "adec:decorative",
        ] {
            assert!(saved.text(path).contains(value), "lost {value}");
        }
    }
}

fn describe(deck: &mut DeckSession, index: usize, ids: &[u64], name: &str) {
    let mut info = deck.slides()[index].object_info(ids).unwrap();
    info.name = Some(name.into());
    info.description = "ميناء & <boats>\n\"West\"".into();
    info.decorative = true;
    deck.set_object_info(index, ids, info).unwrap();
}

fn check(deck: &DeckSession, index: usize, ids: &[u64], name: &str) {
    let info = deck.slides()[index].object_info(ids).unwrap();
    assert_eq!(info.name.as_deref(), Some(name));
    assert_eq!(info.description, "ميناء & <boats>\n\"West\"");
    assert!(info.decorative);
}

#[test]
fn shapes_tables_and_pictures_use_the_same_fields_on_both_save_paths() {
    let input = Package::plain();
    for mut deck in [input.import(), input.import_apart()] {
        for (index, name) in ["Table <1>", "Photo & boats", "مخطط"].iter().enumerate() {
            let id = deck.slides()[index].elements.last().unwrap().id;
            describe(&mut deck, index, &[id], name);
        }
        let saved = Package::read(&write_pptx_bytes(&deck).unwrap());
        for reopened in [saved.import(), saved.import_apart()] {
            for (index, name) in ["Table <1>", "Photo & boats", "مخطط"].iter().enumerate() {
                let id = reopened.slides()[index].elements.last().unwrap().id;
                check(&reopened, index, &[id], name);
            }
        }
    }
}

#[test]
fn nested_groups_and_connectors_keep_their_own_descriptions() {
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let [a, b, c] = [50., 200., 350.].map(|x| {
        deck.add_element(
            0,
            shara2e7_core::Box2::new(x, 50., 60., 60.),
            ElementKind::Shape {
                shape: ShapeKind::Rect,
                fill: Some([10, 20, 30, 255]),
                stroke: None,
                paragraphs: vec![],
            },
        )
        .unwrap()
    });
    let line = deck.connect(0, a, b, Route::Straight, false).unwrap();
    describe(&mut deck, 0, &[line], "Link");
    describe(&mut deck, 0, &[a], "Start");
    deck.group_elements(0, &[a, b]).unwrap();
    describe(&mut deck, 0, &[a, b], "Inner");
    deck.group_elements(0, &[a, b, c]).unwrap();
    describe(&mut deck, 0, &[a, b, c], "Outer");
    let mut opened = Package::read(&write_pptx_bytes(&deck).unwrap()).import();
    let ids: Vec<_> = opened.slides()[0].elements.iter().map(|el| el.id).collect();
    check(&opened, 0, &ids[..3], "Outer");
    check(&opened, 0, &ids[..2], "Inner");
    check(&opened, 0, &ids[..1], "Start");
    check(&opened, 0, &ids[3..], "Link");
    describe(&mut opened, 0, &ids[..2], "داخل");
    assert!(opened.undo());
    check(&opened, 0, &ids[..2], "Inner");
    assert!(opened.redo());
    let mut saved = Package::read(&write_pptx_bytes(&opened).unwrap()).import();
    let ids: Vec<_> = saved.slides()[0].elements.iter().map(|el| el.id).collect();
    check(&saved, 0, &ids[..2], "داخل");
    check(&saved, 0, &ids[..3], "Outer");
    let copy = saved.duplicate_elements(0, &ids[..3]).unwrap();
    check(&saved, 0, &copy, "Outer");
    describe(&mut saved, 0, &copy, "Copy");
    check(&saved, 0, &ids[..3], "Outer");
    let clip = saved.copy_elements(0, &copy).unwrap();
    let mut target = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let Arrived::Objects(pasted) = target.paste(0, &clip.html, Design::Keep).unwrap() else {
        panic!("objects expected")
    };
    check(&target, 0, &pasted, "Copy");
    check(&target, 0, &pasted[..2], "داخل");
    saved.ungroup_elements(0, &ids[..3]).unwrap();
    check(&saved, 0, &ids[..2], "داخل");
    assert!(saved.slides()[0].object_info(&ids[..3]).is_none());
}

#[test]
fn editing_preserves_unknown_extensions_title_hidden_and_shape_id() {
    let path = "ppt/slides/slide3.xml";
    let input=Package::plain().swap(path,r#"name="Shape 2"/>"#,r#"name="Start" hidden="1" title="Old"><a:extLst><a:ext uri="keep"><x:custom xmlns:x="urn:test"/></a:ext></a:extLst></p:cNvPr>"#);
    let mut deck = input.import();
    let id = deck.slides()[2].elements[0].id;
    describe(&mut deck, 2, &[id], "End");
    let saved = Package::read(&write_pptx_bytes(&deck).unwrap());
    for value in [
        r#"id="2""#,
        r#"title="Old""#,
        r#"hidden="1""#,
        "x:custom",
        "adec:decorative",
    ] {
        assert!(saved.text(path).contains(value), "lost {value}");
    }
    let mut reopened = saved.import();
    let id = reopened.slides()[2].elements[0].id;
    check(&reopened, 2, &[id], "End");
    let mut info = reopened.slides()[2].object_info(&[id]).unwrap();
    info.decorative = false;
    info.description.clear();
    reopened.set_object_info(2, &[id], info).unwrap();
    let xml = Package::read(&write_pptx_bytes(&reopened).unwrap());
    assert!(xml.text(path).contains("x:custom"));
    let again = xml.import();
    let info = again.slides()[2]
        .object_info(&[again.slides()[2].elements[0].id])
        .unwrap();
    assert!(!info.decorative && info.description.is_empty());
}

#[test]
fn invalid_and_unchanged_edits_do_not_create_history() {
    let mut deck = Package::plain().import();
    let id = deck.slides()[2].elements[0].id;
    let mut info = deck.slides()[2].object_info(&[id]).unwrap();
    deck.set_object_info(2, &[id], info.clone()).unwrap();
    info.name = Some("sample private name".into());
    info.description = "sample private description".into();
    assert!(!format!("{info:?}").contains("sample private"));
    info.description = "x".repeat(MAX_ALT_TEXT_BYTES + 1);
    assert!(deck.set_object_info(2, &[id], info).is_err());
    assert!(!deck.can_undo());
}

#[test]
fn a_large_diagram_counts_its_description_only_once() {
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let ids: Vec<_> = (0..40)
        .map(|i| {
            deck.add_element(
                0,
                shara2e7_core::Box2::new(10. + 15. * i as f32, 20., 12., 12.),
                ElementKind::Shape {
                    shape: ShapeKind::Rect,
                    fill: Some([10, 20, 30, 255]),
                    stroke: None,
                    paragraphs: vec![],
                },
            )
            .unwrap()
        })
        .collect();
    deck.group_elements(0, &ids).unwrap();
    let mut info = deck.slides()[0].object_info(&ids).unwrap();
    info.description = "x".repeat(MAX_ALT_TEXT_BYTES);
    deck.set_object_info(0, &ids, info).unwrap();
    let saved = Package::read(&write_pptx_bytes(&deck).unwrap()).import();
    let ids: Vec<_> = saved.slides()[0].elements.iter().map(|el| el.id).collect();
    assert_eq!(
        saved.slides()[0]
            .object_info(&ids)
            .unwrap()
            .description
            .len(),
        MAX_ALT_TEXT_BYTES
    );
}
