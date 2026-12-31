// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
// Round-3 review reproductions. Each test asserts the correct behaviour.
use shara2e7_core::{Fill, Item, edit::ListItem, open};
use std::io::{Cursor, Write};
use std::time::Instant;

#[cfg(not(feature = "bundled-fonts"))]
mod common;

fn archive(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, data) in parts {
        z.start_file(
            path.as_str(),
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn s(p: &str, x: impl Into<Vec<u8>>) -> (String, Vec<u8>) {
    (p.to_string(), x.into())
}

const THEME: &str = r#"<theme><clrScheme><dk1><srgbClr val="000000"/></dk1><lt1><srgbClr val="FFFFFF"/></lt1><accent1><srgbClr val="FF0000"/></accent1></clrScheme></theme>"#;
const DEFAULT_MASTER: &str =
    r#"<sldMaster><clrMap bg1="lt1" tx1="dk1"/><cSld><spTree/></cSld></sldMaster>"#;
const DEFAULT_LAYOUT: &str = r#"<sldLayout><cSld><spTree/></cSld></sldLayout>"#;
const BOX: &str = r#"<xfrm><off x="0" y="0"/><ext cx="4762500" cy="952500"/></xfrm>"#;

fn slide(tree: &str) -> String {
    format!("<sld><cSld><spTree>{tree}</spTree></cSld></sld>")
}

fn deck(master: &str, layout: &str, slides: &[String], extra: Vec<(String, Vec<u8>)>) -> Vec<u8> {
    let mut ids = String::new();
    let mut rels = String::new();
    let mut parts = vec![];
    for (i, slide) in slides.iter().enumerate() {
        ids.push_str(&format!(r#"<sldId id="{}" r:id="s{i}"/>"#, 256 + i));
        rels.push_str(&format!(
            r#"<Relationship Id="s{i}" Target="slides/s{i}.xml"/>"#
        ));
        parts.push(s(&format!("ppt/slides/s{i}.xml"), slide.as_str()));
        parts.push(s(
            &format!("ppt/slides/_rels/s{i}.xml.rels"),
            r#"<Relationships><Relationship Id="l" Type="x/slideLayout" Target="../layouts/l.xml"/></Relationships>"#,
        ));
    }
    parts.push(s(
        "ppt/presentation.xml",
        format!(
            r#"<presentation xmlns:r="urn:r"><sldIdLst>{ids}</sldIdLst><sldSz cx="9525000" cy="5715000"/></presentation>"#
        ),
    ));
    parts.push(s(
        "ppt/_rels/presentation.xml.rels",
        format!("<Relationships>{rels}</Relationships>"),
    ));
    parts.push(s(
        "ppt/layouts/_rels/l.xml.rels",
        r#"<Relationships><Relationship Type="x/slideMaster" Target="../masters/m.xml"/></Relationships>"#,
    ));
    parts.push(s(
        "ppt/masters/_rels/m.xml.rels",
        r#"<Relationships><Relationship Type="x/theme" Target="../theme/t.xml"/><Relationship Id="img" Type="x/image" Target="../media/bg.png"/></Relationships>"#,
    ));
    parts.push(s("ppt/theme/t.xml", THEME));
    parts.push(s("ppt/masters/m.xml", master));
    parts.push(s("ppt/layouts/l.xml", layout));
    parts.extend(extra);
    archive(&parts)
}

fn single(tree: &str) -> std::sync::Arc<shara2e7_core::Slide> {
    open(&deck(
        DEFAULT_MASTER,
        DEFAULT_LAYOUT,
        &[slide(tree)],
        vec![],
    ))
    .unwrap()
    .slide(0)
    .unwrap()
}

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let pixels: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, 40, 90]).collect();
    image::write_buffer_with_format(
        &mut bytes,
        &pixels,
        w,
        h,
        image::ColorType::Rgb8,
        image::ImageFormat::Png,
    )
    .unwrap();
    bytes.into_inner()
}

fn jpg(w: u32, h: u32, seed: u32) -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let pixels: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let x = i % w;
            let y = i / w;
            [
                ((x / 7 + seed * 13) % 256) as u8,
                ((y / 5) % 256) as u8,
                ((x ^ y) % 256) as u8,
            ]
        })
        .collect();
    image::write_buffer_with_format(
        &mut bytes,
        &pixels,
        w,
        h,
        image::ColorType::Rgb8,
        image::ImageFormat::Jpeg,
    )
    .unwrap();
    bytes.into_inner()
}

/// Synthesize a minimal valid baseline 4-component Adobe CMYK JPEG (all pixels identical)
/// at arbitrary dimensions > 4 MP without allocating a huge buffer.
fn solid_cmyk_jpeg(w: u16, h: u16) -> Vec<u8> {
    // 4-component SOF0 with 1x1 sampling, Adobe APP14 transform=0 (CMYK),
    // trivial DC/AC Huffman tables (code 0 -> 0 bits for DC diff=0, code 0 -> EOB for AC),
    // all-zero entropy stream -> DC=0 (level 128 after +128) for every block,
    // which in Adobe CMYK gives (C=127, M=127, Y=127, K=127) -> gray RGB.
    let mut out = Vec::new();
    // SOI
    out.extend_from_slice(&[0xFF, 0xD8]);
    // APP14 Adobe (transform = 0 -> CMYK)
    out.extend_from_slice(&[
        0xFF, 0xEE, 0x00, 0x0E, b'A', b'd', b'o', b'b', b'e', 0x00, 0x64, 0x00, 0x00, 0x00, 0x00,
        0x00,
    ]);
    // DQT table 0 (all 1s)
    out.extend_from_slice(&[0xFF, 0xDB, 0x00, 0x43, 0x00]);
    out.extend_from_slice(&[1u8; 64]);
    // SOF0: precision=8, h, w, 4 components (ids 1..=4, 1x1 sampling, qtable 0)
    out.extend_from_slice(&[
        0xFF,
        0xC0,
        0x00,
        20,
        8,
        (h >> 8) as u8,
        h as u8,
        (w >> 8) as u8,
        w as u8,
        4,
        1,
        0x11,
        0,
        2,
        0x11,
        0,
        3,
        0x11,
        0,
        4,
        0x11,
        0,
    ]);
    // DHT DC table 0: 1 symbol of length 1 -> code '0' = symbol 0x00
    out.extend_from_slice(&[
        0xFF, 0xC4, 0x00, 20, 0x00, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x00,
    ]);
    // DHT AC table 0: 1 symbol of length 1 -> code '0' = symbol 0x00 (EOB)
    out.extend_from_slice(&[
        0xFF, 0xC4, 0x00, 20, 0x10, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x00,
    ]);
    // SOS: 4 components, all using DC0/AC0
    out.extend_from_slice(&[
        0xFF, 0xDA, 0x00, 14, 4, 1, 0x00, 2, 0x00, 3, 0x00, 4, 0x00, 0x00, 0x3F, 0x00,
    ]);
    // Each 8x8 block needs 2 zero bits (DC=0, AC=EOB) -> 8 bits (1 byte 0x00) per MCU of 4 components.
    let mcus = (usize::from(w).div_ceil(8)) * (usize::from(h).div_ceil(8));
    out.resize(out.len() + mcus, 0x00);
    // EOI
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

fn has_img(items: &[Item]) -> bool {
    items.iter().any(|i| {
        matches!(i, Item::Shape(sh) if matches!(sh.fill, Some(Fill::Image { .. })))
            || matches!(i, Item::Group { items, .. } if has_img(items))
    })
}

fn photo_deck(n: usize, pic: impl Fn(usize) -> (String, Vec<u8>)) -> Vec<u8> {
    let slides: Vec<String> = (0..n)
        .map(|i| {
            slide(&format!(
                r#"<pic><blipFill><blip embed="p{i}"/><stretch/></blipFill><spPr>{BOX}</spPr></pic>"#
            ))
        })
        .collect();
    with_pictures(&slides, pic)
}

fn with_pictures(slides: &[String], pic: impl Fn(usize) -> (String, Vec<u8>)) -> Vec<u8> {
    let n = slides.len();
    let base = deck(DEFAULT_MASTER, DEFAULT_LAYOUT, slides, vec![]);
    let mut z = zip::ZipArchive::new(Cursor::new(base)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for k in 0..z.len() {
        let mut f = z.by_index(k).unwrap();
        let name = f.name().unwrap().into_owned();
        if name.contains("_rels/s") {
            continue;
        }
        let mut v = vec![];
        std::io::Read::read_to_end(&mut f, &mut v).unwrap();
        parts.push((name, v));
    }
    for i in 0..n {
        let (name, data) = pic(i);
        parts.push(s(
            &format!("ppt/slides/_rels/s{i}.xml.rels"),
            format!(
                r#"<Relationships><Relationship Id="l" Type="x/slideLayout" Target="../layouts/l.xml"/><Relationship Id="p{i}" Type="x/image" Target="../media/{name}"/></Relationships>"#
            ),
        ));
        parts.push(s(&format!("ppt/media/{name}"), data));
    }
    archive(&parts)
}

// ===== HIGH 1 & 2: Silent slide loss + picture cache eviction + CMYK > 4MP =====

#[test]
fn b1_photo_album_24_jpegs() {
    let bytes = photo_deck(24, |i| (format!("p{i}.jpg"), jpg(3000, 2000, i as u32)));
    let t = Instant::now();
    let d = open(&bytes).unwrap();
    let el = t.elapsed();
    let mut kept = 0;
    let mut trunc = 0;
    for i in 0..d.len() {
        let sl = d.slide(i).unwrap();
        if has_img(&sl.page.items) {
            kept += 1;
        }
        if sl.truncated {
            trunc += 1;
        }
    }
    eprintln!(
        "B1: input {} KB, open {el:?}, kept {kept}/{}, truncated {trunc}",
        bytes.len() / 1024,
        d.len()
    );
    assert!(el.as_secs_f32() < 2.0, "B1 open took {el:?}");
    assert_eq!(kept, 24, "B1 lost photos: kept {kept}/24");
    assert_eq!(trunc, 0);
}

#[test]
fn b2_twelve_ordinary_photos() {
    let bytes = photo_deck(12, |i| (format!("p{i}.jpg"), jpg(1920, 1600, i as u32)));
    let t = Instant::now();
    let d = open(&bytes).unwrap();
    let el = t.elapsed();
    let mut kept = 0;
    let mut trunc = 0;
    for i in 0..d.len() {
        let sl = d.slide(i).unwrap();
        if has_img(&sl.page.items) {
            kept += 1;
        }
        if sl.truncated {
            trunc += 1;
        }
    }
    eprintln!(
        "B2: input {} KB, open {el:?}, kept {kept}/{}, truncated {trunc}",
        bytes.len() / 1024,
        d.len()
    );
    assert!(el.as_secs_f32() < 2.0, "B2 open took {el:?}");
    assert_eq!(kept, 12, "B2 lost photos: kept {kept}/12");
    assert_eq!(trunc, 0);
}

#[test]
fn b3_forty_1280_photos() {
    let bytes = photo_deck(40, |i| (format!("p{i}.jpg"), jpg(1280, 960, i as u32)));
    let t = Instant::now();
    let d = open(&bytes).unwrap();
    let el = t.elapsed();
    let mut kept = 0;
    let mut trunc = 0;
    for i in 0..d.len() {
        let sl = d.slide(i).unwrap();
        if has_img(&sl.page.items) {
            kept += 1;
        }
        if sl.truncated {
            trunc += 1;
        }
    }
    eprintln!(
        "B3: input {} KB, open {el:?}, kept {kept}/{}, truncated {trunc}",
        bytes.len() / 1024,
        d.len()
    );
    assert!(el.as_secs_f32() < 2.0, "B3 open took {el:?}");
    assert_eq!(kept, 40, "B3 lost photos: kept {kept}/40");
    assert_eq!(trunc, 0);
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn b4_text_heavy_lecture_deck() {
    let line = "The quick brown fox jumps over the lazy dog while students take notes. ";
    let body: String = (0..6)
        .map(|_| format!("<p><r><t>{}</t></r></p>", line.repeat(3)))
        .collect();
    let big = r#"<xfrm><off x="0" y="0"/><ext cx="9525000" cy="5715000"/></xfrm>"#;
    let slides: Vec<String> = (0..160)
        .map(|i| {
            slide(&format!(
                r#"<sp><spPr>{big}</spPr><txBody><bodyPr/>{}</txBody></sp>"#,
                body.replace("fox", &format!("fox{i}"))
            ))
        })
        .collect();
    let bytes = deck(DEFAULT_MASTER, DEFAULT_LAYOUT, &slides, vec![]);
    let t = Instant::now();
    let d = open(&bytes).unwrap();
    let el = t.elapsed();
    let mut kept = 0;
    let mut trunc = 0;
    for i in 0..d.len() {
        let sl = d.slide(i).unwrap();
        if !sl.page.items.is_empty() {
            kept += 1;
        }
        if sl.truncated {
            trunc += 1;
        }
    }
    eprintln!(
        "B4: input {} KB, open {el:?}, kept {kept}/{}, truncated {trunc}",
        bytes.len() / 1024,
        d.len()
    );
    assert!(el.as_secs_f32() < 2.0, "B4 open took {el:?}");
    assert_eq!(kept, 160, "B4 lost slides: kept {kept}/160");
    assert_eq!(trunc, 0);
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn b5_arabic_lecture_deck() {
    let line = "مرحبا بكم في هذه المحاضرة عن تاريخ العلوم والرياضيات في الحضارة العربية. ";
    let body: String = (0..6)
        .map(|_| format!("<p><pPr rtl=\"1\"/><r><t>{}</t></r></p>", line.repeat(3)))
        .collect();
    let big = r#"<xfrm><off x="0" y="0"/><ext cx="9525000" cy="5715000"/></xfrm>"#;
    let slides: Vec<String> = (0..120)
        .map(|i| {
            slide(&format!(
                r#"<sp><spPr>{big}</spPr><txBody><bodyPr/>{}</txBody></sp>"#,
                body.replace("مرحبا", &format!("مرحبا{i}"))
            ))
        })
        .collect();
    let bytes = deck(DEFAULT_MASTER, DEFAULT_LAYOUT, &slides, vec![]);
    let t = Instant::now();
    let d = open(&bytes).unwrap();
    let el = t.elapsed();
    let mut kept = 0;
    let mut trunc = 0;
    for i in 0..d.len() {
        let sl = d.slide(i).unwrap();
        if !sl.page.items.is_empty() {
            kept += 1;
        }
        if sl.truncated {
            trunc += 1;
        }
    }
    eprintln!(
        "B5: input {} KB, open {el:?}, kept {kept}/{}, truncated {trunc}",
        bytes.len() / 1024,
        d.len()
    );
    assert!(el.as_secs_f32() < 2.0, "B5 open took {el:?}");
    assert_eq!(kept, 120, "B5 lost slides: kept {kept}/120");
    assert_eq!(trunc, 0);
}

#[test]
fn five_12mp_photos_all_kept() {
    let bytes = photo_deck(5, |i| (format!("p{i}.jpg"), jpg(4032, 3024, i as u32)));
    let t = Instant::now();
    let d = open(&bytes).unwrap();
    let el = t.elapsed();
    let mut kept = 0;
    let mut trunc = 0;
    for i in 0..d.len() {
        let sl = d.slide(i).unwrap();
        if has_img(&sl.page.items) {
            kept += 1;
        }
        if sl.truncated {
            trunc += 1;
        }
    }
    eprintln!("5x12MP: open {el:?}, kept {kept}/5, truncated {trunc}");
    assert!(el.as_secs_f32() < 2.0, "5x12MP open took {el:?}");
    assert_eq!(kept, 5, "5x12MP lost photos: kept {kept}/5");
    assert_eq!(trunc, 0);
}

fn archive_stored(parts: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, data) in parts {
        z.start_file(
            path.as_str(),
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap().into_inner()
}

#[test]
fn cmyk_jpeg_over_4mp_is_converted() {
    let cmyk = solid_cmyk_jpeg(2400, 2000); // 4.8 MP > 4194304
    let bytes = archive_stored(&[
        s(
            "ppt/presentation.xml",
            r#"<presentation xmlns:r="urn:r"><sldIdLst><sldId id="256" r:id="s0"/></sldIdLst><sldSz cx="9525000" cy="5715000"/></presentation>"#,
        ),
        s(
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships><Relationship Id="s0" Target="slides/s0.xml"/></Relationships>"#,
        ),
        s(
            "ppt/slides/_rels/s0.xml.rels",
            r#"<Relationships><Relationship Id="p0" Type="x/image" Target="../media/cmyk.jpg"/></Relationships>"#,
        ),
        s(
            "ppt/slides/s0.xml",
            slide(&format!(
                r#"<pic><blipFill><blip embed="p0"/><stretch/></blipFill><spPr>{BOX}</spPr></pic>"#
            )),
        ),
        s("ppt/media/cmyk.jpg", cmyk),
    ]);
    let d = open(&bytes).unwrap();
    let sl = d.slide(0).unwrap();
    assert!(has_img(&sl.page.items), "CMYK JPEG > 4MP was rejected");
    assert!(!sl.truncated);
    // Verify CMYK -> RGB conversion produces the expected mid-gray (~64, 64, 64, 255).
    let Item::Shape(sh) = &sl.page.items[0] else {
        panic!("expected image shape");
    };
    let Some(Fill::Image { rgba, .. }) = &sh.fill else {
        panic!("expected image fill");
    };
    assert!(
        (60..=68).contains(&rgba[0])
            && (60..=68).contains(&rgba[1])
            && (60..=68).contains(&rgba[2])
            && rgba[3] == 255,
        "unexpected CMYK->RGB pixel: {:?}",
        &rgba[..4]
    );
}

// ===== HIGH 3 (core part): custGeom path point cap =====

#[test]
fn custgeom_points_per_path_capped() {
    let mut pts = String::from(r#"<moveTo><pt x="0" y="0"/></moveTo>"#);
    for i in 0..10_000u32 {
        let x = (i * 37) % 100000;
        let y = if i % 2 == 0 { 0 } else { 100000 };
        pts.push_str(&format!(r#"<lnTo><pt x="{x}" y="{y}"/></lnTo>"#));
    }
    let sl = single(&format!(
        r#"<sp><spPr>{BOX}<solidFill><srgbClr val="FF0000"/></solidFill><custGeom><pathLst><path w="100000" h="100000">{pts}</path></pathLst></custGeom></spPr></sp>"#
    ));
    let max_pts = sl
        .page
        .items
        .iter()
        .map(|i| match i {
            Item::Shape(sh) => sh.path.points().len(),
            _ => 0,
        })
        .max()
        .unwrap_or(0);
    assert!(
        max_pts <= 4096,
        "custGeom path exceeded 4096 points: {max_pts}"
    );
    assert!(
        sl.truncated,
        "truncated custGeom should mark slide truncated"
    );
}

// ===== HIGH 4: OLE link leak through r:id shadowing =====

#[test]
fn ole_rid_shadowing_does_not_leak_external() {
    let d = open(&archive(&[
        s(
            "ppt/presentation.xml",
            r#"<presentation xmlns:r="urn:r"><sldIdLst><sldId r:id="s"/></sldIdLst><sldSz cx="9525000" cy="5715000"/></presentation>"#,
        ),
        s(
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships><Relationship Id="s" Target="slides/a.xml"/></Relationships>"#,
        ),
        s(
            "ppt/slides/_rels/a.xml.rels",
            r#"<Relationships><Relationship Id="u" Type="x/hyperlink" TargetMode="External" Target="https://example.test/ole-shadow"/></Relationships>"#,
        ),
        s(
            "ppt/slides/a.xml",
            slide(&format!(
                r#"<graphicFrame xmlns:r="urn:r">{BOX}<graphic><graphicData><oleObj r:id="u" id="dummy"/></graphicData></graphic></graphicFrame>"#
            )),
        ),
    ]))
    .unwrap();
    assert!(
        d.external.is_empty(),
        "OLE r:id shadowed by dummy id leaked into deck.external: {:?}",
        d.external
    );
}

// ===== MEDIUM 6: startAt resets on every paragraph =====

#[test]
fn start_at_inherited_and_repeated_increments() {
    // Inherited from lstStyle
    let sl = single(&format!(
        r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr/><lstStyle><lvl1pPr><buAutoNum type="arabicPeriod" startAt="4"/></lvl1pPr></lstStyle><p><r><t>A</t></r></p><p><r><t>B</t></r></p><p><r><t>C</t></r></p></txBody></sp>"#
    ));
    let texts: Vec<_> = sl.paragraphs.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts, ["4. A", "5. B", "6. C"]);

    // Repeated on each pPr, interrupted by a non-list paragraph, then resumed
    let sl2 = single(&format!(
        r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr/>
        <p><pPr><buAutoNum type="arabicPeriod" startAt="4"/></pPr><r><t>A</t></r></p>
        <p><pPr><buAutoNum type="arabicPeriod" startAt="4"/></pPr><r><t>B</t></r></p>
        <p><pPr><buNone/></pPr><r><t>Break</t></r></p>
        <p><pPr><buAutoNum type="arabicPeriod" startAt="4"/></pPr><r><t>C</t></r></p>
        <p><pPr><buAutoNum type="romanUcPeriod"/></pPr><r><t>D</t></r></p>
        <p><pPr><buAutoNum type="romanUcPeriod" startAt="10"/></pPr><r><t>E</t></r></p>
        </txBody></sp>"#
    ));
    let texts2: Vec<_> = sl2.paragraphs.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts2, ["4. A", "5. B", "Break", "4. C", "I. D", "X. E"]);
}

// ===== MEDIUM 7: RTL bullets, marR, and positive first-line indent =====

#[cfg(feature = "bundled-fonts")]
#[test]
fn rtl_alpha_and_roman_bullets_with_latin_do_not_overlap() {
    for (tag, bu, text, mar_l, indent) in [
        (
            "alpha-latin",
            r#"<buAutoNum type="alphaLcParenR"/>"#,
            "Office 365",
            457200,
            -457200,
        ),
        (
            "roman-latin",
            r#"<buAutoNum type="romanUcPeriod"/>"#,
            "Intro",
            342900,
            -342900,
        ),
    ] {
        let sl = single(&format!(
            r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr/><p><pPr rtl="1" marL="{mar_l}" indent="{indent}"><buClr><srgbClr val="FF0000"/></buClr><buFont typeface="Arial"/>{bu}</pPr><r><t>{text}</t></r></p></txBody></sp>"#
        ));
        let mut bullet: Option<(f32, f32)> = None;
        let mut body: Option<(f32, f32)> = None;
        for item in &sl.page.items {
            if let Item::Shape(sh) = item {
                let r = sh.path.bounds();
                if matches!(sh.fill, Some(Fill::Solid([255, 0, 0, 255]))) {
                    bullet = Some((r.left(), r.right()));
                } else {
                    body = Some(match body {
                        None => (r.left(), r.right()),
                        Some((l, ri)) => (l.min(r.left()), ri.max(r.right())),
                    });
                }
            }
        }
        let (b, t) = (bullet.unwrap(), body.unwrap());
        assert!(
            t.1 <= b.0,
            "{tag}: RTL text [{}, {}] overlaps or is on wrong side of bullet [{}, {}]",
            t.0,
            t.1,
            b.0,
            b.1
        );
    }
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn rtl_marr_keeps_bullet_inside_box() {
    // Box is [0..500] with lIns=0 rIns=0; marR=342900 (36px), indent=-342900 (-36px)
    let sl = single(&format!(
        r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr lIns="0" rIns="0" tIns="0" bIns="0"/><p><pPr rtl="1" marR="342900" indent="-342900"><buClr><srgbClr val="FF0000"/></buClr><buFont typeface="Arial"/><buChar char="•"/></pPr><r><t>مرحبا بالعالم</t></r></p></txBody></sp>"#
    ));
    let mut bullet = None;
    let mut body = None;
    for item in &sl.page.items {
        if let Item::Shape(sh) = item {
            let r = sh.path.bounds();
            if matches!(sh.fill, Some(Fill::Solid([255, 0, 0, 255]))) {
                bullet = Some((r.left(), r.right()));
            } else {
                body = Some((r.left(), r.right()));
            }
        }
    }
    let (b, t) = (bullet.unwrap(), body.unwrap());
    assert!(
        b.1 <= 500.5,
        "RTL marR bullet escaped box right edge (500): bullet={b:?}"
    );
    assert!(t.1 <= b.0, "RTL marR text {t:?} overlaps bullet {b:?}");
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn positive_first_line_indent_does_not_overflow_box() {
    // Box is [0..300] with 0 insets; positive indent=+48px
    let sl = single(
        r#"<sp><spPr><xfrm><off x="0" y="0"/><ext cx="2857500" cy="952500"/></xfrm></spPr><txBody><bodyPr lIns="0" rIns="0" tIns="0" bIns="0"/><p><pPr rtl="1" indent="457200"/><r><t>مرحبا بالعالم العربي الجميل وهذا نص طويل يلتف</t></r></p></txBody></sp>"#,
    );
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    for item in &sl.page.items {
        if let Item::Shape(sh) = item {
            min_x = min_x.min(sh.path.bounds().left());
            max_x = max_x.max(sh.path.bounds().right());
        }
    }
    assert!(
        min_x >= -1.0 && max_x <= 301.0,
        "RTL positive indent overflowed [0..300]: [{min_x}..{max_x}]"
    );
}

// ===== MEDIUM 8: One off-canvas shape drops all its later siblings =====

#[test]
fn off_canvas_shape_does_not_drop_later_siblings() {
    // First shape at x = 200_000 px (> 100_000 preset limit), second shape valid red rect
    let bad = r#"<sp><spPr><xfrm><off x="2000000000" y="0"/><ext cx="952500" cy="952500"/></xfrm><solidFill><srgbClr val="00FF00"/></solidFill></spPr></sp>"#;
    let good =
        format!(r#"<sp><spPr>{BOX}<solidFill><srgbClr val="FF0000"/></solidFill></spPr></sp>"#);
    let sl = single(&format!("{bad}{good}"));
    assert!(
        !sl.page.items.is_empty(),
        "valid sibling after off-canvas shape was dropped"
    );
    assert!(sl.truncated, "off-canvas shape error should mark truncated");
}

// ===== MEDIUM 9: dropped_picture poisons cached master/layout artwork =====

#[test]
fn dropped_picture_on_slide0_does_not_poison_cached_master() {
    // Slide 0 has an oversized (8193x1) background picture -> dropped_picture = true.
    // Slide 1 has no bad picture and shares the same clean master/layout.
    let master = format!(
        r#"<sldMaster><clrMap bg1="lt1" tx1="dk1"/><cSld><spTree><sp><spPr>{BOX}<solidFill><srgbClr val="0000FF"/></solidFill></spPr></sp></spTree></cSld></sldMaster>"#
    );
    let s0 = r#"<sld><cSld><bg><bgPr><blipFill><blip embed="bad"/></blipFill></bgPr></bg><spTree/></cSld></sld>"#.to_string();
    let s1 = slide("");
    let base = deck(
        &master,
        DEFAULT_LAYOUT,
        &[s0, s1],
        vec![s("ppt/media/bad.png", png(8193, 1))],
    );
    // Add bad rel to s0 only
    let mut z = zip::ZipArchive::new(Cursor::new(base)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for k in 0..z.len() {
        let mut f = z.by_index(k).unwrap();
        let name = f.name().unwrap().into_owned();
        if name == "ppt/slides/_rels/s0.xml.rels" {
            continue;
        }
        let mut v = vec![];
        std::io::Read::read_to_end(&mut f, &mut v).unwrap();
        parts.push((name, v));
    }
    parts.push(s(
        "ppt/slides/_rels/s0.xml.rels",
        r#"<Relationships><Relationship Id="l" Type="x/slideLayout" Target="../layouts/l.xml"/><Relationship Id="bad" Type="x/image" Target="../media/bad.png"/></Relationships>"#,
    ));
    let d = open(&archive(&parts)).unwrap();
    let sl0 = d.slide(0).unwrap();
    let sl1 = d.slide(1).unwrap();
    assert!(sl0.truncated, "slide 0 dropped its background");
    assert!(
        !sl1.truncated,
        "slide 1 was poisoned by slide 0's dropped_picture via cached master"
    );
}

// ===== LOW 11: Direct <oleObj><pic> with no Fallback =====

#[test]
fn direct_ole_pic_without_fallback_draws_preview() {
    let direct = format!(
        r#"<graphicFrame><xfrm><off x="0" y="0"/><ext cx="952500" cy="952500"/></xfrm><graphic><graphicData><oleObj><pic><blipFill><blip embed="img"/><stretch/></blipFill><spPr>{BOX}</spPr></pic></oleObj></graphicData></graphic></graphicFrame>"#
    );
    let master = format!("<sldMaster><cSld><spTree>{direct}</spTree></cSld></sldMaster>");
    let d = open(&deck(
        &master,
        DEFAULT_LAYOUT,
        &[slide("")],
        vec![s("ppt/media/bg.png", png(8, 8))],
    ))
    .unwrap();
    let sl = d.slide(0).unwrap();
    assert!(
        has_img(&sl.page.items),
        "direct <oleObj><pic> without Fallback drew nothing"
    );
}

// ===== LOW 12: Table text inside a flipped grpSp is mirrored =====

#[cfg(feature = "bundled-fonts")]
#[test]
fn table_text_in_flipped_group_is_not_mirrored() {
    let tbl = format!(
        r#"<grpSp><grpSpPr><xfrm flipH="1"><off x="0" y="0"/><ext cx="4762500" cy="952500"/><chOff x="0" y="0"/><chExt cx="4762500" cy="952500"/></xfrm></grpSpPr><graphicFrame>{BOX}<tbl><tblGrid><gridCol w="4762500"/></tblGrid><tr h="952500"><tc><txBody><p><r><t>Hello</t></r></p></txBody></tc></tr></tbl></graphicFrame></grpSp>"#
    );
    let sl = single(&tbl);
    fn find_text_signs(items: &[Item], sign: f32, out: &mut Vec<f32>) {
        for item in items {
            match item {
                Item::Group {
                    items,
                    transform: t,
                    ..
                } => find_text_signs(items, sign * (t.sx * t.sy - t.kx * t.ky), out),
                Item::Shape(sh) => {
                    // Text glyph outlines have fill Solid([0, 0, 0, 255]) and stroke None
                    if matches!(sh.fill, Some(Fill::Solid([0, 0, 0, 255]))) && sh.stroke.is_none() {
                        out.push(sign);
                    }
                }
                _ => {}
            }
        }
    }
    let mut signs = vec![];
    find_text_signs(&sl.page.items, 1., &mut signs);
    assert!(!signs.is_empty(), "no table text glyphs found");
    assert!(
        signs.iter().all(|&s| s > 0.),
        "table text inside flipped grpSp is mirrored: signs={signs:?}"
    );
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn b6_rtl_bullet_sides() {
    let color_of = |i: &Item| -> Option<(u8, u8, u8)> {
        if let Item::Shape(sh) = i
            && let Some(Fill::Solid(c)) = &sh.fill
        {
            return Some((c[0], c[1], c[2]));
        }
        None
    };
    let rtl_case = |tag: &str, text: &str, rtl: bool| -> ((f32, f32), (f32, f32)) {
        let sl = single(&format!(
            r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr/><p><pPr rtl="{}" marL="342900" indent="-342900"><buClr><srgbClr val="00FF00"/></buClr><buFont typeface="Arial"/><buChar char="•"/></pPr><r><rPr><solidFill><srgbClr val="0000FF"/></solidFill></rPr><t>{text}</t></r></p></txBody></sp>"#,
            rtl as u8
        ));
        let union = |want: (u8, u8, u8)| {
            sl.page
                .items
                .iter()
                .filter(|i| color_of(i) == Some(want))
                .map(|i| {
                    if let Item::Shape(sh) = i {
                        let r = sh.path.bounds();
                        (r.left(), r.right())
                    } else {
                        unreachable!()
                    }
                })
                .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
                .unwrap_or_else(|| panic!("{tag}: no items of {want:?}"))
        };
        (union((0, 255, 0)), union((0, 0, 255)))
    };
    let mut bad = vec![];
    for (tag, text) in [
        ("arabic", "مرحبا بالعالم"),
        ("latin-first", "PDF ملف للتنزيل"),
        ("digits-first", "2024 سنة جديدة"),
        ("latin-only", "Hello world"),
    ] {
        let (b, t) = rtl_case(tag, text, true);
        if b.0 < t.1 {
            bad.push(tag);
        }
    }
    let (b, t) = rtl_case("ltr-control", "Hello world", false);
    assert!(b.1 <= t.0);
    assert!(
        bad.is_empty(),
        "RTL bullet overlaps or is on the wrong side: {bad:?}"
    );
}

#[test]
fn editor_resolves_preset_scheme_and_transformed_paints() {
    use shara2e7_core::edit::{DeckSession, ElementKind};
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let artwork = format!(
        r#"<sp><spPr>{BOX}<prstGeom prst="rect"/>
        <solidFill><prstClr val="blue"><alphaMod val="50000"/></prstClr></solidFill>
        <ln><solidFill><schemeClr val="accent1"/></solidFill></ln></spPr>
        <txBody><p><r><rPr><solidFill><schemeClr val="accent1"/></solidFill></rPr><t>red</t></r></p></txBody></sp>"#
    );
    let d = open(&deck(
        DEFAULT_MASTER,
        DEFAULT_LAYOUT,
        &[slide(&artwork)],
        vec![],
    ))
    .unwrap();
    let (s, flat) = DeckSession::import(&d, |_| panic!("supported paint")).unwrap();
    assert!(!flat);
    let ElementKind::Shape {
        fill,
        stroke,
        paragraphs,
        ..
    } = &s.slides()[0].elements[0].kind
    else {
        panic!()
    };
    assert_eq!(*fill, Some([0, 0, 255, 128]));
    assert_eq!(*stroke, Some(([255, 0, 0, 255], 1.)));
    assert_eq!(paragraphs[0].runs[0].color, [255, 0, 0, 255]);
}

#[test]
fn a_picture_crop_in_percent_has_the_same_pixels_and_editable_edges() {
    use shara2e7_core::edit::{DeckSession, ElementKind};
    let read = |edges: &str| {
        let pic = format!(
            r#"<pic><blipFill><blip embed="p0"/><srcRect {edges}/><stretch/></blipFill><spPr>{BOX}</spPr></pic>"#
        );
        let d = open(&with_pictures(&[slide(&pic)], |_| {
            ("test.png".into(), png(16, 16))
        }))
        .unwrap();
        let page = d.slide(0).unwrap();
        let pixels = page
            .page
            .items
            .iter()
            .find_map(|item| match item {
                Item::Shape(shape) => match &shape.fill {
                    Some(Fill::Image { rgba, .. }) => Some(rgba.clone()),
                    _ => None,
                },
                _ => None,
            })
            .unwrap();
        let (s, flat) = DeckSession::import(&d, |_| panic!("flattened")).unwrap();
        assert!(!flat);
        let ElementKind::Image { crop, .. } = &s.slides()[0].elements[0].kind else {
            panic!()
        };
        (*crop, pixels)
    };
    let expected = read(r#"l="25000" t="12500" r="6250" b="25000""#);
    assert_eq!(read(r#"l="25%" t="12.5%" r="6.25%" b="25000""#), expected);
}

#[test]
fn a_box_narrower_than_its_margins_still_wraps_in_both_directions() {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    #[cfg(feature = "bundled-fonts")]
    let examples = [(0, "ABC"), (1, "باب")];
    // The runtime test face only has an outline for I.
    #[cfg(not(feature = "bundled-fonts"))]
    let examples = [(0, "III"), (1, "III")];
    for (rtl, words) in examples {
        let page = single(&format!(
            r#"<sp><spPr><xfrm><off x="952500" y="0"/><ext cx="95250" cy="952500"/></xfrm></spPr><txBody><bodyPr lIns="91440" rIns="91440"/><p><pPr rtl="{rtl}"/><r><t>{words}</t></r></p></txBody></sp>"#
        ));
        assert!(!page.truncated);
        assert!(page.lines.len() > 1, "{words}");
        assert!(!page.runs.is_empty());
        assert!(!page.page.items.is_empty());
    }
}

#[test]
fn editor_keeps_transparency_and_oval_crop_editable() {
    use shara2e7_core::edit::{DeckSession, ElementKind};
    let pic = format!(
        r#"<pic><blipFill><blip embed="p0"><alphaModFix amt="40000"/></blip><stretch><fillRect/></stretch></blipFill><spPr>{BOX}<prstGeom prst="ellipse"/></spPr></pic>"#
    );
    let source = png(4, 4);
    let d = open(&with_pictures(&[slide(&pic)], |_| {
        ("test.png".into(), source.clone())
    }))
    .unwrap();
    let (s, flat) = DeckSession::import(&d, |_| panic!("supported picture was flattened")).unwrap();
    assert!(!flat);
    let ElementKind::Image { bytes, effects, .. } = &s.slides()[0].elements[0].kind else {
        panic!("expected an editable picture");
    };
    assert_eq!(bytes.as_ref(), source.as_slice());
    assert_eq!(effects.transparency, 60);
    assert_eq!(effects.mask, shara2e7_core::edit::Mask::Oval);
}

#[test]
fn editor_uses_viewer_for_unsupported_picture_effects_insets_and_masks() {
    use shara2e7_core::edit::{DeckSession, ElementKind};
    for (effect, inset, mask) in [
        (r#"<blur rad="12700"/>"#, "", "rect"),
        ("", r#"l="20000""#, "rect"),
        ("", "", "cloud"),
    ] {
        let pic = format!(
            r#"<pic><blipFill><blip embed="p0">{effect}</blip><stretch><fillRect {inset}/></stretch></blipFill><spPr>{BOX}<prstGeom prst="{mask}"/></spPr></pic>"#
        );
        let d = open(&with_pictures(&[slide(&pic)], |_| {
            ("test.png".into(), png(4, 4))
        }))
        .unwrap();
        let raster = png(8, 8);
        let (s, flat) = DeckSession::import(&d, |_| Ok(raster.clone())).unwrap();
        assert!(flat);
        assert!(
            matches!(&s.slides()[0].elements[0].kind, ElementKind::Image {bytes,..} if bytes.as_ref() == raster.as_slice())
        );
    }
}

#[test]
fn editor_rejects_limits_before_unsupported_artwork_can_flatten() {
    use shara2e7_core::edit::{DeckSession, MAX_DECK_PICTURE_BYTES, MAX_ELEMENTS_PER_SLIDE};
    let shape = format!(r#"<sp><spPr>{BOX}<prstGeom prst="rect"/><noFill/></spPr></sp>"#);
    let tree = shape.repeat(MAX_ELEMENTS_PER_SLIDE + 1);
    let d = open(&deck(
        DEFAULT_MASTER,
        DEFAULT_LAYOUT,
        &[slide(&tree)],
        vec![],
    ))
    .unwrap();
    let error = DeckSession::import(&d, |_| panic!("element limit bypassed")).unwrap_err();
    assert!(error.to_string().contains("element limit"), "{error}");

    // Different pictures add up; each is counted when a slide first uses it.
    let mut seed = 7u32;
    let mut data = png(16, 16);
    data.extend((0..MAX_DECK_PICTURE_BYTES / 4 + 1).map(|_| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 24) as u8
    }));
    let slides: Vec<_> = (0..4)
        .map(|i| {
            slide(&format!(
                r#"<pic><blipFill><blip embed="p{i}"/></blipFill><spPr>{BOX}</spPr></pic>"#
            ))
        })
        .collect();
    let d = open(&with_pictures(&slides, |i| {
        (format!("test{i}.png"), data.clone())
    }))
    .unwrap();
    let error = DeckSession::import(&d, |_| panic!("media limit bypassed")).unwrap_err();
    assert!(error.to_string().contains("media limit"), "{error}");
}

#[test]
fn editor_handles_inherited_pic_masks_alt_text_limits_and_axis_aligned_lines() {
    use shara2e7_core::edit::{DeckSession, MAX_ALT_TEXT_BYTES};

    // 1. Picture inheriting an elliptical mask from its layout placeholder must use raster fallback.
    let layout = format!(
        r#"<sldLayout><cSld><spTree><sp><nvSpPr><cNvPr id="2" name="MaskPh"/><nvPr><ph idx="7"/></nvPr></nvSpPr><spPr>{BOX}<prstGeom prst="ellipse"/></spPr></sp></spTree></cSld></sldLayout>"#
    );
    let pic_slide = slide(
        r#"<pic><nvPicPr><cNvPr id="3" name="P"/><nvPr><ph idx="7"/></nvPr></nvPicPr><blipFill><blip embed="p0"/></blipFill><spPr/></pic>"#,
    );
    let data = png(16, 16);
    let base = with_pictures(&[pic_slide], |_| ("test.png".into(), data.clone()));
    let mut z = zip::ZipArchive::new(Cursor::new(base)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for k in 0..z.len() {
        let mut f = z.by_index(k).unwrap();
        let name = f.name().unwrap().into_owned();
        if name == "ppt/layouts/l.xml" {
            parts.push(s(&name, layout.as_str()));
            continue;
        }
        let mut v = vec![];
        std::io::Read::read_to_end(&mut f, &mut v).unwrap();
        parts.push((name, v));
    }
    let d_mask = open(&archive(&parts)).unwrap();
    let raster = png(32, 32);
    let (_session, flat) = DeckSession::import(&d_mask, |_| Ok(raster.clone())).unwrap();
    assert!(flat, "inherited picture mask must rasterize with warning");

    // 2. Cropped picture exceeding MAX_ALT_TEXT_BYTES must fail hard instead of falling back to raster.
    let long_alt = "a".repeat(MAX_ALT_TEXT_BYTES + 1);
    let alt_pic = format!(
        r#"<pic><nvPicPr><cNvPr id="2" name="P" descr="{long_alt}"/><nvPr/></nvPicPr><blipFill><blip embed="p0"/><srcRect l="1000"/></blipFill><spPr>{BOX}</spPr></pic>"#
    );
    let d_alt = open(&with_pictures(&[slide(&alt_pic)], |_| {
        ("test.png".into(), data.clone())
    }))
    .unwrap();
    let err = DeckSession::import(&d_alt, |_| panic!("alt-text limit bypassed")).unwrap_err();
    assert!(err.to_string().contains("alt text"), "{err}");

    // 3. Zero-height horizontal line shape must not abort deck import (falls back cleanly to raster).
    let hline = r#"<sp><spPr><xfrm><off x="95250" y="952500"/><ext cx="1905000" cy="0"/></xfrm><prstGeom prst="line"/><ln w="12700"><solidFill><srgbClr val="112233"/></solidFill></ln></spPr></sp>"#;
    let d_line = open(&deck(
        DEFAULT_MASTER,
        DEFAULT_LAYOUT,
        &[slide(hline)],
        vec![],
    ))
    .unwrap();
    let (_session_line, flat_line) = DeckSession::import(&d_line, |_| Ok(raster.clone())).unwrap();
    assert!(flat_line, "axis-aligned line should rasterize cleanly");
}

#[test]
fn editor_resolves_master_pic_masks_enforces_aggregate_text_budgets_and_preserves_surviving_para_meta()
 {
    use shara2e7_core::edit::{DeckSession, MAX_ALT_TEXT_BYTES, TextAlign, TextParagraph, TextRun};
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();

    // 1. P2-3: Master body placeholder supplies elliptical geometry inherited via layout type="pic".
    let master = r#"<sldMaster><clrMap bg1="lt1" tx1="dk1"/><cSld><spTree><sp><nvSpPr><cNvPr id="2" name="BodyPh"/><nvPr><ph type="body"/></nvPr></nvSpPr><spPr><prstGeom prst="ellipse"/></spPr></sp></spTree></cSld></sldMaster>"#;
    let layout = format!(
        r#"<sldLayout><cSld><spTree><sp><nvSpPr><cNvPr id="2" name="PicPh"/><nvPr><ph type="pic" idx="7"/></nvPr></nvSpPr><spPr>{BOX}</spPr></sp></spTree></cSld></sldLayout>"#
    );
    let pic_slide = slide(
        r#"<pic><nvPicPr><cNvPr id="3" name="P"/><nvPr><ph idx="7"/></nvPr></nvPicPr><blipFill><blip embed="p0"/></blipFill><spPr/></pic>"#,
    );
    let data = png(16, 16);
    let base = with_pictures(&[pic_slide], |_| ("test.png".into(), data.clone()));
    let mut z = zip::ZipArchive::new(Cursor::new(base)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for k in 0..z.len() {
        let mut f = z.by_index(k).unwrap();
        let name = f.name().unwrap().into_owned();
        if name == "ppt/masters/m.xml" {
            parts.push(s(&name, master));
            continue;
        }
        if name == "ppt/layouts/l.xml" {
            parts.push(s(&name, layout.as_str()));
            continue;
        }
        let mut v = vec![];
        std::io::Read::read_to_end(&mut f, &mut v).unwrap();
        parts.push((name, v));
    }
    let d_master = open(&archive(&parts)).unwrap();
    let raster = png(32, 32);
    let (_s_master, flat_master) = DeckSession::import(&d_master, |_| Ok(raster.clone())).unwrap();
    assert!(
        flat_master,
        "master type=body elliptical mask inherited by slide pic must trigger raster fallback"
    );

    // 2. P2-4a: 33 pictures × 2,048-byte alt text (67,584 > 65,536) with crop fails hard before rasterization.
    let alt_chunk = "a".repeat(MAX_ALT_TEXT_BYTES);
    let mut pics_xml = String::new();
    for i in 0..33 {
        let crop = if i == 0 { r#"<srcRect l="1000"/>"# } else { "" };
        pics_xml.push_str(&format!(
            r#"<pic><nvPicPr><cNvPr id="{}" name="P{i}" descr="{alt_chunk}"/><nvPr/></nvPicPr><blipFill><blip embed="p0"/>{crop}</blipFill><spPr>{BOX}</spPr></pic>"#,
            i + 2
        ));
    }
    let d_alt_agg = open(&with_pictures(&[slide(&pics_xml)], |_| {
        ("test.png".into(), data.clone())
    }))
    .unwrap();
    let err_slide =
        DeckSession::import(&d_alt_agg, |_| panic!("slide text limit bypassed")).unwrap_err();
    assert!(
        err_slide.to_string().contains("slide text budget"),
        "{err_slide}"
    );

    // 3. P2-4b: 32 descriptions fill the 65,536-byte slide budget.
    // Names push placement over the limit. Flattening must not refund the
    // descriptions already scanned, or 66 slides will bypass the 4 MiB cap.
    let deck_slides: Vec<String> = (0..66)
        .map(|si| {
            let mut deck_pics_xml = String::new();
            for i in 0..32 {
                let crop = if i == 0 { r#"<srcRect l="1000"/>"# } else { "" };
                deck_pics_xml.push_str(&format!(
                    r#"<pic><nvPicPr><cNvPr id="{}" name="P{i}" descr="{alt_chunk}"/><nvPr/></nvPicPr><blipFill><blip embed="p{si}"/>{crop}</blipFill><spPr>{BOX}</spPr></pic>"#,
                    i + 2
                ));
            }
            slide(&deck_pics_xml)
        })
        .collect();
    let d_deck_agg = open(&with_pictures(&deck_slides, |si| {
        (format!("test{si}.png"), data.clone())
    }))
    .unwrap();
    let err_deck = DeckSession::import(&d_deck_agg, |_| Ok(raster.clone())).unwrap_err();
    assert!(
        err_deck.to_string().contains("deck text budget"),
        "{err_deck}"
    );

    // 4. P2-5: Deleting leading LTR bulleted paragraph preserves surviving RTL paragraph metadata.
    let old = vec![
        TextParagraph {
            origin: Default::default(),
            runs: vec![TextRun::plain("Header", 24.0)],
            rtl: false,
            list: ListItem::bullet(18.),
            bullet_font: None,
            align: TextAlign::Left,
            space: Default::default(),
            tabs: Default::default(),
        },
        TextParagraph {
            origin: Default::default(),
            runs: vec![TextRun::plain("العربية", 20.0)],
            rtl: true,
            list: ListItem::default(),
            bullet_font: None,
            align: TextAlign::Right,
            space: Default::default(),
            tabs: Default::default(),
        },
    ];
    let reconciled = TextParagraph::reconcile(&old, "العربية", 18.0, false).unwrap();
    assert_eq!(reconciled.len(), 1);
    assert!(reconciled[0].rtl, "surviving RTL direction must be kept");
    assert!(!reconciled[0].list.shows(), "deleted bullet must not leak");
    assert_eq!(reconciled[0].align, TextAlign::Right);
    assert_eq!(reconciled[0].runs[0].font_size, 20.0);

    // 5. P2-5 (shared prefix): Deleting "1. Header\n" before "1. العربية" preserves survivor metadata.
    let shared_old = vec![
        TextParagraph {
            origin: Default::default(),
            runs: vec![TextRun::plain("1. Header", 24.0)],
            rtl: false,
            list: ListItem::bullet(18.),
            bullet_font: None,
            align: TextAlign::Left,
            space: Default::default(),
            tabs: Default::default(),
        },
        TextParagraph {
            origin: Default::default(),
            runs: vec![TextRun::plain("1. العربية", 20.0)],
            rtl: true,
            list: ListItem::default(),
            bullet_font: None,
            align: TextAlign::Right,
            space: Default::default(),
            tabs: Default::default(),
        },
    ];
    let shared_rec = TextParagraph::reconcile(&shared_old, "1. العربية", 18.0, false).unwrap();
    assert_eq!(shared_rec.len(), 1);
    assert!(shared_rec[0].rtl);
    assert!(!shared_rec[0].list.shows());
    assert_eq!(shared_rec[0].align, TextAlign::Right);
    assert_eq!(shared_rec[0].runs[0].font_size, 20.0);

    // 6. P2-6: Master list-level inheritance uses paragraph lvl (lvl="1" -> lvl2pPr LTR/left, not lvl1pPr RTL/right).
    let lvl_master = r#"<sldMaster><clrMap bg1="lt1" tx1="dk1"/><cSld><spTree><sp><nvSpPr><cNvPr id="2" name="BodyPh"/><nvPr><ph type="body"/></nvPr></nvSpPr><spPr/><txBody><lstStyle><lvl1pPr rtl="1" algn="r"/><lvl2pPr rtl="0" algn="l"/></lstStyle><p/></txBody></sp></spTree></cSld></sldMaster>"#;
    let lvl_layout = format!(
        r#"<sldLayout><cSld><spTree><sp><nvSpPr><cNvPr id="2" name="BodyPh"/><nvPr><ph type="body" idx="1"/></nvPr></nvSpPr><spPr>{BOX}</spPr></sp></spTree></cSld></sldLayout>"#
    );
    let lvl_slide = slide(
        r#"<sp><nvSpPr><cNvPr id="3" name="T"/><nvPr><ph idx="1"/></nvPr></nvSpPr><spPr/><txBody><p><pPr lvl="0"/><r><t>عربي</t></r></p><p><pPr lvl="1"/><r><t>Nested LTR</t></r></p></txBody></sp>"#,
    );
    let d_lvl = open(&deck(lvl_master, &lvl_layout, &[lvl_slide], vec![])).unwrap();
    let (lvl_session, lvl_flat) = DeckSession::import(&d_lvl, |_| Ok(raster.clone())).unwrap();
    assert!(
        !lvl_flat,
        "standard body placeholder text should import natively"
    );
    let shara2e7_core::edit::ElementKind::Shape { ref paragraphs, .. } =
        lvl_session.slides()[0].elements[0].kind
    else {
        panic!("expected shape");
    };
    assert_eq!(paragraphs.len(), 2);
    assert!(paragraphs[0].rtl && paragraphs[0].align == TextAlign::Right);
    assert!(
        !paragraphs[1].rtl && paragraphs[1].align == TextAlign::Left,
        "lvl=1 paragraph must inherit master lvl2pPr LTR/left instead of lvl1pPr RTL/right"
    );

    // 7. P2 (r5): Appending a paragraph via Enter inherits bullet, alignment, bold, color, and font size.
    let styled_old = vec![TextParagraph {
        origin: Default::default(),
        runs: vec![TextRun {
            hyperlink: None,
            origin: Default::default(),
            font: Default::default(),
            text: "عنوان".into(),
            bold: true,
            italic: false,
            underline: false,
            strike: false,
            effects: Default::default(),
            baseline: 0,
            spacing: 0,
            highlight: None,
            proofing: Default::default(),
            font_size: 26.0,
            color: [180, 20, 30, 255],
        }],
        rtl: true,
        list: ListItem::bullet(18.),
        bullet_font: None,
        align: TextAlign::Center,
        space: Default::default(),
        tabs: Default::default(),
    }];
    let appended = TextParagraph::reconcile(&styled_old, "عنوان\nسطر جديد", 18.0, false).unwrap();
    assert_eq!(appended.len(), 2);
    assert!(appended[1].rtl && appended[1].list.shows() && appended[1].align == TextAlign::Center);
    assert!(appended[1].runs[0].bold);
    assert_eq!(appended[1].runs[0].font_size, 26.0);
    assert_eq!(appended[1].runs[0].color, [180, 20, 30, 255]);

    // 8. P2 (r5/r6): Master txStyles/bodyStyle/lvl2pPr RTL/right and bullets are inherited,
    //    while explicit <buNone/> overrides inherited bullets.
    let tx_master = r#"<sldMaster><clrMap bg1="lt1" tx1="dk1"/><cSld><spTree><sp><nvSpPr><cNvPr id="2" name="BodyPh"/><nvPr><ph type="body"/></nvPr></nvSpPr><spPr/></sp></spTree></cSld><txStyles><bodyStyle><lvl1pPr rtl="0" algn="l"/><lvl2pPr rtl="1" algn="r"><buChar char="•"/></lvl2pPr></bodyStyle></txStyles></sldMaster>"#;
    let tx_slide = slide(
        r#"<sp><nvSpPr><cNvPr id="3" name="T"/><nvPr><ph idx="1"/></nvPr></nvSpPr><spPr/><txBody><p><pPr lvl="1"/><r><t>عربي متداخل</t></r></p><p><pPr lvl="1"><buNone/></pPr><r><t>بلا تعداد</t></r></p></txBody></sp>"#,
    );
    let d_tx = open(&deck(tx_master, &lvl_layout, &[tx_slide], vec![])).unwrap();
    let (tx_session, tx_flat) = DeckSession::import(&d_tx, |_| Ok(raster.clone())).unwrap();
    assert!(!tx_flat);
    let shara2e7_core::edit::ElementKind::Shape {
        paragraphs: ref tx_paras,
        ..
    } = tx_session.slides()[0].elements[0].kind
    else {
        panic!("expected shape");
    };
    assert!(
        tx_paras[0].rtl && tx_paras[0].align == TextAlign::Right && tx_paras[0].list.shows(),
        "master txStyles/bodyStyle/lvl2pPr RTL/right and bullet must be inherited"
    );
    assert!(
        !tx_paras[1].list.shows(),
        "explicit <buNone/> must override inherited bullet"
    );
}
