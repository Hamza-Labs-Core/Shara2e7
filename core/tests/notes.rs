// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! Speaker notes keep their bold words, lists, links and line breaks when
//! somebody edits them.
use samples::{Page, Parts, deck, line, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{DeckSession, SlideAspect},
    loss::LossKind,
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const NOTES: &str = "ppt/notesSlides/notesSlide1.xml";
const BOLD: &str = r#"<a:rPr lang="en-US" b="1"/>"#;
const LIST: &str = r#"<a:pPr marL="171450" indent="-171450"><a:buFont typeface="Arial"/><a:buChar char="&#8226;"/></a:pPr>"#;
const ARABIC: &str = r#"<a:pPr algn="r" rtl="1"/>"#;
const BREAK: &str = r#"<a:br><a:rPr lang="en-US" i="1"/></a:br>"#;
const TEXT: &str = "Say hello now\nTides\nBoats\nقل مرحبًا\nPage 7";

fn run(pr: &str, words: &str) -> String {
    format!("<a:r>{pr}<a:t>{words}</a:t></a:r>")
}

/// Bold words, a line break in a list, Arabic and a field.
fn file() -> Parts {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let mut parts = deck(
        &write_pptx_bytes(&blank).unwrap(),
        &[Page {
            name: "notes",
            objects: shape(2, [60, 60, 200, 80], "", &line("Box")),
            notes: "HERE",
            ..Default::default()
        }],
    );
    let plain = r#"<a:rPr lang="en-US"/>"#;
    let paragraphs = [
        run(plain, "Say ") + &run(BOLD, "hello") + &run(plain, " now"),
        format!(
            "{LIST}{}{BREAK}{}",
            run(plain, "Tides"),
            run(plain, "Boats")
        ),
        format!("{ARABIC}{}", run(r#"<a:rPr lang="ar-SA"/>"#, "قل مرحبًا")),
        run(plain, "Page ")
            + r#"<a:fld id="{0F3A1D2B-1111-4222-8333-444455556666}" type="slidenum"><a:rPr lang="en-US"/><a:t>7</a:t></a:fld>"#,
    ];
    let all: String = paragraphs.map(|p| format!("<a:p>{p}</a:p>")).concat();
    let xml = text(&parts, NOTES);
    let old = line("HERE");
    assert!(xml.contains(&old));
    parts.insert(NOTES.into(), xml.replace(&old, &all).into_bytes());
    parts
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

/// The notes in the file after they were changed to this.
fn edited(name: &str, notes: &str) -> (String, DeckSession) {
    let mut s = read(&file());
    s.set_slide_notes(0, notes.into()).unwrap();
    let saved = save(&format!("notes-{name}.pptx"), &s);
    assert_eq!(read(&saved).slides()[0].notes, notes, "{name}");
    (text(&saved, NOTES), s)
}

#[test]
fn notes_are_read_line_by_line_and_stay_as_they_are() {
    let parts = file();
    let mut s = read(&parts);
    assert_eq!(s.slides()[0].notes, TEXT);
    assert_eq!(save("notes-same.pptx", &s), parts);
    s.set_slide_notes(0, "Other".into()).unwrap();
    s.undo();
    assert_eq!(save("notes-undone.pptx", &s), parts);
}

#[test]
fn only_the_edited_words_change() {
    let was = text(&file(), NOTES);
    // Each edit changes this in the file, and nothing else.
    for (name, new, from, to) in [
        ("word", TEXT.replace("now", "today"), " now", " today"),
        ("bold", TEXT.replace("hello", "welcome"), "hello", "welcome"),
        ("inside", TEXT.replace("hello", "heaao"), "hello", "heaao"),
        (
            "broken",
            TEXT.replace("Boats", "Big boats"),
            "Boats",
            "Big boats",
        ),
        ("arabic", TEXT.replace("مرحبًا", "أهلًا"), "مرحبًا", "أهلًا"),
        ("field", TEXT.replace("Page", "Slide"), "Page ", "Slide "),
    ] {
        let (xml, s) = edited(name, &new);
        assert_eq!(xml, was.replace(from, to), "{name}");
        assert_eq!(s.losses(), [], "{name}");
    }
    // Several at once, far from each other.
    let new = TEXT.replace("now", "today").replace("مرحبًا", "أهلًا");
    let (xml, _) = edited("several", &new);
    let expected = was.replace(" now", " today").replace("مرحبًا", "أهلًا");
    assert_eq!(xml, expected);
}

#[test]
fn new_and_deleted_lines_leave_the_others_alone() {
    let (xml, _) = edited("added", &TEXT.replace("Boats\n", "Boats\nNets\n"));
    // The new one is in the list, and the line break is still one.
    assert_eq!(xml.matches(LIST).count(), 2, "{xml}");
    assert_eq!(xml.matches(BREAK).count(), 1);
    assert!(xml.contains(BOLD) && xml.contains(ARABIC));

    let (xml, _) = edited("deleted", &TEXT.replace("Tides\n", ""));
    assert_eq!(xml.matches(LIST).count(), 1, "{xml}");
    assert!(!xml.contains("<a:br>") && xml.contains(BOLD) && xml.contains("type=\"slidenum\""));

    // Split in the middle of a line, both parts keep what they had.
    let (xml, _) = edited("split", &TEXT.replace("hello now", "hello\nnow"));
    assert!(xml.contains(&run(BOLD, "hello")), "{xml}");
    assert_eq!(xml.matches("<a:p>").count(), 5);

    let (xml, s) = edited("empty", "");
    assert!(!xml.contains("<a:r>") && !xml.contains("<a:fld"));
    assert_eq!(s.losses(), []);
}

#[test]
fn a_field_that_becomes_text_is_named() {
    let (xml, s) = edited("fixed", &TEXT.replace("Page 7", "Page 8"));
    assert!(!xml.contains("<a:fld"), "{xml}");
    let losses = s.losses();
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].kind, LossKind::Fields);
}

#[test]
fn new_notes_in_arabic_go_from_right_to_left() {
    let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let notes = "Hello\n«مرحبًا» boats\n12";
    s.set_slide_notes(0, notes.into()).unwrap();
    let saved = save("notes-new.pptx", &s);
    let xml = text(&saved, NOTES);
    assert_eq!(xml.matches(ARABIC).count(), 1, "{xml}");
    assert!(xml.contains(&format!("{ARABIC}<a:r><a:t>«مرحبًا»")));
    assert_eq!(read(&saved).slides()[0].notes, notes);
}
