// SPDX-License-Identifier: MPL-2.0
//! Open a slide for editing with everything on it. Objects the editor has no
//! tools for stay objects that can be moved and deleted, and each knows the
//! XML it came from.
use super::{
    editable::{cell_look, crop_of, paragraphs, resolve_placeholder, table},
    *,
};
use crate::{
    edit::{
        EditableSlide, ElementKind, Flip, KeptKind, Looks, MAX_ALT_TEXT_BYTES, MAX_DECK_TEXT_BYTES,
        MAX_ELEMENTS_PER_SLIDE, MAX_GROUP_DEPTH, MAX_SLIDE_BODY_TEXT_BYTES, MAX_SLIDE_GLYPHS,
        Ready, ShapeKind, SlideElement, TextFrame, valid_paragraphs,
    },
    keep::{
        ElementOrigin, GroupOrigin, Layout, NS_A, NS_P, NS_R, Origin, SlideOrigin, frame, lead,
        parse, placed,
    },
};

/// A slide for the editor, and the groups on it by their number.
pub(crate) struct Opened {
    pub(crate) slide: EditableSlide,
    pub(crate) groups: Vec<(u64, GroupOrigin)>,
}

/// Lines have no height, and still have to be found by the pointer.
const THIN: f32 = 0.01;

fn root<'a>(parts: &'a Parts, path: &str) -> Result<Xml<'a>> {
    if parts.contains_key(path) {
        parse(parts, path)
    } else {
        Ok(Xml::parse("<empty/>")?)
    }
}

impl SlideElement {
    /// Imported objects normally retain their original XML unchanged. Read
    /// portable properties only when someone samples the object.
    pub(crate) fn sampled_appearance(&self) -> crate::edit::Appearance {
        use crate::edit::{Brush, CAPS, COMPOUNDS, DASHES, ENDS, Ink, JOINS};
        let mut look = self.appearance.clone();
        let Some(origin) = self.origin.get() else {
            return look;
        };
        let Some(parts) = origin.deck.parts() else {
            return look;
        };
        let Ok(doc) = parse(parts, &origin.path) else {
            return look;
        };
        let Some(object) = doc
            .descendants()
            .find(|n| n.is_element() && n.range() == origin.range)
        else {
            return look;
        };
        let pr = object.child("spPr");
        let line = pr.child("ln");
        let choice = |values: &[&str], value: &str| values.iter().position(|s| *s == value);
        if look.line_style.is_none() {
            look.dash = look
                .dash
                .or_else(|| choice(DASHES, line.child("prstDash").a("val")));
            look.cap = look.cap.or_else(|| choice(CAPS, line.a("cap")));
            look.compound = look.compound.or_else(|| choice(COMPOUNDS, line.a("cmpd")));
            look.join = look
                .join
                .or_else(|| JOINS.iter().position(|name| line.child(name).is_element()));
            for (end, tag) in look.ends.iter_mut().zip(["headEnd", "tailEnd"]) {
                *end = end.or_else(|| choice(ENDS, line.child(tag).a("type")));
            }
        }
        look.original_fx = look
            .original_fx
            .or_else(|| super::effects::original(object));
        // Angle and opacity overrides refer to the original XML. A different
        // target may have no gradient or picture to patch.
        let angle = look.angle.take();
        let opacity = look.opacity.take();
        if look.fill.is_none()
            && (pr.child("gradFill").is_element()
                || pr.child("blipFill").is_element()
                || pr.child("pattFill").is_element())
            && let Ok(theme) = theme_of(parts, &origin.path)
        {
            let gradient = pr.child("gradFill");
            let path = gradient.child("path");
            if gradient.child("lin").is_element() || path.is_element() {
                let stops: Vec<_> = gradient
                    .child("gsLst")
                    .children()
                    .filter(|n| n.tag() == "gs")
                    .filter_map(|n| {
                        Some((
                            n.pct("pos", 0.).round().clamp(0., 100000.) as u32,
                            Ink::Rgb(theme.color(n)?),
                        ))
                    })
                    .take(32)
                    .collect();
                if stops.len() >= 2 && path.is_element() {
                    look.fill = Some(Brush::Radial(crate::edit::Radial::read(path), stops));
                } else if stops.len() >= 2 {
                    let degrees =
                        (gradient.child("lin").num("ang", 0.) / 60000.).rem_euclid(360.) as u16;
                    look.fill = Some(Brush::Linear(angle.unwrap_or(degrees), stops));
                }
            } else if pr.child("blipFill").is_element() {
                let fill = pr.child("blipFill");
                let mut pictures = paint::Pictures::default();
                let mut budget = Budget::for_slide(&mut pictures);
                if let Ok(rels) =
                    Relations::load(parts, &origin.path, &mut budget, &mut vec![], &doc)
                {
                    let id = super::picture_id(fill, &rels, parts);
                    let mut media = Media::new(crate::edit::MAX_IMAGE_BYTES);
                    if !rels.external.contains(id)
                        && let Some(key) = rels.ids.get(id)
                        && let Some((format, bytes)) = media.picture(parts, key)
                    {
                        let alpha = fill.child("blip").child("alphaModFix").pct("amt", 100000.);
                        let opacity = opacity.unwrap_or_else(|| {
                            (alpha * 255. / 100000.).round().clamp(0., 255.) as u8
                        });
                        look.fill = Some(Brush::Picture(
                            format,
                            bytes,
                            opacity,
                            fill.child("tile").is_element(),
                        ));
                    }
                }
            } else {
                let pattern = pr.child("pattFill");
                if let Some(index) = choice(crate::edit::PATTERNS, pattern.a("prst"))
                    && let Some(fg) = theme.color(pattern.child("fgClr"))
                    && let Some(bg) = theme.color(pattern.child("bgClr"))
                {
                    look.fill = Some(Brush::Pattern(index, Ink::Rgb(fg), Ink::Rgb(bg)));
                }
            }
        }
        look
    }
}

/// The colours a slide goes by.
pub(crate) fn theme_of(parts: &Parts, slide: &str) -> Result<Theme> {
    let layout = lead(parts, slide, "slideLayout").unwrap_or_default();
    let slide = root(parts, slide)?;
    layout_theme(parts, &layout, slide.root_element())
}

/// The lines of the theme of a slide, for [`crate::keep::line_of_theme`].
pub(crate) fn theme_lines(parts: &Parts, slide: &str) -> Result<Vec<String>> {
    let layout = lead(parts, slide, "slideLayout").unwrap_or_default();
    let master = lead(parts, &layout, "slideMaster").unwrap_or_default();
    let theme = lead(parts, &master, "theme").unwrap_or_default();
    let doc = root(parts, &theme)?;
    let lines = doc.root_element().find("lnStyleLst");
    Ok(lines
        .children()
        .filter(|n| n.tag() == "ln")
        .map(crate::keep::line_of_theme)
        .collect())
}

/// The same for a layout.
pub(crate) fn theme_of_layout(parts: &Parts, layout: &str) -> Result<Theme> {
    let doc = root(parts, layout)?;
    layout_theme(parts, layout, doc.root_element())
}

fn layout_theme(parts: &Parts, layout: &str, slide: N) -> Result<Theme> {
    let master = lead(parts, layout, "slideMaster").unwrap_or_default();
    let theme = lead(parts, &master, "theme").unwrap_or_default();
    let (layout, master) = (root(parts, layout)?, root(parts, &master)?);
    let doc = root(parts, &theme)?;
    let mut theme = Theme::new(doc.root_element());
    apply_color_maps(
        &mut theme,
        [master.root_element(), layout.root_element(), slide],
    );
    Ok(theme)
}

/// What a title or list on this slide has from its layout and master.
/// `lines` is its text now, if the editor knows it.
pub(crate) fn worn(
    parts: &Parts,
    slide: &str,
    object: N,
    el: &SlideElement,
    was: &ElementOrigin,
) -> Result<crate::keep::Worn> {
    let layout = lead(parts, slide, "slideLayout").unwrap_or_default();
    let master = lead(parts, &layout, "slideMaster").unwrap_or_default();
    let (layout, master) = (root(parts, &layout)?, root(parts, &master)?);
    let (layout, master) = (layout.root_element(), master.root_element());
    let [on_layout, on_master] = [layout, master].map(|n| n.child("cSld").child("spTree"));
    let styles = master.child("txStyles");
    let none = object.document().root();
    let (chain, style) = resolve_placeholder(object, on_layout, on_master, styles, none);
    let bodies = chain.map(|n| n.child("txBody"));
    let (text, stroke) = match &el.kind {
        ElementKind::Shape {
            paragraphs, stroke, ..
        } => (Some(&paragraphs[..]), *stroke),
        _ => (None, None),
    };
    let mut worn = crate::keep::worn(bodies, style, text, el.text_frame.changes(&was.text_frame));
    let old = was.kind.outline().flatten();
    let same_ink = stroke.zip(old).is_some_and(|(now, old)| now.0 == old.0);
    worn.dress_line(chain.map(|n| n.child("spPr").child("ln")), stroke, same_ink);
    Ok(worn)
}

/// The row and the column of a cell, and how many of them the table has.
type Place = ((usize, usize), (usize, usize));

/// How the texts of cells look at two places each, a place being the row and
/// the column, and how many of them the table has: the style of a table gives
/// a heading, for example, its own look. The cells go by where they start in
/// the table. None where both looks are the same.
pub(crate) fn restyled(
    was: &ElementOrigin,
    asked: &[(u32, [Place; 2])],
) -> Result<Vec<Option<Looks>>> {
    let mut out = vec![None; asked.len()];
    let Some(parts) = was.deck.parts().filter(|_| !asked.is_empty()) else {
        return Ok(out);
    };
    let doc = parse(parts, &was.path)?;
    let object = doc
        .descendants()
        .find(|n| n.is_element() && n.range() == was.range)
        .context("the object is not in its file")?;
    let tbl = object.find("tbl");
    let base = was.range.start;
    let theme = theme_of(parts, &was.path)?;
    let path = lead(parts, crate::keep::PRESENTATION, "tableStyles").unwrap_or_default();
    let styles = root(parts, &path)?;
    let styles = table_styles(styles.root());
    let cells: HashMap<usize, N> = tbl
        .children()
        .filter(|n| n.tag() == "tr")
        .flat_map(|row| row.children())
        .filter(|n| n.tag() == "tc")
        .map(|n| (n.range().start - base, n))
        .collect();
    for ((at, places), out) in asked.iter().zip(&mut out) {
        let Some(cell) = cells.get(&(*at as usize)) else {
            continue;
        };
        let looks = places.map(|(place, size)| cell_look(&theme, &styles, tbl, place, size));
        if looks[0] != looks[1] {
            let none = doc.root();
            let body = cell.child("txBody");
            *out = Some(
                looks.map(|look| paragraphs(&theme, [body, none, none], none, look, Some(base))),
            );
        }
    }
    Ok(out)
}

/// The colour of a background: its own, the first of a gradient, or none for
/// a picture.
fn ground(theme: &Theme, bg: N) -> [u8; 4] {
    let pr = bg.child("bgPr");
    paint(theme, pr)
        .flatten()
        .or_else(|| theme.color(bg.child("bgRef")))
        .unwrap_or(if pr.child("blipFill").is_element() {
            [0; 4]
        } else {
            [255; 4]
        })
}

/// How an element is filled, when it says so itself.
fn paint(theme: &Theme, pr: N) -> Option<Option<[u8; 4]>> {
    if !pr.is_element() {
        return None;
    }
    pr.children().find_map(|n| match n.tag() {
        "noFill" | "blipFill" | "grpFill" => Some(None),
        "solidFill" => Some(theme.color(n)),
        "gradFill" => Some(
            n.child("gsLst")
                .children()
                .find_map(|stop| theme.color(stop)),
        ),
        "pattFill" => Some(theme.color(n.child("fgClr"))),
        _ => None,
    })
}

/// A layout of `deck` for slides to go by.
pub(crate) fn layout(deck: &Deck, path: &str) -> Result<Layout> {
    let parts = deck.parts().context("not a PowerPoint presentation")?;
    let doc = root(parts, path)?;
    let theme = theme_of_layout(parts, path)?;
    let master = lead(parts, path, "slideMaster").unwrap_or_default();
    let master = root(parts, &master)?;
    let bg = [&doc, &master]
        .map(|doc| doc.root_element().child("cSld").child("bg"))
        .into_iter()
        .find(Node::is_element);
    Ok(Layout {
        theme: Default::default(),
        deck: deck.clone(),
        path: path.into(),
        background: bg.map_or([255; 4], |bg| ground(&theme, bg)),
        ink: theme.scheme("tx1"),
    })
}

/// The usual names for the namespaces the editor writes.
pub(super) fn usual(root: N, tag: &str) -> bool {
    let known = |prefix: &str, uri: &str| root.lookup_namespace_uri(Some(prefix)) == Some(uri);
    let free = |prefix: &str| root.lookup_namespace_uri(Some(prefix)).is_none();
    root.tag() == tag
        && root.tag_name().namespace() == Some(NS_P)
        && (known("p", NS_P) || (tag == "sld" && free("p")))
        && (known("a", NS_A) || free("a"))
        && (known("r", NS_R) || free("r"))
}

struct Reader<'a, 'b> {
    search: &'a mut Budget<'b>,
    room: &'a mut usize,
    deck: &'a Deck,
    parts: &'a Parts,
    path: &'a str,
    theme: &'a Theme,
    layout: N<'a>,
    master: N<'a>,
    styles: N<'a>,
    none: N<'a>,
    rels: &'a Relations,
    tables: &'a HashMap<&'a str, N<'a>>,
    elements: Vec<SlideElement>,
    groups: Vec<(u64, GroupOrigin)>,
    next: u64,
    /// How many elements there can be after the object that is read now, so each object
    /// after it still has room for one.
    limit: usize,
}

/// The objects in a group or on a slide.
fn objects(tree: N<'_>) -> Vec<N<'_>> {
    tree.children()
        .filter(|n| n.is_element() && !matches!(n.tag(), "nvGrpSpPr" | "grpSpPr" | "extLst"))
        .collect()
}

impl<'a> Reader<'a, '_> {
    /// False when the object is drawn in a way its group can't give up.
    fn object(
        &mut self,
        n: N<'a>,
        groups: &[u64],
        placements: &[Placement],
        media: &mut Media,
    ) -> Result<bool> {
        if n.tag() == "grpSp" {
            let mark = (self.elements.len(), self.groups.len(), media.mark());
            if self.group(n, groups, placements, media)? {
                return Ok(true);
            }
            // A group with too much in it is one object, without the pictures in it.
            self.elements.truncate(mark.0);
            self.groups.truncate(mark.1);
            media.back_to(mark.2);
        }
        if self.elements.len() >= self.limit {
            ensure!(!groups.is_empty(), "element limit");
            return Ok(false);
        }
        let chain = resolve_placeholder(n, self.layout, self.master, self.styles, self.none);
        let mut boxes = vec![];
        placed(n, &mut boxes);
        let xf = boxes
            .iter()
            .map(|n| frame(*n).1)
            .find(|xf| xf.child("ext").is_element())
            .unwrap_or(first(&chain.0.map(|n| n.child("spPr")), "xfrm"));
        let hidden = boxes.iter().any(|n| {
            n.children()
                .any(|c| c.tag().starts_with("nv") && c.child("cNvPr").yes("hidden"))
        }) || !xf.is_element();
        let (off, ext) = (xf.child("off"), xf.child("ext"));
        let mut bounds = Box2::new(
            off.px("x"),
            off.px("y"),
            ext.px("cx").max(THIN),
            ext.px("cy").max(THIN),
        );
        let mut rotation_deg = xf.num("rot", 0.) / 60000.;
        let mut flip = Flip {
            across: !hidden && xf.yes("flipH"),
            down: !hidden && xf.yes("flipV"),
        };
        if hidden {
            bounds = Box2::new(0., 0., 1., 1.);
            rotation_deg = 0.;
        } else {
            for placement in placements.iter().rev() {
                (bounds, rotation_deg) = placement.apply(bounds, rotation_deg, &mut flip);
            }
            if !placements.is_empty() {
                rotation_deg = rotation_deg.rem_euclid(360.);
            }
        }
        let text_frame = TextFrame::read(&chain.0.map(|n| n.child("txBody").child("bodyPr")));
        let clip = (!hidden)
            .then(|| super::clips::read(n, self.rels, self.parts, media))
            .flatten();
        let kind = if hidden {
            None
        } else {
            self.kind(n, chain, media, clip.as_deref())
        }
        .unwrap_or_else(|| {
            let name = n.find("cNvPr");
            let text = [name.a("descr"), name.a("title"), name.a("name")]
                .into_iter()
                .find(|text| !text.trim().is_empty() && text.len() <= MAX_ALT_TEXT_BYTES)
                .unwrap_or("");
            let what = what(n);
            let line = what == KeptKind::Connector && !hidden;
            ElementKind::Kept {
                what,
                name: text.into(),
                hidden,
                stroke: line
                    .then(|| {
                        let own = n.child("spPr").child("ln");
                        self.theme.outline(&[own], n.child("style").child("lnRef"))
                    })
                    .flatten(),
            }
        });
        let joints = n.child("nvCxnSpPr").child("cNvCxnSpPr");
        let holds = ["stCxn", "endCxn"].map(|end| {
            let to = Some(joints.child(end)).filter(Node::is_element)?;
            Some((to.a("id").to_owned(), to.a("idx").parse().ok()?))
        });
        let locks = n.child("nvSpPr").child("cNvSpPr").child("spLocks");
        let footer = chain
            .0
            .into_iter()
            .find_map(|shape| crate::edit::footer::Slot::read(ph(shape).a("type")));
        let ink = if matches!(
            kind,
            ElementKind::Kept {
                what: KeptKind::Ink,
                ..
            }
        ) {
            read_ink(n.find("contentPart"), self.rels, self.parts, self.search)
        } else {
            None
        };
        self.elements.push(SlideElement {
            ink,
            hyperlink: None,
            title: chain
                .0
                .iter()
                .any(|shape| matches!(ph(*shape).a("type"), "title" | "ctrTitle")),
            info: crate::edit::ObjectInfo::for_element(n, &kind),
            group_info: crate::edit::ObjectInfo::parents(n, groups, self.elements.last()),
            footer,
            id: 0,
            bounds,
            rotation_deg,
            flip,
            text_frame,
            groups: groups.to_vec(),
            origin: Origin::of(ElementOrigin {
                clip: clip.clone(),
                has_3d: n
                    .descendants()
                    .any(|c| matches!(c.tag(), "scene3d" | "sp3d")),
                preserved_effect: n.descendants().any(|child| match child.tag() {
                    "effectLst" => child.children().any(|c| {
                        c.is_element()
                            && !matches!(
                                c.tag(),
                                "glow"
                                    | "innerShdw"
                                    | "outerShdw"
                                    | "prstShdw"
                                    | "reflection"
                                    | "softEdge"
                            )
                    }),
                    "effectDag" | "scene3d" | "sp3d" => true,
                    _ => false,
                }),
                linear_fill: n.child("spPr").child("gradFill").child("lin").is_element(),
                picture_fill: n.child("spPr").child("blipFill").child("blip").is_element(),
                deck: self.deck.clone(),
                path: self.path.into(),
                range: n.range(),
                bounds,
                rotation_deg,
                flip,
                text_frame,
                kind: kind.clone(),
                inside: !placements.is_empty(),
                placeholder: ph(n).is_element(),
                number_slot: footer == Some(crate::edit::footer::Slot::Number),
                number: n.find("cNvPr").a("id").to_owned(),
                holds,
                one_form: locks.yes("noChangeShapeType"),
                no_handles: locks.yes("noAdjustHandles"),
            }),
            regions: if let ElementKind::Chart(chart) = &kind
                && n.tag() == "AlternateContent"
            {
                // Two forms of one chart, and each says the same words.
                chart.search_regions()
            } else if matches!(
                kind,
                ElementKind::Chart(_)
                    | ElementKind::SmartArt(_)
                    | ElementKind::Kept { .. }
                    | ElementKind::Image { .. }
            ) {
                search::object(self.parts, self.rels, n, bounds, self.search, self.room)
            } else {
                Default::default()
            },
            kind,
            clip,
            odp_node: None,
            keep_look: false,
            binding: crate::edit::Binding::read(ph(n), ph(chain.0[1])),
            starter: None,
            appearance: Default::default(),
            connector: if n.tag() == "cxnSp" && !hidden {
                Ready::read(n.child("spPr").child("prstGeom"))
                    .filter(Ready::is_line)
                    .map(|preset| crate::edit::Connector {
                        preset,
                        original: Some(preset),
                        ends: [None; 2],
                    })
            } else {
                None
            },
        });
        Ok(true)
    }

    fn group(
        &mut self,
        n: N<'a>,
        groups: &[u64],
        placements: &[Placement],
        media: &mut Media,
    ) -> Result<bool> {
        if groups.len() >= MAX_GROUP_DEPTH {
            return Ok(false);
        }
        let Some(placement) = Placement::of(n) else {
            return Ok(false);
        };
        let hidden = n.child("nvGrpSpPr").child("cNvPr").yes("hidden");
        if hidden {
            return Ok(false);
        }
        let objects = objects(n);
        let limit = self.limit;
        if self.elements.len() + objects.len() > limit {
            return Ok(false);
        }
        let id = self.next;
        self.next += 1;
        let (mut inner, mut around) = (groups.to_vec(), placements.to_vec());
        inner.push(id);
        around.extend(placement);
        let start = self.elements.len();
        for (after, object) in (0..objects.len()).rev().zip(objects) {
            self.limit = limit - after;
            let fits = self.object(object, &inner, &around, media)?;
            self.limit = limit;
            if !fits {
                return Ok(false);
            }
        }
        // An empty group is an object without a place of its own.
        if self.elements.len() == start {
            return Ok(false);
        }
        let members = self.elements[start..]
            .iter()
            .filter_map(|el| {
                let at = el.origin.get()?.range.start;
                Some((at, el.groups.len() - inner.len()))
            })
            .collect();
        self.groups.push((
            id,
            GroupOrigin {
                deck: self.deck.clone(),
                path: self.path.into(),
                range: n.range(),
                members,
            },
        ));
        Ok(true)
    }

    /// What the object is for the editor, if it has tools for it.
    fn kind(
        &self,
        n: N<'a>,
        (mut chain, style): ([N<'a>; 3], N<'a>),
        media: &mut Media,
        clip: Option<&crate::edit::media::Clip>,
    ) -> Option<ElementKind> {
        let from = Some(n.range().start);
        let n = if n.tag() == "AlternateContent" && crate::equation::math(n).is_some() {
            let shape = n.child("Choice").child("sp");
            chain[0] = shape;
            shape
        } else if n.tag() == "AlternateContent" {
            // A chart of the newer form, which has an older one beside it.
            n.children()
                .filter(|c| c.tag() == "Choice" && crate::chart::Chart::knows(c.a("Requires")))
                .map(|c| c.child("graphicFrame"))
                .find(Node::is_element)
                .unwrap_or(n)
        } else {
            n
        };
        match n.tag() {
            "sp" => {
                let props = chain.map(|n| n.child("spPr"));
                let look = n.child("style");
                let fill = props
                    .iter()
                    .find_map(|pr| paint(self.theme, *pr))
                    .unwrap_or_else(|| {
                        let named = look.child("fillRef");
                        (named.a("idx") != "0")
                            .then(|| self.theme.color(named))
                            .flatten()
                    });
                let lines = props.map(|pr| pr.child("ln"));
                let stroke = self.theme.outline(&lines, look.child("lnRef"));
                let bare = fill.is_none() && stroke.is_none();
                let ready = first(&props, "prstGeom");
                let shape = if first(&props, "custGeom").is_element() {
                    ShapeKind::custom(
                        first(&props, "custGeom"),
                        props[0].child("xfrm").child("ext").px("cx"),
                        props[0].child("xfrm").child("ext").px("cy"),
                    )
                    .unwrap_or(ShapeKind::Other)
                } else if ready.a("prst").is_empty() {
                    if bare {
                        ShapeKind::TextBox
                    } else {
                        ShapeKind::Rect
                    }
                } else {
                    Ready::read(ready).map_or(ShapeKind::Other, |shape| ShapeKind::of(shape, bare))
                };
                let paragraphs = paragraphs(
                    self.theme,
                    chain.map(|n| n.child("txBody")),
                    style,
                    (self.theme.color(look.child("fontRef")), false),
                    from,
                );
                valid_paragraphs(&paragraphs).then_some(ElementKind::Shape {
                    shape,
                    fill,
                    stroke,
                    paragraphs,
                })
            }
            "graphicFrame" if n.find("chart").is_element() => crate::chart::Chart::ppt(
                self.parts,
                self.rels.ids.get(n.find("chart").a("id"))?,
                self.theme,
            )
            .map(ElementKind::Chart),
            "graphicFrame" if n.find("relIds").is_element() => {
                let ids = n.find("relIds");
                let part = |key: &str| self.rels.ids.get(ids.a(key));
                crate::diagram::SmartArt::read(self.parts, part("dm")?, part("lo")?)
                    .map(ElementKind::SmartArt)
            }
            "graphicFrame" if n.find("tbl").is_element() => {
                let kind = table(self.theme, n.find("tbl"), from, Some(self.tables));
                kind.valid_table().then_some(kind)
            }
            "pic" => {
                let name = n.child("nvPicPr");
                let moving = name.descendants().any(|n| {
                    matches!(
                        n.tag(),
                        "videoFile" | "audioFile" | "wavAudioFile" | "quickTimeFile" | "media"
                    )
                });
                let fill = n.child("blipFill");
                let id = super::picture_id(fill, self.rels, self.parts);
                let crop = crop_of(fill.child("srcRect"));
                let alt = name.child("cNvPr").a("descr");
                if (moving && clip.is_none()) || !crop.valid() || alt.len() > MAX_ALT_TEXT_BYTES {
                    return None;
                }
                let (format, bytes) = self
                    .rels
                    .ids
                    .get(id)
                    .filter(|_| !self.rels.external.contains(id))
                    .and_then(|path| media.picture(self.parts, path))
                    .or_else(|| {
                        let poster = clip?.icon().ok()?;
                        Some((poster.format, poster.bytes))
                    })?;
                Some(ElementKind::Image {
                    format,
                    bytes,
                    alt: alt.into(),
                    crop,
                    effects: super::picture_effects(n.child("blipFill"), self.theme),
                    lock_ratio: name.find("picLocks").yes("noChangeAspect"),
                })
            }
            _ => None,
        }
    }
}

fn what(n: N) -> KeptKind {
    let has = |tag: &str| n.descendants().any(|n| n.tag() == tag);
    if n.tag() == "cxnSp" {
        KeptKind::Connector
    } else if n.tag() == "grpSp" {
        KeptKind::Group
    } else if has("oleObj") {
        KeptKind::Ole
    } else if has("model3d") {
        KeptKind::Model
    } else if has("chart") {
        KeptKind::Chart
    } else if has("relIds") {
        KeptKind::Diagram
    } else if has("videoFile") || has("audioFile") || has("wavAudioFile") || has("media") {
        KeptKind::Media
    } else if has("contentPart") {
        KeptKind::Ink
    } else if n.tag() == "pic" {
        KeptKind::Picture
    } else {
        KeptKind::Object
    }
}

impl PptxSource {
    /// None for a file with other names than PowerPoint, LibreOffice and
    /// Google Slides use, which is opened the simple way.
    pub(crate) fn kept(
        &self,
        deck: &Deck,
        index: usize,
        media: &mut Media,
        remaining_text: &mut usize,
        room: &mut usize,
    ) -> Result<Option<Opened>> {
        let parts = &self.parts;
        let path = self.slides[index].as_deref().context("missing slide")?;
        let doc = root(parts, path)?;
        let slide = doc.root_element();
        if !self.usual || !usual(slide, "sld") || !parts.contains_key("[Content_Types].xml") {
            return Ok(None);
        }
        let mut pictures = paint::Pictures::default();
        let mut budget = Budget::for_slide(&mut pictures);
        let rels = Relations::load(parts, path, &mut budget, &mut vec![], &doc)?;
        let layout_path = rels.path("slideLayout");
        let layout_doc = root(parts, layout_path)?;
        let master_path = lead(parts, layout_path, "slideMaster").unwrap_or_default();
        let mut validated_room = *remaining_text;
        if !parts.contains_key(layout_path) || !parts.contains_key(&master_path) {
            // Preserve the simple importer's limits on previously flattened
            // slides, including text and media nested inside opaque objects.
            self.editable(index, media, &mut validated_room, &mut 0)?;
        }
        let master_doc = root(parts, &master_path)?;
        let theme = layout_theme(parts, layout_path, slide)?;
        let content = slide.child("cSld");
        let tree = content.child("spTree");
        ensure!(tree.is_element(), "missing slide artwork");

        let styles = root(parts, &self.table_styles_path)?;
        let tables = table_styles(styles.root());
        let mut cache = paint::Pictures::default();
        let mut reader = Reader {
            room,
            search: &mut Budget::for_slide(&mut cache),
            deck,
            parts,
            path,
            theme: &theme,
            layout: layout_doc.root_element().child("cSld").child("spTree"),
            master: master_doc.root_element().child("cSld").child("spTree"),
            styles: master_doc.root_element().child("txStyles"),
            none: doc.root(),
            rels: &rels,
            tables: &tables,
            elements: vec![],
            groups: vec![],
            next: 1,
            limit: MAX_ELEMENTS_PER_SLIDE,
        };
        let objects = objects(tree);
        ensure!(objects.len() <= MAX_ELEMENTS_PER_SLIDE, "element limit");
        for (after, n) in (0..objects.len()).rev().zip(objects) {
            reader.limit = MAX_ELEMENTS_PER_SLIDE - after;
            reader.object(n, &[], &[], media)?;
        }
        let bg = [slide, layout_doc.root_element(), master_doc.root_element()]
            .map(|root| root.child("cSld").child("bg"))
            .into_iter()
            .find(Node::is_element);
        let (elements, groups) = (reader.elements, reader.groups);
        let hidden = matches!(slide.a("show"), "0" | "false");
        let drawn = deck.slide(index);
        let background = bg.map_or([255; 4], |bg| ground(&theme, bg));
        let hide_master_graphics = editable::hides_master(slide);
        let background_fill = if let Some(bg) = bg {
            let inherited;
            let owner = if !bg.child("bgPr").child("blipFill").is_element()
                || std::ptr::eq(bg.document(), &doc)
            {
                &rels
            } else {
                let (path, source) = if std::ptr::eq(bg.document(), &layout_doc) {
                    (layout_path, &layout_doc)
                } else {
                    (master_path.as_str(), &master_doc)
                };
                inherited = Relations::load(parts, path, &mut budget, &mut vec![], source)?;
                &inherited
            };
            editable::background_fill(bg, &theme, owner, parts, media)
        } else {
            None
        };
        let background = background_fill
            .as_ref()
            .map_or(background, crate::edit::Background::swatch);
        let opened = EditableSlide {
            hide_master_graphics,
            background_fill: background_fill.clone(),
            inherits_background: !slide.child("cSld").child("bg").is_element(),
            title_layout: layout_doc.root_element().a("type") == "title",
            layout_rtl: crate::keep::layout_direction(slide),
            skip_title: false,
            id: 0,
            opened: None,
            motion: Default::default(),
            recording: None,
            advance_ms: crate::keep::show::advance(slide),
            fade: crate::loss::plain_fade(slide.child("transition")),
            hidden,
            notes: String::new(),
            comments: None,
            formatted_notes: None,
            background,
            elements,
            origin: Origin::of(SlideOrigin {
                hide_master_graphics,
                background_fill,
                effects: crate::keep::show::effects(slide),
                comments: Default::default(),
                theme: Default::default(),
                deck: deck.clone(),
                path: path.into(),
                hidden,
                background,
                notes: drawn.as_ref().map_or(String::new(), |s| s.notes.clone()),
                languages: drawn.map_or(vec![], |s| s.languages.clone()),
                language: self.language.clone(),
            }),
            // Missing design parts need not cost the slide its object origins.
            // The writer supplies the presentation's default layout when absent.
            layout: if parts.contains_key(layout_path) {
                Origin::of(crate::ppt::layout(deck, layout_path)?)
            } else {
                Origin::default()
            },
            missed: vec![],
            moved: false,
            paint_order: Default::default(),
        };
        ensure!(
            opened.body_text_bytes() <= MAX_SLIDE_BODY_TEXT_BYTES,
            "slide text budget exceeded"
        );
        ensure!(
            opened.body_glyph_count() <= MAX_SLIDE_GLYPHS,
            "slide glyph budget exceeded"
        );
        debug_assert!(*remaining_text <= MAX_DECK_TEXT_BYTES);
        *remaining_text = remaining_text
            .checked_sub(opened.body_text_bytes())
            .context("deck text budget exceeded")?
            .min(validated_room);
        Ok(Some(Opened {
            slide: opened,
            groups,
        }))
    }
}
