// SPDX-License-Identifier: MPL-2.0
// Review reproductions. Each test asserts the CORRECT behaviour, so a failure demonstrates a defect.
use shara2e7_core::{Fill, Item, open};
use std::io::{Cursor, Write};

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

#[test]
fn master_background_picture_survives_every_slide() {
    let master = r#"<sldMaster><cSld><bg><bgPr><blipFill><blip embed="img"/><stretch/></blipFill></bgPr></bg><spTree/></cSld></sldMaster>"#;
    let slides = vec![slide(""); 12];
    let d = open(&deck(
        master,
        DEFAULT_LAYOUT,
        &slides,
        vec![s("ppt/media/bg.png", png(1920, 1080))],
    ))
    .unwrap();
    let broken: Vec<usize> = (0..d.len())
        .filter(|&i| {
            let sl = d.slide(i).unwrap();
            !matches!(&sl.page.items[0], Item::Shape(sh) if matches!(sh.fill, Some(Fill::Image { .. })))
        })
        .collect();
    assert!(
        broken.is_empty(),
        "slides without the master picture: {broken:?}"
    );
}

#[test]
fn large_master_does_not_reject_a_long_deck() {
    // 300 KB of master artwork (one custGeom with many points) and 120 slides.
    let mut pts = String::new();
    let mut i = 0u64;
    while pts.len() < 300_000 {
        i += 1;
        pts.push_str(&format!(
            r#"<lnTo><pt x="{}" y="{}"/></lnTo>"#,
            i * 7919 % 100000,
            i * 104729 % 100000
        ));
    }
    let master = format!(
        r#"<sldMaster><cSld><spTree><sp><spPr>{BOX}<solidFill><srgbClr val="00FF00"/></solidFill><custGeom><pathLst><path w="100000" h="100000"><moveTo><pt x="0" y="0"/></moveTo>{pts}</path></pathLst></custGeom></spPr></sp></spTree></cSld></sldMaster>"#
    );
    let slides = vec![slide(""); 120];
    let r = open(&deck(&master, DEFAULT_LAYOUT, &slides, vec![]));
    assert!(r.is_ok(), "{:?}", r.err());
}

#[test]
fn text_heavy_deck_opens() {
    let para = "The quick brown fox jumps over the lazy dog. ".repeat(40); // 1,800 chars
    let sp = format!(
        r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr/><p><r><t>{para}</t></r></p></txBody></sp>"#
    );
    let slides = vec![slide(&sp); 60];
    let r = open(&deck(DEFAULT_MASTER, DEFAULT_LAYOUT, &slides, vec![]));
    assert!(r.is_ok(), "{:?}", r.err());
}

#[test]
fn one_long_paragraph_does_not_reject_the_deck() {
    let para = "مرحبا بالعالم ".repeat(170); // ~4.2 KB UTF-8, ~2,400 chars
    let sp = format!(
        r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr/><p><r><t>{para}</t></r></p></txBody></sp>"#
    );
    let r = open(&deck(DEFAULT_MASTER, DEFAULT_LAYOUT, &[slide(&sp)], vec![]));
    assert!(r.is_ok(), "{:?}", r.err());
}

// ---------- PresentationML ----------

#[test]
fn empty_paragraph_has_no_bullet() {
    let sp = format!(
        r#"<sp><spPr>{BOX}</spPr><txBody><bodyPr/><p><pPr><buChar char="•"/></pPr><r><t>One</t></r></p><p><pPr><buChar char="•"/></pPr><endParaRPr/></p></txBody></sp>"#
    );
    let d = open(&deck(DEFAULT_MASTER, DEFAULT_LAYOUT, &[slide(&sp)], vec![])).unwrap();
    let sl = d.slide(0).unwrap();
    let texts: Vec<_> = sl.paragraphs.iter().map(|p| p.text.as_str()).collect();
    assert_eq!(texts, ["• One", ""]);
}

#[test]
fn subtitle_uses_master_body_style() {
    let master = r#"<sldMaster><cSld><spTree><sp><nvSpPr><nvPr><ph type="body" idx="1"/></nvPr></nvSpPr><spPr><xfrm><off x="0" y="0"/><ext cx="4762500" cy="952500"/></xfrm></spPr></sp></spTree></cSld><txStyles><bodyStyle><lvl1pPr><defRPr sz="3200"/></lvl1pPr></bodyStyle><otherStyle><lvl1pPr><defRPr sz="1000"/></lvl1pPr></otherStyle></txStyles></sldMaster>"#;
    let layout = r#"<sldLayout><cSld><spTree><sp><nvSpPr><nvPr><ph type="subTitle" idx="1"/></nvPr></nvSpPr><spPr><xfrm><off x="0" y="0"/><ext cx="4762500" cy="952500"/></xfrm></spPr></sp></spTree></cSld></sldLayout>"#;
    let sp = r#"<sp><nvSpPr><nvPr><ph type="subTitle" idx="1"/></nvPr></nvSpPr><spPr/><txBody><bodyPr/><p><r><t>Sub</t></r></p></txBody></sp>"#;
    let d = open(&deck(master, layout, &[slide(sp)], vec![])).unwrap();
    let sl = d.slide(0).unwrap();
    let p = &sl.paragraphs[0];
    assert!(
        (p.size - 3200. / 75.).abs() < 0.01,
        "subtitle size {} px",
        p.size
    );
}

#[test]
fn hide_background_graphics_hides_layout_artwork() {
    let layout = format!(
        r#"<sldLayout><cSld><spTree><sp><spPr>{BOX}<solidFill><srgbClr val="FF0000"/></solidFill></spPr></sp></spTree></cSld></sldLayout>"#
    );
    let sl = r#"<sld showMasterSp="0"><cSld><spTree/></cSld></sld>"#.to_string();
    let d = open(&deck(DEFAULT_MASTER, &layout, &[sl], vec![])).unwrap();
    let sl = d.slide(0).unwrap();
    assert!(
        sl.page.items.is_empty(),
        "{} layout items drawn",
        sl.page.items.len()
    );
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn flipped_shape_text_is_not_mirrored() {
    let sp = r#"<sp><spPr><xfrm flipH="1"><off x="0" y="0"/><ext cx="4762500" cy="952500"/></xfrm><prstGeom prst="rightArrow"/><solidFill><srgbClr val="FF0000"/></solidFill></spPr><txBody><bodyPr/><p><r><t>Next</t></r></p></txBody></sp>"#;
    let d = open(&deck(DEFAULT_MASTER, DEFAULT_LAYOUT, &[slide(sp)], vec![])).unwrap();
    let sl = d.slide(0).unwrap();
    let Some(Item::Group {
        transform, items, ..
    }) = sl.page.items.last()
    else {
        panic!()
    };
    // items[0] is the arrow, the rest are glyph runs: they must not sit under a mirroring transform.
    assert!(
        !(transform.sx < 0. && items.len() > 1),
        "glyphs under sx={}",
        transform.sx
    );
}

#[test]
fn ole_object_does_not_hide_its_whole_group() {
    let sp = format!(
        r#"<grpSp><grpSpPr/><sp><spPr>{BOX}<solidFill><srgbClr val="FF0000"/></solidFill></spPr></sp><graphicFrame><xfrm/><graphic><graphicData><oleObj/></graphicData></graphic></graphicFrame></grpSp>"#
    );
    let d = open(&deck(DEFAULT_MASTER, DEFAULT_LAYOUT, &[slide(&sp)], vec![])).unwrap();
    assert!(
        !d.slide(0).unwrap().page.items.is_empty(),
        "group sibling of OLE dropped"
    );
}

#[test]
fn alternate_content_fallback_is_drawn() {
    let sp = format!(
        r#"<AlternateContent><Choice Requires="a14"><sp><spPr>{BOX}<solidFill><srgbClr val="FF0000"/></solidFill></spPr></sp></Choice><Fallback><sp><spPr>{BOX}<solidFill><srgbClr val="FF0000"/></solidFill></spPr></sp></Fallback></AlternateContent>"#
    );
    let d = open(&deck(DEFAULT_MASTER, DEFAULT_LAYOUT, &[slide(&sp)], vec![])).unwrap();
    assert!(
        !d.slide(0).unwrap().page.items.is_empty(),
        "mc:AlternateContent shape dropped"
    );
}

#[test]
fn rtl_table_puts_first_column_on_the_right() {
    let sp = r#"<graphicFrame><xfrm><off x="0" y="0"/><ext cx="1905000" cy="952500"/></xfrm><graphic><graphicData><tbl><tblPr rtl="1"/><tblGrid><gridCol w="952500"/><gridCol w="952500"/></tblGrid><tr h="952500"><tc><tcPr><solidFill><srgbClr val="FF0000"/></solidFill></tcPr></tc><tc><tcPr/></tc></tr></tbl></graphicData></graphic></graphicFrame>"#;
    let d = open(&deck(DEFAULT_MASTER, DEFAULT_LAYOUT, &[slide(sp)], vec![])).unwrap();
    let sl = d.slide(0).unwrap();
    let Item::Shape(first) = &sl.page.items[0] else {
        panic!()
    };
    assert_eq!(
        first.path.bounds().left(),
        100.,
        "first RTL column drawn at the left"
    );
}

#[test]
fn internal_slide_link_is_not_reported_as_a_url() {
    let sp = format!(
        r#"<sp><spPr>{BOX}<solidFill><srgbClr val="FF0000"/></solidFill></spPr><txBody><bodyPr/><p><r><rPr><hlinkClick id="s2" action="ppaction://hlinksldjump"/></rPr><t>Go</t></r></p></txBody></sp>"#
    );
    let d = open(&deck(
        DEFAULT_MASTER,
        DEFAULT_LAYOUT,
        &[slide(&sp), slide("")],
        vec![],
    ))
    .unwrap();
    let sl = d.slide(0).unwrap();
    assert_eq!(sl.jumps[0].1, 1);
    let links: Vec<_> = sl.page.links.iter().map(|l| l.1.as_str()).collect();
    assert!(
        links.iter().all(|l| !l.starts_with("ppt/")),
        "part path handed to on_link: {links:?}"
    );
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn line_break_glyph_is_not_drawn() {
    // Compare explicit breaks with separate paragraphs.
    let broken = text_slide("<p><r><t>ab</t></r><br/><r><t>cd</t></r></p>");
    let split = text_slide("<p><r><t>ab</t></r></p><p><r><t>cd</t></r></p>");
    assert_eq!(broken.page.items, split.page.items);
}

// ---------- ODP ----------

fn odp(styles: &str, content: &str) -> Vec<u8> {
    archive(&[s("styles.xml", styles), s("content.xml", content)])
}

#[test]
fn odp_hidden_slide_from_drawing_page_style() {
    let d = open(&odp(
        "<styles/>",
        r#"<document-content><automatic-styles><style name="dp1" family="drawing-page"><drawing-page-properties visibility="hidden"/></style></automatic-styles><body><presentation><page style-name="dp1"/></presentation></body></document-content>"#,
    ))
    .unwrap();
    assert!(
        d.slide(0).unwrap().hidden,
        "LibreOffice-style hidden slide shown"
    );
}

#[cfg(feature = "bundled-fonts")]
#[test]
fn odp_text_align_end_is_right_in_ltr() {
    let d = open(&odp(
        "<styles/>",
        r#"<document-content><automatic-styles><style name="P1" family="paragraph"><paragraph-properties text-align="end"/></style></automatic-styles><body><presentation><page><frame x="0in" y="0in" width="8in" height="1in"><text-box><p style-name="P1">Hi</p></text-box></frame></page></presentation></body></document-content>"#,
    ))
    .unwrap();
    let sl = d.slide(0).unwrap();
    let Item::Shape(g) = &sl.page.items[0] else {
        panic!()
    };
    assert!(
        g.path.bounds().left() > 384.,
        "end-aligned text starts at x={}",
        g.path.bounds().left()
    );
}

#[test]
fn odp_slide_background_does_not_cover_master_objects() {
    let d = open(&odp(
        r##"<styles><style name="red" family="graphic"><graphic-properties fill="solid" fill-color="#FF0000"/></style><master-page name="M"><rect style-name="red" x="0in" y="0in" width="1in" height="1in"/></master-page></styles>"##,
        r##"<document-content><automatic-styles><style name="dp1" family="drawing-page"><drawing-page-properties fill="solid" fill-color="#FFFFCC"/></style></automatic-styles><body><presentation><page master-page-name="M" style-name="dp1"/></presentation></body></document-content>"##,
    ))
    .unwrap();
    let sl = d.slide(0).unwrap();
    let fills: Vec<_> = sl
        .page
        .items
        .iter()
        .filter_map(|i| {
            if let Item::Shape(s) = i {
                if let Some(Fill::Solid(c)) = s.fill {
                    Some(c)
                } else {
                    None
                }
            } else {
                None
            }
        })
        .collect();
    assert_eq!(
        fills.last(),
        Some(&[255, 0, 0, 255]),
        "paint order {fills:?}"
    );
}

#[test]
fn odp_polygon_is_not_a_rectangle() {
    let d = open(&odp(
        "<styles/>",
        r##"<document-content><automatic-styles><style name="g" family="graphic"><graphic-properties fill="solid" fill-color="#00FF00"/></style></automatic-styles><body><presentation><page><polygon style-name="g" x="0in" y="0in" width="2in" height="2in" viewBox="0 0 100 100" points="50,0 100,100 0,100"/></page></presentation></body></document-content>"##,
    ))
    .unwrap();
    let sl = d.slide(0).unwrap();
    let Item::Shape(sh) = &sl.page.items[0] else {
        panic!()
    };
    assert_ne!(
        sh.path.len(),
        5,
        "triangle drawn as a 4-corner rectangle: {:?}",
        sh.path.points()
    );
}

#[test]
fn odp_rotated_shape_keeps_its_position() {
    let d = open(&odp(
        "<styles/>",
        r##"<document-content><automatic-styles><style name="g" family="graphic"><graphic-properties fill="solid" fill-color="#00FF00"/></style></automatic-styles><body><presentation><page><rect style-name="g" width="2in" height="1in" transform="rotate (0.1) translate (5in 3in)"/></page></presentation></body></document-content>"##,
    ))
    .unwrap();
    let sl = d.slide(0).unwrap();
    let Item::Shape(sh) = &sl.page.items[0] else {
        panic!()
    };
    assert!(
        sh.path.bounds().left() > 300.,
        "rotated shape at x={}",
        sh.path.bounds().left()
    );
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
fn text_slide(body: &str) -> std::sync::Arc<shara2e7_core::Slide> {
    single(&format!(
        "<sp><spPr>{BOX}</spPr><txBody>{body}</txBody></sp>"
    ))
}
fn od(body: &str) -> std::sync::Arc<shara2e7_core::Slide> {
    open(&odp(
        "<styles/>",
        &format!("<presentation><page>{body}</page></presentation>"),
    ))
    .unwrap()
    .slide(0)
    .unwrap()
}
fn bounds(i: &Item) -> shara2e7_core::usvg::tiny_skia_path::Rect {
    let Item::Shape(s) = i else { panic!() };
    s.path.bounds()
}
#[test]
fn rotated_scale_skips_only_bad_group() {
    for rot in [5400000, 0] {
        let shape =
            format!(r#"<sp><spPr>{BOX}<solidFill><srgbClr val="FF0000"/></solidFill></spPr></sp>"#);
        let sl = single(&format!(
            r#"<grpSp><grpSpPr><xfrm rot="{rot}"><ext cx="9525000" cy="9525000"/><chExt cx="1" cy="1"/></xfrm></grpSpPr>{shape}</grpSp>{shape}"#
        ));
        assert_eq!(sl.page.items.len(), 1, "bad group escaped or hid sibling");
    }
}
#[test]
fn empty_links() {
    assert!(
        od(r#"<frame width="100" height="100"><a href=""/></frame>"#)
            .page
            .links
            .is_empty()
    )
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn explicit_break() {
    let sl = text_slide("<p><r><t>A</t></r><br/><r><t>B</t></r></p>");
    assert_eq!(sl.page.items.len(), 2, "one outline per line");
    assert!(bounds(&sl.page.items[1]).top() > bounds(&sl.page.items[0]).bottom());
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn cs_and_adjacent_runs() {
    let sl = text_slide(
        r#"<p><pPr><defRPr><cs typeface="Noto Naskh Arabic"/></defRPr></pPr><r><t>س</t></r><r><t>لام</t></r></p>"#,
    );
    let p = &sl.paragraphs[0];
    assert_eq!(p.spans.len(), 2);
    let glyphs = |spans: &[nosos_text::Span]| {
        nosos_text::layout(&p.text, spans, Default::default())
            .unwrap()
            .into_iter()
            .flat_map(|line| line.glyphs.into_iter().map(|g| g.id))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        glyphs(&p.spans),
        glyphs(&[nosos_text::Span {
            range: 0..p.text.len(),
            style: p.spans[0].style
        }])
    );
    assert_eq!(
        p.spans[0].style.font,
        nosos_text::Font::resolve("Noto Naskh Arabic", false, false)
    )
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn spacing_and_trailing() {
    let sl = text_slide(
        r#"<p><pPr algn="r"><spcBef><spcPts val="3000"/></spcBef><lnSpc><spcPts val="6000"/></lnSpc><spcAft><spcPts val="1500"/></spcAft></pPr><r><t>A   </t></r></p><p><pPr algn="r"/><r><t>A</t></r></p>"#,
    );
    let a = bounds(&sl.page.items[0]);
    let b = bounds(&sl.page.items[1]);
    assert!(
        (a.left() - b.left()).abs() < 0.1
            && a.top() > 40.
            && (b.top() - a.top() - 100.).abs() < 0.1,
        "spacing {a:?} {b:?}"
    )
}
#[test]
fn nested_numbering() {
    let sl = text_slide(
        &[0, 1, 0, 1]
            .map(|i| {
                format!(
                    r#"<p><pPr lvl="{i}"><buAutoNum type="arabicPeriod"/></pPr><r><t>X</t></r></p>"#
                )
            })
            .join(""),
    );
    assert_eq!(sl.paragraphs[3].text, "1. X")
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn bullet_styles() {
    let sl = text_slide(
        r#"<p><pPr marL="952500" indent="-190500"><buFont typeface="Wingdings"/><buChar char="ü"/><buClr><srgbClr val="FF0000"/></buClr><buSzPct val="50000"/></pPr><r><t>X</t></r></p>"#,
    );
    let p = &sl.paragraphs[0];
    assert!(
        p.text.starts_with('✓')
            && p.colors[0] == [255, 0, 0, 255]
            && p.spans[0].style.size == 12.
            && bounds(&sl.page.items[0]).left() > 75.,
        "bullet {:?}",
        p
    )
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn level_and_autofit() {
    let m = format!(
        r#"<sldMaster><cSld><spTree><sp><nvSpPr><nvPr><ph type="body"/></nvPr></nvSpPr><spPr>{BOX}</spPr><txBody><bodyPr><normAutofit fontScale="50000"/></bodyPr><lstStyle><defPPr><defRPr sz="2700"/></defPPr></lstStyle><p><pPr><defRPr sz="1200"/></pPr></p></txBody></sp></spTree></cSld></sldMaster>"#
    );
    let l = r#"<sldLayout><cSld><spTree><sp><nvSpPr><nvPr><ph type="title"/></nvPr></nvSpPr><spPr><xfrm><off x="1905000"/><ext cx="4762500" cy="952500"/></xfrm></spPr></sp></spTree></cSld></sldLayout>"#;
    let d=open(&deck(&m,l,&[slide(r#"<sp><nvSpPr><nvPr><ph type="body"/></nvPr></nvSpPr><txBody><bodyPr><noAutofit/></bodyPr><p><pPr lvl="1"/><r><t>A</t></r></p></txBody></sp>"#)],vec![])).unwrap();
    let sl = d.slide(0).unwrap();
    assert_eq!(sl.paragraphs[0].size, 36.);
    assert!(bounds(&sl.page.items[0]).left() < 100.)
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn references_and_no_fill() {
    let sl = single(&format!(
        r#"<cxnSp><spPr>{BOX}<ln><noFill/></ln></spPr></cxnSp><sp><spPr>{BOX}</spPr><style><fillRef idx="0"><srgbClr val="FF0000"/></fillRef><lnRef idx="1"><srgbClr val="00FF00"/></lnRef><fontRef><srgbClr val="FFFFFF"/></fontRef></style><txBody><p><r><t>A</t></r></p></txBody></sp>"#
    ));
    assert_eq!(sl.page.items.len(), 2);
    assert_eq!(sl.paragraphs[0].colors[0], [255; 4]);
    assert!(matches!(&sl.page.items[0],Item::Shape(s) if s.fill.is_none()&&s.stroke.is_some()))
}
#[test]
fn color_models() {
    for (c, expected) in [
        (r#"<prstClr val="red"/>"#, [255, 0, 0, 255]),
        (r#"<scrgbClr r="50000"/>"#, [188, 0, 0, 255]),
        (r#"<sysClr val="window"/>"#, [255; 4]),
        (
            r#"<srgbClr val="FF0000"><hueMod val="50000"/><hueOff val="7200000"/><satMod val="50000"/><satOff val="50000"/><alphaMod val="25000"/><alphaOff val="25000"/></srgbClr>"#,
            [0, 255, 0, 128],
        ),
        (
            r#"<srgbClr val="000000"><tint val="50000"/></srgbClr>"#,
            [188, 188, 188, 255],
        ),
    ] {
        let sl = single(&format!(
            "<sp><spPr>{BOX}<solidFill>{c}</solidFill></spPr></sp>"
        ));
        assert!(
            matches!(sl.page.items.first(),Some(Item::Shape(s)) if matches!(s.fill,Some(Fill::Solid(v)) if v==expected)),
            "colour {c}"
        )
    }
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn table_style_and_cell_link() {
    let t = format!(
        r#"<graphicFrame>{BOX}<tbl><tblPr><tableStyleId>test</tableStyleId></tblPr><tblGrid><gridCol w="952500"/><gridCol w="3810000"/></tblGrid><tr h="952500"><tc gridSpan="0" rowSpan="0"><tcPr marL="285750" anchor="b"><lnL><noFill/></lnL></tcPr><txBody><p><r><rPr><hlinkClick id="s2"/></rPr><t>X</t></r></p></txBody></tc></tr></tbl></graphicFrame>"#
    );
    let d=open(&deck(DEFAULT_MASTER,DEFAULT_LAYOUT,&[slide(&t),slide("")],vec![s("ppt/tableStyles.xml",r#"<tblStyleLst><tblStyle styleId="test"><wholeTbl><tcStyle><fill><solidFill><srgbClr val="FF0000"/></solidFill></fill></tcStyle></wholeTbl></tblStyle></tblStyleLst>"#)])).unwrap();
    let sl = d.slide(0).unwrap();
    assert_eq!(sl.jumps[0].0.w, 100.);
    let p = &sl.page;
    assert!(
        matches!(p.items.first(),Some(Item::Shape(s)) if matches!(s.fill,Some(Fill::Solid([255,0,0,255]))))
    );
    assert!(bounds(&p.items[1]).left() >= 30. && bounds(&p.items[1]).top() > 50.);
}
#[test]
fn picture_padding() {
    let m = r#"<sldMaster><cSld><bg><bgPr><blipFill><blip embed="img"><alphaModFix amt="50000"/></blip><srcRect l="-50000"/><stretch><fillRect r="25000"/></stretch></blipFill></bgPr></bg></cSld></sldMaster>"#;
    let d = open(&deck(
        m,
        DEFAULT_LAYOUT,
        &[slide("")],
        vec![s("ppt/media/bg.png", png(4, 1))],
    ))
    .unwrap();
    let sl = d.slide(0).unwrap();
    assert!(
        matches!(&sl.page.items[0],Item::Shape(s) if matches!(&s.fill,Some(Fill::Image{rgba,..}) if rgba[3]==0&&rgba[rgba.len()-1]==0&&rgba.contains(&128)))
    )
}
#[test]
fn odf_spaces_direction() {
    let sl = od(
        r#"<frame width="500" height="200"><p writing-mode="lr-tb">A<s c="3"/>ب<tab/>B<line-break/>C</p></frame>"#,
    );
    assert_eq!(sl.paragraphs[0].text, "A   ب\tB\nC");
    assert!(!sl.paragraphs[0].rtl)
}
#[test]
fn odf_style_collision() {
    let d=open(&odp(r#"<styles><page-layout name="x"><page-layout-properties page-width="10in"/></page-layout><master-page name="m" page-layout-name="x"/></styles>"#,r#"<doc xmlns:p="urn:oasis:names:tc:opendocument:xmlns:presentation:1.0" xmlns:d="urn:oasis:names:tc:opendocument:xmlns:drawing:1.0"><style name="m" family="graphic"/><style name="x" family="presentation"><text-properties font-size="30pt"/></style><presentation><page master-page-name="m"><frame width="500" height="200" p:style-name="x" d:style-name="m"><p>Text</p></frame></page></presentation></doc>"#)).unwrap();
    let sl = d.slide(0).unwrap();
    assert_eq!(sl.page.width, 960.);
    assert_eq!(sl.paragraphs[0].size, 40.)
}
#[test]
fn odf_line_path() {
    let sl = od(
        r##"<line x1="10" y1="5" x2="90" y2="50"/><path width="100" height="100" viewBox="0 0 10 10" d="M0 0L5 0L0 5Z" fill-color="#000000"/>"##,
    );
    assert_eq!(sl.page.items.len(), 2);
    assert_eq!(bounds(&sl.page.items[1]).width(), 50.)
}
#[test]
fn odf_hidden_master() {
    let d=open(&odp(r##"<styles><master-page name="m"><rect width="100" height="100" fill-color="#000000"/></master-page></styles>"##,r##"<presentation><page master-page-name="m" background-objects-visible="false" fill="none" fill-color="#FF0000"/></presentation>"##)).unwrap();
    assert!(d.slide(0).unwrap().page.items.is_empty())
}
#[test]
fn odf_numbered() {
    let sl = od(
        r#"<frame width="500" height="100"><list style-name="L"><list-item><p>One</p></list-item><list-item><p>Two</p></list-item></list></frame><list-style name="L"><list-level-style-number level="1" num-format="1" num-suffix="."/></list-style>"#,
    );
    assert_eq!(sl.paragraphs[1].text, "2. Two")
}
#[test]
fn odf_picture_fallback() {
    let d=open(&archive(&[s("content.xml",r#"<presentation><page><frame width="500" height="100"><image href="x.svg"/><image href="x.png"/></frame></page></presentation>"#),s("x.svg","<svg/>"),s("x.png",png(2,2))])).unwrap();
    assert!(matches!(d.slide(0).unwrap().page.items[0], Item::Shape(_)))
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn upstream_line_break_glyph_is_not_drawn() {
    use nosos_text::{Font, Options, Span, Style};
    let text = "ab\ncd";
    let lines = nosos_text::layout(
        text,
        &[Span {
            range: 0..text.len(),
            style: Style {
                font: Font::resolve("Calibri", false, false),
                size: 24.,
                ..Default::default()
            },
        }],
        Options {
            width: 500.,
            ..Default::default()
        },
    )
    .unwrap();
    let nl: Vec<_> = lines
        .iter()
        .flat_map(|l| &l.glyphs)
        .filter(|g| g.byte == 2)
        .map(|g| (g.id, g.advance))
        .collect();
    // A glyph for U+000A is emitted into the display list; id 0 is .notdef (a tofu box).
    assert!(
        nl.is_empty() || nl.iter().all(|(id, _)| *id != 0),
        "newline glyphs {nl:?}"
    );
}

#[test]
fn builtin_table_header_contrast() {
    let sl = single(&format!(
        r#"<graphicFrame>{BOX}<tbl><tblPr firstRow="1"><tableStyleId>{{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}}</tableStyleId></tblPr><tblGrid><gridCol w="4762500"/></tblGrid><tr h="952500"><tc><txBody><p><r><t>Header</t></r></p></txBody></tc></tr></tbl></graphicFrame>"#
    ));
    assert_eq!(
        sl.paragraphs[0].colors[0], [255; 4],
        "built-in table header foreground"
    );
}
#[test]
fn gradient_stops_and_master_color_reset() {
    let l = r#"<sldLayout><clrMapOvr><overrideClrMapping tx1="accent1"/></clrMapOvr></sldLayout>"#;
    let xml = format!(
        r#"<sld><clrMapOvr><masterClrMapping/></clrMapOvr><cSld><spTree><sp><spPr>{BOX}<gradFill><gsLst><gs pos="100000"><srgbClr val="FFFFFF"/></gs><gs pos="0"><schemeClr val="tx1"/></gs></gsLst></gradFill></spPr></sp></spTree></cSld></sld>"#
    );
    let d = open(&deck(DEFAULT_MASTER, l, &[xml], vec![])).unwrap();
    let sl = d.slide(0).unwrap();
    let Item::Shape(shape) = &sl.page.items[0] else {
        panic!()
    };
    let Some(Fill::Linear { stops, .. }) = &shape.fill else {
        panic!()
    };
    assert_eq!(stops[0], (0., [0, 0, 0, 255]));
}
#[test]
fn odf_shape_transforms_and_polylines() {
    let sl = od(
        r##"<polyline transform="translate(100px, 50px)" points="0,0 10,20 40,10" width="100" height="100" stroke-color="#112233"/>"##,
    );
    assert_eq!(bounds(&sl.page.items[0]).left(), 100.);
    assert_eq!(bounds(&sl.page.items[0]).top(), 50.);
}
#[test]
fn gif_bmp_decoding() {
    for format in [image::ImageFormat::Bmp, image::ImageFormat::Gif] {
        let mut out = Cursor::new(vec![]);
        image::write_buffer_with_format(
            &mut out,
            &[200, 20, 30, 255],
            1,
            1,
            image::ColorType::Rgba8,
            format,
        )
        .unwrap();
        let d=open(&archive(&[s("content.xml",r#"<presentation><page><frame width="50" height="50"><image href="x"/></frame></page></presentation>"#),s("x",out.into_inner())])).unwrap();
        let sl = d.slide(0).unwrap();
        assert!(
            matches!(&sl.page.items[0],Item::Shape(shape) if matches!(shape.fill,Some(Fill::Image{..})))
        );
    }
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn long_deck_retains_content() {
    let body = format!(
        r#"<sp><spPr>{BOX}</spPr><txBody><p><r><t>{}</t></r></p></txBody></sp>"#,
        "مرحبا بالعالم ".repeat(170)
    );
    let d = open(&deck(
        DEFAULT_MASTER,
        DEFAULT_LAYOUT,
        &[slide(&body), slide("")],
        vec![],
    ))
    .unwrap();
    let sl = d.slide(0).unwrap();
    assert!(!sl.page.items.is_empty() && !sl.truncated);
}
#[cfg(feature = "bundled-fonts")]
#[test]
fn vertical_flip_rotates_text() {
    let sl = single(&format!(
        "<sp><spPr>{}</spPr><txBody><p><r><t>test</t></r></p></txBody></sp>",
        BOX.replace("<xfrm>", "<xfrm flipV=\"1\">")
    ));
    assert!(
        matches!(&sl.page.items[0],Item::Group{transform,..} if transform.sx<0.&&transform.sy<0.)
    );
}
