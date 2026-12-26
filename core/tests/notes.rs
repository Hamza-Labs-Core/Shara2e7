// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! Speaker notes keep their bold words, lists, links and line breaks when
//! somebody edits them.
use samples::{Page, Parts, deck, line, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{DeckSession, NoteFormat, SlideAspect},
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
    edited_in(&file(), name, notes)
}

fn edited_in(parts: &Parts, name: &str, notes: &str) -> (String, DeckSession) {
    let mut s = read(parts);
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
fn words_between_two_edits_keep_their_look() {
    let new = TEXT.replace("Say hello now", "Please say hello today");
    let (xml, s) = edited("two", &new);
    assert!(xml.contains(&run(BOLD, "hello")), "{xml}");
    assert_eq!(s.losses(), []);
    // Every other line changes, and the second one is joined to the third.
    let new = "We say hello today\nTides Boats\nقل مرحبًا الآن\nOn page 7 again";
    let (xml, s) = edited("every", new);
    assert!(xml.contains(&run(BOLD, "hello")), "{xml}");
    assert_eq!(xml.matches(LIST).count(), 1);
    assert_eq!(xml.matches(ARABIC).count(), 1);
    assert!(!xml.contains("<a:br>") && xml.contains("type=\"slidenum\""));
    assert_eq!(s.losses(), []);
}

#[test]
fn a_new_line_between_two_of_a_paragraph_is_in_it_too() {
    let (xml, _) = edited("between", &TEXT.replace("Tides\n", "Tides\nNets\n"));
    assert_eq!(xml.matches(LIST).count(), 1, "{xml}");
    assert_eq!(xml.matches(BREAK).count(), 2);
    assert_eq!(xml.matches("<a:p>").count(), 4);
}

#[test]
fn a_new_line_goes_the_way_of_its_first_letter() {
    let list = r#" marL="171450" indent="-171450">"#;
    for (name, after, line, starts) in [
        ("arabic-in-list", "Boats\n", "شباك", Some(list)),
        ("english-in-arabic", "قل مرحبًا\n", "Nets", None),
        ("number-in-arabic", "قل مرحبًا\n", "12", Some(ARABIC)),
    ] {
        let new = TEXT.replace(after, &format!("{after}{line}\n"));
        let (xml, _) = edited(name, &new);
        let paragraph = xml
            .split("<a:p>")
            .find(|p| p.contains(&format!(">{line}<")))
            .unwrap();
        let right = paragraph.contains(r#"rtl="1""#);
        assert_eq!(right, starts.is_some(), "{name} {paragraph}");
        assert_eq!(right, paragraph.contains(r#"algn="r""#), "{name}");
        if let Some(starts) = starts {
            assert!(paragraph.contains(starts), "{name} {paragraph}");
        }
    }
}

const LINK: &str = r#"<a:hlinkClick r:id="rId9"/>"#;

/// The same with a link on "Tides".
fn with_link() -> Parts {
    let mut parts = file();
    let plain = r#"<a:rPr lang="en-US"/><a:t>Tides"#;
    let linked = format!(r#"<a:rPr lang="en-US">{LINK}</a:rPr><a:t>Tides"#);
    let xml = text(&parts, NOTES);
    assert!(xml.contains(plain));
    parts.insert(NOTES.into(), xml.replace(plain, &linked).into_bytes());
    let rels = "ppt/notesSlides/_rels/notesSlide1.xml.rels";
    let xml = text(&parts, rels).replace(
        "</Relationships>",
        r#"<Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/tides" TargetMode="External"/></Relationships>"#,
    );
    parts.insert(rels.into(), xml.into_bytes());
    parts
}

fn kinds(s: &DeckSession) -> Vec<LossKind> {
    s.losses().iter().map(|loss| loss.kind).collect()
}

#[test]
fn a_link_stays_with_its_own_words() {
    let parts = with_link();
    for (name, words, links) in [
        // Two edits around it, and a letter in it.
        ("link-two", "The Tides today", 1),
        ("link-letter", "Tide", 1),
        ("link-replaced", "Ferries", 0),
    ] {
        let new = TEXT.replace("Tides", words);
        let (xml, s) = edited_in(&parts, name, &new);
        assert_eq!(xml.matches(LINK).count(), links, "{name} {xml}");
        let lost: &[_] = if links == 0 { &[LossKind::Links] } else { &[] };
        assert_eq!(kinds(&s), lost, "{name}");
    }
    // Taken out, it is gone on purpose.
    let (xml, s) = edited_in(&parts, "link-deleted", &TEXT.replace("Tides\n", ""));
    assert!(!xml.contains(LINK));
    assert_eq!(kinds(&s), []);
}

#[test]
fn a_field_in_a_moved_or_replaced_line_is_kept_or_named() {
    let rest = TEXT.strip_suffix("\nPage 7").unwrap();
    let (xml, s) = edited("moved", &format!("Page 7\n{rest}"));
    assert!(xml.find("<a:fld").unwrap() < xml.find("hello").unwrap());
    assert_eq!(xml.matches("<a:p>").count(), 4, "{xml}");
    assert_eq!(xml.matches(BREAK).count(), 1);
    assert_eq!(kinds(&s), []);

    // The words are somewhere else, in a line that is not the same.
    for (name, new) in [
        ("moved-edited", format!("See page 7\n{rest}")),
        ("one-line", TEXT.replace("قل مرحبًا\nPage 7", "The end")),
    ] {
        let (xml, s) = edited(name, &new);
        assert!(!xml.contains("<a:fld"), "{name} {xml}");
        assert_eq!(kinds(&s), [LossKind::Fields], "{name}");
    }
}

#[test]
fn a_moved_line_keeps_bold_words_and_links() {
    let new = "Tides\nBoats\nقل مرحبًا\nPage 7\nSay hello now";
    let (xml, s) = edited("moved-bold", new);
    assert!(xml.contains(&run(BOLD, "hello")), "{xml}");
    assert_eq!(kinds(&s), []);
    // The two lines of one paragraph change places.
    let new = TEXT.replace("Tides\nBoats", "Boats\nTides");
    let (xml, s) = edited_in(&with_link(), "moved-link", &new);
    assert!(xml.contains(LINK), "{xml}");
    assert_eq!(kinds(&s), []);
    // Used twice, only one of them is the old one.
    let (xml, s) = edited("twice", &format!("Page 7\n{TEXT}"));
    assert_eq!(xml.matches("<a:fld").count(), 1, "{xml}");
    assert_eq!(kinds(&s), []);
}

#[test]
fn a_line_in_another_language_goes_the_other_way() {
    let (xml, _) = edited("now-english", &TEXT.replace("قل مرحبًا", "Say welcome"));
    assert!(!xml.contains("rtl=\"1\""), "{xml}");
    let (xml, _) = edited("now-arabic", &TEXT.replace("Say hello now", "أهلًا بكم"));
    assert_eq!(xml.matches(ARABIC).count(), 2, "{xml}");
    // English text that somebody put on the right stays there.
    let mut parts = file();
    let xml = text(&parts, NOTES).replace("قل مرحبًا", "Welcome");
    parts.insert(NOTES.into(), xml.into_bytes());
    let new = TEXT.replace("قل مرحبًا", "Goodbye");
    let (xml, _) = edited_in(&parts, "chosen", &new);
    assert_eq!(xml.matches(ARABIC).count(), 1, "{xml}");
}

#[test]
fn a_field_stays_only_as_a_whole() {
    for (name, new) in [
        ("slide", "Slide 8"),
        ("longer", "Page 17"),
        ("point", "Page 1.7"),
    ] {
        let (xml, s) = edited(&format!("field-{name}"), &TEXT.replace("Page 7", new));
        assert!(!xml.contains("<a:fld"), "{name} {xml}");
        let losses = s.losses();
        assert_eq!(losses.len(), 1, "{name}");
        assert_eq!(losses[0].kind, LossKind::Fields);
    }
    let (xml, s) = edited("field-joined", &TEXT.replace("\nPage 7", " Page 7"));
    assert!(xml.contains("type=\"slidenum\""), "{xml}");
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

#[test]
fn format_only_edits_keep_other_runs_and_undo_to_the_original_part() {
    let parts = file();
    let mut s = read(&parts);
    s.format_notes(0, 4..9, NoteFormat::Bold).unwrap();
    let saved = save("notes-toggle.pptx", &s);
    let xml = text(&saved, NOTES);
    assert!(xml.contains(r#"b="0""#));
    assert!(xml.contains(LIST) && xml.contains(BREAK) && xml.contains(ARABIC));
    assert_eq!(read(&saved).slides()[0].notes, TEXT);
    s.undo();
    assert_eq!(save("notes-original.pptx", &s)[NOTES], parts[NOTES]);
}

#[test]
fn new_notes_keep_partial_run_styles_and_independent_paragraph_directions() {
    let mut s = read(&file());
    let i = s
        .add_slide(None, shara2e7_core::edit::SlideLayoutKind::Blank, false)
        .unwrap();
    let words = "One two\nثلاثة";
    s.set_slide_notes(i, words.into()).unwrap();
    for style in [NoteFormat::Bold, NoteFormat::Italic, NoteFormat::Underline] {
        s.format_notes(i, 4..7, style).unwrap();
    }
    s.format_notes(i, 0..0, NoteFormat::Numbers).unwrap();
    s.format_notes(i, 0..0, NoteFormat::Right).unwrap();
    s.format_notes(i, 8..8, NoteFormat::Bullets).unwrap();
    s.format_notes(i, 8..8, NoteFormat::Left).unwrap();
    assert!(s.format_notes(i, 9..10, NoteFormat::Bold).is_err());
    let mut reopened = read(&save("notes-rich.pptx", &s));
    reopened
        .set_slide_notes(i, words.replace("One", "First"))
        .unwrap();
    let again = read(&save("notes-rich-edit.pptx", &reopened));
    let lines = again.slides()[i].note_lines().unwrap();
    assert!(lines[0].rtl && !lines[1].rtl);
    assert_eq!(lines[0].marker, "1.");
    assert_eq!(lines[1].marker, "•");
    let two = lines[0].runs.iter().find(|r| r.text == "two").unwrap();
    assert!(two.bold && two.italic && two.underline);
}
