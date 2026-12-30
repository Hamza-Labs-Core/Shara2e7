// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! Presentations with far more slides than a talk needs still open, take an
//! edit and are saved, and a file with too many is refused.
use samples::{Page, Parts, deck, line, shape, text, unzip, zip_up};
use shara2e7_core::{
    Box2,
    edit::{
        DeckSession, ElementKind, ImageFormat, ShapeKind, SlideAspect, SlideLayoutKind,
        TextParagraph,
    },
    open,
    write::{write_fodp_bytes, write_odp_bytes, write_pptx_bytes},
};
use std::collections::BTreeMap;

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

/// The most slides a presentation can have.
const MOST: usize = 2048;
/// A large deck that people do have.
const MANY: usize = 1050;
/// One with a table on each slide.
const TABLES: usize = 1000;

const NAMES: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" xmlns:xlink="http://www.w3.org/1999/xlink""#;

fn blank() -> DeckSession {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn pptx(count: usize) -> Parts {
    let pages: Vec<_> = (0..count)
        .map(|i| Page {
            objects: shape(2, [40, 40, 400, 80], "", &line(&format!("Item {i}"))),
            notes: "Say it",
            ..Default::default()
        })
        .collect();
    deck(&write_pptx_bytes(&blank()).unwrap(), &pages)
}

fn odp(count: usize) -> Vec<u8> {
    blank();
    let mut styles = String::new();
    let mut pages = String::new();
    for i in 0..count {
        // LibreOffice gives every page and object a style of its own too.
        styles += &format!(
            r##"<style:style style:name="gr{i}" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#{:06x}" draw:stroke="none"/></style:style>"##,
            i + 1
        );
        pages += &format!(
            r##"<draw:page draw:name="page{i}" draw:master-page-name="Default"><draw:rect draw:name="Box{i}" draw:style-name="gr{i}" svg:x="1cm" svg:y="1cm" svg:width="8cm" svg:height="3cm"><text:p>Item {i}</text:p></draw:rect><draw:a xlink:type="simple" xlink:href="#page{}"><draw:rect draw:name="Next{i}" draw:style-name="gr{i}" svg:x="1cm" svg:y="6cm" svg:width="4cm" svg:height="2cm"/></draw:a></draw:page>"##,
            (i + 1) % count
        );
    }
    packed(&styles, &pages)
}

/// Pages with so many cells that together they are over 100,000 nodes of XML.
fn tables(count: usize) -> Vec<u8> {
    blank();
    let cell = "<table:table-cell><text:p><text:span>7</text:span></text:p></table:table-cell>";
    let row = format!("<table:table-row>{}</table:table-row>", cell.repeat(5));
    let table = format!(
        r#"<table:table><table:table-column table:number-columns-repeated="5"/>{}</table:table>"#,
        row.repeat(5)
    );
    let pages: String = (0..count)
        .map(|i| {
            format!(
                r#"<draw:page draw:name="page{i}" draw:master-page-name="Default"><draw:rect svg:x="1cm" svg:y="1cm" svg:width="8cm" svg:height="2cm"><text:p>Item {i}</text:p></draw:rect><draw:frame svg:x="1cm" svg:y="4cm" svg:width="20cm" svg:height="8cm">{table}</draw:frame></draw:page>"#
            )
        })
        .collect();
    packed("", &pages)
}

fn packed(styles: &str, pages: &str) -> Vec<u8> {
    let content = format!(
        r#"<office:document-content {NAMES} office:version="1.3"><office:automatic-styles>{styles}</office:automatic-styles><office:body><office:presentation>{pages}</office:presentation></office:body></office:document-content>"#
    );
    let styles = format!(
        r#"<office:document-styles {NAMES} office:version="1.3"><office:styles/><office:automatic-styles><style:page-layout style:name="L"><style:page-layout-properties fo:page-width="28cm" fo:page-height="15.75cm"/></style:page-layout></office:automatic-styles><office:master-styles><style:master-page style:name="Default" style:page-layout-name="L"/></office:master-styles></office:document-styles>"#
    );
    zip_up(&BTreeMap::from([
        (
            "mimetype".to_owned(),
            b"application/vnd.oasis.opendocument.presentation".to_vec(),
        ),
        ("content.xml".to_owned(), content.into_bytes()),
        ("styles.xml".to_owned(), styles.into_bytes()),
    ]))
}

fn import(bytes: &[u8]) -> DeckSession {
    let deck = open(bytes).unwrap_or_else(|e| panic!("{e:#}"));
    let (session, flat) = DeckSession::import(&deck, |_| panic!("a slide became a picture"))
        .unwrap_or_else(|e| panic!("{e:#}"));
    assert!(!flat);
    session
}

fn words(s: &DeckSession, slide: usize) -> String {
    s.slides()[slide]
        .elements
        .iter()
        .find_map(|el| match &el.kind {
            ElementKind::Shape { paragraphs, .. } if !paragraphs.is_empty() => {
                Some(paragraphs[0].plain_text())
            }
            _ => None,
        })
        .unwrap_or_default()
}

/// Reword the last slide, add one after the first, and show the third first.
fn rearrange(s: &mut DeckSession) {
    let last = s.slide_count() - 1;
    let id = s.slides()[last].elements[0].id;
    s.set_shape_paragraphs(last, id, vec![TextParagraph::plain("Reworded", 18., false)])
        .unwrap();
    let new = s.add_slide(Some(0), SlideLayoutKind::Blank, false).unwrap();
    s.add_element(
        new,
        Box2::new(40., 40., 300., 60.),
        ElementKind::Shape {
            shape: ShapeKind::TextBox,
            fill: None,
            stroke: None,
            paragraphs: vec![TextParagraph::plain("Inserted", 18., false)],
        },
    )
    .unwrap();
    s.move_slide(3, 0).unwrap();
}

fn rearranged(s: &DeckSession, count: usize) {
    assert_eq!(s.slide_count(), count + 1);
    for (slide, expected) in [
        (0, "Item 2"),
        (1, "Item 0"),
        (2, "Inserted"),
        (3, "Item 1"),
        (4, "Item 3"),
        (600, "Item 599"),
        (count, "Reworded"),
    ] {
        assert_eq!(words(s, slide), expected, "slide {}", slide + 1);
    }
}

fn refused(bytes: &[u8]) {
    let Err(error) = open(bytes) else {
        panic!("too many slides were opened");
    };
    assert!(format!("{error:#}").contains("slide limit"), "{error:#}");
}

#[test]
fn a_powerpoint_file_can_have_2048_slides_and_no_more() {
    // Notes make it four parts a slide, more than 8,192 in all.
    let bytes = zip_up(&pptx(MOST));
    let deck = open(&bytes).unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(deck.len(), MOST);
    let last = deck.slide(MOST - 1).unwrap();
    assert!(!last.truncated && last.notes == "Say it");
    refused(&zip_up(&pptx(MOST + 1)));
}

#[test]
fn an_opendocument_file_can_have_2048_slides_and_no_more() {
    let deck = open(&odp(MOST)).unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(deck.len(), MOST);
    let last = deck.slide(MOST - 1).unwrap();
    assert!(!last.truncated);
    // The link of the last slide leads to the first.
    assert_eq!(last.jumps.first().map(|(_, to)| *to), Some(0));
    refused(&odp(MOST + 1));
}

#[test]
fn a_session_grows_to_2048_slides_and_is_saved() {
    let mut s = blank();
    while s.slide_count() < MOST {
        s.add_slide(None, SlideLayoutKind::Blank, false)
            .unwrap_or_else(|e| panic!("{} slides: {e:#}", s.slide_count()));
    }
    for error in [
        s.add_slide(None, SlideLayoutKind::Blank, false).err(),
        s.duplicate_slide(0).err(),
    ] {
        let error = error.expect("one slide too many");
        assert!(error.to_string().contains("slide limit"), "{error:#}");
    }
    assert_eq!(s.slide_count(), MOST);
    // Two parts a slide, and those of the design.
    let bytes = write_pptx_bytes(&s).unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(open(&bytes).unwrap().len(), MOST);
}

#[test]
fn a_powerpoint_file_with_over_1000_slides_is_edited_and_saved() {
    let parts = pptx(MANY);
    let mut s = import(&zip_up(&parts));
    assert!(s.slides().iter().all(|slide| slide.is_kept()));
    rearrange(&mut s);
    let bytes = write_pptx_bytes(&s).unwrap_or_else(|e| panic!("{e:#}"));
    let saved = unzip(&bytes);
    // Only the last slide was edited. The others are the same bytes.
    for i in 1..MANY {
        let path = format!("ppt/slides/slide{i}.xml");
        assert!(parts[&path] == saved[&path], "{path}");
    }
    let last = text(&saved, &format!("ppt/slides/slide{MANY}.xml"));
    assert!(last.contains("Reworded"));
    rearranged(&import(&bytes), MANY);
}

#[test]
fn an_opendocument_file_with_over_1000_slides_is_edited_and_saved() {
    let original = odp(MANY);
    let mut s = import(&original);
    assert_eq!(words(&s, MANY - 1), format!("Item {}", MANY - 1));
    let baseline = s.slides().to_vec();
    rearrange(&mut s);
    let bytes = write_odp_bytes(&s, Some((&original, &baseline))).unwrap();
    let before = text(&unzip(&original), "content.xml");
    let after = text(&unzip(&bytes), "content.xml");
    for i in [0, 1, 599, MANY - 2] {
        let start = before.find(&format!(r#"<draw:page draw:name="page{i}""#));
        let page = &before[start.unwrap()..];
        let page = &page[..page.find("</draw:page>").unwrap()];
        assert_eq!(after.matches(page).count(), 1, "page {i}");
    }
    rearranged(&import(&bytes), MANY);
}

/// All slides of an OpenDocument file are in one XML part, so that part can hold more
/// than the one of a PowerPoint slide.
#[test]
fn an_opendocument_file_with_1000_tables_is_edited_and_saved() {
    let original = tables(TABLES);
    let mut s = import(&original);
    let baseline = s.slides().to_vec();
    rearrange(&mut s);
    let bytes =
        write_odp_bytes(&s, Some((&original, &baseline))).unwrap_or_else(|e| panic!("{e:#}"));
    let again = import(&bytes);
    rearranged(&again, TABLES);
    let grid = again.slides()[600]
        .elements
        .iter()
        .find_map(|el| match &el.kind {
            ElementKind::Table { rows, .. } => Some((rows.len(), rows[0].cells.len())),
            _ => None,
        });
    assert_eq!(grid, Some((5, 5)));
    let flat =
        write_fodp_bytes(&s, Some((&original, &baseline))).unwrap_or_else(|e| panic!("{e:#}"));
    let flat = open(&flat).unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(flat.len(), TABLES + 1);
    assert!(!flat.slide(TABLES).unwrap().truncated);
}

/// One slide still holds no more than any other part.
#[test]
fn an_opendocument_slide_with_too_much_xml_is_refused() {
    blank();
    let page = |spaces: usize| {
        format!(
            r#"<draw:page draw:name="page1" draw:master-page-name="Default"><draw:rect svg:x="1cm" svg:y="1cm" svg:width="8cm" svg:height="3cm"><text:p>{}</text:p></draw:rect></draw:page>"#,
            "<text:s/>".repeat(spaces)
        )
    };
    assert!(open(&packed("", &page(100))).is_ok());
    assert!(open(&packed("", &page(100_000))).is_err());
}

/// A picture of 2 MiB that does not get smaller in an archive.
fn noise() -> Vec<u8> {
    let mut data = samples::png(1);
    let mut state = 1u32;
    data.extend(
        std::iter::repeat_with(|| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state as u8
        })
        .take(2 * 1024 * 1024),
    );
    data
}

/// A package has a picture once. A flat file has it in base64 wherever it is used, and
/// that is not to be written before anybody asks whether it fits.
#[test]
fn a_picture_used_too_often_for_a_flat_file_is_refused() {
    blank();
    let file = |count: usize| {
        let picture = r#"<draw:frame svg:x="1cm" svg:y="1cm" svg:width="4cm" svg:height="3cm"><draw:image xlink:href="Pictures/tide.png" xlink:type="simple" xlink:show="embed" xlink:actuate="onLoad"/></draw:frame>"#;
        let page = format!(
            r#"<draw:page draw:name="page1" draw:master-page-name="Default">{}</draw:page>"#,
            picture.repeat(count)
        );
        let mut parts = unzip(&packed("", &page));
        parts.insert("Pictures/tide.png".into(), noise());
        zip_up(&parts)
    };
    for (count, fits) in [(3, true), (7, false)] {
        let original = file(count);
        let s = import(&original);
        assert_eq!(s.slides()[0].elements.len(), count);
        let baseline = s.slides().to_vec();
        for original in [None, Some((&original[..], &baseline[..]))] {
            assert!(write_odp_bytes(&s, original).is_ok());
            match write_fodp_bytes(&s, original) {
                Ok(flat) => {
                    assert!(fits, "{count} pictures");
                    assert_eq!(import(&flat).slides()[0].elements.len(), count);
                }
                Err(error) => {
                    let error = format!("{error:#}");
                    assert!(!fits && error.contains("too large"), "{count}: {error}");
                }
            }
        }
    }
}

/// Neither the signs in equations nor those at the end of a picture are attributes.
#[test]
fn a_flat_file_with_pictures_and_many_equations_is_saved() {
    let sum = "a = b = c = d ".repeat(200);
    let mut s = blank();
    for slide in 0..40 {
        if slide > 0 {
            s.add_slide(None, SlideLayoutKind::Blank, false).unwrap();
        }
        s.add_element(
            slide,
            Box2::new(40., 40., 900., 400.),
            ElementKind::Shape {
                shape: ShapeKind::Rect,
                fill: None,
                stroke: None,
                paragraphs: vec![TextParagraph::plain(&sum, 8., false)],
            },
        )
        .unwrap();
        let bytes = samples::png(slide as u8);
        s.add_element(
            slide,
            Box2::new(40., 500., 64., 48.),
            ElementKind::Image {
                format: ImageFormat::Png,
                bytes: bytes.into(),
                alt: String::new(),
                crop: Default::default(),
                effects: Default::default(),
                lock_ratio: true,
            },
        )
        .unwrap();
    }
    let original = write_fodp_bytes(&s, None).unwrap_or_else(|e| panic!("{e:#}"));
    let xml = std::str::from_utf8(&original).unwrap();
    assert!(xml.matches('=').count() > 24_000 && xml.contains("<office:binary-data>"));
    let mut s = import(&original);
    let baseline = s.slides().to_vec();
    let picture = s.slides()[39].elements[1].id;
    s.move_element(39, picture, 5., 5.).unwrap();
    let bytes =
        write_fodp_bytes(&s, Some((&original, &baseline))).unwrap_or_else(|e| panic!("{e:#}"));
    let again = import(&bytes);
    assert_eq!(again.slide_count(), 40);
    for slide in 0..40 {
        assert_eq!(words(&again, slide).trim_end(), sum.trim_end());
        assert_eq!(again.slides()[slide].elements.len(), 2);
    }
}
