// SPDX-License-Identifier: MPL-2.0
//! Convert supported DrawingML objects and layout placeholders for authoring.
//! The object-only fallback runs after XML preservation is unavailable.
//! Its budget checks also cover preserved slides with missing design parts.
use super::*;
use crate::edit::{
    Crop, EditableSlide, ElementKind, Flip, ImageFormat, MAX_ALT_TEXT_BYTES,
    MAX_DECK_PICTURE_BYTES, MAX_ELEMENTS_PER_SLIDE, MAX_GROUP_DEPTH, MAX_IMAGE_BYTES,
    MAX_PARAGRAPHS_PER_BOX, MAX_RUNS_PER_BOX, MAX_RUNS_PER_PARAGRAPH, MAX_SLIDE_BODY_TEXT_BYTES,
    MAX_SLIDE_GLYPHS, Merged, Proofing, Ready, ShapeKind, SlideElement, Source, TableCell,
    TableRow, TextAlign, TextParagraph, TextRun,
};
use crate::{lists, paragraph};

/// The pictures of a presentation while it becomes editable. One used on many
/// slides is kept once.
pub(crate) struct Media {
    remaining: usize,
    /// What is left of it for pictures. Clips can be much larger.
    pictures: usize,
    /// The keys of `kept`, oldest first, and whether each is a picture.
    order: Vec<(String, bool)>,
    kept: HashMap<String, Arc<[u8]>>,
    readable: HashMap<String, bool>,
    tracks: HashMap<String, Option<Arc<crate::edit::media::Captions>>>,
}

impl Media {
    pub(crate) fn new(budget: usize) -> Self {
        Self {
            remaining: budget,
            pictures: budget.min(MAX_DECK_PICTURE_BYTES),
            order: vec![],
            kept: HashMap::new(),
            readable: HashMap::new(),
            tracks: HashMap::new(),
        }
    }

    /// Where to go [back to](Self::back_to) when a slide can't be used after all.
    pub(crate) fn mark(&self) -> usize {
        self.order.len()
    }

    /// Give up what was read since the mark.
    pub(crate) fn back_to(&mut self, mark: usize) {
        for (key, picture) in self.order.drain(mark..) {
            self.tracks.remove(&key);
            if let Some(bytes) = self.kept.remove(&key) {
                self.remaining += bytes.len();
                if picture {
                    self.pictures += bytes.len();
                }
            }
        }
    }

    /// Clips on several slides can share the same parsed cues.
    pub(crate) fn track(
        &mut self,
        parts: &Parts,
        path: &str,
    ) -> Option<Arc<crate::edit::media::Captions>> {
        if let Some(known) = self.tracks.get(path) {
            return known.clone();
        }
        let bytes = self.payload(parts, path).ok()?;
        let track = crate::edit::media::Captions::parse(&bytes).ok();
        self.tracks.insert(path.to_owned(), track.clone());
        track
    }

    /// A picture that can be edited, if this is one.
    pub(crate) fn picture(&mut self, parts: &Parts, key: &str) -> Option<(ImageFormat, Arc<[u8]>)> {
        let bytes = parts.get(key)?;
        let format = ImageFormat::of(bytes)?;
        let readable = match self.readable.get(key) {
            Some(known) => *known,
            None => {
                let readable = format.can_read(bytes);
                self.readable.insert(key.to_owned(), readable);
                readable
            }
        };
        if !readable {
            return None;
        }
        Some((format, self.get(parts, key).ok()?))
    }

    fn get(&mut self, parts: &Parts, key: &str) -> Result<Arc<[u8]>> {
        ensure!(
            parts.get(key).is_some_and(|b| b.len() <= MAX_IMAGE_BYTES),
            "image limit"
        );
        self.take(parts, key, true)
    }
    /// The bytes of a clip or of its captions.
    pub(crate) fn payload(&mut self, parts: &Parts, key: &str) -> Result<Arc<[u8]>> {
        self.take(parts, key, false)
    }
    fn take(&mut self, parts: &Parts, key: &str, picture: bool) -> Result<Arc<[u8]>> {
        if let Some(kept) = self.kept.get(key) {
            return Ok(kept.clone());
        }
        let bytes = parts.get(key).context("missing media")?.clone();
        let remaining = self
            .remaining
            .checked_sub(bytes.len())
            .context("media limit")?;
        if picture {
            self.pictures = self
                .pictures
                .checked_sub(bytes.len())
                .context("media limit")?;
        }
        self.remaining = remaining;
        self.order.push((key.to_owned(), picture));
        self.kept.insert(key.to_owned(), bytes.clone());
        Ok(bytes)
    }
}

/// How the coordinates inside of a group become those of the slide.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Placement {
    // The box of the group on the slide or in the group around it, and the
    // same box in the coordinates of its objects.
    outer: Box2,
    inner: Box2,
    angle: f32,
    flip: Flip,
}

impl Placement {
    /// None for a group that is drawn in a way objects can't be on their own.
    pub(crate) fn of(group: N) -> Option<Option<Self>> {
        let pr = group.child("grpSpPr");
        if pr
            .children()
            .filter(Node::is_element)
            .any(|c| !matches!(c.tag(), "xfrm" | "extLst"))
        {
            return None;
        }
        let xf = pr.child("xfrm");
        if !xf.is_element() {
            return Some(None);
        }
        let flip = Flip {
            across: xf.yes("flipH"),
            down: xf.yes("flipV"),
        };
        let area = |at: &str, size: &str| {
            let (at, size) = (xf.child(at), xf.child(size));
            Box2::new(at.px("x"), at.px("y"), size.px("cx"), size.px("cy"))
        };
        let (outer, inner) = (area("off", "ext"), area("chOff", "chExt"));
        let angle = xf.num("rot", 0.) / 60000.;
        let sizes = [outer.w, outer.h, inner.w, inner.h];
        if sizes == [0.; 4] && angle == 0. {
            return Some(None);
        }
        sizes
            .iter()
            .all(|size| size.is_finite() && *size > 0.)
            .then_some(Some(Self {
                outer,
                inner,
                angle,
                flip,
            }))
    }

    pub(crate) fn translate(&mut self, dx: f32, dy: f32) {
        self.outer.x += dx;
        self.outer.y += dy;
    }

    // A reflection reverses the sense of every rotation below it.
    fn reflect(self, x: f32, y: f32, angle: f32, flip: &mut Flip) -> (f32, f32, f32) {
        flip.across ^= self.flip.across;
        flip.down ^= self.flip.down;
        (
            if self.flip.across { -x } else { x },
            if self.flip.down { -y } else { y },
            if self.flip.across ^ self.flip.down {
                -angle
            } else {
                angle
            },
        )
    }

    // Lengths of the two scaled local axes. The editor represents an
    // obliquely stretched rectangle by an orthogonal box. Keep the actual
    // scale on the group in the file so PowerPoint retains the shear.
    fn scale(self, angle: f32) -> (f32, f32) {
        let (sx, sy) = (self.outer.w / self.inner.w, self.outer.h / self.inner.h);
        let (s, c) = angle.to_radians().sin_cos();
        ((sx * c).hypot(sy * s), (sx * s).hypot(sy * c))
    }

    pub(super) fn apply(self, b: Box2, angle: f32, flip: &mut Flip) -> (Box2, f32) {
        let (w, h) = self.scale(angle);
        let (cx, cy) = b.center();
        let (ix, iy) = self.inner.center();
        let (ox, oy) = self.outer.center();
        let (x, y, angle) = self.reflect(
            (cx - ix) * self.outer.w / self.inner.w,
            (cy - iy) * self.outer.h / self.inner.h,
            angle,
            flip,
        );
        let (s, c) = self.angle.to_radians().sin_cos();
        let (w, h) = (w * b.w, h * b.h);
        (
            Box2::new(
                ox + x * c - y * s - w / 2.,
                oy + x * s + y * c - h / 2.,
                w,
                h,
            ),
            angle + self.angle,
        )
    }

    pub(crate) fn local(self, (b, angle, mut flip): (Box2, f32, Flip)) -> (Box2, f32, Flip) {
        let (cx, cy) = b.center();
        let (ix, iy) = self.inner.center();
        let (ox, oy) = self.outer.center();
        let (x, y) = (cx - ox, cy - oy);
        let (s, c) = self.angle.to_radians().sin_cos();
        let (x, y, angle) =
            self.reflect(x * c + y * s, y * c - x * s, angle - self.angle, &mut flip);
        let (w, h) = self.scale(angle);
        let (w, h) = (b.w / w, b.h / h);
        (
            Box2::new(
                ix + x * self.inner.w / self.outer.w - w / 2.,
                iy + y * self.inner.h / self.outer.h - h / 2.,
                w,
                h,
            ),
            angle.rem_euclid(360.),
            flip,
        )
    }
}

type Grouped<'a> = Vec<(N<'a>, Vec<u64>, Vec<Placement>)>;

/// The objects of a slide in their order, with the groups they are in. False
/// when a group can't be edited.
fn collect<'a>(
    tree: N<'a>,
    groups: &[u64],
    placements: &[Placement],
    next: &mut u64,
    out: &mut Grouped<'a>,
) -> bool {
    for n in tree.children().filter(Node::is_element) {
        match n.tag() {
            "nvGrpSpPr" | "grpSpPr" | "extLst" => {}
            "grpSp" => {
                if groups.len() >= MAX_GROUP_DEPTH {
                    return false;
                }
                let Some(placement) = Placement::of(n) else {
                    return false;
                };
                let mut groups = groups.to_vec();
                groups.push(*next);
                *next += 1;
                let mut placements = placements.to_vec();
                placements.extend(placement);
                if !collect(n, &groups, &placements, next, out) {
                    return false;
                }
            }
            "sp" | "pic" | "graphicFrame" => {
                out.push((n, groups.to_vec(), placements.to_vec()));
            }
            _ => return false,
        }
    }
    true
}

/// Resolve the nearest underline paint, including resets to the text colour.
pub(super) fn effects(theme: &Theme, props: &[N]) -> crate::edit::TextEffects {
    let child = |tag: &str, reset: &str| {
        props
            .iter()
            .find_map(|n| n.children().find(|c| c.tag() == tag || c.tag() == reset))
    };
    let line = child("uLn", "uLnTx");
    let underline = attr(props, "u");
    crate::edit::TextEffects {
        double_strike: attr(props, "strike") == "dblStrike",
        explicit_strike: attr(props, "strike") == "noStrike",
        underline: crate::edit::UNDERLINES
            .iter()
            .copied()
            .find(|&v| v == underline)
            .unwrap_or_default(),
        cap: match attr(props, "cap") {
            "none" => "none",
            "small" => "small",
            "all" => "all",
            _ => "",
        },
        fill: child("uFill", "uFillTx").and_then(|n| theme.color(n.child("solidFill"))),
        line: line.and_then(|n| theme.color(n.child("solidFill"))),
        width: line.and_then(|n| n.a("w").parse().ok()),
    }
}

pub(super) fn struck(props: &[N]) -> bool {
    matches!(attr(props, "strike"), "sngStrike" | "dblStrike")
}

/// How far text with these properties is above or below its line, in
/// thousandths of a percent of its size.
pub(super) fn baseline(props: &[N]) -> i32 {
    let value = attr(props, "baseline");
    let part = match value.strip_suffix('%') {
        Some(percent) => number(percent, 0.) * 1000.,
        None => number(value, 0.),
    };
    part.round().clamp(-100_000., 100_000.) as i32
}

/// The room between the letters of text with these properties.
pub(super) fn spacing(props: &[N]) -> i32 {
    crate::spacing::read(attr(props, "spc")).unwrap_or(0)
}

/// The colour behind text with these properties.
pub(super) fn highlight(theme: &Theme, props: &[N]) -> Option<[u8; 4]> {
    theme.color(first(props, "highlight"))
}

fn paint_of(theme: &Theme, node: N) -> Option<[u8; 4]> {
    theme.color(node.child("solidFill"))
}

pub(super) fn crop_of(cut: N) -> Crop {
    let side = |k| cut.pct(k, 0.) / 100_000.;
    Crop {
        left: side("l"),
        top: side("t"),
        right: side("r"),
        bottom: side("b"),
    }
}

fn unsupported(n: N, theme: &Theme) -> bool {
    if n.ancestors()
        .any(|p| matches!(p.tag(), "effectLst" | "scene3d" | "sp3d" | "prstTxWarp"))
        || n.parent().is_some_and(|p| {
            matches!(p.tag(), "rPr" | "defRPr") && matches!(n.tag(), "ln" | "gradFill" | "noFill")
        })
    {
        return false;
    }
    match n.tag() {
        "solidFill" | "highlight" => {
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
        "blip" => {
            !n.a("link").is_empty()
                || n.children().filter(Node::is_element).any(|c| {
                    !matches!(
                        c.tag(),
                        "lum"
                            | "hsl"
                            | "alphaModFix"
                            | "grayscl"
                            | "duotone"
                            | "clrChange"
                            | "extLst"
                    )
                })
        }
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
        "avLst" => {
            let shape = n.parent().filter(|shape| shape.tag() == "prstGeom");
            let own = |shape: &N| {
                shape
                    .ancestors()
                    .nth(2)
                    .is_some_and(|object| object.tag() == "sp")
            };
            n.children().any(|c| c.is_element()) && !shape.filter(own).is_some_and(Ready::reads_all)
        }
        "fillRect" => n.attributes().len() != 0,
        "pic" => {
            let pr = n.child("spPr");
            let form = pr.child("prstGeom").a("prst");
            (!form.is_empty() && crate::edit::Mask::find(form).is_none())
                || pr.children().filter(Node::is_element).any(|c| {
                    !matches!(
                        c.tag(),
                        "xfrm" | "prstGeom" | "ln" | "effectLst" | "scene3d" | "sp3d"
                    )
                })
                || n.child("style").is_element()
        }
        "blipFill" => n.parent().is_none_or(|p| p.tag() != "pic"),
        // Only the full importer preserves legacy links without a modern embed.
        "videoFile" | "audioFile" => n
            .parent()
            .is_none_or(|nv| nv.find("media").a("embed").is_empty()),
        "hlinkClick" => n.a("action") != "ppaction://media",
        "srcRect" => !crop_of(n).valid(),
        "gradFill" | "pattFill" | "grpFill" | "tile" | "oleObj" | "chart" | "effectDag"
        | "prstDash" | "custDash" | "headEnd" | "tailEnd" => true,
        _ => {
            n.yes("hMerge")
                || n.yes("vMerge")
                || (n.tag() != "xfrm" && (n.yes("flipH") || n.yes("flipV")))
                || n.yes("hidden")
                || n.num("gridSpan", 1.) > 1.
                || n.num("rowSpan", 1.) > 1.
        }
    }
}

pub(super) fn resolve_placeholder<'a>(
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

/// Where a line gets its look from, the closest first.
pub(super) fn para_props<'a>(p: N<'a>, bodies: [N<'a>; 3], tx_style: N<'a>) -> Vec<N<'a>> {
    let pp = p.child("pPr");
    let level = (pp.num("lvl", 0.) as usize).min(8);
    let mut props = vec![pp];
    props.extend(level_props(level, bodies, tx_style));
    props
}

/// Where the lines on a level get their look from, the closest first. The text
/// that a layout or master shows as an example is not asked: its look is its own.
fn level_props<'a>(level: usize, bodies: [N<'a>; 3], tx_style: N<'a>) -> Vec<N<'a>> {
    let [own, layout, master] = bodies.map(|body| body.child("lstStyle"));
    let lists = [own, layout, master, tx_style];
    let key = format!("lvl{}pPr", level + 1);
    // What is said about all levels comes after what is said about this one.
    let mut props = lists.map(|list| list.child(&key)).to_vec();
    props.extend(lists.map(|list| list.child("defPPr")));
    props
}

/// `from` is where the object starts, for one that is kept as it is.
pub(super) fn paragraphs(
    theme: &Theme,
    [body, layout, master]: [N; 3],
    tx_style: N,
    (ink, bold): (Option<[u8; 4]>, bool),
    from: Option<usize>,
) -> Vec<TextParagraph> {
    let heavy = |props: &[N]| match attr(props, "b") {
        "" => bold,
        value => matches!(value, "1" | "true"),
    };
    let origin = |n: N| match from {
        Some(from) => Source::new(n.range().start - from),
        None => Source::default(),
    };
    let bodies = [body, layout, master];
    let mut styles = [None, None];
    body.children()
        .filter(|p| p.tag() == "p")
        .map(|p| {
            let props = para_props(p, bodies, tx_style);
            let defaults: Vec<_> = props.iter().map(|n| n.child("defRPr")).collect();
            let rtl = matches!(attr(&props, "rtl"), "1" | "true");
            // What is typed into an empty line looks like the line.
            let mut end = vec![p.child("endParaRPr")];
            end.extend_from_slice(&defaults);
            let empty = TextRun {
                hyperlink: None,
                origin: origin(p),
                font: fonts::names(theme, &end),
                text: String::new(),
                bold: heavy(&end),
                italic: matches!(attr(&end, "i"), "1" | "true"),
                underline: !matches!(attr(&end, "u"), "" | "none"),
                effects: effects(theme, &end),
                strike: struck(&end),
                baseline: baseline(&end),
                spacing: spacing(&end),
                highlight: highlight(theme, &end),
                proofing: Proofing::read(attr(&end, "lang"), attr(&end, "noProof")),
                font_size: (number(attr(&end, "sz"), 1800.) / 100.).clamp(4., 400.),
                color: end
                    .into_iter()
                    .find_map(|n| paint_of(theme, n))
                    .or(ink)
                    .unwrap_or([0, 0, 0, 255]),
            };
            let mut paragraph = TextParagraph {
                origin: origin(p),
                rtl,
                bullet_font: lists::bullet_font(&props, theme),
                list: lists::read(
                    &props,
                    styles[usize::from(rtl)].get_or_insert_with(|| {
                        lists::styles(|level| level_props(level, bodies, tx_style), rtl)
                    }),
                    rtl,
                ),
                align: match attr(&props, "algn") {
                    "ctr" => TextAlign::Center,
                    "r" => TextAlign::Right,
                    "just" => TextAlign::Justify,
                    "dist" => TextAlign::Distribute,
                    "" if rtl => TextAlign::Right,
                    _ => TextAlign::Left,
                },
                space: paragraph::read(&props),
                tabs: paragraph::tabs(&props),
                runs: p
                    .children()
                    .filter(|r| {
                        matches!(r.tag(), "r" | "fld" | "br") || crate::equation::math(*r).is_some()
                    })
                    .map(|r| {
                        if let Some(math) = crate::equation::math(r) {
                            let mut run = empty.clone();
                            run.origin = origin(r);
                            run.origin.math = Some(crate::equation::rtl(math, rtl));
                            run.text = crate::equation::linear(math);
                            let props = math.find("rPr");
                            run.font_size =
                                (props.num("sz", run.font_size * 100.) / 100.).clamp(4., 400.);
                            run.color = paint_of(theme, props).unwrap_or(run.color);
                            return run;
                        }
                        let mut pr = Vec::with_capacity(1 + defaults.len());
                        pr.push(r.child("rPr"));
                        pr.extend_from_slice(&defaults);
                        TextRun {
                            hyperlink: None,
                            origin: if r.tag() == "fld" {
                                origin(r).with_field(r.a("type"))
                            } else {
                                origin(r)
                            },
                            font: fonts::names(theme, &pr),
                            text: if r.tag() == "br" {
                                "\n"
                            } else {
                                r.child("t").text().unwrap_or_default()
                            }
                            .to_owned(),
                            bold: heavy(&pr),
                            italic: matches!(attr(&pr, "i"), "1" | "true"),
                            underline: !matches!(attr(&pr, "u"), "" | "none"),
                            effects: effects(theme, &pr),
                            strike: struck(&pr),
                            baseline: baseline(&pr),
                            spacing: spacing(&pr),
                            highlight: highlight(theme, &pr),
                            proofing: Proofing::read(attr(&pr, "lang"), attr(&pr, "noProof")),
                            font_size: (number(attr(&pr, "sz"), 1800.) / 100.).clamp(4., 400.),
                            color: pr
                                .into_iter()
                                .find_map(|n| paint_of(theme, n))
                                .or(ink)
                                .unwrap_or([0, 0, 0, 255]),
                        }
                    })
                    .collect(),
            };
            if paragraph.runs.is_empty() && (from.is_some() || p.child("endParaRPr").is_element()) {
                paragraph.runs.push(empty);
            }
            paragraph
        })
        .collect()
}

/// The colour and the weight the style of a table gives the text of a cell.
pub(super) fn cell_look<'a>(
    theme: &Theme,
    styles: &HashMap<&'a str, N<'a>>,
    tbl: N<'a>,
    cell: (usize, usize),
    size: (usize, usize),
) -> (Option<[u8; 4]>, bool) {
    let style = CellStyle::of(styles, tbl, cell, size);
    let text = first(&style.levels, "tcTxStyle");
    let ink = theme.color(text).or_else(|| paint_of(theme, text));
    (
        ink.or(style.header.then_some([255; 4])),
        style.header || bold_by_style(text),
    )
}

fn table_style(pr: N) -> crate::edit::TableStyle {
    crate::edit::TableStyle {
        id: pr
            .child("tableStyleId")
            .text()
            .unwrap_or_default()
            .trim()
            .to_owned(),
        flags: crate::edit::FLAGS.map(|name| pr.yes(name)),
    }
}

fn cell_format(theme: &Theme, pr: N) -> crate::edit::CellFormat {
    crate::edit::CellFormat {
        margins: crate::edit::SIDES.map(|side| (!pr.a(side).is_empty()).then(|| pr.px(side))),
        anchor: ["t", "ctr", "b", "just", "dist"]
            .into_iter()
            .find(|v| *v == pr.a("anchor")),
        borders: crate::edit::EDGES.map(|edge| {
            let line = pr.child(edge);
            line.is_element().then(|| {
                let width = if line.child("noFill").is_element() {
                    0
                } else {
                    line.num("w", 12700.) as u32
                };
                (width, paint_of(theme, line).unwrap_or([0, 0, 0, 255]))
            })
        }),
        no_fill: pr.child("noFill").is_element(),
    }
}

/// The text of the cells looks as the `styles` of the file say, if they are
/// given. The style identifier stays with the table in either case.
pub(super) fn table<'a>(
    theme: &Theme,
    tbl: N<'a>,
    from: Option<usize>,
    styles: Option<&HashMap<&'a str, N<'a>>>,
) -> ElementKind {
    let origin = |n: N| match from {
        Some(from) => Source::new(n.range().start - from),
        None => Source::default(),
    };
    let count = |parent: N, tag: &str| parent.children().filter(|n| n.tag() == tag).count();
    let size = (count(tbl, "tr"), count(tbl.child("tblGrid"), "gridCol"));
    let look = |cell: (usize, usize)| {
        styles.map_or((None, false), |styles| {
            cell_look(theme, styles, tbl, cell, size)
        })
    };
    ElementKind::Table {
        style: table_style(tbl.child("tblPr")),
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
            .enumerate()
            .map(|(i, row)| TableRow {
                origin: origin(row),
                height: row.px("h"),
                cells: row
                    .children()
                    .filter(|n| n.tag() == "tc")
                    .enumerate()
                    .map(|(j, cell)| TableCell {
                        origin: origin(cell),
                        like: Source::default(),
                        merged: if cell.yes("hMerge") {
                            Merged::Before
                        } else if cell.yes("vMerge") {
                            Merged::Above
                        } else {
                            Merged::No
                        },
                        format: cell_format(theme, cell.child("tcPr")),
                        fill: paint_of(theme, cell.child("tcPr")),
                        paragraphs: paragraphs(
                            theme,
                            [
                                cell.child("txBody"),
                                cell.document().root(),
                                cell.document().root(),
                            ],
                            cell.document().root(),
                            look((i, j)),
                            from,
                        ),
                    })
                    .collect(),
            })
            .collect(),
    }
}

pub(super) fn background_fill(
    bg: N,
    theme: &Theme,
    rel: &Relations,
    parts: &Parts,
    media: &mut Media,
) -> Option<crate::edit::Background> {
    use crate::edit::{Background, PATTERNS, PictureMode};
    let pr = bg.child("bgPr");
    let grad = pr.child("gradFill");
    if grad.is_element() {
        let mut stops = grad
            .child("gsLst")
            .children()
            .filter(|n| n.tag() == "gs")
            .filter_map(|s| Some((s.pct("pos", 0.).clamp(0., 100000.) as u32, theme.color(s)?)))
            .take(64)
            .collect::<Vec<_>>();
        stops.sort_by_key(|s| s.0);
        let path = grad.child("path");
        if path.is_element() {
            return (stops.len() >= 2).then(|| Background::Radial {
                radial: crate::edit::Radial::read(path),
                stops,
            });
        }
        return (stops.len() >= 2).then(|| Background::Linear {
            angle: grad.child("lin").num("ang", 0.).rem_euclid(21600000.) as u32,
            stops,
        });
    }
    let pat = pr.child("pattFill");
    if pat.is_element() {
        return Some(Background::Pattern {
            preset: PATTERNS.iter().position(|p| *p == pat.a("prst"))?,
            foreground: theme.color(pat.child("fgClr")).unwrap_or([0, 0, 0, 255]),
            background: theme.color(pat.child("bgClr")).unwrap_or([255; 4]),
        });
    }
    let pic = pr.child("blipFill");
    if pic.is_element() {
        let id = super::picture_id(pic, rel, parts);
        if rel.external.contains(id) {
            return None;
        }
        let (format, bytes) = media.picture(parts, rel.ids.get(id)?)?;
        let rect = pic.child("srcRect");
        let crop = ["l", "t", "r", "b"].map(|k| rect.pct(k, 0.).round() as i32);
        let mode = if pic.child("tile").is_element() {
            PictureMode::Tile
        } else if rect.is_element() {
            PictureMode::Fill(crop)
        } else {
            PictureMode::Stretch
        };
        let opacity = (pic.child("blip").child("alphaModFix").pct("amt", 100000.) * 255. / 100000.)
            .round() as u8;
        return Some(Background::Picture {
            format,
            bytes,
            opacity,
            mode,
        });
    }
    theme
        .color(pr.child("solidFill"))
        .or_else(|| theme.color(bg.child("bgRef")))
        .map(Background::Solid)
}

pub(super) fn hides_master(root: N) -> bool {
    [root, root.child("cSld")]
        .iter()
        .any(|n| matches!(n.a("showMasterSp"), "0" | "false"))
}

impl PptxSource {
    /// Only representational gaps return Ok(None). Invalid parts and exhausted
    /// budgets remain errors, even when the slide also needs rasterization.
    pub(crate) fn editable(
        &self,
        index: usize,
        media: &mut Media,
        remaining_text: &mut usize,
        search_room: &mut usize,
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
                if lists::has_mark(&props) {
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
                media.get(&self.parts, key)?;
            }
        }
        *remaining_text = remaining_text
            .checked_sub(slide_text_bytes)
            .context("deck text budget exceeded")?;
        let mut bg = body.child("bg");
        let mut background_rel = &rel;
        for (layer, layer_rel) in [(layout.root_element(), &lr), (master.root_element(), &mr)] {
            let source = layer.child("cSld");
            if !bg.is_element() {
                bg = source.child("bg");
                background_rel = layer_rel;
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
        let background_fill = background_fill(bg, theme, background_rel, &self.parts, media);
        if unsupported_tree(tree) || (bg.is_element() && background_fill.is_none()) {
            return Ok(None);
        }
        let mut slide = EditableSlide {
            title_layout: layout.root_element().a("type") == "title",
            layout_rtl: crate::keep::layout_direction(root),
            skip_title: false,
            motion: Default::default(),
            recording: None,
            advance_ms: crate::keep::show::advance(root),
            fade: crate::loss::plain_fade(root.child("transition")),
            id: 0,
            opened: Some(index),
            hidden: matches!(root.a("show"), "0" | "false"),
            notes: String::new(),
            comments: None,
            formatted_notes: None,
            background: background_fill
                .as_ref()
                .map_or([255; 4], crate::edit::Background::swatch),
            background_fill,
            inherits_background: !bg.is_element(),
            hide_master_graphics: hides_master(root),
            elements: vec![],
            origin: Default::default(),
            layout: Default::default(),
            missed: vec![],
            moved: false,
            paint_order: Default::default(),
        };
        let mut objects = vec![];
        if !collect(tree, &[], &[], &mut 1, &mut objects) {
            return Ok(None);
        }
        for (n, groups, placements) in objects {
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
            if !(w.is_finite() && h.is_finite() && w > 0. && h > 0.) {
                return Ok(None);
            }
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
                    let stroke = theme.outline(&[line], none);
                    let bare = fill.is_none() && stroke.is_none();
                    let ready = pr.child("prstGeom");
                    let shape = if pr.child("custGeom").is_element() {
                        let Some(shape) = ShapeKind::custom(pr.child("custGeom"), w, h) else {
                            return Ok(None);
                        };
                        shape
                    } else if ready.a("prst").is_empty() && n.child("txBody").is_element() {
                        ShapeKind::TextBox
                    } else if let Some(shape) = Ready::read(ready) {
                        ShapeKind::of(shape, bare)
                    } else {
                        return Ok(None);
                    };
                    ElementKind::Shape {
                        shape,
                        fill,
                        stroke,
                        paragraphs: paragraphs(
                            theme,
                            chain.map(|n| n.child("txBody")),
                            tx_style,
                            (None, false),
                            None,
                        ),
                    }
                }
                "graphicFrame" if n.find("tbl").is_element() => {
                    table(theme, n.find("tbl"), None, None)
                }
                "pic" => {
                    if has_inherited_styling(chain[1]) || has_inherited_styling(chain[2]) {
                        return Ok(None);
                    }
                    let id = super::picture_id(n.child("blipFill"), &rel, &self.parts);
                    if rel.external.contains(id) {
                        return Ok(None);
                    }
                    let key = rel.ids.get(id).context("missing picture")?;
                    let bytes = media.get(&self.parts, key)?;
                    let Some(format) = ImageFormat::of(&bytes) else {
                        return Ok(None);
                    };
                    ElementKind::Image {
                        format,
                        bytes,
                        alt: n.find("cNvPr").a("descr").into(),
                        crop: crop_of(n.child("blipFill").child("srcRect")),
                        effects: super::picture_effects(n.child("blipFill"), theme),
                        lock_ratio: n.find("picLocks").yes("noChangeAspect"),
                    }
                }
                _ => return Ok(None),
            };
            let mut bounds = Box2::new(o.px("x"), o.px("y"), w, h);
            let mut rotation_deg = xf.num("rot", 0.) / 60000.;
            let mut flip = Flip {
                across: xf.yes("flipH"),
                down: xf.yes("flipV"),
            };
            for placement in placements.iter().rev() {
                (bounds, rotation_deg) = placement.apply(bounds, rotation_deg, &mut flip);
            }
            slide.elements.push(SlideElement {
                ink: None,
                hyperlink: None,
                title: chain
                    .iter()
                    .any(|shape| matches!(ph(*shape).a("type"), "title" | "ctrTitle")),
                info: crate::edit::ObjectInfo::for_element(n, &kind),
                group_info: crate::edit::ObjectInfo::parents(n, &groups, slide.elements.last()),
                footer: chain
                    .into_iter()
                    .find_map(|shape| crate::edit::footer::Slot::read(ph(shape).a("type"))),
                id: 0,
                bounds,
                rotation_deg: if placements.is_empty() {
                    rotation_deg
                } else {
                    rotation_deg.rem_euclid(360.)
                },
                flip,
                text_frame: crate::text_frame::TextFrame::read(
                    &chain.map(|n| n.child("txBody").child("bodyPr")),
                ),
                groups,
                kind,
                origin: Default::default(),
                regions: if n.tag() == "pic" {
                    super::search::object(&self.parts, &rel, n, bounds, &mut budget, search_room)
                } else {
                    Default::default()
                },
                clip: super::clips::read(n, &rel, &self.parts, media),
                odp_node: None,
                keep_look: false,
                binding: None,
                starter: crate::edit::Starter::read(ph(n)),
                appearance: crate::edit::Appearance {
                    original_fx: super::effects::original(n),
                    ..Default::default()
                },
                connector: None,
            });
        }
        Ok(Some(slide))
    }
}
