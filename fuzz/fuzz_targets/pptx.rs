// SPDX-License-Identifier: MPL-2.0
#![no_main]
use libfuzzer_sys::fuzz_target;
use std::io::{Cursor, Write};

fn package(input: &[u8]) -> zip::result::ZipResult<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut shapes = String::new();
    for b in input.chunks_exact(6).take(32) {
        let label = if b[0] & 1 == 0 {
            "شرائح"
        } else {
            "Slides"
        };
        let preset = ["rect", "ellipse", "star5", "triangle"][b[1] as usize % 4];
        let (x, y, w, h) = (
            b[2] as u32 * 30000,
            b[3] as u32 * 16000,
            (b[4] as u32 + 1) * 12000,
            (b[5] as u32 + 1) * 9000,
        );
        shapes.push_str(&format!(r#"<p:sp><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="{preset}"/><a:solidFill><a:srgbClr val="007780"/></a:solidFill></p:spPr><p:txBody><a:p><a:pPr rtl="{}"/><a:r><a:t>{label}</a:t></a:r></a:p></p:txBody></p:sp>"#,b[0]%2));
    }
    let slide = format!(
        r#"<p:sld xmlns:p="urn:p" xmlns:a="urn:a"><p:cSld><p:spTree>{shapes}</p:spTree></p:cSld></p:sld>"#
    );
    for (name, xml) in [
        (
            "ppt/presentation.xml",
            r#"<presentation><sldIdLst><sldId id="s"/></sldIdLst><sldSz cx="12192000" cy="6858000"/></presentation>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships><Relationship Id="s" Target="slides/slide1.xml"/></Relationships>"#,
        ),
        ("ppt/slides/slide1.xml", slide.as_str()),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())?;
        zip.write_all(xml.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}
fuzz_target!(|input: &[u8]| {
    if let Ok(bytes) = package(input)
        && let Ok(deck) = shara2e7_core::open(&bytes)
        && let Some(slide) = deck.slides.first()
    {
        let _ = shara2e7_render::thumbnail(slide);
    }
});
