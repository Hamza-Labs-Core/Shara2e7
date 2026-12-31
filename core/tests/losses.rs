// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! Whatever a save leaves out of an opened file is named, with its slides.
use shara2e7_core::{
    edit::DeckSession,
    loss::{Loss, LossKind, message},
};

#[path = "common/package.rs"]
mod package;
use package::Package;

const S1: &str = "ppt/slides/slide1.xml";
const S2: &str = "ppt/slides/slide2.xml";
const S3: &str = "ppt/slides/slide3.xml";
const MAIN: &str = "ppt/presentation.xml";
const END: &str = "</p:cSld></p:sld>";

fn check(what: &str, package: Package, expected: &[(LossKind, &[usize])]) {
    let losses = package.import_apart().losses();
    let expected: Vec<Loss> = expected
        .iter()
        .map(|(kind, slides)| Loss {
            kind: *kind,
            slides: slides.to_vec(),
        })
        .collect();
    assert_eq!(losses, expected, "{what}");

    // A file saved from its own parts loses only these.
    let whole = package.import();
    assert!(whole.slides().iter().all(|s| s.is_kept()), "{what}");
    let gone = expected
        .into_iter()
        .filter(|loss| matches!(loss.kind, LossKind::Macros | LossKind::Signature));
    assert_eq!(whole.losses(), gone.collect::<Vec<_>>(), "{what}");
}

#[test]
fn preview_cannot_replace_the_original_slide() {
    let package = Package::plain().swap(
        S2,
        r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
        // Not one of the shapes that pictures can be cropped to in the editor.
        r#"<a:prstGeom prst="cloud"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
    );
    let mut session = package.import_apart();
    assert!(session.import_flattened());
    let baseline = session.slides().to_vec();
    session.set_slide_hidden(0, true).unwrap();
    let bytes =
        shara2e7_core::write::with_original_slides(&package.bytes(), &baseline, &session).unwrap();
    assert_eq!(Package::read(&bytes).text(S2), package.text(S2));
    session.set_slide_notes(0, "new".into()).unwrap();
    assert!(!session.can_rewrite_original());
}

#[test]
fn a_file_written_by_the_app_loses_nothing() {
    check("plain", Package::plain(), &[]);
}

#[test]
fn fallback_writes_back_the_placeholders_it_reports_as_kept() {
    use shara2e7_core::write::write_pptx_bytes;
    let package = Package::plain();
    let session = package.import_apart();
    let saved = Package::read(&write_pptx_bytes(&session).unwrap());
    for (path, role) in [
        (S1, r#"<p:ph type="ctrTitle"/>"#),
        (S1, r#"<p:ph type="subTitle" idx="1"/>"#),
        (S2, r#"<p:ph type="title"/>"#),
        (S2, r#"<p:ph type="body" idx="1"/>"#),
    ] {
        assert!(saved.text(path).contains(role), "{role}");
    }
    assert!(saved.import_apart().losses().is_empty());
}

#[test]
fn title_roles_survive_rebuilding_a_slide() {
    for kind in ["title", "ctrTitle"] {
        let package = Package::plain().swap(
            S1,
            r#"<p:ph type="ctrTitle"/>"#,
            &format!(r#"<p:ph type="{kind}"/>"#),
        );
        let package = package.swap(
            S3,
            r#"name="Shape "#,
            r#"descr="Diagram &amp; key" name="Overview "#,
        );
        let deck = package.import_apart();
        let check_metadata = |session: &DeckSession| {
            assert!(session.losses().is_empty());
            assert!(session.slides()[0].elements[0].is_title());
            let shape = &session.slides()[2].elements[0];
            assert!(shape.object_name().starts_with("Overview "));
            assert_eq!(shape.description(), "Diagram & key");
        };
        check_metadata(&deck);
        let bytes = shara2e7_core::write::write_pptx_bytes(&deck).unwrap();
        let rebuilt = Package::read(&bytes).import_apart();
        check_metadata(&rebuilt);
    }
}

#[test]
fn each_kind_of_content_is_named_with_its_slide() {
    use LossKind::*;
    let p = Package::plain;
    let after = |path: &str, xml: &str| p().swap(path, END, &format!("</p:cSld>{xml}</p:sld>"));
    let steps = r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst/></p:cTn></p:par></p:tnLst></p:timing>"#;

    check(
        "a cropped picture",
        p().swap(
            S2,
            "<a:stretch>",
            r#"<a:srcRect l="10000" b="25000"/><a:stretch>"#,
        ),
        &[],
    );
    // The slide becomes a picture.
    check(
        "a picture with round corners",
        p().swap(
            S2,
            r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#,
            r#"<a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 30000"/></a:avLst></a:prstGeom></p:spPr></p:pic>"#,
        ),
        &[(Picture, &[2])],
    );
    check("animation", after(S3, steps), &[(Animations, &[3])]);
    check(
        "an empty root step",
        after(S3, &steps.replace("<p:childTnLst/>", "")),
        &[],
    );
    check(
        "transition",
        after(S2, r#"<p:transition><p:push/></p:transition>"#),
        &[(Transitions, &[2])],
    );
    check(
        "a plain fade, which is written back",
        after(S2, r#"<p:transition><p:fade/></p:transition>"#),
        &[],
    );
    check(
        "a fade with a setting",
        after(S2, r#"<p:transition><p:fade thruBlk="1"/></p:transition>"#),
        &[(Transitions, &[2])],
    );
    check(
        "transition in a compatibility block, with a time",
        after(
            S1,
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" Requires="p14"><p:transition p14:dur="2000" advTm="3000"/></mc:Choice><mc:Fallback><p:transition advTm="3000"/></mc:Fallback></mc:AlternateContent>"#,
        ),
        &[(Transitions, &[1]), (Timings, &[1])],
    );
    check(
        "comments",
        p().part(
            S2,
            "c1",
            "comments",
            "ppt/comments/comment1.xml",
            "<cmLst/>",
        )
        .part(
            MAIN,
            "a1",
            "commentAuthors",
            "ppt/commentAuthors.xml",
            "<x/>",
        ),
        &[(Comments, &[2])],
    );
    check(
        "modern comments",
        p().part(
            S1,
            "c1",
            "http://schemas.microsoft.com/office/2018/10/relationships/comments",
            "ppt/comments/modernComment_100_0.xml",
            "<cmLst/>",
        ),
        &[(Comments, &[1])],
    );
    check(
        "placeholder with unsupported orientation",
        p().swap(
            S1,
            r#"<p:ph type="ctrTitle"/>"#,
            r#"<p:ph type="ctrTitle" orient="vert"/>"#,
        ),
        &[(Placeholders, &[1])],
    );
    check(
        "body placeholder without an index",
        p().swap(
            S1,
            r#"<p:ph type="subTitle" idx="1"/>"#,
            r#"<p:ph type="body"/>"#,
        ),
        &[(Placeholders, &[1])],
    );
    check(
        "slide number",
        p().swap(
            S2,
            "<a:r><a:rPr",
            r#"<a:fld id="{B0}" type="slidenum"><a:t>2</a:t></a:fld><a:r><a:rPr"#,
        ),
        &[],
    );
    check(
        "unknown field",
        p().swap(
            S2,
            "<a:r><a:rPr",
            r#"<a:fld id="{B0}" type="custom"><a:t>2</a:t></a:fld><a:r><a:rPr"#,
        ),
        &[(Fields, &[2])],
    );
    check(
        "numbered list",
        p().swap(
            S2,
            r#"<a:buChar char="&#x2022;"/>"#,
            r#"<a:buAutoNum type="arabicPeriod"/>"#,
        ),
        &[],
    );
    check(
        "size of a sign",
        p().swap(
            S2,
            r#"<a:buChar char="&#x2022;"/>"#,
            r#"<a:buSzPct val="80000"/><a:buChar char="&#x2022;"/>"#,
        ),
        &[(Lists, &[2])],
    );
    check(
        "line spacing",
        p().swap(
            S1,
            "<a:buNone/>",
            r#"<a:lnSpc><a:spcPct val="90000"/></a:lnSpc><a:buNone/>"#,
        ),
        &[],
    );
    check(
        "tab stops",
        p().swap(
            S1,
            "<a:buNone/>",
            r#"<a:buNone/><a:tabLst><a:tab pos="914400" algn="l"/></a:tabLst>"#,
        ),
        &[],
    );
    check(
        "unsupported tab alignment",
        p().swap(
            S1,
            "<a:buNone/>",
            r#"<a:buNone/><a:tabLst><a:tab pos="914400" algn="unknown"/></a:tabLst>"#,
        ),
        &[(Spacing, &[1])],
    );
    for effect in [r#"strike="dblStrike""#, r#"cap="all""#, r#"u="dbl""#] {
        check(
            effect,
            p().swap(S1, "<a:rPr ", &format!("<a:rPr {effect} ")),
            &[],
        );
    }
    check(
        "superscript",
        p().swap(S1, "<a:rPr ", r#"<a:rPr baseline="30000" "#),
        &[],
    );
    check(
        "letter spacing",
        p().swap(S1, "<a:rPr ", r#"<a:rPr spc="-1.5pt" "#),
        &[],
    );
    check(
        "line break",
        p().swap(S1, "</a:r></a:p>", "</a:r><a:br/></a:p>"),
        &[],
    );
    check(
        "more line breaks than fit",
        p().swap(
            S1,
            "</a:r></a:p>",
            &format!("</a:r>{}</a:p>", "<a:br/>".repeat(100)),
        ),
        &[(LineBreaks, &[1])],
    );
    check(
        "middle of the box",
        p().swap(
            S1,
            r#"<a:bodyPr wrap="square"/>"#,
            r#"<a:bodyPr wrap="none" lIns="0" numCol="2" rtlCol="1" anchor="ctr" vert="vert"><a:spAutoFit/></a:bodyPr>"#,
        ),
        &[],
    );
    check(
        "text turned as a whole",
        p().swap(
            S1,
            r#"<a:bodyPr wrap="square"/>"#,
            r#"<a:bodyPr wrap="square" rot="900000"/>"#,
        ),
        &[(BoxSettings, &[1])],
    );
    check(
        "Arabic font",
        p().swap(
            S1,
            "</a:solidFill></a:rPr>",
            r#"</a:solidFill><a:cs typeface="Sakkal Majalla"/></a:rPr>"#,
        ),
        &[],
    );
    check(
        "symbol font",
        p().swap(
            S1,
            "</a:solidFill></a:rPr>",
            r#"</a:solidFill><a:sym typeface="Wingdings"/></a:rPr>"#,
        ),
        &[],
    );
    check(
        "theme colour",
        p().swap(
            S3,
            r#"<a:srgbClr val="145AA0"/>"#,
            r#"<a:schemeClr val="accent1"/>"#,
        ),
        &[(ThemeColours, &[3])],
    );
    check(
        "name and description",
        p().swap(S3, r#"name="Shape 2""#, r#"name="المخطط" descr="ميناء""#),
        &[],
    );
    check(
        "separate object title",
        p().swap(
            S3,
            r#"name="Shape 2""#,
            r#"name="Shape 2" title="Overview""#,
        ),
        &[],
    );
    check(
        "language",
        p().swap(S1, r#"lang="ar-SA""#, r#"lang="ar-EG" noProof="1""#),
        &[],
    );
    check(
        "second language",
        p().swap(S1, "<a:rPr ", r#"<a:rPr altLang="en-US" "#),
        &[(Language, &[1])],
    );
    check(
        "table style",
        p().swap(S1, r#"rtl="1"/><a:tblGrid>"#, r#"rtl="1"><a:tableStyleId>{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}</a:tableStyleId></a:tblPr><a:tblGrid>"#),
        &[(TableStyles, &[1])],
    );
    check(
        "notes",
        p().swap(
            "ppt/notesSlides/notesSlide1.xml",
            "<a:r>",
            r#"<a:r><a:rPr b="1"/>"#,
        ),
        &[(NotesFormat, &[2])],
    );
    check(
        "video on a slide opened as a picture",
        p().swap(
            S2,
            "<p:nvPr/></p:nvPicPr>",
            r#"<p:nvPr><a:videoFile r:link="v1"/></p:nvPr></p:nvPicPr>"#,
        )
        .part(S2, "v1", "video", "ppt/media/media1.mp4", "movie")
        .part(
            S2,
            "v2",
            "http://schemas.microsoft.com/office/2007/relationships/media",
            "ppt/media/media1.mp4",
            "movie",
        ),
        &[(Picture, &[2]), (Video, &[2])],
    );
    check(
        "link",
        p().swap(
            S1,
            "</a:solidFill></a:rPr>",
            r#"</a:solidFill><a:hlinkClick r:id="h1"/></a:rPr>"#,
        )
        .rel(
            S1,
            "h1",
            &format!("{}/hyperlink", package::REL),
            "https://example.com/",
            r#" TargetMode="External""#,
        ),
        &[(Picture, &[1]), (Links, &[1])],
    );
}

#[test]
fn content_of_the_whole_presentation_is_named() {
    use LossKind::*;
    let p = Package::plain;
    let main = |xml: &str| {
        p().swap(
            MAIN,
            "</p:presentation>",
            &format!("{xml}</p:presentation>"),
        )
    };
    let whole: &[usize] = &[];

    check(
        "theme",
        p().swap("ppt/theme/theme1.xml", "2563EB", "00A070"),
        &[(Design, whole)],
    );
    check(
        "custom show",
        main(
            r#"<p:custShowLst><p:custShow name="قصير" id="0"><p:sldLst/></p:custShow></p:custShowLst>"#,
        ),
        &[(CustomShows, whole)],
    );
    check(
        "sections",
        main(
            r#"<p:extLst><p:ext uri="{521415D9-36F7-43E2-AB2F-B90AF26B5E84}"><p14:sectionLst xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main"/></p:ext></p:extLst>"#,
        ),
        &[(Sections, whole)],
    );
    check(
        "right to left",
        p().swap(MAIN, "<p:presentation ", r#"<p:presentation rtl="1" "#),
        &[(Direction, whole)],
    );
    let props = |xml: &str| {
        p().part(
            MAIN,
            "pp",
            "presProps",
            "ppt/presProps.xml",
            &format!(r#"<p:presentationPr xmlns:p="urn:p">{xml}</p:presentationPr>"#),
        )
    };
    check(
        "the default show",
        props(
            r#"<p:showPr showNarration="1"><p:present/><p:sldAll/><p:penClr><p:prstClr val="red"/></p:penClr></p:showPr>"#,
        ),
        &[],
    );
    check(
        "a loop",
        props(r#"<p:showPr loop="1"/>"#),
        &[(ShowSettings, whole)],
    );
    check(
        "a kiosk",
        props("<p:showPr><p:kiosk/></p:showPr>"),
        &[(ShowSettings, whole)],
    );
    for (kind, path, loss) in [
        ("vbaProject", "ppt/vbaProject.bin", Macros),
        ("font", "ppt/fonts/font1.fntdata", EmbeddedFonts),
        ("customXml", "customXml/item1.xml", CustomXml),
        (
            "notesMaster",
            "ppt/notesMasters/notesMaster1.xml",
            NotesPages,
        ),
        ("viewProps", "ppt/viewProps.xml", Properties),
    ] {
        check(
            kind,
            p().part(MAIN, "x1", kind, path, "<x/>"),
            &[(loss, whole)],
        );
    }
    check(
        "signature",
        p().part(
            "",
            "x1",
            "http://schemas.openxmlformats.org/package/2006/relationships/digital-signature/origin",
            "_xmlsignatures/origin.sigs",
            "x",
        ),
        &[(Signature, whole)],
    );
    check(
        "properties",
        p().part("", "x1", "extended-properties", "docProps/app.xml", "<x/>"),
        &[(Properties, whole)],
    );
}

/// No rule knows these, and still none of them is silent.
#[test]
fn unknown_content_is_reported() {
    use LossKind::Other;
    let p = Package::plain;
    for (what, package, slides) in [
        ("element", p().swap(S3, "</p:spPr>", "<a:future/></p:spPr>"), vec![3]),
        ("attribute", p().swap(S3, "<p:cNvSpPr/>", r#"<p:cNvSpPr future="1"/>"#), vec![3]),
        (
            "element of another vocabulary",
            p().swap(S2, END, r#"</p:cSld><t xmlns="urn:other"/></p:sld>"#),
            vec![2],
        ),
        (
            "extension",
            p().swap(S1, END, r#"</p:cSld><p:extLst><p:ext uri="{1}"><x:new xmlns:x="urn:x"/></p:ext></p:extLst></p:sld>"#),
            vec![1],
        ),
        ("relationship of a slide", p().part(S1, "x1", "future", "ppt/future.xml", "<x/>"), vec![1]),
        ("relationship of the file", p().part(MAIN, "x1", "future", "ppt/future.xml", "<x/>"), vec![]),
        ("setting", p().swap(MAIN, "<p:sldSz", "<p:future/><p:sldSz"), vec![]),
    ] {
        check(what, package, &[(Other, &slides)]);
    }
    let mut stray = p();
    stray.0.insert("ppt/stray.bin".into(), vec![1, 2, 3]);
    check("part nothing leads to", stray, &[(Other, &[])]);
}

#[test]
fn slides_keep_their_losses_when_they_move() {
    use LossKind::*;
    let package = Package::plain().swap(
        S1,
        END,
        "</p:cSld><p:transition><p:push/></p:transition></p:sld>",
    );
    let mut deck = package.import_apart();
    let at = |deck: &DeckSession| {
        deck.losses()
            .iter()
            .map(|l| l.slides.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(at(&deck), [[1]]);
    deck.move_slide(0, 2).unwrap();
    assert_eq!(at(&deck), [[3]]);
    deck.duplicate_slide(2).unwrap();
    assert_eq!(at(&deck), [[3, 4]]);
    deck.delete_slide(3).unwrap();
    deck.delete_slide(2).unwrap();
    assert!(deck.losses().is_empty());
    // Said once is enough, but not for a slide that was away at the time.
    deck.accept_losses();
    deck.undo();
    assert_eq!(
        deck.losses(),
        [Loss {
            kind: Transitions,
            slides: vec![3]
        }]
    );
    deck.accept_losses();
    assert!(deck.losses().is_empty());
}

#[test]
fn editable_opendocument_slides_do_not_report_picture_loss() {
    package::fonts();
    let deck = shara2e7_core::open(include_bytes!("../../docs/arabic.odp")).unwrap();
    let (session, _) = DeckSession::import(&deck, |_| Ok(package::png())).unwrap();
    let losses = session.losses();
    assert!(!losses.iter().any(|l| l.kind == LossKind::Picture));
    assert!(losses.iter().any(|l| l.kind == LossKind::Other));
}

#[test]
fn the_message_is_plain_and_counts_right() {
    let say = |kind, slides: &[usize], rtl| {
        message(
            &[Loss {
                kind,
                slides: slides.to_vec(),
            }],
            9,
            rtl,
        )
    };
    use LossKind::*;
    for (slides, en, ar) in [
        (vec![], "• Animations", "• الحركات"),
        (vec![3], "• Animations: slide 3", "• الحركات: الشريحة 3"),
        (
            vec![2, 5],
            "• Animations: slides 2 and 5",
            "• الحركات: الشريحتان 2 و5",
        ),
        (
            vec![1, 2, 6],
            "• Animations: slides 1, 2 and 6",
            "• الحركات: الشرائح 1 و2 و6",
        ),
        (
            vec![1, 4, 5, 6, 9],
            "• Animations: slides 1, 4 to 6 and 9",
            "• الحركات: الشرائح 1 ومن 4 إلى 6 و9",
        ),
        (
            (1..=9).collect(),
            "• Animations: all slides",
            "• الحركات: كل الشرائح",
        ),
    ] {
        assert_eq!(say(Animations, &slides, false), en);
        assert_eq!(say(Animations, &slides, true), ar);
    }
    assert!(say(Picture, &[3], false).starts_with("• Slide 3 becomes a picture,"));
    assert!(say(Picture, &[3, 4], false).starts_with("• Slides 3 and 4 become pictures,"));
    assert!(say(Picture, &[3], true).starts_with("• تصبح الشريحة 3 صورة،"));
    assert!(say(Picture, &[3, 4], true).starts_with("• تصبح الشريحتان 3 و4 صورتين،"));
    assert!(say(Picture, &[3, 4, 7], true).starts_with("• تصبح الشرائح 3 و4 و7 صورًا،"));
}
