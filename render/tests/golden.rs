// SPDX-License-Identifier: MPL-2.0
#![cfg(all(feature = "bundled-fonts", not(target_arch = "wasm32")))]
use shara2e7_render::{Pixmap, render};
use std::io::{Cursor, Write};

fn example(arabic: bool) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    z.start_file("mimetype", options).unwrap();
    z.write_all(b"application/vnd.oasis.opendocument.presentation")
        .unwrap();
    let ns = r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:draw="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0" xmlns:svg="urn:oasis:names:tc:opendocument:xmlns:svg-compatible:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:presentation="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" office:version="1.3""#;
    z.start_file("META-INF/manifest.xml", options).unwrap();
    z.write_all(br#"<manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0" manifest:version="1.3">
    <manifest:file-entry manifest:full-path="/" manifest:media-type="application/vnd.oasis.opendocument.presentation"/>
    <manifest:file-entry manifest:full-path="content.xml" manifest:media-type="text/xml"/>
    <manifest:file-entry manifest:full-path="styles.xml" manifest:media-type="text/xml"/>
    </manifest:manifest>"#).unwrap();
    z.start_file("styles.xml", options).unwrap();
    write!(z,r#"<office:document-styles {ns}><office:automatic-styles>
    <style:page-layout style:name="wide"><style:page-layout-properties fo:page-width="960pt" fo:page-height="540pt" style:print-orientation="landscape"/></style:page-layout>
    </office:automatic-styles><office:master-styles><style:master-page style:name="default" style:page-layout-name="wide"/></office:master-styles></office:document-styles>"#).unwrap();
    let (titles, sub, notes, align) = if arabic {
        (
            ["مدن على الماء", "البندقية", "الإسكندرية"],
            "رحلة على ساحل البحر المتوسط",
            "ابدأ بسؤال عن علاقة المدينة بالبحر.",
            "right",
        )
    } else {
        (
            ["Cities on water", "Venice", "Alexandria"],
            "A journey along the Mediterranean",
            "Open with a question about the city's relationship with the sea.",
            "left",
        )
    };
    let mut xml = format!(
        r##"<office:document-content {ns}><office:automatic-styles>
 <style:style style:name="paper" style:family="drawing-page"><style:drawing-page-properties draw:fill="solid" draw:fill-color="#F9F4E9"/></style:style>
 <style:style style:name="sea" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#075C67"/></style:style>
 <style:style style:name="wave" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#41A6A2"/></style:style>
 <style:style style:name="sun" style:family="graphic"><style:graphic-properties draw:fill="solid" draw:fill-color="#E77844"/></style:style>
 <style:style style:name="title" style:family="paragraph"><style:paragraph-properties fo:text-align="{align}"/><style:text-properties fo:color="#103B46" fo:font-weight="bold" fo:font-size="66pt"/></style:style>
 <style:style style:name="sub" style:family="paragraph"><style:paragraph-properties fo:text-align="{align}"/><style:text-properties fo:color="#075C67" fo:font-size="28pt"/></style:style>
 </office:automatic-styles><office:body><office:presentation>"##
    );
    for (i, title) in titles.iter().enumerate() {
        let sun = if arabic { 110 + i * 90 } else { 870 - i * 90 };
        xml.push_str(&format!(r#"<draw:page draw:name="Slide {i}" draw:master-page-name="default" draw:style-name="paper">
 <draw:ellipse draw:style-name="sun" svg:x="{sun}px" svg:y="305px" svg:width="290px" svg:height="290px"/>
 <draw:rect draw:style-name="wave" svg:x="0px" svg:y="494px" svg:width="1280px" svg:height="226px"/>
 <draw:ellipse draw:style-name="sea" svg:x="-290px" svg:y="540px" svg:width="1940px" svg:height="760px"/>
 <draw:frame svg:x="90px" svg:y="100px" svg:width="1100px" svg:height="150px"><draw:text-box><text:p text:style-name="title">{title}</text:p></draw:text-box></draw:frame>
 <draw:frame svg:x="90px" svg:y="238px" svg:width="1100px" svg:height="110px"><draw:text-box><text:p text:style-name="sub">{sub}</text:p></draw:text-box></draw:frame>
 <presentation:notes><draw:frame><draw:text-box><text:p>{notes}</text:p></draw:text-box></draw:frame></presentation:notes>
 </draw:page>"#));
    }
    xml.push_str("</office:presentation></office:body></office:document-content>");
    z.start_file("content.xml", options).unwrap();
    z.write_all(xml.as_bytes()).unwrap();
    z.finish().unwrap().into_inner()
}
fn golden(name: &str, arabic: bool) {
    let bytes = example(arabic);
    let deck = shara2e7_core::open(&bytes).unwrap();
    assert_eq!(deck.len(), 3);
    let frame = render(&deck.slide(0).unwrap(), 960).unwrap();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs");
    let png = dir.join(format!("{name}-slide.png"));
    if std::env::var_os("UPDATE_GOLDENS").is_some() {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{name}.odp")), bytes).unwrap();
        frame.save_png(&png).unwrap();
    }
    let expected = Pixmap::load_png(png).unwrap();
    assert_eq!(frame.width(), expected.width());
    assert_eq!(frame.height(), expected.height());
    let changed = frame
        .data()
        .iter()
        .zip(expected.data())
        .filter(|(a, b)| a.abs_diff(**b) > 2)
        .count();
    assert!(changed < 100, "{changed} channel samples differ");
}
#[test]
fn english() {
    golden("english", false)
}
#[test]
fn arabic() {
    golden("arabic", true)
}

fn pptx(table: bool) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    let mut part = |name: &str, xml: &str| {
        z.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(xml.as_bytes()).unwrap();
    };
    part(
        "ppt/presentation.xml",
        r#"<presentation xmlns:r="urn:r"><sldIdLst><sldId r:id="a"/></sldIdLst><sldSz cx="9144000" cy="5143500"/></presentation>"#,
    );
    part(
        "ppt/_rels/presentation.xml.rels",
        r#"<Relationships><Relationship Id="a" Target="slides/one.xml"/></Relationships>"#,
    );
    part(
        "ppt/slides/_rels/one.xml.rels",
        r#"<Relationships><Relationship Id="l" Type="x/slideLayout" Target="../layouts/layout.xml"/></Relationships>"#,
    );
    part(
        "ppt/layouts/layout.xml",
        r#"<sldLayout><cSld><spTree><sp><nvSpPr><nvPr><ph idx="7" type="title"/></nvPr></nvSpPr><spPr><xfrm><off x="381000" y="285750"/><ext cx="8382000" cy="1428750"/></xfrm></spPr><txBody><lstStyle><lvl1pPr><defRPr sz="3300" b="1"><solidFill><srgbClr val="075C67"/></solidFill></defRPr></lvl1pPr></lstStyle></txBody></sp></spTree></cSld></sldLayout>"#,
    );
    let content = if table {
        r#"<graphicFrame><xfrm><off x="476250" y="1810000"/><ext cx="8191500" cy="1714500"/></xfrm><tbl><tblPr rtl="1" firstRow="1" bandRow="1"><tableStyleId>{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}</tableStyleId></tblPr><tblGrid><gridCol w="4095750"/><gridCol w="4095750"/></tblGrid>
        <tr h="857250"><tc><txBody><p><pPr rtl="1"/><r><t>المدينة</t></r></p></txBody><tcPr anchor="ctr"/></tc><tc><txBody><p><pPr rtl="1"/><r><t>الدولة</t></r></p></txBody><tcPr anchor="ctr"/></tc></tr>
        <tr h="857250"><tc><txBody><p><pPr rtl="1"/><r><t>الإسكندرية</t></r></p></txBody><tcPr anchor="ctr"/></tc><tc><txBody><p><pPr rtl="1"/><r><t>مصر</t></r></p></txBody><tcPr anchor="ctr"/></tc></tr></tbl></graphicFrame>"#
    } else {
        r#"<sp><spPr><xfrm><off x="381000" y="1714500"/><ext cx="8382000" cy="3124200"/></xfrm></spPr><txBody><lstStyle><lvl1pPr rtl="1"><defRPr sz="2500"><cs typeface="Noto Naskh Arabic"/></defRPr></lvl1pPr></lstStyle>
        <p><pPr><buChar char="•"/></pPr><r><t>شَواطِئُ البَحْرِ المُتَوَسِّطِ</t></r><br/><r><t>مِنَ الإِسْكَنْدَرِيَّةِ إِلَى البُنْدُقِيَّةِ</t></r></p>
        <p><pPr><buAutoNum type="arabicPeriod"/></pPr><r><t>رحلة بين الموانئ</t></r></p></txBody></sp>"#
    };
    part(
        "ppt/slides/one.xml",
        &format!(
            r#"<sld><cSld><bg><bgPr><solidFill><srgbClr val="F9F4E9"/></solidFill></bgPr></bg><spTree><sp><nvSpPr><nvPr><ph idx="7"/></nvPr></nvSpPr><txBody><p><pPr rtl="1"/><r><t>مدن على الماء</t></r></p></txBody></sp>{content}</spTree></cSld></sld>"#
        ),
    );
    z.finish().unwrap().into_inner()
}
fn compare_pptx(name: &str, table: bool) {
    let bytes = pptx(table);
    let deck = shara2e7_core::open(&bytes).unwrap();
    let slide = deck.slide(0).unwrap();
    assert!(!slide.truncated && slide.paragraphs.len() >= 3);
    let frame = render(&slide, 960).unwrap();
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs");
    let png = dir.join(format!("{name}.png"));
    if std::env::var_os("UPDATE_GOLDENS").is_some() {
        frame.save_png(&png).unwrap();
        std::fs::write(dir.join(format!("{name}.pptx")), bytes).unwrap();
    }
    let expected = Pixmap::load_png(png).unwrap();
    assert_eq!(
        (frame.width(), frame.height()),
        (expected.width(), expected.height())
    );
    let changed = frame
        .data()
        .iter()
        .zip(expected.data())
        .filter(|(a, b)| a.abs_diff(**b) > 2)
        .count();
    // What was drawn is with the pictures of CI, to look at the difference.
    if changed >= 100
        && let Some(dir) = std::env::var_os("EDITOR_SNAPSHOTS")
    {
        std::fs::create_dir_all(&dir).unwrap();
        let drawn = std::path::Path::new(&dir).join(format!("golden-{name}.png"));
        frame.save_png(drawn).unwrap();
    }
    assert!(changed < 100, "{changed} channel samples differ")
}
#[test]
fn pptx_arabic_breaks_bullets_and_placeholder() {
    compare_pptx("pptx-text", false)
}
#[test]
fn pptx_rtl_table() {
    compare_pptx("pptx-table", true)
}
