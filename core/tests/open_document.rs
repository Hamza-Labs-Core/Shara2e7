// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! Comments and master pages the way LibreOffice Impress writes and reads them.
use samples::{png, text, unzip, zip_up};
use shara2e7_core::{
    Box2, Fill, Item, Slide,
    edit::{
        Background, Comment, DeckSession, DesignEdit, DesignObject, EditableSlide, ElementKind,
        ShapeKind, SlideAspect, SlideElement, TextParagraph,
    },
    open,
    write::{OdpFormat, write_odp_bytes, write_odp_format_bytes},
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;
#[allow(dead_code)]
mod samples;

const NAMES: &str = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:loext="urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0""#;

fn font() {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
}

fn blank() -> DeckSession {
    font();
    DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap()
}

fn read(bytes: &[u8]) -> DeckSession {
    font();
    let deck = open(bytes).unwrap();
    DeckSession::import(&deck, |_| panic!("a slide became a picture"))
        .unwrap()
        .0
}

fn words(el: &SlideElement) -> String {
    match &el.kind {
        ElementKind::Shape { paragraphs, .. } => {
            paragraphs.iter().map(TextParagraph::plain_text).collect()
        }
        _ => String::new(),
    }
}

/// A flat file with these styles for pages, this master page and these pages.
fn flat(styles: &str, master: &str, pages: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><office:document {NAMES} office:mimetype="application/vnd.oasis.opendocument.presentation" office:version="1.3"><office:automatic-styles><style:page-layout style:name="L"><style:page-layout-properties fo:page-width="28cm" fo:page-height="15.75cm"/></style:page-layout>{styles}</office:automatic-styles><office:master-styles><style:master-page style:name="Default" style:page-layout-name="L" draw:style-name="Mdp1">{master}</style:master-page></office:master-styles><office:body><office:presentation>{pages}</office:presentation></office:body></office:document>"#
    )
    .into_bytes()
}

fn page(inside: &str) -> String {
    format!(r#"<draw:page draw:name="page1" draw:master-page-name="Default">{inside}</draw:page>"#)
}

// Comments

#[test]
fn comments_of_other_programs_are_read_with_their_threads() {
    let file = flat(
        "",
        "",
        &page(
            r#"<office:annotation office:name="1" loext:resolved="true" svg:x="2.54cm" svg:y="5.08cm" svg:width="5cm" svg:height="3cm"><dc:creator>Mira</dc:creator><dc:date>2026-05-01T10:20:30.123456789</dc:date><text:p>Is this<text:s text:c="3"/>the <text:span>final</text:span><text:tab/>tide?</text:p><text:list><text:list-item><text:p>أولًا</text:p></text:list-item><text:list-item><text:p>second<text:line-break/>line</text:p></text:list-item></text:list></office:annotation><office:annotation office:name="2" svg:x="1cm" svg:y="1cm"><dc:creator>Omar</dc:creator><text:p>Another thread</text:p></office:annotation><office:annotation office:name="3" loext:parent-name="1" svg:x="2.54cm" svg:y="5.08cm"><dc:creator>Lina</dc:creator><text:p>Yes</text:p></office:annotation><office:annotation office:name="4" loext:parent-name="3"><dc:creator>Mira</dc:creator><text:p>Thanks</text:p></office:annotation><office:annotation loext:parent-name="gone"><text:p>Nobody</text:p></office:annotation>"#,
        ),
    );
    let s = read(&file);
    let [tide, other, lost] = s.comments(0) else {
        panic!("{:?}", s.comments(0));
    };
    assert_eq!(tide.post.author, "Mira");
    assert_eq!(tide.post.created, "2026-05-01T10:20:30.123456789");
    assert_eq!(
        tide.post.text,
        "Is this   the final\ttide?\nأولًا\nsecond\nline"
    );
    assert!(tide.resolved);
    assert!((tide.x - 96.).abs() < 0.01 && (tide.y - 192.).abs() < 0.01);
    let replies: Vec<_> = tide.replies.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(replies, ["Yes", "Thanks"], "a reply to a reply too");
    assert_eq!(other.post.text, "Another thread");
    assert!(!other.resolved && other.replies.is_empty());
    assert_eq!(lost.post.text, "Nobody");
}

#[test]
fn a_named_parent_and_state_go_before_what_only_this_app_says() {
    let own = r#"xmlns:shr="urn:shara2e7:comments:1.0" xmlns:other="urn:another""#;
    let note = |name: &str, more: &str| {
        format!(
            r#"<office:annotation {own} office:name="{name}" {more}><dc:creator>Mira</dc:creator><text:p>{name}</text:p></office:annotation>"#
        )
    };
    // Another program moved the second thread between the first one and its reply.
    let file = flat(
        "",
        "",
        &page(
            &[
                note("one", r#"loext:resolved="false" shr:resolved="true""#),
                note("two", r#"other:resolved="true" other:name="one""#),
                note(
                    "three",
                    r#"loext:parent-name="one" shr:reply-to="previous""#,
                ),
                note(
                    "four",
                    r#"loext:parent-name="gone" shr:reply-to="previous""#,
                ),
                note(
                    "five",
                    r#"other:parent-name="one" other:reply-to="previous""#,
                ),
                note("six", r#"shr:resolved="true""#),
            ]
            .concat(),
        ),
    );
    let s = read(&file);
    let threads: Vec<(Vec<_>, bool)> = s
        .comments(0)
        .iter()
        .map(|c| (c.messages().map(|m| m.text.as_str()).collect(), c.resolved))
        .collect();
    assert_eq!(
        threads,
        [
            (vec!["one", "three"], false),
            (vec!["two", "four"], false),
            (vec!["five"], false),
            (vec!["six"], true),
        ]
    );
}

fn talk() -> DeckSession {
    let mut s = blank();
    s.add_comment(
        0,
        "Mira & co",
        " two  spaces\tand a tab \n\nسؤال <b>",
        120.,
        90.,
    )
    .unwrap();
    s.reply_comment(0, 0, "Omar", "First").unwrap();
    s.reply_comment(0, 0, "Lina", "Second").unwrap();
    s.resolve_comment(0, 0, true).unwrap();
    s.add_comment(0, "Omar", "Apart", 300., 200.).unwrap();
    s
}

fn same(got: &[Comment], want: &[Comment]) {
    assert_eq!(got.len(), want.len());
    for (got, want) in got.iter().zip(want) {
        assert_eq!(got.resolved, want.resolved);
        assert!((got.x - want.x).abs() < 0.01 && (got.y - want.y).abs() < 0.01);
        let said = |c: &Comment| -> Vec<_> {
            c.messages()
                .map(|m| (m.author.clone(), m.created.clone(), m.text.clone()))
                .collect()
        };
        assert_eq!(said(got), said(want));
    }
}

#[test]
fn comments_need_nothing_only_this_app_knows() {
    let s = talk();
    let flat = write_odp_format_bytes(&s, OdpFormat::FlatXml, None).unwrap();
    same(read(&flat).comments(0), s.comments(0));
    let xml = String::from_utf8(flat).unwrap();
    // Single spaces between words are text, all others elements: another program may
    // join them.
    assert!(
        xml.contains(r#"<text:p><text:s text:c="1"/>two<text:s text:c="2"/>spaces<text:tab/>and a tab<text:s text:c="1"/></text:p><text:p></text:p>"#),
        "{xml}"
    );
    // What LibreOffice leaves of the file when it saves it.
    let mut left = xml.clone();
    for ours in [
        r#" shr:reply-to="previous""#,
        r#" shr:resolved="true""#,
        r#" shr:resolved="false""#,
    ] {
        assert!(
            left.contains(ours),
            "for older versions of this app: {ours}"
        );
        left = left.replace(ours, "");
    }
    same(read(left.as_bytes()).comments(0), s.comments(0));
    // And the other way round: a file of an older version has only ours.
    let mut old = xml;
    for theirs in ["loext:resolved=", "loext:parent-name=", "office:name="] {
        old = old.replace(theirs, "unknown=");
    }
    let mut names = 0;
    while let Some(at) = old.find("unknown=") {
        names += 1;
        old.replace_range(at..at + 8, &format!("shr:x{names}="));
    }
    same(read(old.as_bytes()).comments(0), s.comments(0));
}

#[test]
fn names_of_comments_stay_different_when_slides_are_saved_again() {
    let mut s = talk();
    let first = write_odp_bytes(&s, None).unwrap();
    s = read(&first);
    let before: Vec<EditableSlide> = s.slides().to_vec();
    s.add_slide(None, shara2e7_core::edit::SlideLayoutKind::Blank, false)
        .unwrap();
    s.add_comment(1, "Omar", "New slide", 10., 10.).unwrap();
    let second = write_odp_bytes(&s, Some((&first, &before))).unwrap();
    let xml = text(&unzip(&second), "content.xml");
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let mut names: Vec<_> = doc
        .descendants()
        .filter(|n| n.tag_name().name() == "annotation")
        .map(|n| {
            let named = n.attributes().find(|a| a.name() == "name");
            named.unwrap().value()
        })
        .collect();
    assert_eq!(names.len(), 5);
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 5);
    same(read(&second).comments(0), s.comments(0));
}

// Master pages

const FOOTERS: &str = r#"<draw:frame presentation:class="footer" svg:x="9cm" svg:y="14cm" svg:width="9cm" svg:height="1cm"><draw:text-box><text:p><text:span><presentation:footer/></text:span></text:p></draw:text-box></draw:frame><draw:frame presentation:class="date-time" svg:x="1cm" svg:y="14cm" svg:width="6cm" svg:height="1cm"><draw:text-box><text:p><presentation:date-time/></text:p></draw:text-box></draw:frame><draw:frame presentation:class="page-number" svg:x="20cm" svg:y="14cm" svg:width="6cm" svg:height="1cm"><draw:text-box><text:p>Page <text:page-number>&lt;number&gt;</text:page-number></text:p></draw:text-box></draw:frame>"#;
const DECLARED: &str = r#"<presentation:footer-decl presentation:name="ftr1">Harbour</presentation:footer-decl><presentation:footer-decl presentation:name="ftr2">الميناء</presentation:footer-decl><presentation:date-time-decl presentation:name="dtd1" presentation:source="fixed">1 May 2026</presentation:date-time-decl>"#;
const RECT: &str = r#"<draw:rect svg:x="2cm" svg:y="2cm" svg:width="4cm" svg:height="2cm"><text:p>Tide</text:p></draw:rect>"#;

fn page_style(name: &str, more: &str) -> String {
    format!(
        r#"<style:style style:name="{name}" style:family="drawing-page"><style:drawing-page-properties {more}/></style:style>"#
    )
}

fn footers() -> Vec<u8> {
    let shown = |footer: bool, date: bool, number: bool| {
        format!(
            r#"presentation:display-header="false" presentation:display-footer="{footer}" presentation:display-date-time="{date}" presentation:display-page-number="{number}""#
        )
    };
    let styles = page_style("Mdp1", r##"draw:fill="solid" draw:fill-color="#ddeeff""##)
        + &page_style("dp1", &shown(true, true, true))
        + &page_style("dp2", &shown(true, false, false));
    let page = |name: &str, style: &str, more: &str| {
        format!(
            r#"<draw:page draw:name="{name}" draw:style-name="{style}" draw:master-page-name="Default"{more}>{RECT}</draw:page>"#
        )
    };
    let pages = [
        DECLARED.to_owned(),
        page(
            "one",
            "dp1",
            r#" presentation:use-footer-name="ftr1" presentation:use-date-time-name="dtd1""#,
        ),
        page("two", "dp2", r#" presentation:use-footer-name="ftr2""#),
        // It wants all of them, but only the number has anything to say.
        page("three", "dp1", ""),
    ];
    flat(&styles, FOOTERS, &pages.concat())
}

fn texts(s: &DeckSession, index: usize) -> Vec<String> {
    s.slides()[index].elements.iter().map(words).collect()
}

#[test]
fn a_slide_fills_in_the_footers_of_its_master() {
    let file = footers();
    let s = read(&file);
    assert_eq!(texts(&s, 0), ["Harbour", "1 May 2026", "Page 1", "Tide"]);
    assert_eq!(texts(&s, 1), ["الميناء", "Tide"]);
    assert_eq!(texts(&s, 2), ["Page 3", "Tide"]);
    let first = s.footers(0);
    assert_eq!(first.footer.as_deref(), Some("Harbour"));
    assert_eq!(first.date.as_deref(), Some("1 May 2026"));
    assert!(first.number);
    let second = s.footers(1);
    assert!(!second.number && second.date.is_none());

    // The viewer shows the same: each slide has other words on the same master, in whatever
    // order they are read. What it draws of them depends on the font.
    let deck = open(&file).unwrap();
    let shown = |i: usize| -> Vec<String> {
        let slide = deck.slide(i).unwrap();
        slide.paragraphs.iter().map(|p| p.text.clone()).collect()
    };
    for i in [2, 0, 1, 0] {
        assert_eq!(shown(i), texts(&s, i), "{i}");
    }
    assert_eq!(shown(0), ["Harbour", "1 May 2026", "Page 1", "Tide"]);
    assert_eq!(shown(1), ["الميناء", "Tide"]);
    assert_eq!(shown(2), ["Page 3", "Tide"]);
}

#[test]
fn a_changed_slide_still_says_which_footers_it_shows() {
    let file = footers();
    let mut s = read(&file);
    let before = s.slides().to_vec();
    s.set_background(1, Background::Solid([10, 20, 30, 255]), false)
        .unwrap();
    let saved = write_odp_format_bytes(&s, OdpFormat::FlatXml, Some((&file, &before))).unwrap();
    let again = read(&saved);
    for i in 0..3 {
        assert_eq!(texts(&again, i), texts(&s, i), "{i}");
    }
    assert_eq!(again.slides()[1].background, [10, 20, 30, 255]);
}

#[test]
fn the_background_of_a_master_shows_unless_the_slide_hides_it() {
    let styles = page_style("Mdp1", r##"draw:fill="solid" draw:fill-color="#ddeeff""##)
        + &page_style("dp1", r#"presentation:background-visible="true""#)
        + &page_style("dp2", r#"presentation:background-visible="false""#);
    let page = |style: &str| {
        format!(
            r#"<draw:page draw:name="{style}" draw:style-name="{style}" draw:master-page-name="Default">{RECT}</draw:page>"#
        )
    };
    let s = read(&flat(&styles, "", &(page("dp1") + &page("dp2"))));
    assert_eq!(s.slides()[0].background, [0xdd, 0xee, 0xff, 255]);
    assert_eq!(s.slides()[1].background, [255; 4]);
}

#[test]
fn saved_masters_have_standard_backgrounds_and_footers() {
    let mut s = blank();
    let designs = s.designs().unwrap();
    let (master, layout) = (designs[0].path.clone(), designs[1].path.clone());
    s.edit_design(&master, DesignEdit::Background("DDEEFF".into()))
        .unwrap();
    for (i, kind) in ["ftr", "dt", "sldNum", "title"].into_iter().enumerate() {
        let object = DesignObject {
            id: 0,
            kind: kind.into(),
            name: kind.into(),
            bounds: [50. + 220. * i as f32, 600., 200., 40.],
            color: "195A93".into(),
            points: 14,
            rtl: false,
        };
        s.edit_design(&layout, DesignEdit::Put(object)).unwrap();
    }
    let kind = ElementKind::Shape {
        shape: ShapeKind::Rect,
        fill: Some([20, 90, 140, 255]),
        stroke: None,
        paragraphs: vec![TextParagraph::plain("Tide", 18., false)],
    };
    s.add_element(0, Box2::new(100., 100., 200., 60.), kind)
        .unwrap();
    let bytes = write_odp_bytes(&s, None).unwrap();
    let parts = unzip(&bytes);
    let styles = text(&parts, "styles.xml");
    for field in [
        "<presentation:footer/>",
        "<presentation:date-time/>",
        "<text:page-number>",
    ] {
        assert_eq!(styles.matches(field).count(), 1, "{field}: {styles}");
    }
    let doc = roxmltree::Document::parse(&styles).unwrap();
    let value = |n: roxmltree::Node, key: &str| {
        let found = n.attributes().find(|a| a.name() == key);
        found.map_or(String::new(), |a| a.value().to_owned())
    };
    let empty = |class: &str| {
        let frame = doc.descendants().find(|n| value(*n, "class") == class);
        value(frame.unwrap(), "placeholder") == "true"
    };
    assert!(empty("title") && !empty("footer") && !empty("page-number"));
    let page = doc
        .descendants()
        .find(|n| n.tag_name().name() == "master-page")
        .unwrap();
    let look = doc
        .descendants()
        .find(|n| {
            value(*n, "family") == "drawing-page" && value(*n, "name") == value(page, "style-name")
        })
        .unwrap();
    let look = look.first_element_child().unwrap();
    assert!(value(look, "fill-color").eq_ignore_ascii_case("#ddeeff"));

    // The slide shows none of them: it has no footers of its own.
    let content = text(&parts, "content.xml");
    for kind in ["footer", "date-time", "page-number"] {
        assert!(
            content.contains(&format!(r#"presentation:display-{kind}="false""#)),
            "{content}"
        );
    }
    let opened = read(&bytes);
    assert_eq!(texts(&opened, 0), ["Tide"]);
    let kept = opened.designs().unwrap();
    let kinds: Vec<_> = kept
        .iter()
        .filter(|d| !d.master)
        .flat_map(|d| d.objects.iter().map(|o| o.kind.as_str()))
        .collect();
    assert_eq!(kinds, ["ftr", "dt", "sldNum", "title"]);
}

// Groups

/// A chart the way a program has it in a file of its own, or in the object of a flat file.
fn chart() -> String {
    format!(
        r#"<office:document {NAMES} xmlns:chart="urn:oasis:names:tc:opendocument:xmlns:chart:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" office:mimetype="application/vnd.oasis.opendocument.chart" office:version="1.3"><office:body><office:chart><chart:chart chart:class="chart:bar" svg:width="4in" svg:height="2in"><chart:plot-area/><table:table table:name="local-table"><table:table-row><table:table-cell/><table:table-cell office:value-type="string"><text:p>Riders</text:p></table:table-cell></table:table-row><table:table-row><table:table-cell office:value-type="string"><text:p>May</text:p></table:table-cell><table:table-cell office:value-type="float" office:value="3"/></table:table-row></table:table></chart:chart></office:chart></office:body></office:document>"#
    )
}

/// A frame of 4 by 2 inches, 2 inches from the left and 3 from the top.
fn chart_frame(object: &str) -> String {
    format!(
        r#"<draw:frame svg:x="2in" svg:y="3in" svg:width="4in" svg:height="2in">{object}</draw:frame>"#
    )
}

/// The only object of the first slide with this name, and what the pictures were made of.
/// Both ways to import have to agree about it.
fn named(bytes: &[u8], name: &str) -> (SlideElement, Vec<Slide>) {
    font();
    let deck = open(bytes).unwrap();
    let [(first, art), (second, _)] = [false, true].map(|apart| {
        let art = std::cell::RefCell::new(vec![]);
        let picture = |slide: &Slide| {
            art.borrow_mut().push(slide.clone());
            anyhow::Ok(png(3))
        };
        let (s, _) = if apart {
            DeckSession::import_apart(&deck, picture).unwrap()
        } else {
            DeckSession::import(&deck, picture).unwrap()
        };
        let slide = &s.slides()[0];
        let is_named = |el: &&SlideElement| {
            let info = slide.object_info(&[el.id]);
            info.is_some_and(|info| info.name.as_deref() == Some(name))
        };
        let found: Vec<_> = slide.elements.iter().filter(is_named).cloned().collect();
        assert_eq!(found.len(), 1, "{name}");
        (found[0].clone(), art.into_inner())
    });
    assert_eq!(first.bounds, second.bounds, "{name}");
    assert_eq!(first.kind, second.kind, "{name}");
    (first, art)
}

fn is_at(b: Box2, [x, y, w, h]: [f32; 4]) {
    let off = [b.x - x, b.y - y, b.w - w, b.h - h];
    assert!(off.iter().all(|v| v.abs() < 0.5), "{b:?}");
}

#[test]
fn a_chart_alone_in_a_group_is_a_chart_where_its_frame_is() {
    let group = |object: &str| {
        let frame = chart_frame(object);
        format!(r#"<draw:g draw:name="Share">{frame}</draw:g>"#)
    };
    let inside = group(&format!("<draw:object>{}</draw:object>", chart()));
    let link = r#"<draw:object xlink:href="./Object1" xlink:type="simple"/>"#;
    let mut parts = unzip(&write_odp_bytes(&blank(), None).unwrap());
    let end = "</draw:page>";
    let content = text(&parts, "content.xml").replacen(end, &(group(link) + end), 1);
    parts.insert("content.xml".into(), content.into_bytes());
    parts.insert("Object1/content.xml".into(), chart().into_bytes());
    for (what, bytes) in [
        ("flat", flat("", "", &page(&inside))),
        ("package", zip_up(&parts)),
    ] {
        let (el, art) = named(&bytes, "Share");
        let ElementKind::Chart(data) = &el.kind else {
            panic!("{what}: no chart");
        };
        assert_eq!(data.categories, ["May"], "{what}");
        assert!(art.is_empty(), "{what}");
        is_at(el.bounds, [192., 288., 384., 192.]);
    }
}

#[test]
fn a_group_with_a_chart_keeps_what_is_next_to_it() {
    let red = r##"<style:style style:name="red" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#c00000"/></style:style>"##;
    let frame = chart_frame(&format!("<draw:object>{}</draw:object>", chart()));
    let rect = r#"<draw:rect draw:style-name="red" svg:x="7in" svg:y="1in" svg:width="1in" svg:height="1in"/>"#;
    for inside in [
        format!("{frame}{rect}"),
        format!("{rect}<draw:g>{frame}</draw:g>"),
    ] {
        let group = format!(r#"<draw:g draw:name="Both">{inside}</draw:g>"#);
        let (el, art) = named(&flat(red, "", &page(&group)), "Both");
        assert!(matches!(el.kind, ElementKind::Image { .. }), "{inside}");
        is_at(el.bounds, [192., 96., 576., 384.]);
        // The picture has the chart, and the shape at its place in the group.
        let [art] = &art[..] else {
            panic!("{} pictures", art.len());
        };
        let of = |item: &Item| match item {
            Item::Shape(shape) if matches!(shape.fill, Some(Fill::Solid([0xc0, 0, 0, 255]))) => {
                let b = shape.path.bounds();
                Some(Box2::new(b.left(), b.top(), b.width(), b.height()))
            }
            _ => None,
        };
        let shapes: Vec<_> = art.page.items.iter().filter_map(of).collect();
        assert_eq!(shapes.len(), 1, "{inside}");
        is_at(shapes[0], [480., 0., 96., 96.]);
        assert!(art.page.items.len() > 1, "{inside}");
    }
}

#[test]
fn a_group_is_as_large_as_its_objects_where_they_are_drawn() {
    // Other programs place a turned object with a transform alone, and a line by its ends.
    let group = r#"<draw:g draw:name="Pier"><svg:title>Pier</svg:title><draw:rect svg:width="1in" svg:height="1in" draw:transform="translate(3in 2in)"/><draw:g draw:transform="translate(1in 0in)"><draw:line svg:x1="5in" svg:y1="5in" svg:x2="6in" svg:y2="4in"/></draw:g></draw:g>"#;
    let (el, _) = named(&flat("", "", &page(group)), "Pier");
    is_at(el.bounds, [288., 192., 384., 288.]);
}

#[test]
fn a_turned_line_makes_a_group_no_larger_than_the_line() {
    // From (2, 2) to (4, 4) inches, turned to be level and then moved.
    let ends = r#"svg:x1="2in" svg:y1="2in" svg:x2="4in" svg:y2="4in""#;
    let turned = r#"draw:transform="rotate(0.7853982) translate(1in 3in)""#;
    for (outer, inside) in [
        ("", format!("<draw:line {ends} {turned}/>")),
        (
            "",
            format!("<draw:g {turned}><draw:connector {ends}/></draw:g>"),
        ),
        (turned, format!("<draw:line {ends}/>")),
        (turned, format!("<draw:g><draw:connector {ends}/></draw:g>")),
    ] {
        let group = format!(r#"<draw:g draw:name="Pier" {outer}>{inside}</draw:g>"#);
        let (el, art) = named(&flat("", "", &page(&group)), "Pier");
        let long = 192. * 2f32.sqrt();
        // The line is a pixel thick, with its ends in the middle of that.
        is_at(el.bounds, [96. + long, 287.5, long, 1.]);
        is_whole(&art, long);
    }
}

/// How many pixels the strokes of a picture fill, with this much more room on each side.
fn ink(slide: &Slide, margin: f32) -> f32 {
    use resvg::tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Stroke, Transform};
    let side = |size: f32| (size + 2. * margin).ceil() as u32;
    let mut pixels = Pixmap::new(side(slide.page.width), side(slide.page.height)).unwrap();
    for item in &slide.page.items {
        let (path, stroke) = match item {
            Item::Shape(shape) => (shape.path.clone(), shape.stroke.as_ref()),
            Item::Connector { points, stroke } => {
                let mut path = PathBuilder::new();
                path.move_to(points[0].0, points[0].1);
                for &(x, y) in &points[1..] {
                    path.line_to(x, y);
                }
                (path.finish().unwrap(), Some(stroke))
            }
            _ => continue,
        };
        let Some(stroke) = stroke else {
            continue;
        };
        let pen = Stroke {
            width: stroke.width,
            miter_limit: stroke.miter,
            ..Default::default()
        };
        let at = Transform::from_translate(margin, margin);
        // Filled, for a line of one pixel to be as exact as the others.
        let line = path.stroke(&pen, 1.).unwrap();
        pixels.fill_path(&line, &Paint::default(), FillRule::Winding, at, None);
    }
    let all = pixels.pixels().iter();
    all.map(|p| f32::from(p.alpha()) / 255.).sum()
}

/// The only picture has strokes over this many pixels, and cuts nothing off.
fn is_whole(art: &[Slide], area: f32) {
    let [art] = art else {
        panic!("{} pictures", art.len());
    };
    let (shown, all) = (ink(art, 0.), ink(art, 20.));
    assert!((all - area).abs() < area * 0.02, "{all} of {area}");
    assert!((shown - all).abs() < area * 0.02, "{shown} of {all}");
}

#[test]
fn a_group_has_room_for_thick_strokes() {
    // 6 points are 8 pixels.
    let thick = r##"<style:style style:name="thick" style:family="graphic"><style:graphic-properties draw:stroke="solid" svg:stroke-width="6pt" svg:stroke-color="#c00000"/></style:style>"##;
    let line = |ends: [u8; 4]| {
        let [x, y, u, v] = ends;
        format!(
            r#"<draw:line draw:style-name="thick" svg:x1="{x}in" svg:y1="{y}in" svg:x2="{u}in" svg:y2="{v}in"/>"#
        )
    };
    let square = r#"<draw:rect draw:style-name="thick" svg:x="2in" svg:y="2in" svg:width="1in" svg:height="1in"/>"#;
    let turned = "rotate(0.7853982) translate(1in 3in)";
    let long = 192. * 2f32.sqrt();
    // The corners of the turned square, from its middle.
    let far = 52. * 2f32.sqrt();
    let middle = 96. + 240. * 2f32.sqrt();
    for (moved, inside, bounds, length) in [
        ("", line([2, 3, 4, 3]), [192., 284., 192., 8.], 192.),
        ("", line([2, 3, 2, 5]), [188., 288., 8., 192.], 192.),
        (
            turned,
            line([2, 2, 4, 4]),
            [96. + long, 284., long, 8.],
            long,
        ),
        // The viewer makes the line longer, but not thicker.
        ("scale(2)", line([1, 1, 2, 1]), [192., 188., 192., 8.], 192.),
        ("", square.to_owned(), [188., 188., 104., 104.], 384.),
        (
            turned,
            square.to_owned(),
            [middle - far, 288. - far, 2. * far, 2. * far],
            384.,
        ),
    ] {
        let group =
            format!(r#"<draw:g draw:name="Pier" draw:transform="{moved}">{inside}</draw:g>"#);
        let (el, art) = named(&flat(thick, "", &page(&group)), "Pier");
        is_at(el.bounds, bounds);
        is_whole(&art, 8. * length);
    }
}

#[test]
fn a_chart_in_a_group_keeps_the_words_of_its_frame() {
    let object = format!("<draw:object>{}</draw:object>", chart());
    let frame = chart_frame(&format!(
        "{object}<svg:title>Frame</svg:title><svg:desc>Riders in May</svg:desc>"
    ));
    for (own, title, description) in [
        ("", "Frame", "Riders in May"),
        ("<svg:title>Group</svg:title>", "Group", "Riders in May"),
        (
            "<svg:title>Group</svg:title><svg:desc>All riders</svg:desc>",
            "Group",
            "All riders",
        ),
    ] {
        let group = format!(r#"<draw:g draw:name="Share">{own}{frame}</draw:g>"#);
        let s = read(&flat("", "", &page(&group)));
        let slide = &s.slides()[0];
        let [el] = &slide.elements[..] else {
            panic!("{} objects", slide.elements.len());
        };
        assert!(matches!(el.kind, ElementKind::Chart(_)));
        let info = slide.object_info(&[el.id]).unwrap();
        assert_eq!(info.name.as_deref(), Some("Share"));
        assert_eq!((&*info.title, &*info.description), (title, description));
    }
}
