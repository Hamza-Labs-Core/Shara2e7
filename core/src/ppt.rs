use super::*;
use nosos_text::Font;
use paint::{Theme, picture, shape};

#[derive(Default)]
struct Relations {
    ids: HashMap<String, String>,
    kinds: HashMap<String, String>,
    external: std::collections::HashSet<String>,
}
impl Relations {
    fn load(parts: &Parts, path: &str, b: &mut Budget, deck: &mut Deck) -> Result<Self> {
        let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
        let doc = xml(parts, &format!("{dir}/_rels/{file}.rels"), b)?;
        let mut rel = Self::default();
        for r in doc
            .root_element()
            .children()
            .filter(|n| n.tag() == "Relationship")
        {
            let target = r.a("Target");
            let kind = r.a("Type").rsplit('/').next().unwrap_or("");
            ensure!(target.len() <= 2048, "relationship length");
            let normalized = resolve(path, target);
            let value = if r.a("TargetMode") == "External" || normalized.is_none() {
                rel.external.insert(r.a("Id").into());
                deck.external.push(target.into());
                target.to_string()
            } else {
                let key = normalized.unwrap_or_default();
                rel.kinds.insert(kind.into(), key.clone());
                key
            };
            rel.ids.insert(r.a("Id").into(), value);
        }
        Ok(rel)
    }
    fn path(&self, kind: &str) -> &str {
        self.kinds.get(kind).map_or("", String::as_str)
    }
}
pub fn read(parts: &Parts, b: &mut Budget) -> Result<Deck> {
    let mut deck = Deck::default();
    let path = "ppt/presentation.xml";
    let doc = xml(parts, path, b)?;
    let root = doc.root_element();
    let rel = Relations::load(parts, path, b, &mut deck)?;
    let size = root.child("sldSz");
    for id in root
        .child("sldIdLst")
        .children()
        .filter(|n| n.tag() == "sldId")
    {
        ensure!(deck.slides.len() < 512, "slide limit");
        let rid = id
            .attributes()
            .find(|a| a.name() == "id" && a.namespace().is_some())
            .map_or(id.a("id"), |a| a.value());
        let path = rel.ids.get(rid).context("missing slide relationship")?;
        ensure!(!rel.external.contains(rid), "external slide");
        let slide = xml(parts, path, b)?;
        let sr = Relations::load(parts, path, b, &mut deck)?;
        let layout = xml(parts, sr.path("slideLayout"), b)?;
        let lr = Relations::load(parts, sr.path("slideLayout"), b, &mut deck)?;
        let master = xml(parts, lr.path("slideMaster"), b)?;
        let mr = Relations::load(parts, lr.path("slideMaster"), b, &mut deck)?;
        let theme = xml(parts, mr.path("theme"), b)?;
        let mut theme = Theme::new(theme.root_element());
        let layers = [
            master.root_element(),
            layout.root_element(),
            slide.root_element(),
        ];
        ensure!(layers[2].tag() == "sld", "invalid slide");
        let mut s = Slide::new(
            size.px("cx"),
            size.px("cy"),
            matches!(layers[2].a("show"), "0" | "false"),
        )?;
        let notes = xml(parts, sr.path("notesSlide"), b)?;
        s.notes = notes
            .descendants()
            .filter(|n| n.tag() == "sp" && matches!(n.find("ph").a("type"), "" | "body"))
            .flat_map(|n| {
                n.child("txBody")
                    .children()
                    .filter(|p| p.tag() == "p")
                    .map(content)
            })
            .collect::<Vec<_>>()
            .join("\n");
        for layer in layers {
            for map in [layer.child("clrMap"), layer.find("overrideClrMapping")] {
                for a in map.attributes() {
                    theme.map.insert(a.name().into(), a.value().into());
                }
            }
        }
        let trees = layers.map(|n| n.child("cSld").child("spTree"));
        let rels = [&mr, &lr, &sr];
        for i in (0..3).rev() {
            let bg = layers[i].child("cSld").child("bg");
            if bg.is_element() {
                let frame = s.canvas();
                let pr = bg.child("bgPr");
                let fill = theme
                    .fill(pr, frame)
                    .or_else(|| theme.color(bg.child("bgRef")).map(Fill::Solid))
                    .or_else(|| bitmap(pr.child("blipFill"), rels[i], parts, b));
                shape(&mut s.page.items, frame, "rect", fill, None, None)?;
                break;
            }
        }
        for i in 0..3 {
            if i == 0
                && layers[1..]
                    .iter()
                    .any(|n| matches!(n.a("showMasterSp"), "0" | "false"))
            {
                continue;
            }
            let ctx = ContextP {
                parts,
                theme: &theme,
                rels: rels[i],
                trees,
                styles: layers[0].child("txStyles"),
            };
            ctx.walk(trees[i], &mut s, i < 2, 0, b)?;
        }
        deck.slides.push(s);
    }
    Ok(deck)
}
fn bitmap(n: N, rels: &Relations, parts: &Parts, b: &mut Budget) -> Option<Fill> {
    let id = n.child("blip").a("embed");
    if id.is_empty() || rels.external.contains(id) {
        return None;
    }
    let key = rels.ids.get(id)?;
    let crop = n.child("srcRect");
    picture(
        parts.get(key)?,
        ["l", "t", "r", "b"].map(|k| crop.num(k, 0.) / 100000.),
        n.child("tile").is_element(),
        b,
    )
    .ok()
}
struct ContextP<'a> {
    parts: &'a Parts,
    theme: &'a Theme,
    rels: &'a Relations,
    trees: [N<'a>; 3],
    styles: N<'a>,
}
fn ph(n: N) -> N {
    n.children()
        .find(|x| x.tag().starts_with("nv"))
        .map(|x| x.find("ph"))
        .unwrap_or(n.document().root())
}
fn first<'a>(nodes: &[N<'a>], name: &str) -> N<'a> {
    nodes
        .iter()
        .map(|n| n.child(name))
        .find(Node::is_element)
        .unwrap_or(nodes[0].document().root())
}
fn attr<'a>(nodes: &[N<'a>], name: &str) -> &'a str {
    nodes
        .iter()
        .map(|n| n.a(name))
        .find(|v| !v.is_empty())
        .unwrap_or("")
}
impl ContextP<'_> {
    fn walk(
        &self,
        tree: N,
        s: &mut Slide,
        background: bool,
        depth: usize,
        budget: &mut Budget,
    ) -> Result<()> {
        ensure!(depth <= 10, "group nesting");
        for n in tree
            .children()
            .filter(|n| matches!(n.tag(), "sp" | "pic" | "cxnSp" | "graphicFrame" | "grpSp"))
        {
            budget.spend(2048)?;
            let placeholder = ph(n);
            let none = n.document().root();
            if background && placeholder.is_element()
                || n.find("oleObj").is_element()
                || n.find("cNvPr").yes("hidden")
            {
                continue;
            }
            let mut chain = [n, none, none];
            let mut kind = placeholder.a("type");
            if placeholder.is_element() {
                for l in self.trees[1].children().filter(Node::is_element) {
                    budget.spend(64)?;
                    let p = ph(l);
                    if p.is_element() && p.num("idx", 0.) == placeholder.num("idx", 0.) {
                        chain[1] = l;
                        break;
                    }
                }
                if kind.is_empty() {
                    kind = ph(chain[1]).a("type")
                }
                if kind == "ctrTitle" {
                    kind = "title"
                }
                if kind.is_empty() || kind == "obj" {
                    kind = "body"
                }
                for m in self.trees[0].children().filter(Node::is_element) {
                    budget.spend(64)?;
                    if ph(m).a("type") == kind {
                        chain[2] = m;
                        break;
                    }
                }
            }
            let props = chain.map(|c| {
                c.child(if c.tag() == "grpSp" {
                    "grpSpPr"
                } else {
                    "spPr"
                })
            });
            let xf = if n.tag() == "graphicFrame" {
                n.child("xfrm")
            } else {
                first(&props, "xfrm")
            };
            let o = xf.child("off");
            let e = xf.child("ext");
            let b = Box2::new(o.px("x"), o.px("y"), e.px("cx"), e.px("cy"));
            let start = s.page.items.len();
            let link_start = s.page.links.len();
            let (cx, cy) = b.center();
            let mut tr = Transform::from_rotate_at(xf.num("rot", 0.) / 60000., cx, cy);
            if xf.yes("flipH") || xf.yes("flipV") {
                tr = tr
                    .pre_translate(cx, cy)
                    .pre_scale(
                        if xf.yes("flipH") { -1. } else { 1. },
                        if xf.yes("flipV") { -1. } else { 1. },
                    )
                    .pre_translate(-cx, -cy)
            }
            if n.tag() == "grpSp" {
                let co = xf.child("chOff");
                let ce = xf.child("chExt");
                let scale = |v: f32, c: f32| if c > 0. && v > 0. { v / c } else { 1. };
                tr = tr
                    .pre_translate(b.x, b.y)
                    .pre_scale(scale(b.w, ce.px("cx")), scale(b.h, ce.px("cy")))
                    .pre_translate(-co.px("x"), -co.px("y"));
                self.walk(n, s, background, depth + 1, budget)?;
            } else {
                if n.tag() == "cxnSp" || props[0].child("prstGeom").a("prst") == "line" {
                    let stroke = self.theme.line(props[0].child("ln")).unwrap_or_default();
                    s.page.items.push(Item::Connector {
                        points: vec![(b.x, b.y), (b.x + b.w, b.y + b.h)],
                        stroke,
                    });
                } else if b.w <= 0. || b.h <= 0. {
                    continue;
                } else {
                    for link in n.descendants().filter(|v| v.tag() == "hlinkClick") {
                        if let Some(url) = self.rels.ids.get(link.a("id")) {
                            budget.spend(url.len())?;
                            s.page.links.push((b, url.clone()))
                        }
                    }
                    let tbl = n.find("tbl");
                    let media = ["videoFile", "audioFile", "media", "chart", "relIds"]
                        .into_iter()
                        .find(|k| n.find(k).is_element());
                    if tbl.is_element() {
                        self.table(tbl, b, s, budget)?
                    } else if let Some(reference) = media {
                        s.page.items.push(Item::Placeholder {
                            bounds: b,
                            reference: reference.into(),
                        })
                    } else {
                        let bf = first(&[n, props[0]], "blipFill");
                        let geom = first(&props, "custGeom");
                        let geom = if geom.is_element() {
                            geom
                        } else {
                            first(&props, "prstGeom")
                        };
                        let fill = if bf.is_element() {
                            bitmap(bf, self.rels, self.parts, budget)
                        } else if props[0].child("noFill").is_element() {
                            None
                        } else {
                            props
                                .iter()
                                .find_map(|p| self.theme.fill(*p, b))
                                .or_else(|| {
                                    self.theme
                                        .color(n.child("style").child("fillRef"))
                                        .map(Fill::Solid)
                                })
                        };
                        let stroke = self.theme.line(first(&props, "ln"));
                        if bf.is_element() && fill.is_none() {
                            let blip = bf.child("blip");
                            let id = if blip.a("link").is_empty() {
                                blip.a("embed")
                            } else {
                                blip.a("link")
                            };
                            s.page.items.push(Item::Placeholder {
                                bounds: b,
                                reference: self
                                    .rels
                                    .ids
                                    .get(id)
                                    .cloned()
                                    .unwrap_or_else(|| "picture".into()),
                            })
                        } else if fill.is_some() || stroke.is_some() {
                            shape(
                                &mut s.page.items,
                                b,
                                geom.a("prst"),
                                fill,
                                stroke,
                                Some(geom),
                            )?
                        }
                        let style = self.styles.child(match kind {
                            "title" => "titleStyle",
                            "body" => "bodyStyle",
                            _ => "otherStyle",
                        });
                        self.text(chain.map(|c| c.child("txBody")), style, b, s, budget)?;
                    }
                }
            }
            if !tr.is_identity() {
                ensure!(
                    tr.is_valid() && tr.sx.abs() < 1000. && tr.sy.abs() < 1000.,
                    "invalid transform"
                );
                let items = s.page.items.split_off(start);
                s.page.items.push(Item::Group {
                    transform: tr,
                    clip: None,
                    items,
                });
                for (r, _) in &mut s.page.links[link_start..] {
                    let rect = usvg::tiny_skia_path::Rect::from_xywh(r.x, r.y, r.w, r.h)
                        .and_then(|r| r.transform(tr))
                        .context("link rectangle")?;
                    *r = Box2::new(rect.left(), rect.top(), rect.width(), rect.height())
                }
            }
        }
        Ok(())
    }

    fn text(
        &self,
        bodies: [N; 3],
        style: N,
        mut b: Box2,
        s: &mut Slide,
        budget: &mut Budget,
    ) -> Result<()> {
        if !bodies[0].is_element() {
            return Ok(());
        }
        let bp = bodies.map(|x| x.child("bodyPr"));
        let auto = first(&bp, "normAutofit");
        let scale = (auto.num("fontScale", 100000.) / 100000.).clamp(0.01, 1.);
        let inset = |k, d| number(attr(&bp, k), d) / 9525.;
        let (l, t) = (inset("lIns", 91440.), inset("tIns", 45720.));
        b.x += l;
        b.y += t;
        b.w -= l + inset("rIns", 91440.);
        b.h -= t + inset("bIns", 45720.);
        let mut counts = [0u32; 9];
        let mut paras = vec![];
        for para in bodies[0].children().filter(|p| p.tag() == "p") {
            budget.spend(512)?;
            let pp = para.child("pPr");
            let level = (pp.num("lvl", 0.) as usize).min(8);
            let key = format!("lvl{}pPr", level + 1);
            let [a, c, d] = bodies.map(|n| n.child("lstStyle").child(&key));
            let attrs = [
                pp,
                a,
                bodies[1].child("p").child("pPr"),
                c,
                bodies[2].child("p").child("pPr"),
                d,
                style.child(&key),
            ];
            let defs = attrs.map(|p| p.child("defRPr"));
            let size = |r: N| {
                (r.num("sz", number(attr(&defs, "sz"), 1800.)) * scale / 75.).clamp(1., 512.)
            };
            let default_size = size(para.child("r").child("rPr"));
            let mut p = Paragraph::new(default_size, matches!(attr(&attrs, "rtl"), "1" | "true"));
            p.level = level;
            budget.spend(attr(&attrs, "algn").len())?;
            p.align = attr(&attrs, "algn").into();
            p.reduction = (auto.num("lnSpcReduction", 0.) / 100000.).clamp(0., 0.9);
            let color = defs
                .iter()
                .find_map(|n| self.theme.color(n.child("solidFill")))
                .unwrap_or([0, 0, 0, 255]);
            let bullet = attrs.iter().find_map(|n| {
                n.children()
                    .find(|c| matches!(c.tag(), "buChar" | "buAutoNum" | "buNone"))
            });
            if let Some(bu) = bullet {
                let label = match bu.tag() {
                    "buChar" => format!("{} ", bu.a("char")),
                    "buAutoNum" => {
                        let count = &mut counts[level];
                        *count = if *count == 0 {
                            bu.num("startAt", 1.) as u32
                        } else {
                            count.saturating_add(1)
                        };
                        format!("{}. ", count)
                    }
                    _ => String::new(),
                };
                ensure!(label.len() < 128, "bullet size");
                p.push(&label, Font::resolve("Arial", false, false), p.size, color);
            }
            for run in para
                .children()
                .filter(|r| matches!(r.tag(), "r" | "fld" | "br"))
            {
                ensure!(p.spans.len() < 256, "span limit");
                let r = run.child("rPr");
                let mut props = vec![r];
                props.extend(defs);
                let name = first(&props, "latin").a("typeface");
                ensure!(name.len() < 256, "font name");
                let name = match name {
                    "+mj-lt" => &self.theme.major,
                    "+mn-lt" | "" => &self.theme.minor,
                    _ => name,
                };
                let font = Font::resolve(
                    name,
                    matches!(attr(&props, "b"), "1" | "true"),
                    matches!(attr(&props, "i"), "1" | "true"),
                );
                let text = if run.tag() == "br" {
                    "\n"
                } else {
                    run.child("t").text().unwrap_or("")
                };
                p.push(
                    text,
                    font,
                    size(r),
                    self.theme.color(r.child("solidFill")).unwrap_or(color),
                );
            }
            paras.push(p);
        }
        typography::layout(
            s,
            b,
            paras,
            (number(attr(&bp, "numCol"), 1.) as usize).clamp(1, 16),
            attr(&bp, "anchor"),
            budget,
        )
    }
    fn table(&self, tbl: N, b: Box2, s: &mut Slide, budget: &mut Budget) -> Result<()> {
        let widths = tbl
            .child("tblGrid")
            .children()
            .filter(|n| n.tag() == "gridCol")
            .map(|n| n.px("w"))
            .collect::<Vec<_>>();
        let rows = tbl
            .children()
            .filter(|n| n.tag() == "tr")
            .collect::<Vec<_>>();
        ensure!(
            rows.len() <= 1024 && widths.len() <= 256,
            "table dimensions"
        );
        let mut y = b.y;
        for (i, row) in rows.iter().enumerate() {
            let mut x = b.x;
            for (j, cell) in row.children().filter(|n| n.tag() == "tc").enumerate() {
                budget.spend(1024)?;
                if j >= widths.len() {
                    break;
                }
                if !cell.yes("hMerge") && !cell.yes("vMerge") {
                    let w = widths[j..]
                        .iter()
                        .take(cell.num("gridSpan", 1.) as usize)
                        .sum();
                    let h = rows[i..]
                        .iter()
                        .take(cell.num("rowSpan", 1.) as usize)
                        .map(|r| r.px("h"))
                        .sum();
                    let frame = Box2::new(x, y, w, h);
                    let pr = cell.child("tcPr");
                    shape(
                        &mut s.page.items,
                        frame,
                        "rect",
                        self.theme.fill(pr, frame),
                        None,
                        None,
                    )?;
                    for (edge, a, z) in [
                        ("lnL", (x, y), (x, y + h)),
                        ("lnR", (x + w, y), (x + w, y + h)),
                        ("lnT", (x, y), (x + w, y)),
                        ("lnB", (x, y + h), (x + w, y + h)),
                    ] {
                        if let Some(stroke) = self.theme.line(pr.child(edge)) {
                            s.page.items.push(Item::Connector {
                                points: vec![a, z],
                                stroke,
                            })
                        }
                    }
                    let none = cell.document().root();
                    self.text([cell.child("txBody"), none, none], none, frame, s, budget)?;
                }
                x += widths[j];
            }
            y += row.px("h");
        }
        Ok(())
    }
}
