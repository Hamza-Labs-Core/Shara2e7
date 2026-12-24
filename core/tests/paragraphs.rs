// SPDX-License-Identifier: MPL-2.0
//! The space between the lines of a paragraph and around it, and its indents:
//! they are read, changed, drawn and saved, and the rest of it stays.
use samples::{Page, Parts, deck, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{
        DeckSession, ElementKind, Mark, SlideAspect, Space, Spacing, TextParagraph, Typed, toggle,
        type_text,
    },
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const SLIDE: &str = "ppt/slides/slide1.xml";

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn line(props: &str, text: &str) -> String {
    format!(r#"<a:p>{props}<a:r><a:rPr lang="en-US" sz="1800"/><a:t>{text}</a:t></a:r></a:p>"#)
}

/// A presentation of PowerPoint with these lines in a shape.
fn file(lines: &str) -> Parts {
    let page = Page {
        name: "paragraphs",
        objects: shape(2, [60, 60, 600, 400], "", lines),
        ..Default::default()
    };
    deck(&write_pptx_bytes(&blank()).unwrap(), &[page])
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

fn lines(s: &DeckSession) -> Vec<TextParagraph> {
    match &s.slides()[0].elements[0].kind {
        ElementKind::Shape { paragraphs, .. } => paragraphs.clone(),
        other => panic!("{other:?}"),
    }
}

fn edit(s: &mut DeckSession, change: impl FnOnce(&mut Vec<TextParagraph>)) {
    let mut now = lines(s);
    change(&mut now);
    let id = s.slides()[0].elements[0].id;
    s.set_shape_paragraphs(0, id, now).unwrap();
}

fn blank_with(lines: Vec<TextParagraph>) -> DeckSession {
    let mut s = blank();
    let kind = ElementKind::Shape {
        shape: shara2e7_core::edit::ShapeKind::TextBox,
        fill: None,
        stroke: None,
        paragraphs: lines,
    };
    let frame = shara2e7_core::Box2::new(60., 60., 600., 400.);
    s.add_element(0, frame, kind).unwrap();
    s
}

/// The spaces and the indents of the lines.
fn seen(s: &DeckSession) -> Vec<(Spacing, (i32, i32))> {
    let of = |line: &TextParagraph| (line.space, line.list.place());
    lines(s).iter().map(of).collect()
}

const WIDE: Spacing = Spacing {
    lines: Space::Percent(150_000),
    before: Space::Points(600),
    after: Space::Points(1250),
};

#[test]
fn what_is_set_comes_back_from_both_ways_of_saving() {
    let mut s = read(&file(&line("", "One").repeat(3)));
    assert_eq!(seen(&s), [(Spacing::default(), (0, 0)); 3]);
    edit(&mut s, |lines| {
        lines[0].space = WIDE;
        lines[1].space.lines = Space::Points(2400);
        lines[1].space.after = Space::Percent(20_000);
        lines[1].list.indent(720_000);
        lines[2].list.indent_first(-360_000);
    });
    let was = seen(&s);
    assert_eq!(was[1].1, (720_000, 0));
    // The rest makes room for a first line that hangs out.
    assert_eq!(was[2].1, (360_000, -360_000));
    let kept = save("paragraphs-kept.pptx", &s);
    assert_eq!(seen(&read(&kept)), was);
    let made = save("paragraphs-new.pptx", &blank_with(lines(&s)));
    assert_eq!(seen(&read(&made)), was);
    for xml in [text(&kept, SLIDE), text(&made, SLIDE)] {
        assert!(xml.contains(
            r#"<a:lnSpc><a:spcPct val="150000"/></a:lnSpc><a:spcBef><a:spcPts val="600"/></a:spcBef><a:spcAft><a:spcPts val="1250"/></a:spcAft>"#
        ), "{xml}");
        assert!(xml.contains(r#"marL="360000" indent="-360000""#), "{xml}");
    }
}

#[test]
fn only_what_changes_is_written() {
    let props = r#"<a:pPr marL="342900" indent="-342900" fontAlgn="ctr"><a:spcBef><a:spcPct val="20000"/></a:spcBef><a:buClr><a:srgbClr val="C00000"/></a:buClr><a:buChar char="-"/><a:tabLst><a:tab pos="914400" algn="l"/></a:tabLst></a:pPr>"#;
    let parts = file(&line(props, "One"));
    let mut s = read(&parts);
    edit(&mut s, |lines| lines[0].space.after = Space::Points(300));
    let xml = text(&save("paragraphs-after.pptx", &s), SLIDE);
    let after = r#"</a:spcBef><a:spcAft><a:spcPts val="300"/></a:spcAft>"#;
    assert!(xml.contains(&props.replace("</a:spcBef>", after)), "{xml}");
    // Taken back, the file is as it was.
    s.undo();
    assert_eq!(
        text(&save("paragraphs-undone.pptx", &s), SLIDE),
        text(&parts, SLIDE)
    );
}

#[test]
fn an_indent_from_right_to_left_counts_from_the_right() {
    let props = r#"<a:pPr marL="0" marR="457200" indent="0" algn="r" rtl="1"/>"#;
    let mut s = read(&file(&line(props, "ميناء")));
    assert_eq!(seen(&s)[0].1, (457_200, 0));
    edit(&mut s, |lines| lines[0].list.indent(900_000));
    let saved = save("paragraphs-rtl.pptx", &s);
    let again = read(&saved);
    assert_eq!(seen(&again)[0].1, (900_000, 0));
    let xml = text(&saved, SLIDE);
    assert!(
        xml.contains(r#"marL="900000" marR="0" indent="0""#),
        "{xml}"
    );
}

#[test]
fn a_new_line_and_a_list_keep_the_spaces() {
    let mut first = TextParagraph::plain("One", 18., false);
    first.space = WIDE;
    let typed = Typed {
        gone: 3..3,
        new: "\nTwo",
    };
    let mut both = type_text(&[first], &typed, None).unwrap();
    assert!(both.iter().all(|line| line.space == WIDE));
    toggle(&mut both, Mark::Sign('•'));
    assert!(both.iter().all(|line| line.space == WIDE));
    let again = TextParagraph::reconcile(&both, "One\nTwo\nThree", 18., false).unwrap();
    assert!(again.len() == 3 && again.iter().all(|line| line.space == WIDE));
}

/// Where the slide shows the second of two lines, with a change to the first.
fn second(change: impl Fn(&mut TextParagraph)) -> (f32, f32) {
    let mut lines = ["I", "I"].map(|text| TextParagraph::plain(text, 18., false));
    change(&mut lines[0]);
    let slide = blank_with(lines.to_vec()).to_deck().unwrap().slide(0);
    let texts: Vec<_> = lines.iter().map(TextParagraph::plain_text).collect();
    let text = slide.unwrap().written(&texts).unwrap();
    (text.caret(0).x, text.caret(2).y)
}

#[test]
fn the_slide_shows_the_spaces() {
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let (side, usual) = second(|_| {});
    // 30 points are 40 pixels.
    let (_, after) = second(|line| line.space.after = Space::Points(3000));
    assert!(near(after - usual, 40.), "{usual} {after}");
    let (_, double) = second(|line| line.space.lines = Space::Percent(200_000));
    assert!(double > usual + 15., "{usual} {double}");
    // 2 cm of 96 pixels to an inch.
    let (moved, _) = second(|line| line.list.indent(720_000));
    assert!(near(moved - side, 720_000. / 9525.), "{side} {moved}");
}

#[test]
fn an_indent_that_stays_follows_the_layout() {
    let mut parts = file(&line("", "One"));
    // A box that is no title or list gets its look from here.
    let name = "ppt/slideMasters/slideMaster1.xml";
    let style = r#"<p:otherStyle><a:lvl1pPr marL="228600" indent="-228600"/></p:otherStyle>"#;
    let master = text(&parts, name);
    assert!(master.contains("<p:otherStyle/>"));
    let master = master.replace("<p:otherStyle/>", style);
    parts.insert(name.into(), master.into_bytes());
    let mut s = read(&parts);
    assert_eq!(seen(&s)[0].1, (228_600, -228_600));
    edit(&mut s, |lines| lines[0].list.indent_first(0));
    let saved = save("paragraphs-one-indent.pptx", &s);
    let xml = text(&saved, SLIDE);
    assert!(
        xml.contains(r#"indent="0""#) && !xml.contains("marL="),
        "{xml}"
    );
    assert_eq!(seen(&read(&saved))[0].1, (228_600, 0));
}

#[test]
fn a_line_that_turns_around_keeps_its_indent() {
    use shara2e7_core::edit::TextAlign;
    let right = r#"<a:pPr marL="0" marR="457200" indent="0" algn="r" rtl="1"/>"#;
    let left = r#"<a:pPr marL="457200" marR="90000" indent="0" algn="l"/>"#;
    for (name, props, rtl) in [("left", right, false), ("right", left, true)] {
        let mut s = read(&file(&line(props, "I")));
        assert_eq!(seen(&s)[0].1, (457_200, 0), "{name}");
        edit(&mut s, |lines| {
            lines[0].rtl = rtl;
            lines[0].align = if rtl {
                TextAlign::Right
            } else {
                TextAlign::Left
            };
        });
        let again = read(&save(&format!("paragraphs-turned-{name}.pptx"), &s));
        assert_eq!(lines(&again)[0].rtl, rtl);
        assert_eq!(seen(&again)[0].1, (457_200, 0), "{name}");
    }
}

/// One line as the slide shows it.
fn written(line: TextParagraph) -> shara2e7_core::writing::Written {
    let texts = [line.plain_text()];
    let slide = blank_with(vec![line]).to_deck().unwrap().slide(0);
    slide.unwrap().written(&texts).unwrap()
}

#[test]
fn a_first_line_that_hangs_out_has_the_whole_width() {
    let near = |a: f32, b: f32| (a - b).abs() < 0.5;
    let step = 360_000. / 9525.;
    for (word, rtl) in [("I ", false), ("ا ", true)] {
        let plain = TextParagraph::plain(word.repeat(200), 18., rtl);
        let mut hanging = plain.clone();
        hanging.list.indent_first(-360_000);
        let all = [plain, hanging].map(written);
        let turn = |text: &shara2e7_core::writing::Written| {
            let mut places = text.text().char_indices().map(|(at, _)| at);
            let top = text.caret(0).y;
            places.find(|at| text.caret(*at).y > top + 5.).unwrap()
        };
        let [plain, hanging] = &all;
        let next = turn(hanging);
        assert_eq!(turn(plain), next, "{word}");
        assert!(near(plain.caret(0).x, hanging.caret(0).x), "{word}");
        let further = if rtl { -step } else { step };
        // Past the start of the line, where a caret can be on either one.
        let word = word.len();
        let (was, now) = (plain.caret(next + word).x, hanging.caret(next + word).x);
        assert!(near(now - was, further), "{was} {now}");
    }
}

#[test]
fn an_empty_line_has_its_caret_at_the_first_indent() {
    for rtl in [false, true] {
        let x = |first: i32| {
            let mut line = TextParagraph::plain("", 18., rtl);
            line.list.indent_first(first);
            written(line).caret(0).x
        };
        let moved = x(360_000) - x(0);
        let step = if rtl { -1. } else { 1. } * 360_000. / 9525.;
        assert!((moved - step).abs() < 0.5, "{moved}");
    }
}
