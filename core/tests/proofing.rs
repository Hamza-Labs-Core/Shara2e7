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
        run(r#" lang="en-US" dirty="0" err="1""#, "Harbour")
    )));
    edit(&mut s, |lines| {
        lines[0].runs[0].proofing.language = Some("en-GB".into());
        lines[0].runs[0].proofing.off = true;
    });
    let xml = text(&save("proofing-chosen.pptx", &s), SLIDE);
    assert!(xml.contains(r#"lang="en-GB""#), "{xml}");
    assert!(xml.contains(r#"noProof="1""#), "{xml}");
    // PowerPoint checks it again.
    assert!(!xml.contains("dirty=") && !xml.contains("err="), "{xml}");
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
fn letters_that_stay_right_keep_their_look() {
    let mut s = read(&file(&format!(
        "<a:p>{}{}{}</a:p>",
        run(r#" b="1" lang="en-GB""#, "h"),
        run(r#" lang="en-GB""#, "arbuor"),
        run(r#" lang="en-GB" i="1""#, " wlal"),
    )));
    let looks = |s: &DeckSession| {
        let runs = lines(s).into_iter().flat_map(|line| line.runs);
        runs.map(|run| (run.text, run.bold, run.italic))
            .collect::<Vec<_>>()
    };
    let word = s.passages(0)[0].found(0..7);
    s.correct(&word, "harbuor", "harbour").unwrap();
    let word = s.passages(0)[0].found(8..12);
    s.correct(&word, "wlal", "wall").unwrap();
    let now = [
        ("h".to_owned(), true, false),
        ("arbour".to_owned(), false, false),
        (" wall".to_owned(), false, true),
    ];
    assert_eq!(looks(&s), now);
    assert_eq!(looks(&read(&save("proofing-looks.pptx", &s))), now);
}

/// A slide with these notes, whose runs have these attributes.
fn noted(runs: &[(&str, &str)]) -> DeckSession {
    let page = Page {
        name: "noted",
        objects: shape(2, [60, 60, 600, 400], "", "<a:p/>"),
        notes: "NOTES",
        ..Default::default()
    };
    let mut parts = deck(&write_pptx_bytes(&blank()).unwrap(), &[page]);
    let path = "ppt/notesSlides/notesSlide1.xml";
    let xml = text(&parts, path);
    let at = xml.find("NOTES").expect("the notes");
    let start = xml[..at].rfind("<a:r>").unwrap();
    let end = at + xml[at..].find("</a:r>").unwrap() + "</a:r>".len();
    let runs: String = runs.iter().map(|(props, text)| run(props, text)).collect();
    let xml = format!("{}{runs}{}", &xml[..start], &xml[end..]);
    parts.insert(path.into(), xml.into_bytes());
    read(&parts)
}

#[test]
fn notes_are_checked_in_their_own_language() {
    let mut s = noted(&[
        (r#" lang="fr-FR""#, "Bonjour à tous "),
        (r#" lang="fr-FR" noProof="1""#, "xyzzy"),
    ]);
    let language = |s: &DeckSession, word: &str| {
        let passages = s.passages(0);
        let notes = passages.last().unwrap();
        assert_eq!(notes.spot, Spot::Notes);
        let at = notes.text.find(word).unwrap();
        let own = notes.language(&(at..at + word.len()));
        (own.language.as_deref().map(str::to_owned), own.off)
    };
    let french = Some("fr-FR".to_owned());
    assert_eq!(language(&s, "Bonjour"), (french.clone(), false));
    assert_eq!(language(&s, "xyzzy"), (french.clone(), true));
    // So are the words that are written there now.
    s.set_slide_notes(0, "Bonjour à vous tous xyzzy".into())
        .unwrap();
    assert_eq!(language(&s, "vous"), (french.clone(), false));
    assert_eq!(language(&s, "xyzzy"), (french, true));
}

#[test]
fn new_text_is_in_the_language_of_the_text_around_it() {
    let tags = |s: &DeckSession, slide: usize| {
        let passage = s.passages(slide).pop().unwrap();
        let own = passage.language(&(0..1));
        let (latin, arabic) = passage.tags(&own);
        [latin, arabic].map(|tag| tag.map(str::to_owned))
    };
    let add = |s: &mut DeckSession, slide: usize| {
        let kind = ElementKind::Shape {
            shape: shara2e7_core::edit::ShapeKind::TextBox,
            fill: None,
            stroke: None,
            paragraphs: vec![TextParagraph::plain("Bonjour", 24., false)],
        };
        let frame = shara2e7_core::Box2::new(60., 500., 600., 80.);
        s.add_element(slide, frame, kind).unwrap();
    };
    let some = |tag: &str| Some(tag.to_owned());
    let lines = format!(
        "<a:p>{}{}{}</a:p>",
        run(r#" lang="fr-FR""#, "La marée est haute"),
        run(r#" lang="en-GB""#, "tide"),
        run(r#" lang="fa-IR""#, "دریا"),
    );
    let mut s = read(&file(&lines));
    add(&mut s, 0);
    assert_eq!(tags(&s, 0), [some("fr-FR"), some("fa-IR")]);
    // A slide without any other text asks the others.
    s.add_slide(None, shara2e7_core::edit::SlideLayoutKind::Blank, false)
        .unwrap();
    add(&mut s, 1);
    assert_eq!(tags(&s, 1), [some("fr-FR"), some("fa-IR")]);
    // And without any, the presentation says it.
    let mut parts = file("<a:p/>");
    let path = "ppt/presentation.xml";
    let style =
        r#"<p:defaultTextStyle><a:defPPr><a:defRPr lang="de-DE"/></a:defPPr></p:defaultTextStyle>"#;
    let xml = text(&parts, path).replacen("<p:extLst>", &format!("{style}<p:extLst>"), 1);
    assert!(xml.contains("de-DE"));
    parts.insert(path.into(), xml.into_bytes());
    let mut s = read(&parts);
    add(&mut s, 0);
    assert_eq!(tags(&s, 0), [some("de-DE"), None]);
    let mut s = blank();
    add(&mut s, 0);
    assert_eq!(tags(&s, 0), [None, None]);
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

#[test]
fn words_on_either_side_of_fields_keep_their_own_bytes() {
    let paragraph = |rtl: bool, kind: &str| {
        let direction = if rtl { "1" } else { "0" };
        let field = |id| {
            format!(
                r#"<a:fld id="{{88C28A7B-4B86-42DB-8BA7-{id:012X}}}" type="{kind}"><a:rPr sz="1800"/><a:t>old</a:t></a:fld>"#
            )
        };
        file(&format!(
            r#"<a:p><a:pPr rtl="{direction}"/>{}{}{}{}{}</a:p>"#,
            field(1),
            run("", " harbuor "),
            field(2),
            run("", " السفيننة "),
            field(3)
        ))
    };
    for rtl in [false, true] {
        // Force different lengths even when import has refreshed cached values.
        let mut session = read(&paragraph(rtl, "slidenum"));
        let drawn = open(&zip_up(&paragraph(rtl, "datetime10")))
            .unwrap()
            .slide(0)
            .unwrap();
        let passages = session.shown_passages(0);
        let passage = &passages[0];
        let places = drawn.proof_places(&passages);
        let place = places[0].as_ref().unwrap();
        let body = &drawn.paragraphs[place.paragraph].text;
        assert_ne!(body.len(), passage.text.len());
        assert_eq!(
            passage
                .sections()
                .map(|r| &passage.text[r])
                .collect::<Vec<_>>(),
            ["", " harbuor ", " السفيننة ", ""]
        );
        assert!(place.stored(1).is_none());
        for (word, with) in [("السفيننة", "السفينة"), ("harbuor", "harbor")] {
            let at = passage.text.find(word).unwrap();
            let range = at..at + word.len();
            let visual = place.displayed(&range).unwrap();
            assert_eq!(&body[visual.clone()], word);
            let area = drawn.areas(place.paragraph, &visual)[0];
            let (paragraph, hit) = drawn
                .letter_at(area.x + area.w / 2., area.y + area.h / 2.)
                .unwrap();
            assert_eq!(paragraph, place.paragraph);
            assert!(range.contains(&place.stored(hit).unwrap()));
            let mut path = String::new();
            drawn.wave(paragraph, &visual, &mut path);
            assert!(path.starts_with('M'));
            session.correct(&passage.found(range), word, with).unwrap();
        }
        let saved = save("corrected-fields.pptx", &session);
        assert_eq!(text(&saved, SLIDE).matches("<a:fld ").count(), 3);
        let corrected = read(&saved).shown_passages(0);
        assert!(corrected[0].text.contains("harbor"));
        assert!(corrected[0].text.contains("السفينة"));
    }
}
