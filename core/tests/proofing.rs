// SPDX-License-Identifier: MPL-2.0
//! The language of a text is read, kept and saved, and a word can be put in
//! place of another one where it was drawn.
use samples::{Page, Parts, deck, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{DeckSession, ElementKind, SlideAspect, Spot, TextParagraph, Typed, type_text},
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

fn run(props: &str, text: &str) -> String {
    format!(r#"<a:r><a:rPr sz="1800"{props}/><a:t>{text}</a:t></a:r>"#)
}

fn file(lines: &str) -> Parts {
    let page = Page {
        name: "proofing",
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

/// The language of each run, with a `-` for text that is not checked.
fn seen(s: &DeckSession) -> Vec<String> {
    let runs = lines(s).into_iter().flat_map(|line| line.runs);
    runs.map(|run| {
        let off = if run.proofing.off { "-" } else { "" };
        format!("{off}{}", run.proofing.language.as_deref().unwrap_or("?"))
    })
    .collect()
}

#[test]
fn the_language_comes_back_from_both_ways_of_saving() {
    let parts = file(&format!(
        "<a:p>{}{}{}</a:p>",
        run(r#" lang="en-GB""#, "Harbour "),
        run(r#" lang="ar-EG" noProof="1""#, "ميناء "),
        run("", "plain"),
    ));
    let mut s = read(&parts);
    let was = seen(&s);
    assert_eq!(was[..2], ["en-GB", "-ar-EG"]);
    edit(&mut s, |lines| lines[0].runs[0].bold = true);
    assert_eq!(seen(&read(&save("proofing-kept.pptx", &s))), was);

    let mut made = blank();
    let kind = ElementKind::Shape {
        shape: shara2e7_core::edit::ShapeKind::TextBox,
        fill: None,
        stroke: None,
        paragraphs: lines(&s),
    };
    let frame = shara2e7_core::Box2::new(60., 60., 600., 400.);
    made.add_element(0, frame, kind).unwrap();
    assert_eq!(seen(&read(&save("proofing-new.pptx", &made))), was);
}

#[test]
fn a_chosen_language_is_written_where_powerpoint_reads_it() {
    let mut s = read(&file(&format!(
        "<a:p>{}</a:p>",
        run(r#" lang="en-US" dirty="0""#, "Harbour")
    )));
    edit(&mut s, |lines| {
        lines[0].runs[0].proofing.language = Some("en-GB".into());
        lines[0].runs[0].proofing.off = true;
    });
    let xml = text(&save("proofing-chosen.pptx", &s), SLIDE);
    assert!(xml.contains(r#"lang="en-GB""#), "{xml}");
    assert!(xml.contains(r#"noProof="1""#), "{xml}");
    assert!(xml.contains(r#"dirty="0""#), "{xml}");
    assert!(!xml.contains("en-US"), "{xml}");
}

#[test]
fn other_letters_get_their_own_language() {
    let typed = |was: &str, props: &str, new: &str| {
        let mut s = read(&file(&format!("<a:p>{}</a:p>", run(props, was))));
        edit(&mut s, |lines| {
            let gone = 0..was.len();
            *lines = type_text(lines, &Typed { gone, new }, None).unwrap();
        });
        seen(&read(&save("proofing-typed.pptx", &s)))
    };
    assert_eq!(typed("Harbour", r#" lang="en-GB""#, "ميناء"), ["ar-SA"]);
    assert_eq!(typed("ميناء", r#" lang="ar-EG""#, "سفينة"), ["ar-EG"]);
    // Which English it is, nobody said: only the wrong language is gone.
    let now = typed("ميناء", r#" lang="ar-EG""#, "Harbour");
    assert!(!now[0].starts_with("ar"), "{now:?}");
}

#[test]
fn text_that_was_not_changed_keeps_its_own_words_about_it() {
    // Arabic that says it is English stays so while only its look changes.
    let mut s = read(&file(&format!(
        "<a:p>{}</a:p>",
        run(r#" lang="en-US" altLang="ar-SA""#, "ميناء")
    )));
    edit(&mut s, |lines| lines[0].runs[0].italic = true);
    let xml = text(&save("proofing-look.pptx", &s), SLIDE);
    assert!(xml.contains(r#"lang="en-US" altLang="ar-SA""#), "{xml}");
}

#[test]
fn a_word_is_corrected_in_one_step() {
    let mut s = read(&file(&format!(
        "<a:p>{}{}</a:p><a:p>{}</a:p>",
        run(r#" b="1" lang="en-US""#, "The harb"),
        run(r#" lang="en-GB" noProof="1""#, "uor is open"),
        run(r#" lang="ar-SA""#, "الميناا مفتوح"),
    )));
    s.set_slide_notes(0, "A noet here".into()).unwrap();
    let passages = s.passages(0);
    let texts: Vec<_> = passages.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(
        texts,
        ["The harbuor is open", "الميناا مفتوح", "A noet here"]
    );
    // A word that is half in a text that is not checked is left alone.
    assert!(!passages[0].language(&(0..3)).off);
    assert!(passages[0].language(&(4..11)).off);
    assert_eq!(
        passages[0].language(&(4..11)).language.as_deref(),
        Some("en-US")
    );
    assert!(passages[0].language(&(12..14)).off);
    assert_eq!(passages[1].language(&(0..14)).tags(), (None, Some("ar-SA")));
    assert_eq!(passages[2].spot, Spot::Notes);

    let word = passages[0].found(4..11);
    s.correct(&word, "harbuor", "harbour").unwrap();
    assert_eq!(lines(&s)[0].plain_text(), "The harbour is open");
    assert!(lines(&s)[0].runs[0].bold);
    // It is not there any more.
    assert!(s.correct(&word, "harbuor", "harbour").is_err());
    assert!(s.correct(&passages[0].found(4..900), "x", "y").is_err());
    let note = s.passages(0)[2].found(2..6);
    s.correct(&note, "noet", "note").unwrap();
    assert_eq!(s.slides()[0].notes, "A note here");
    s.undo();
    assert_eq!(s.slides()[0].notes, "A noet here");
    s.undo();
    assert_eq!(lines(&s)[0].plain_text(), "The harbuor is open");
}

#[test]
fn words_are_found_where_they_were_drawn() {
    let mut s = read(&file(&format!(
        r#"<a:p>{}</a:p><a:p/><a:p><a:pPr rtl="1" algn="r"/>{}</a:p><a:p>{}</a:p>"#,
        run("", "One word"),
        run("", "كلمة أخرى"),
        run("", "One word"),
    )));
    let slide = |s: &DeckSession| s.to_deck().unwrap().slide(0).unwrap();
    let drawn = slide(&s);
    let passages = s.passages(0);
    let texts: Vec<_> = passages.iter().map(|p| p.text.as_str()).collect();
    let places = drawn.drawn(&texts);
    assert_eq!(texts.len(), 3);
    assert!(places.iter().all(Option::is_some), "{places:?}");
    assert!(places.is_sorted(), "{places:?}");
    // The same text twice has two places, one below the other.
    let area = |i: usize| drawn.areas(places[i].unwrap(), &(4..8))[0];
    assert!(area(0).y < area(2).y);
    assert!((area(0).x - area(2).x).abs() < 0.1);
    let mut wave = String::new();
    drawn.wave(places[1].unwrap(), &(0..8), &mut wave);
    assert!(wave.starts_with('M'), "{wave}");
    // A text that is not on the slide has no place, and the rest keep theirs.
    let other = drawn.drawn(&["One word", "nowhere", "كلمة أخرى", "One word"]);
    assert_eq!(other, [places[0], None, places[1], places[2]]);

    // Turned text has a line that is turned.
    let id = s.slides()[0].elements[0].id;
    s.rotate_element(0, id, 90.).unwrap();
    let drawn = slide(&s);
    let place = drawn.drawn(&texts)[0].unwrap();
    let area = drawn.areas(place, &(0..8))[0];
    assert!(area.h > area.w, "{area:?}");
}
