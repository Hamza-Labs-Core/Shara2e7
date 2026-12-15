use super::*;
use nosos_text::Font;
use paint::{hex, picture, shape};
fn dim(s: &str) -> f32 {
    for (unit, m) in [
        ("cm", 96. / 2.54),
        ("mm", 96. / 25.4),
        ("in", 96.),
        ("pt", 96. / 72.),
        ("px", 1.),
    ] {
        if let Some(v) = s.strip_suffix(unit) {
            return number(v, 0.) * m;
        }
    }
    number(s, 0.)
}
struct Styles<'a>(HashMap<&'a str, N<'a>>);
impl<'a> Styles<'a> {
    fn get(&self, n: N<'a>, key: &str) -> &'a str {
        let mut node = n;
        for _ in 0..10 {
            if !node.a(key).is_empty() {
                return node.a(key);
            }
            if node.tag() == "style" || node.tag() == "page-layout" {
                for c in node.children().filter(Node::is_element).take(32) {
                    if !c.a(key).is_empty() {
                        return c.a(key);
                    }
                }
            }
            let name = if node.tag() == "style" {
                node.a("parent-style-name")
            } else {
                node.a("style-name")
            };
            if name.is_empty() {
                break;
            }
            let Some(next) = self.0.get(name) else { break };
            node = *next;
        }
        ""
    }
    fn bounds(&self, n: N, root: N) -> Box2 {
        let layout = self.0.get(root.a("presentation-page-layout-name"));
        let placeholder = layout.and_then(|l| {
            l.children()
                .take(64)
                .find(|p| p.tag() == "placeholder" && p.a("object") == n.a("class"))
        });
        let value = |key: &str| {
            if n.a(key).is_empty() {
                placeholder.map_or(0., |p| dim(p.a(key)))
            } else {
                dim(n.a(key))
            }
        };
        Box2::new(value("x"), value("y"), value("width"), value("height"))
    }
    fn text(&self, n: N<'a>, b: Box2, s: &mut Slide, budget: &mut Budget) -> Result<()> {
        let mut paras = vec![];
        for p in n.descendants().filter(|p| p.tag() == "p") {
            budget.spend(512)?;
            let prop = |k: &str| {
                [p, n]
                    .into_iter()
                    .map(|node| self.get(node, k))
                    .find(|v| !v.is_empty())
                    .unwrap_or("")
            };
            let sz = dim(prop("font-size"));
            let size = if sz > 0. { sz.min(512.) } else { 24. };
            let mut para = Paragraph::new(
                size,
                prop("writing-mode").starts_with("rl")
                    || prop("direction") == "rtl"
                    || content(p)
                        .chars()
                        .any(|c| ('\u{600}'..='\u{8ff}').contains(&c)),
            );
            budget.spend(prop("text-align").len())?;
            para.align = prop("text-align").into();
            if p.ancestors().any(|v| v.tag() == "list-item") {
                para.push("• ", Font::resolve("Arial", false, false), size, INK)
            }
            for t in p.descendants().filter(Node::is_text) {
                ensure!(para.spans.len() < 256, "span limit");
                let parent = t.parent().unwrap_or(p);
                let style = |k: &str| {
                    let v = self.get(parent, k);
                    if v.is_empty() { prop(k) } else { v }
                };
                let font = style("font-name");
                ensure!(font.len() < 256, "font name");
                let sz = dim(style("font-size"));
                para.push(
                    t.text().unwrap_or(""),
                    Font::resolve(
                        font,
                        style("font-weight") == "bold",
                        style("font-style") == "italic",
                    ),
                    if sz > 0. { sz.min(512.) } else { size },
                    hex(style("color")).unwrap_or([0, 0, 0, 255]),
                );
            }
            paras.push(para);
        }
        typography::layout(
            s,
            b,
            paras,
            1,
            self.get(n, "textarea-vertical-align"),
            budget,
        )
    }
    fn draw(
        &self,
        root: N<'a>,
        s: &mut Slide,
        parts: &Parts,
        deck: &mut Deck,
        budget: &mut Budget,
        depth: usize,
    ) -> Result<()> {
        ensure!(depth <= 10, "ODF nesting");
        for n in root.children().filter(Node::is_element) {
            budget.spend(2048)?;
            if n.tag() == "notes" || n.yes("placeholder") {
                continue;
            }
            if matches!(n.tag(), "g" | "a") {
                let start = s.page.items.len();
                let links = s.page.links.len();
                self.draw(n, s, parts, deck, budget, depth + 1)?;
                if let Some(args) = n
                    .a("transform")
                    .strip_prefix("translate(")
                    .and_then(|v| v.split(')').next())
                {
                    let mut values = args.split_whitespace().map(dim);
                    let transform = Transform::from_translate(
                        values.next().unwrap_or(0.),
                        values.next().unwrap_or(0.),
                    );
                    for (r, _) in &mut s.page.links[links..] {
                        r.x += transform.tx;
                        r.y += transform.ty;
                    }
                    let items = s.page.items.split_off(start);
                    s.page.items.push(Item::Group {
                        transform,
                        clip: None,
                        items,
                    });
                }
                continue;
            }
            let b = self.bounds(n, root);
            if b.w <= 0. || b.h <= 0. {
                continue;
            }
            for a in n
                .descendants()
                .filter(|a| a.tag() == "a")
                .chain(n.parent().filter(|v| v.tag() == "a"))
            {
                let url = a.a("href");
                budget.spend(url.len() * 2)?;
                s.page.links.push((b, url.into()));
                if !url.starts_with('#') {
                    deck.external.push(url.into())
                }
            }
            let mut fill = if self.get(n, "fill") == "none" {
                None
            } else {
                hex(self.get(n, "fill-color")).map(Fill::Solid)
            };
            let image = n.child("image");
            let object = n
                .children()
                .find(|v| matches!(v.tag(), "object" | "plugin" | "applet"));
            if image.is_element() || object.is_some() {
                let href = object.unwrap_or(image).a("href");
                let path = resolve("content.xml", href);
                if path.is_none() || !parts.contains_key(path.as_deref().unwrap_or("")) {
                    deck.external.push(href.into())
                }
                fill = path
                    .and_then(|k| parts.get(&k))
                    .filter(|_| image.is_element())
                    .and_then(|data| picture(data, [0.; 4], false, budget).ok());
                if fill.is_none() {
                    s.page.items.push(Item::Placeholder {
                        bounds: b,
                        reference: href.into(),
                    });
                    continue;
                }
            }
            let stroke = hex(self.get(n, "stroke-color")).map(|color| Stroke {
                color,
                width: dim(self.get(n, "stroke-width")).clamp(1., 256.),
                ..Default::default()
            });
            let preset = match n.tag() {
                "ellipse" => "ellipse",
                "custom-shape" => n
                    .child("enhanced-geometry")
                    .a("type")
                    .trim_start_matches("ooxml-"),
                _ => "rect",
            };
            if fill.is_some() || stroke.is_some() {
                shape(&mut s.page.items, b, preset, fill, stroke, None)?
            }
            let table = n.child("table");
            if table.is_element() {
                let rows = table
                    .children()
                    .filter(|v| v.tag() == "table-row")
                    .collect::<Vec<_>>();
                let rh = b.h / rows.len().max(1) as f32;
                for (i, r) in rows.iter().enumerate() {
                    let cells = r
                        .children()
                        .filter(|v| matches!(v.tag(), "table-cell" | "covered-table-cell"))
                        .collect::<Vec<_>>();
                    let cw = b.w / cells.len().max(1) as f32;
                    for (j, c) in cells.into_iter().enumerate() {
                        budget.spend(1024)?;
                        if c.tag() == "covered-table-cell" {
                            continue;
                        }
                        let frame = Box2::new(
                            b.x + j as f32 * cw,
                            b.y + i as f32 * rh,
                            cw * c.num("number-columns-spanned", 1.),
                            rh * c.num("number-rows-spanned", 1.),
                        );
                        let fill = hex(self.get(c, "background-color")).map(Fill::Solid);
                        shape(
                            &mut s.page.items,
                            frame,
                            "rect",
                            fill,
                            Some(Stroke::default()),
                            None,
                        )?;
                        self.text(c, frame, s, budget)?;
                    }
                }
            } else {
                self.text(n, b, s, budget)?
            }
        }
        Ok(())
    }
}
pub fn read(parts: &Parts, budget: &mut Budget) -> Result<Deck> {
    let doc = xml(parts, "content.xml", budget)?;
    let styles = xml(parts, "styles.xml", budget)?;
    let mut deck = Deck::default();
    let lookup = Styles(
        styles
            .descendants()
            .chain(doc.descendants())
            .filter(|n| {
                matches!(
                    n.tag(),
                    "style" | "page-layout" | "master-page" | "presentation-page-layout"
                )
            })
            .map(|n| (n.a("name"), n))
            .collect(),
    );
    for page in doc
        .root_element()
        .find("presentation")
        .children()
        .filter(|n| n.tag() == "page")
    {
        ensure!(deck.slides.len() < 512, "slide limit");
        let master = lookup
            .0
            .get(page.a("master-page-name"))
            .copied()
            .unwrap_or(doc.root());
        let layout = lookup
            .0
            .get(master.a("page-layout-name"))
            .copied()
            .unwrap_or(doc.root());
        let w = dim(lookup.get(layout, "page-width"));
        let h = dim(lookup.get(layout, "page-height"));
        let mut s = Slide::new(
            if w > 0. { w } else { 1280. },
            if h > 0. { h } else { 720. },
            page.a("visibility") == "hidden",
        )?;
        s.page.name = page.a("name").into();
        if page.child("notes").is_element() {
            s.notes = page
                .child("notes")
                .descendants()
                .filter(|p| p.tag() == "p")
                .map(content)
                .collect::<Vec<_>>()
                .join("\n");
        }
        for layer in [master, page].into_iter().filter(Node::is_element) {
            budget.spend(layer.range().len())?;
            if let Some(c) = hex(lookup.get(layer, "fill-color")) {
                let b = s.canvas();
                shape(
                    &mut s.page.items,
                    b,
                    "rect",
                    Some(Fill::Solid(c)),
                    None,
                    None,
                )?
            }
            lookup.draw(layer, &mut s, parts, &mut deck, budget, 0)?;
        }
        deck.slides.push(s);
    }
    Ok(deck)
}
