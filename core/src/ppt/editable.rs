// SPDX-License-Identifier: MPL-2.0
//! Convert supported DrawingML objects and layout placeholders for authoring.
//! Use the viewer raster for artwork that cannot be expressed by DeckSession.
use super::*;
use crate::edit::{
    EditableSlide, ElementKind, ImageFormat, MAX_ALT_TEXT_BYTES, MAX_ELEMENTS_PER_SLIDE,
    MAX_IMAGE_BYTES, MAX_PARAGRAPHS_PER_BOX, MAX_RUNS_PER_BOX, MAX_RUNS_PER_PARAGRAPH,
    MAX_SLIDE_BODY_TEXT_BYTES, MAX_SLIDE_GLYPHS, ShapeKind, SlideElement, TableCell, TableRow,
    TextAlign, TextFont, TextParagraph, TextRun,
};

fn paint_of(theme: &Theme, node: N) -> Option<[u8; 4]> {
    theme.color(node.child("solidFill"))
}

fn unsupported(n: N, theme: &Theme) -> bool {
    match n.tag() {
        "solidFill" => {
            theme.color(n).is_none()
                || n.children().filter(Node::is_element).any(|base| {
                    base.children().filter(Node::is_element).count() > 64
                        || base.children().filter(Node::is_element).any(|op| {
                            !matches!(
                                op.tag(),
                                "alpha"
                                    | "alphaMod"
                                    | "alphaOff"
                                    | "tint"
                                    | "shade"
                                    | "lumMod"
                                    | "lumOff"
                                    | "satMod"
                                    | "satOff"
                                    | "hueMod"
                                    | "hueOff"
                            )
                        })
                })
        }
        "blip" => !n.a("link").is_empty() || n.children().any(|c| c.is_element()),
        "effectLst" => n.children().any(|c| c.is_element()),
        "ln" => {
            !matches!(n.a("cap"), "" | "flat")
                || !matches!(n.a("cmpd"), "" | "sng")
                || n.child("round").is_element()
                || n.child("bevel").is_element()
        }
        "lnL" | "lnR" | "lnT" | "lnB" | "lnTlToBr" | "lnBlToTr" | "buClr" => true,
        "noFill" => n
            .parent()
            .is_some_and(|p| matches!(p.tag(), "rPr" | "defRPr")),
        "avLst" => n.children().any(|c| c.is_element()),
        "fillRect" => n.attributes().len() != 0,
        "pic" => {
            let pr = n.child("spPr");
            !matches!(pr.child("prstGeom").a("prst"), "" | "rect")
                || pr
                    .children()
                    .filter(Node::is_element)
                    .any(|c| !matches!(c.tag(), "xfrm" | "prstGeom"))
                || n.child("style").is_element()
        }
        "blipFill" => n.parent().is_none_or(|p| p.tag() != "pic"),
        "custGeom" | "gradFill" | "pattFill" | "grpFill" | "srcRect" | "tile" | "oleObj"
        | "chart" | "videoFile" | "audioFile" | "effectDag" | "hlinkClick" | "duotone"
        | "prstDash" | "custDash" | "headEnd" | "tailEnd" | "highlight" | "scene3d" | "sp3d" => {
            true
        }
        _ => {
            n.yes("hMerge")
                || n.yes("vMerge")
                || n.yes("flipH")
                || n.yes("flipV")
                || n.yes("hidden")
                || n.num("gridSpan", 1.) > 1.
                || n.num("rowSpan", 1.) > 1.
        }
    }
}

fn resolve_placeholder<'a>(
    n: N<'a>,
    layout_tree: N<'a>,
    master_tree: N<'a>,
    master_styles: N<'a>,
    none: N<'a>,
) -> ([N<'a>; 3], N<'a>) {
    let placeholder = ph(n);
    let mut chain = [n, none, none];
    let mut kind = placeholder.a("type");
    if placeholder.is_element() {
        if layout_tree.is_element() {
            for l in layout_tree.children().filter(Node::is_element) {
                let p = ph(l);
                if !p.is_element() {
                    continue;
                }
                if !placeholder.a("idx").is_empty() && p.a("idx") == placeholder.a("idx") {
                    chain[1] = l;
                    break;
                }
                if !kind.is_empty() && p.a("type") == kind && !chain[1].is_element() {
                    chain[1] = l;
                }
            }
        }
        if kind.is_empty() {
            kind = ph(chain[1]).a("type");
        }
        if kind == "ctrTitle" {
            kind = "title";
        }
        if matches!(
            kind,
            "" | "obj" | "subTitle" | "pic" | "tbl" | "chart" | "media" | "dgm"
        ) {
            kind = "body";
        }
        if master_tree.is_element() {
            for m in master_tree.children().filter(Node::is_element) {
                if ph(m).a("type") == kind {
                    chain[2] = m;
                    break;
                }
            }
        }
    }
    let tx_style = master_styles.child(match kind {
        "title" => "titleStyle",
        "body" => "bodyStyle",
        _ => "otherStyle",
    });
    (chain, tx_style)
}

fn para_props<'a>(p: N<'a>, bodies: [N<'a>; 3], tx_style: N<'a>) -> Vec<N<'a>> {
    let pp = p.child("pPr");
    let level = (pp.num("lvl", 0.) as usize).min(8);
    let key = format!("lvl{}pPr", level + 1);
    let mut props = vec![pp];
    for (idx, b) in bodies.iter().enumerate() {
        let list = b.child("lstStyle");
        props.push(list.child(&key));
        props.push(list.child("defPPr"));
        if idx > 0
            && let Some(example) = b
                .children()
                .filter(|n| n.tag() == "p")
                .take(32)
                .map(|n| n.child("pPr"))
                .find(|n| (n.num("lvl", 0.) as usize).min(8) == level)
        {
            props.push(example);
        }
    }
    props.extend([tx_style.child(&key), tx_style.child("defPPr")]);
    props
}

fn resolved_bullet(props: &[N]) -> bool {
    for n in props {
        if !n.is_element() {
            continue;
        }
        if n.child("buNone").is_element() {
            return false;
        }
        if n.child("buChar").is_element() || n.child("buAutoNum").is_element() {
            return true;
        }
    }
    false
}

fn paragraphs(theme: &Theme, body: N, layout: N, master: N, tx_style: N) -> Vec<TextParagraph> {
    let bodies = [body, layout, master];
    body.children()
        .filter(|p| p.tag() == "p")
        .map(|p| {
            let props = para_props(p, bodies, tx_style);
            let defaults: Vec<_> = props.iter().map(|n| n.child("defRPr")).collect();
            let rtl = matches!(attr(&props, "rtl"), "1" | "true");
            TextParagraph {
                rtl,
                bullet: resolved_bullet(&props),
                align: match attr(&props, "algn") {
                    "ctr" => TextAlign::Center,
                    "r" => TextAlign::Right,
                    "just" => TextAlign::Justify,
                    "" if rtl => TextAlign::Right,
                    _ => TextAlign::Left,
                },
                runs: p
                    .children()
                    .filter(|r| matches!(r.tag(), "r" | "fld" | "br"))
                    .map(|r| {
                        let mut pr = Vec::with_capacity(1 + defaults.len());
                        pr.push(r.child("rPr"));
                        pr.extend_from_slice(&defaults);
                        let cs = first(&pr, "cs").a("typeface");
                        let latin = first(&pr, "latin").a("typeface");
                        let complex = rtl
                            || r.child("t")
                                .text()
                                .unwrap_or_default()
                                .chars()
                                .any(|c| ('\u{600}'..='\u{8ff}').contains(&c));
                        let family = if complex && !cs.is_empty() { cs } else { latin };
                        TextRun {
                            font: if family.eq_ignore_ascii_case("Alexandria") {
                                TextFont::Alexandria
                            } else if family.eq_ignore_ascii_case("Noto Naskh Arabic") {
                                TextFont::Naskh
                            } else {
                                TextFont::Inherited
                            },
                            text: if r.tag() == "br" {
                                "\n"
                            } else {
                                r.child("t").text().unwrap_or_default()
                            }
                            .to_owned(),
                            bold: matches!(attr(&pr, "b"), "1" | "true"),
                            italic: matches!(attr(&pr, "i"), "1" | "true"),
                            underline: attr(&pr, "u") == "sng",
                            font_size: (number(attr(&pr, "sz"), 1800.) / 100.).clamp(4., 400.),
                            color: pr
                                .into_iter()
                                .find_map(|n| paint_of(theme, n))
                                .unwrap_or([0, 0, 0, 255]),
                        }
                    })
                    .collect(),
            }
        })
        .collect()
}

fn table(theme: &Theme, tbl: N) -> ElementKind {
    ElementKind::Table {
        rtl: tbl.child("tblPr").yes("rtl"),
        col_widths: tbl
            .child("tblGrid")
            .children()
            .filter(|n| n.tag() == "gridCol")
            .map(|c| c.px("w"))
            .collect(),
        rows: tbl
            .children()
            .filter(|n| n.tag() == "tr")
            .map(|row| TableRow {
                height: row.px("h"),
                cells: row
                    .children()
                    .filter(|n| n.tag() == "tc")
                    .map(|cell| TableCell {
                        fill: paint_of(theme, cell.child("tcPr")),
                        paragraphs: paragraphs(
                            theme,
                            cell.child("txBody"),
                            cell.document().root(),
                            cell.document().root(),
                            cell.document().root(),
                        ),
                    })
                    .collect(),
            })
            .collect(),
    }
}

impl PptxSource {
    /// Only representational gaps return Ok(None). Invalid parts and exhausted
    /// budgets remain errors, even when the slide also needs rasterization.
    pub(crate) fn editable(
        &self,
        index: usize,
        remaining: &mut usize,
        remaining_text: &mut usize,
    ) -> Result<Option<EditableSlide>> {
        let path = self.slides[index].as_deref().context("missing slide")?;
        let mut pictures = paint::Pictures::default();
        let mut budget = Budget::for_slide(&mut pictures);
        let doc = xml(&self.parts, path, &mut budget)?;
        let rel = Relations::load(&self.parts, path, &mut budget, &mut vec![], &doc)?;
        let root = doc.root_element();
        let body = root.child("cSld");
        let layout_path = rel.path("slideLayout");
        let layout = xml(&self.parts, layout_path, &mut budget)?;
        let lr = Relations::load(&self.parts, layout_path, &mut budget, &mut vec![], &layout)?;
        let master = xml(&self.parts, lr.path("slideMaster"), &mut budget)?;
        let mr = Relations::load(
            &self.parts,
            lr.path("slideMaster"),
            &mut budget,
            &mut vec![],
            &master,
        )?;
        let theme_doc = xml(&self.parts, mr.path("theme"), &mut budget)?;
        let mut theme = Theme::new(theme_doc.root_element());
        apply_color_maps(
            &mut theme,
            [master.root_element(), layout.root_element(), root],
        );
        let theme = &theme;
        let tree = body.child("spTree");
        ensure!(tree.is_element(), "missing slide artwork");
        let layout_tree = layout.root_element().child("cSld").child("spTree");
        let master_tree = master.root_element().child("cSld").child("spTree");
        let master_styles = master.root_element().child("txStyles");
        let none = doc.root();
        let mut count = 0usize;
        let mut slide_text_bytes = 0usize;
        let mut slide_glyphs = 0usize;
        let check_tx_body = |tx: N,
                             layout_tx: N,
                             master_tx: N,
                             tx_style: N,
                             text_bytes: &mut usize,
                             glyphs: &mut usize|
         -> Result<()> {
            if !tx.is_element() {
                return Ok(());
            }
            let bodies = [tx, layout_tx, master_tx];
            let mut p_count = 0usize;
            let mut box_runs = 0usize;
            for p in tx.children().filter(|c| c.tag() == "p") {
                p_count += 1;
                ensure!(p_count <= MAX_PARAGRAPHS_PER_BOX, "paragraph limit");
                let props = para_props(p, bodies, tx_style);
                if resolved_bullet(&props) {
                    *glyphs = glyphs.saturating_add(1);
                    ensure!(*glyphs <= MAX_SLIDE_GLYPHS, "slide glyph budget exceeded");
                }
                let mut r_count = 0usize;
                for r in p
                    .children()
                    .filter(|c| matches!(c.tag(), "r" | "fld" | "br"))
                {
                    r_count += 1;
                    box_runs += 1;
                    ensure!(r_count <= MAX_RUNS_PER_PARAGRAPH, "run limit");
                    ensure!(box_runs <= MAX_RUNS_PER_BOX, "box run limit");
                    let t = if r.tag() == "br" {
                        "\n"
                    } else {
                        r.child("t").text().unwrap_or_default()
                    };
                    *text_bytes = text_bytes.saturating_add(t.len());
                    *glyphs = glyphs.saturating_add(t.chars().count());
                    ensure!(
                        *text_bytes <= MAX_SLIDE_BODY_TEXT_BYTES,
                        "slide text budget exceeded"
                    );
                    ensure!(*glyphs <= MAX_SLIDE_GLYPHS, "slide glyph budget exceeded");
                }
            }
            Ok(())
        };
        for n in tree.descendants().filter(Node::is_element) {
            if matches!(n.tag(), "sp" | "pic" | "graphicFrame" | "cxnSp") {
                count += 1;
                ensure!(count <= MAX_ELEMENTS_PER_SLIDE, "element limit");
            }
            if n.tag() == "pic" {
                let alt_len = n.find("cNvPr").a("descr").len();
                ensure!(alt_len <= MAX_ALT_TEXT_BYTES, "image alt text too long");
                slide_text_bytes = slide_text_bytes.saturating_add(alt_len);
                ensure!(
                    slide_text_bytes <= MAX_SLIDE_BODY_TEXT_BYTES,
                    "slide text budget exceeded"
                );
            }
            if n.tag() == "sp" {
                let (chain, tx_style) =
                    resolve_placeholder(n, layout_tree, master_tree, master_styles, none);
                check_tx_body(
                    n.child("txBody"),
                    chain[1].child("txBody"),
                    chain[2].child("txBody"),
                    tx_style,
                    &mut slide_text_bytes,
                    &mut slide_glyphs,
                )?;
            }
            if n.tag() == "tbl" {
                let col_widths: Vec<f32> = n
                    .child("tblGrid")
                    .children()
                    .filter(|c| c.tag() == "gridCol")
                    .map(|c| c.px("w"))
                    .collect();
                ensure!(
                    !col_widths.is_empty() && col_widths.len() <= 64,
                    "invalid table column count"
                );
                for &cw in &col_widths {
                    ensure!(cw.is_finite() && cw > 0.0, "invalid table column width");
                }
                let mut row_count = 0usize;
                for row in n.children().filter(|c| c.tag() == "tr") {
                    row_count += 1;
                    ensure!(row_count <= 256, "invalid table row count");
                    let rh = row.px("h");
                    ensure!(rh.is_finite() && rh > 0.0, "invalid table row height");
                    let mut cell_count = 0usize;
                    for cell in row.children().filter(|c| c.tag() == "tc") {
                        cell_count += 1;
                        check_tx_body(
                            cell.child("txBody"),
                            none,
                            none,
                            none,
                            &mut slide_text_bytes,
                            &mut slide_glyphs,
                        )?;
                    }
                    ensure!(
                        cell_count == col_widths.len(),
                        "table row cell count mismatch"
                    );
                }
            }
            if n.tag() == "blip" && !n.a("embed").is_empty() && !rel.external.contains(n.a("embed"))
            {
                let key = rel.ids.get(n.a("embed")).context("missing picture")?;
                let bytes = self.parts.get(key).context("missing media")?;
                ensure!(bytes.len() <= MAX_IMAGE_BYTES, "image limit");
                *remaining = remaining.checked_sub(bytes.len()).context("media limit")?;
            }
        }
        *remaining_text = remaining_text
            .checked_sub(slide_text_bytes)
            .context("deck text budget exceeded")?;
        let mut bg = body.child("bg");
        for layer in [layout.root_element(), master.root_element()] {
            let source = layer.child("cSld");
            if !bg.is_element() {
                bg = source.child("bg");
            }
            // The shared XML reader represents a missing part with <empty/>.
            // A missing child is the document root, whose children include that
            // sentinel. Only iterate actual drawing trees.
            let layer_tree = source.child("spTree");
            if !layer_tree.is_element() {
                continue;
            }
            for n in layer_tree.children().filter(Node::is_element) {
                if matches!(n.tag(), "nvGrpSpPr" | "grpSpPr" | "extLst") {
                    continue;
                }
                if !ph(n).is_element() {
                    return Ok(None);
                }
            }
        }
        let unsupported_tree = |node: N| {
            node.is_element()
                && node
                    .descendants()
                    .filter(Node::is_element)
                    .any(|n| unsupported(n, theme))
        };
        let has_inherited_styling = |base: N| {
            base.is_element()
                && (base.child("style").is_element()
                    || (base.child("spPr").is_element()
                        && base
                            .child("spPr")
                            .children()
                            .any(|c| c.is_element() && c.tag() != "xfrm"))
                    || unsupported_tree(base))
        };
        if unsupported_tree(tree) || unsupported_tree(bg) {
            return Ok(None);
        }
        // Only the self-contained fade can be carried across shape edits
        // without copying timing, media or relationship IDs.
        let transition = root.child("transition");
        let fade = transition.child("fade");
        let mut slide = EditableSlide {
            fade: transition.is_element()
                && transition.attributes().len() == 0
                && transition.children().filter(Node::is_element).count() == 1
                && fade.is_element()
                && fade.attributes().len() == 0
                && !fade.children().any(|n| n.is_element()),
            id: 0,
            hidden: matches!(root.a("show"), "0" | "false"),
            notes: String::new(),
            background: if bg.is_element() {
                let Some(color) = paint_of(theme, bg.child("bgPr")) else {
                    return Ok(None);
                };
                color
            } else {
                [255; 4]
            },
            elements: vec![],
        };
        for n in tree.children().filter(Node::is_element) {
            if matches!(n.tag(), "nvGrpSpPr" | "grpSpPr" | "extLst") {
                continue;
            }
            if !matches!(n.tag(), "sp" | "pic" | "graphicFrame") {
                return Ok(None);
            }
            // Resolve the complete slide -> layout -> master placeholder chain,
            // matching the viewer's idx and type-based inheritance rules.
            let (chain, tx_style) =
                resolve_placeholder(n, layout_tree, master_tree, master_styles, none);
            let pr = n.child("spPr");
            let xf = if n.tag() == "graphicFrame" {
                n.child("xfrm")
            } else {
                first(
                    &[pr, chain[1].child("spPr"), chain[2].child("spPr")],
                    "xfrm",
                )
            };
            let o = xf.child("off");
            let e = xf.child("ext");
            if !xf.is_element() {
                return Ok(None);
            }
            let (w, h) = (e.px("cx"), e.px("cy"));
            let is_line =
                n.tag() == "cxnSp" || (n.tag() == "sp" && pr.child("prstGeom").a("prst") == "line");
            if is_line && ((w == 0. && h > 0.) || (h == 0. && w > 0.)) {
                // Axis-aligned horizontal/vertical line shapes are valid in the viewer
                // even though DeckSession requires strictly positive box dimensions.
                return Ok(None);
            }
            ensure!(
                w.is_finite() && h.is_finite() && w > 0. && h > 0.,
                "missing bounds"
            );
            let kind = match n.tag() {
                "sp" => {
                    if n.child("style").is_element()
                        || has_inherited_styling(chain[1])
                        || has_inherited_styling(chain[2])
                    {
                        return Ok(None);
                    }
                    let line = pr.child("ln");
                    let fill = paint_of(theme, pr);
                    let stroke = theme.line(line).map(|s| (s.color, s.width));
                    let shape = match pr.child("prstGeom").a("prst") {
                        "" if n.child("txBody").is_element() => ShapeKind::TextBox,
                        "rect" if fill.is_none() && stroke.is_none() => ShapeKind::TextBox,
                        "rect" => ShapeKind::Rect,
                        "ellipse" => ShapeKind::Ellipse,
                        "roundRect" => ShapeKind::RoundRect,
                        "diamond" => ShapeKind::Diamond,
                        "line" => ShapeKind::Line,
                        "rightArrow" => ShapeKind::Arrow,
                        _ => return Ok(None),
                    };
                    ElementKind::Shape {
                        shape,
                        fill,
                        stroke,
                        paragraphs: paragraphs(
                            theme,
                            n.child("txBody"),
                            chain[1].child("txBody"),
                            chain[2].child("txBody"),
                            tx_style,
                        ),
                    }
                }
                "graphicFrame" if n.find("tbl").is_element() => table(theme, n.find("tbl")),
                "pic" => {
                    if has_inherited_styling(chain[1]) || has_inherited_styling(chain[2]) {
                        return Ok(None);
                    }
                    let id = n.child("blipFill").child("blip").a("embed");
                    if rel.external.contains(id) {
                        return Ok(None);
                    }
                    let key = rel.ids.get(id).context("missing picture")?;
                    let bytes = self.parts.get(key).context("missing media")?;
                    if !bytes.starts_with(b"\x89PNG") && !bytes.starts_with(&[255, 216]) {
                        return Ok(None);
                    }
                    ElementKind::Image {
                        format: if bytes.starts_with(b"\x89PNG") {
                            ImageFormat::Png
                        } else {
                            ImageFormat::Jpeg
                        },
                        bytes: bytes.as_slice().into(),
                        alt: n.find("cNvPr").a("descr").into(),
                    }
                }
                _ => return Ok(None),
            };
            slide.elements.push(SlideElement {
                id: 0,
                bounds: Box2::new(o.px("x"), o.px("y"), e.px("cx"), e.px("cy")),
                rotation_deg: xf.num("rot", 0.) / 60000.,
                kind,
            });
        }
        Ok(Some(slide))
    }
}
