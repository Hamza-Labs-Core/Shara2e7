// SPDX-License-Identifier: MPL-2.0
//! Lists: their signs, numbers and levels are read, changed, drawn and saved,
//! and what the editor does not know in them stays.
use samples::{Page, Parts, deck, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{
        DeckSession, ElementKind, Mark, Scheme, SlideAspect, TextParagraph, Typed, begin_at,
        bullets, copied, deeper, end_item, in_html, numbers, put_in, same_words, toggle, type_text,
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

/// A presentation of PowerPoint with these lines in a shape.
fn file(lines: &str) -> Parts {
    let page = Page {
        name: "lists",
        objects: shape(2, [60, 60, 600, 400], "", lines),
        // For a picture in place of a sign.
        links: vec![("image", "../media/image1.png".into(), false)],
        ..Default::default()
    };
    deck(&write_pptx_bytes(&blank()).unwrap(), &[page])
}

fn item(props: &str, inside: &str, text: &str) -> String {
    format!(
        r#"<a:p><a:pPr{props}>{inside}</a:pPr><a:r><a:rPr lang="en-US" sz="1800"/><a:t>{text}</a:t></a:r></a:p>"#
    )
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

/// The text of the first slide as it is drawn, with its signs and numbers.
fn drawn(s: &DeckSession) -> Vec<String> {
    let slide = s.to_deck().unwrap().slide(0).unwrap();
    slide.paragraphs.iter().map(|p| p.text.clone()).collect()
}

fn number(name: &str) -> Mark {
    Mark::Number(Scheme::find(name).unwrap(), None)
}

fn plain(texts: &[&str]) -> Vec<TextParagraph> {
    let line = |text: &&str| TextParagraph::plain(*text, 18., false);
    texts.iter().map(line).collect()
}

/// A list with levels: "a" at the top, "-b" one below.
fn list(mark: Mark, texts: &[&str]) -> Vec<TextParagraph> {
    let mut lines = plain(
        &texts
            .iter()
            .map(|t| t.trim_start_matches('-'))
            .collect::<Vec<_>>(),
    );
    toggle(&mut lines, mark);
    for (line, text) in lines.iter_mut().zip(texts) {
        for _ in text.chars().take_while(|c| *c == '-') {
            deeper(std::slice::from_mut(line), true);
        }
    }
    lines
}

fn counted(lines: &[TextParagraph]) -> Vec<u32> {
    numbers(lines).into_iter().map(|n| n.unwrap_or(0)).collect()
}

fn looks(lines: &[TextParagraph]) -> Vec<(Mark, u8)> {
    let look = |line: &TextParagraph| (line.list.mark(), line.list.level());
    lines.iter().map(look).collect()
}

/// Enter at a place of a text, or other typing.
fn typed(lines: &[TextParagraph], at: usize, new: &str) -> Vec<TextParagraph> {
    let typed = Typed { gone: at..at, new };
    type_text(lines, &typed, None).unwrap()
}

/// Both ways of saving: the file it was, and one that is made again.
fn both(name: &str, s: &DeckSession, check: impl Fn(&DeckSession)) {
    let kept = save(&format!("lists-{name}.pptx"), s);
    check(&read(&kept));
    let made = blank_with(lines(s));
    check(&read(&save(&format!("lists-{name}-new.pptx"), &made)));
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

#[test]
fn every_offered_mark_comes_back() {
    let marks = [
        Mark::Sign('•'),
        Mark::Sign('○'),
        Mark::Sign('▪'),
        Mark::Sign('✓'),
        Mark::Sign('➢'),
        Mark::Sign('–'),
        number("arabicPeriod"),
        number("arabicParenR"),
        number("arabicParenBoth"),
        number("alphaUcPeriod"),
        number("alphaLcPeriod"),
        number("alphaLcParenR"),
        number("romanUcPeriod"),
        number("romanLcPeriod"),
        number("arabic1Minus"),
        number("arabic2Minus"),
    ];
    let mut s = read(&file(&item("", "", "I").repeat(marks.len())));
    edit(&mut s, |lines| {
        for (i, (line, mark)) in lines.iter_mut().zip(marks).enumerate() {
            toggle(std::slice::from_mut(line), mark);
            line.list.set_level((i % 3) as u8);
        }
    });
    let was = looks(&lines(&s));
    both("marks", &s, |again| assert_eq!(looks(&lines(again)), was));
    let seen = drawn(&s);
    let labels = [
        "• ", "○ ", "▪ ", "✓ ", "➢ ", "– ", "1. ", "1) ", "(1) ", "A. ", "a. ", "a) ", "I. ",
        "i. ", "أ- ", "أ- ",
    ];
    for (text, label) in seen.iter().zip(labels) {
        assert_eq!(text, &format!("{label}I"));
    }
}

#[test]
fn numbers_are_those_of_powerpoint() {
    let kinds = [
        ("arabic1Minus", 3, "ت- I"),
        ("arabic2Minus", 3, "ج- I"),
        ("hindiNumPeriod", 12, "१२. I"),
        ("romanLcParenR", 4, "iv) I"),
        ("arabicPeriod", 12, "12. I"),
    ];
    for (kind, start, want) in kinds {
        let bullet = format!(r#"<a:buAutoNum type="{kind}" startAt="{start}"/>"#);
        let s = read(&file(&item(r#" rtl="1""#, &bullet, "I")));
        assert_eq!(drawn(&s)[0], want);
    }
}

#[test]
fn a_list_has_room_for_its_marks() {
    let s = blank_with(list(number("arabicPeriod"), &["I", "-I"]));
    let xml = text(&save("lists-room.pptx", &s), SLIDE);
    assert!(xml.contains(r#"marL="342900" indent="-342900""#), "{xml}");
    assert!(xml.contains(r#"marL="800100" indent="-342900" lvl="1""#));
    // Without the list the text is at the side again.
    let mut s = read(&unzip(&write_pptx_bytes(&s).unwrap()));
    edit(&mut s, |lines| toggle(&mut lines[..1], Mark::None));
    let xml = text(&save("lists-off.pptx", &s), SLIDE);
    assert!(xml.contains(r#"marL="0" indent="0""#), "{xml}");
}

const PICTURE: &str = r#"<a:buClr><a:srgbClr val="C00000"/></a:buClr><a:buSzPct val="125000"/><a:buBlip><a:blip r:embed="rId2"/></a:buBlip>"#;
const COLOURED: &str = r#"<a:buClr><a:srgbClr val="C00000"/></a:buClr><a:buSzPct val="70000"/><a:buFont typeface="Wingdings"/><a:buChar char="J"/>"#;

#[test]
fn what_the_editor_does_not_know_survives() {
    for unknown in [PICTURE, COLOURED] {
        let place = r#" marL="342900" indent="-342900""#;
        let parts = file(&item(place, unknown, "One"));
        let mut s = read(&parts);
        assert_eq!(lines(&s)[0].list.mark(), Mark::Other);
        // Letters, a new line, and another level.
        edit(&mut s, |lines| {
            *lines = typed(lines, 3, " more\nTwo\nThree");
            deeper(&mut lines[1..2], true);
        });
        let name = if unknown == PICTURE { "picture" } else { "own" };
        let xml = text(&save(&format!("lists-{name}.pptx"), &s), SLIDE);
        assert_eq!(xml.matches(unknown).count(), 3, "{xml}");
        assert!(xml.contains(r#"marL="800100""#) && xml.contains(r#"lvl="1""#));
        // Another kind takes its place, and keeps its colour.
        edit(&mut s, |lines| toggle(lines, number("arabicPeriod")));
        let xml = text(&save(&format!("lists-{name}-numbers.pptx"), &s), SLIDE);
        assert!(!xml.contains("Wingdings") && !xml.contains("buChar") && !xml.contains("buBlip"));
        assert_eq!(xml.matches("<a:buAutoNum").count(), 3);
        assert_eq!(xml.matches("<a:buSzPct ").count(), 3);
    }
}

#[test]
fn a_line_that_nobody_changed_stays_as_it_was() {
    let known = r#"<a:buFont typeface="Arial" panose="020B0604020202020204"/><a:buAutoNum type="ea1ChsPeriod" startAt="4"/>"#;
    let one = item(r#" marL="100000" indent="-90000" lvl="2""#, known, "One");
    let mut s = read(&file(&(one.clone() + &item("", COLOURED, "Two"))));
    edit(&mut s, |lines| lines[1].runs[0].bold = true);
    let xml = text(&save("lists-same.pptx", &s), SLIDE);
    assert!(xml.contains(&one) && xml.contains(COLOURED), "{xml}");
}

#[test]
fn the_kind_changes_and_the_levels_stay() {
    let mut lines = list(number("arabicPeriod"), &["One", "-Two", "--Three", "Four"]);
    let levels = |lines: &[TextParagraph]| looks(lines).iter().map(|l| l.1).collect::<Vec<_>>();
    for mark in [
        Mark::Sign('✓'),
        number("arabic1Minus"),
        Mark::Sign('•'),
        number("alphaLcParenR"),
    ] {
        toggle(&mut lines, mark);
        assert!(lines.iter().all(|line| line.list.mark() == mark));
        assert_eq!(levels(&lines), [0, 1, 2, 0]);
    }
    bullets(&mut lines);
    assert_eq!(levels(&lines), [0, 1, 2, 0]);
    both("kinds", &blank_with(lines), |s| {
        assert_eq!(levels(&self::lines(s)), [0, 1, 2, 0]);
    });
}

#[test]
fn neighbor_lists_join_and_part() {
    let mut lines = list(number("arabicPeriod"), &["One", "Two"]);
    lines.extend(plain(&["Between"]));
    lines.extend(list(number("arabicPeriod"), &["Three", "Four"]));
    assert_eq!(counted(&lines), [1, 2, 0, 1, 2]);
    // The line between goes away: one list. It comes into it: the same.
    let mut joined = lines.clone();
    joined.remove(2);
    assert_eq!(counted(&joined), [1, 2, 3, 4]);
    toggle(&mut lines[2..3], number("arabicPeriod"));
    assert_eq!(counted(&lines), [1, 2, 3, 4, 5]);
    // Another kind beside it is another list.
    toggle(&mut lines[3..], number("romanLcPeriod"));
    assert_eq!(counted(&lines), [1, 2, 3, 1, 2]);
    // One that starts by itself stays by itself.
    let mut own = joined.clone();
    begin_at(&mut own, 2..3, 1);
    assert_eq!(counted(&own), [1, 2, 1, 2]);
    both("neighbors", &blank_with(own), |s| {
        assert_eq!(counted(&self::lines(s)), [1, 2, 1, 2]);
    });
}

#[test]
fn a_list_counts_from_a_chosen_number() {
    let mut lines = list(number("arabicPeriod"), &["A", "B", "-b", "-c", "C", "D"]);
    begin_at(&mut lines, 1..2, 9);
    assert_eq!(counted(&lines), [1, 9, 1, 2, 10, 11]);
    begin_at(&mut lines, 0..1, 98);
    // The second list is another one now.
    assert_eq!(counted(&lines), [98, 9, 1, 2, 10, 11]);
    begin_at(&mut lines, 0..6, 98);
    assert_eq!(counted(&lines), [98, 99, 1, 2, 100, 101]);
    let mut s = blank_with(lines);
    let seen = drawn(&s);
    assert_eq!((&*seen[0], &*seen[5]), ("98. A", "101. D"));
    // An item in between, and one less, count on.
    edit(&mut s, |lines| *lines = typed(lines, 1, "\nX"));
    assert_eq!(counted(&self::lines(&s)), [98, 99, 100, 1, 2, 101, 102]);
    edit(&mut s, |lines| drop(lines.remove(0)));
    assert_eq!(counted(&self::lines(&s)), [98, 99, 1, 2, 100, 101]);
}

/// The numbers get longer and shorter, and the caret stays between the same
/// letters of the slide.
#[test]
fn the_caret_follows_longer_numbers() {
    let texts = ["III", "III", "III"];
    let words: Vec<String> = texts.iter().map(|t| (*t).to_string()).collect();
    let caret = |start: u16, mark: &str| {
        let mut lines = list(number(mark), &texts);
        begin_at(&mut lines, 0..3, start);
        let slide = blank_with(lines).to_deck().unwrap().slide(0).unwrap();
        let written = slide.written(&words).expect("the text is on the slide");
        assert_eq!(written.text(), "III\nIII\nIII");
        // Before the first letter, after one, and at the end of the last line.
        [0, 1, 4, 5, 11].map(|at| {
            let there = written.caret(at);
            // The pointer finds the same place there.
            let middle = there.y + there.h / 2.;
            assert_eq!(written.place(there.x, middle), at, "{mark} from {start}");
            there.x
        })
    };
    let short = caret(1, "arabicPeriod");
    for (start, mark) in [
        (9, "arabicPeriod"),
        (999, "arabicParenBoth"),
        (1, "arabic2Minus"),
    ] {
        let long = caret(start, mark);
        assert!(long[1] > long[0] && long[3] > long[2]);
        assert!(long[0] >= short[0]);
    }
}

#[test]
fn enter_goes_on_and_ends() {
    let lines = list(number("arabicPeriod"), &["One", "-Two"]);
    let mut lines = typed(&lines, 7, "\n");
    assert_eq!(looks(&lines)[2], (number("arabicPeriod"), 1));
    // Up from the second level, then out of the list.
    assert!(end_item(&mut lines[2]));
    assert_eq!(looks(&lines)[2], (number("arabicPeriod"), 0));
    assert!(end_item(&mut lines[2]));
    assert_eq!(looks(&lines)[2], (Mark::None, 0));
    assert!(!end_item(&mut lines[2]) && !end_item(&mut lines[0]));
    // Between two items the ones below count on while it is empty.
    let middle = typed(&list(number("arabicPeriod"), &["One", "Two"]), 3, "\n");
    assert_eq!(counted(&middle), [1, 0, 2]);
    assert_eq!(drawn(&blank_with(middle)), ["1. One", "", "2. Two"]);
}

#[test]
fn a_list_of_the_layout_keeps_its_own_signs() {
    let mut s = read(&deck(
        &write_pptx_bytes(&blank()).unwrap(),
        &samples::pages()[..1],
    ));
    let body = |s: &DeckSession| {
        let el = s.slides()[0].elements.iter().rfind(
            |el| matches!(&el.kind, ElementKind::Shape { paragraphs, .. } if paragraphs.len() > 1),
        );
        let el = el.unwrap();
        let ElementKind::Shape { paragraphs, .. } = &el.kind else {
            panic!()
        };
        (el.id, paragraphs.clone())
    };
    let (id, mut lines) = body(&s);
    assert_eq!(lines[0].list.mark(), Mark::Sign('•'));
    bullets(&mut lines[..1]);
    assert_eq!(lines[0].list.mark(), Mark::None);
    s.set_shape_paragraphs(0, id, lines.clone()).unwrap();
    let off = text(&save("lists-layout-off.pptx", &s), SLIDE);
    assert!(off.contains("<a:buNone/>"), "{off}");
    // On again, the layout says how it looks.
    bullets(&mut lines[..1]);
    s.set_shape_paragraphs(0, id, lines).unwrap();
    let on = text(&save("lists-layout-on.pptx", &s), SLIDE);
    assert!(!on.contains("<a:bu"), "{on}");
}

#[test]
fn a_file_made_again_says_what_it_loses() {
    let s = blank_with(list(number("romanUcParenR"), &["One", "-Two"]));
    let parts = save("lists-made.pptx", &s);
    let deck = open(&zip_up(&parts)).unwrap();
    let (again, _) = DeckSession::import(&deck, |_| panic!()).unwrap();
    assert!(again.losses().is_empty(), "{:?}", again.losses());
}

#[test]
fn lists_go_out_as_text_and_html() {
    let mut lines = list(number("arabicPeriod"), &["One & two", "-Deep", "Three"]);
    toggle(&mut lines[1..2], Mark::Sign('✓'));
    lines.extend(plain(&["After"]));
    let out = copied(&lines);
    assert_eq!(out.text, "1. One & two\n\t✓ Deep\n2. Three\nAfter");
    assert!(out.html.contains("<ol ") && out.html.contains("<ul "));
    assert!(out.html.contains("One &amp; two<ul"), "{}", out.html);
    // And they come back as they were.
    let mut all = list(number("arabic2Minus"), &["A", "--B", "-C", "D"]);
    begin_at(&mut all, 0..1, 5);
    all[1].rtl = true;
    all.extend(plain(&["Between"]));
    all.extend(list(Mark::Sign('▪'), &["E", "-F"]));
    let html = copied(&all).html;
    let back = in_html(&html).unwrap();
    let seen: Vec<_> = back.iter().map(|l| (l.mark, l.level)).collect();
    let numbered = |mark| match mark {
        Mark::Number(scheme, _) => Mark::Number(scheme, None),
        mark => mark,
    };
    let want: Vec<_> = looks(&all)
        .into_iter()
        .map(|(m, l)| (numbered(m), l))
        .collect();
    let seen_kinds: Vec<_> = seen.iter().map(|(m, l)| (numbered(*m), *l)).collect();
    assert_eq!(seen_kinds, want, "{html}");
    assert_eq!(back[1].rtl, Some(true));
    let (now, _) = put_in(&plain(&[""]), 0..0, &back).unwrap();
    assert_eq!(counted(&now), counted(&all));
}

/// As Word puts a list on the clipboard.
const WORD: &str = r#"Version:1.0
StartHTML:0000000105
<html xmlns:o="urn:schemas-microsoft-com:office:office"><head><meta charset=utf-8><style><!--
 @list l0 {mso-list-id:1;} p > a {} --></style></head><body lang=EN-US>
<!--StartFragment-->
<p class=MsoListParagraphCxSpFirst style='text-indent:-.25in;mso-list:l0 level1 lfo1'><![if !supportLists]><span
style='mso-list:Ignore'>3.<span style='font:7.0pt "Times New Roman"'>&nbsp;&nbsp; </span></span><![endif]>Ships and
harbors<o:p></o:p></p>
<p class=MsoListParagraphCxSpMiddle style='margin-left:1.0in;text-indent:-.25in;mso-list:l0 level2 lfo1'><![if !supportLists]><span style='mso-list:Ignore'>a)<span>&nbsp; </span></span><![endif]>Tides</p>
<p class=MsoListParagraphCxSpMiddle dir=RTL style='mso-list:l0 level1 lfo1'><![if !supportLists]><span style='mso-list:Ignore'>4.<span>&nbsp; </span></span><![endif]><span lang=AR-SA>الموانئ</span></p>
<p class=MsoListParagraphCxSpLast style='mso-list:l1 level1 lfo2'><![if !supportLists]><span style='font-family:Wingdings;mso-list:Ignore'>§<span>&nbsp; </span></span><![endif]>Quay</p>
<p class=MsoNormal>The end &#8211; really</p>
<!--EndFragment--></body></html>"#;

/// As PowerPoint does.
const POWERPOINT: &str = r#"<html><body><div style='mso-line-spacing:"90 50 0"' class=O><span style='mso-special-format:bullet;font-family:Arial'>•</span><span style='font-size:28pt'>Ships</span></div>
<div class=O1><span style='mso-special-format:"numbullet3\,1";position:absolute;left:-3%'>ii.</span><span>Tides</span></div>
<p style='margin-left:.81in;text-indent:-.31in;direction:ltr'><span style='mso-special-format:bullet;font-family:"Courier New"'>o</span><span>Quay</span></p></body></html>"#;

#[test]
fn lists_come_in_from_word_and_powerpoint() {
    let from = |name: &str, start| Mark::Number(Scheme::find(name).unwrap(), start);
    let word = in_html(WORD).unwrap();
    let seen: Vec<_> = word
        .iter()
        .map(|l| (l.text.as_str(), l.mark, l.level))
        .collect();
    assert_eq!(
        seen,
        [
            ("Ships and harbors", from("arabicPeriod", Some(3)), 0),
            ("Tides", from("alphaLcParenR", None), 1),
            ("الموانئ", from("arabicPeriod", Some(3)), 0),
            ("Quay", Mark::Sign('▪'), 0),
            ("The end – really", Mark::None, 0),
        ]
    );
    assert_eq!(word[2].rtl, Some(true));
    let slides = in_html(POWERPOINT).unwrap();
    let seen: Vec<_> = slides
        .iter()
        .map(|l| (l.text.as_str(), l.mark, l.level))
        .collect();
    assert_eq!(
        seen,
        [
            ("Ships", Mark::Sign('•'), 0),
            ("Tides", from("romanLcPeriod", Some(2)), 1),
            ("Quay", Mark::Sign('○'), 1),
        ]
    );
}

#[test]
fn lists_come_in_from_a_page() {
    let page = r#"<ul><li>One<ol type="i" start="4"><li><p>Two</p></li><li>Three<br>more</li></ol></li><li>Four</li></ul><p>Five</p>"#;
    let items = in_html(page).unwrap();
    let was = plain(&["Before after"]);
    let (now, caret) = put_in(&was, 7..7, &items).unwrap();
    let texts: Vec<_> = now.iter().map(TextParagraph::plain_text).collect();
    assert_eq!(
        texts,
        ["Before One", "Two", "Three\nmore", "Four", "Fiveafter"]
    );
    // The first line goes on as it was.
    assert_eq!(counted(&now), [0, 4, 5, 0, 0]);
    let levels: Vec<_> = looks(&now).iter().map(|l| l.1).collect();
    assert_eq!(levels, [0, 1, 1, 0, 0]);
    assert_eq!(&texts.join("\n")[caret..], "after");
    // Text without a list is not for this.
    assert!(in_html("<p>1. One</p>").is_none());
    assert!(in_html("no tags").is_none());
}

#[test]
fn a_copied_list_keeps_all_its_text() {
    let texts = [
        "A  B",
        "C\tD",
        "",
        "E",
        "  ",
        " F ",
        "G\nH",
        "I\n",
        "&lt; <b> &",
        "\u{a0}J",
    ];
    for marked in [&[0, 1, 3][..], &[3], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]] {
        let mut lines = plain(&texts);
        for i in marked {
            toggle(&mut lines[*i..=*i], number("arabicPeriod"));
        }
        let html = copied(&lines).html;
        let (now, _) = put_in(&plain(&[""]), 0..0, &in_html(&html).unwrap()).unwrap();
        let seen: Vec<_> = now.iter().map(TextParagraph::plain_text).collect();
        assert_eq!(seen, texts, "{html}");
        assert_eq!(looks(&now), looks(&lines));
        assert_eq!(counted(&now), counted(&lines));
    }
}

#[test]
fn text_of_other_apps_stays_whole() {
    let texts = |html: &str| -> Option<Vec<String>> {
        let lines = in_html(&format!("{html}<ul><li>x</li></ul>"))?;
        let mut texts: Vec<_> = lines.into_iter().map(|line| line.text).collect();
        assert_eq!(texts.pop().as_deref(), Some("x"));
        Some(texts)
    };
    let some = |texts: &[&str]| Some(texts.iter().map(|t| (*t).to_string()).collect());
    assert_eq!(
        texts("<p>Caf&eacute; 5&deg; &Omega;&#8364;"),
        some(&["Café 5° Ω€"])
    );
    assert_eq!(texts("<p>R & D &amp; more"), some(&["R & D & more"]));
    // Nobody knows these, so the plain text comes in.
    for unknown in ["&bogus;", "&copy 5", "&#0;", "&#xffffffff;"] {
        assert_eq!(texts(&format!("<p>One {unknown} two</p>")), None);
    }
    for block in [
        "section",
        "article",
        "dt",
        "dd",
        "pre",
        "figcaption",
        "summary",
        "main",
    ] {
        let html = format!("<{block}>One</{block}><{block}>Two</{block}>");
        assert_eq!(texts(&html), some(&["One", "Two"]), "{block}");
    }
    assert_eq!(
        texts("<pre>\nOne\n  Two\r\n\nThree\n</pre>"),
        some(&["One", "  Two", "", "Three"])
    );
    assert_eq!(
        texts("<p>One</p><p><br></p><p>&nbsp;</p><p>Two</p>"),
        some(&["One", "", "", "Two"])
    );
    assert_eq!(
        texts("<p>One</p><br><p>Two<br>more"),
        some(&["One", "", "Two\nmore"])
    );
    let cells = "<table><tr><td>a</td><td></td><td>b</td></tr><tr><td>c</td></tr></table>";
    assert_eq!(texts(cells), some(&["a\t\tb", "c"]));
    assert_eq!(
        texts("<span style='white-space: pre'>a  b</span> \n c"),
        some(&["a  b c"])
    );
    // An item with something before its text.
    let icon = in_html("<ul><li><div></div>One</li><li><section>Two</section></li></ul>").unwrap();
    assert_eq!(icon.len(), 2);
    assert!(icon.iter().all(|line| line.mark == Mark::Sign('•')));
}

#[test]
fn html_that_could_lose_text_is_left_alone() {
    let label = |label: &str| {
        format!("<p style='mso-list:l0 level1 lfo1'><span style='mso-list:Ignore'>{label}")
    };
    let look = |how: &str| {
        format!(
            "<ul><li><a style='display:{how}'>Harbor</a><span style='display: {how};'>Open daily</span></li></ul>"
        )
    };
    let inline = in_html(&look("inline-block")).unwrap();
    assert_eq!(inline[0].text, "HarborOpen daily");
    assert!(!same_words(&inline, "Harbor\nOpen daily"));
    assert!(in_html(&(label("1.</span>One</p>") + "<p>Two</p>")).is_some());
    for html in [
        label("1.<p>One</p><p>Two</p>"),
        label("1. One and all the rest"),
        label("Chapter 1:</span>One</p>"),
        "<ul><li>One</li></ul><p title='x>Two</p>".into(),
        "<ul><li>One < two</li></ul>".into(),
        look("block"),
        look("flex"),
        look("grid"),
        look("table"),
        look("list-item"),
        "<ul><li>One</li></ul><!-- Two".into(),
        "<ul><li>One</li><li style='display: none'>Two</li></ul>".into(),
    ] {
        assert!(in_html(&html).is_none(), "{html}");
    }
}

#[test]
fn a_page_has_the_words_of_its_text() {
    let word = in_html(WORD).unwrap();
    let whole = "3.\tShips and harbors\r\na)\tTides\r\n\u{200f}4.\tالموانئ\r\n§\tQuay\r\nThe end – really\r\n";
    assert!(same_words(&word, whole));
    assert!(same_words(
        &word,
        "Ships and harbors\nTides\nالموانئ\nQuay\nThe end – really"
    ));
    assert!(!same_words(
        &word,
        "Ships and harbors\nTides\nالموانئ\nQuay"
    ));
    assert!(!same_words(&word, &whole.replace("Tides", "High tides")));
    assert!(!same_words(
        &word,
        &whole.replace("and harbors", "andharbors")
    ));
    // The text of an item can look like a number.
    let items = in_html("<ol><li>1. a</li><li>1 1</li><li>b</li><li></li></ol>").unwrap();
    assert!(same_words(&items, "1. 1. a\n2. 1 1\n3. b\n4. "));
    assert!(same_words(&items, "1. a\n1 1\nb"));
    assert!(!same_words(&items, "1. a\n1 1 2.\nb"));
    // What this app copies itself is always the same.
    for kind in [
        "alphaLcParenR",
        "romanUcPeriod",
        "arabic2Minus",
        "hindiNumPeriod",
        "arabicPlain",
    ] {
        for start in [1, 28, 2026] {
            let mut lines = list(number(kind), &["A  B", "-C\tD", "E\nF", "3 G"]);
            begin_at(&mut lines, 0..4, start);
            let out = copied(&lines);
            let items = in_html(&out.html).unwrap();
            assert!(same_words(&items, &out.text), "{}", out.text);
        }
    }
}

#[test]
fn signs_of_word_have_their_font_around_them() {
    let word = |font: &str, sign: &str| {
        let html = format!(
            "<p style='mso-list:l0 level1 lfo1'><![if !supportLists]><span style='font-family:{font};mso-bidi-font-family:{font}'><span style='mso-list:Ignore'>{sign}<span style='font:7.0pt \"Times New Roman\"'>&nbsp; </span></span></span><![endif]><span style='font-family:Arial'>Quay</span></p><p style='mso-list:l0 level1 lfo1'><span style='mso-list:Ignore'>v.</span>End</p>"
        );
        let lines = in_html(&html).unwrap();
        assert_eq!(lines[0].text, "Quay");
        assert_eq!(
            lines[1].mark,
            Mark::Number(Scheme::find("alphaLcPeriod").unwrap(), Some(22))
        );
        lines[0].mark
    };
    for (font, sign, want) in [
        ("Wingdings", "§", '▪'),
        ("Wingdings", "ü", '✓'),
        ("Wingdings", "Ø", '➢'),
        ("Wingdings", "v", '•'),
        ("Wingdings", "&#61607;", '▪'),
        ("Symbol", "·", '•'),
        ("\"Courier New\"", "o", '○'),
    ] {
        assert_eq!(word(font, sign), Mark::Sign(want), "{font} {sign}");
    }
}

#[test]
fn arabic_lists_come_in() {
    let items = in_html("<ol><li>الموانئ</li><li>«السفن» 2</li><li>Ships</li></ol>").unwrap();
    let ways: Vec<_> = items.iter().map(|line| line.rtl).collect();
    assert_eq!(ways, [Some(true), Some(true), None]);
    let (now, _) = put_in(&plain(&[""]), 0..0, &items).unwrap();
    assert!(now[0].rtl && now[1].rtl && !now[2].rtl);
    let word = |labels: &[&str]| -> Vec<(Mark, u8)> {
        let item = |label: &&str| {
            let (label, level) = label
                .strip_prefix('>')
                .map_or((*label, 1), |label| (label, 2));
            format!(
                "<p dir=RTL style='mso-list:l0 level{level} lfo1'><span style='mso-list:Ignore'>{label}<span>&nbsp; </span></span>I</p>"
            )
        };
        let html: String = labels.iter().map(item).collect();
        let lines = in_html(&html).unwrap();
        lines.iter().map(|line| (line.mark, line.level)).collect()
    };
    let (usual, other) = (number("arabic1Minus"), number("arabic2Minus"));
    assert_eq!(word(&["أ-", "ب-", "ت-", "ث-"]), [(usual, 0); 4]);
    assert_eq!(word(&["أ-", "ب-", "ج-", "د-", "هـ-"]), [(other, 0); 5]);
    let deep = word(&["أ-", ">أ-", ">ب-", ">ت-", "ب-", "ج-"]);
    assert_eq!(deep[0], (other, 0));
    assert_eq!(deep[1..4], [(usual, 1); 3]);
    assert_eq!(deep[4..], [(other, 0); 2]);
    // Part of a list says where it starts.
    let from = |scheme: &str, start| Mark::Number(Scheme::find(scheme).unwrap(), Some(start));
    assert_eq!(word(&["ج-", "د-"]), [(from("arabic2Minus", 3), 0); 2]);
    assert_eq!(word(&["٣."]), [(from("arabicPeriod", 3), 0)]);
}

#[test]
fn a_number_keeps_its_font_and_gets_room() {
    let own = r#"<a:buClr><a:srgbClr val="C00000"/></a:buClr><a:buFont typeface="Georgia"/><a:buAutoNum type="arabicPeriod"/>"#;
    let mut s = read(&file(&item(
        r#" marL="457200" indent="-457200""#,
        own,
        "One",
    )));
    edit(&mut s, |lines| begin_at(lines, 0..1, 7));
    let xml = text(&save("lists-start.pptx", &s), SLIDE);
    let want = own.replace("<a:buAutoNum", r#"<a:buAutoNum startAt="7""#);
    assert!(xml.contains(&want), "{xml}");
    // The layout has 0.1 inches before the text: enough for a sign.
    let style = r#"<a:lvl1pPr marL="91440" indent="-91440"><a:buChar char="•"/></a:lvl1pPr>"#;
    let mut parts = file(&item("", "", "One"));
    let slide = parts[SLIDE].clone();
    let slide = String::from_utf8(slide).unwrap();
    assert!(slide.contains("<a:lstStyle/>"), "{slide}");
    let slide = slide.replace(
        "<a:lstStyle/>",
        &format!("<a:lstStyle>{style}</a:lstStyle>"),
    );
    parts.insert(SLIDE.into(), slide.into_bytes());
    let mut s = read(&parts);
    assert_eq!(lines(&s)[0].list.mark(), Mark::Sign('•'));
    edit(&mut s, |lines| toggle(lines, number("arabicPeriod")));
    let xml = text(&save("lists-narrow.pptx", &s), SLIDE);
    assert!(xml.contains(r#"marL="342900" indent="-342900""#), "{xml}");
}

#[test]
fn broken_html_ends() {
    for html in [
        "<",
        "<ul",
        "<ul><li",
        "<ul><li>a<!-- ",
        "<style>x",
        "<ul><li title='>a",
        "</ul></li><li>a&#xffffffff;&bogus;&",
        "<span style='mso-list:Ignore'>1.",
        "<p style=\"mso-list:l0 level99 lfo1\">a<ol start=-3><li value=99999999999>b",
        "<ol start=4294967295><li>a<li>b",
    ] {
        let _ = in_html(html);
    }
    let deep = "<ul>".repeat(20_000) + "<li>a";
    assert_eq!(in_html(&deep).unwrap()[0].level, 8);
    let quotes = "<a x='".repeat(50_000);
    assert!(in_html(&quotes).is_none());
    let many = "<li>a".repeat(5_000);
    assert!(in_html(&format!("<ul>{many}")).is_none());
}

#[test]
fn symbols_render_from_bullet_run_and_symbol_faces_without_changing_the_source() {
    let parts = file(
        r#"<a:p><a:pPr><a:buFont typeface="Wingdings"/><a:buChar char="&#xF0FC;"/></a:pPr>
        <a:r><a:rPr><a:sym typeface="Wingdings"/></a:rPr><a:t>ü&#xF0FC;</a:t></a:r>
        <a:r><a:rPr><a:latin typeface="Symbol"/></a:rPr><a:t>a</a:t></a:r></a:p>"#,
    );
    let original = open(&zip_up(&parts)).unwrap();
    assert_eq!(original.slide(0).unwrap().paragraphs[0].text, "✓ ✓✓α");
    let session = read(&parts);
    let paragraphs = lines(&session);
    assert_eq!(
        paragraphs[0].runs[0].font.symbol.as_deref(),
        Some("Wingdings")
    );
    assert_eq!(paragraphs[0].plain_text(), "ü\u{f0fc}a");
    assert!(paragraphs[0].bullet_font.is_none());
    assert_eq!(drawn(&session)[0], "✓ ✓✓α");
}

#[test]
fn unmapped_bullets_keep_their_font_for_missing_font_reporting() {
    let parts = file(&item(
        "",
        r#"<a:buFont typeface="Rare Signs"/><a:buChar char="&#xF0FC;"/>"#,
        "Text",
    ));
    assert_eq!(
        lines(&read(&parts))[0].bullet_font.as_deref(),
        Some("Rare Signs")
    );
}

#[test]
fn automatic_numbers_only_record_a_nondefault_face() {
    let number = r#"<a:buAutoNum type="arabicPeriod"/>"#;
    for (face, expected) in [("+mj-lt", None), ("Rare Numbers", Some("Rare Numbers"))] {
        let props = format!(r#"<a:buFont typeface="{face}"/>{number}"#);
        let parts = file(&item("", &props, "Text"));
        assert_eq!(lines(&read(&parts))[0].bullet_font.as_deref(), expected);
    }
}
