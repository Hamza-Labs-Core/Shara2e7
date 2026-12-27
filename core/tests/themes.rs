// SPDX-License-Identifier: MPL-2.0
use shara2e7_core::{
    edit::{DeckSession, ElementKind, SlideAspect, TextAlign, themes::TEMPLATES},
    open,
    write::{write_odp_bytes, write_pptx_bytes},
};
#[allow(dead_code)]
#[path = "common/package.rs"]
mod package;
use package::Package;

fn read(data: &[u8]) -> DeckSession {
    let deck = open(data).unwrap();
    DeckSession::import(&deck, |_| panic!("unexpected bitmap"))
        .unwrap()
        .0
}

#[test]
fn templates_start_clean_and_mirror_reading_order() {
    package::fonts();
    let mut palettes = std::collections::HashSet::new();
    for i in 0..TEMPLATES.len() {
        for rtl in [false, true] {
            let s = DeckSession::from_template(SlideAspect::Widescreen16x9, i, rtl).unwrap();
            assert!(!s.can_undo() && !s.is_dirty());
            assert_eq!(s.slide_count(), 3);
            palettes.insert(s.theme_colors(0));
            let columns = &s.slides()[1].elements;
            assert_eq!(columns[1].bounds.x > columns[2].bounds.x, rtl);
            for el in s.slides().iter().flat_map(|p| &p.elements) {
                let ElementKind::Shape { paragraphs, .. } = &el.kind else {
                    panic!("editable text expected")
                };
                let line = &paragraphs[0];
                assert_eq!(line.rtl, rtl);
                assert_eq!(
                    line.align,
                    if rtl {
                        TextAlign::Right
                    } else {
                        TextAlign::Left
                    }
                );
                assert_eq!(
                    line.plain_text()
                        .chars()
                        .any(|c| ('\u{600}'..='\u{6ff}').contains(&c)),
                    rtl
                );
            }
        }
    }
    assert_eq!(palettes.len(), 6);
}

#[test]
fn colors_and_each_script_survive_history_and_save() {
    package::fonts();
    let mut s = DeckSession::from_template(SlideAspect::Standard4x3, 0, true).unwrap();
    let before = s.theme_colors(0);
    s.apply_theme(3).unwrap();
    let after = s.theme_colors(0);
    assert_ne!(after, before);
    assert!(s.undo());
    assert_eq!(s.theme_colors(0), before);
    assert!(s.redo());
    assert_eq!(s.theme_colors(0), after);
    for (slot, name) in ["River & Sea", "Noto Naskh Arabic", "Valley", "Alexandria"]
        .iter()
        .enumerate()
    {
        s.set_theme_font(slot, name).unwrap();
    }
    let bytes = write_pptx_bytes(&s).unwrap();
    let package = Package::read(&bytes);
    let theme = package.text("ppt/theme/theme1.xml");
    assert!(theme.contains("River &amp; Sea"));
    for name in [
        "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5",
        "accent6", "hlink", "folHlink",
    ] {
        assert!(theme.contains(&format!("<a:{name}>")));
    }
    let slide = package.text("ppt/slides/slide1.xml");
    for name in ["+mj-lt", "+mj-cs", "+mn-lt", "+mn-cs"] {
        assert!(slide.contains(name), "{name}");
    }
    let again = read(&bytes);
    assert_eq!(again.theme_fonts(), s.theme_fonts());
    let odp = write_odp_bytes(&again, None).unwrap();
    let reopened = read(&odp);
    assert_eq!(reopened.theme_fonts(), s.theme_fonts());
    assert_eq!(reopened.theme_colors(0), after);
    assert_eq!(reopened.slides()[0].background, s.slides()[0].background);
}

#[test]
fn one_font_edit_keeps_the_other_slots_and_palette() {
    package::fonts();
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let palette = s.theme_colors(0);
    let mut fonts = s.theme_fonts();
    s.set_theme_font(1, "Noto Naskh Arabic").unwrap();
    fonts[1] = "Noto Naskh Arabic".into();
    let bytes = write_pptx_bytes(&s).unwrap();
    let reopened = read(&bytes);
    assert_eq!(reopened.theme_fonts(), fonts);
    assert_eq!(reopened.theme_colors(0), palette);
    assert!(s.undo());
    assert!(s.theme_fonts().iter().all(String::is_empty));
    assert!(s.redo());
    assert_eq!(s.theme_fonts(), fonts);
}

#[test]
fn invalid_choices_are_atomic() {
    package::fonts();
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    assert!(s.apply_theme(TEMPLATES.len()).is_err());
    assert!(s.set_theme_font(4, "Test").is_err());
    assert!(s.set_theme_font(0, " ").is_err());
    assert!(!s.can_undo());
}

#[test]
fn theme_and_master_changes_share_history_and_keep_slide_identity() {
    use shara2e7_core::edit::DesignEdit;
    package::fonts();
    let mut s = DeckSession::from_template(SlideAspect::Widescreen16x9, 0, false).unwrap();
    let layout = s.designs().unwrap()[1].path.clone();
    let original = s.theme_colors(0);
    let ids = |deck: &DeckSession| {
        deck.slides()
            .iter()
            .map(|slide| slide.id)
            .collect::<Vec<_>>()
    };
    let before = ids(&s);
    s.edit_design(&layout, DesignEdit::Mirror("العربية".into()))
        .unwrap();
    let count = s.designs().unwrap().len();
    s.apply_theme(2).unwrap();
    assert_eq!(ids(&s), before);
    assert_eq!(s.designs().unwrap().len(), count);
    assert_ne!(s.theme_colors(0), original);
    assert!(s.undo());
    assert_eq!(s.theme_colors(0), original);
    assert_eq!(s.designs().unwrap().len(), count);
    assert!(s.undo());
    assert_eq!(s.designs().unwrap().len(), count - 1);
    assert!(s.redo() && s.redo());
    let reopened = read(&write_pptx_bytes(&s).unwrap());
    assert_eq!(reopened.designs().unwrap().len(), count);
    assert_eq!(reopened.theme_colors(0), s.theme_colors(0));
}

#[test]
fn default_slides_end_after_common_slide_data() {
    package::fonts();
    for deck in [
        DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap(),
        DeckSession::from_template(SlideAspect::Widescreen16x9, 0, true).unwrap(),
    ] {
        let package = Package::read(&write_pptx_bytes(&deck).unwrap());
        for index in 1..=deck.slide_count() {
            let xml = package.text(&format!("ppt/slides/slide{index}.xml"));
            assert!(xml.ends_with("</p:cSld></p:sld>"), "slide {index}");
        }
    }
}
