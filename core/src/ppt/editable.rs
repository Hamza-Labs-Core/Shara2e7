// SPDX-License-Identifier: MPL-2.0
//! Convert supported DrawingML objects and layout placeholders for authoring.
//! Use the viewer raster for artwork that cannot be expressed by DeckSession.
use super::*;
use crate::edit::{
    EditableSlide, ElementKind, ImageFormat, MAX_DECK_MEDIA_BYTES, MAX_ELEMENTS_PER_SLIDE,
    ShapeKind, SlideElement, TableCell, TableRow, TextAlign, TextParagraph, TextRun,
};

fn paint_of(node: N) -> Option<[u8; 4]> {
    let rgb = node.child("solidFill").child("srgbClr");
    let mut color = paint::hex(rgb.a("val"))?;
    color[3] = (rgb.child("alpha").num("val", 100000.) * 255. / 100000.).round() as u8;
    Some(color)
}

fn paragraphs(body: N, layout: N) -> Vec<TextParagraph> {
    let local = body.child("lstStyle").child("lvl1pPr");
    let inherited = layout.child("lstStyle").child("lvl1pPr");
    body.children()
        .filter(|p| p.tag() == "p")
        .map(|p| {
            let props = [p.child("pPr"), local, inherited];
            let defaults = props.map(|n| n.child("defRPr"));
            let rtl = matches!(attr(&props, "rtl"), "1" | "true");
            TextParagraph {
                rtl,
                bullet: props[0].child("buChar").is_element()
                    || props[0].child("buAutoNum").is_element(),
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
                        let pr = [r.child("rPr"), defaults[0], defaults[1], defaults[2]];
                        TextRun {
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
                            color: pr.into_iter().find_map(paint_of).unwrap_or([0, 0, 0, 255]),
                        }
                    })
                    .collect(),
            }
        })
        .collect()
}

fn table(tbl: N) -> ElementKind {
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
                        fill: paint_of(cell.child("tcPr")),
                        paragraphs: paragraphs(cell.child("txBody"), cell.document().root()),
                    })
                    .collect(),
            })
            .collect(),
    }
}

impl PptxSource {
    pub(crate) fn editable(&self, index: usize) -> Result<EditableSlide> {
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
        let mut placeholders = HashMap::new();
        let mut bg = body.child("bg");
        for layer in [layout.root_element(), master.root_element()] {
            let source = layer.child("cSld");
            if !bg.is_element() {
                bg = source.child("bg");
            }
            // The shared XML reader represents a missing part with <empty/>.
            // A missing child is the document root, whose children include that
            // sentinel. Only iterate actual drawing trees.
            let tree = source.child("spTree");
            if !tree.is_element() {
                continue;
            }
            for n in tree.children().filter(Node::is_element) {
                if matches!(n.tag(), "nvGrpSpPr" | "grpSpPr" | "extLst") {
                    continue;
                }
                let placeholder = ph(n);
                ensure!(placeholder.is_element(), "master artwork");
                placeholders.entry(placeholder.a("idx")).or_insert(n);
            }
        }
        ensure!(
            !body.descendants().any(|n| matches!(
                n.tag(),
                "custGeom"
                    | "gradFill"
                    | "pattFill"
                    | "srcRect"
                    | "tile"
                    | "oleObj"
                    | "chart"
                    | "videoFile"
                    | "audioFile"
                    | "effectDag"
                    | "hlinkClick"
            ) || n.yes("hMerge")
                || n.yes("vMerge")
                || n.yes("flipH")
                || n.yes("flipV")
                || n.yes("hidden")
                || n.num("gridSpan", 1.) > 1.
                || n.num("rowSpan", 1.) > 1.),
            "unsupported artwork"
        );
        let mut slide = EditableSlide {
            id: 0,
            hidden: matches!(root.a("show"), "0" | "false"),
            notes: String::new(),
            background: if bg.is_element() {
                paint_of(bg.child("bgPr")).context("unsupported background")?
            } else {
                [255; 4]
            },
            elements: vec![],
        };
        let mut remaining = MAX_DECK_MEDIA_BYTES;
        let tree = body.child("spTree");
        ensure!(tree.is_element(), "missing slide artwork");
        for n in tree.children().filter(Node::is_element) {
            if matches!(n.tag(), "nvGrpSpPr" | "grpSpPr" | "extLst") {
                continue;
            }
            let placeholder = ph(n);
            let base = if placeholder.is_element() {
                placeholders.get(placeholder.a("idx")).copied()
            } else {
                None
            }
            .unwrap_or(doc.root());
            let pr = n.child("spPr");
            let xf = if n.tag() == "graphicFrame" {
                n.child("xfrm")
            } else {
                first(&[pr, base.child("spPr")], "xfrm")
            };
            let o = xf.child("off");
            let e = xf.child("ext");
            ensure!(e.px("cx") > 0. && e.px("cy") > 0., "missing bounds");
            let kind = match n.tag() {
                "sp" => {
                    ensure!(
                        !pr.child("blipFill").is_element()
                            && !n.child("style").is_element()
                            && !pr.find("schemeClr").is_element(),
                        "unsupported shape style"
                    );
                    let line = pr.child("ln");
                    let fill = paint_of(pr);
                    let stroke = paint_of(line).map(|c| (c, line.px("w")));
                    let shape = match pr.child("prstGeom").a("prst") {
                        "" if n.child("txBody").is_element() => ShapeKind::TextBox,
                        "rect" if fill.is_none() && stroke.is_none() => ShapeKind::TextBox,
                        "rect" => ShapeKind::Rect,
                        "ellipse" => ShapeKind::Ellipse,
                        "roundRect" => ShapeKind::RoundRect,
                        "diamond" => ShapeKind::Diamond,
                        "line" => ShapeKind::Line,
                        "rightArrow" => ShapeKind::Arrow,
                        _ => anyhow::bail!("unsupported preset"),
                    };
                    ElementKind::Shape {
                        shape,
                        fill,
                        stroke,
                        paragraphs: paragraphs(n.child("txBody"), base.child("txBody")),
                    }
                }
                "graphicFrame" if n.find("tbl").is_element() => table(n.find("tbl")),
                "pic" => {
                    let id = n.child("blipFill").child("blip").a("embed");
                    ensure!(!rel.external.contains(id), "external picture");
                    let key = rel.ids.get(id).context("missing picture")?;
                    let bytes = self.parts.get(key).context("missing media")?;
                    remaining = remaining.checked_sub(bytes.len()).context("media limit")?;
                    ensure!(
                        bytes.starts_with(b"\x89PNG") || bytes.starts_with(&[255, 216]),
                        "unsupported media"
                    );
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
                _ => anyhow::bail!("unsupported drawing"),
            };
            ensure!(
                slide.elements.len() < MAX_ELEMENTS_PER_SLIDE,
                "element limit"
            );
            slide.elements.push(SlideElement {
                id: 0,
                bounds: Box2::new(o.px("x"), o.px("y"), e.px("cx"), e.px("cy")),
                rotation_deg: xf.num("rot", 0.) / 60000.,
                kind,
            });
        }
        Ok(slide)
    }
}
