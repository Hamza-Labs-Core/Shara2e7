// SPDX-License-Identifier: MPL-2.0
//! Edit the design graph in a private package, then validate before publishing it.
use super::*;
use crate::write::{build_layout_xml, build_master_xml, px_to_emu};
mod frames;
pub(crate) use frames::{carried, detach, from_sheet, on_page, sheet, single, theme};

/// The shapes the design editor makes, by their names in the file.
const DRAWN: [&str; 4] = ["rect", "ellipse", "roundRect", "triangle"];

#[derive(Clone, Debug)]
pub struct MasterDesign {
    pub path: String,
    pub name: String,
    pub master: bool,
    pub objects: Vec<DesignObject>,
    /// Six digits, or what [`crate::edit::Background::design`] makes of a gradient.
    pub background: String,
}
#[derive(Clone, Debug)]
pub struct DesignObject {
    pub id: u32,
    /// A placeholder, a shape or "logo". "group", "table", "chart" and "frame"
    /// are objects of the file that move and get names as a whole.
    pub kind: String,
    pub name: String,
    /// Left, top, width and height in slide pixels.
    pub bounds: [f32; 4],
    pub color: String,
    pub points: u32,
    pub rtl: bool,
}

impl MasterDesign {
    /// The object in front at a point of the page, in slide pixels.
    pub fn object_at(&self, x: f32, y: f32) -> Option<&DesignObject> {
        self.objects.iter().rev().find(|object| {
            let [left, top, width, height] = object.bounds;
            (left..=left + width).contains(&x) && (top..=top + height).contains(&y)
        })
    }
}

pub enum DesignEdit {
    Rename(String),
    AddMaster(String),
    AddLayout(String),
    Duplicate(String),
    Mirror(String),
    Delete,
    Background(String),
    Put(DesignObject),
    Logo(DesignObject, Vec<u8>),
    Remove(u32),
    Apply(usize),
}

fn targets(parts: &Parts, path: &str, kind: &str) -> Result<Vec<String>> {
    Ok(relations(parts, path)?
        .into_iter()
        .filter(|r| role(&r.kind) == kind)
        .filter_map(|r| r.part)
        .collect())
}
/// The frame of a chart of a newer form, such as a waterfall. The file has it beside
/// something older, for programs that do not know it.
fn modern(n: N<'_>) -> Option<N<'_>> {
    if n.tag() != "AlternateContent" {
        return None;
    }
    n.children()
        .filter(|branch| branch.tag() == "Choice")
        .flat_map(|branch| branch.children())
        .find(|n| n.tag() == "graphicFrame" && frames::kind(*n) == "chart")
}
/// What says the name, the place and the kind of an object.
fn shown(n: N<'_>) -> N<'_> {
    modern(n).unwrap_or(n)
}
/// The object in each form that the file has of it.
fn forms(n: N<'_>) -> Vec<N<'_>> {
    if modern(n).is_none() {
        return vec![n];
    }
    n.children()
        .filter(|branch| matches!(branch.tag(), "Choice" | "Fallback"))
        .flat_map(shapes)
        .collect()
}
fn listed(n: N<'_>) -> bool {
    matches!(n.tag(), "sp" | "pic" | "grpSp" | "graphicFrame") || modern(n).is_some()
}
fn shapes(tree: N<'_>) -> impl Iterator<Item = N<'_>> {
    tree.children().filter(|n| listed(*n))
}
/// The object `id` of a design. What is in a group has no number of its own here, and a
/// damaged file can use one twice.
pub(crate) fn object<'a>(root: N<'a>, id: u32) -> Option<N<'a>> {
    shapes(root.child("cSld").child("spTree")).find(|n| number(*n) == id)
}
/// How many objects of a design are no shapes here, such as lines that join two of them.
pub(crate) fn unlisted(root: N<'_>) -> usize {
    root.child("cSld")
        .child("spTree")
        .children()
        .filter(|n| matches!(n.tag(), "cxnSp" | "contentPart" | "AlternateContent"))
        .filter(|n| !listed(*n))
        .count()
}
fn props(n: N<'_>) -> N<'_> {
    let n = shown(n);
    n.child(match n.tag() {
        "pic" => "nvPicPr",
        "grpSp" => "nvGrpSpPr",
        "graphicFrame" => "nvGraphicFramePr",
        "cxnSp" => "nvCxnSpPr",
        _ => "nvSpPr",
    })
}
fn ph(n: N<'_>) -> N<'_> {
    props(n).child("nvPr").child("ph")
}
fn number(n: N<'_>) -> u32 {
    props(n).child("cNvPr").a("id").parse().unwrap_or_default()
}
fn bounds(n: N<'_>) -> [f32; 4] {
    let x = frames::frame_of(n);
    if n.tag() == "grpSp" && !x.child("ext").is_element() {
        return frames::around(n);
    }
    let v = |node: N, key: &str| node.a(key).parse::<f32>().unwrap_or_default() / 9525.;
    let o = x.child("off");
    let e = x.child("ext");
    [v(o, "x"), v(o, "y"), v(e, "cx"), v(e, "cy")]
}
fn inherited(parts: &Parts, path: &str, n: N) -> Result<[f32; 4]> {
    let rect = bounds(n);
    if rect[2] > 0. || !ph(n).is_element() {
        return Ok(rect);
    }
    if let Some(master) = super::super::lead(parts, path, "slideMaster") {
        let doc = parse(parts, &master)?;
        let kind = |s: N| match ph(s).a("type") {
            "title" | "ctrTitle" => 0,
            "dt" => 1,
            "ftr" => 2,
            "sldNum" => 3,
            _ => 4,
        };
        if let Some(base) = shapes(doc.root_element().child("cSld").child("spTree"))
            .find(|s| ph(*s).is_element() && kind(*s) == kind(n))
        {
            return Ok(bounds(base));
        }
    }
    Ok(rect)
}
pub(crate) fn list(parts: &Parts) -> Result<Vec<MasterDesign>> {
    let mut out = vec![];
    for master in targets(parts, PRESENTATION, "slideMaster")? {
        let layouts = targets(parts, &master, "slideLayout")?;
        for path in std::iter::once(master.clone()).chain(layouts) {
            ensure!(out.len() < 2048, "too many designs");
            let doc = parse(parts, &path)?;
            let root = doc.root_element();
            let c = root.child("cSld");
            let mut objects = vec![];
            for n in shapes(c.child("spTree")) {
                let p = ph(n);
                let kind = if n.tag() == "pic" {
                    "logo"
                } else if frames::composed(n) {
                    frames::kind(n)
                } else if !p.is_element() {
                    n.child("spPr").child("prstGeom").a("prst")
                } else if p.a("type").is_empty() {
                    "obj"
                } else {
                    p.a("type")
                };
                let style = n.child("txBody").child("lstStyle").child("lvl1pPr");
                let paint = if p.is_element() {
                    style.child("defRPr")
                } else {
                    n.child("spPr")
                };
                objects.push(DesignObject {
                    id: number(n),
                    kind: kind.into(),
                    name: props(n).child("cNvPr").a("name").into(),
                    bounds: inherited(parts, &path, n)?,
                    color: paint.child("solidFill").child("srgbClr").a("val").into(),
                    points: paint.a("sz").parse::<u32>().unwrap_or(2400) / 100,
                    rtl: matches!(style.a("rtl"), "1" | "true"),
                });
            }
            let name = if c.a("name").is_empty() {
                root.a("type")
            } else {
                c.a("name")
            };
            out.push(MasterDesign {
                master: path == master,
                path,
                name: name.into(),
                objects,
                background: paper(c.child("bg").child("bgPr")),
            });
        }
    }
    Ok(out)
}

fn change(
    parts: &mut Parts,
    path: &str,
    edit: impl FnOnce(&mut Patch, N) -> Result<()>,
) -> Result<()> {
    let doc = parse(parts, path)?;
    let text = doc.input_text();
    let mut patch = Patch::new(text);
    let root = doc.root_element();
    for (prefix, uri) in [("p", NS_P), ("a", NS_A), ("r", NS_R)] {
        match root.lookup_namespace_uri(Some(prefix)) {
            None => patch.declare(root, Some(prefix), uri),
            Some(v) => ensure!(v == uri, "conflicting namespace"),
        }
    }
    edit(&mut patch, root)?;
    let xml = patch.finish(0..text.len());
    parts.insert(path.into(), xml.into_bytes().into());
    Ok(())
}
fn save_rels(parts: &mut Parts, path: &str, rels: &[Rel]) {
    parts.insert(rels_path(path), rels_xml(path, rels).into_bytes().into());
}
fn attach(parts: &mut Parts, parent: &str, kind: &str, path: &str) -> Result<String> {
    let mut rels = relations(parts, parent)?;
    let id = format!("rId{}", next_id(&rels));
    ensure!(!rels.iter().any(|r| r.id == id), "relationship limit");
    rels.push(super::super::link(id.clone(), kind, path.into()));
    save_rels(parts, parent, &rels);
    Ok(id)
}
fn fresh(parts: &Parts, stem: &str, ext: &str) -> Result<String> {
    (1..100000)
        .map(|i| format!("ppt/{stem}{i}.{ext}"))
        .find(|p| !parts.contains_key(p))
        .context("part limit")
}
fn next_number(parts: &Parts) -> Result<u32> {
    let mut last = 1u32 << 31;
    for path in
        std::iter::once(PRESENTATION.to_owned()).chain(targets(parts, PRESENTATION, "slideMaster")?)
    {
        for n in parse(parts, &path)?
            .descendants()
            .filter(|n| matches!(n.tag(), "sldLayoutId" | "sldMasterId"))
        {
            last = last.max(plain(n, "id").parse().unwrap_or_default());
        }
    }
    last.checked_add(1).context("design id limit")
}
fn add(
    parts: &mut Parts,
    types: &mut Types,
    parent: &str,
    source: Option<&str>,
    name: &str,
) -> Result<String> {
    let master = parent == PRESENTATION;
    let (kind, tag) = if master {
        ("slideMaster", "sldMasterId")
    } else {
        ("slideLayout", "sldLayoutId")
    };
    let path = fresh(parts, &format!("{kind}s/{kind}"), "xml")?;
    let number = next_number(parts)?;
    let xml = if let Some(src) = source {
        parts[src].clone()
    } else if master {
        build_master_xml().into_bytes().into()
    } else {
        build_layout_xml().into_bytes().into()
    };
    parts.insert(path.clone(), xml);
    types.set(
        &path,
        &format!("application/vnd.openxmlformats-officedocument.presentationml.{kind}+xml"),
    );
    let id = attach(parts, parent, kind, &path)?;
    change(parts, parent, |patch, root| {
        let list = root.child(if master {
            "sldMasterIdLst"
        } else {
            "sldLayoutIdLst"
        });
        let item = format!(r#"<p:{tag} id="{number}" r:id="{id}"/>"#);
        if list.is_element() {
            patch.append(list, &item)
        } else {
            ensure!(!master, "missing master list");
            patch.insert(
                root,
                &["transition", "timing", "hf", "txStyles", "extLst"],
                &format!("<p:sldLayoutIdLst>{item}</p:sldLayoutIdLst>"),
            )
        }
        Ok(())
    })?;
    let mut rels = if let Some(src) = source {
        relations(parts, src)?
    } else {
        vec![]
    };
    rels.retain(|r| !matches!(role(&r.kind), "slideMaster" | "slideLayout"));
    if !master {
        save_rels(parts, &path, &rels);
        attach(parts, &path, "slideMaster", parent)?;
    } else {
        if source.is_none() {
            let first = targets(parts, PRESENTATION, "slideMaster")?
                .into_iter()
                .next()
                .context("no master")?;
            let theme = super::super::lead(parts, &first, "theme").context("no theme")?;
            rels.push(super::super::link("rId1".into(), "theme", theme));
        }
        save_rels(parts, &path, &rels);
    }
    change(parts, &path, |patch, root| {
        patch.attr(root, "preserve", Some("1"));
        patch.attr(root.child("cSld"), "name", Some(name));
        if master {
            let list = root.child("sldLayoutIdLst");
            if list.is_element() {
                patch.remove(list)
            }
        }
        Ok(())
    })?;
    if master {
        let layouts = if let Some(src) = source {
            targets(parts, src, "slideLayout")?
        } else {
            vec![]
        };
        if layouts.is_empty() {
            add(parts, types, &path, None, "Blank")?;
        }
        for layout in layouts {
            let label = parse(parts, &layout)?
                .root_element()
                .child("cSld")
                .a("name")
                .to_owned();
            add(parts, types, &path, Some(&layout), &label)?;
        }
    }
    Ok(path)
}

fn remove(parts: &mut Parts, types: &mut Types, parent: &str, path: &str) -> Result<()> {
    let mut rels = relations(parts, parent)?;
    let id = rels
        .iter()
        .find(|r| r.part.as_deref() == Some(path))
        .context("missing link")?
        .id
        .clone();
    rels.retain(|r| r.id != id);
    save_rels(parts, parent, &rels);
    change(parts, parent, |patch, root| {
        let entry = root
            .descendants()
            .find(|n| {
                matches!(n.tag(), "sldMasterId" | "sldLayoutId")
                    && n.attribute((NS_R, "id")) == Some(id.as_str())
            })
            .context("missing design id")?;
        patch.remove(entry);
        Ok(())
    })?;
    if parent == PRESENTATION {
        for child in targets(parts, path, "slideLayout")? {
            ensure!(child != PRESENTATION && child != path, "invalid child");
            remove(parts, types, path, &child)?;
        }
    }
    parts.remove(path);
    parts.remove(&rels_path(path));
    types.parts.remove(path);
    Ok(())
}

/// The background of a design in the words of [`MasterDesign::background`]. Colours of the
/// theme have none.
fn paper(look: N) -> String {
    let gradient = look.child("gradFill");
    if !gradient.is_element() {
        return look.child("solidFill").child("srgbClr").a("val").into();
    }
    let stop = |n: N| {
        let color = n.child("srgbClr");
        let hex = u32::from_str_radix(color.a("val"), 16).ok()?;
        let [_, r, g, b] = hex.to_be_bytes();
        let mut looks = color.children().filter(Node::is_element);
        if !looks.all(|look| look.tag() == "alpha") {
            return None;
        }
        let alpha = color.child("alpha").pct("val", 100000.) * 255. / 100000.;
        let at = n.pct("pos", 0.).clamp(0., 100000.) as u32;
        Some((at, [r, g, b, alpha.round() as u8]))
    };
    let stops: Option<Vec<_>> = gradient
        .child("gsLst")
        .children()
        .filter(|n| n.tag() == "gs")
        .map(stop)
        .collect();
    let Some(mut stops) = stops else {
        return String::new();
    };
    stops.sort_by_key(|stop| stop.0);
    let path = gradient.child("path");
    let fill = if path.is_element() {
        crate::edit::Background::Radial {
            radial: crate::edit::Radial::read(path),
            stops,
        }
    } else {
        let angle = gradient.child("lin").num("ang", 0.).rem_euclid(21600000.) as u32;
        crate::edit::Background::Linear { angle, stops }
    };
    fill.design().unwrap_or_default()
}
fn paint(color: &str) -> Result<String> {
    if let Some(gradient) = crate::edit::Background::of_design(color) {
        return gradient.gradient_xml().context("invalid gradient");
    }
    let hex = color.trim_start_matches('#');
    ensure!(
        hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid color"
    );
    Ok(format!(
        r#"<a:solidFill><a:srgbClr val="{hex}"/></a:solidFill>"#
    ))
}
fn transform([x, y, w, h]: [f32; 4]) -> Result<String> {
    ensure!(
        [x, y, w, h].iter().all(|v| v.abs() <= 100000.) && w >= 1. && h >= 1.,
        "invalid bounds"
    );
    let [x, y, w, h] = [x, y, w, h].map(px_to_emu);
    Ok(format!(
        r#"<a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm>"#
    ))
}
fn place(patch: &mut Patch, n: N, rect: [f32; 4]) -> Result<()> {
    if frames::composed(n) {
        return frames::place(patch, n, rect);
    }
    let sp = n.child("spPr");
    ensure!(sp.is_element(), "missing properties");
    let xf = sp.child("xfrm");
    if xf.child("off").is_element() && xf.child("ext").is_element() {
        transform(rect)?;
        for (node, key, value) in [
            (xf.child("off"), "x", rect[0]),
            (xf.child("off"), "y", rect[1]),
            (xf.child("ext"), "cx", rect[2]),
            (xf.child("ext"), "cy", rect[3]),
        ] {
            patch.attr(node, key, Some(&px_to_emu(value).to_string()));
        }
    } else if xf.is_element() {
        patch.replace(xf.range(), transform(rect)?)
    } else {
        patch.insert(
            sp,
            &[
                "prstGeom",
                "custGeom",
                "solidFill",
                "noFill",
                "gradFill",
                "ln",
                "effectLst",
                "extLst",
            ],
            &transform(rect)?,
        )
    }
    Ok(())
}
fn mirror(parts: &mut Parts, path: &str, width: f32) -> Result<()> {
    let rects = list(parts)?
        .into_iter()
        .find(|d| d.path == path)
        .context("missing layout")?
        .objects;
    change(parts, path, |patch, root| {
        for (n, obj) in shapes(root.child("cSld").child("spTree")).zip(rects) {
            if !ph(n).is_element() {
                continue;
            }
            let [x, y, w, h] = obj.bounds;
            if w > 0. && h > 0. {
                place(patch, n, [width - x - w, y, w, h])?
            }
            let body = n.child("txBody");
            if !body.is_element() {
                patch.insert(n,&["extLst"],r#"<p:txBody><a:bodyPr/><a:lstStyle><a:lvl1pPr rtl="1" algn="r"/></a:lstStyle><a:p><a:pPr rtl="1" algn="r"/></a:p></p:txBody>"#);
                continue;
            }
            let list = body.child("lstStyle");
            if !list.is_element() {
                patch.insert(
                    body,
                    &["p"],
                    r#"<a:lstStyle><a:lvl1pPr rtl="1" algn="r"/></a:lstStyle>"#,
                )
            } else if !list.child("lvl1pPr").is_element() {
                patch.insert(
                    list,
                    &[
                        "lvl2pPr", "lvl3pPr", "lvl4pPr", "lvl5pPr", "lvl6pPr", "lvl7pPr",
                        "lvl8pPr", "lvl9pPr", "extLst",
                    ],
                    r#"<a:lvl1pPr rtl="1" algn="r"/>"#,
                )
            }
            for p in body.descendants().filter(|v| v.is_element()) {
                if p.tag() == "p" && !p.child("pPr").is_element() {
                    patch.insert(
                        p,
                        &["r", "fld", "br", "endParaRPr"],
                        r#"<a:pPr rtl="1" algn="r"/>"#,
                    )
                }
                if p.tag().ends_with("pPr") {
                    let align = match p.a("algn") {
                        "r" => "l",
                        "ctr" => "ctr",
                        "just" => "just",
                        _ => "r",
                    };
                    patch.attr(p, "rtl", Some("1"));
                    patch.attr(p, "algn", Some(align));
                }
            }
        }
        Ok(())
    })
}
fn put(parts: &mut Parts, path: &str, obj: DesignObject, logo: Option<String>) -> Result<()> {
    change(parts, path, |patch, root| {
        let tree = root.child("cSld").child("spTree");
        ensure!(tree.is_element(), "missing shapes");
        let name = escape(&obj.name);
        let xf = transform(obj.bounds)?;
        let id = tree
            .descendants()
            .filter(|n| n.tag() == "cNvPr")
            .filter_map(|n| n.a("id").parse::<u32>().ok())
            .max()
            .unwrap_or(1)
            .checked_add(1)
            .context("shape limit")?;
        if let Some(rid) = logo {
            patch.insert(tree,&["extLst"],&format!(r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="{name}"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{xf}<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr></p:pic>"#));
            return Ok(());
        }
        // A group or a frame keeps the looks of what is in it.
        if obj.id != 0
            && let Some(n) = shapes(tree).find(|n| number(*n) == obj.id && frames::composed(*n))
        {
            for form in forms(n) {
                place(patch, form, obj.bounds)?;
                patch.attr(props(form).child("cNvPr"), "name", Some(&obj.name));
            }
            return Ok(());
        }
        let fill = paint(&obj.color)?;
        ensure!((1..=400).contains(&obj.points), "font size");
        let sz = obj.points * 100;
        let (rtl, align) = if obj.rtl { (1, "r") } else { (0, "l") };
        let level = format!(
            r#"<a:lvl1pPr rtl="{rtl}" algn="{align}"><a:defRPr sz="{sz}">{fill}</a:defRPr></a:lvl1pPr>"#
        );
        if obj.id != 0 {
            let n = shapes(tree)
                .find(|s| number(*s) == obj.id)
                .context("missing object")?;
            place(patch, n, obj.bounds)?;
            patch.attr(props(n).child("cNvPr"), "name", Some(&obj.name));
            if ph(n).is_element() {
                let body = n.child("txBody");
                let list = body.child("lstStyle");
                let first = list.child("lvl1pPr");
                if first.is_element() {
                    patch.replace(first.range(), level)
                } else if list.is_element() {
                    patch.insert(
                        list,
                        &[
                            "lvl2pPr", "lvl3pPr", "lvl4pPr", "lvl5pPr", "lvl6pPr", "lvl7pPr",
                            "lvl8pPr", "lvl9pPr", "extLst",
                        ],
                        &level,
                    )
                } else if body.is_element() {
                    patch.insert(body, &["p"], &format!("<a:lstStyle>{level}</a:lstStyle>"))
                } else {
                    patch.insert(
                        n,
                        &["extLst"],
                        &format!(
                            "<p:txBody><a:bodyPr/><a:lstStyle>{level}</a:lstStyle><a:p/></p:txBody>"
                        ),
                    )
                }
            } else if n.tag() == "sp" {
                let sp = n.child("spPr");
                if let Some(old) = sp.children().find(|c| c.tag().ends_with("Fill")) {
                    patch.replace(old.range(), fill)
                } else {
                    patch.insert(
                        sp,
                        &["ln", "effectLst", "effectDag", "scene3d", "sp3d", "extLst"],
                        &fill,
                    )
                }
            }
            return Ok(());
        }
        let kind = obj.kind.as_str();
        let graphic = DRAWN.contains(&kind);
        ensure!(
            graphic
                || matches!(
                    kind,
                    "title"
                        | "body"
                        | "obj"
                        | "subTitle"
                        | "pic"
                        | "ftr"
                        | "dt"
                        | "sldNum"
                        | "two"
                        | "comparison"
                ),
            "invalid placeholder"
        );
        let pair = matches!(kind, "two" | "comparison");
        let mut xml = String::new();
        let mut idx = tree
            .descendants()
            .filter(|n| n.tag() == "ph")
            .filter_map(|n| n.a("idx").parse::<u32>().ok())
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .context("index limit")?;
        let count = if kind == "comparison" {
            4
        } else if pair {
            2
        } else {
            1
        };
        ensure!(
            idx <= u32::MAX - count && id <= u32::MAX - count,
            "index limit"
        );
        for i in 0..count {
            let heading = i >= 2;
            let typ = if heading {
                "body"
            } else if pair {
                "obj"
            } else {
                kind
            };
            let xf = if pair {
                let [x, y, w, h] = obj.bounds;
                let top = if count == 4 { h * 0.2 } else { 0. };
                transform([
                    x + (i % 2) as f32 * w * 0.52,
                    if heading { y } else { y + top },
                    w * 0.48,
                    if heading { top } else { h - top },
                ])?
            } else {
                xf.clone()
            };
            let (placeholder, geom, text) = if graphic {
                (
                    String::new(),
                    format!(r#"<a:prstGeom prst="{kind}"><a:avLst/></a:prstGeom>{fill}"#),
                    String::new(),
                )
            } else {
                let attr = if typ == "title" && !shapes(tree).any(|n| ph(n).a("type") == "title") {
                    String::new()
                } else {
                    format!(r#" idx="{idx}""#)
                };
                idx += 1;
                (
                    format!(r#"<p:ph type="{typ}"{attr}/>"#),
                    String::new(),
                    format!(
                        r#"<p:txBody><a:bodyPr/><a:lstStyle>{level}</a:lstStyle><a:p><a:r><a:t>{name}</a:t></a:r></a:p></p:txBody>"#
                    ),
                )
            };
            let sid = id + i;
            write!(
                xml,
                r#"<p:sp><p:nvSpPr><p:cNvPr id="{sid}" name="{name}"/><p:cNvSpPr/><p:nvPr>{placeholder}</p:nvPr></p:nvSpPr><p:spPr>{xf}{geom}</p:spPr>{text}</p:sp>"#
            )?;
        }
        patch.insert(tree, &["extLst"], &xml);
        Ok(())
    })
}

pub(crate) fn inherit_background(parts: &mut Parts, page: &str) -> Result<()> {
    change(parts, page, |p, r| {
        let bg = r.child("cSld").child("bg");
        if bg.is_element() {
            p.remove(bg)
        }
        Ok(())
    })
}

pub(crate) fn slides(parts: &Parts) -> Result<Vec<String>> {
    let rels = relations(parts, PRESENTATION)?;
    let doc = parse(parts, PRESENTATION)?;
    doc.root_element()
        .child("sldIdLst")
        .children()
        .filter(|n| n.tag() == "sldId")
        .map(|n| {
            let rid = n.attribute((NS_R, "id")).context("missing slide id")?;
            rels.iter()
                .find(|r| r.id == rid)
                .and_then(|r| r.part.clone())
                .context("missing slide")
        })
        .collect()
}
pub(crate) fn apply(parts: &mut Parts, path: &str, edit: DesignEdit, width: f32) -> Result<String> {
    let design = list(parts)?
        .into_iter()
        .find(|d| d.path == path)
        .context("unknown design")?;
    let master = if design.master {
        path.to_owned()
    } else {
        super::super::lead(parts, path, "slideMaster").context("missing master")?
    };
    let parent = if design.master { PRESENTATION } else { &master };
    let before = reach(parts);
    let mut types = Types::read(parts)?;
    let mut selected = path.to_owned();
    match edit {
        DesignEdit::Rename(name) => change(parts, path, |p, r| {
            p.attr(r.child("cSld"), "name", Some(&name));
            Ok(())
        })?,
        DesignEdit::AddMaster(name) => {
            selected = add(parts, &mut types, PRESENTATION, None, &name)?
        }
        DesignEdit::AddLayout(name) => selected = add(parts, &mut types, &master, None, &name)?,
        DesignEdit::Duplicate(name) => {
            selected = add(parts, &mut types, parent, Some(path), &name)?
        }
        DesignEdit::Mirror(name) => {
            ensure!(!design.master, "select a layout");
            selected = add(parts, &mut types, parent, Some(path), &name)?;
            mirror(parts, &selected, width)?;
        }
        DesignEdit::Delete => {
            for slide in slides(parts)? {
                if let Some(layout) = super::super::lead(parts, &slide, "slideLayout") {
                    ensure!(
                        layout != path
                            && super::super::lead(parts, &layout, "slideMaster").as_deref()
                                != Some(path),
                        "design in use"
                    );
                }
            }
            selected = targets(
                parts,
                parent,
                if design.master {
                    "slideMaster"
                } else {
                    "slideLayout"
                },
            )?
            .into_iter()
            .find(|s| s != path)
            .context("last design")?;
            remove(parts, &mut types, parent, path)?;
        }
        DesignEdit::Background(color) => {
            let fill = paint(&color)?;
            change(parts, path, |patch, root| {
                let c = root.child("cSld");
                let bg = c.child("bg");
                let xml = format!("<p:bg><p:bgPr>{fill}</p:bgPr></p:bg>");
                if bg.is_element() {
                    patch.replace(bg.range(), xml)
                } else {
                    patch.insert(c, &["spTree"], &xml)
                }
                Ok(())
            })?;
        }
        DesignEdit::Put(obj) => put(parts, path, obj, None)?,
        DesignEdit::Logo(obj, data) => {
            let picture = crate::edit::Picture::read(&data)?;
            let file = fresh(parts, "media/logo", picture.format.extension())?;
            types.set(&file, picture.format.media_type());
            parts.insert(file.clone(), picture.bytes);
            let rid = attach(parts, path, "image", &file)?;
            put(parts, path, obj, Some(rid))?;
        }
        DesignEdit::Remove(id) => frames::drop_object(parts, path, id)?,
        DesignEdit::Apply(index) => {
            ensure!(!design.master, "choose a layout");
            let pages = slides(parts)?;
            let page = pages.get(index).context("missing slide")?;
            let mut rels = relations(parts, page)?;
            let rel = rels
                .iter_mut()
                .find(|r| role(&r.kind) == "slideLayout")
                .context("missing layout")?;
            rel.part = Some(path.into());
            save_rels(parts, page, &rels);
        }
    }
    let after = reach(parts);
    for gone in before.difference(&after) {
        parts.remove(gone);
        parts.remove(&rels_path(gone));
        types.parts.remove(gone);
    }
    parts.insert(TYPES.into(), types.xml().into_bytes().into());
    Ok(selected)
}

pub(crate) fn image<'a>(parts: &'a Parts, path: &str, rid: &str) -> Result<Option<&'a Arc<[u8]>>> {
    Ok(relations(parts, path)?
        .into_iter()
        .find(|r| r.id == rid && role(&r.kind) == "image")
        .and_then(|r| r.part)
        .and_then(|p| parts.get(&p)))
}

/// The namespace of what this app adds to the designs of an OpenDocument file.
const NS_DESIGN: &str = "urn:shara2e7:design:1";

/// What an element of such a file says in this namespace, or nothing.
fn own<'a>(n: N<'a>, name: &str) -> &'a str {
    n.attribute((NS_DESIGN, name)).unwrap_or("")
}

/// The names that objects have for the colours of the theme, each with the one that it is
/// on a master of this app.
const COLOR_MAP: [(&str, &str); 12] = [
    ("bg1", "lt1"),
    ("tx1", "dk1"),
    ("bg2", "lt2"),
    ("tx2", "dk2"),
    ("accent1", "accent1"),
    ("accent2", "accent2"),
    ("accent3", "accent3"),
    ("accent4", "accent4"),
    ("accent5", "accent5"),
    ("accent6", "accent6"),
    ("hlink", "hlink"),
    ("folHlink", "folHlink"),
];

fn is_theme_color(name: &str) -> bool {
    COLOR_MAP.iter().any(|(_, color)| *color == name)
}

/// The colours of the theme that a master has for the names in [`COLOR_MAP`], in that order.
pub(crate) fn color_map(parts: &Parts, master: &str) -> Result<String> {
    let doc = parse(parts, master)?;
    let map = doc.root_element().child("clrMap");
    let colors = COLOR_MAP.map(|(name, usual)| {
        let color = map.a(name);
        if is_theme_color(color) { color } else { usual }
    });
    Ok(colors.join(" "))
}

/// The same for a layout that does not use the colours like its master. None if it does.
pub(crate) fn layout_color_map(parts: &Parts, layout: &str) -> Result<Option<String>> {
    let doc = parse(parts, layout)?;
    let map = doc
        .root_element()
        .child("clrMapOvr")
        .child("overrideClrMapping");
    if !map.is_element() {
        return Ok(None);
    }
    let master = super::super::lead(parts, layout, "slideMaster").context("missing master")?;
    let usual = color_map(parts, &master)?;
    let colors: Vec<_> = COLOR_MAP
        .iter()
        .zip(usual.split(' '))
        .map(|((name, _), usual)| {
            let color = map.a(name);
            if is_theme_color(color) { color } else { usual }
        })
        .collect();
    Ok(Some(colors.join(" ")))
}

/// What [`color_map`] or [`layout_color_map`] found, one by one.
fn mapped_colors(map: &str) -> Result<Vec<&str>> {
    let colors: Vec<_> = map.split(' ').collect();
    ensure!(
        colors.len() == COLOR_MAP.len() && colors.iter().all(|color| is_theme_color(color)),
        "damaged color map"
    );
    Ok(colors)
}

/// Give a layout what [`layout_color_map`] found.
fn set_layout_color_map(parts: &mut Parts, layout: &str, map: &str) -> Result<()> {
    let mut colors = String::new();
    for ((name, _), color) in COLOR_MAP.iter().zip(mapped_colors(map)?) {
        write!(colors, r#" {name}="{color}""#)?;
    }
    let xml = format!("<p:clrMapOvr><a:overrideClrMapping{colors}/></p:clrMapOvr>");
    change(parts, layout, |patch, root| {
        let old = root.child("clrMapOvr");
        if old.is_element() {
            patch.replace(old.range(), xml);
        } else {
            patch.insert(root, &["transition", "timing", "hf", "extLst"], &xml);
        }
        Ok(())
    })
}

/// Give a master what [`color_map`] found.
fn set_color_map(parts: &mut Parts, master: &str, map: &str) -> Result<()> {
    let colors = mapped_colors(map)?;
    change(parts, master, |patch, root| {
        let map = root.child("clrMap");
        ensure!(map.is_element(), "missing color map");
        for ((name, _), color) in COLOR_MAP.iter().zip(&colors) {
            patch.attr(map, name, Some(color));
        }
        Ok(())
    })
}

/// Whether an OpenDocument file has the designs of this app.
pub(crate) fn saved(odp: &Parts) -> bool {
    odp.get("styles.xml")
        .and_then(|styles| std::str::from_utf8(styles).ok())
        .is_some_and(|styles| styles.contains(NS_DESIGN))
}

/// Put the designs of an OpenDocument file into a presentation. It is an error if one of
/// them, or an object of one, is not whole: the slides then show what the file has drawn.
pub(crate) fn restore(parts: &mut Parts, odp: &Parts) -> Result<()> {
    let mut left = frames::Allowance::beside(parts);
    let doc = parse(odp, "styles.xml")?;
    let mut types = Types::read(parts)?;
    let mut parents = HashMap::new();
    let mut layouts = HashMap::new();
    // The whole objects of each master, by the names they have on the first of its layouts,
    // and whether that says what the colours are.
    let mut whole: HashMap<&str, (BTreeMap<&str, usize>, bool)> = HashMap::new();
    let mut themes = frames::Themes::new();
    let initial = targets(parts, PRESENTATION, "slideMaster")?
        .into_iter()
        .next()
        .context("missing default")?;
    let mut count = 0;
    for page in doc
        .descendants()
        .filter(|n| n.tag() == "master-page" && n.attribute((NS_DESIGN, "group")).is_some())
    {
        ensure!(layouts.len() < 512, "layout limit");
        let group = own(page, "group");
        let first = !parents.contains_key(group);
        let master = if first {
            let path = add(parts, &mut types, PRESENTATION, None, own(page, "parent"))?;
            parents.insert(group, path.clone());
            path
        } else {
            parents[group].clone()
        };
        let layout = if first {
            let path = targets(parts, &master, "slideLayout")?
                .into_iter()
                .next()
                .context("missing layout")?;
            change(parts, &path, |p, r| {
                p.attr(r.child("cSld"), "name", Some(page.a("display-name")));
                Ok(())
            })?;
            path
        } else {
            add(parts, &mut types, &master, None, page.a("display-name"))?
        };
        for (path, key) in [(&master, "paper"), (&layout, "back")] {
            if !own(page, key).is_empty() {
                let fill = paint(own(page, key))?;
                change(parts, path, |p, r| {
                    let c = r.child("cSld");
                    if !c.child("bg").is_element() {
                        p.insert(
                            c,
                            &["spTree"],
                            &format!("<p:bg><p:bgPr>{fill}</p:bgPr></p:bg>"),
                        )
                    }
                    Ok(())
                })?;
            }
        }
        let theme = |n: N| n.has_tag_name((NS_DESIGN, "design-theme"));
        // A file of an earlier version has no theme, and no object that has colours of one.
        let promised = if first {
            own(page, "themed") == "1" || page.children().any(theme)
        } else {
            whole[group].1
        };
        match page.attribute((NS_DESIGN, "map")) {
            None => ensure!(!promised, "missing color map"),
            Some("master") => {}
            Some(map) => set_layout_color_map(parts, &layout, map)?,
        }
        let mut names: BTreeMap<&str, usize> = BTreeMap::new();
        // The others have the theme of the first one.
        let mut dressed = promised && !first;
        let mut themed = promised;
        for node in page.children().filter(|n| n.is_element()) {
            // Without this object the design would not look the same.
            ensure!(
                own(node, "drawn") != "only",
                "a design object is only drawn"
            );
            if theme(node) {
                ensure!(first && !dressed, "damaged design theme");
                dressed = true;
                set_color_map(parts, &master, own(node, "map"))?;
                if own(node, "theme") != "none" {
                    let bytes = odp.get(node.a("href")).context("missing design theme")?;
                    let to = (master.as_str(), &mut themes);
                    frames::dress(parts, &mut types, to, bytes, &mut left)?;
                }
                continue;
            }
            let source = |n: N| n.has_tag_name((NS_DESIGN, "design-source"));
            // The object itself comes right after this drawing of it.
            if node.tag() == "g" && node.next_sibling_element().is_some_and(source) {
                continue;
            }
            themed |= source(node);
            let owner = own(node, "owner");
            if owner == "master" && source(node) {
                let name = own(node, if first { "key" } else { "of" });
                ensure!(!name.is_empty(), "damaged design object");
                *names.entry(name).or_default() += 1;
            }
            let path = match owner {
                "master" if !first => continue,
                "master" => &master,
                "layout" => &layout,
                _ => anyhow::bail!("damaged design object"),
            };
            count += 1;
            ensure!(count <= 4096, "design object limit");
            if source(node) {
                let bytes = odp.get(node.a("href")).context("missing design object")?;
                frames::graft(parts, &mut types, path, bytes, &mut left)?;
                continue;
            }
            let kind = own(node, "kind");
            let obj = DesignObject {
                id: 0,
                kind: kind.into(),
                name: node.a("name").into(),
                bounds: ["x", "y", "width", "height"].map(|k| crate::odp::dim(node.a(k))),
                color: if own(node, "rgb").is_empty() {
                    "1C2026"
                } else {
                    own(node, "rgb")
                }
                .into(),
                points: own(node, "points").parse()?,
                rtl: own(node, "rtl") == "true",
            };
            let logo = if kind == "logo" {
                let bytes = odp
                    .get(node.child("image").a("href"))
                    .context("missing logo")?;
                let format = crate::edit::ImageFormat::of(bytes).context("invalid logo")?;
                let target = fresh(parts, "media/logo", format.extension())?;
                parts.insert(target.clone(), bytes.clone());
                types.set(&target, format.media_type());
                Some(attach(parts, path, "image", &target)?)
            } else {
                None
            };
            put(parts, path, obj, logo)?;
        }
        ensure!(dressed || !themed, "missing design theme");
        // The others only name what the first one has. Any other name would hide the drawing
        // of an object that is nowhere else.
        if first {
            whole.insert(group, (names, promised));
        } else {
            ensure!(whole[group].0 == names, "damaged design object");
        }
        layouts.insert(page.a("name"), layout);
    }
    ensure!(!layouts.is_empty(), "missing layouts");
    let content = parse(odp, "content.xml")?;
    let pages = content
        .root_element()
        .child("body")
        .child("presentation")
        .children()
        .filter(|n| n.tag() == "page");
    for (slide, page) in slides(parts)?.iter().zip(pages) {
        let layout = layouts
            .get(page.a("master-page-name"))
            .context("unknown layout")?;
        let mut rels = relations(parts, slide)?;
        rels.iter_mut()
            .find(|r| role(&r.kind) == "slideLayout")
            .context("missing link")?
            .part = Some(layout.clone());
        save_rels(parts, slide, &rels);
    }
    let spare = super::super::lead(parts, &initial, "theme");
    remove(parts, &mut types, PRESENTATION, &initial)?;
    if let Some(spare) = spare.filter(|theme| !reach(parts).contains(theme)) {
        parts.remove(&spare);
        parts.remove(&rels_path(&spare));
        types.parts.remove(&spare);
    }
    parts.insert(TYPES.into(), types.xml().into_bytes().into());
    Ok(())
}
