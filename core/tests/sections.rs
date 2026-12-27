// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! Sections of a presentation keep their names and their slides.
use samples::{Page, Parts, deck, line, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{DeckSession, Design, SlideAspect, SlideLayoutKind},
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const MAIN: &str = "ppt/presentation.xml";
const NAMES: [&str; 4] = ["المقدمة", "Tides", "Empty", "Harbor"];

/// Six slides, numbers 301 to 306: two in the first section, three in the
/// second, none in the third and one in the last.
fn file() -> Parts {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let pages: Vec<Page> = ["1", "2", "3", "4", "5", "6"]
        .into_iter()
        .map(|name| Page {
            name,
            objects: shape(2, [60, 60, 200, 80], "", &line(name)),
            ..Default::default()
        })
        .collect();
    let mut parts = deck(&write_pptx_bytes(&blank).unwrap(), &pages);
    let slides = [&[301, 302][..], &[303, 304, 305], &[], &[306]];
    let sections: String = NAMES
        .iter()
        .zip(slides)
        .enumerate()
        .map(|(i, (name, slides))| {
            let slides: String = slides
                .iter()
                .map(|id| format!(r#"<p14:sldId id="{id}"/>"#))
                .collect();
            format!(r#"<p14:section name="{name}" id="{{11111111-2222-3333-4444-00000000000{i}}}"><p14:sldIdLst>{slides}</p14:sldIdLst></p14:section>"#)
        })
        .collect();
    let xml = text(&parts, MAIN);
    let start = xml.find("<p14:section ").unwrap();
    let end = xml.find("</p14:sectionLst>").unwrap();
    let xml = format!("{}{sections}{}", &xml[..start], &xml[end..]);
    parts.insert(MAIN.into(), xml.into());
    parts
}

fn read(parts: &Parts) -> DeckSession {
    let deck = open(&zip_up(parts)).unwrap();
    let (s, _) = DeckSession::import(&deck, |_| panic!("a slide became a picture")).unwrap();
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

fn numbers(xml: &str, tag: &str) -> Vec<u32> {
    let start = format!("<{tag} id=\"");
    xml.split(&start)
        .skip(1)
        .map(|rest| rest.split('"').next().unwrap().parse().unwrap())
        .collect()
}

/// The slides of each section. Every slide is in one of them, in order, and
/// the sections have their names and ids.
fn sections(parts: &Parts) -> Vec<Vec<u32>> {
    let xml = text(parts, MAIN);
    assert_eq!(
        numbers(&xml, "p:sldId"),
        numbers(&xml, "p14:sldId"),
        "{xml}"
    );
    let all: Vec<&str> = xml.split("<p14:section ").skip(1).collect();
    assert_eq!(all.len(), NAMES.len());
    for (i, (section, name)) in all.iter().zip(NAMES).enumerate() {
        let start = format!(r#"name="{name}" id="{{11111111-2222-3333-4444-00000000000{i}}}">"#);
        assert!(section.starts_with(&start), "{section}");
    }
    all.into_iter()
        .map(|section| numbers(section, "p14:sldId"))
        .collect()
}

#[test]
fn an_edit_or_a_new_order_inside_a_section_changes_no_section() {
    let parts = file();
    let mut s = read(&parts);
    assert_eq!(save("sections-same.pptx", &s), parts);
    let id = s.slides()[0].elements[0].id;
    s.move_element(0, id, 10., 10.).unwrap();
    assert_eq!(save("sections-edited.pptx", &s)[MAIN], parts[MAIN]);
    s.move_slide(4, 2).unwrap();
    let saved = save("sections-order.pptx", &s);
    let expected = [&[301, 302][..], &[305, 303, 304], &[], &[306]];
    assert_eq!(sections(&saved), expected);
    assert!(s.losses().is_empty());
}

#[test]
fn a_moved_slide_belongs_to_the_section_it_is_in() {
    let mut s = read(&file());
    // The first slide goes between those of the second section.
    s.move_slide(0, 2).unwrap();
    let saved = save("sections-moved.pptx", &s);
    let expected = [&[302][..], &[303, 301, 304, 305], &[], &[306]];
    assert_eq!(sections(&saved), expected);
    // The last one goes to the very front.
    s.move_slide(5, 0).unwrap();
    let saved = save("sections-front.pptx", &s);
    let expected = [&[306, 302][..], &[303, 301, 304, 305], &[], &[]];
    assert_eq!(sections(&saved), expected);
}

#[test]
fn slides_nobody_moved_keep_their_section() {
    // The last slide of the second section goes behind the only one of the last.
    let mut s = read(&file());
    s.move_slide(4, 5).unwrap();
    let saved = save("sections-past-one.pptx", &s);
    let expected = [&[301, 302][..], &[303, 304], &[], &[306, 305]];
    assert_eq!(sections(&saved), expected);
    // Moved back, it is in its own section again.
    s.move_slide(5, 4).unwrap();
    assert_eq!(save("sections-back.pptx", &s), file());

    // Undone and done again, it is the same slide that was moved.
    let mut s = read(&file());
    s.move_slide(4, 5).unwrap();
    s.undo();
    assert_eq!(save("sections-undo.pptx", &s), file());
    s.redo();
    assert_eq!(sections(&save("sections-redo.pptx", &s)), expected);

    // Two slides change places over a border: it matters which one moved.
    for (from, to, expected) in [
        (1, 2, [&[301][..], &[303, 302, 304, 305], &[], &[306]]),
        (2, 1, [&[301, 303, 302][..], &[304, 305], &[], &[306]]),
    ] {
        let mut s = read(&file());
        s.move_slide(from, to).unwrap();
        let saved = save(&format!("sections-swap-{from}.pptx"), &s);
        assert_eq!(sections(&saved), expected);
    }

    // Several at once, as with the keyboard.
    let mut s = read(&file());
    s.shift_slides(&[3, 4], false).unwrap();
    let saved = save("sections-shifted.pptx", &s);
    let expected = [&[301, 302][..], &[303], &[], &[306, 304, 305]];
    assert_eq!(sections(&saved), expected);
}

#[test]
fn a_slide_in_two_sections_or_in_none_is_in_one_afterwards() {
    let mut parts = file();
    let xml = text(&parts, MAIN);
    // 302 is also in the second section, and 304 in none.
    let odd = xml.replace(
        r#"<p14:sldId id="303"/><p14:sldId id="304"/>"#,
        r#"<p14:sldId id="302"/><p14:sldId id="303"/>"#,
    );
    assert_ne!(xml, odd);
    parts.insert(MAIN.into(), odd.into());
    let mut s = read(&parts);
    assert_eq!(unzip(&write_pptx_bytes(&s).unwrap()), parts);
    s.move_slide(5, 0).unwrap();
    let saved = save("sections-odd.pptx", &s);
    let expected = [&[306, 301, 302][..], &[303, 304, 305], &[], &[]];
    assert_eq!(sections(&saved), expected);
}

#[test]
fn new_and_copied_slides_join_the_section_before_them() {
    let mut s = read(&file());
    s.duplicate_slide(5).unwrap();
    s.add_slide(Some(4), SlideLayoutKind::Blank, false).unwrap();
    let html = read(&file()).copy_slides(&[3]).unwrap().html;
    s.paste(1, &html, Design::Keep).unwrap();
    let all = sections(&save("sections-more.pptx", &s));
    let count: Vec<_> = all.iter().map(Vec::len).collect();
    assert_eq!(count, [3, 4, 0, 2]);
    assert_eq!(all[0][..2], [301, 302]);
    assert_eq!(all[1][..3], [303, 304, 305]);
    assert_eq!(all[3][0], 306);
    assert!(all.concat().iter().filter(|id| **id > 306).count() == 3);
    assert!(s.losses().is_empty());
}

#[test]
fn a_section_stays_when_its_slides_are_deleted() {
    let parts = file();
    let mut s = read(&parts);
    for _ in 0..3 {
        s.delete_slide(2).unwrap();
    }
    let saved = save("sections-emptied.pptx", &s);
    assert_eq!(sections(&saved), [&[301, 302][..], &[], &[], &[306]]);
    // The slides come back into their section.
    while s.undo() {}
    assert_eq!(save("sections-undone.pptx", &s), parts);
    let html = s.copy_slides(&[2]).unwrap().html;
    s.delete_slide(2).unwrap();
    s.paste(4, &html, Design::Keep).unwrap();
    let saved = save("sections-cut.pptx", &s);
    let expected = [&[301, 302][..], &[304, 305], &[], &[306, 303]];
    assert_eq!(sections(&saved), expected);
}

#[test]
fn a_section_without_a_list_does_not_stop_the_others() {
    let mut parts = file();
    let xml = text(&parts, MAIN);
    let bare = xml.replacen("<p14:sldIdLst></p14:sldIdLst>", "", 1);
    assert_ne!(xml, bare);
    parts.insert(MAIN.into(), bare.into());
    let mut s = read(&parts);
    // Nobody touched it, so it goes back with its fault, and is no sample for
    // the check of files.
    assert_eq!(unzip(&write_pptx_bytes(&s).unwrap()), parts);
    s.delete_slide(3).unwrap();
    s.duplicate_slide(4).unwrap();
    let xml = text(&save("sections-bare.pptx", &s), MAIN);
    assert_eq!(xml.matches("<p14:sldIdLst").count(), NAMES.len(), "{xml}");
    assert_eq!(
        numbers(&xml, "p:sldId"),
        numbers(&xml, "p14:sldId"),
        "{xml}"
    );
    assert!(!xml.contains(r#"id="304""#) && xml.contains(r#"name="Empty""#));
}

#[test]
fn edit_sections_as_units() {
    let mut s = read(&file());
    assert_eq!(
        s.sections().iter().map(|x| x.len).collect::<Vec<_>>(),
        [2, 3, 0, 1]
    );
    s.move_section(1, 0).unwrap();
    let out = save("sections-block.pptx", &s);
    assert_eq!(
        numbers(&text(&out, MAIN), "p14:sldId"),
        [303, 304, 305, 301, 302, 306]
    );
    assert!(s.undo());
    assert_eq!(save("sections-block-undo.pptx", &s), file());
    assert!(s.redo());
    s.rename_section(0, "Arabic & <sea>").unwrap();
    s.remove_section(2).unwrap();
    s.add_section(1, NAMES[0], "Start").unwrap();
    let saved = save("sections-split.pptx", &s);
    let reopened = read(&saved);
    assert_eq!(reopened.sections(), s.sections());
    assert_eq!(reopened.sections()[0].name, "Arabic & <sea>");
    assert_eq!(reopened.sections()[1].name, NAMES[0]);
    assert_eq!(reopened.slide_count(), 6);
}

#[test]
fn first_and_last_section_in_a_new_file() {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    s.duplicate_slide(0).unwrap();
    s.add_section(1, NAMES[0], "Start").unwrap();
    let mut reopened = read(&save("sections-new.pptx", &s));
    assert_eq!(reopened.sections(), s.sections());
    reopened.remove_section(0).unwrap();
    assert_eq!(reopened.sections()[0].len, 2);
    reopened.remove_section(0).unwrap();
    assert!(!text(&save("sections-none.pptx", &reopened), MAIN).contains("sectionLst"));
    assert!(reopened.undo());
    assert_eq!(reopened.sections().len(), 1);
}

#[test]
fn rename_alone_bypasses_the_slide_only_save_path() {
    let parts = file();
    let mut s = read(&parts);
    let baseline = s.slides().to_vec();
    s.rename_section(2, "أمواج & مدّ").unwrap();
    assert!(shara2e7_core::write::with_original_slides(&zip_up(&parts), &baseline, &s).is_none());
    let reopened = read(&save("sections-rename.pptx", &s));
    assert_eq!(reopened.sections()[2].name, "أمواج & مدّ");
    assert_eq!(reopened.sections()[2].len, 0);
    assert!(s.undo());
    assert!(!s.is_dirty());
}
