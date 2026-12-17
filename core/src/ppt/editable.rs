// SPDX-License-Identifier: MPL-2.0
//! Recover the author's objects for the writer's DrawingML subset. A mismatch
//! uses the bounded viewer raster instead of silently dropping unfamiliar XML.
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

fn paragraphs(body: N) -> Vec<TextParagraph> {
    body.children()
        .filter(|p| p.tag() == "p")
        .map(|p| {
            let props = p.child("pPr");
            TextParagraph {
                rtl: props.yes("rtl"),
                bullet: props.child("buChar").is_element(),
                align: match props.a("algn") {
                    "ctr" => TextAlign::Center,
                    "r" => TextAlign::Right,
                    "just" => TextAlign::Justify,
                    _ => TextAlign::Left,
                },
                runs: p
                    .children()
                    .filter(|r| r.tag() == "r")
                    .map(|r| {
                        let pr = r.child("rPr");
                        TextRun {
                            text: r.child("t").text().unwrap_or_default().to_owned(),
                            bold: pr.yes("b"),
                            italic: pr.yes("i"),
                            underline: pr.a("u") == "sng",
                            font_size: pr.num("sz", 1800.) / 100.,
                            color: paint_of(pr).unwrap_or([0, 0, 0, 255]),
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
                        paragraphs: paragraphs(cell.child("txBody")),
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
        let mut slide = EditableSlide {
            id: 0,
            hidden: matches!(root.a("show"), "0" | "false"),
            notes: String::new(),
            background: paint_of(body.child("bg").child("bgPr"))
                .context("unsupported background")?,
            elements: vec![],
        };
        let mut images = vec![];
        let mut remaining = MAX_DECK_MEDIA_BYTES;
        for n in body.child("spTree").children().filter(Node::is_element) {
            let pr = n.child("spPr");
            let xf = if n.tag() == "graphicFrame" {
                n.child("xfrm")
            } else {
                pr.child("xfrm")
            };
            let o = xf.child("off");
            let e = xf.child("ext");
            let kind = match n.tag() {
                "nvGrpSpPr" | "grpSpPr" => continue,
                "sp" => {
                    let line = pr.child("ln");
                    let fill = paint_of(pr);
                    let stroke = paint_of(line).map(|c| (c, line.px("w")));
                    let shape = match pr.child("prstGeom").a("prst") {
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
                        paragraphs: paragraphs(n.child("txBody")),
                    }
                }
                "graphicFrame" => table(n.find("tbl")),
                "pic" => {
                    let id = n.child("blipFill").child("blip").a("embed");
                    ensure!(!rel.external.contains(id), "external picture");
                    let key = rel.ids.get(id).context("missing picture")?;
                    let bytes = self.parts.get(key).context("missing media")?;
                    remaining = remaining.checked_sub(bytes.len()).context("media limit")?;
                    images.push((slide.elements.len(), id.to_owned()));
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
        ensure!(
            crate::write::build_slide_xml(&slide, &images)? == doc.input_text(),
            "non-native slide"
        );
        Ok(slide)
    }
}
