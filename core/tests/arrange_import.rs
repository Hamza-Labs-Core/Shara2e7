#![cfg(not(target_arch = "wasm32"))]
// SPDX-License-Identifier: MPL-2.0
//! Groups and copied slides in files that hold more than the editor keeps.
use shara2e7_core::{Box2, edit::*, open, write::write_pptx_bytes};

#[path = "common/package.rs"]
#[allow(dead_code)]
mod package;
use package::Package;

fn add(s: &mut DeckSession, shape: ShapeKind, x: f32) -> u64 {
    let kind = ElementKind::Shape {
        shape,
        fill: Some([200, 30, 40, 255]),
        stroke: Some(([10, 20, 30, 255], 2.)),
        paragraphs: vec![],
    };
    s.add_element(0, Box2::new(x, 50., 40., 40.), kind).unwrap()
}

fn rect(s: &mut DeckSession, x: f32) -> u64 {
    add(s, ShapeKind::Rect, x)
}

fn with_transition(kind: &str) -> Package {
    Package::plain().swap(
        "ppt/slides/slide1.xml",
        "</p:cSld></p:sld>",
        &format!("</p:cSld><p:transition><p:{kind}/></p:transition></p:sld>"),
    )
}

#[test]
fn a_plain_fade_goes_with_a_copied_slide() {
    let package = with_transition("fade");
    for source in [package.import(), package.import_apart()] {
        assert!(source.slides()[0].fade);
        let copied = source.copy_slides(&[0]).unwrap();
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        deck.paste(0, &copied.html, Design::Keep).unwrap();
        assert!(!deck.slides()[0].fade && deck.slides()[1].fade);
        assert!(deck.losses().is_empty());
        let saved = Package::read(&write_pptx_bytes(&deck).unwrap());
        assert!(
            saved
                .text("ppt/slides/slide2.xml")
                .contains(r#"<p:ph type="ctrTitle"/>"#)
        );
        let saved = saved.import();
        assert!(!saved.slides()[0].fade && saved.slides()[1].fade);
    }
}

#[test]
fn cut_and_pasted_slides_keep_their_losses() {
    let mut deck = with_transition("push").import_apart();
    let before = deck.losses();
    assert_eq!(before.len(), 1);
    let copied = deck.copy_slides(&[0]).unwrap();
    deck.delete_slides(&[0]).unwrap();
    assert!(deck.losses().is_empty());
    deck.paste(1, &copied.html, Design::Keep).unwrap();
    let after = deck.losses();
    assert_eq!(
        after.len(),
        1,
        "a save would drop the transition without a word"
    );
    assert_eq!(
        (after[0].kind, &after[0].slides),
        (before[0].kind, &vec![3])
    );
    deck.undo();
    assert!(deck.losses().is_empty());
}

#[test]
fn slides_pasted_into_another_presentation_say_what_they_lost() {
    let source = with_transition("push").import_apart();
    let copied = source.copy_slides(&[0, 1]).unwrap();
    // Its own slide 1 lost something too, and has the same number.
    let mut deck = with_transition("push").import_apart();
    deck.paste(2, &copied.html, Design::Keep).unwrap();
    deck.paste(2, &copied.html, Design::Keep).unwrap();
    let losses = deck.losses();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].slides, [1, 4, 6]);
    let mut blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let copied = blank.copy_slides(&[0]).unwrap();
    blank.paste(0, &copied.html, Design::Keep).unwrap();
    assert!(blank.losses().is_empty());
}

#[test]
fn groups_never_nest_deeper_than_a_file_can_hold() {
    let mut s = Package::plain().import();
    let mut ids = vec![rect(&mut s, 0.)];
    for i in 1..=12 {
        ids.push(rect(&mut s, i as f32 * 50.));
        if s.group_elements(0, &ids).is_err() {
            break;
        }
    }
    let deck = open(&write_pptx_bytes(&s).expect("saves")).unwrap();
    DeckSession::import(&deck, |_| panic!("the slide became a picture")).unwrap();
}

#[test]
fn an_empty_object_in_a_group_does_not_lock_the_presentation() {
    let mut s = Package::plain().import();
    let (a, b) = (rect(&mut s, 100.), rect(&mut s, 300.));
    s.group_elements(0, &[a, b]).unwrap();
    let package = Package::read(&write_pptx_bytes(&s).unwrap()).swap(
        "ppt/slides/slide1.xml",
        r#"<a:off x="952500" y="476250"/><a:ext cx="381000" cy="381000"/></a:xfrm>"#,
        r#"<a:off x="952500" y="476250"/><a:ext cx="381000" cy="0"/></a:xfrm>"#,
    );
    DeckSession::import(&package.open(), |_| Ok(package::png())).expect("opens for editing");
}

#[test]
fn a_line_in_a_group_stays_a_line() {
    let mut s = Package::plain().import();
    let (a, b) = (add(&mut s, ShapeKind::Line, 100.), rect(&mut s, 300.));
    s.group_elements(0, &[a, b]).unwrap();
    let deck = open(&write_pptx_bytes(&s).unwrap()).unwrap();
    let (again, _) = DeckSession::import(&deck, |_| panic!("the slide became a picture")).unwrap();
    let lines = again.slides()[0].elements.iter().filter(|el| {
        let kind = &el.kind;
        matches!(kind, ElementKind::Shape { shape, .. } if *shape == ShapeKind::Line)
            && el.groups.len() == 1
    });
    assert_eq!(lines.count(), 1);
}

#[test]
fn part_of_a_group_with_something_outside_means_the_whole_group() {
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let (a, b, c) = (rect(&mut s, 0.), rect(&mut s, 100.), rect(&mut s, 300.));
    s.group_elements(0, &[a, b]).unwrap();
    let x = |s: &DeckSession, id| s.slides()[0].element(id).unwrap().bounds.x;
    s.move_elements(0, &[a, c], 10., 0.).unwrap();
    assert_eq!((x(&s, a), x(&s, b), x(&s, c)), (10., 110., 310.));
    // Alone, the part moves on its own.
    s.move_elements(0, &[a], 5., 0.).unwrap();
    assert_eq!((x(&s, a), x(&s, b)), (15., 110.));
    s.delete_elements(0, &[a, c]).unwrap();
    assert!(s.slides()[0].elements.is_empty());
}
