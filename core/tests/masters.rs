// SPDX-License-Identifier: MPL-2.0
use shara2e7_core::{
    edit::{DeckSession, DesignEdit, DesignObject, SlideAspect},
    write::{write_odp_bytes, write_pptx_bytes},
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;

fn session() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn object(kind: &str) -> DesignObject {
    DesignObject {
        id: 0,
        kind: kind.into(),
        name: "عنوان & title".into(),
        bounds: [50., 60., 300., 80.],
        color: "195A93".into(),
        points: 28,
        rtl: false,
    }
}

#[test]
fn moving_a_placeholder_reflows_dependents_and_mirror_is_one_step() {
    let mut s = session();
    let layout = s.designs().unwrap()[1].path.clone();
    s.edit_design(&layout, DesignEdit::Put(object("title")))
        .unwrap();
    let page = s.add_from_layout(0, 0, false).unwrap();
    let mut title = s.designs().unwrap()[1].objects[0].clone();
    title.bounds[0] = 120.;
    s.edit_design(&layout, DesignEdit::Put(title)).unwrap();
    assert!((s.slides()[page].elements[0].bounds.x - 120.).abs() < 0.1);
    let rtl = s
        .edit_design(&layout, DesignEdit::Mirror("العربية".into()))
        .unwrap();
    let designs = s.designs().unwrap();
    let mirrored = &designs.iter().find(|d| d.path == rtl).unwrap().objects[0];
    assert!(mirrored.rtl);
    assert!((mirrored.bounds[0] - (s.width() - 420.)).abs() < 0.1);
    assert!(s.undo());
    assert_eq!(s.designs().unwrap().len(), 2);
    assert!(s.redo());
    assert_eq!(s.designs().unwrap().len(), 3);
    assert!(s.edit_design(&layout, DesignEdit::Delete).is_err());
    s.edit_design(&rtl, DesignEdit::Delete).unwrap();
    assert!(s.undo());
    assert_eq!(s.designs().unwrap().len(), 3);
}

#[test]
fn designs_survive_both_packages() {
    let mut s = session();
    let initial = s.designs().unwrap()[0].path.clone();
    let master = s
        .edit_design(&initial, DesignEdit::AddMaster("Brand".into()))
        .unwrap();
    s.edit_design(&master, DesignEdit::Put(object("rect")))
        .unwrap();
    s.edit_design(&master, DesignEdit::Background("EEF4FF".into()))
        .unwrap();
    let layout = s
        .edit_design(&master, DesignEdit::AddLayout("Comparison".into()))
        .unwrap();
    s.edit_design(&layout, DesignEdit::Put(object("comparison")))
        .unwrap();
    s.edit_design(&layout, DesignEdit::Apply(0)).unwrap();
    assert!(s.edit_design(&master, DesignEdit::Delete).is_err());
    for bytes in [
        write_pptx_bytes(&s).unwrap(),
        write_odp_bytes(&s, None).unwrap(),
    ] {
        let deck = shara2e7_core::open(&bytes).unwrap();
        let (opened, flat) =
            DeckSession::import(&deck, |_| anyhow::bail!("unexpected flatten")).unwrap();
        assert!(!flat);
        let all = opened.designs().unwrap();
        let brand = all.iter().find(|d| d.master && d.name == "Brand").unwrap();
        assert_eq!(brand.objects[0].kind, "rect");
        assert_eq!(brand.background, "EEF4FF");
        let comparison = all.iter().find(|d| d.name == "Comparison").unwrap();
        assert_eq!(comparison.objects.len(), 4);
    }
}

#[test]
fn applied_layout_keeps_rtl_title_when_the_design_moves() {
    use shara2e7_core::edit::{ElementKind, SlideLayoutKind, TextParagraph};
    let mut s = session();
    s.apply_layout(&[0], SlideLayoutKind::TitleOnly, true)
        .unwrap();
    let title = s.slides()[0].elements[0].id;
    s.set_shape_paragraphs(0, title, vec![TextParagraph::plain("تقرير", 28., true)])
        .unwrap();
    let layout = s.designs().unwrap()[1].path.clone();
    s.edit_design(&layout, DesignEdit::Put(object("title")))
        .unwrap();
    s.apply_from_layout(&[0], 0, false).unwrap();
    let mut slot = s.designs().unwrap()[1].objects[0].clone();
    slot.bounds[0] = 135.;
    s.edit_design(&layout, DesignEdit::Put(slot)).unwrap();
    let element = s.slides()[0].element(title).unwrap();
    assert!((element.bounds.x - 135.).abs() < 0.1);
    let ElementKind::Shape { paragraphs, .. } = &element.kind else {
        panic!("missing title")
    };
    assert_eq!(paragraphs[0].plain_text(), "تقرير");
    assert!(paragraphs[0].rtl);
    assert!(s.undo());
    assert!((s.slides()[0].element(title).unwrap().bounds.x - 50.).abs() < 0.1);
}
