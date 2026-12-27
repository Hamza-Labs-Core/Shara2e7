#![cfg(not(target_arch = "wasm32"))]
// SPDX-License-Identifier: MPL-2.0
//! A table keeps its style, merged cells, borders and margins: when something
//! else in it is edited, and when it goes to another presentation.
use samples::{Page, Parts, deck, frame, png, text, unzip, zip_up};
use shara2e7_core::{
    edit::{Arrived, DeckSession, Design, SlideAspect, TableEdit},
    loss::LossKind,
    open,
    write::write_pptx_bytes,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const SLIDE: &str = "ppt/slides/slide1.xml";
const STYLES: &str = "ppt/tableStyles.xml";
const OWN: &str = "{A1B2C3D4-0000-4000-8000-00000000BEEF}";
const URI: &str = "http://schemas.openxmlformats.org/drawingml/2006/table";

fn cell(more: &str, words: &str, pr: &str) -> String {
    format!(
        r#"<a:tc{more}><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US" sz="1400"/><a:t>{words}</a:t></a:r></a:p></a:txBody>{pr}</a:tc>"#
    )
}

/// Borders on all sides and one across, margins, turned text at the bottom.
const LOOK: &str = r#"<a:tcPr marL="180000" marR="36000" marT="72000" marB="18000" vert="vert270" anchor="b" anchorCtr="1" horzOverflow="overflow"><a:lnL w="38100" cap="flat" cmpd="dbl" algn="ctr"><a:solidFill><a:schemeClr val="accent2"/></a:solidFill><a:prstDash val="dash"/></a:lnL><a:lnR w="0"><a:noFill/></a:lnR><a:lnT w="12700"><a:solidFill><a:srgbClr val="112233"/></a:solidFill></a:lnT><a:lnB w="12700"><a:solidFill><a:srgbClr val="445566"/></a:solidFill></a:lnB><a:lnTlToBr w="6350"><a:solidFill><a:srgbClr val="778899"/></a:solidFill></a:lnTlToBr><a:solidFill><a:schemeClr val="accent1"><a:lumMod val="40000"/></a:schemeClr></a:solidFill></a:tcPr>"#;

fn table(style: &str, rtl: bool) -> String {
    let rtl = if rtl { r#" rtl="1""# } else { "" };
    let plain = |words: &str| cell("", words, "<a:tcPr/>");
    let row = |cells: [String; 3]| format!(r#"<a:tr h="381000">{}</a:tr>"#, cells.concat());
    format!(
        r#"<a:tbl><a:tblPr{rtl} firstRow="1" firstCol="1" lastRow="1" lastCol="1" bandRow="1" bandCol="1"><a:effectLst><a:outerShdw blurRad="50800" dist="38100"><a:prstClr val="black"/></a:outerShdw></a:effectLst><a:tableStyleId>{style}</a:tableStyleId></a:tblPr><a:tblGrid>{}</a:tblGrid>{}{}{}</a:tbl>"#,
        r#"<a:gridCol w="1524000"/>"#.repeat(3),
        row([plain("Port"), plain("ميناء"), plain("Riders")]),
        row([
            cell(r#" rowSpan="2" gridSpan="2""#, "Both", LOOK),
            cell(r#" rowSpan="2" hMerge="1""#, "", LOOK),
            cell("", "20", LOOK),
        ]),
        row([
            cell(r#" gridSpan="2" vMerge="1""#, "", LOOK),
            cell(r#" hMerge="1" vMerge="1""#, "", LOOK),
            plain("30"),
        ]),
    )
}

/// A style of one's own, with `fill` behind the headings.
fn list(id: &str, fill: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><a:tblStyleLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" def="{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}"><a:tblStyle styleId="{id}" styleName="Harbour"><a:wholeTbl><a:tcTxStyle><a:fontRef idx="minor"/><a:schemeClr val="dk1"/></a:tcTxStyle><a:tcStyle><a:tcBdr/><a:fill><a:noFill/></a:fill></a:tcStyle></a:wholeTbl><a:firstRow><a:tcTxStyle b="on"><a:fontRef idx="minor"/><a:schemeClr val="lt1"/></a:tcTxStyle><a:tcStyle><a:tcBdr/><a:fill><a:solidFill>{fill}</a:solidFill></a:fill></a:tcStyle></a:firstRow></a:tblStyle></a:tblStyleLst>"#
    )
}

const ACCENT: &str = r#"<a:schemeClr val="accent1"/>"#;

/// One slide with a table, and the list of styles.
fn file(style: &str, list: Option<String>, rtl: bool) -> Parts {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let page = Page {
        name: "styled",
        objects: frame(2, "Ports", [60, 60, 480, 120], URI, &table(style, rtl)),
        ..Default::default()
    };
    let blank = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
    let mut parts = deck(&write_pptx_bytes(&blank).unwrap(), &[page]);
    if let Some(list) = list {
        parts.insert(STYLES.into(), list.into_bytes());
    }
    parts
}

/// The same file in other colours, with its own list of styles.
fn elsewhere(list: Option<String>) -> Parts {
    let mut parts = file(OWN, list, false);
    let theme = text(&parts, "ppt/theme/theme1.xml").replace("AA3366", "33AA66");
    parts.insert("ppt/theme/theme1.xml".into(), theme.into_bytes());
    let slide = text(&parts, SLIDE);
    let (start, end) = (
        slide.find("<p:graphicFrame>").unwrap(),
        slide.find("</p:graphicFrame>").unwrap() + "</p:graphicFrame>".len(),
    );
    let slide = slide[..start].to_owned() + &slide[end..];
    parts.insert(SLIDE.into(), slide.into_bytes());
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

fn copied(s: &DeckSession, slides: bool) -> String {
    if slides {
        return s.copy_slides(&[0]).unwrap().html;
    }
    let ids: Vec<_> = s.slides()[0].elements.iter().map(|el| el.id).collect();
    s.copy_elements(0, &ids).unwrap().html
}

/// The number of the style of the table on a slide.
fn style_of(parts: &Parts, slide: &str) -> String {
    let xml = text(parts, slide);
    let (_, rest) = xml.split_once("<a:tableStyleId>").unwrap();
    rest.split('<').next().unwrap().to_owned()
}

/// What the list says about a style.
fn described(parts: &Parts, id: &str) -> Option<String> {
    let list = text(parts, STYLES);
    assert!(roxmltree::Document::parse(&list).is_ok());
    let at = list.find(&format!(r#"styleId="{id}""#))?;
    let rest = &list[at..];
    Some(rest[..rest.find("</a:tblStyle>").unwrap()].to_owned())
}

fn styles(parts: &Parts) -> usize {
    text(parts, STYLES).matches("<a:tblStyle ").count()
}

fn names_the_loss(s: &DeckSession) -> bool {
    s.losses()
        .iter()
        .any(|loss| loss.kind == LossKind::TableStyles)
}

#[test]
fn only_the_edited_word_of_a_table_changes() {
    for rtl in [false, true] {
        let parts = file(OWN, Some(list(OWN, ACCENT)), rtl);
        let mut s = read(&parts);
        let id = s.slides()[0].elements[0].id;
        s.set_table_cell_text(0, id, 1, 0, "Both ports".into(), false)
            .unwrap();
        let saved = save(&format!("table-word-{rtl}.pptx"), &s);
        let word = |xml: String| xml.replace("<a:t>Both</a:t>", "<a:t>Both ports</a:t>");
        let (was, now) = (word(text(&parts, SLIDE)), text(&saved, SLIDE));
        // The row can be higher now, and nothing else is different.
        let table = |xml: &str| {
            let xml = &xml[xml.find("<a:tblPr").unwrap()..xml.find("</a:tbl>").unwrap()];
            let mut parts = xml.split(r#"<a:tr h=""#);
            let first = parts.next().unwrap().to_owned();
            let rows = parts.map(|row| row.split_once('"').unwrap().1.to_owned());
            std::iter::once(first).chain(rows).collect::<Vec<_>>()
        };
        assert_eq!(table(&was), table(&now));
        assert_eq!(text(&parts, STYLES), text(&saved, STYLES));
        assert!(!names_the_loss(&s));
    }
}

#[test]
fn new_rows_and_columns_have_the_borders_and_margins_beside_them() {
    let mut s = read(&file(OWN, Some(list(OWN, ACCENT)), false));
    let id = s.slides()[0].elements[0].id;
    for edit in [
        TableEdit::AddRows {
            at: 2,
            count: 1,
            like: 1,
        },
        TableEdit::AddColumns {
            at: 3,
            count: 1,
            like: 2,
        },
    ] {
        s.edit_table(0, id, edit).unwrap();
    }
    let saved = save("table-grown.pptx", &s);
    let xml = text(&saved, SLIDE);
    // Five cells had them. The new row has four, and the new column one more
    // beside "20".
    assert_eq!(xml.matches(LOOK).count(), 5 + 3 + 2);
    assert!(xml.contains(r#"rowSpan="3" gridSpan="2""#));
    assert_eq!(style_of(&saved, SLIDE), OWN);
}

#[test]
fn a_table_brings_its_style_to_another_presentation() {
    let from = read(&file(OWN, Some(list(OWN, ACCENT)), false));
    for slides in [false, true] {
        let html = copied(&from, slides);
        let mut s = read(&elsewhere(None));
        // Twice, and still one style.
        for _ in 0..2 {
            s.paste(0, &html, Design::Target).unwrap();
        }
        assert!(!names_the_loss(&s));
        let saved = save(&format!("table-target-{slides}.pptx"), &s);
        let slide = if slides {
            "ppt/slides/slide2.xml"
        } else {
            SLIDE
        };
        assert_eq!(style_of(&saved, slide), OWN);
        assert_eq!(styles(&saved), 1);
        // It follows the colours of the presentation it is in now.
        assert!(described(&saved, OWN).unwrap().contains(ACCENT));
        assert!(text(&saved, slide).contains(r#"marL="180000""#));
        // Saved again, it is all still there.
        let again = save(&format!("table-target-{slides}-2.pptx"), &read(&saved));
        assert_eq!(text(&again, STYLES), text(&saved, STYLES));
    }
}

#[test]
fn a_table_that_keeps_its_colours_has_them_in_its_style() {
    let from = read(&file(OWN, Some(list(OWN, ACCENT)), false));
    let mut s = read(&elsewhere(Some(list(OWN, ACCENT))));
    let html = copied(&from, false);
    for _ in 0..2 {
        s.paste(0, &html, Design::Keep).unwrap();
    }
    assert!(!names_the_loss(&s));
    let saved = save("table-keep.pptx", &s);
    let id = style_of(&saved, SLIDE);
    assert_ne!(id, OWN);
    let style = described(&saved, &id).unwrap();
    assert!(style.contains(r#"<a:srgbClr val="AA3366"/>"#));
    assert!(!style.contains("schemeClr"));
    // The one that was there stays, and both tables share the new one.
    assert!(described(&saved, OWN).unwrap().contains(ACCENT));
    assert_eq!(styles(&saved), 2);
    assert_eq!(text(&saved, SLIDE).matches(&id).count(), 2);

    // A whole slide comes with its own theme, so its style stays as it is.
    let mut s = read(&elsewhere(None));
    s.paste(0, &copied(&from, true), Design::Keep).unwrap();
    let saved = save("table-keep-slide.pptx", &s);
    assert_eq!(style_of(&saved, "ppt/slides/slide2.xml"), OWN);
    assert!(described(&saved, OWN).unwrap().contains(ACCENT));
}

#[test]
fn two_styles_with_one_number_stay_apart() {
    let red = r#"<a:srgbClr val="FF0000"/>"#;
    let blue = r#"<a:srgbClr val="0000FF"/>"#;
    let from = read(&file(OWN, Some(list(OWN, red)), false));
    for slides in [false, true] {
        let mut s = read(&elsewhere(Some(list(OWN, blue))));
        s.paste(0, &copied(&from, slides), Design::Keep).unwrap();
        let saved = save(&format!("table-twins-{slides}.pptx"), &s);
        let slide = if slides {
            "ppt/slides/slide2.xml"
        } else {
            SLIDE
        };
        let id = style_of(&saved, slide);
        assert_ne!(id, OWN);
        assert!(described(&saved, &id).unwrap().contains(red));
        assert!(described(&saved, OWN).unwrap().contains(blue));
    }
}

#[test]
fn a_presentation_without_a_list_gets_one() {
    let from = read(&file(OWN, Some(list(OWN, ACCENT)), false));
    let mut parts = elsewhere(None);
    parts.remove(STYLES);
    for (part, tag) in [
        ("ppt/_rels/presentation.xml.rels", "<Relationship "),
        ("[Content_Types].xml", "<Override "),
    ] {
        let xml = text(&parts, part);
        let at = xml.find("tableStyles.xml").unwrap();
        let start = xml[..at].rfind(tag).unwrap();
        let end = at + xml[at..].find("/>").unwrap() + 2;
        parts.insert(
            part.into(),
            (xml[..start].to_owned() + &xml[end..]).into_bytes(),
        );
    }
    let mut s = read(&parts);
    s.paste(0, &copied(&from, false), Design::Target).unwrap();
    let saved = save("table-no-list.pptx", &s);
    assert!(described(&saved, OWN).is_some());
    assert!(text(&saved, "ppt/_rels/presentation.xml.rels").contains("tableStyles.xml"));
    assert!(text(&saved, "[Content_Types].xml").contains("/ppt/tableStyles.xml"));
}

const LIST_RELS: &str = "ppt/_rels/tableStyles.xml.rels";

/// A table with a picture behind it.
fn pictured() -> Parts {
    let back = r#"styleName="Harbour"><a:tblBg><a:fill><a:blipFill xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><a:blip r:embed="rId7"/><a:stretch><a:fillRect/></a:stretch></a:blipFill></a:fill></a:tblBg>"#;
    let mut parts = file(
        OWN,
        Some(list(OWN, ACCENT).replace(r#"styleName="Harbour">"#, back)),
        false,
    );
    parts.insert("ppt/media/image9.png".into(), png(9));
    parts.insert(
        LIST_RELS.into(),
        br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId7" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image9.png"/></Relationships>"#.to_vec(),
    );
    let types = text(&parts, "[Content_Types].xml");
    if !types.contains(r#"Extension="png""#) {
        let types = types.replace(
            "</Types>",
            r#"<Default Extension="png" ContentType="image/png"/></Types>"#,
        );
        parts.insert("[Content_Types].xml".into(), types.into_bytes());
    }
    parts
}

#[test]
fn a_picture_behind_a_table_is_left_out_and_named() {
    // There, gone, and with a list of relationships that cannot be read.
    for (name, there) in [("there", true), ("gone", false), ("damaged", false)] {
        let mut parts = pictured();
        match name {
            "gone" => {
                parts.remove("ppt/media/image9.png");
            }
            "damaged" => {
                parts.insert(LIST_RELS.into(), b"<Relationships".to_vec());
            }
            _ => {}
        }
        let from = read(&parts);
        for (slides, design) in [
            (false, Design::Keep),
            (false, Design::Target),
            (true, Design::Keep),
            (true, Design::Target),
        ] {
            let mut s = read(&elsewhere(None));
            s.paste(0, &copied(&from, slides), design).unwrap();
            assert_eq!(names_the_loss(&s), there, "{name} {slides} {design:?}");
            assert!(s.undo());
            assert!(!names_the_loss(&s));
        }
        let mut s = read(&elsewhere(None));
        s.paste(0, &copied(&from, false), Design::Target).unwrap();
        let saved = save(&format!("table-picture-{name}.pptx"), &s);
        let style = described(&saved, OWN).unwrap();
        assert!(!style.contains("blip") && !style.contains("r:embed"));
        assert!(style.contains("<a:tblBg></a:tblBg>") && style.contains(ACCENT));
        assert!(!saved.contains_key(LIST_RELS));
        let picture = png(9);
        assert!(!saved.values().any(|part| *part == picture));
    }
}

#[test]
fn a_file_keeps_the_picture_behind_its_own_table() {
    let parts = pictured();
    let mut s = read(&parts);
    let html = copied(&s, false);
    s.paste(0, &html, Design::Keep).unwrap();
    assert!(!names_the_loss(&s));
    let saved = written(&s);
    assert_eq!(saved[LIST_RELS], parts[LIST_RELS]);
    assert!(
        described(&saved, OWN)
            .unwrap()
            .contains(r#"r:embed="rId7""#)
    );
}

#[test]
fn a_damaged_list_of_relationships_does_not_stop_the_save() {
    let mut parts = elsewhere(None);
    parts.insert(LIST_RELS.into(), b"<Relationships".to_vec());
    let mut s = read(&parts);
    s.paste(0, &copied(&read(&pictured()), false), Design::Target)
        .unwrap();
    let saved = written(&s);
    assert!(described(&saved, OWN).is_some());
    assert_eq!(saved[LIST_RELS], parts[LIST_RELS]);
}

#[test]
fn a_style_the_file_does_not_describe_is_named_when_its_colours_change() {
    let medium = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}";
    let plain = "{2D5ABB26-0587-4C30-8999-92F81FD0307C}";
    for (id, design, named) in [
        (medium, Design::Keep, true),
        (medium, Design::Target, false),
        (plain, Design::Keep, false),
    ] {
        let from = read(&file(id, None, false));
        let mut s = read(&elsewhere(None));
        let Arrived::Objects(ids) = s.paste(0, &copied(&from, false), design).unwrap() else {
            panic!("no table")
        };
        assert_eq!(names_the_loss(&s), named, "{id} {design:?}");
        assert_eq!(style_of(&save("table-known.pptx", &s), SLIDE), id);
        s.delete_elements(0, &ids).unwrap();
        assert!(!names_the_loss(&s));
    }
}

#[test]
fn a_table_that_is_undone_leaves_nothing_behind() {
    let from = read(&pictured());
    for slides in [false, true] {
        for design in [Design::Keep, Design::Target] {
            let mut s = read(&elsewhere(None));
            let was = written(&s);
            s.paste(0, &copied(&from, slides), design).unwrap();
            assert!(written(&s) != was);
            assert!(s.undo());
            assert!(written(&s) == was);
        }
    }
}

#[test]
fn a_table_that_comes_back_finds_its_style() {
    let mut home = read(&file(OWN, Some(list(OWN, ACCENT)), false));
    let mut away = read(&elsewhere(None));
    away.paste(0, &copied(&home, false), Design::Target)
        .unwrap();
    let away = read(&written(&away));
    home.paste(0, &copied(&away, false), Design::Target)
        .unwrap();
    let saved = save("table-back.pptx", &home);
    assert_eq!(styles(&saved), 1);
    assert_eq!(text(&saved, SLIDE).matches(OWN).count(), 2);
}

fn written(s: &DeckSession) -> Parts {
    unzip(&write_pptx_bytes(s).unwrap())
}

#[test]
fn edited_cell_properties_and_style_survive_reopening() {
    use shara2e7_core::edit::CellEdit;
    let mut s = read(&file(OWN, Some(list(OWN, ACCENT)), false));
    let id = s.slides()[0].elements[0].id;
    for change in [
        CellEdit::Margins([1., 2., 3., 4.]),
        CellEdit::Borders(true),
        CellEdit::Anchor("ctr"),
        CellEdit::Shade(Some([17, 34, 51, 255])),
    ] {
        s.edit_table(0, id, TableEdit::Format((0, 0), (0, 1), change))
            .unwrap();
    }
    let saved = written(&s);
    let xml = text(&saved, SLIDE);
    for part in [
        r#"marL="9525""#,
        r#"marB="38100""#,
        r#"anchor="ctr""#,
        r#"<a:lnR w="12700""#,
        "112233",
        OWN,
    ] {
        assert!(xml.contains(part), "{part}");
    }
    let reopened = read(&saved);
    assert_eq!(text(&written(&reopened), SLIDE), xml);
}

#[test]
fn merge_and_split_preserve_words_and_history() {
    let mut s = read(&file(OWN, None, false));
    let id = s.slides()[0].elements[0].id;
    s.edit_table(0, id, TableEdit::Merge((0, 0), (0, 2)))
        .unwrap();
    assert!(text(&written(&s), SLIDE).contains(r#"gridSpan="3""#));
    s.edit_table(0, id, TableEdit::Split((0, 1))).unwrap();
    assert!(s.undo());
    assert_eq!(s.slides()[0].elements[0].kind.cell(0, 2), (0, 0));
    assert!(s.redo());
    let saved = written(&s);
    assert!(text(&saved, SLIDE).contains("Riders"));
    assert_eq!(read(&saved).slides()[0].elements[0].kind.cell(0, 2), (0, 2));
}

#[test]
fn first_column_is_on_the_right_in_arabic() {
    let mut s = read(&file(OWN, None, true));
    let el = &s.slides()[0].elements[0];
    let id = el.id;
    assert!(el.kind.cell_box((0, 0)).unwrap().x > el.kind.cell_box((0, 2)).unwrap().x);
    s.edit_table(0, id, TableEdit::Toggle("firstCol")).unwrap();
    assert!(text(&written(&s), SLIDE).contains(r#"firstCol="0""#));
    assert!(s.undo());
    assert!(text(&written(&s), SLIDE).contains(r#"firstCol="1""#));
}
