// SPDX-License-Identifier: MPL-2.0
use shara2e7_core::{Fill, Item, open};
use std::io::{Cursor, Write};
fn archive(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, xml) in parts {
        z.start_file(
            *path,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        z.write_all(xml.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}
fn ppt(extra: &str) -> Vec<u8> {
    archive(&[
        (
            "ppt/presentation.xml",
            r#"<presentation xmlns:r="urn:r"><sldIdLst><sldId id="256" r:id="s"/></sldIdLst><sldSz cx="9525000" cy="5715000"/></presentation>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships><Relationship Id="s" Target="slides/s.xml"/></Relationships>"#,
        ),
        (
            "ppt/slides/_rels/s.xml.rels",
            r#"<Relationships><Relationship Id="l" Type="x/slideLayout" Target="../layouts/l.xml"/><Relationship Id="n" Type="x/notesSlide" Target="../notes/n.xml"/><Relationship Id="u" TargetMode="External" Target="https://example.test/"/></Relationships>"#,
        ),
        (
            "ppt/notes/n.xml",
            "<notes><sp><txBody><p><r><t>Speak</t></r></p></txBody></sp></notes>",
        ),
        (
            "ppt/layouts/_rels/l.xml.rels",
            r#"<Relationships><Relationship Type="x/slideMaster" Target="../masters/m.xml"/></Relationships>"#,
        ),
        (
            "ppt/masters/_rels/m.xml.rels",
            r#"<Relationships><Relationship Type="x/theme" Target="../theme/t.xml"/></Relationships>"#,
        ),
        (
            "ppt/theme/t.xml",
            r#"<theme><clrScheme><accent1><srgbClr val="FF0000"/></accent1></clrScheme></theme>"#,
        ),
        (
            "ppt/masters/m.xml",
            r#"<sldMaster><clrMap tx1="accent1"/><cSld><spTree><sp><nvSpPr><nvPr><ph type="body"/></nvPr></nvSpPr><spPr><xfrm><off x="95250" y="0"/><ext cx="7620000" cy="3810000"/></xfrm></spPr><txBody><lstStyle><lvl1pPr><defRPr sz="3000"/></lvl1pPr></lstStyle></txBody></sp></spTree></cSld></sldMaster>"#,
        ),
        (
            "ppt/layouts/l.xml",
            r#"<sldLayout><cSld><spTree><sp><nvSpPr><nvPr><ph idx="4" type="body"/></nvPr></nvSpPr></sp></spTree></cSld></sldLayout>"#,
        ),
        (
            "ppt/slides/s.xml",
            &format!(
                r#"<sld show="0"><cSld><spTree><sp><nvSpPr><nvPr><ph idx="4"/></nvPr></nvSpPr><spPr><solidFill><schemeClr val="tx1"><lumMod val="50000"/><alpha val="60000"/></schemeClr></solidFill></spPr><txBody><bodyPr><normAutofit fontScale="75000" lnSpcReduction="10000"/></bodyPr><p><pPr rtl="1"><buChar char="•"/></pPr><r><rPr><hlinkClick id="u"/></rPr><t>مرحبا بالعالم</t></r></p></txBody></sp>{extra}</spTree></cSld></sld>"#
            ),
        ),
    ])
}
#[test]
fn inheritance_and_theme() {
    let d = open(&ppt("")).unwrap();
    let sl = d.slide(0).unwrap();
    let p = &sl.page;
    assert_eq!(p.width, 1000.);
    let Item::Shape(s) = &p.items[0] else {
        panic!()
    };
    assert_eq!(s.path.bounds().left(), 10.);
    assert!(matches!(s.fill, Some(Fill::Solid([127 | 128, 0, 0, 153]))));
}
#[test]
fn rtl_autofit_bullet() {
    let d = open(&ppt("")).unwrap();
    let sl = d.slide(0).unwrap();
    let t = &sl.paragraphs[0];
    assert_eq!(t.size, 30.);
    assert!(t.rtl && t.text.starts_with("•") && t.text.contains("مرحبا"));
    assert_eq!(t.reduction, 0.1);
}
#[test]
fn notes_links_hidden() {
    let d = open(&ppt("")).unwrap();
    let s = d.slide(0).unwrap();
    assert!(s.hidden);
    assert_eq!(s.notes, "Speak");
    assert_eq!(s.page.links[0].1, "https://example.test/");
}
#[test]
fn grouped_table() {
    let d=open(&ppt(r#"<grpSp><grpSpPr><xfrm><off x="952500" y="0"/><ext cx="1905000" cy="952500"/><chOff x="0" y="0"/><chExt cx="952500" cy="952500"/></xfrm></grpSpPr><graphicFrame><xfrm><off x="0" y="0"/><ext cx="952500" cy="952500"/></xfrm><tbl><tblGrid><gridCol w="476250"/><gridCol w="476250"/></tblGrid><tr h="952500"><tc gridSpan="2"><tcPr><solidFill><srgbClr val="00FF00"/></solidFill></tcPr></tc><tc hMerge="1"/></tr></tbl></graphicFrame></grpSp>"#)).unwrap();
    let sl = d.slide(0).unwrap();
    let Item::Group {
        transform, items, ..
    } = sl.page.items.last().unwrap()
    else {
        panic!()
    };
    assert_eq!((transform.sx, transform.tx), (2., 100.));
    let Item::Shape(s) = &items[0] else { panic!() };
    assert_eq!(s.path.bounds().width(), 100.);
}
#[test]
fn hostile_archive() {
    for bad in ["../x", "/x", "a\\b", "C:/a"] {
        assert!(
            open(&archive(&[
                (bad, ""),
                ("content.xml", "<presentation><page/></presentation>")
            ]))
            .is_err()
        )
    }
}
#[test]
fn xml_limits() {
    for bad in [
        "<!DOCTYPE x [<!ENTITY b 'boom'>]><page>&b;</page>".to_string(),
        format!("{}<page/>{}", "<g>".repeat(90), "</g>".repeat(90)),
    ] {
        assert!(open(&archive(&[("content.xml", &bad)])).is_err())
    }
}
#[test]
fn odp() {
    let d=open(&archive(&[("content.xml",r#"<presentation><style name="dp" family="drawing-page"><drawing-page-properties visibility="hidden"/></style><page style-name="dp"><frame x="1cm" width="4in" height="1in"><text-box><p>مرحبا</p></text-box></frame><notes><p>Note</p></notes></page></presentation>"#)])).unwrap();
    let sl = d.slide(0).unwrap();
    assert_eq!(sl.notes, "Note");
    assert!(sl.hidden);
    assert_eq!(sl.paragraphs.len(), 1);
}

#[test]
fn linked_picture_stays_inert() {
    let d=open(&ppt(r#"<pic><spPr><xfrm><off x="0" y="0"/><ext cx="952500" cy="952500"/></xfrm></spPr><blipFill><blip link="u"/></blipFill></pic>"#)).unwrap();
    let sl = d.slide(0).unwrap();
    assert_eq!(d.external, ["https://example.test/"]);
    assert!(
        matches!(sl.page.items.last(),Some(Item::Placeholder{reference,..}) if reference=="https://example.test/")
    );
}
#[test]
fn transformed_custom_geometry() {
    let d=open(&ppt(r#"<sp><spPr><xfrm><off x="0" y="0"/><ext cx="952500" cy="952500"/></xfrm><solidFill><srgbClr val="000000"><tint val="50000"/><shade val="50000"/><lumOff val="10000"/></srgbClr></solidFill><custGeom><pathLst><path w="10" h="10"><moveTo><pt x="0" y="0"/></moveTo><lnTo><pt x="8" y="0"/></lnTo><lnTo><pt x="4" y="10"/></lnTo><close/></path></pathLst></custGeom></spPr></sp>"#)).unwrap();
    let sl = d.slide(0).unwrap();
    let Some(Item::Shape(shape)) = sl.page.items.last() else {
        panic!()
    };
    assert_eq!(shape.path.bounds().width(), 80.);
    assert!(matches!(
        shape.fill,
        Some(Fill::Solid([162, 162, 162, 255]))
    ));
}
#[test]
fn automatic_numbering() {
    let d=open(&ppt(r#"<sp><spPr><xfrm><off x="0" y="0"/><ext cx="9525000" cy="952500"/></xfrm></spPr><txBody><p><pPr lvl="1"><buAutoNum startAt="3"/></pPr><r><t>Three</t></r></p><p><pPr lvl="1"><buAutoNum/></pPr><r><t>Four</t></r></p></txBody></sp>"#)).unwrap();
    let sl = d.slide(0).unwrap();
    let paragraphs = &sl.paragraphs;
    assert_eq!(paragraphs[1].text, "3. Three");
    assert_eq!(paragraphs[2].text, "4. Four");
    assert_eq!(paragraphs[2].level, 1);
}
#[test]
fn rejects_compression_bomb() {
    let xml = format!(
        "<presentation><page/>{}</presentation>",
        " ".repeat(1_000_000)
    );
    let bytes = archive(&[("content.xml", &xml)]);
    assert!(open(&bytes).is_err());
}
#[test]
fn odp_style_inheritance_and_master() {
    let d=open(&archive(&[("styles.xml",r##"<styles><page-layout name="wide"><page-layout-properties page-width="10in" page-height="6in"/></page-layout><master-page name="main" page-layout-name="wide"><rect width="1in" height="1in" fill-color="#123456"/></master-page><style name="base"><text-properties font-size="18pt"/></style><style name="derived" parent-style-name="base"/></styles>"##),("content.xml",r#"<presentation><page master-page-name="main"><frame width="3in" height="1in"><text-box><p style-name="derived">Hello</p></text-box></frame></page></presentation>"#)])).unwrap();
    let s = d.slide(0).unwrap();
    assert_eq!(s.page.width, 960.);
    assert_eq!(s.page.height, 576.);
    assert_eq!(s.paragraphs[0].size, 24.);
    assert!(s.notes.is_empty());
    assert!(matches!(s.page.items[0], Item::Shape(_)));
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn text_respects_frame_origin() {
    let d=open(&archive(&[("content.xml",r#"<presentation><page><frame x="2in" y="3in" width="4in" height="1in"><text-box><p>Hello</p></text-box></frame></page></presentation>"#)])).unwrap();
    let sl = d.slide(0).unwrap();
    let Item::Shape(shape) = &sl.page.items[0] else {
        panic!()
    };
    let origin=open(&archive(&[("content.xml",r#"<presentation><page><frame width="4in" height="1in"><p>Hello</p></frame></page></presentation>"#)])).unwrap();
    let osl = origin.slide(0).unwrap();
    let Item::Shape(base) = &osl.page.items[0] else {
        panic!()
    };
    assert_eq!(shape.path.bounds().left(), base.path.bounds().left() + 192.);
    assert_eq!(shape.path.bounds().top(), base.path.bounds().top() + 288.);
}
