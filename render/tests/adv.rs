// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
use shara2e7_core::open;
use shara2e7_render::render;
use std::io::{Cursor, Write};
use std::time::Instant;
fn archive(parts: &[(&str, String)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (p, d) in parts {
        z.start_file(
            *p,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        z.write_all(d.as_bytes()).unwrap();
    }
    z.finish().unwrap().into_inner()
}
#[test]
fn r1_odp_composite_scale_render() {
    let mut body = r##"<rect x="0" y="0" width="10" height="10" fill-color="#FF0000" stroke-color="#000000" stroke-width="200"/>"##.to_string();
    for _ in 0..10 {
        body = format!(r#"<g transform="scale(1000)">{body}</g>"#);
    }
    let d = open(&archive(&[
        ("styles.xml", "<styles/>".into()),
        (
            "content.xml",
            format!("<presentation><page>{body}</page></presentation>"),
        ),
    ]))
    .unwrap();
    let sl = d.slide(0).unwrap();
    let t = Instant::now();
    let r = render(&sl, 512);
    assert!(r.is_ok());
    eprintln!(
        "R1 render {:?} -> {:?}",
        t.elapsed(),
        r.as_ref().map(|p| p.width()).map_err(|e| e.to_string())
    );
}
#[test]
fn r2_many_fullslide_shapes_render_time() {
    // 128 full-canvas rectangles on one ODP slide
    let body: String = (0..128)
        .map(|i| {
            format!(
                r##"<rect x="0" y="0" width="1280" height="720" fill-color="#{:06X}"/>"##,
                i * 97 % 0xFFFFFF
            )
        })
        .collect();
    let bytes = archive(&[
        ("styles.xml", "<styles/>".into()),
        (
            "content.xml",
            format!("<presentation><page>{body}</page></presentation>"),
        ),
    ]);
    let d = open(&bytes).unwrap();
    let sl = d.slide(0).unwrap();
    eprintln!(
        "R2 input {} bytes items {} truncated {}",
        bytes.len(),
        sl.page.items.len(),
        sl.truncated
    );
    let t = Instant::now();
    let r = render(&sl, 512);
    assert!(r.is_ok());
    eprintln!(
        "R2 render {:?} -> {:?}",
        t.elapsed(),
        r.as_ref().map(|p| p.width()).map_err(|e| e.to_string())
    );
}

#[test]
fn superseded_frame_is_cancelled() {
    let d=open(&archive(&[("content.xml",r##"<presentation><page><rect width="10" height="10" fill-color="#004455"/></page></presentation>"##.into())])).unwrap();
    assert!(shara2e7_render::render_cancellable(&d.slide(0).unwrap(), 128, &|| true).is_err());
}
