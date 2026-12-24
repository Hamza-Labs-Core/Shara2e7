// SPDX-License-Identifier: MPL-2.0
//! A part of a text with a look of its own is a run of its own in the file,
//! and everything else of the run it was cut from stays in both.
use samples::{Page, Parts, deck, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{
        DeckSession, ElementKind, SlideAspect, TextParagraph, Typed, change_part, part_of,
        type_text,
    },
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
#[path = "common/package.rs"]
mod package;
#[allow(dead_code)]
mod samples;

const SLIDE: &str = "ppt/slides/slide1.xml";
/// The look of the text: a language, a kerning and an outline that the editor
/// has no tools for.
const LOOK: &str = r#"<a:rPr lang="en-GB" sz="2000" kern="1200" dirty="0"><a:ln w="3175"><a:solidFill><a:srgbClr val="1D4ED8"/></a:solidFill></a:ln><a:latin typeface="Quay"/><a:cs typeface="Marsa"/></a:rPr>"#;

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn file(line: &str) -> Parts {
    let page = Page {
        name: "parts",
        objects: shape(2, [60, 60, 600, 300], "", line),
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

fn set(s: &mut DeckSession, lines: Vec<TextParagraph>) {
    let id = s.slides()[0].elements[0].id;
    s.set_shape_paragraphs(0, id, lines).unwrap();
}

fn bold(s: &DeckSession) -> String {
    let lines = lines(s);
    let runs = lines.iter().flat_map(|line| &line.runs);
    let runs = runs.filter(|run| run.bold);
    runs.map(|run| run.text.as_str()).collect()
}

#[test]
fn a_word_is_cut_out_of_its_run() {
    let words = "The ferry to ميناء leaves";
    let mut s = read(&file(&format!(
        "<a:p><a:r>{LOOK}<a:t>{words}</a:t></a:r></a:p>"
    )));
    for word in ["ferry", "ميناء"] {
        let at = words.find(word).unwrap();
        let mut now = lines(&s);
        change_part(&mut now, &(at..at + word.len()), |inside| {
            inside[0].runs.iter_mut().for_each(|run| run.bold = true);
        });
        set(&mut s, now);
    }
    let saved = save("parts-bold.pptx", &s);
    let xml = text(&saved, SLIDE);
    // Five runs, all with what the first one had. Only the Arabic word by
    // itself is not English.
    assert_eq!(xml.matches(r#"lang="en-GB""#).count(), 4, "{xml}");
    assert_eq!(xml.matches(r#"lang="ar-SA""#).count(), 1, "{xml}");
    for kept in [
        r#"sz="2000""#,
        r#"kern="1200""#,
        r#"<a:ln w="3175">"#,
        r#"<a:latin typeface="Quay"/>"#,
        r#"<a:cs typeface="Marsa"/>"#,
    ] {
        assert_eq!(xml.matches(kept).count(), 5, "{kept}: {xml}");
    }
    assert_eq!(xml.matches(r#"b="1""#).count(), 2, "{xml}");
    let again = read(&saved);
    assert_eq!(bold(&again), "ferryميناء");
    let all: String = lines(&again)
        .iter()
        .map(TextParagraph::plain_text)
        .collect();
    assert_eq!(all, words);

    // Back to one look, it is one run again.
    let mut now = lines(&s);
    change_part(&mut now, &(0..words.len()), |inside| {
        inside[0].runs.iter_mut().for_each(|run| run.bold = false);
    });
    set(&mut s, now);
    assert_eq!(lines(&s)[0].runs.len(), 1);
    let xml = text(&save("parts-plain.pptx", &s), SLIDE);
    assert_eq!(xml.matches("<a:r>").count(), 1, "{xml}");
}

/// The number of the slide is one letter for this: it goes or stays whole, and
/// text beside it is no part of it.
#[test]
fn a_field_stays_whole() {
    let field = r#"<a:fld id="{B6F15528-21DE-4FAA-801E-634DDDAF4B2B}" type="slidenum"><a:rPr lang="en-US" sz="2000"/><a:t>12</a:t></a:fld>"#;
    let mut s = read(&file(&format!(
        r#"<a:p><a:r><a:rPr lang="en-US" sz="2000"/><a:t>Page </a:t></a:r>{field}</a:p>"#
    )));
    let was = lines(&s);
    let number = was[0].plain_text().len();
    let digits = number - "Page ".len();
    let mut now = was.clone();
    let part = change_part(&mut now, &(number - 1..number), |inside| {
        inside[0].runs.iter_mut().for_each(|run| run.bold = true);
    });
    assert_eq!(part.len(), digits);
    set(&mut s, now);
    let xml = text(&save("parts-field.pptx", &s), SLIDE);
    assert_eq!(xml.matches(r#"type="slidenum""#).count(), 1, "{xml}");
    assert_eq!(xml.matches(r#"b="1""#).count(), 1, "{xml}");

    // Typed after it, a letter is text with the look of the number.
    let now = lines(&s);
    let typed = Typed {
        gone: number..number,
        new: "!",
    };
    let now = type_text(&now, &typed, None).unwrap();
    set(&mut s, now);
    let saved = save("parts-after-field.pptx", &s);
    let xml = text(&saved, SLIDE);
    assert_eq!(xml.matches(r#"type="slidenum""#).count(), 1, "{xml}");
    assert!(xml.contains("<a:t>!</a:t>"), "{xml}");
    let end = lines(&s)[0].plain_text().len();
    let last = part_of(&lines(&s), &(end - 1..end));
    assert!(last[0].runs[0].bold);
}
