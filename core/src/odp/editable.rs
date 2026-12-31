// SPDX-License-Identifier: MPL-2.0
//! Translate ODF objects in paint order. Keep the original page child index
//! so saving an edited neighbour need not rewrite unfamiliar XML.
use super::*;
use crate::edit::{
    Brush, EditableSlide, ElementKind, ImageFormat, MAX_ALT_TEXT_BYTES, MAX_ELEMENTS_PER_SLIDE,
    MAX_PARAGRAPHS_PER_BOX, MAX_RUNS_PER_PARAGRAPH, Mark, Merged, PaintSlot, Ready, Scheme,
    ShapeKind, SlideElement, TableCell, TableRow, TextAlign, TextParagraph, TextRun,
};

impl<'a> Styles<'a> {
    pub(super) fn inherited(&self, n: N<'a>, key: &str) -> &'a str {
        n.ancestors()
            .take(16)
            .map(|a| self.get(a, key))
            .find(|s| !s.is_empty())
            .unwrap_or("")
    }

    fn link(&self, n: N) -> Option<crate::edit::Hyperlink> {
        use crate::edit::Hyperlink;
        if n.tag() != "a" {
            return None;
        }
        let href = n.a("href");
        if let Some(name) = href.strip_prefix('#') {
            // The other pages are not in the document of this one.
            return Some(Hyperlink::Slide(*self.2?.get(name)? as u64));
        }
        Hyperlink::external(href).ok()
    }

    /// The object that a child of a page or master is for the editor, without its link,
    /// and where it is before the transform. The box of a group has that already.
    /// None for one the editor leaves alone.
    fn object(
        &self,
        n: N<'a>,
        layer: N<'a>,
    ) -> Option<(N<'a>, Box2, Transform, crate::edit::Flip)> {
        if matches!(n.tag(), "notes" | "annotation") || n.yes("placeholder") || self.3.hides(n) {
            return None;
        }
        let n = if n.tag() == "a" && n.children().filter(Node::is_element).count() == 1 {
            n.children().find(Node::is_element).unwrap_or(n)
        } else {
            n
        };
        let mut b = self.bounds(n, layer);
        let geometry = n.child("enhanced-geometry");
        let mut flip = crate::edit::Flip {
            across: geometry.yes("mirror-horizontal"),
            down: geometry.yes("mirror-vertical"),
        };
        if matches!(n.tag(), "line" | "connector") {
            let [x, y, u, v] = line_ends(n);
            b = line_box([x, y, u, v]);
            flip.across = x > u;
            flip.down = y > v;
        }
        let mut t = transform(n.a("transform"));
        if matches!(n.tag(), "g" | "a")
            && let Some(all) = self.group_bounds(n, t, 0)
        {
            b = all;
            t = Transform::identity();
        }
        (b.w > 0. && b.h > 0.).then_some((n, b, t, flip))
    }

    /// The box around the objects of a group where the viewer draws them. What is in a frame,
    /// such as the document of a chart, has places of its own and says nothing about that.
    fn group_bounds(&self, group: N<'a>, outer: Transform, depth: usize) -> Option<Box2> {
        if depth > 16 {
            return None;
        }
        group
            .children()
            .filter(|n| n.is_element() && is_drawing(*n))
            .filter(|n| !n.yes("placeholder") && !self.3.hides(*n))
            .filter_map(|n| {
                let t = outer.pre_concat(transform(n.a("transform")));
                let (b, t) = match n.tag() {
                    "g" | "a" => return self.group_bounds(n, t, depth + 1),
                    // The box of a turned line is not its box from before, turned.
                    "line" | "connector" => {
                        let [x, y, u, v] = line_ends(n);
                        let ((x, y), (u, v)) = (point(t, (x, y)), point(t, (u, v)));
                        let mut b = line_box([x, y, u, v]);
                        // The least thickness is as much on both sides of the line.
                        b.x -= (b.w - (u - x).abs()) / 2.;
                        b.y -= (b.h - (v - y).abs()) / 2.;
                        (b, Transform::identity())
                    }
                    _ => (self.bounds(n, group), t),
                };
                if b.w <= 0. || b.h <= 0. {
                    return None;
                }
                let r = usvg::tiny_skia_path::Rect::from_xywh(b.x, b.y, b.w, b.h)?.transform(t)?;
                Some(Box2::new(r.left(), r.top(), r.width(), r.height()))
            })
            .reduce(around)
    }

    fn list_mark(&self, p: N<'a>, para: &mut TextParagraph) {
        let Some(item) = p.ancestors().find(|n| n.tag() == "list-item") else {
            return;
        };
        if item.children().find(|n| n.tag() == "p") != Some(p) {
            return;
        }
        let lists = item.ancestors().filter(|a| a.tag() == "list");
        let depth = lists.clone().count().clamp(1, 9);
        let level = lists
            .filter_map(|l| self.lookup(l, "list-style", l.a("style-name")))
            .find_map(|style| {
                style
                    .children()
                    .find(|n| n.is_element() && n.num("level", 1.) as usize == depth)
            });
        let mark = if let Some(fmt) = level.filter(|n| n.tag() == "list-level-style-number") {
            let scheme = match fmt.a("num-suffix") {
                ")" if fmt.a("num-prefix") == "(" => "arabicParenBoth",
                ")" => "arabicParenR",
                "" => "arabicPlain",
                _ => "arabicPeriod",
            };
            let first = !item.prev_siblings().skip(1).any(|s| s.tag() == "list-item");
            let start = item
                .a("start-value")
                .parse()
                .ok()
                .or_else(|| first.then(|| fmt.num("start-value", 1.).clamp(1., 32767.) as u16));
            Mark::Number(Scheme::find(scheme).unwrap(), start)
        } else {
            Mark::Sign(
                level
                    .and_then(|l| l.a("bullet-char").chars().next())
                    .unwrap_or('•'),
            )
        };
        para.list.set_level((depth - 1) as u8);
        para.list.set(mark, para.runs[0].font_size);
    }

    fn paragraphs(&self, n: N<'a>, remaining: &mut usize) -> Result<Vec<TextParagraph>> {
        let mut out = vec![];
        for p in n.descendants().filter(|p| matches!(p.tag(), "p" | "h")) {
            ensure!(out.len() < MAX_PARAGRAPHS_PER_BOX, "paragraph limit");
            let rtl = p
                .ancestors()
                .take(16)
                .find_map(
                    |a| match (self.get(a, "writing-mode"), self.get(a, "direction")) {
                        (mode, _) if mode.starts_with("rl") => Some(true),
                        (mode, _) if mode.starts_with("lr") => Some(false),
                        (_, "rtl") => Some(true),
                        (_, "ltr") => Some(false),
                        _ => None,
                    },
                )
                .unwrap_or_else(|| {
                    self.3
                        .content(p)
                        .chars()
                        .any(|c| ('\u{590}'..='\u{8ff}').contains(&c))
                });
            let mut para = TextParagraph::plain("", 24., rtl);
            para.align = match self.inherited(p, "text-align") {
                "right" => TextAlign::Right,
                "left" => TextAlign::Left,
                "center" => TextAlign::Center,
                "justify" => TextAlign::Justify,
                "end" if rtl => TextAlign::Left,
                "end" => TextAlign::Right,
                _ => para.align,
            };
            for t in p.descendants().filter(|t| self.3.says(*t)) {
                let text = match t.tag() {
                    "s" => " ".repeat(t.num("c", 1.).clamp(1., 1024.) as usize),
                    "tab" => "\t".into(),
                    "line-break" => "\u{b}".into(),
                    _ => self.3.text(t).or_else(|| t.text()).unwrap_or("").to_owned(),
                };
                *remaining = remaining
                    .checked_sub(text.len())
                    .context("deck text budget exceeded")?;
                let parent = t.parent().unwrap_or(p);
                let prop = |key| self.inherited(parent, key);
                let script = |key, complex| {
                    if rtl && !prop(complex).is_empty() {
                        prop(complex)
                    } else {
                        prop(key)
                    }
                };
                let size = dim(script("font-size", "font-size-complex"));
                let mut run = TextRun::plain(text, if size > 0. { size.min(512.) } else { 24. });
                run.hyperlink = parent
                    .ancestors()
                    .take_while(|a| *a != p)
                    .find(|a| a.tag() == "a")
                    .and_then(|a| self.link(a));
                if parent.tag() == "page-number" {
                    run.origin = run.origin.with_field("slidenum");
                }
                if parent.tag() == "date" {
                    run.origin = run.origin.with_field("datetime1");
                }
                if let Some(field) = self.3.live(t) {
                    run.origin = run.origin.with_field(field);
                }
                run.spacing = crate::spacing::read(prop("letter-spacing")).unwrap_or_default();
                run.bold = script("font-weight", "font-weight-complex") == "bold";
                run.italic = script("font-style", "font-style-complex") == "italic";
                run.color = hex(prop("color")).unwrap_or([0, 0, 0, 255]);
                run.highlight = hex(self.get(parent, "background-color"));
                run.underline = !matches!(prop("text-underline-style"), "" | "none");
                run.strike = !matches!(prop("text-line-through-style"), "" | "none");
                let font = |family, name| {
                    [prop(family), prop(name)]
                        .into_iter()
                        .find(|s| !s.is_empty() && s.len() < 256)
                        .map(|s| Arc::from(s.trim_matches('\'')))
                };
                run.font.latin = font("font-family", "font-name");
                run.font.arabic = font("font-family-complex", "font-name-complex");
                if para.runs[0].text.is_empty() {
                    para.runs[0] = run
                } else {
                    ensure!(para.runs.len() < MAX_RUNS_PER_PARAGRAPH, "run limit");
                    para.runs.push(run);
                }
            }
            self.list_mark(p, &mut para);
            out.push(para);
        }
        Ok(out)
    }

    fn table(&self, t: N<'a>, b: Box2, remaining: &mut usize) -> Result<Option<ElementKind>> {
        let mut widths = vec![];
        for col in t.children().filter(|n| n.tag() == "table-column") {
            let repeat = col.num("number-columns-repeated", 1.).clamp(1., 65.) as usize;
            if widths.len() + repeat > 64 {
                return Ok(None);
            }
            widths.extend(std::iter::repeat_n(
                dim(self.get(col, "column-width")),
                repeat,
            ));
        }
        let mut rows = vec![];
        let mut above = [0; 64];
        for r in t
            .children()
            .filter(|n| n.tag() == "table-row")
            .flat_map(|r| {
                std::iter::repeat_n(
                    r,
                    r.num("number-rows-repeated", 1.).clamp(1., 257.) as usize,
                )
            })
        {
            if rows.len() >= 256 {
                return Ok(None);
            }
            let mut cells = vec![];
            let mut before = 0;
            for c in r
                .children()
                .filter(|n| matches!(n.tag(), "table-cell" | "covered-table-cell"))
            {
                for _ in 0..c.num("number-columns-repeated", 1.).clamp(1., 65.) as usize {
                    let j = cells.len();
                    if j >= 64 {
                        return Ok(None);
                    }
                    let mut cell = TableCell::text("", false);
                    if c.tag() == "covered-table-cell" {
                        cell.merged = if before > j {
                            Merged::Before
                        } else if above[j] > rows.len() {
                            Merged::Above
                        } else {
                            return Ok(None);
                        };
                    } else {
                        before = j + c.num("number-columns-spanned", 1.).clamp(1., 64.) as usize;
                        above[j..before.min(64)].fill(
                            rows.len() + c.num("number-rows-spanned", 1.).clamp(1., 256.) as usize,
                        );
                        cell.fill = hex(self.get(c, "background-color"));
                        for (i, side) in ["left", "right", "top", "bottom"].into_iter().enumerate()
                        {
                            let margin = self.get(c, &format!("padding-{side}"));
                            if !margin.is_empty() {
                                cell.format.margins[i] = Some(dim(margin).clamp(0., 5376.));
                            }
                            let border = self.get(c, &format!("border-{side}"));
                            if border == "none" {
                                cell.format.borders[i] = Some((0, [0, 0, 0, 255]));
                            } else if let Some((width, color)) = border.split_once(" solid ")
                                && let Some(rgb) = hex(color)
                            {
                                cell.format.borders[i] = Some((
                                    (dim(width).clamp(0., 256.) * 9525.).round() as u32,
                                    rgb,
                                ));
                            }
                        }
                        cell.format.anchor = match self.get(c, "vertical-align") {
                            "middle" => Some("ctr"),
                            "bottom" => Some("b"),
                            "top" => Some("t"),
                            _ => None,
                        };
                        let paragraphs = self.paragraphs(c, remaining)?;
                        if !paragraphs.is_empty() {
                            cell.paragraphs = paragraphs
                        }
                    }
                    cells.push(cell);
                }
            }
            if cells.is_empty() {
                return Ok(None);
            }
            if widths.is_empty() {
                widths.resize(cells.len(), 0.)
            }
            if cells.len() != widths.len() {
                return Ok(None);
            }
            rows.push(TableRow {
                origin: Default::default(),
                height: dim(self.get(r, "row-height")),
                cells,
            });
        }
        if rows.is_empty() {
            return Ok(None);
        }
        let w = b.w / widths.len() as f32;
        let h = b.h / rows.len() as f32;
        for width in &mut widths {
            if *width <= 0. {
                *width = w
            }
        }
        for row in &mut rows {
            if row.height <= 0. {
                row.height = h
            }
        }
        Ok(Some(ElementKind::Table {
            style: Default::default(),
            rtl: self.inherited(t, "writing-mode").starts_with("rl"),
            col_widths: widths,
            rows,
        }))
    }
}

/// The name of the ready shape that a custom one is.
fn ready_name(n: N<'_>) -> &str {
    n.child("enhanced-geometry")
        .a("type")
        .trim_start_matches("ooxml-")
}

impl<'a> Styles<'a> {
    fn shape_kind(n: N<'a>) -> Option<ShapeKind> {
        Some(match n.tag() {
            "frame" if n.child("text-box").is_element() || n.child("p").is_element() => {
                ShapeKind::TextBox
            }
            "rect" if dim(n.a("corner-radius")) > 0. => ShapeKind::RoundRect,
            "rect" => ShapeKind::Rect,
            "ellipse" | "circle" => ShapeKind::Ellipse,
            "line" => ShapeKind::Line,
            "custom-shape" => {
                let id = match ready_name(n) {
                    "rectangle" => "rect",
                    "round-rectangle" => "roundRect",
                    "right-arrow" => "rightArrow",
                    "left-arrow" => "leftArrow",
                    "isosceles-triangle" => "triangle",
                    "circle" => "ellipse",
                    v => v,
                };
                ShapeKind::of(Ready::find(id)?, false)
            }
            _ => return None,
        })
    }

    /// The gradient of a shape.
    fn gradient(&self, n: N<'a>) -> Option<Brush> {
        use crate::edit::{Background, Ink};
        if self.get(n, "fill") != "gradient" {
            return None;
        }
        let inks = |stops: Vec<(u32, [u8; 4])>| {
            stops
                .into_iter()
                .map(|(at, c)| (at, Ink::Rgb(c)))
                .collect::<Vec<_>>()
        };
        match self.background(n, &Parts::new(), None)? {
            Background::Linear { angle, stops } => {
                Some(Brush::Linear((angle / 60000) as u16 % 360, inks(stops)))
            }
            Background::Radial { radial, stops } => Some(Brush::Radial(radial, inks(stops))),
            _ => None,
        }
    }

    /// A picture that is cut to a shape is a shape that has it as its fill. One with text
    /// in it stays a shape.
    fn masked(
        &self,
        n: N<'a>,
        parts: &Parts,
        media: &mut ppt::Media,
    ) -> Option<(crate::edit::Mask, ImageFormat, Arc<[u8]>)> {
        if n.tag() != "custom-shape" || self.get(n, "fill") != "bitmap" {
            return None;
        }
        let words = n
            .children()
            .filter(|c| matches!(c.tag(), "p" | "h" | "list"));
        if words.flat_map(|c| c.descendants()).any(|c| c.is_text()) {
            return None;
        }
        let id = match ready_name(n) {
            "round-rectangle" => "roundRect",
            "right-arrow" => "rightArrow",
            "isosceles-triangle" => "triangle",
            name => name,
        };
        let mask = crate::edit::Mask::find(id)?;
        let image = self.lookup(n, "fill-image", self.get(n, "fill-image-name"))?;
        let path = resolve("content.xml", image.a("href"))?;
        let (format, bytes) = media.picture(parts, &path)?;
        Some((mask, format, bytes))
    }

    fn native(&self, n: N<'a>, b: Box2, remaining: &mut usize) -> Result<Option<ElementKind>> {
        let table = n.child("table");
        if table.is_element() {
            return self.table(table, b, remaining);
        }
        let shape = if let Some(n) = super::path_node(n) {
            let mut truncated = false;
            let mut pictures = Default::default();
            super::geometry(
                n,
                b,
                &mut crate::Budget::for_slide(&mut pictures),
                &mut truncated,
            )
            .filter(|_| !truncated)
            .and_then(|path| ShapeKind::from_path(&path, b))
        } else {
            Self::shape_kind(n)
        };
        let Some(shape) = shape else {
            return Ok(None);
        };
        let prop = |k| self.get(n, k);
        let mut fill =
            hex(prop("fill-color")).filter(|_| prop("fill") != "none" && shape != ShapeKind::Line);
        if let Some(c) = &mut fill
            && let Some(opacity) = prop("opacity").strip_suffix('%')
        {
            c[3] = (number(opacity, 100.).clamp(0., 100.) * 2.55).round() as u8;
        }
        // One colour stands for the gradient where only one can be shown.
        if let Some(brush) = self.gradient(n)
            && let Brush::Linear(_, stops) | Brush::Radial(_, stops) = &brush
            && let Some((_, crate::edit::Ink::Rgb(c))) = stops.first()
            && shape != ShapeKind::Line
        {
            fill = Some(*c);
        }
        let stroke = hex(prop("stroke-color"))
            .or_else(|| (shape == ShapeKind::Line).then_some(INK))
            .filter(|_| prop("stroke") != "none")
            .map(|c| (c, dim(prop("stroke-width")).clamp(1., 256.)));
        Ok(Some(ElementKind::Shape {
            shape,
            fill,
            stroke,
            paragraphs: self.paragraphs(n, remaining)?,
        }))
    }
}

/// What the editor knows of a page.
pub(crate) struct PageObjects {
    /// Which of its children the editor has as objects.
    pub(crate) children: Vec<usize>,
    /// Whether it does not show what is on its master.
    pub(crate) hides_master: bool,
}

pub(crate) fn page_objects(parts: &Parts) -> Result<Vec<PageObjects>> {
    let mut pictures = paint::Pictures::default();
    let mut budget = Budget::for_open(&mut pictures);
    let doc = pages_xml(parts, &mut budget)?;
    let styles = xml(parts, "styles.xml", &mut budget)?;
    let lookup = build_styles(&doc, &styles);
    Ok(index::pages(&doc)
        .map(|page| PageObjects {
            children: page
                .children()
                .filter(Node::is_element)
                .enumerate()
                .filter(|(_, n)| lookup.object(*n, page).is_some())
                .map(|(i, _)| i)
                .collect(),
            hides_master: lookup.hides_master(page),
        })
        .collect())
}

impl OdpSource {
    pub(crate) fn editable(
        &self,
        // With `whole` its designs are put back after that, with all their objects.
        (index, whole): (usize, bool),
        mut slide: EditableSlide,
        media: &mut ppt::Media,
        remaining: &mut usize,
        search_room: &mut usize,
        raster: &impl Fn(&Slide) -> Result<Vec<u8>>,
    ) -> Result<Option<EditableSlide>> {
        let mut pictures = paint::Pictures::default();
        let mut budget = Budget::for_slide(&mut pictures);
        let mut search_pictures = paint::Pictures::default();
        let mut search_budget = Budget::for_slide(&mut search_pictures);
        let page_xml = self.index.page(&self.parts, index)?;
        let doc = parse_xml(page_xml.as_bytes(), &mut budget)?;
        let styles = xml(&self.parts, "styles.xml", &mut budget)?;
        let mut lookup = build_styles(&doc, &styles);
        lookup.2 = Some(&self.page_names);
        let page = index::pages(&doc).next().context("missing ODP slide")?;
        lookup.3 = super::fields::Fields::of(&lookup, page, index);
        slide.layout_rtl = match lookup.get(page, "writing-mode") {
            "rl-tb" | "rl" => Some(true),
            "lr-tb" | "lr" => Some(false),
            _ => None,
        };
        let master = lookup
            .lookup(styles.root(), "master-page", page.a("master-page-name"))
            .or_else(|| lookup.lookup(page, "master-page", page.a("master-page-name")))
            .unwrap_or(doc.root());
        let bg = lookup.background_of(page, master);
        let style = lookup.get(page, "transition-style");
        slide.motion.transition = crate::edit::Transition::from_odp(
            style,
            lookup.get(page, "transition-speed"),
            ["type", "subtype", "direction"].map(|key| lookup.get(page, key)),
        );
        slide.background_fill = lookup.background(bg, &self.parts, Some(media));
        slide.inherits_background = slide.background_fill.is_none();
        if let Some(fill) = &slide.background_fill {
            slide.background = fill.swatch();
        }
        let hidden = lookup.hides_master(page);
        slide.hide_master_graphics = hidden;
        let mut order = vec![];
        let mut foreign = 0;
        let layers = [master, page].into_iter();
        for layer in layers.filter(|n| n.is_element() && (!hidden || *n != master)) {
            for (i, n) in painted(layer) {
                if whole && layer == master && whole_elsewhere(n) {
                    continue;
                }
                let hyperlink = lookup.link(n);
                let Some((n, b, t, flip)) = lookup.object(n, layer) else {
                    if layer == page && is_drawing(n) {
                        order.push(PaintSlot::Foreign(foreign));
                        foreign += 1;
                    }
                    continue;
                };
                if slide.elements.len() >= MAX_ELEMENTS_PER_SLIDE {
                    return Ok(None);
                }
                let (cx, cy) = point(t, (b.x + b.w / 2., b.y + b.h / 2.));
                let w = b.w * t.sx.hypot(t.ky);
                let h = b.h * t.sy.hypot(t.kx);
                let mut bounds = Box2::new(cx - w / 2., cy - h / 2., w, h);
                let host = chart_host(n);
                // A frame alone in a group says what the group itself does not.
                let words = |key: &str| {
                    let all = [Some(n), host].into_iter().flatten();
                    all.filter_map(|n| n.child(key).text())
                        .find(|text| !text.is_empty())
                        .unwrap_or("")
                };
                let info = crate::edit::ObjectInfo {
                    name: (!n.a("name").is_empty()).then(|| n.a("name").into()),
                    description: words("desc").into(),
                    title: words("title").into(),
                    ..Default::default()
                };
                let alt = if info.description.is_empty() {
                    info.title.clone()
                } else {
                    info.description.clone()
                };
                let image = |format, bytes| ElementKind::Image {
                    format,
                    bytes,
                    alt: if alt.len() <= MAX_ALT_TEXT_BYTES {
                        alt.clone()
                    } else {
                        String::new()
                    },
                    crop: Default::default(),
                    effects: {
                        let percent = |key, default| {
                            number(lookup.get(n, key).trim_end_matches('%'), default)
                                .clamp(-100., 100.) as i16
                        };
                        let [r, g, b, _] = hex(lookup.get(n, "stroke-color")).unwrap_or(INK);
                        crate::edit::PictureEffects {
                            transparency: (100 - percent("image-opacity", 100.).max(0)) as u8,
                            brightness: percent("luminance", 0.),
                            contrast: percent("contrast", 0.),
                            border: if lookup.get(n, "stroke") == "solid" {
                                dim(lookup.get(n, "stroke-width")).round().clamp(0., 100.) as u8
                            } else {
                                0
                            },
                            border_color: if lookup.get(n, "stroke") == "solid" {
                                [r, g, b]
                            } else {
                                [0; 3]
                            },
                            ..Default::default()
                        }
                    },
                    lock_ratio: true,
                };
                let mut rotation_deg = t.ky.atan2(t.sx).to_degrees();
                let clip = plugin(n.child("plugin"), &self.parts, media);
                let mut connector = None;
                let mut rasterized = false;
                let kind = if n.tag() == "connector" {
                    let route = match n.a("type") {
                        "curve" => "curvedConnector3",
                        "standard" | "lines" => "bentConnector3",
                        _ => "straightConnector1",
                    };
                    connector = Some(crate::edit::Connector {
                        preset: Ready::find(route).context("unknown connector route")?,
                        original: None,
                        ends: [None, None],
                    });
                    ElementKind::Kept {
                        what: crate::edit::KeptKind::Connector,
                        name: n.a("name").into(),
                        hidden: false,
                        stroke: Some((
                            hex(lookup.get(n, "stroke-color")).unwrap_or(INK),
                            dim(lookup.get(n, "stroke-width")).clamp(1., 256.),
                        )),
                    }
                } else if let Some(data) =
                    host.and_then(|host| crate::chart::Chart::odp(host, &self.parts))
                {
                    ElementKind::Chart(data)
                } else if let Some((format, bytes)) = n
                    .children()
                    .filter(|c| c.tag() == "image")
                    .filter_map(|c| resolve("content.xml", c.a("href")))
                    .find_map(|key| media.picture(&self.parts, &key))
                {
                    image(format, bytes)
                } else if let Some((mask, format, bytes)) = lookup.masked(n, &self.parts, media) {
                    let mut cut = image(format, bytes);
                    if let ElementKind::Image { effects, .. } = &mut cut {
                        effects.mask = mask;
                    }
                    cut
                } else if let Some(c) = &clip {
                    let poster = c.icon()?;
                    image(poster.format, poster.bytes)
                } else if let Some(kind) = lookup.native(n, b, remaining)? {
                    kind
                } else {
                    // Render only this object, in its own local coordinates.
                    rasterized = true;
                    rotation_deg = 0.;
                    if let Some(rect) = usvg::tiny_skia_path::Rect::from_xywh(b.x, b.y, b.w, b.h)
                        .and_then(|r| r.transform(t))
                    {
                        bounds = Box2::new(rect.left(), rect.top(), rect.width(), rect.height());
                    }
                    let mut art = Slide::new(bounds.w.max(1.), bounds.h.max(1.), false)?;
                    lookup.draw(
                        layer,
                        std::iter::once(n),
                        &mut art,
                        &self.parts,
                        &mut vec![],
                        &mut budget,
                        0,
                        Transform::identity(),
                    )?;
                    // The object has its own display list. Check its budget
                    // before a placeholder or raster can hide missing artwork.
                    budget.finalize(&mut art);
                    ensure!(!art.truncated, "incomplete ODP object");
                    if matches!(n.tag(), "g" | "a")
                        && let Some(strokes) = stroke_bounds(&art.page.items)
                    {
                        bounds = around(bounds, strokes);
                        art.page.width = bounds.w.max(1.);
                        art.page.height = bounds.h.max(1.);
                    }
                    if art.page.items.is_empty() {
                        art.page.items.push(Item::Placeholder {
                            bounds,
                            reference: n.tag().into(),
                        })
                    }
                    apply(
                        &mut art,
                        0,
                        0,
                        Transform::from_translate(-bounds.x, -bounds.y),
                    );
                    crate::fonts::wait_for_fonts();
                    let png = raster(&art)?;
                    budget.spend(png.len())?;
                    image(ImageFormat::Png, png.into())
                };
                let gradient = matches!(kind, ElementKind::Shape { .. })
                    .then(|| lookup.gradient(n))
                    .flatten();
                // The element has no ID yet, so this is its place.
                order.push(PaintSlot::Editable(slide.elements.len() as u64));
                slide.elements.push(SlideElement {
                    hyperlink,
                    binding: None,
                    starter: if layer == master {
                        None
                    } else {
                        match n.a("class") {
                            "title" => Some(crate::edit::Starter::Title),
                            "subtitle" => Some(crate::edit::Starter::Subtitle),
                            "outline" | "object" | "graphic" | "table" | "chart" => {
                                Some(crate::edit::Starter::Body(1))
                            }
                            _ => None,
                        }
                    },
                    title: layer != master && n.a("class") == "title",
                    regions: if matches!(kind, ElementKind::Chart(_) | ElementKind::Image { .. }) {
                        regions(n, bounds, search_room, &self.parts, &mut search_budget)
                    } else {
                        Default::default()
                    },
                    ink: None,
                    clip,
                    odp_node: Some(if layer == master {
                        Object::Master
                    } else if rasterized {
                        Object::Rasterized(i)
                    } else {
                        Object::Page(i)
                    }),
                    id: 0,
                    bounds,
                    flip,
                    rotation_deg,
                    kind,
                    info,
                    footer: match n.a("class") {
                        "footer" => Some(crate::edit::footer::Slot::Footer),
                        "page-number" => Some(crate::edit::footer::Slot::Number),
                        "date-time" => Some(crate::edit::footer::Slot::Date),
                        _ => None,
                    },
                    connector,
                    appearance: {
                        let preset = |key, values: &[&str]| {
                            let value = lookup.get(n, key).rsplit('-').next().unwrap_or_default();
                            values.iter().position(|s| *s == value)
                        };
                        let mut appearance = crate::edit::Appearance {
                            dash: preset("stroke-dash", crate::edit::DASHES),
                            ends: ["marker-start", "marker-end"]
                                .map(|key| preset(key, crate::edit::ENDS)),
                            fill: gradient,
                            ..Default::default()
                        };
                        if lookup.get(n, "shadow") == "visible" {
                            appearance.effects[0] =
                                Some(if dim(lookup.get(n, "shadow-offset-x")) > 4.5 {
                                    2
                                } else {
                                    1
                                });
                        }
                        appearance
                    },
                    text_frame: Default::default(),
                    groups: vec![],
                    group_info: vec![],
                    origin: Default::default(),
                    keep_look: false,
                });
            }
        }
        if foreign > 0 {
            slide.paint_order = Arc::new(order);
        }
        Ok(Some(slide))
    }

    pub(crate) fn picture_regions(
        &self,
        index: usize,
        b: Box2,
        room: &mut usize,
    ) -> Arc<[crate::find::Region]> {
        let mut pictures = paint::Pictures::default();
        let Ok(page_xml) = self.index.page(&self.parts, index) else {
            return Default::default();
        };
        let Ok(doc) = parse_xml(page_xml.as_bytes(), &mut Budget::for_slide(&mut pictures)) else {
            return Default::default();
        };
        let Some(page) = index::pages(&doc).next() else {
            return Default::default();
        };
        regions(
            page,
            b,
            room,
            &self.parts,
            &mut Budget::for_slide(&mut pictures),
        )
    }
}

fn regions(
    n: N,
    frame: Box2,
    room: &mut usize,
    parts: &Parts,
    budget: &mut Budget,
) -> Arc<[crate::find::Region]> {
    use crate::find::{Regions, Source};
    let mut out = Regions::default();
    for p in n
        .descendants()
        .filter(|v| matches!(v.tag(), "p" | "h" | "desc" | "title" | "object"))
    {
        if p.ancestors()
            .any(|a| matches!(a.tag(), "notes" | "annotation"))
        {
            continue;
        }
        let area = p
            .ancestors()
            .take_while(|a| *a != n)
            .find(|a| !a.a("width").is_empty())
            .map_or(frame, |a| {
                Box2::new(
                    dim(a.a("x")),
                    dim(a.a("y")),
                    dim(a.a("width")),
                    dim(a.a("height")),
                )
            });
        if p.tag() == "object" {
            if p.a("href").is_empty() {
                continue;
            }
            if let Some(dir) = resolve("content.xml", p.a("href").trim_end_matches('/'))
                && let Ok(doc) = xml(parts, &format!("{dir}/content.xml"), budget)
                && doc.root_element().find("chart").is_element()
            {
                for label in doc.descendants().filter(|v| v.tag() == "p") {
                    out.add(Source::Chart, &odp_label(label), frame, area, room);
                }
            }
            continue;
        }
        if p.tag() == "title" && p.find("p").is_element() {
            continue;
        }
        let text = odp_label(p);
        let source = if p.ancestors().any(|a| a.tag() == "chart") {
            Source::Chart
        } else {
            Source::Picture
        };
        out.add(source, &text, frame, area, room);
    }
    out.0.into()
}

fn line_ends(n: N) -> [f32; 4] {
    ["x1", "y1", "x2", "y2"].map(|key| dim(n.a(key)))
}

fn line_box([x, y, u, v]: [f32; 4]) -> Box2 {
    Box2::new(
        x.min(u),
        y.min(v),
        (u - x).abs().max(1.),
        (v - y).abs().max(1.),
    )
}

fn around(a: Box2, b: Box2) -> Box2 {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    let right = (a.x + a.w).max(b.x + b.w);
    let bottom = (a.y + a.h).max(b.y + b.h);
    Box2::new(x, y, right - x, bottom - y)
}

/// The box around the strokes of a drawing. They reach over the edges of its objects, by as
/// much as the viewer draws them: a transform does not change how thick they are.
fn stroke_bounds(items: &[Item]) -> Option<Box2> {
    items
        .iter()
        .filter_map(|item| {
            let line;
            let (path, stroke) = match item {
                Item::Shape(shape) => (&shape.path, shape.stroke.as_ref()?),
                Item::Connector { points, stroke } => {
                    let (first, rest) = points.split_first()?;
                    let mut path = PathBuilder::new();
                    path.move_to(first.0, first.1);
                    for (x, y) in rest {
                        path.line_to(*x, *y);
                    }
                    line = path.finish()?;
                    (&line, stroke)
                }
                _ => return None,
            };
            let pen = usvg::tiny_skia_path::Stroke {
                width: stroke.width,
                miter_limit: stroke.miter,
                line_cap: stroke.cap,
                line_join: stroke.join,
                dash: None,
            };
            let r = path.stroke(&pen, 1.)?.bounds();
            Some(Box2::new(r.left(), r.top(), r.width(), r.height()))
        })
        .reduce(around)
}

/// The object to look for a chart in: this one, or the frame that a group has and nothing
/// else. With other objects in the group, the chart alone would leave them out.
fn chart_host(n: N) -> Option<N> {
    if n.tag() != "g" {
        return Some(n);
    }
    let mut inside = n.children().filter(|c| c.is_element() && is_drawing(*c));
    let only = inside.next().filter(|c| c.tag() == "frame")?;
    let moved = [n, only].iter().any(|n| !n.a("transform").is_empty());
    (inside.next().is_none() && !moved).then_some(only)
}

/// Whether this group of a master page also comes whole, as a package right after it.
/// Then its drawing here is only for other programs, and for when the package is damaged.
fn whole_elsewhere(n: N) -> bool {
    n.tag() == "g"
        && n.next_sibling_element()
            .is_some_and(|next| next.tag() == "design-source")
}

fn odp_label(p: N) -> String {
    let mut text = String::new();
    for node in p.descendants() {
        if node.is_text() {
            text.push_str(node.text().unwrap_or(""))
        } else if node.tag() == "s" {
            text.push(' ')
        } else if node.tag() == "tab" {
            text.push('\t')
        }
    }
    text
}

fn plugin(node: N, parts: &Parts, media: &mut ppt::Media) -> Option<Arc<crate::edit::media::Clip>> {
    use crate::edit::media::{Clip, Play};
    if !node.is_element() {
        return None;
    }
    let path = resolve("content.xml", node.a("href"))?;
    let mut clip = Clip::new(path.rsplit_once('.')?.1, media.payload(parts, &path).ok()?).ok()?;
    let params = || node.children().filter(|n| n.tag() == "param");
    let value = |key: &str| {
        params()
            .find(|n| n.a("name") == key)
            .map_or("", |n| n.a("value"))
    };
    let number = |key: &str| value(key).parse().unwrap_or(0);
    clip.play = Play {
        looping: value("Loop") == "true",
        muted: value("Mute") == "true",
        automatic: value("AutoPlay") == "true",
        hide: value("HideWhenStopped") == "true",
        volume: value("Volume").parse::<u32>().unwrap_or(80000).min(100000),
        start: number("TrimStart"),
        tail: number("TrimEnd"),
        fade_in: number("FadeIn"),
        fade_out: number("FadeOut"),
        slides: number("Slides").max(1),
        narration: false,
        bookmarks: params()
            .filter(|n| n.a("name") == "Bookmark")
            .take(256)
            .filter_map(|n| {
                let (time, name) = n.a("value").split_once(':')?;
                (name.len() <= 256).then_some((time.parse().ok()?, name.into()))
            })
            .collect(),
    };
    clip.captions = resolve("content.xml", value("Captions")).and_then(|p| media.track(parts, &p));
    Some(Arc::new(clip))
}
