// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
// Review reproductions. Each test asserts the CORRECT behaviour, so a failure demonstrates a defect.
use shara2e7_core::{Fill, Item, open};
use std::io::{Cursor, Write};

// These cases allocate or decode tens of megapixels, or measure import time.
// Avoid making each case compete with other large fixtures for the import deadline.
static LARGE_FIXTURE: std::sync::Mutex<()> = std::sync::Mutex::new(());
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

/// n identical slides sharing one layout and master.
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
            r#"<Relationships><Relationship Id="l" Type="x/slideLayout" Target="../layouts/l.xml"/><Relationship Id="s2" Type="x/slide" Target="s1.xml"/></Relationships>"#,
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
fn slide(tree: &str) -> String {
    format!("<sld><cSld><spTree>{tree}</spTree></cSld></sld>")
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
const BOX: &str = r#"<xfrm><off x="0" y="0"/><ext cx="4762500" cy="952500"/></xfrm>"#;

// ---------- Budgets ----------

// ===== adversarial re-review (3bc371b) =====
use std::time::Instant;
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
fn odp(styles: &str, content: &str) -> Vec<u8> {
    archive(&[s("styles.xml", styles), s("content.xml", content)])
}
fn is_img(i: &Item) -> bool {
    matches!(i, Item::Shape(sh) if matches!(sh.fill, Some(Fill::Image { .. })))
}
fn has_img(items: &[Item]) -> bool {
    items
        .iter()
        .any(|i| is_img(i) || matches!(i, Item::Group { items, .. } if has_img(items)))
}

// A1: an ordinary photo deck. Ten slides, each with a different 3000x2000 picture.
#[test]
fn a1_photo_deck_every_slide_keeps_its_picture() {
    let _guard = LARGE_FIXTURE.lock().unwrap_or_else(|p| p.into_inner());
    let mut slides = vec![];
    let mut extra = vec![];
    for i in 0..10 {
        slides.push(slide(&format!(
            r#"<pic><blipFill><blip embed="p{i}"/><stretch/></blipFill><spPr>{BOX}</spPr></pic>"#
        )));
        extra.push(s(&format!("ppt/media/p{i}.png"), png(3000, 2000 + i)));
    }
    // per-slide rels with picture ids
    let mut bytes_parts = vec![];
    for i in 0..10 {
        bytes_parts.push(s(&format!("ppt/slides/_rels/s{i}.xml.rels"), format!(r#"<Relationships><Relationship Id="l" Type="x/slideLayout" Target="../layouts/l.xml"/><Relationship Id="p{i}" Type="x/image" Target="../media/p{i}.png"/></Relationships>"#)));
    }
    // deck() writes default rels first; later duplicates are rejected, so build by hand
    let base = deck(DEFAULT_MASTER, DEFAULT_LAYOUT, &slides, vec![]);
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
    parts.extend(bytes_parts);
    parts.extend(extra);
    let data = archive(&parts);
    let start = Instant::now();
    let d = open(&data).unwrap();
    eprintln!("photos {} bytes in {:?}", data.len(), start.elapsed());
    let missing: Vec<usize> = (0..d.len())
        .filter(|&i| !has_img(&d.slide(i).unwrap().page.items))
        .collect();
    assert!(
        missing.is_empty(),
        "slides whose photo became a placeholder: {missing:?}"
    );
}

// A2: a 12-megapixel phone photo (4032x3024).
#[test]
fn a2_phone_photo_is_drawn() {
    let _guard = LARGE_FIXTURE.lock().unwrap_or_else(|p| p.into_inner());
    let master = format!(
        r#"<sldMaster><cSld><spTree><pic><blipFill><blip embed="img"/><stretch/></blipFill><spPr>{BOX}</spPr></pic></spTree></cSld></sldMaster>"#
    );
    let d = open(&deck(
        &master,
        DEFAULT_LAYOUT,
        &[slide("")],
        vec![s("ppt/media/bg.png", png(4032, 3024))],
    ))
    .unwrap();
    let sl = d.slide(0).unwrap();
    assert!(
        has_img(&sl.page.items),
        "items: {:?}",
        sl.page
            .items
            .iter()
            .map(|i| match i {
                Item::Placeholder { reference, .. } => format!("placeholder {reference}"),
                _ => "other".into(),
            })
            .collect::<Vec<_>>()
    );
}

// A3: RTL paragraph with a hanging-indent bullet. Text must not overlap the bullet.
#[cfg(feature = "bundled-fonts")]
#[test]
fn a3_rtl_hanging_bullet_does_not_overlap_text() {
    let sl = single(&format!(
        r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr/><p><pPr rtl="1" marL="342900" indent="-342900"><buClr><srgbClr val="FF0000"/></buClr><buFont typeface="Arial"/><buChar char="•"/></pPr><r><t>مرحبا بالعالم</t></r></p></txBody></sp>"#
    ));
    let mut right = f32::NEG_INFINITY;
    let mut bullet = None;
    for item in &sl.page.items {
        if let Item::Shape(sh) = item {
            if matches!(sh.fill, Some(shara2e7_core::Fill::Solid([255, 0, 0, 255]))) {
                bullet = Some(sh.path.bounds().left())
            } else {
                right = right.max(sh.path.bounds().right());
            }
        }
    }
    assert!(
        right.is_finite() && right <= bullet.unwrap(),
        "RTL text right {right}, bullet {bullet:?}"
    );
}
// A3b: same in LTR for comparison
#[cfg(feature = "bundled-fonts")]
#[test]
fn a3b_ltr_hanging_bullet_control() {
    let sl = single(&format!(
        r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr/><p><pPr marL="342900" indent="-342900"><buFont typeface="Arial"/><buChar char="•"/></pPr><r><t>Hello world</t></r></p></txBody></sp>"#
    ));
    let Item::Shape(bullet) = &sl.page.items[0] else {
        panic!()
    };
    let Item::Shape(text) = &sl.page.items[1] else {
        panic!()
    };
    let (b, t) = (bullet.path.bounds(), text.path.bounds());
    eprintln!("A3b bullet {:?}\nA3b text   {:?}", b, t);
    assert!(t.left() >= b.right());
}

// A4: Latin alphabetic and roman numbering.
#[test]
fn a4_alpha_and_roman_numbering() {
    let sl = single(&format!(
        r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr/><p><pPr><buAutoNum type="alphaLcParenR"/></pPr><r><t>X</t></r></p><p><pPr><buAutoNum type="alphaLcParenR"/></pPr><r><t>Y</t></r></p><p><pPr><buAutoNum type="romanUcPeriod" startAt="4"/></pPr><r><t>Z</t></r></p></txBody></sp>"#
    ));
    let t: Vec<_> = sl.paragraphs.iter().map(|p| p.text.clone()).collect();
    assert_eq!(t, ["a) X", "b) Y", "IV. Z"]);
}
// A4b: arabicDbPeriod is double-byte (full-width) digits in ECMA-376, not Arabic-Indic.
#[test]
fn a4b_arabic_db_period() {
    let sl = single(&format!(
        r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr/><p><pPr><buAutoNum type="arabicDbPeriod"/></pPr><r><t>X</t></r></p></txBody></sp>"#
    ));
    assert_eq!(sl.paragraphs[0].text, "１． X");
}

// A5: ODP internal slide link must not reach the host link list.
#[test]
fn a5_odp_internal_link_is_not_a_host_url() {
    let d = open(&odp("<styles/>", r##"<presentation><page name="One"><frame width="100" height="100"><p><a href="#Two">go</a></p></frame></page><page name="Two"/></presentation>"##)).unwrap();
    let sl = d.slide(0).unwrap();
    let links: Vec<_> = sl.page.links.iter().map(|l| l.1.clone()).collect();
    eprintln!("A5 links {links:?} jumps {:?}", sl.jumps);
    assert_eq!(sl.jumps.len(), 1);
    assert!(
        links.is_empty(),
        "internal ODP link handed to on_link: {links:?}"
    );
}

// A6: ODP nested groups multiply draw:transform without a composite check.
#[test]
fn a6_odp_nested_scale_is_bounded() {
    let mut body =
        r##"<rect x="0" y="0" width="10" height="10" fill-color="#FF0000"/>"##.to_string();
    for _ in 0..10 {
        body = format!(r#"<g transform="scale(1000)">{body}</g>"#);
    }
    let d = open(&odp(
        "<styles/>",
        &format!("<presentation><page>{body}</page></presentation>"),
    ))
    .unwrap();
    let sl = d.slide(0).unwrap();
    for i in &sl.page.items {
        if let Item::Shape(sh) = i {
            eprintln!("A6 bounds {:?}", sh.path.bounds());
        }
    }
    let t = Instant::now();
    let _ = &t;
    assert!(
        sl.truncated
            || sl
                .page
                .items
                .iter()
                .all(|i| !matches!(i, Item::Shape(sh) if sh.path.bounds().width() > 1e7)),
        "composite scale escaped"
    );
}

// A7: OLE two levels deep in groups, and an OLE in PowerPoint's real mc:AlternateContent wrapper.
#[test]
fn a7_ole_nested_and_wrapped() {
    let red =
        format!(r#"<sp><spPr>{BOX}<solidFill><srgbClr val="FF0000"/></solidFill></spPr></sp>"#);
    let ole = r#"<graphicFrame><xfrm><off x="0" y="0"/><ext cx="952500" cy="952500"/></xfrm><graphic><graphicData><oleObj/></graphicData></graphic></graphicFrame>"#;
    let sl = single(&format!(
        "<grpSp><grpSpPr/><grpSp><grpSpPr/>{ole}{red}</grpSp></grpSp>"
    ));
    assert!(!sl.page.items.is_empty(), "nested OLE hid siblings");
    // Real PowerPoint OLE: graphicData > AlternateContent > Choice(oleObj) / Fallback(oleObj > pic)
    let wrapped = format!(
        r#"<graphicFrame><xfrm><off x="0" y="0"/><ext cx="952500" cy="952500"/></xfrm><graphic><graphicData><AlternateContent><Choice Requires="v"><oleObj/></Choice><Fallback><oleObj><pic><blipFill><blip embed="img"/><stretch/></blipFill><spPr>{BOX}</spPr></pic></oleObj></Fallback></AlternateContent></graphicData></graphic></graphicFrame>"#
    );
    let master = format!("<sldMaster><cSld><spTree>{wrapped}</spTree></cSld></sldMaster>");
    let d = open(&deck(
        &master,
        DEFAULT_LAYOUT,
        &[slide("")],
        vec![s("ppt/media/bg.png", png(8, 8))],
    ))
    .unwrap();
    let sl0 = d.slide(0).unwrap();
    eprintln!("A7 wrapped OLE items: {}", sl0.page.items.len());
    assert!(
        !sl0.page.items.is_empty(),
        "OLE preview picture not drawn (blank area)"
    );
}

// A8: per-slide budgets x 2048 slides. One master text box of ~30k chars repeated on every slide.
#[cfg(feature = "bundled-fonts")]
#[test]
fn a8_master_text_amplification_time() {
    let _guard = LARGE_FIXTURE.lock().unwrap_or_else(|p| p.into_inner());
    let para = "مرحبا بالعالم وهذا نص طويل ".repeat(40);
    let paras: String = (0..28)
        .map(|_| format!("<p><r><t>{para}</t></r></p>"))
        .collect();
    let master = format!(
        r#"<sldMaster><cSld><spTree><sp><spPr><xfrm><off x="0" y="0"/><ext cx="95250000" cy="95250000"/></xfrm></spPr><txBody><bodyPr/>{paras}</txBody></sp></spTree></cSld></sldMaster>"#
    );
    let slides = vec![slide(""); 511];
    let bytes = deck(&master, DEFAULT_LAYOUT, &slides, vec![]);
    eprintln!(
        "A8 input {} bytes, master {} bytes",
        bytes.len(),
        master.len()
    );
    let t = Instant::now();
    let d = open(&bytes).unwrap();
    let el = t.elapsed();
    assert_eq!(d.len(), 511);
    let first = d.slide(0).unwrap();
    assert!(!first.page.items.is_empty());
    let mut glyph_items = 0usize;
    let mut trunc = 0usize;
    for i in 0..d.len() {
        let sl = d.slide(i).unwrap();
        glyph_items += sl.page.items.len();
        if sl.truncated {
            trunc += 1;
        }
    }
    eprintln!(
        "A8 open {:?}, items {}, truncated slides {}",
        el, glyph_items, trunc
    );
    assert!(
        el.as_secs_f32() < 5.,
        "open took {el:?} for a {} byte attachment",
        bytes.len()
    );
}

// A9: repeated failing 6 MiB master parse on every slide.
#[test]
fn a9_failing_master_reparse_time() {
    let _guard = LARGE_FIXTURE.lock().unwrap_or_else(|p| p.into_inner());
    let mut seed = 1u64;
    let filler: String = (0..1500)
        .map(|_| {
            let v: String = (0..4000)
                .map(|_| {
                    seed = seed
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    (b'a' + (seed >> 59) as u8) as char
                })
                .collect();
            format!("<x a=\"{v}\"/>")
        })
        .collect();
    let mut body = filler;
    body.push_str(&"<d>".repeat(70));
    body.push_str(&"</d>".repeat(70));
    let master = format!("<sldMaster>{body}</sldMaster>");
    let slides = vec![slide(""); 511];
    let bytes = deck(&master, DEFAULT_LAYOUT, &slides, vec![]);
    eprintln!(
        "A9 input {} bytes, master {} bytes",
        bytes.len(),
        master.len()
    );
    let t = Instant::now();
    let d = open(&bytes);
    eprintln!("A9 open {:?} ok={}", t.elapsed(), d.is_ok());
    assert!(t.elapsed().as_secs_f32() < 5.);
    let d = d.unwrap();
    assert!((0..d.len()).all(|i| d.slide(i).unwrap().truncated));
}

// A10: skew + rotate combos through nested PPTX groups.
#[test]
fn a10_rotated_nonuniform_nested_groups() {
    let red =
        format!(r#"<sp><spPr>{BOX}<solidFill><srgbClr val="FF0000"/></solidFill></spPr></sp>"#);
    let mut g = red.clone();
    for k in 0..9 {
        let (cx, chx) = if k % 2 == 0 {
            ("95250000", "9525")
        } else {
            ("9525", "95250000")
        };
        g = format!(
            r#"<grpSp><grpSpPr><xfrm rot="2700000"><off x="0" y="0"/><ext cx="{cx}" cy="9525000"/><chOff x="0" y="0"/><chExt cx="{chx}" cy="9525000"/></xfrm></grpSpPr>{g}</grpSp>"#
        );
    }
    let sl = single(&g);
    fn worst(items: &[Item], t: shara2e7_core::Transform, m: &mut f32) {
        for i in items {
            if let Item::Group {
                items, transform, ..
            } = i
            {
                let c = t.pre_concat(*transform);
                *m = m.max(c.sx.abs().max(c.sy.abs()).max(c.kx.abs()).max(c.ky.abs()));
                worst(items, c, m)
            }
        }
    }
    let mut m = 0.;
    worst(&sl.page.items, shara2e7_core::Transform::identity(), &mut m);
    eprintln!(
        "A10 items {} truncated {} max composed coefficient {m}",
        sl.page.items.len(),
        sl.truncated
    );
    assert!(m <= 1000.);
}

// A11: ODP same style name in different families and parts.
#[test]
fn a11_odp_same_name_different_families() {
    let styles = r##"<styles><style name="S" family="paragraph"><paragraph-properties text-align="end"/><text-properties font-size="10pt"/></style><style name="S" family="graphic"><graphic-properties fill="solid" fill-color="#00FF00"/></style></styles>"##;
    let content = r##"<doc><automatic-styles><style name="S" family="text"><text-properties font-size="40pt"/></style></automatic-styles><presentation><page><frame width="400" height="100" style-name="S"><p style-name="S"><span style-name="S">T</span></p></frame></page></presentation></doc>"##;
    let d = open(&odp(styles, content)).unwrap();
    let sl = d.slide(0).unwrap();
    let p = &sl.paragraphs[0];
    eprintln!(
        "A11 align {:?} sizes {:?}",
        p.align,
        p.spans.iter().map(|s| s.style.size).collect::<Vec<_>>()
    );
    assert_eq!(p.align, "end");
    assert!((p.spans[0].style.size - 40. * 96. / 72.).abs() < 0.01);
}

// A12: deeply nested groups beyond the limit do not hide siblings outside.
#[test]
fn a12_deep_groups() {
    let red =
        format!(r#"<sp><spPr>{BOX}<solidFill><srgbClr val="FF0000"/></solidFill></spPr></sp>"#);
    let mut g = red.clone();
    for _ in 0..30 {
        g = format!("<grpSp><grpSpPr/>{g}</grpSp>");
    }
    let sl = single(&format!("{g}{red}"));
    eprintln!(
        "A12 items {} truncated {}",
        sl.page.items.len(),
        sl.truncated
    );
    assert!(!sl.page.items.is_empty());
}

#[test]
fn a1b_each_photo_alone() {
    let _guard = LARGE_FIXTURE.lock().unwrap_or_else(|p| p.into_inner());
    for i in [0u32, 1, 2] {
        let master = format!(
            r#"<sldMaster><cSld><spTree><pic><blipFill><blip embed="img"/><stretch/></blipFill><spPr>{BOX}</spPr></pic></spTree></cSld></sldMaster>"#
        );
        let d = open(&deck(
            &master,
            DEFAULT_LAYOUT,
            &[slide("")],
            vec![s("ppt/media/bg.png", png(3000, 2000 + i))],
        ))
        .unwrap();
        let sl = d.slide(0).unwrap();
        assert!(has_img(&sl.page.items));
        eprintln!("A1b {i} image={}", has_img(&sl.page.items));
    }
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn mixed_rtl_hanging_bullet_does_not_overlap_text() {
    let sl = single(&format!(
        r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr/><p><pPr rtl="1" marL="342900" indent="-342900"><buClr><srgbClr val="FF0000"/></buClr><buFont typeface="Arial"/><buChar char="•"/></pPr><r><t>مرحبا Office</t></r></p></txBody></sp>"#
    ));
    let mut right = f32::NEG_INFINITY;
    let mut bullet = None;
    for item in &sl.page.items {
        if let Item::Shape(sh) = item {
            if matches!(sh.fill, Some(shara2e7_core::Fill::Solid([255, 0, 0, 255]))) {
                bullet = Some(sh.path.bounds().left())
            } else {
                right = right.max(sh.path.bounds().right());
            }
        }
    }
    assert!(
        right.is_finite() && right <= bullet.unwrap(),
        "RTL text right {right}, bullet {bullet:?}"
    );
}
#[test]
fn family_isolation() {
    let d=open(&odp(r#"<styles><style name="S" family="graphic"><text-properties font-size="72pt"/></style></styles>"#,r#"<presentation><page><frame width="300" height="100"><p style-name="S">Hi</p></frame></page></presentation>"#)).unwrap();
    assert!(d.slide(0).unwrap().paragraphs[0].spans[0].style.size < 90.);
}
#[test]
fn wrapped_ole_link() {
    let tree = format!(
        r#"<graphicFrame>{BOX}<graphic><graphicData><AlternateContent><Choice><oleObj><hlinkClick id="s2"/></oleObj></Choice></AlternateContent></graphicData></graphic></graphicFrame>"#
    );
    let d = open(&deck(
        DEFAULT_MASTER,
        DEFAULT_LAYOUT,
        &[slide(&tree), slide("")],
        vec![],
    ))
    .unwrap();
    assert!(d.slide(0).unwrap().jumps.is_empty());
}
#[test]
fn odp_skew() {
    let d=open(&odp("<styles/>",r##"<presentation><page><rect transform="skewX(0.5)" width="10" height="10" fill-color="#FF0000"/></page></presentation>"##)).unwrap();
    let sl = d.slide(0).unwrap();
    assert!(matches!(&sl.page.items[0],Item::Shape(s) if s.path.bounds().width()>14.));
}

#[test]
fn aqua() {
    let sl = single(&format!(
        r#"<sp><spPr>{BOX}<solidFill><prstClr val="medAqMarine"/></solidFill></spPr></sp>"#
    ));
    assert!(
        matches!(&sl.page.items[..],[Item::Shape(sh)] if matches!(sh.fill,Some(shara2e7_core::Fill::Solid([102,205,170,255]))))
    );
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn group_text() {
    let sl = single(&format!(
        r#"<grpSp><grpSpPr><xfrm flipH="1"/></grpSpPr><sp><spPr>{BOX}</spPr><txBody><p><r><t>Hello</t></r></p></txBody></sp></grpSp>"#
    ));
    fn check(items: &[Item], sign: f32) {
        for item in items {
            match item {
                Item::Group {
                    items,
                    transform: t,
                    ..
                } => check(items, sign * (t.sx * t.sy - t.kx * t.ky)),
                Item::Shape(_) => assert!(sign > 0., "mirrored text"),
                _ => (),
            }
        }
    }
    check(&sl.page.items, 1.);
}
#[test]
fn deep_siblings() {
    let mut g = String::new();
    for _ in 0..12 {
        g = format!("<g>{g}</g>");
    }
    let d=open(&odp("<styles/>",&format!(r##"<presentation><page>{g}<rect width="10" height="10" fill-color="#FF0000"/></page></presentation>"##))).unwrap();
    assert!(!d.slide(0).unwrap().page.items.is_empty());
}
#[test]
fn deep_choice() {
    let mut g = String::new();
    for _ in 0..12 {
        g = format!("<AlternateContent><Fallback>{g}</Fallback></AlternateContent>");
    }
    let sl = single(&format!(
        r#"{g}<sp><spPr>{BOX}<solidFill><srgbClr val="FF0000"/></solidFill></spPr></sp>"#
    ));
    assert!(!sl.page.items.is_empty());
}

#[test]
fn span_bounds() {
    let d=open(&odp("<styles/>",r#"<presentation><page><frame width="100" height="100"><table><table-row><table-cell number-rows-spanned="20" number-columns-spanned="0"/></table-row></table></frame></page></presentation>"#)).unwrap();
    let sl = d.slide(0).unwrap();
    assert!(
        matches!(sl.page.items.first(),Some(Item::Shape(sh)) if sh.path.bounds().height()==100. && sh.path.bounds().width()==100.)
    );
}

#[test]
fn more_numbering_schemes() {
    for (kind, start, want) in [
        ("romanLcParenBoth", 9, "(ix) X"),
        ("alphaUcPeriod", 27, "AA. X"),
        ("alphaLcParenBoth", 26, "(z) X"),
        ("romanUcParenR", 19, "XIX) X"),
        ("arabicDbPlain", 12, "１２ X"),
    ] {
        let s = single(&format!(
            r#"<sp><spPr>{BOX}</spPr><txBody><p><pPr><buAutoNum type="{kind}" startAt="{start}"/></pPr><r><t>X</t></r></p></txBody></sp>"#
        ));
        assert_eq!(s.paragraphs[0].text, want);
    }
}
#[test]
fn image_budget_marks_truncation() {
    let master = format!(
        r#"<sldMaster><cSld><spTree><pic><blipFill><blip embed="img"/></blipFill><spPr>{BOX}</spPr></pic></spTree></cSld></sldMaster>"#
    );
    let d = open(&deck(
        &master,
        DEFAULT_LAYOUT,
        &[slide("")],
        vec![s("ppt/media/bg.png", png(8193, 1))],
    ))
    .unwrap();
    assert!(d.slide(0).unwrap().truncated);
}
#[test]
fn phone_jpeg() {
    let _guard = LARGE_FIXTURE.lock().unwrap_or_else(|p| p.into_inner());
    let mut bytes = Cursor::new(Vec::new());
    image::write_buffer_with_format(
        &mut bytes,
        &(0..4032 * 3024)
            .map(|x| (x % 251) as u8)
            .collect::<Vec<_>>(),
        4032,
        3024,
        image::ColorType::L8,
        image::ImageFormat::Jpeg,
    )
    .unwrap();
    let master = format!(
        r#"<sldMaster><cSld><spTree><pic><blipFill><blip embed="img"/></blipFill><spPr>{BOX}</spPr></pic></spTree></cSld></sldMaster>"#
    );
    let d = open(&deck(
        &master,
        DEFAULT_LAYOUT,
        &[slide("")],
        vec![s("ppt/media/bg.png", bytes.into_inner())],
    ))
    .unwrap();
    assert!(has_img(&d.slide(0).unwrap().page.items));
}

#[test]
fn wrapped_ole_is_not_in_host_inventory() {
    let d=open(&archive(&[
        s("ppt/presentation.xml",r#"<presentation><sldIdLst><sldId id="s"/></sldIdLst><sldSz cx="9525000" cy="5715000"/></presentation>"#),
        s("ppt/_rels/presentation.xml.rels",r#"<Relationships><Relationship Id="s" Target="slides/a.xml"/></Relationships>"#),
        s("ppt/slides/_rels/a.xml.rels",r#"<Relationships><Relationship Id="u" Type="x/hyperlink" TargetMode="External" Target="https://example.test/ole"/></Relationships>"#),
        s("ppt/slides/a.xml",slide(&format!(r#"<graphicFrame>{BOX}<graphic><graphicData><AlternateContent><Choice><oleObj><hlinkClick id="u"/></oleObj></Choice></AlternateContent></graphicData></graphic></graphicFrame>"#)))
    ])).unwrap();
    assert!(d.slide(0).unwrap().page.links.is_empty());
    assert!(d.external.is_empty(), "OLE link in host inventory");
}
