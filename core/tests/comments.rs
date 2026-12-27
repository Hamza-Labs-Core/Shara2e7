// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! Comments of reviewers stay with their slide, their object and their
//! writer: those of older versions of PowerPoint, and the newer ones with
//! answers.
use samples::{Page, Parts, deck, line, shape, text, unzip, zip_up};
use shara2e7_core::{
    edit::{DeckSession, Design, ElementKind, SlideAspect, TextParagraph},
    loss::LossKind,
    open,
    write::write_pptx_bytes,
};
use std::collections::HashSet;

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const NS_P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NEWER: &str = "http://schemas.microsoft.com/office/2018/10/relationships";
const P188: &str = "http://schemas.microsoft.com/office/powerpoint/2018/8/main";
const PC: &str = "http://schemas.microsoft.com/office/powerpoint/2013/main/command";
const AC: &str = "http://schemas.microsoft.com/office/drawing/2013/main/command";
const P15: &str = "http://schemas.microsoft.com/office/powerpoint/2012/main";
const MAIN: &str = "ppt/presentation.xml";
const OLD: &str = "ppt/comments/comment1.xml";
const NEW: &str = "ppt/comments/modernComment_12D_0.xml";
const SLIDE: &str = "ppt/slides/slide1.xml";

const ONE: &str = "{0A1B2C3D-0000-4000-8000-000000000001}";
const TWO: &str = "{0A1B2C3D-0000-4000-8000-000000000002}";
const ANSWER: &str = "{0A1B2C3D-0000-4000-8000-000000000003}";
const SALMA: &str = "{5A1B2C3D-0000-4000-8000-00000000000A}";
const OMAR: &str = "{5A1B2C3D-0000-4000-8000-00000000000B}";

fn pages() -> Vec<Page> {
    let page = |name, texts: [&str; 2]| Page {
        name,
        objects: shape(2, [60, 60, 200, 80], "", &line(texts[0]))
            + &shape(3, [300, 60, 200, 80], "", &line(texts[1])),
        ..Default::default()
    };
    vec![
        page("one", ["Tides", "المدّ والجزر"]),
        page("two", ["Harbor", "Boats"]),
    ]
}

fn file() -> Parts {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    deck(&write_pptx_bytes(&blank).unwrap(), &pages())
}

fn put(parts: &mut Parts, path: &str, end: &str, more: &str) {
    let xml = text(parts, path);
    assert!(xml.contains(end), "{path}: {xml}");
    let xml = xml.replacen(end, &format!("{more}{end}"), 1);
    parts.insert(path.into(), xml.into());
}

/// `part` belongs to `from`, by this relationship.
fn lead(parts: &mut Parts, from: &str, id: &str, kind: &str, part: &str, content: &str) {
    let (folder, name) = from.rsplit_once('/').unwrap();
    let up = if folder == "ppt" { "" } else { "../" };
    let target = part.strip_prefix("ppt/").unwrap();
    put(
        parts,
        &format!("{folder}/_rels/{name}.rels"),
        "</Relationships>",
        &format!(r#"<Relationship Id="{id}" Type="{kind}" Target="{up}{target}"/>"#),
    );
    put(
        parts,
        "[Content_Types].xml",
        "</Types>",
        &format!(r#"<Override PartName="/{part}" ContentType="{content}"/>"#),
    );
}

/// Two comments on the first slide, the second an answer to the first.
fn older() -> Parts {
    let mut parts = file();
    let kind = "application/vnd.openxmlformats-officedocument.presentationml";
    parts.insert(
        OLD.into(),
        format!(
            r#"{HEAD}<p:cmLst xmlns:p="{NS_P}"><p:cm authorId="1" dt="2026-01-01T00:00:00.000" idx="4"><p:pos x="10" y="10"/><p:text>راجع المواعيد</p:text></p:cm><p:cm authorId="2" dt="2026-01-02T00:00:00.000" idx="1"><p:pos x="10" y="10"/><p:text>Done</p:text><p:extLst><p:ext uri="{{C676402C-5697-4E1C-873F-D02D1690AC5C}}"><p15:threadingInfo xmlns:p15="{P15}" timeZoneBias="-120"><p15:parentCm authorId="1" idx="4"/></p15:threadingInfo></p:ext></p:extLst></p:cm></p:cmLst>"#
        )
        .into(),
    );
    lead(
        &mut parts,
        SLIDE,
        "rIdC",
        &format!("{OFFICE}/comments"),
        OLD,
        &format!("{kind}.comments+xml"),
    );
    parts.insert(
        "ppt/commentAuthors.xml".into(),
        format!(
            r#"{HEAD}<p:cmAuthorLst xmlns:p="{NS_P}"><p:cmAuthor id="1" name="سلمى" initials="س" lastIdx="6" clrIdx="0"/><p:cmAuthor id="2" name="Omar" initials="O" lastIdx="1" clrIdx="1"/></p:cmAuthorLst>"#
        )
        .into(),
    );
    lead(
        &mut parts,
        MAIN,
        "rIdA",
        &format!("{OFFICE}/commentAuthors"),
        "ppt/commentAuthors.xml",
        &format!("{kind}.commentAuthors+xml"),
    );
    parts
}

/// How MS-ODRAWXML 1.3.9.1 makes a number of a text.
fn hash(text: &str) -> u32 {
    let units = text.encode_utf16();
    units.fold(0, |n: u32, unit| {
        n.wrapping_mul(33).wrapping_add(unit.into())
    })
}

/// A comment on the first box, answered and resolved, and one on a word in
/// the second box.
fn newer() -> Parts {
    let mut parts = file();
    let body = |text: &str| {
        format!(
            r#"<p188:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="ar"/><a:t>{text}</a:t></a:r></a:p></p188:txBody>"#
        )
    };
    let page = r#"<pc:docMk/><pc:sldMk cId="987654" sldId="301"/>"#;
    parts.insert(
        NEW.into(),
        format!(
            r#"{HEAD}<p188:cmLst xmlns:a="{NS_A}" xmlns:r="{OFFICE}" xmlns:p188="{P188}"><p188:cm id="{ONE}" authorId="{SALMA}" status="resolved" created="2026-01-01T10:00:00.000"><ac:deMkLst xmlns:ac="{AC}"><pc:docMk xmlns:pc="{PC}"/><pc:sldMk xmlns:pc="{PC}" cId="987654" sldId="301"/><ac:spMk id="2" creationId="{{00000000-0000-0000-0000-000000000000}}"/></ac:deMkLst><p188:replyLst><p188:reply id="{ANSWER}" authorId="{OMAR}" created="2026-01-02T10:00:00.000">{}</p188:reply></p188:replyLst>{}</p188:cm><p188:cm id="{TWO}" authorId="{OMAR}" created="2026-01-03T10:00:00.000"><ac:txMkLst xmlns:ac="{AC}" xmlns:pc="{PC}">{page}<ac:spMk id="3" creationId="{{00000000-0000-0000-0000-000000000000}}"/><ac:txMk cp="0" len="4"><ac:context len="12" hash="{}"/></ac:txMk></ac:txMkLst><p188:pos x="100" y="200"/>{}</p188:cm></p188:cmLst>"#,
            body("تمّ"),
            body("هل هذا صحيح؟"),
            hash("المدّ والجزر"),
            body("Which word?")
        )
        .into(),
    );
    lead(
        &mut parts,
        SLIDE,
        "rIdC",
        &format!("{NEWER}/comments"),
        NEW,
        "application/vnd.ms-powerpoint.comments+xml",
    );
    put(
        &mut parts,
        SLIDE,
        "</p:cSld>",
        r#"<p:extLst><p:ext uri="{BB962C8B-B14F-4D97-AF65-F5344CB8AC3E}"><p14:creationId xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" val="987654"/></p:ext></p:extLst>"#,
    );
    put(
        &mut parts,
        SLIDE,
        "</p:sld>",
        &format!(
            r#"<p:extLst><p:ext uri="{{6950BFC3-D8DA-4A85-94F7-54DA5524770B}}"><p188:commentRel xmlns:p188="{P188}" r:id="rIdC"/></p:ext></p:extLst>"#
        ),
    );
    parts.insert(
        "ppt/authors.xml".into(),
        format!(
            r#"{HEAD}<p188:authorLst xmlns:a="{NS_A}" xmlns:r="{OFFICE}" xmlns:p188="{P188}"><p188:author id="{SALMA}" name="سلمى" initials="س" userId="salma" providerId="None"/><p188:author id="{OMAR}" name="Omar" initials="O" userId="omar" providerId="None"/></p188:authorLst>"#
        )
        .into(),
    );
    lead(
        &mut parts,
        MAIN,
        "rIdA",
        &format!("{NEWER}/authors"),
        "ppt/authors.xml",
        "application/vnd.ms-powerpoint.authors+xml",
    );
    parts
}

fn read(parts: &Parts) -> DeckSession {
    let deck = open(&zip_up(parts)).unwrap();
    let (s, _) = DeckSession::import(&deck, |_| panic!("a slide became a picture")).unwrap();
    assert!(s.slides().iter().all(|slide| slide.is_kept()));
    s
}

/// With `PPTX_OUT` set, CI checks it with the Open XML SDK.
fn save(name: &str, s: &DeckSession) -> Parts {
    let bytes = write_pptx_bytes(s).unwrap();
    if let Some(dir) = std::env::var_os("PPTX_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(std::path::Path::new(&dir).join(name), &bytes).unwrap();
    }
    unzip(&bytes)
}

fn comments(parts: &Parts) -> Vec<&String> {
    let all = parts.keys();
    all.filter(|path| path.starts_with("ppt/comments/"))
        .collect()
}

/// The other part with comments, and the path of its slide.
fn copy_of(parts: &Parts, first: &str) -> (String, String) {
    let all = comments(parts);
    assert_eq!(all.len(), 2, "{all:?}");
    let copy = all.into_iter().find(|path| *path != first).unwrap();
    let name = copy.rsplit('/').next().unwrap();
    let rels = parts
        .keys()
        .filter(|path| path.starts_with("ppt/slides/_rels/"))
        .find(|path| text(parts, path).contains(&format!("comments/{name}")))
        .unwrap();
    let slide = rels.replace("_rels/", "").replace(".rels", "");
    (text(parts, copy), slide)
}

fn values<'a>(xml: &'a str, before: &str) -> Vec<&'a str> {
    let found = xml.split(before).skip(1);
    found.map(|rest| rest.split('"').next().unwrap()).collect()
}

/// The number of a slide in the presentation.
fn number(parts: &Parts, slide: &str) -> String {
    let rels = text(parts, "ppt/_rels/presentation.xml.rels");
    let target = format!(r#"Target="{}""#, slide.strip_prefix("ppt/").unwrap());
    let rel = rels
        .split("<Relationship ")
        .find(|rel| rel.contains(&target))
        .unwrap();
    let id = values(rel, "Id=\"")[0];
    let main = text(parts, MAIN);
    let entry = main
        .split("<p:sldId ")
        .find(|entry| entry.contains(&format!(r#"r:id="{id}""#)))
        .unwrap();
    values(entry, "id=\"")[0].to_owned()
}

fn named(s: &DeckSession) -> Vec<(LossKind, Vec<usize>)> {
    let losses = s.losses().into_iter();
    losses.map(|loss| (loss.kind, loss.slides)).collect()
}

#[test]
fn comments_stay_as_they_were_when_their_slide_changes() {
    for (name, parts, part) in [("old", older(), OLD), ("new", newer(), NEW)] {
        let mut s = read(&parts);
        assert_eq!(save("comments-same.pptx", &s), parts);
        let id = s.slides()[0].elements[0].id;
        s.move_element(0, id, 10., 10.).unwrap();
        s.move_slide(0, 1).unwrap();
        s.set_slide_notes(1, "Notes".into()).unwrap();
        let saved = save(&format!("comments-{name}-edited.pptx"), &s);
        assert_ne!(saved[SLIDE], parts[SLIDE]);
        assert_eq!(saved[part], parts[part]);
        assert_eq!(comments(&saved).len(), 1);
        for authors in ["ppt/commentAuthors.xml", "ppt/authors.xml"] {
            assert_eq!(saved.get(authors), parts.get(authors));
        }
        assert_eq!(named(&s), []);
        // They go with their slide.
        s.delete_slide(1).unwrap();
        let saved = save(&format!("comments-{name}-gone.pptx"), &s);
        assert!(comments(&saved).is_empty());
        assert_eq!(named(&s), []);
    }
}

#[test]
fn comments_and_writers_follow_slide_history() {
    for (parts, part, authors, count) in [
        (older(), OLD, "ppt/commentAuthors.xml", 2),
        (newer(), NEW, "ppt/authors.xml", 3),
    ] {
        let mut s = read(&parts);
        assert_eq!(s.comment_count(0), count);
        assert_eq!(s.comment_count(1), 0);
        s.move_slide(0, 1).unwrap();
        let html = s.copy_slides(&[1]).unwrap().html;
        s.paste(1, &html, Design::Keep).unwrap();
        let saved = unzip(&write_pptx_bytes(&s).unwrap());
        let mut reopened = read(&saved);
        assert_eq!(comments(&saved).len(), 2);
        assert_eq!(reopened.comment_count(0), 0);
        for i in [1, 2] {
            assert_eq!(reopened.comment_count(i), count);
        }
        assert!(text(&saved, authors).contains("سلمى"));
        // The two saved slides now have distinct parts but share their writers.
        reopened.delete_slide(1).unwrap();
        let remaining = unzip(&write_pptx_bytes(&reopened).unwrap());
        assert_eq!(comments(&remaining).len(), 1);
        assert_eq!(remaining[authors], saved[authors]);
        assert_eq!(read(&remaining).comment_count(1), count);
        s.delete_slide(2).unwrap();
        let one = unzip(&write_pptx_bytes(&s).unwrap());
        assert_eq!(one[part], parts[part]);
        assert_eq!(one[authors], parts[authors]);
        s.delete_slide(1).unwrap();
        let gone = unzip(&write_pptx_bytes(&s).unwrap());
        assert!(comments(&gone).is_empty());
        assert!(!gone.contains_key(authors));
        assert!(!text(&gone, "[Content_Types].xml").contains(authors));
        assert!(!text(&gone, "[Content_Types].xml").contains(part));
        assert!(
            !text(&gone, "ppt/_rels/presentation.xml.rels")
                .contains(authors.strip_prefix("ppt/").unwrap())
        );
        assert!(s.undo());
        assert_eq!(s.comment_count(1), count);
        assert_eq!(unzip(&write_pptx_bytes(&s).unwrap()), one);
        assert!(s.redo());
        assert_eq!(unzip(&write_pptx_bytes(&s).unwrap()), gone);
    }
}

#[test]
fn a_copied_slide_has_its_own_older_comments() {
    let parts = older();
    let mut s = read(&parts);
    let copy = s.duplicate_slide(0).unwrap();
    s.move_slide(copy, 0).unwrap();
    let saved = save("comments-old-copied.pptx", &s);
    assert_eq!(saved[OLD], parts[OLD]);
    let (xml, _) = copy_of(&saved, OLD);
    assert!(xml.contains("راجع المواعيد") && xml.contains("Done"));
    // The writers go on counting, and the answer goes with its comment.
    assert!(xml.contains(r#"authorId="1" dt="2026-01-01T00:00:00.000" idx="7""#));
    assert!(xml.contains(r#"authorId="2" dt="2026-01-02T00:00:00.000" idx="2""#));
    assert!(xml.contains(r#"<p15:parentCm authorId="1" idx="7"/>"#));
    let authors = text(&saved, "ppt/commentAuthors.xml");
    assert_eq!(values(&authors, "lastIdx=\""), ["7", "2"]);
    assert_eq!(named(&s), []);
    // Once saved and opened again, nothing more changes.
    assert_eq!(save("comments-old-again.pptx", &read(&saved)), saved);
}

#[test]
fn a_copied_slide_has_its_own_newer_comments() {
    let parts = newer();
    let mut s = read(&parts);
    s.duplicate_slide(0).unwrap();
    s.duplicate_slide(2).unwrap();
    let saved = save("comments-new-copied.pptx", &s);
    assert_eq!(saved[NEW], parts[NEW]);
    assert_eq!(saved[SLIDE], parts[SLIDE]);
    let (xml, slide) = copy_of(&saved, NEW);
    // It names its own slide.
    let sheet = text(&saved, &slide);
    let own = values(
        &sheet,
        "<p14:creationId xmlns:p14=\"http://schemas.microsoft.com/office/powerpoint/2010/main\" val=\"",
    )[0];
    assert_ne!(own, "987654");
    let number = number(&saved, &slide);
    assert_ne!(number, "301");
    assert_eq!(values(&xml, "cId=\""), [own, own]);
    assert_eq!(values(&xml, "sldId=\""), [&number, &number]);
    assert!(sheet.contains("commentRel"));
    // Comments and answers have ids of their own, writers keep theirs.
    let mut ids: HashSet<&str> = [ONE, TWO, ANSWER].into();
    for id in values(&xml, "<p188:cm id=\"")
        .into_iter()
        .chain(values(&xml, "<p188:reply id=\""))
    {
        assert!(ids.insert(id), "{id}");
    }
    assert_eq!(ids.len(), 6);
    assert_eq!(values(&xml, "authorId=\""), [SALMA, OMAR, OMAR]);
    assert!(xml.contains(r#"status="resolved""#) && xml.contains("تمّ"));
    assert_eq!(xml.matches("<ac:spMk ").count(), 2);
    assert_eq!(saved["ppt/authors.xml"], parts["ppt/authors.xml"]);
    assert_eq!(named(&s), []);
    assert_eq!(save("comments-new-again.pptx", &read(&saved)), saved);
}

#[test]
fn a_comment_on_a_deleted_object_stays_on_the_slide() {
    let parts = newer();
    let mut s = read(&parts);
    let id = s.slides()[0].elements[0].id;
    let copy = s.duplicate_elements(0, &[id]).unwrap();
    assert_eq!(
        save("comments-twin.pptx", &s)[NEW],
        parts[NEW],
        "the copy of an object is not the one with the comment"
    );
    // Without the first one, the copy stands in for it.
    s.delete_element(0, id).unwrap();
    assert_eq!(save("comments-twin-left.pptx", &s)[NEW], parts[NEW]);
    s.delete_element(0, copy[0]).unwrap();
    let saved = save("comments-object-gone.pptx", &s);
    let xml = text(&saved, NEW);
    assert!(
        !xml.contains("deMkLst") && xml.contains("هل هذا صحيح؟"),
        "{xml}"
    );
    assert!(xml.contains(
        r#"<pc:docMk/><pc:sldMk cId="987654" sldId="301"/></pc:sldMkLst><p188:replyLst>"#
    ));
    assert!(xml.contains(r#"<ac:spMk id="3""#));
    while s.undo() {}
    assert_eq!(save("comments-undone.pptx", &s), parts);
}

fn say(s: &mut DeckSession, slide: usize, id: u64, text: &str) {
    let object = s.slides()[slide].element(id).unwrap();
    let ElementKind::Shape { paragraphs, .. } = &object.kind else {
        panic!("no text")
    };
    let new = TextParagraph::reconcile(paragraphs, text, 18., true).unwrap();
    s.set_shape_paragraphs(slide, id, new).unwrap();
}

/// The comment on a word of the second box, which has this text now.
fn on_word(text: &str, copied: bool) -> String {
    let parts = newer();
    let mut s = read(&parts);
    let at = if copied {
        s.duplicate_slide(0).unwrap()
    } else {
        0
    };
    let id = s.slides()[at].elements[1].id;
    say(&mut s, at, id, text);
    let saved = save("comments-word.pptx", &s);
    assert_eq!(named(&s), []);
    let xml = if copied {
        assert_eq!(saved[NEW], parts[NEW]);
        copy_of(&saved, NEW).0
    } else {
        self::text(&saved, NEW)
    };
    assert!(xml.contains("Which word?") && xml.contains(r#"<ac:spMk id="3""#));
    xml.split("<p188:cm ").nth(2).unwrap().to_owned()
}

#[test]
fn a_comment_on_a_word_follows_it() {
    for copied in [false, true] {
        // Typing behind the word, and before it.
        for (text, cp) in [("المدّ والجزر غدًا", 0), ("غدًا المدّ والجزر", 5)]
        {
            let xml = on_word(text, copied);
            let len = text.encode_utf16().count();
            let mark = format!(
                r#"<ac:txMk cp="{cp}" len="4"><ac:context len="{len}" hash="{}"/></ac:txMk></ac:txMkLst>"#,
                hash(text)
            );
            assert!(xml.contains(&mark), "{mark} {xml}");
        }
        // The word itself is another one, or gone: the comment is about the
        // object now, and says nothing about its text.
        for text in ["البحر والجزر", "والجزر", "م", ""] {
            let xml = on_word(text, copied);
            assert!(!xml.contains("txMk") && !xml.contains("context"), "{xml}");
            assert!(xml.contains("</ac:deMkLst><p188:pos "), "{xml}");
        }
    }
}

#[test]
fn a_comment_that_counts_in_an_unknown_way_goes_to_its_object() {
    let mut parts = newer();
    let xml = text(&parts, NEW).replace(
        &format!(r#"hash="{}""#, hash("المدّ والجزر")),
        r#"hash="77""#,
    );
    parts.insert(NEW.into(), xml.into());
    let mut s = read(&parts);
    let [first, second] = [0, 1].map(|i| s.slides()[0].elements[i].id);
    // Another object leaves it alone.
    say(&mut s, 0, first, "Tide tables");
    assert_eq!(save("comments-odd.pptx", &s)[NEW], parts[NEW]);
    say(&mut s, 0, second, "المدّ والجزر غدًا");
    assert!(!text(&save("comments-odd-2.pptx", &s), NEW).contains("txMk"));
}

#[test]
fn a_wrong_list_of_writers_gives_no_number_twice() {
    let mut parts = older();
    // The second slide has a higher number than the list says.
    let other = "ppt/comments/comment2.xml";
    let xml = text(&parts, OLD).replace(r#"idx="4""#, r#"idx="40""#);
    parts.insert(other.into(), xml.into());
    lead(
        &mut parts,
        "ppt/slides/slide2.xml",
        "rIdC",
        &format!("{OFFICE}/comments"),
        other,
        "application/vnd.openxmlformats-officedocument.presentationml.comments+xml",
    );
    let mut s = read(&parts);
    s.duplicate_slide(0).unwrap();
    let saved = save("comments-old-wrong-list.pptx", &s);
    assert!(text(&saved, "ppt/comments/comment3.xml").contains(r#"idx="41""#));
    assert!(text(&saved, "ppt/commentAuthors.xml").contains(r#"lastIdx="41""#));
}

#[test]
fn numbers_no_writer_can_have_do_no_harm() {
    for (list, comment) in [
        ("4294967295", "4"),
        ("6", "18446744073709551615"),
        ("6", "4294967295"),
        ("-1", "x"),
    ] {
        let mut parts = older();
        let authors = text(&parts, "ppt/commentAuthors.xml");
        let authors = authors.replace(r#"lastIdx="6""#, &format!(r#"lastIdx="{list}""#));
        parts.insert("ppt/commentAuthors.xml".into(), authors.into());
        let xml = text(&parts, OLD).replace(r#"idx="4""#, &format!(r#"idx="{comment}""#));
        parts.insert(OLD.into(), xml.into());
        let mut s = read(&parts);
        s.duplicate_slide(0).unwrap();
        // It was not valid before, so it is not kept for the check of files.
        let saved = unzip(&write_pptx_bytes(&s).unwrap());
        let (copy, _) = copy_of(&saved, OLD);
        let new: u32 = values(&copy, " idx=\"")[0].parse().unwrap();
        assert_ne!(new.to_string(), comment);
    }
}

#[test]
fn a_copied_task_has_changes_of_its_own() {
    let p223 = "http://schemas.microsoft.com/office/powerpoint/2022/08/main";
    let [made, undone] = [
        "{0A1B2C3D-0000-4000-8000-0000000000E1}",
        "{0A1B2C3D-0000-4000-8000-0000000000E2}",
    ];
    let mut parts = newer();
    let task = format!(
        r#"</p188:replyLst><p188:extLst><p:ext xmlns:p="{NS_P}" uri="{{504A1905-F514-4f6f-8877-14C23A59335A}}"><p223:taskDetails xmlns:p223="{p223}"><p223:history><p223:event time="2026-01-01T10:00:00.000" id="{made}"><p223:atrbtn authorId="{SALMA}"/><p223:anchr><p223:comment id="{ONE}"/></p223:anchr><p223:add/></p223:event><p223:event time="2026-01-01T11:00:00.000" id="{undone}"><p223:atrbtn authorId="{OMAR}"/><p223:undo id="{made}"/></p223:event></p223:history></p223:taskDetails></p:ext></p188:extLst>"#
    );
    let xml = text(&parts, NEW);
    let (head, rest) = xml.split_once("</p188:replyLst>").unwrap();
    let (words, rest) = rest.split_once("</p188:txBody>").unwrap();
    let task = task.replace("</p188:replyLst>", "");
    let xml = format!("{head}</p188:replyLst>{words}</p188:txBody>{task}{rest}");
    parts.insert(NEW.into(), xml.into());
    let mut s = read(&parts);
    s.duplicate_slide(0).unwrap();
    let saved = save("comments-task.pptx", &s);
    assert_eq!(saved[NEW], parts[NEW]);
    let (copy, _) = copy_of(&saved, NEW);
    for id in [made, undone, ONE] {
        assert!(!copy.contains(id), "{copy}");
    }
    let event = values(&copy, r#"<p223:event time="2026-01-01T10:00:00.000" id=""#)[0];
    assert_eq!(values(&copy, "<p223:undo id=\""), [event]);
    let comment = values(&copy, "<p188:cm id=\"")[0];
    assert_eq!(values(&copy, "<p223:comment id=\""), [comment]);
    assert_eq!(values(&copy, "<p223:atrbtn authorId=\""), [SALMA, OMAR]);
}

#[test]
fn comments_that_can_not_come_along_are_named() {
    for (name, parts) in [("old", older()), ("new", newer())] {
        let from = read(&parts);
        let html = from.copy_slides(&[0]).unwrap().html;
        for design in [Design::Keep, Design::Target] {
            let mut to = read(&file());
            to.paste(0, &html, design).unwrap();
            assert_eq!(to.comment_count(1), 0);
            let saved = save(&format!("comments-{name}-pasted-{design:?}.pptx"), &to);
            assert!(comments(&saved).is_empty());
            // Nothing leads to comments that are not there.
            assert!(!saved.iter().any(|(path, data)| {
                path.ends_with(".xml") && String::from_utf8_lossy(data).contains("commentRel")
            }));
            assert_eq!(named(&to), [(LossKind::Comments, vec![2])], "{design:?}");
        }
    }
}

#[test]
fn discussion_history_and_invalid_edits() {
    let mut s = read(&file());
    let before = s.revision();
    assert!(s.add_comment(0, "", "empty author", 1., 2.).is_err());
    assert!(s.add_comment(0, "Reviewer", " ", 1., 2.).is_err());
    assert!(
        s.add_comment(0, "Reviewer", "bad pin", f32::NAN, 2.)
            .is_err()
    );
    assert!(s.delete_comment(0, 0, 0).is_err());
    assert_eq!(s.revision(), before);
    s.add_comment(0, "علي", "مراجعة", 60., 80.).unwrap();
    s.reply_comment(0, 0, "Anne", "Yes").unwrap();
    s.edit_comment(0, 0, 1, "Yes & نعم").unwrap();
    s.resolve_comment(0, 0, true).unwrap();
    s.resolve_comment(0, 0, false).unwrap();
    s.delete_comment(0, 0, 1).unwrap();
    s.delete_comment(0, 0, 0).unwrap();
    assert_eq!(s.comment_count(0), 0);
    assert!(s.undo());
    assert_eq!(s.comment_count(0), 1);
    assert!(s.undo());
    assert_eq!(s.comments(0)[0].replies[0].text, "Yes & نعم");
    assert!(s.undo());
    assert!(s.comments(0)[0].resolved);
    assert!(s.undo());
    assert!(!s.comments(0)[0].resolved);
    assert!(s.undo());
    assert_eq!(s.comments(0)[0].replies[0].text, "Yes");
    assert!(s.undo());
    assert!(s.undo());
    assert_eq!(s.comment_count(0), 0);
    for _ in 0..7 {
        assert!(s.redo());
    }
    assert_eq!(s.comment_count(0), 0);
}

#[test]
fn classic_conversation_can_be_edited_then_resolved() {
    let parts = older();
    let mut s = read(&parts);
    let thread = &s.comments(0)[0];
    assert_eq!(thread.post.author, "سلمى");
    assert_eq!(thread.replies[0].author, "Omar");
    s.edit_comment(0, 0, 0, "المواعيد <2027>").unwrap();
    s.edit_comment(0, 0, 1, "Done & checked").unwrap();
    let edited = save("comments-classic-edit.pptx", &s);
    assert!(text(&edited, OLD).contains("parentCm"));
    assert_eq!(
        edited["ppt/commentAuthors.xml"],
        parts["ppt/commentAuthors.xml"]
    );
    let mut s = read(&edited);
    assert_eq!(s.comments(0)[0].post.text, "المواعيد <2027>");
    s.resolve_comment(0, 0, true).unwrap();
    let promoted = save("comments-classic-resolved.pptx", &s);
    let reopened = read(&promoted);
    let c = &reopened.comments(0)[0];
    assert!(c.resolved);
    assert_eq!(c.replies[0].text, "Done & checked");
    assert_eq!(c.post.created, "2026-01-01T00:00:00.000");
    assert!((c.x - 10. / 6.).abs() < 0.001);
    assert!(!promoted.contains_key(OLD));
    assert!(!promoted.contains_key("ppt/commentAuthors.xml"));
}

#[test]
fn modern_edits_preserve_anchors_and_other_writers() {
    let mut s = read(&newer());
    assert_eq!(s.comments(0).len(), 2);
    assert!(s.comments(0)[0].resolved);
    s.resolve_comment(0, 0, false).unwrap();
    s.edit_comment(0, 0, 1, "موافق\nApproved").unwrap();
    s.reply_comment(0, 0, "Ali & عمر", "Thanks!").unwrap();
    s.edit_comment(0, 1, 0, "New wording").unwrap();
    let edited = save("comments-replies.pptx", &s);
    let xml = text(&edited, NEW);
    assert!(xml.contains(ONE) && xml.contains(ANSWER) && xml.contains("txMk"));
    let mut s = read(&edited);
    let thread = &s.comments(0)[0];
    assert!(!thread.resolved);
    assert_eq!(thread.replies[0].text, "موافق\nApproved");
    assert_eq!(thread.replies[1].author, "Ali & عمر");
    assert_eq!(s.comments(0)[1].post.text, "New wording");
    s.delete_comment(0, 0, 1).unwrap();
    s.delete_comment(0, 1, 0).unwrap();
    let mut s = read(&save("comments-one-left.pptx", &s));
    assert_eq!(s.comments(0)[0].replies[0].text, "Thanks!");
    s.delete_comment(0, 0, 0).unwrap();
    let empty = save("comments-all-deleted.pptx", &s);
    assert!(comments(&empty).is_empty());
    assert!(!text(&empty, SLIDE).contains("commentRel"));
    assert!(!empty.contains_key("ppt/authors.xml"));
}

#[test]
fn new_pins_are_independent_on_copied_slides() {
    let mut s = read(&file());
    s.add_comment(0, "Fatima", "Part A\nالجزء الأول", 120.5, 90.)
        .unwrap();
    s.reply_comment(0, 0, "Robert", "OK").unwrap();
    let copy = s.duplicate_slide(0).unwrap();
    s.resolve_comment(copy, 0, true).unwrap();
    let parts = save("comments-new-pins.pptx", &s);
    let s = read(&parts);
    assert_eq!(comments(&parts).len(), 2);
    assert!(!s.comments(0)[0].resolved);
    let c = &s.comments(copy)[0];
    assert!(c.resolved);
    assert_eq!(c.post.text, "Part A\nالجزء الأول");
    assert_eq!(c.replies[0].author, "Robert");
    assert!((c.x - 120.5).abs() < 0.001 && (c.y - 90.).abs() < 0.001);
}

#[test]
fn odp_annotations_can_be_edited_and_saved_again() {
    use shara2e7_core::write::write_odp_bytes;
    let mut s = read(&file());
    s.add_comment(0, "اسم", "سؤال & answer", 80., 120.).unwrap();
    s.reply_comment(0, 0, "M", "Agreed").unwrap();
    s.resolve_comment(0, 0, true).unwrap();
    let bytes = write_odp_bytes(&s, None).unwrap();
    let import = |bytes: &[u8]| {
        DeckSession::import(&open(bytes).unwrap(), |_| panic!("unexpected raster"))
            .unwrap()
            .0
    };
    let mut s = import(&bytes);
    let old = s.slides().to_vec();
    let c = &s.comments(0)[0];
    assert_eq!(c.post.author, "اسم");
    assert_eq!(c.post.text, "سؤال & answer");
    assert_eq!(c.replies[0].text, "Agreed");
    assert!(c.resolved && (c.y - 120.).abs() < 0.001);
    s.edit_comment(0, 0, 0, "Corrected").unwrap();
    s.delete_comment(0, 0, 1).unwrap();
    let saved = write_odp_bytes(&s, Some((&bytes, &old))).unwrap();
    let s = import(&saved);
    assert_eq!(s.comment_count(0), 1);
    assert_eq!(s.comments(0)[0].post.text, "Corrected");
}

#[test]
fn a_slide_can_keep_both_generations_of_comments() {
    let legacy = older();
    let mut s = read(&legacy);
    s.add_comment(0, "New writer", "A separate thread", 300., 240.)
        .unwrap();
    let both = save("comments-both.pptx", &s);
    assert_eq!(both[OLD], legacy[OLD]);
    assert_eq!(comments(&both).len(), 2);
    let mut opened = read(&both);
    assert_eq!(opened.comment_count(0), 3);
    let modern = opened
        .comments(0)
        .iter()
        .position(|c| c.post.author == "New writer")
        .unwrap();
    opened.delete_comment(0, modern, 0).unwrap();
    let only_old = save("comments-legacy-left.pptx", &opened);
    assert_eq!(only_old[OLD], legacy[OLD]);
    assert!(!only_old.contains_key("ppt/authors.xml"));
    assert_eq!(read(&only_old).comment_count(0), 2);
}
