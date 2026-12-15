// SPDX-License-Identifier: MPL-2.0
use super::*;
use std::rc::Rc;
struct SharedPart<'a> {
    doc: Xml<'a>,
    rels: Relations,
}
fn shared<'a>(
    key: &str,
    parts: &'a Parts,
    cache: &mut HashMap<String, Option<Rc<SharedPart<'a>>>>,
    b: &mut Budget,
    deck: &mut Deck,
) -> Result<Rc<SharedPart<'a>>> {
    if let Some(p) = cache.get(key) {
        return p.clone().context("invalid shared part");
    }
    cache.insert(key.into(), None);
    let doc = xml(parts, key, b)?;
    let rels = Relations::load(parts, key, b, deck, &doc)?;
    let p = Rc::new(SharedPart { doc, rels });
    cache.insert(key.into(), Some(p.clone()));
    Ok(p)
}
pub(super) fn valid(t: Transform) -> bool {
    let norm = max_scale(t);
    let det = (t.sx * t.sy - t.kx * t.ky).abs();
    t.is_valid() && norm <= 1000. && det >= norm * 0.00001 && t.tx.abs() < 1e7 && t.ty.abs() < 1e7
}
fn group(s: &mut Slide, start: usize, tr: Transform) {
    let items = s.page.items.split_off(start);
    if !items.is_empty() {
        s.page.items.push(Item::Group {
            items,
            transform: tr,
            clip: None,
            opacity: 1.,
        })
    }
}

use nosos_text::Font;
use paint::{Theme, picture, shape};

#[derive(Default)]
struct Relations {
    ids: HashMap<String, String>,
    kinds: HashMap<String, String>,
    external: std::collections::HashSet<String>,
}
impl Relations {
    fn load(
        parts: &Parts,
        path: &str,
        b: &mut Budget,
        deck: &mut Deck,
        owner: &Xml,
    ) -> Result<Self> {
        // Relationship inventories are exposed to the host even before a slide is drawn.
        let frames = owner
            .descendants()
            .filter(|n| n.tag() == "oleObj")
            .filter_map(|n| n.ancestors().find(|p| p.tag() == "graphicFrame"))
            .map(|n| n.id())
            .collect::<std::collections::HashSet<_>>();
        let inert = owner
            .descendants()
            .filter(|n| matches!(n.tag(), "oleObj" | "hlinkClick" | "hlinkHover"))
            .filter(|n| {
                n.ancestors()
                    .any(|p| p.tag() == "oleObj" || frames.contains(&p.id()))
            })
            .map(|n| n.a("id"))
            .filter(|id| !id.is_empty())
            .collect::<std::collections::HashSet<_>>();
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
            if kind == "oleObject" || inert.contains(r.a("Id")) {
                continue;
            }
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
    let rel = Relations::load(parts, path, b, &mut deck, &doc)?;
    let size = root.child("sldSz");
    let mut cache = HashMap::new();
    let mut themes: HashMap<String, Theme> = HashMap::new();
    let mut built = HashMap::<&str, usize>::new();
    let mut artwork = HashMap::new();
    let table_path = rel.path("tableStyles");
    let tables = xml(
        parts,
        if table_path.is_empty() {
            "ppt/tableStyles.xml"
        } else {
            table_path
        },
        b,
    )?;
    let table_styles = tables
        .descendants()
        .filter(|n| n.tag() == "tblStyle")
        .map(|n| (n.a("styleId"), n))
        .collect::<HashMap<_, _>>();
    let mut targets = HashMap::new();
    for (i, id) in root
        .child("sldIdLst")
        .children()
        .filter(|n| n.tag() == "sldId")
        .enumerate()
    {
        let rid = id
            .attributes()
            .find(|a| a.name() == "id" && a.namespace().is_some())
            .map_or(id.a("id"), |a| a.value());
        if let Some(path) = rel.ids.get(rid) {
            targets.insert(path.as_str(), i);
        }
    }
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

        b.begin();
        let mut s = Slide::new(size.px("cx"), size.px("cy"), false)?;
        if b.exhausted() {
            s.truncated = true;
            deck.slides.push(s);
            continue;
        }
        let result = (|| -> Result<()> {
            let path = rel.ids.get(rid).context("missing slide relationship")?;
            ensure!(!rel.external.contains(rid), "external slide");
            if let Some(&index) = built.get(path.as_str()) {
                s = deck.slides[index].clone();
                return Ok(());
            }
            built.insert(path, deck.slides.len());
            let slide = xml(parts, path, b)?;
            let sr = Relations::load(parts, path, b, &mut deck, &slide)?;
            let layout = shared(sr.path("slideLayout"), parts, &mut cache, b, &mut deck)?;
            let master = shared(
                layout.rels.path("slideMaster"),
                parts,
                &mut cache,
                b,
                &mut deck,
            )?;
            let (lr, mr) = (&layout.rels, &master.rels);
            let theme_path = mr.path("theme");
            if !themes.contains_key(theme_path) {
                let doc = shared(theme_path, parts, &mut cache, b, &mut deck)?;
                themes.insert(theme_path.to_owned(), Theme::new(doc.doc.root_element()));
            }
            let mut theme = themes[theme_path].clone();
            let layers = [
                master.doc.root_element(),
                layout.doc.root_element(),
                slide.root_element(),
            ];
            ensure!(layers[2].tag() == "sld", "invalid slide");
            s.hidden = matches!(layers[2].a("show"), "0" | "false");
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
            let mut master_map = HashMap::new();
            for (idx, layer) in layers.into_iter().enumerate() {
                if layer.find("masterClrMapping").is_element() {
                    theme.map = master_map.clone();
                }
                for map in [layer.child("clrMap"), layer.find("overrideClrMapping")] {
                    for a in map.attributes() {
                        theme.map.insert(a.name().into(), a.value().into());
                    }
                }
                if idx == 0 {
                    master_map = theme.map.clone();
                }
            }
            let trees = layers.map(|n| n.child("cSld").child("spTree"));
            let rels = [mr, lr, &sr];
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
                if i < 2
                    && layers[i + 1..]
                        .iter()
                        .any(|n| matches!(n.a("showMasterSp"), "0" | "false"))
                {
                    continue;
                }
                let ctx = ContextP {
                    targets: &targets,
                    table_styles: &table_styles,
                    parts,
                    theme: &theme,
                    rels: rels[i],
                    trees,
                    styles: layers[0].child("txStyles"),
                };
                if i == 2 {
                    ctx.walk(trees[i], &mut s, false, 0, b, Transform::identity())?;
                    continue;
                }
                let mut colors = theme
                    .map
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<Vec<_>>();
                colors.sort_unstable();
                let key = (
                    lr.path("slideMaster").to_owned(),
                    sr.path("slideLayout").to_owned(),
                    colors,
                    i,
                );
                if let std::collections::hash_map::Entry::Vacant(entry) = artwork.entry(key.clone())
                {
                    let mut layer = Slide::new(s.page.width, s.page.height, false)?;
                    if ctx
                        .walk(trees[i], &mut layer, true, 0, b, Transform::identity())
                        .is_err()
                    {
                        layer.truncated = true;
                    }
                    layer.truncated |= b.dropped_picture;
                    b.retain(&mut layer);
                    entry.insert(layer);
                }
                s.append_layer(&artwork[&key]);
            }
            Ok(())
        })();
        if result.is_err() {
            s.truncated = true;
        }
        b.retain(&mut s);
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
        key,
        parts.get(key)?,
        ["l", "t", "r", "b"].map(|k| crop.num(k, 0.) / 100000.),
        ["l", "t", "r", "b"].map(|k| n.child("stretch").child("fillRect").num(k, 0.) / 100000.),
        (n.child("blip").child("alphaModFix").num("amt", 100000.) / 100000.).clamp(0., 1.),
        n.child("tile").is_element(),
        b,
    )
    .inspect_err(|_| b.dropped_picture = true)
    .ok()
}
struct ContextP<'a> {
    targets: &'a HashMap<&'a str, usize>,
    table_styles: &'a HashMap<&'a str, N<'a>>,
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
    fn links(&self, n: N, b: Box2, s: &mut Slide, budget: &mut Budget) -> Result<()> {
        for link in n.descendants().filter(|v| v.tag() == "hlinkClick") {
            budget.spend(256)?;
            let id = link.a("id");
            if let Some(url) = self.rels.ids.get(id).filter(|v| !v.trim().is_empty()) {
                budget.spend(url.len())?;
                if self.rels.external.contains(id) {
                    s.page.links.push((b, url.clone()))
                } else if let Some(&i) = self.targets.get(url.as_str()) {
                    s.jumps.push((b, i))
                }
            }
        }
        Ok(())
    }
    fn walk(
        &self,
        tree: N,
        s: &mut Slide,
        background: bool,
        depth: usize,
        budget: &mut Budget,
        parent: Transform,
    ) -> Result<()> {
        if depth > 10 {
            s.truncated = true;
            return Ok(());
        }
        for n in tree.children().filter(|n| {
            matches!(
                n.tag(),
                "sp" | "pic" | "cxnSp" | "graphicFrame" | "grpSp" | "AlternateContent"
            )
        }) {
            budget.spend(2048)?;
            if n.tag() == "AlternateContent" {
                let choice = n
                    .children()
                    .find(|c| {
                        c.tag() == "Choice"
                            && c.a("Requires")
                                .split_whitespace()
                                .all(|v| matches!(v, "a" | "p" | "a14" | "p14"))
                            && c.children().any(|v| {
                                matches!(v.tag(), "pic" | "sp" | "grpSp" | "graphicFrame" | "cxnSp")
                            })
                    })
                    .unwrap_or(n.child("Fallback"));
                if choice.is_element() {
                    self.walk(choice, s, background, depth + 1, budget, parent)?
                }
                continue;
            }
            let placeholder = ph(n);
            let none = n.document().root();
            if background && placeholder.is_element()
                || n.children()
                    .any(|x| x.tag().starts_with("nv") && x.child("cNvPr").yes("hidden"))
            {
                continue;
            }
            let mut chain = [n, none, none];
            let mut kind = placeholder.a("type");
            if placeholder.is_element() {
                for l in self.trees[1].children().filter(Node::is_element) {
                    budget.spend(64)?;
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
                if kind.is_empty() {
                    kind = ph(chain[1]).a("type")
                }
                if kind == "ctrTitle" {
                    kind = "title"
                }
                if matches!(
                    kind,
                    "" | "obj" | "subTitle" | "pic" | "tbl" | "chart" | "media" | "dgm"
                ) {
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
            let jump_start = s.jumps.len();
            let mut text_start = None;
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
                let composed = parent.pre_concat(tr);
                if !valid(tr) || !valid(composed) || depth >= 10 {
                    s.truncated = true;
                    continue;
                }
                self.walk(n, s, background, depth + 1, budget, composed)?;
            } else {
                if n.tag() == "cxnSp" || props[0].child("prstGeom").a("prst") == "line" {
                    if props[0].child("ln").child("noFill").is_element() {
                        continue;
                    }
                    let stroke = self.stroke(&props, n).unwrap_or_default();
                    s.page.items.push(Item::Connector {
                        points: vec![(b.x, b.y), (b.x + b.w, b.y + b.h)],
                        stroke,
                    });
                } else if b.w <= 0. || b.h <= 0. {
                    continue;
                } else {
                    if n.find("oleObj").is_element() {
                        let preview = n.find("Fallback").find("pic").child("blipFill");
                        if let Some(fill) = bitmap(preview, self.rels, self.parts, budget) {
                            shape(&mut s.page.items, b, "rect", Some(fill), None, None)?;
                            if !tr.is_identity() {
                                group(s, start, tr);
                            }
                        }
                        continue;
                    }
                    let tbl = n.find("tbl");
                    if !tbl.is_element() {
                        self.links(n, b, s, budget)?
                    }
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
                            budget.spend(
                                geom.descendants().filter(|v| v.tag() == "pt").count() * 128,
                            )?;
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
                                    {
                                        let reference = n.child("style").child("fillRef");
                                        if reference.a("idx") == "0" {
                                            None
                                        } else {
                                            self.theme.color(reference)
                                        }
                                    }
                                    .map(Fill::Solid)
                                })
                        };
                        let stroke = self.stroke(&props, n);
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
                            let tile = matches!(fill, Some(Fill::Image { repeat: true, .. }));
                            let from = s.page.items.len();
                            shape(
                                &mut s.page.items,
                                if tile { Box2::new(0., 0., b.w, b.h) } else { b },
                                geom.a("prst"),
                                fill,
                                stroke,
                                Some(geom),
                            )?;
                            if tile {
                                group(s, from, Transform::from_translate(b.x, b.y))
                            }
                        }
                        let style = self.styles.child(match kind {
                            "title" => "titleStyle",
                            "body" => "bodyStyle",
                            _ => "otherStyle",
                        });
                        text_start = Some(s.page.items.len());
                        self.text(
                            chain.map(|c| c.child("txBody")),
                            style,
                            b,
                            s,
                            budget,
                            n.child("style").child("fontRef"),
                            false,
                            none,
                        )?;
                    }
                }
            }
            if let Some(mid) = text_start
                && parent.sx * parent.sy - parent.kx * parent.ky < 0.
            {
                group(s, mid, Transform::from_row(-1., 0., 0., 1., 2. * cx, 0.));
            }
            if !tr.is_identity() {
                if let Some(mid) = text_start.filter(|_| xf.yes("flipH") || xf.yes("flipV")) {
                    let text = s.page.items.split_off(mid);
                    group(s, start, tr);
                    if !text.is_empty() {
                        let rotation =
                            xf.num("rot", 0.) / 60000. + if xf.yes("flipV") { 180. } else { 0. };
                        s.page.items.push(Item::Group {
                            items: text,
                            transform: Transform::from_rotate_at(rotation, cx, cy),
                            clip: None,
                            opacity: 1.,
                        });
                    }
                } else {
                    group(s, start, tr)
                }
                for r in s.page.links[link_start..]
                    .iter_mut()
                    .map(|v| &mut v.0)
                    .chain(s.jumps[jump_start..].iter_mut().map(|v| &mut v.0))
                {
                    let rect = usvg::tiny_skia_path::Rect::from_xywh(r.x, r.y, r.w, r.h)
                        .and_then(|r| r.transform(tr))
                        .context("link rectangle")?;
                    *r = Box2::new(rect.left(), rect.top(), rect.width(), rect.height())
                }
            }
        }
        Ok(())
    }

    fn stroke(&self, props: &[N], n: N) -> Option<Stroke> {
        let line = first(props, "ln");
        if line.is_element() {
            return self.theme.line(line);
        }
        let r = n.child("style").child("lnRef");
        if r.num("idx", 0.) < 1. {
            return None;
        }
        Some(Stroke {
            color: self.theme.color(r)?,
            ..Default::default()
        })
    }
    fn text(
        &self,
        bodies: [N; 3],
        style: N,
        mut b: Box2,
        s: &mut Slide,
        budget: &mut Budget,
        font_ref: N,
        header: bool,
        cell: N,
    ) -> Result<()> {
        if !bodies[0].is_element() {
            return Ok(());
        }
        let bp = bodies.map(|x| x.child("bodyPr"));
        let auto = bp
            .iter()
            .find_map(|n| {
                n.children()
                    .find(|v| matches!(v.tag(), "normAutofit" | "noAutofit" | "spAutoFit"))
            })
            .unwrap_or(bodies[0].document().root());
        let scale = (auto.num("fontScale", 100000.) / 100000.).clamp(0.01, 1.);
        let inset = |k, d| {
            cell.num(
                match k {
                    "lIns" => "marL",
                    "rIns" => "marR",
                    "tIns" => "marT",
                    _ => "marB",
                },
                number(attr(&bp, k), d),
            ) / 9525.
        };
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
            let mut attrs = vec![pp];
            for (idx, body) in bodies.iter().enumerate() {
                let list = body.child("lstStyle");
                attrs.push(list.child(&key));
                attrs.push(list.child("defPPr"));
                if idx > 0 {
                    let example = body
                        .children()
                        .filter(|n| n.tag() == "p")
                        .take(32)
                        .map(|n| n.child("pPr"))
                        .find(|n| n.num("lvl", 0.) as usize == level);
                    if let Some(n) = example {
                        attrs.push(n)
                    }
                }
            }
            attrs.extend([style.child(&key), style.child("defPPr")]);
            let defs = attrs.iter().map(|p| p.child("defRPr")).collect::<Vec<_>>();
            let size = |r: N| {
                (r.num("sz", number(attr(&defs, "sz"), 1800.)) * scale / 75.).clamp(1., 512.)
            };
            let default_size = size(para.child("r").child("rPr"));
            let mut p = Paragraph::new(default_size, matches!(attr(&attrs, "rtl"), "1" | "true"));
            p.level = level;
            p.margin = number(attr(&attrs, "marL"), level as f32 * p.size * 9525.) / 9525.;
            p.indent = number(attr(&attrs, "indent"), 0.) / 9525.;
            let space = |k: &str| {
                let n = first(&attrs, k);
                if n.child("spcPts").is_element() {
                    n.child("spcPts").num("val", 0.) / 75.
                } else {
                    p.size * n.child("spcPct").num("val", 0.) / 100000.
                }
            };
            p.before = space("spcBef");
            p.after = space("spcAft");
            let ln = first(&attrs, "lnSpc");
            if ln.child("spcPts").is_element() {
                p.spacing = Some(space("lnSpc").max(1.))
            }
            p.leading = (ln.child("spcPct").num("val", 100000.) / 100000.).clamp(0.1, 10.);
            counts[level + 1..].fill(0);
            budget.spend(attr(&attrs, "algn").len())?;
            p.align = attr(&attrs, "algn").into();
            p.reduction = (auto.num("lnSpcReduction", 0.) / 100000.).clamp(0., 0.9);
            let color = defs
                .iter()
                .find_map(|n| self.theme.color(n.child("solidFill")))
                .or_else(|| self.theme.color(font_ref))
                .or_else(|| self.theme.color(font_ref.child("solidFill")))
                .unwrap_or(if header { [255; 4] } else { [0, 0, 0, 255] });
            let bullet = attrs.iter().find_map(|n| {
                n.children()
                    .find(|c| matches!(c.tag(), "buChar" | "buAutoNum" | "buNone"))
            });
            if let Some(bu) = bullet.filter(|_| {
                para.children().any(|r| {
                    matches!(r.tag(), "r" | "fld")
                        && r.child("t").text().is_some_and(|v| !v.trim().is_empty())
                })
            }) {
                let family = first(&attrs, "buFont").a("typeface");
                let label = match bu.tag() {
                    "buChar" => {
                        let ch = bu.a("char");
                        let label = if matches!(family, "Wingdings" | "Symbol" | "Wingdings 2") {
                            match ch.chars().next().map(|c| (c as u32) & 255) {
                                Some(252 | 254) => "✓",
                                Some(216 | 232) => "➢",
                                Some(167) => "▪",
                                Some(111) => "○",
                                Some(224) => "→",
                                _ => "•",
                            }
                        } else {
                            ch
                        };
                        format!("{label} ")
                    }
                    "buAutoNum" => {
                        let count = &mut counts[level];
                        *count = if *count == 0 || !bu.a("startAt").is_empty() {
                            bu.num("startAt", 1.).clamp(1., 32767.) as u32
                        } else {
                            count.saturating_add(1)
                        };
                        let mut digits = count.to_string();
                        let kind = bu.a("type");
                        if kind.starts_with("alpha") {
                            let mut n = *count;
                            digits.clear();
                            while n > 0 {
                                n -= 1;
                                digits.insert(
                                    0,
                                    ((if kind.starts_with("alphaUc") {
                                        b'A'
                                    } else {
                                        b'a'
                                    }) + (n % 26) as u8)
                                        as char,
                                );
                                n /= 26;
                            }
                        } else if kind.starts_with("roman") && *count <= 3999 {
                            digits.clear();
                            let mut n = *count;
                            for (k, s) in [
                                (1000, "M"),
                                (900, "CM"),
                                (500, "D"),
                                (400, "CD"),
                                (100, "C"),
                                (90, "XC"),
                                (50, "L"),
                                (40, "XL"),
                                (10, "X"),
                                (9, "IX"),
                                (5, "V"),
                                (4, "IV"),
                                (1, "I"),
                            ] {
                                while n >= k {
                                    digits.push_str(s);
                                    n -= k;
                                }
                            }
                            if kind.starts_with("romanLc") {
                                digits.make_ascii_lowercase();
                            }
                        } else if kind.starts_with("arabicDb") || kind.starts_with("hindiNum") {
                            let zero = if kind.starts_with("arabicDb") {
                                0xff10
                            } else {
                                0x660
                            };
                            digits = digits
                                .chars()
                                .filter_map(|c| char::from_u32(zero + c.to_digit(10)?))
                                .collect()
                        } else if kind.starts_with("arabicAlpha") || kind.starts_with("arabicAbjad")
                        {
                            let chars = if kind.starts_with("arabicAlpha") {
                                "ابتثجحخدذرزسشصضطظعغفقكلمنهوي"
                            } else {
                                "أبجدهوزحطيكلمنسعفصقرشتثخذضظغ"
                            };
                            digits = chars
                                .chars()
                                .nth(count.saturating_sub(1) as usize % 28)
                                .unwrap_or('ا')
                                .to_string();
                        }
                        match kind {
                            "arabicDbPeriod" => format!("{digits}． "),
                            v if v.ends_with("ParenBoth") => format!("({digits}) "),
                            v if v.ends_with("ParenR") => {
                                format!("{digits}) ")
                            }
                            "arabicPlain" | "arabicDbPlain" => format!("{digits} "),
                            "arabicAlphaDash" | "arabicAbjadDash" => format!("{digits}- "),
                            _ => format!("{digits}. "),
                        }
                    }
                    _ => String::new(),
                };
                ensure!(label.len() < 128, "bullet size");
                let bullet_color = self.theme.color(first(&attrs, "buClr")).unwrap_or(color);
                let bullet_size = (p.size * first(&attrs, "buSzPct").num("val", 100000.) / 100000.)
                    .clamp(1., 512.);
                p.push(
                    &label,
                    Font::resolve(
                        if family.is_empty() { "Arial" } else { family },
                        false,
                        false,
                    ),
                    bullet_size,
                    bullet_color,
                );
                p.bullet_end = label.len();
            }
            for run in para
                .children()
                .filter(|r| matches!(r.tag(), "r" | "fld" | "br"))
            {
                ensure!(p.spans.len() < 256, "span limit");
                let r = run.child("rPr");
                let mut props = vec![r];
                props.extend_from_slice(&defs);
                let cs = first(&props, "cs").a("typeface");
                let complex = p.rtl
                    || run
                        .child("t")
                        .text()
                        .unwrap_or("")
                        .chars()
                        .any(|c| ('\u{600}'..='\u{8ff}').contains(&c));
                let name = if complex && !cs.is_empty() {
                    cs
                } else {
                    first(&props, "latin").a("typeface")
                };
                ensure!(name.len() < 256, "font name");
                let name = match name {
                    "+mj-cs" => &self.theme.major_cs,
                    "+mn-cs" => &self.theme.minor_cs,
                    "+mj-lt" => &self.theme.major,
                    "+mn-lt" | "" => &self.theme.minor,
                    _ => name,
                };
                let font = Font::resolve(
                    name,
                    match attr(&props, "b") {
                        "" => header || font_ref.yes("b"),
                        value => matches!(value, "1" | "true"),
                    },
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
            if cell.a("anchor").is_empty() {
                attr(&bp, "anchor")
            } else {
                cell.a("anchor")
            },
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
        let tp = tbl.child("tblPr");
        let rtl = tp.yes("rtl");
        let style_id = tp.child("tableStyleId").text().unwrap_or("").trim();
        let style = self
            .table_styles
            .get(style_id)
            .copied()
            .unwrap_or(tbl.document().root());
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
                        .take(cell.num("gridSpan", 1.).max(1.) as usize)
                        .sum();
                    let h = rows[i..]
                        .iter()
                        .take(cell.num("rowSpan", 1.).max(1.) as usize)
                        .map(|r| r.px("h"))
                        .sum();
                    let x = if rtl { b.x + b.w - (x - b.x) - w } else { x };
                    let frame = Box2::new(x, y, w, h);
                    self.links(cell, frame, s, budget)?;
                    let builtin = !style_id.is_empty()
                        && !style.is_element()
                        && !style_id.starts_with("{2D5ABB26");
                    let builtin_header = builtin
                        && ((i == 0 && tp.yes("firstRow")) || (j == 0 && tp.yes("firstCol")));
                    let mut levels = vec![];
                    for (yes, tag) in [
                        (i == 0 && tp.yes("firstRow"), "firstRow"),
                        (i + 1 == rows.len() && tp.yes("lastRow"), "lastRow"),
                        (j == 0 && tp.yes("firstCol"), "firstCol"),
                        (j + 1 == widths.len() && tp.yes("lastCol"), "lastCol"),
                        (
                            tp.yes("bandRow"),
                            if (i + usize::from(tp.yes("firstRow"))) % 2 == 0 {
                                "band1H"
                            } else {
                                "band2H"
                            },
                        ),
                        (
                            tp.yes("bandCol"),
                            if j % 2 == 0 { "band1V" } else { "band2V" },
                        ),
                        (true, "wholeTbl"),
                    ] {
                        if yes {
                            levels.push(style.child(tag))
                        }
                    }
                    let pr = cell.child("tcPr");
                    shape(
                        &mut s.page.items,
                        frame,
                        "rect",
                        if pr.child("noFill").is_element() {
                            None
                        } else {
                            self.theme
                                .fill(pr, frame)
                                .or_else(|| {
                                    levels.iter().find_map(|n| {
                                        self.theme.fill(n.child("tcStyle").child("fill"), frame)
                                    })
                                })
                                .or_else(|| {
                                    if !builtin {
                                        return None;
                                    }
                                    let mut c = self
                                        .theme
                                        .colors
                                        .get("accent1")
                                        .copied()
                                        .unwrap_or([68, 114, 196, 255]);
                                    if !builtin_header {
                                        let factor = if tp.yes("bandRow") && i % 2 == 1 {
                                            0.26
                                        } else {
                                            0.12
                                        };
                                        for v in &mut c[..3] {
                                            *v = (255. - (255. - *v as f32) * factor) as u8
                                        }
                                    }
                                    Some(Fill::Solid(c))
                                })
                        },
                        None,
                        None,
                    )?;
                    for (edge, a, z) in [
                        ("lnL", (x, y), (x, y + h)),
                        ("lnR", (x + w, y), (x + w, y + h)),
                        ("lnT", (x, y), (x + w, y)),
                        ("lnB", (x, y + h), (x + w, y + h)),
                    ] {
                        let direct = pr.child(edge);
                        let border = match edge {
                            "lnL" => "left",
                            "lnR" => "right",
                            "lnT" => "top",
                            _ => "bottom",
                        };
                        let inherited = levels
                            .iter()
                            .map(|n| n.child("tcStyle").child("tcBdr").child(border).child("ln"))
                            .find(Node::is_element);
                        let line = if direct.is_element() {
                            direct
                        } else {
                            inherited.unwrap_or(direct)
                        };
                        if let Some(stroke) = self.theme.line(line).or_else(|| {
                            (builtin && !line.is_element()).then(|| Stroke {
                                color: [255; 4],
                                width: 1.,
                                ..Default::default()
                            })
                        }) {
                            s.page.items.push(Item::Connector {
                                points: vec![a, z],
                                stroke,
                            })
                        }
                    }
                    let none = cell.document().root();
                    self.text(
                        [cell.child("txBody"), none, none],
                        none,
                        frame,
                        s,
                        budget,
                        first(&levels, "tcTxStyle"),
                        builtin_header,
                        pr,
                    )?;
                }
                x += widths[j];
            }
            y += row.px("h");
        }
        Ok(())
    }
}

#[cfg(test)]
mod budget_tests {
    use super::*;
    #[test]
    fn cache_parse_errors() {
        let mut parts = Parts::new();
        parts.insert("master".into(), b"<broken>".to_vec());
        let mut cache = HashMap::new();
        let mut b = Budget::default();
        b.begin();
        for _ in 0..3 {
            assert!(shared("master", &parts, &mut cache, &mut b, &mut Deck::default()).is_err());
        }
        assert_eq!(b.processed, 8);
    }
    #[test]
    fn retention_stops_work() {
        let mut b = Budget {
            retained: 256 * MIB,
            ..Default::default()
        };
        b.begin();
        assert!(b.spend(1).is_err());
    }

    #[test]
    fn repeated_slide_shapes_once() {
        let mut parts = Parts::new();
        let ids = r#"<sldId id="s"/>"#.repeat(500);
        parts.insert("ppt/presentation.xml".into(),format!(r#"<presentation><sldIdLst>{ids}</sldIdLst><sldSz cx="9525000" cy="5715000"/></presentation>"#).into_bytes());
        parts.insert(
            "ppt/_rels/presentation.xml.rels".into(),
            br#"<Relationships><Relationship Id="s" Target="slides/a.xml"/></Relationships>"#
                .to_vec(),
        );
        parts.insert("ppt/slides/a.xml".into(),r#"<sld><cSld><spTree><sp><spPr><xfrm><ext cx="9525000" cy="952500"/></xfrm></spPr><txBody><p><r><t>مرحبا</t></r></p></txBody></sp></spTree></cSld></sld>"#.as_bytes().to_vec());
        let mut budget = Budget::default();
        budget.begin();
        let deck = read(&parts, &mut budget).unwrap();
        assert_eq!(deck.slides.len(), 500);
        assert_eq!(budget.shaped, 5);
        assert!(!deck.slides.last().unwrap().page.items.is_empty());
    }
}
