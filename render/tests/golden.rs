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
    assert_eq!(deck.slides.len(), 3);
    let frame = render(&deck.slides[0], 960).unwrap();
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
