// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::edit::Ready;
use crate::line_ends::{Line, connect};
use paint::{Theme, connector, shape};
use text_frame::{TextFrame, Turn};
pub(crate) mod clips;
mod editable;
pub(crate) mod effects;
mod headings;
mod keep;
mod search;
pub(crate) use editable::{Media, Placement};
pub(crate) use keep::{layout, restyled, theme_lines, theme_of, theme_of_layout, worn};

pub(super) struct PptxSource {
    pub(super) first_number: i64,
    parts: Parts,
    width: f32,
    height: f32,
    pub(super) slides: Vec<Option<String>>,
    targets: HashMap<String, usize>,
    table_styles_path: String,
    /// The language of new text.
    language: Option<Arc<str>>,
    /// Whether the presentation part has the namespaces the editor writes.
    usual: bool,
}

impl PptxSource {
    pub(super) fn dimensions(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    pub(super) fn parts(&self) -> &Parts {
        &self.parts
    }

    /// What a save leaves out, given how each slide is held.
    pub(super) fn losses(&self, held: &[loss::Held]) -> Vec<loss::Found> {
        loss::scan(&self.parts, &self.slides, held)
    }

    pub(super) fn cache_key(&self, index: usize) -> Option<String> {
        let path = self.slides.get(index)?;
        Some(path.clone().unwrap_or_else(|| format!("#missing-{index}")))
    }

    pub(super) fn build_slide(
        &self,
        index: usize,
        position: usize,
        cache: &mut DeckCache,
    ) -> Slide {
        let mut s = Slide::new(self.width, self.height, false).unwrap_or_else(|_| Slide {
            shape_items: vec![],
            line_samples: Default::default(),
            page: Page::new("", 960., 540.),
            notes: String::new(),
            annotations: vec![],
            languages: vec![],
            hidden: false,
            paragraphs: vec![],
            runs: vec![],
            jumps: vec![],
            lines: vec![],
            skipped_object: false,
            truncated: true,
        });
        let Some(Some(path)) = self.slides.get(index) else {
            s.truncated = true;
            return s;
        };
        let mut b = Budget::for_slide(&mut cache.pictures);
        b.for_lines(s.page.width, s.page.height);
        let result = (|| -> Result<()> {
            let mut ext_discard = vec![];
            ensure!(!cache.failed_parts.contains(path), "cached invalid slide");
            let slide = match xml(&self.parts, path, &mut b) {
                Ok(doc) => doc,
                Err(e) => {
                    cache.failed_parts.insert(path.clone());
                    return Err(e);
                }
            };
            let sr = Relations::load(&self.parts, path, &mut b, &mut ext_discard, &slide)?;

            let layout_path = sr.path("slideLayout");
            ensure!(
                !cache.failed_parts.contains(layout_path),
                "cached invalid layout"
            );
            let layout_doc = match xml(&self.parts, layout_path, &mut b) {
                Ok(doc) => doc,
                Err(e) => {
                    cache.failed_parts.insert(layout_path.to_owned());
                    return Err(e);
                }
            };
            let lr = Relations::load(
                &self.parts,
                layout_path,
                &mut b,
                &mut ext_discard,
                &layout_doc,
            )?;

            let master_path = lr.path("slideMaster");
            ensure!(
                !cache.failed_parts.contains(master_path),
                "cached invalid master"
            );
            let master_doc = match xml(&self.parts, master_path, &mut b) {
                Ok(doc) => doc,
                Err(e) => {
                    cache.failed_parts.insert(master_path.to_owned());
                    return Err(e);
                }
            };
            let mr = Relations::load(
                &self.parts,
                master_path,
                &mut b,
                &mut ext_discard,
                &master_doc,
            )?;

            let theme_path = mr.path("theme");
            if !cache.themes.contains_key(theme_path) {
                ensure!(
                    !cache.failed_parts.contains(theme_path),
                    "cached invalid theme"
                );
                let doc = match xml(&self.parts, theme_path, &mut b) {
                    Ok(doc) => doc,
                    Err(e) => {
                        cache.failed_parts.insert(theme_path.to_owned());
                        return Err(e);
                    }
                };
                cache
                    .themes
                    .insert(theme_path.to_owned(), Theme::new(doc.root_element()));
            }
            let mut theme = cache.themes[theme_path].clone();

            let tables = xml(&self.parts, &self.table_styles_path, &mut b)?;
            let table_styles = table_styles(tables.root());

            let layers = [
                master_doc.root_element(),
                layout_doc.root_element(),
                slide.root_element(),
            ];
            ensure!(layers[2].tag() == "sld", "invalid slide");
            s.hidden = matches!(layers[2].a("show"), "0" | "false");
            let notes = xml(&self.parts, sr.path("notesSlide"), &mut b)?;
            let paragraphs = notes
                .descendants()
                .filter(|n| n.tag() == "sp" && matches!(n.find("ph").a("type"), "" | "body"))
                .flat_map(|n| n.child("txBody").children().filter(|p| p.tag() == "p"));
            (s.notes, s.languages) = crate::keep::languages::read(paragraphs);
            apply_color_maps(&mut theme, layers);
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
                        .or_else(|| {
                            bitmap(pr.child("blipFill"), rels[i], &self.parts, &mut b, &theme)
                        });
                    if shape(
                        &mut s.page.items,
                        frame,
                        "rect",
                        fill,
                        None,
                        None,
                        &mut b,
                        &mut s.truncated,
                    )
                    .is_err()
                    {
                        s.truncated = true;
                    }
                    break;
                }
            }
            for i in 0..3 {
                if i < 2 && layers[i + 1..].iter().any(|n| editable::hides_master(*n)) {
                    continue;
                }
                let ctx = ContextP {
                    position,
                    count: self.slides.len(),
                    number: self.first_number + position as i64,
                    targets: &self.targets,
                    table_styles: &table_styles,
                    parts: &self.parts,
                    theme: &theme,
                    rels: rels[i],
                    trees,
                    styles: layers[0].child("txStyles"),
                };
                if i == 2 {
                    ctx.walk(trees[i], &mut s, false, 0, &mut b, Transform::identity())?;
                    continue;
                }
                let mut colors = theme
                    .map
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<Vec<_>>();
                colors.sort_unstable();
                let key = (master_path.to_owned(), layout_path.to_owned(), colors, i);
                let cached_layer = if let Some(hit) = cache.ppt_artwork.get(&key) {
                    hit
                } else {
                    // Save and clear dropped_picture around each cached layer build so a
                    // dropped background picture on one slide cannot poison shared master/layout artwork.
                    let prev_dropped = std::mem::replace(&mut b.dropped_picture, false);
                    let mut layer = Slide::new(s.page.width, s.page.height, false)?;
                    if ctx
                        .walk(trees[i], &mut layer, true, 0, &mut b, Transform::identity())
                        .is_err()
                    {
                        layer.truncated = true;
                    }
                    b.finalize(&mut layer);
                    b.dropped_picture = prev_dropped;
                    let arc = Arc::new(layer);
                    cache.ppt_artwork.insert(key, arc.clone());
                    arc
                };
                s.append_layer(&cached_layer);
            }
            Ok(())
        })();
        if result.is_err() {
            s.truncated = true;
        }
        b.finalize(&mut s);
        s
    }
}

pub(super) fn valid(t: Transform) -> bool {
    let norm = max_scale(t);
    let det = (t.sx * t.sy - t.kx * t.ky).abs();
    t.is_valid() && norm <= 1000. && det >= norm * 0.00001 && t.tx.abs() < 1e7 && t.ty.abs() < 1e7
}

fn group_transform(tr: Transform, b: Box2, xf: N) -> Transform {
    let co = xf.child("chOff");
    let ce = xf.child("chExt");
    let scale = |v: f32, c: f32| if c > 0. && v > 0. { v / c } else { 1. };
    tr.pre_translate(b.x, b.y)
        .pre_scale(scale(b.w, ce.px("cx")), scale(b.h, ce.px("cy")))
        .pre_translate(-co.px("x"), -co.px("y"))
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

#[derive(Default)]
struct Relations {
    ids: HashMap<String, String>,
    kinds: HashMap<String, String>,
    external: HashSet<String>,
}

impl Relations {
    fn load(
        parts: &Parts,
        path: &str,
        b: &mut Budget,
        external_out: &mut Vec<String>,
        owner: &Xml,
    ) -> Result<Self> {
        // Relationship inventories are exposed to the host even before a slide is drawn.
        let frames = owner
            .descendants()
            .filter(|n| n.tag() == "oleObj")
            .flat_map(|n| {
                n.ancestors()
                    .filter(|p| matches!(p.tag(), "graphicFrame" | "AlternateContent"))
            })
            .map(|n| n.id())
            .collect::<HashSet<_>>();
        // Collect every id, link and embed attribute on OLE/hyperlink descendants (regardless
        // of namespace prefix) so a dummy attribute cannot shadow an r:id external target.
        let inert = owner
            .descendants()
            .filter(|n| {
                n.ancestors()
                    .any(|p| p.tag() == "oleObj" || frames.contains(&p.id()))
            })
            .flat_map(|n| {
                let tag = n.tag();
                n.attributes().filter_map(move |a| match (tag, a.name()) {
                    ("oleObj" | "hlinkClick" | "hlinkHover", "id" | "link" | "embed") => {
                        Some(a.value())
                    }
                    ("blip", "link") => Some(a.value()),
                    _ => None,
                })
            })
            .filter(|id| !id.is_empty())
            .collect::<HashSet<_>>();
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
                external_out.push(target.into());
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

pub fn open_deck(parts: Parts) -> Result<Deck> {
    let mut dummy_pics = paint::Pictures::default();
    let mut b = Budget::for_open(&mut dummy_pics);
    let mut external = vec![];
    let path = "ppt/presentation.xml";
    let doc = xml(&parts, path, &mut b)?;
    let root = doc.root_element();
    let rel = Relations::load(&parts, path, &mut b, &mut external, &doc)?;
    let first_number = root.a("firstSlideNum").parse::<i32>().map_or(1, i64::from);
    let size = root.child("sldSz");
    let width = size.px("cx");
    let height = size.px("cy");
    let _ = Slide::new(width, height, false)?;
    let table_path = rel.path("tableStyles");
    let table_styles_path = if table_path.is_empty() {
        "ppt/tableStyles.xml".to_owned()
    } else {
        table_path.to_owned()
    };
    let usual = keep::usual(root, "presentation");
    let styles = root.child("defaultTextStyle");
    let new_text = ["lvl1pPr", "defPPr"].map(|tag| styles.child(tag).child("defRPr"));
    let language = crate::proofing::Proofing::read(attr(&new_text, "lang"), "").language;
    // Validate tableStyles XML once at open time.
    let _ = xml(&parts, &table_styles_path, &mut b)?;

    let mut targets = HashMap::new();
    let mut slide_paths = vec![];
    let mut hidden = vec![];
    let mut any_truncated = false;
    let mut failed_parts = HashSet::new();
    let mut scanned_slides: HashMap<String, (bool, bool)> = HashMap::new();
    let mut scanned_shared: HashMap<String, Option<Relations>> = HashMap::new();

    for (i, id) in root
        .child("sldIdLst")
        .children()
        .filter(|n| n.tag() == "sldId")
        .enumerate()
    {
        ensure!(
            slide_paths.len() < crate::edit::MAX_EDIT_SLIDES,
            "slide limit"
        );
        let rid = id
            .attributes()
            .find(|a| a.name() == "id" && a.namespace().is_some())
            .map_or(id.a("id"), |a| a.value());
        if let Some(p) = rel.ids.get(rid)
            && !rel.external.contains(rid)
        {
            targets.entry(p.clone()).or_insert(i);
            let (is_hidden, failed) = if let Some(&info) = scanned_slides.get(p) {
                info
            } else {
                let info = (|| -> Result<(bool, bool)> {
                    let sdoc = xml(&parts, p, &mut b)?;
                    let sr = Relations::load(&parts, p, &mut b, &mut external, &sdoc)?;
                    let sroot = sdoc.root_element();
                    let s_hidden = matches!(sroot.a("show"), "0" | "false");
                    let mut layer_failed = sroot.tag() != "sld";

                    let layout_path = sr.path("slideLayout").to_owned();
                    if !scanned_shared.contains_key(&layout_path) {
                        match xml(&parts, &layout_path, &mut b).and_then(|d| {
                            Relations::load(&parts, &layout_path, &mut b, &mut external, &d)
                        }) {
                            Ok(lr) => {
                                scanned_shared.insert(layout_path.clone(), Some(lr));
                            }
                            Err(_) => {
                                failed_parts.insert(layout_path.clone());
                                scanned_shared.insert(layout_path.clone(), None);
                            }
                        }
                    }
                    let master_path = scanned_shared
                        .get(&layout_path)
                        .and_then(|o| o.as_ref())
                        .map(|lr| lr.path("slideMaster").to_owned());
                    if let Some(mp) = master_path {
                        if !scanned_shared.contains_key(&mp) {
                            match xml(&parts, &mp, &mut b).and_then(|d| {
                                Relations::load(&parts, &mp, &mut b, &mut external, &d)
                            }) {
                                Ok(mr) => {
                                    scanned_shared.insert(mp.clone(), Some(mr));
                                }
                                Err(_) => {
                                    failed_parts.insert(mp.clone());
                                    scanned_shared.insert(mp.clone(), None);
                                }
                            }
                        }
                        if let Some(Some(mr)) = scanned_shared.get(&mp) {
                            let tp = mr.path("theme").to_owned();
                            if !scanned_shared.contains_key(&tp) {
                                match xml(&parts, &tp, &mut b).and_then(|d| {
                                    Relations::load(&parts, &tp, &mut b, &mut external, &d)
                                }) {
                                    Ok(tr) => {
                                        scanned_shared.insert(tp.clone(), Some(tr));
                                    }
                                    Err(_) => {
                                        failed_parts.insert(tp.clone());
                                        scanned_shared.insert(tp.clone(), None);
                                    }
                                }
                            }
                            if scanned_shared.get(&tp).is_some_and(Option::is_none) {
                                layer_failed = true;
                            }
                        } else {
                            layer_failed = true;
                        }
                    } else {
                        layer_failed = true;
                    }
                    Ok((s_hidden, layer_failed))
                })()
                .unwrap_or_else(|_| {
                    failed_parts.insert(p.clone());
                    (false, true)
                });
                scanned_slides.insert(p.clone(), info);
                info
            };
            any_truncated |= failed;
            hidden.push(is_hidden);
            slide_paths.push(Some(p.clone()));
        } else {
            any_truncated = true;
            hidden.push(false);
            slide_paths.push(None);
        }
    }

    drop(doc);
    let format = match parts
        .get("[Content_Types].xml")
        .and_then(|b| std::str::from_utf8(b).ok())
    {
        Some(ct)
            if ct.contains("application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml") =>
        {
            DeckFormat::Pptm
        }
        Some(ct)
            if ct.contains(
                "application/vnd.openxmlformats-officedocument.presentationml.slideshow.main+xml",
            ) =>
        {
            DeckFormat::Ppsx
        }
        Some(ct)
            if ct.contains(
                "application/vnd.openxmlformats-officedocument.presentationml.template.main+xml",
            ) =>
        {
            DeckFormat::Potx
        }
        _ => DeckFormat::Pptx,
    };
    Ok(Deck::from_source(
        external,
        hidden,
        any_truncated,
        failed_parts,
        DeckSource::Pptx(PptxSource {
            first_number,
            parts,
            width,
            height,
            slides: slide_paths,
            targets,
            table_styles_path,
            language,
            usual,
        }),
        Some(format),
    ))
}

fn apply_color_maps(theme: &mut Theme, layers: [N; 3]) {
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
}

fn picture_id<'a>(fill: N<'a>, rels: &Relations, parts: &Parts) -> &'a str {
    let blip = fill.child("blip");
    for tag in ["svgBlip", "webpBlip"] {
        let id = blip.find(tag).a("embed");
        if !id.is_empty()
            && !rels.external.contains(id)
            && rels.ids.get(id).is_some_and(|k| parts.contains_key(k))
        {
            return id;
        }
    }
    blip.a("embed")
}

fn picture_effects(fill: N, theme: &Theme) -> crate::edit::PictureEffects {
    use crate::edit::{PictureEffects, Recolor};
    let blip = fill.child("blip");
    let pr = fill.parent().unwrap_or(fill).child("spPr");
    let line = pr.child("ln");
    let lum = blip.child("lum");
    let percent = |v: f32| (v / 1000.).round().clamp(-100., 100.) as i16;
    let color = |n: N| theme.color_value(n).map(|[r, g, b, _]| [r, g, b]);
    let mut colors = blip
        .child("duotone")
        .children()
        .filter(Node::is_element)
        .filter_map(color);
    let recolor = if blip.child("grayscl").is_element() {
        Recolor::Grayscale
    } else if let (Some(a), Some(b)) = (colors.next(), colors.next()) {
        Recolor::Duotone(a, b)
    } else {
        Recolor::Original
    };
    let change = blip.child("clrChange");
    let background = if change.child("clrTo").find("alpha").pct("val", 100000.) == 0. {
        color(change.child("clrFrom").child("srgbClr"))
    } else {
        None
    };
    PictureEffects {
        brightness: percent(lum.pct("bright", 0.)),
        contrast: percent(lum.pct("contrast", 0.)),
        saturation: percent(blip.child("hsl").pct("sat", 0.)),
        transparency: 100 - percent(blip.child("alphaModFix").pct("amt", 100000.)).max(0) as u8,
        recolor,
        background,
        mask: match pr.child("prstGeom").a("prst") {
            "" if pr.child("custGeom").is_element() => crate::edit::Mask::Other,
            "" => Default::default(),
            id => crate::edit::Mask::find(id).unwrap_or(crate::edit::Mask::Other),
        },
        border: if line.child("noFill").is_element() {
            0
        } else {
            line.px("w").round().clamp(0., 100.) as u8
        },
        border_color: theme
            .color(line.child("solidFill"))
            .map(|[r, g, b, _]| [r, g, b])
            .unwrap_or_default(),
    }
}

fn bitmap(n: N, rels: &Relations, parts: &Parts, b: &mut Budget, theme: &Theme) -> Option<Fill> {
    let id = picture_id(n, rels, parts);
    if id.is_empty() || rels.external.contains(id) {
        return None;
    }
    let key = rels.ids.get(id)?;
    let crop = n.child("srcRect");
    // Bitmap fills carry thousandths of a percent. Keep that precision until
    // the final pixel conversion, without applying alpha twice.
    let alpha = (n.child("blip").child("alphaModFix").pct("amt", 100000.) / 100000.).clamp(0., 1.);
    let mut effects = picture_effects(n, theme);
    effects.transparency = 0;
    paint::adjusted_picture(
        key,
        parts.get(key)?,
        ["l", "t", "r", "b"].map(|k| crop.pct(k, 0.) / 100000.),
        ["l", "t", "r", "b"].map(|k| n.child("stretch").child("fillRect").pct(k, 0.) / 100000.),
        alpha,
        n.child("tile").is_element(),
        b,
        effects,
    )
    .inspect_err(|_| b.dropped_picture = true)
    .ok()
}

fn read_ink(
    n: N,
    rels: &Relations,
    parts: &Parts,
    budget: &mut Budget,
) -> Option<Arc<[crate::edit::InkStroke]>> {
    let id = n.a("id");
    if rels.external.contains(id) {
        return None;
    }
    let path = rels.ids.get(id)?;
    let doc = xml(parts, path, budget).ok()?;
    crate::edit::ink::read(doc.root_element(), &mut budget.points)
}

/// What a show can move, reveal or click as one object. Ink and equations are
/// in alternate content, but are objects like any other.
fn show_object(
    n: N,
    bounds: Box2,
    angle: f32,
    items: std::ops::Range<usize>,
    [paragraphs, runs]: [std::ops::Range<usize>; 2],
) -> Option<crate::motion::ShapeItems> {
    let info = n.descendants().find(|v| v.tag() == "cNvPr")?;
    Some(crate::motion::ShapeItems {
        id: info.a("id").parse().ok()?,
        name: info.a("name").chars().take(256).collect(),
        creation: info
            .find("creationId")
            .attribute("id")
            .filter(|v| !v.is_empty() && v.len() <= 64)
            .map(str::to_owned),
        bounds,
        angle,
        items,
        paragraphs,
        runs,
    })
}

struct ContextP<'a> {
    position: usize,
    count: usize,
    number: i64,
    targets: &'a HashMap<String, usize>,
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
pub(crate) fn first<'a>(nodes: &[N<'a>], name: &str) -> N<'a> {
    nodes
        .iter()
        .map(|n| n.child(name))
        .find(Node::is_element)
        .unwrap_or(nodes[0].document().root())
}
pub(crate) fn attr<'a>(nodes: &[N<'a>], name: &str) -> &'a str {
    nodes
        .iter()
        .map(|n| n.a(name))
        .find(|v| !v.is_empty())
        .unwrap_or("")
}

/// A table style says "on" where text says "1".
fn bold_by_style(look: N) -> bool {
    matches!(look.a("b"), "on" | "1" | "true")
}

/// What the style of a table says about one of its cells.
struct CellStyle<'a> {
    /// The style is one of PowerPoint's own and is not in the file.
    builtin: bool,
    /// A heading of such a style that is known to be bold and white on the
    /// accent colour.
    header: bool,
    /// The parts of the style for the cell, the closest first.
    levels: Vec<N<'a>>,
}

impl<'a> CellStyle<'a> {
    fn of(
        styles: &HashMap<&'a str, N<'a>>,
        tbl: N<'a>,
        (i, j): (usize, usize),
        (rows, columns): (usize, usize),
    ) -> Self {
        let tp = tbl.child("tblPr");
        let id = tp.child("tableStyleId").text().unwrap_or("").trim();
        let style = styles.get(id).copied().unwrap_or(tbl.document().root());
        let builtin = !id.is_empty() && !style.is_element() && !id.starts_with("{2D5ABB26");
        let header = builtin
            && ((i == 0 && tp.yes("firstRow") && headings::white(id, true))
                || (j == 0 && tp.yes("firstCol") && headings::white(id, false)));
        let levels = [
            (i == 0 && tp.yes("firstRow"), "firstRow"),
            (i + 1 == rows && tp.yes("lastRow"), "lastRow"),
            (j == 0 && tp.yes("firstCol"), "firstCol"),
            (j + 1 == columns && tp.yes("lastCol"), "lastCol"),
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
                if j % 2 == usize::from(tp.yes("firstCol")) {
                    "band1V"
                } else {
                    "band2V"
                },
            ),
            (true, "wholeTbl"),
        ]
        .into_iter()
        .filter(|(yes, _)| *yes)
        .map(|(_, tag)| style.child(tag))
        .collect();
        Self {
            builtin,
            header,
            levels,
        }
    }
}

/// The table styles of a file by their number.
fn table_styles<'a>(root: N<'a>) -> HashMap<&'a str, N<'a>> {
    root.descendants()
        .filter(|n| n.tag() == "tblStyle")
        .map(|n| (n.a("styleId"), n))
        .collect()
}

impl ContextP<'_> {
    /// Whether a part is the picture of a diagram.
    fn is_drawing(&self, path: &str) -> bool {
        self.parts.get(path).is_some_and(|bytes| {
            let start = &bytes[..bytes.len().min(1024)];
            start.windows(8).any(|word| word == b":drawing")
        })
    }

    /// A chart of the newer form in a choice, when it can be drawn.
    fn modern_chart(&self, choice: N) -> Option<crate::chart::Chart> {
        let frame = choice.child("graphicFrame");
        let path = self.rels.ids.get(frame.find("chart").a("id"))?;
        crate::chart::Chart::ppt(self.parts, path, self.theme)
    }

    // The cached drawing is named by the data model, not by the slide or
    // diagram number. Each part has its own relationship ID namespace.
    fn diagram(&self, ids: N, budget: &mut Budget) -> Result<Option<String>> {
        let dm = ids.a("dm");
        let Some(path) = self
            .rels
            .ids
            .get(dm)
            .filter(|_| !self.rels.external.contains(dm))
        else {
            return Ok(None);
        };
        let data = xml(self.parts, path, budget)?;
        let rels = Relations::load(self.parts, path, budget, &mut vec![], &data)?;
        let id = crate::diagram::drawing_id(data.root_element());
        // PowerPoint gives the slide the relationship to the picture, and
        // some other programs give it to the outline.
        let drawing = [&rels, self.rels]
            .into_iter()
            .filter(|rels| !rels.external.contains(id))
            .find_map(|rels| rels.ids.get(id).filter(|path| self.is_drawing(path)))
            .map_or_else(|| rels.path("diagramDrawing"), String::as_str);
        Ok(self.parts.contains_key(drawing).then(|| drawing.to_owned()))
    }

    fn links(&self, n: N, b: Box2, s: &mut Slide, budget: &mut Budget) -> Result<()> {
        for link in n.descendants().filter(|v| v.tag() == "hlinkClick") {
            budget.spend(256)?;
            let action = link.a("action");
            if let Some(jump) = action.strip_prefix("ppaction://hlinkshowjump?jump=") {
                let index = match jump {
                    "firstslide" => Some(0),
                    "lastslide" => self.count.checked_sub(1),
                    "nextslide" => self.position.checked_add(1),
                    "previousslide" => self.position.checked_sub(1),
                    _ => None,
                };
                if let Some(to) = index.filter(|i| *i < self.count) {
                    s.jumps.push((b, to));
                }
                continue;
            }
            if crate::custom_show_id(action).is_some() {
                budget.spend(action.len())?;
                s.page.links.push((b, action.to_owned()));
                continue;
            }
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
                "sp" | "pic"
                    | "cxnSp"
                    | "graphicFrame"
                    | "grpSp"
                    | "AlternateContent"
                    | "contentPart"
            )
        }) {
            budget.spend(2048)?;
            if matches!(n.tag(), "contentPart" | "AlternateContent") {
                let part = n.find("contentPart");
                if part.is_element()
                    && let Some(ink) = read_ink(part, self.rels, self.parts, budget)
                {
                    if part.find("cNvPr").yes("hidden") {
                        continue;
                    }
                    let xf = part.child("xfrm");
                    let (off, ext) = (xf.child("off"), xf.child("ext"));
                    let b = Box2::new(
                        off.px("x"),
                        off.px("y"),
                        ext.px("cx").max(0.01),
                        ext.px("cy").max(0.01),
                    );
                    let flip = crate::edit::Flip {
                        across: xf.yes("flipH"),
                        down: xf.yes("flipV"),
                    };
                    let angle = xf.num("rot", 0.) / 60000.;
                    let start = s.page.items.len();
                    for stroke in crate::edit::ink::placed(&ink, b, angle, flip) {
                        let mut path = PathBuilder::new();
                        let (x, y) = stroke.points[0];
                        path.move_to(x, y);
                        if stroke.points.len() == 1 {
                            path.line_to(x + 0.01, y);
                        }
                        for &(u, v) in &stroke.points[1..] {
                            path.line_to(u, v);
                        }
                        if let Some(path) = path.finish() {
                            s.page.items.push(Item::Shape(Shape {
                                role: PresetPathFill::Normal,
                                rule: FillRule::Winding,
                                path,
                                fill: None,
                                stroke: Some(Stroke {
                                    color: stroke.color,
                                    width: stroke.width,
                                    cap: LineCap::Round,
                                    join: LineJoin::Round,
                                    ..Default::default()
                                }),
                            }));
                        }
                    }
                    if !background && depth == 0 {
                        let none = [s.paragraphs.len(), s.runs.len()].map(|at| at..at);
                        let items = start..s.page.items.len();
                        s.shape_items
                            .extend(show_object(part, b, angle, items, none));
                    }
                    continue;
                }
                if n.tag() == "contentPart" {
                    continue;
                }
            }
            if n.tag() == "AlternateContent" {
                // Whole-frame alternate content can put the preview in a
                // sibling fallback, outside the OLE object's graphicData.
                let fallback = n.child("Fallback");
                let choice = if n.find("oleObj").is_element() && fallback.find("pic").is_element() {
                    fallback
                } else {
                    n.children()
                        .find(|c| {
                            c.tag() == "Choice"
                                && c.a("Requires").split_whitespace().all(|v| {
                                    matches!(v, "a" | "p" | "a14" | "p14")
                                        || crate::chart::Chart::knows(v)
                                            && self.modern_chart(*c).is_some()
                                })
                                && c.children().any(|v| {
                                    matches!(
                                        v.tag(),
                                        "pic" | "sp" | "grpSp" | "graphicFrame" | "cxnSp"
                                    )
                                })
                        })
                        .unwrap_or(fallback)
                };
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
            let line_start = s.lines.len();
            let first_para = s.paragraphs.len();
            let first_run = s.runs.len();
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
            if n.tag() == "graphicFrame"
                && n.find("relIds").is_element()
                && let Some(path) = self.diagram(n.find("relIds"), budget).ok().flatten()
                && let Ok(doc) = xml(self.parts, &path, budget)
                && let Some(tree) = doc
                    .root_element()
                    .children()
                    .find(|child| child.tag() == "spTree")
            {
                let rels = Relations::load(self.parts, &path, budget, &mut vec![], &doc)?;
                let xf = tree.child("grpSpPr").child("xfrm");
                tr = group_transform(tr, b, xf);
                let composed = parent.pre_concat(tr);
                if !valid(tr) || !valid(composed) || depth >= 10 {
                    s.truncated = true;
                    continue;
                }
                let drawing = ContextP {
                    rels: &rels,
                    ..*self
                };
                drawing.walk(tree, s, false, depth + 1, budget, composed)?;
            } else if n.tag() == "grpSp" {
                tr = group_transform(tr, b, xf);
                let composed = parent.pre_concat(tr);
                if !valid(tr) || !valid(composed) || depth >= 10 {
                    s.truncated = true;
                    continue;
                }
                self.walk(n, s, background, depth + 1, budget, composed)?;
            } else {
                budget.placed = parent.pre_concat(tr);
                if n.tag() == "cxnSp" || props[0].child("prstGeom").a("prst") == "line" {
                    let Some(line) = self.line(&props, n) else {
                        continue;
                    };
                    let form = first(&props, "prstGeom");
                    connector(&mut s.page.items, b, form, line, budget);
                } else if b.w <= 0. || b.h <= 0. {
                    if n.tag() == "graphicFrame"
                        && n.find("oleObj").is_element()
                        && !n.find("pic").is_element()
                    {
                        s.skipped_object = true;
                    }
                    continue;
                } else {
                    if n.find("oleObj").is_element() {
                        // A fallback and a direct preview may both exist. A damaged
                        // first choice must not hide another usable picture.
                        let dropped = budget.dropped_picture;
                        let preview =
                            n.descendants()
                                .filter(|p| p.tag() == "pic")
                                .find_map(|pic| {
                                    bitmap(
                                        pic.child("blipFill"),
                                        self.rels,
                                        self.parts,
                                        budget,
                                        self.theme,
                                    )
                                });
                        if let Some(fill) = preview {
                            budget.dropped_picture = dropped;
                            if shape(
                                &mut s.page.items,
                                b,
                                "rect",
                                Some(fill),
                                None,
                                None,
                                budget,
                                &mut s.truncated,
                            )
                            .is_err()
                            {
                                s.truncated = true;
                            } else if !tr.is_identity() {
                                group(s, start, tr);
                            }
                        } else {
                            s.skipped_object = true;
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
                        let composed = parent.pre_concat(tr);
                        let flipped = composed.sx * composed.sy - composed.kx * composed.ky < 0.;
                        self.table(tbl, b, s, budget, flipped)?
                    } else if media == Some("chart")
                        && let Some(path) = self.rels.ids.get(n.find("chart").a("id"))
                        && budget
                            .spend(self.parts.get(path).map_or(0, |bytes| bytes.len()))
                            .is_ok()
                        && let Some(data) = crate::chart::Chart::ppt(self.parts, path, self.theme)
                    {
                        data.draw(s, b, budget)?;
                    } else if let Some(reference) = media
                        && !(n.tag() == "pic"
                            && n.child("blipFill").is_element()
                            && matches!(reference, "videoFile" | "audioFile" | "media"))
                    {
                        s.page.items.push(Item::Placeholder {
                            bounds: b,
                            reference: reference.into(),
                        })
                    } else {
                        let bf = first(&[n, props[0]], "blipFill");
                        let geom = first(&props, "custGeom");
                        let geom = if geom.is_element() {
                            budget.spend(
                                geom.descendants()
                                    .filter(|v| v.tag() == "pt")
                                    .take(paint::MAX_PATH_POINTS + 1)
                                    .count()
                                    * 128,
                            )?;
                            geom
                        } else {
                            first(&props, "prstGeom")
                        };
                        let fill = if bf.is_element() {
                            bitmap(bf, self.rels, self.parts, budget, self.theme)
                        } else if props[0].child("noFill").is_element() {
                            None
                        } else {
                            props
                                .iter()
                                .find_map(|p| self.theme.fill(*p, b))
                                .or_else(|| {
                                    self.theme.styled_fill(n.child("style").child("fillRef"), b)
                                })
                        };
                        let line = self.line(&props, n);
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
                        } else if fill.is_some() || line.is_some() {
                            let tile = matches!(fill, Some(Fill::Image { repeat: true, .. }));
                            let from = s.page.items.len();
                            if shape(
                                &mut s.page.items,
                                if tile { Box2::new(0., 0., b.w, b.h) } else { b },
                                geom.a("prst"),
                                fill,
                                line,
                                Some(geom),
                                budget,
                                &mut s.truncated,
                            )
                            .is_err()
                            {
                                s.truncated = true;
                                continue;
                            }
                            if tile {
                                group(s, from, Transform::from_translate(b.x, b.y))
                            }
                        }
                        let style = self.styles.child(match kind {
                            "title" => "titleStyle",
                            "body" => "bodyStyle",
                            _ => "otherStyle",
                        });
                        let fx = first(&props, "effectLst");
                        let bare = s.page.items.len() == start;
                        if !bare {
                            effects::draw(&mut s.page.items, start, fx, self.theme, budget)?;
                        }
                        let letters = s.page.items.len();
                        text_start = Some(letters);
                        let text_transform = n.child("txXfrm");
                        let offset = text_transform.child("off");
                        let extent = text_transform.child("ext");
                        let mut area = if extent.px("cx") > 0. && extent.px("cy") > 0. {
                            Box2::new(
                                offset.px("x"),
                                offset.px("y"),
                                extent.px("cx"),
                                extent.px("cy"),
                            )
                        } else {
                            Ready::read(geom).map_or(b, |shape| shape.text_area(b))
                        };
                        // Text is not mirrored with its shape: it only turns,
                        // and has the room where the mirrored shape has it.
                        let whole = parent.pre_concat(tr);
                        if whole.sx * whole.sy - whole.kx * whole.ky < 0. {
                            area.x = 2. * cx - area.x - area.w;
                        }
                        self.text(
                            chain.map(|c| c.child("txBody")),
                            kind == "sldNum",
                            style,
                            area,
                            s,
                            budget,
                            n.child("style").child("fontRef"),
                            false,
                            none,
                        )?;
                        if bare {
                            effects::draw(&mut s.page.items, letters, fx, self.theme, budget)?;
                        }
                    }
                }
            }
            if let Some(mid) = text_start
                && parent.sx * parent.sy - parent.kx * parent.ky < 0.
            {
                group(s, mid, Transform::from_row(-1., 0., 0., 1., 2. * cx, 0.));
            }
            // Text in mirrored shapes is not mirrored itself, so its lines are
            // not where the shape is taken.
            let mirrored = |tr: Transform| tr.sx * tr.sy - tr.kx * tr.ky < 0.;
            // Left and right changed places: the text only turns with the shape.
            let by = if n.tag() != "grpSp" && xf.yes("flipH") && !xf.yes("flipV") {
                Transform::from_rotate_at(xf.num("rot", 0.) / 60000., cx, cy)
            } else {
                tr
            };
            if mirrored(by) || mirrored(parent) {
                s.lines.truncate(line_start);
            }
            for line in &mut s.lines[line_start..] {
                line.turn(by);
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
                    if let Some(rect) = usvg::tiny_skia_path::Rect::from_xywh(r.x, r.y, r.w, r.h)
                        .and_then(|r| r.transform(tr))
                    {
                        *r = Box2::new(rect.left(), rect.top(), rect.width(), rect.height())
                    } else {
                        s.truncated = true;
                    }
                }
            }
            if !background
                && (depth == 0 || (depth == 1 && matches!(tree.tag(), "Choice" | "Fallback")))
            {
                let text = [first_para..s.paragraphs.len(), first_run..s.runs.len()];
                let items = start..s.page.items.len();
                let angle = xf.num("rot", 0.) / 60000.;
                s.shape_items.extend(show_object(n, b, angle, items, text));
            }
        }
        Ok(())
    }

    fn line(&self, props: &[N; 3], n: N) -> Option<Line> {
        self.theme.line(
            &props.each_ref().map(|pr| pr.child("ln")),
            n.child("style").child("lnRef"),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn text(
        &self,
        bodies: [N; 3],
        number_slot: bool,
        style: N,
        b: Box2,
        s: &mut Slide,
        budget: &mut Budget,
        font_ref: N,
        header: bool,
        cell: N,
    ) -> Result<()> {
        if !bodies[0].is_element() {
            return Ok(());
        }
        let first_run = s.runs.len();
        let bp = bodies.map(|x| x.child("bodyPr"));
        let auto = bp
            .iter()
            .find_map(|n| {
                n.children()
                    .find(|v| matches!(v.tag(), "normAutofit" | "noAutofit" | "spAutoFit"))
            })
            .unwrap_or(bodies[0].document().root());
        let scale = (auto.pct("fontScale", 100000.) / 100000.).clamp(0.01, 1.);
        let mut frame = TextFrame::read(&bp);
        if cell.is_element() {
            for (emu, name) in frame
                .margins
                .iter_mut()
                .zip(["marL", "marT", "marR", "marB"])
            {
                *emu = cell.num(name, *emu as f32) as i32;
            }
            frame.turn = Turn::None;
        }
        // It goes down as Latin and Arabic letters do in upright text.
        if frame.turn == Turn::Other && attr(&bp, "vert") == "eaVert" {
            frame.turn = Turn::Clockwise;
        }
        let area = frame.area(b);
        let (first_item, first_line) = (s.page.items.len(), s.lines.len());
        let mut counts = lists::Counts::default();
        let mut paras = vec![];
        let mut number_pending = number_slot
            && !bodies[0]
                .descendants()
                .any(|r| r.tag() == "fld" && r.a("type") == "slidenum");
        for para in bodies[0].children().filter(|p| p.tag() == "p") {
            budget.spend(512)?;
            let pp = para.child("pPr");
            let level = (pp.num("lvl", 0.) as usize).min(8);
            let attrs = editable::para_props(para, bodies, style);
            let defs = attrs.iter().map(|p| p.child("defRPr")).collect::<Vec<_>>();
            let size = |r: N| {
                (r.num("sz", number(attr(&defs, "sz"), 1800.)) * scale / 75.).clamp(1., 512.)
            };
            // A line without text is as high as what is typed into it.
            let blank = !para.children().any(|r| {
                matches!(r.tag(), "r" | "fld" | "br") || crate::equation::math(r).is_some()
            });
            let default_size = size(if blank {
                para.child("endParaRPr")
            } else {
                para.child("r").child("rPr")
            });
            let mut p = Paragraph::new(default_size, matches!(attr(&attrs, "rtl"), "1" | "true"));
            p.level = level;
            let default_mar = level as f32 * p.size;
            let margin = |name, default| number(attr(&attrs, name), default * 9525.) / 9525.;
            p.margin = margin("marL", if p.rtl { 0. } else { default_mar });
            p.margin_right = margin("marR", if p.rtl { default_mar } else { 0. });
            p.tabs = crate::paragraph::tabs(&attrs);
            p.indent = number(attr(&attrs, "indent"), 0.) / 9525.;
            crate::paragraph::read(&attrs).apply(&mut p);
            counts.line(level);
            budget.spend(attr(&attrs, "algn").len())?;
            p.align = attr(&attrs, "algn").into();
            p.reduction = (auto.pct("lnSpcReduction", 0.) / 100000.).clamp(0., 0.9);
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
            let has_text = para.children().any(|r| {
                crate::equation::math(r).is_some()
                    || (matches!(r.tag(), "r" | "fld")
                        && r.child("t").text().is_some_and(|v| !v.trim().is_empty()))
            });
            // An item without text has no number, and the next one counts on.
            if !bullet.is_some_and(|bu| bu.tag() == "buAutoNum") {
                counts.stop(level);
            }
            // An item without text shows no sign, and what is typed into it does
            // not start in the place of the sign.
            if !has_text && lists::has_mark(&attrs) {
                p.indent = p.indent.max(0.);
            }
            if let Some(bu) = bullet.filter(|_| has_text) {
                let family = self.theme.typeface(first(&attrs, "buFont").a("typeface"));
                let label = match bu.tag() {
                    "buChar" => format!("{} ", lists::sign_label(bu.a("char"), family)),
                    "buAutoNum" => {
                        let kind = bu.a("type");
                        let start = (!bu.a("startAt").is_empty())
                            .then(|| bu.num("startAt", 1.).clamp(1., 32767.) as u32);
                        lists::number_label(kind, counts.next(level, kind, start))
                    }
                    _ => String::new(),
                };
                ensure!(label.len() < 128, "bullet size");
                let bullet_color = self.theme.color(first(&attrs, "buClr")).unwrap_or(color);
                let bullet_size = (p.size * first(&attrs, "buSzPct").pct("val", 100000.) / 100000.)
                    .clamp(1., 512.);
                p.push(
                    &label,
                    fonts::resolve(
                        if family.is_empty() {
                            "Arial"
                        } else {
                            self.theme.typeface(family)
                        },
                        false,
                        false,
                    ),
                    bullet_size,
                    bullet_color,
                    0,
                );
                p.bullet_end = label.len();
            }
            let mut runs: Vec<_> = para
                .children()
                .filter(|r| {
                    matches!(r.tag(), "r" | "fld" | "br") || crate::equation::math(*r).is_some()
                })
                .collect();
            if number_pending && runs.is_empty() {
                runs.push(para);
            }
            for (i, run) in runs.iter().enumerate() {
                ensure!(p.spans.len() < 256, "span limit");
                if let Some(math) = crate::equation::math(*run) {
                    let props = math.find("rPr");
                    budget.spend(math.range().len() * 8)?;
                    if let Some(eq) =
                        crate::equation::Equation::read(math, p.rtl, size(props), false)
                        && eq.cost() <= budget.glyphs
                    {
                        budget.glyphs -= eq.cost();
                        let at = p.spans.len();
                        p.push(
                            "\u{fffc}",
                            fonts::resolve("", false, false),
                            size(props),
                            self.theme.color(props.child("solidFill")).unwrap_or(color),
                            i as u32 + 1,
                        );
                        // Give Nosos the width before it breaks lines or positions carets.
                        p.spans[at].style.object_width = eq.width.min(4096.);
                        p.equations.insert(at, Arc::new(eq));
                    } else {
                        s.truncated = true;
                    }
                    continue;
                }
                let r = run.child("rPr");
                let mut props = vec![r];
                props.extend_from_slice(&defs);
                let names = fonts::names(self.theme, &props);
                let bold = match attr(&props, "b") {
                    "" => header || bold_by_style(font_ref),
                    value => matches!(value, "1" | "true"),
                };
                let italic = matches!(attr(&props, "i"), "1" | "true");
                let (letters, raised) = typography::raised(size(r), editable::baseline(&props));
                let effects = editable::effects(self.theme, &props);
                let marks = typography::Marks {
                    source_style: props
                        .iter()
                        .find(|pr| {
                            pr.is_element()
                                && pr.children().any(|c| {
                                    matches!(c.tag(), "ln" | "gradFill" | "effectLst" | "noFill")
                                })
                        })
                        .map_or(0, |pr| pr.range().start),
                    effects,
                    line_width: effects.width.map(|w| w as f32 / 9525. * scale),
                    raised,
                    underline: !matches!(attr(&props, "u"), "" | "none"),
                    strike: editable::struck(&props),
                    highlight: editable::highlight(self.theme, &props),
                };
                let spacing = editable::spacing(&props);
                let field = if std::mem::take(&mut number_pending) {
                    Some(crate::edit::footer::Field::Number)
                } else {
                    crate::edit::footer::Field::read(run.a("type")).filter(|_| run.tag() == "fld")
                };
                let value = field.map(|field| {
                    field.value(self.number, p.rtl || attr(&props, "lang").starts_with("ar"))
                });
                let text = if let Some(text) = value.as_deref() {
                    text
                } else if run.tag() == "br" {
                    "\n"
                } else {
                    run.child("t").text().unwrap_or("")
                };
                let start = p.text.len() - p.bullet_end;
                let mut parts = spacing::styled_parts(text, p.rtl, spacing, effects.cap);
                // The runs still to come need their room too.
                if p.spans.len() + parts.len() + runs.len() - i > 256 {
                    parts = match parts.first() {
                        Some((_, script)) => vec![(0..text.len(), *script)],
                        None => vec![],
                    };
                }
                for (range, script) in parts {
                    let name = match names.for_text(script, &text[range.clone()]) {
                        None if script == fonts::Script::Complex => {
                            fonts::arabic_of(self.theme, &props)
                        }
                        name => name.unwrap_or_default(),
                    };
                    let gap = spacing::drawn(&text[range.clone()], spacing, scale);
                    let display = fonts::symbols::display(name, &text[range.clone()]);
                    p.push(
                        &spacing::display(&display, effects.cap),
                        fonts::resolve(name, bold, italic),
                        letters * spacing::cap_scale(&text[range], effects.cap),
                        self.theme.color(r.child("solidFill")).unwrap_or(color),
                        i as u32 + 1,
                    );
                    p.mark(marks);
                    p.space(gap);
                }
                if run.tag() == "fld" {
                    p.fields.push(start..p.text.len() - p.bullet_end);
                }
            }
            paras.push(p);
        }
        typography::layout(
            s,
            area,
            paras,
            typography::Columns {
                centered: !cell.is_element() && matches!(attr(&bp, "anchorCtr"), "1" | "true"),
                ..typography::Columns::of(&frame)
            },
            if cell.a("anchor").is_empty() {
                attr(&bp, "anchor")
            } else {
                cell.a("anchor")
            },
            budget,
        )?;
        effects::letters(
            &mut s.page.items,
            first_item,
            &s.runs[first_run..],
            bodies[0],
            self.theme,
            budget,
        )?;
        if frame.lies() {
            let (cx, cy) = area.center();
            let angle = if frame.turn == Turn::Clockwise {
                90.
            } else {
                270.
            };
            let turn = Transform::from_rotate_at(angle, cx, cy);
            group(s, first_item, turn);
            for line in &mut s.lines[first_line..] {
                line.turn(turn);
            }
        }
        Ok(())
    }

    fn table(
        &self,
        tbl: N,
        b: Box2,
        s: &mut Slide,
        budget: &mut Budget,
        flipped: bool,
    ) -> Result<()> {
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
                    let CellStyle {
                        builtin,
                        header: builtin_header,
                        levels,
                    } = CellStyle::of(self.table_styles, tbl, (i, j), (rows.len(), widths.len()));
                    let pr = cell.child("tcPr");
                    if shape(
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
                                    let id =
                                        tp.child("tableStyleId").text().unwrap_or_default().trim();
                                    let accent = match crate::edit::STYLES
                                        .iter()
                                        .position(|style| style.eq_ignore_ascii_case(id))
                                    {
                                        Some(1) => "accent2",
                                        Some(2) => "accent3",
                                        _ => "accent1",
                                    };
                                    let mut c = self
                                        .theme
                                        .colors
                                        .get(accent)
                                        .copied()
                                        .unwrap_or([68, 114, 196, 255]);
                                    if !builtin_header {
                                        let factor = if (tp.yes("lastRow") && i + 1 == rows.len())
                                            || (tp.yes("lastCol") && j + 1 == widths.len())
                                        {
                                            0.45
                                        } else if (tp.yes("bandRow")
                                            && i % 2 == usize::from(tp.yes("firstRow")))
                                            || (tp.yes("bandCol")
                                                && j % 2 == usize::from(tp.yes("firstCol")))
                                        {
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
                        budget,
                        &mut s.truncated,
                    )
                    .is_err()
                    {
                        s.truncated = true;
                    }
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
                        let none = line.document().root();
                        let line = self.theme.line(&[line], none).or_else(|| {
                            let white = Stroke {
                                color: [255; 4],
                                width: 1.,
                                ..Default::default()
                            };
                            (builtin && !line.is_element()).then(|| white.into())
                        });
                        if let Some(line) = line {
                            // Borders have dashes and no ends.
                            let line = Line::from(line.stroke);
                            connect(&mut s.page.items, [a, z], line, budget);
                        }
                    }
                    let none = cell.document().root();
                    let cell_text_start = s.page.items.len();
                    self.text(
                        [cell.child("txBody"), none, none],
                        false,
                        none,
                        frame,
                        s,
                        budget,
                        first(&levels, "tcTxStyle"),
                        builtin_header,
                        pr,
                    )?;
                    if flipped {
                        let (ccx, _) = frame.center();
                        group(
                            s,
                            cell_text_start,
                            Transform::from_row(-1., 0., 0., 1., 2. * ccx, 0.),
                        );
                    }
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
        parts.insert("ppt/presentation.xml".into(), br#"<presentation><sldIdLst><sldId id="s"/></sldIdLst><sldSz cx="9525000" cy="5715000"/></presentation>"#.to_vec().into());
        parts.insert(
            "ppt/_rels/presentation.xml.rels".into(),
            br#"<Relationships><Relationship Id="s" Target="slides/a.xml"/></Relationships>"#
                .to_vec()
                .into(),
        );
        parts.insert("ppt/slides/a.xml".into(), b"<broken>".to_vec().into());
        let deck = open_deck(parts).unwrap();
        assert!(deck.any_truncated());
        deck.reset_font_cache();
        assert!(deck.any_truncated());
        let sl = deck.slide(0).unwrap();
        assert!(sl.truncated);
    }

    #[test]
    fn slide_work_budget_stops_runaway() {
        let mut pics = paint::Pictures::default();
        let mut b = Budget::for_slide(&mut pics);
        assert!(b.spend(32 * MIB + 1).is_err());
    }

    #[test]
    fn repeated_slide_shares_cache_entry() {
        let mut parts = Parts::new();
        let ids = r#"<sldId id="s"/>"#.repeat(500);
        parts.insert(
            "ppt/presentation.xml".into(),
            format!(
                r#"<presentation><sldIdLst>{ids}</sldIdLst><sldSz cx="9525000" cy="5715000"/></presentation>"#
            )
            .into_bytes()
            .into(),
        );
        parts.insert(
            "ppt/_rels/presentation.xml.rels".into(),
            br#"<Relationships><Relationship Id="s" Target="slides/a.xml"/></Relationships>"#
                .to_vec()
                .into(),
        );
        parts.insert(
            "ppt/slides/a.xml".into(),
            r#"<sld><cSld><spTree><sp><spPr><xfrm><ext cx="9525000" cy="952500"/></xfrm></spPr><txBody><p><r><t>مرحبا</t></r></p></txBody></sp></spTree></cSld></sld>"#
                .as_bytes()
                .to_vec()
                .into(),
        );
        let deck = open_deck(parts).unwrap();
        assert_eq!(deck.len(), 500);
        let first = deck.slide(0).unwrap();
        let last = deck.slide(499).unwrap();
        assert!(Arc::ptr_eq(&first, &last));
        #[cfg(feature = "bundled-fonts")]
        assert!(!last.page.items.is_empty());
        assert!(!last.paragraphs.is_empty());
    }
}
