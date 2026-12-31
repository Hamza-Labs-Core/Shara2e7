// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
// Round-3 render cost and cancellation reproductions.
use shara2e7_core::open;
use shara2e7_render::{render, render_cancellable};
use std::io::{Cursor, Write};
use std::time::{Duration, Instant};

fn archive(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (p, d) in parts {
        z.start_file(
            p.as_str(),
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        z.write_all(d).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn s(p: &str, x: impl Into<Vec<u8>>) -> (String, Vec<u8>) {
    (p.to_string(), x.into())
}

fn pptx(tree: &str, extra: Vec<(String, Vec<u8>)>, slide_rels: &str) -> Vec<u8> {
    let mut parts = vec![
        s(
            "ppt/presentation.xml",
            r#"<presentation xmlns:r="urn:r"><sldIdLst><sldId id="256" r:id="s0"/></sldIdLst><sldSz cx="12192000" cy="6858000"/></presentation>"#,
        ),
        s(
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships><Relationship Id="s0" Target="slides/s0.xml"/></Relationships>"#,
        ),
        s("ppt/slides/_rels/s0.xml.rels", slide_rels),
        s(
            "ppt/slides/s0.xml",
            format!("<sld><cSld><spTree>{tree}</spTree></cSld></sld>"),
        ),
    ];
    parts.extend(extra);
    archive(&parts)
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut pix = shara2e7_render::Pixmap::new(w, h).unwrap();
    for (i, px) in pix.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        px[0] = (i % 251) as u8;
        px[1] = ((i / 3) % 251) as u8;
        px[2] = 90;
        px[3] = 255;
    }
    pix.encode_png().unwrap()
}

fn cancel_latency(slide: &shara2e7_core::Slide, after: Duration) -> (Duration, Duration) {
    let start = Instant::now();
    let cell = std::cell::Cell::new(None::<Instant>);
    let cancel = || {
        if start.elapsed() >= after {
            if cell.get().is_none() {
                cell.set(Some(Instant::now()));
            }
            true
        } else {
            false
        }
    };
    let _ = render_cancellable(slide, 2048, &cancel);
    let end = Instant::now();
    (end - start, cell.get().map_or(Duration::ZERO, |f| end - f))
}

#[test]
fn r3_dense_custgeom_zigzag_render_and_cancel() {
    let mut pts = String::from(r#"<moveTo><pt x="0" y="0"/></moveTo>"#);
    for i in 0..30_000u32 {
        let x = (i * 37) % 100000;
        let y = if i % 2 == 0 { 0 } else { 100000 };
        pts.push_str(&format!(r#"<lnTo><pt x="{x}" y="{y}"/></lnTo>"#));
    }
    // Filled-only 30k zigzag AND thin-stroked zigzag (Neon's repros).
    for (tag, paint_xml) in [
        (
            "fill-only",
            r#"<solidFill><srgbClr val="FF0000"/></solidFill>"#,
        ),
        (
            "thin-stroke",
            r#"<ln w="19050"><solidFill><srgbClr val="000000"/></solidFill></ln>"#,
        ),
        (
            "thick-stroke",
            r#"<solidFill><srgbClr val="FF0000"/></solidFill><ln w="635000"><solidFill><srgbClr val="0000FF"/></solidFill></ln>"#,
        ),
    ] {
        let tree = format!(
            r#"<sp><spPr><xfrm><off x="0" y="0"/><ext cx="12192000" cy="6858000"/></xfrm><custGeom><pathLst><path w="100000" h="100000">{pts}</path></pathLst></custGeom>{paint_xml}</spPr></sp>"#
        );
        let bytes = pptx(&tree, vec![], "<Relationships/>");
        let d = open(&bytes).unwrap();
        let sl = d.slide(0).unwrap();
        let t = Instant::now();
        let r = render(&sl, 2048);
        let full = t.elapsed();
        let (total, lat) = cancel_latency(&sl, Duration::from_millis(1));
        eprintln!(
            "R3-zigzag-{tag}: {} KB, render {full:?} ok={}, cancel total {total:?} lat {lat:?}",
            bytes.len() / 1024,
            r.is_ok()
        );
        assert!(
            full < Duration::from_secs(2),
            "zigzag-{tag} render took {full:?} (>= 2s)"
        );
        assert!(
            lat < Duration::from_millis(250),
            "zigzag-{tag} cancel latency {lat:?} (>= 250ms)"
        );
    }
}

#[test]
fn r3_odp_100_paths_400_segments() {
    let mut d_attr = String::from("M 0 0");
    for i in 0..400u32 {
        let x = (i * 37) % 1000;
        let y = if i % 2 == 0 { 0 } else { 1000 };
        d_attr.push_str(&format!(" L {x} {y}"));
    }
    d_attr.push_str(" Z");
    let paths: String = (0..100)
        .map(|_| {
            format!(
                r##"<path x="0" y="0" width="1280" height="720" viewBox="0 0 1000 1000" d="{d_attr}" fill-color="#FF0000"/>"##
            )
        })
        .collect();
    let bytes = archive(&[
        s("styles.xml", "<styles/>"),
        s(
            "content.xml",
            format!("<presentation><page>{paths}</page></presentation>"),
        ),
    ]);
    let d = open(&bytes).unwrap();
    let sl = d.slide(0).unwrap();
    let t = Instant::now();
    let r = render(&sl, 2048);
    let el = t.elapsed();
    eprintln!(
        "R3-odp-paths: {} KB, render {el:?} ok={}",
        bytes.len() / 1024,
        r.is_ok()
    );
    assert!(
        el < Duration::from_secs(2),
        "ODP 100x400 paths render took {el:?} (>= 2s)"
    );
}

#[test]
fn r3_100_fullslide_pictures() {
    let pics: String = (0..100)
        .map(|_| {
            r#"<pic><blipFill><blip embed="p0"/><stretch/></blipFill><spPr><xfrm><off x="0" y="0"/><ext cx="12192000" cy="6858000"/></xfrm></spPr></pic>"#
        })
        .collect();
    let bytes = pptx(
        &pics,
        vec![s("ppt/media/p0.png", png(256, 256))],
        r#"<Relationships><Relationship Id="p0" Type="x/image" Target="../media/p0.png"/></Relationships>"#,
    );
    let d = open(&bytes).unwrap();
    let sl = d.slide(0).unwrap();
    let t = Instant::now();
    let r = render(&sl, 2048);
    let el = t.elapsed();
    eprintln!(
        "R3-100-pics: {} KB, render {el:?} ok={}",
        bytes.len() / 1024,
        r.is_ok()
    );
    assert!(
        el < Duration::from_secs(2),
        "100 full-slide pictures render took {el:?} (>= 2s)"
    );
}

#[test]
fn r3_100_fullslide_64stop_gradients() {
    let stops: String = (0..64)
        .map(|i| {
            let pos = i * 100000 / 63;
            let c = if i % 2 == 0 { "FF0000" } else { "0000FF" };
            format!(r#"<gs pos="{pos}"><srgbClr val="{c}"/></gs>"#)
        })
        .collect();
    let rects: String = (0..100)
        .map(|_| {
            format!(
                r#"<sp><spPr><xfrm><off x="0" y="0"/><ext cx="12192000" cy="6858000"/></xfrm><gradFill><gsLst>{stops}</gsLst><lin ang="2700000"/></gradFill></spPr></sp>"#
            )
        })
        .collect();
    let bytes = pptx(&rects, vec![], "<Relationships/>");
    let d = open(&bytes).unwrap();
    let sl = d.slide(0).unwrap();
    let t = Instant::now();
    let r = render(&sl, 2048);
    let el = t.elapsed();
    eprintln!(
        "R3-100-grads: {} KB, render {el:?} ok={}",
        bytes.len() / 1024,
        r.is_ok()
    );
    assert!(
        el < Duration::from_secs(2),
        "100 full-slide 64-stop gradients render took {el:?} (>= 2s)"
    );
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn r3_legitimate_arabic_text_slide_renders_cleanly() {
    let line = "مرحبا بكم في هذه المحاضرة عن تاريخ العلوم والرياضيات في الحضارة العربية. ";
    let body: String = (0..30)
        .map(|_| {
            format!(
                "<p><pPr rtl=\"1\"/><r><rPr sz=\"800\"/><t>{}</t></r></p>",
                line.repeat(4)
            )
        })
        .collect();
    let bytes = pptx(
        &format!(
            r#"<sp><spPr><xfrm><off x="0" y="0"/><ext cx="12192000" cy="6858000"/></xfrm></spPr><txBody><bodyPr/>{body}</txBody></sp>"#
        ),
        vec![],
        "<Relationships/>",
    );
    let d = open(&bytes).unwrap();
    let sl = d.slide(0).unwrap();
    let t = Instant::now();
    let r = render(&sl, 2048);
    let el = t.elapsed();
    eprintln!("R3-arabic-text: render {el:?} ok={}", r.is_ok());
    assert!(
        r.is_ok(),
        "legitimate Arabic text slide failed to render: {:?}",
        r.err()
    );
    assert!(el < Duration::from_secs(2));
}

#[test]
fn partial_rosoom_render_is_rejected_for_direct_and_editor_import() {
    // 16 overlapping 1280x720 images pass Shara2e7's 240M preflight (~177M)
    // but exceed Rosoom's 800M work budget (~885M), returning `partial = true`.
    let frames: String = (0..16)
        .map(|_| r#"<frame x="0" y="0" width="1280" height="720"><image href="p0.png"/></frame>"#)
        .collect();
    let presentation = |objects: &str| {
        let bytes = archive(&[
            s("styles.xml", "<styles/>"),
            s(
                "content.xml",
                format!("<presentation><page>{objects}</page></presentation>"),
            ),
            s("p0.png", png(64, 64)),
        ]);
        open(&bytes).unwrap()
    };

    // Individual pictures are editable and require no raster at import.
    let (session, flat) = shara2e7_core::edit::DeckSession::import(&presentation(&frames), |_| {
        panic!("native images should not be rasterized")
    })
    .unwrap();
    assert!(!flat);
    assert_eq!(session.slides()[0].elements.len(), 16);

    // An unsupported group must rasterize the same overlapping pictures as
    // one object. Both direct rendering and editor import must reject it.
    let deck = presentation(&format!("<g>{frames}</g>"));
    let slide = deck.slide(0).unwrap();
    let err = render(&slide, 1280).unwrap_err();
    assert!(
        err.to_string().contains("render work limit"),
        "unexpected error: {err}"
    );
    let import_err =
        shara2e7_core::edit::DeckSession::import(&deck, |s| Ok(render(s, 1280)?.encode_png()?))
            .expect_err("ODP object import must reject partial rasters");
    assert!(
        import_err.to_string().contains("render work limit"),
        "unexpected import error: {import_err}"
    );
}

/// Rings of a gradient around the middle: circles, rectangles like the box, or ovals in an
/// ellipse. White is in the middle and black at the sides.
#[test]
fn rings_of_a_gradient_have_the_form_they_say() {
    let grey = |form: &str, path: &str| -> [u8; 3] {
        let tree = format!(
            r#"<sp><spPr><xfrm><off x="0" y="0"/><ext cx="12192000" cy="6858000"/></xfrm><prstGeom prst="{form}"/><gradFill><gsLst><gs pos="0"><srgbClr val="FFFFFF"/></gs><gs pos="100000"><srgbClr val="000000"/></gs></gsLst><path path="{path}"><fillToRect l="50000" t="50000" r="50000" b="50000"/></path></gradFill></spPr></sp>"#
        );
        let deck = open(&pptx(&tree, vec![], "<Relationships/>")).unwrap();
        let pix = render(&deck.slide(0).unwrap(), 1280).unwrap();
        // Halfway to the left side, to the top, and to the corner.
        [(320, 360), (640, 180), (320, 180)].map(|(x, y)| pix.pixel(x, y).unwrap().red())
    };
    let near = |found: [u8; 3], wanted: [u8; 3]| {
        let close = found.iter().zip(wanted).all(|(a, b)| a.abs_diff(b) <= 6);
        assert!(close, "{found:?} instead of {wanted:?}");
    };
    // A circle reaches the corner, 734 pixels away.
    near(grey("rect", "circle"), [144, 192, 128]);
    near(grey("rect", "rect"), [128, 128, 128]);
    near(grey("ellipse", "rect"), [128, 128, 128]);
    near(grey("rect", "shape"), [128, 128, 128]);
    near(grey("ellipse", "shape"), [128, 128, 75]);
}
