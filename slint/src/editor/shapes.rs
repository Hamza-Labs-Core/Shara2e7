// SPDX-License-Identifier: MPL-2.0
//! The ready shapes: to insert one, to give a shape another form, and to pull
//! the handles that change its form.
use super::*;
use crate::{PulledShape, ReadyRow, ReadyShape, ReadyShapes, ShapeHandle};
use shara2e7_core::{
    edit::{Ready, families},
    usvg::tiny_skia_path::PathSegment,
};
use slint::{Model, ModelRc, VecModel};
use std::fmt::Write as _;

/// How many shapes are beside each other.
const COLUMNS: usize = 8;
/// The side of the pictures of the shapes.
const SIDE: f32 = 28.;

thread_local! {
    /// The shapes that were taken last, the last one first.
    static RECENT: RefCell<Vec<&'static str>> = const { RefCell::new(vec![]) };
    /// The pictures of the shapes in the order of the families.
    static PICTURES: Vec<Vec<SharedString>> = families()
        .iter()
        .map(|family| family.shapes.iter().map(|named| picture(named.shape)).collect())
        .collect();
}

/// The width and the height of a new shape, as parts of its larger side.
fn form(id: &str) -> (f32, f32) {
    match id {
        "leftBracket" | "rightBracket" | "leftBrace" | "rightBrace" => (0.2, 1.),
        "upArrow" | "downArrow" | "upDownArrow" | "curvedLeftArrow" | "curvedRightArrow"
        | "moon" => (0.55, 1.),
        "pentagon"
        | "hexagon"
        | "heptagon"
        | "octagon"
        | "decagon"
        | "dodecagon"
        | "plus"
        | "cube"
        | "donut"
        | "noSmoking"
        | "blockArc"
        | "arc"
        | "chord"
        | "pie"
        | "pieWedge"
        | "teardrop"
        | "smileyFace"
        | "heart"
        | "lightningBolt"
        | "sun"
        | "funnel"
        | "gear6"
        | "gear9"
        | "foldedCorner"
        | "corner"
        | "halfFrame"
        | "diagStripe"
        | "quadArrow"
        | "leftRightUpArrow"
        | "bentArrow"
        | "uturnArrow"
        | "leftUpArrow"
        | "bentUpArrow"
        | "circularArrow"
        | "leftCircularArrow"
        | "leftRightCircularArrow"
        | "quadArrowCallout"
        | "verticalScroll"
        | "chartPlus"
        | "chartStar"
        | "chartX"
        | "flowChartConnector"
        | "flowChartOffpageConnector"
        | "flowChartSummingJunction"
        | "flowChartOr"
        | "flowChartCollate"
        | "flowChartSort"
        | "flowChartExtract"
        | "flowChartMerge"
        | "flowChartMagneticTape" => (1., 1.),
        _ if id.starts_with("star") || id.starts_with("math") || id.starts_with("actionButton") => {
            (1., 1.)
        }
        _ => (1., 0.5625),
    }
}

/// Only its line is seen.
fn is_open(id: &str) -> bool {
    matches!(
        id,
        "leftBracket"
            | "rightBracket"
            | "leftBrace"
            | "rightBrace"
            | "bracketPair"
            | "bracePair"
            | "arc"
    )
}

fn draw(paths: &[shara2e7_core::Path]) -> String {
    let mut out = String::new();
    for segment in paths.iter().flat_map(|path| path.segments()) {
        let _ = match segment {
            PathSegment::MoveTo(p) => write!(out, "M{:.2} {:.2}", p.x, p.y),
            PathSegment::LineTo(p) => write!(out, "L{:.2} {:.2}", p.x, p.y),
            PathSegment::QuadTo(a, p) => {
                write!(out, "Q{:.2} {:.2} {:.2} {:.2}", a.x, a.y, p.x, p.y)
            }
            PathSegment::CubicTo(a, b, p) => write!(
                out,
                "C{:.2} {:.2} {:.2} {:.2} {:.2} {:.2}",
                a.x, a.y, b.x, b.y, p.x, p.y
            ),
            PathSegment::Close => write!(out, "Z"),
        };
    }
    out
}

fn picture(shape: Ready) -> SharedString {
    let (w, h) = form(shape.id());
    let most = SIDE - 4.;
    let (w, h) = (w * most, h * most);
    // A callout points to something outside of its box.
    let callout = shape.id().contains("allout") && !shape.id().contains("Arrow");
    let (w, h) = if callout { (w * 0.8, h * 0.8) } else { (w, h) };
    let b = Box2::new((SIDE - w) / 2., (SIDE - h) / 2., w, h);
    let layers = shape.outline(b).unwrap_or_default();
    let lines = layers.into_iter().filter(|layer| layer.stroke.is_some());
    draw(&lines.map(|layer| layer.path).collect::<Vec<_>>()).into()
}

/// The letters that count while something is looked for.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\u{64b}'..='\u{652}' | '\u{640}'))
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'أ' | 'إ' | 'آ' => 'ا',
            'ى' => 'ي',
            'ة' => 'ه',
            c => c,
        })
        .collect()
}

fn rows(text: &str, rtl: bool) -> Vec<ReadyRow> {
    let words = plain(text);
    let words: Vec<_> = words.split_whitespace().collect();
    let has = |ar: &str, en: &str| {
        let (ar, en) = (plain(ar), plain(en));
        words.iter().all(|w| ar.contains(w)) || words.iter().all(|w| en.contains(w))
    };
    let mut out = vec![];
    let mut add = |title: &str, shapes: Vec<ReadyShape>| {
        for (i, shapes) in shapes.chunks(COLUMNS).enumerate() {
            out.push(ReadyRow {
                title: if i == 0 { title.into() } else { "".into() },
                shapes: ModelRc::new(VecModel::from(shapes.to_vec())),
            });
        }
    };
    PICTURES.with(|pictures| {
        let all = || families().iter().zip(pictures);
        let shown = |named: &shara2e7_core::edit::Named, lines: &SharedString| ReadyShape {
            id: named.shape.id().into(),
            name: if rtl { named.ar } else { named.en }.into(),
            lines: lines.clone(),
        };
        if words.is_empty() {
            let find = |id: &&str| {
                let mut shapes = all().flat_map(|(f, lines)| f.shapes.iter().zip(lines));
                let found = shapes.find(|(named, _)| named.shape.id() == *id);
                found.map(|(named, lines)| shown(named, lines))
            };
            let recent = RECENT.with_borrow(|ids| ids.iter().filter_map(find).collect());
            let title = if rtl {
                "آخر ما استُخدم"
            } else {
                "Recently used"
            };
            add(title, recent);
        }
        for (family, lines) in all() {
            let whole = has(family.ar, family.en);
            let shapes = family.shapes.iter().zip(lines);
            let shapes = shapes.filter(|(named, _)| whole || has(named.ar, named.en));
            let shapes = shapes.map(|(named, lines)| shown(named, lines)).collect();
            add(if rtl { family.ar } else { family.en }, shapes);
        }
    });
    out
}

fn remember(shape: Ready) {
    RECENT.with_borrow_mut(|recent| {
        recent.retain(|id| *id != shape.id());
        recent.insert(0, shape.id());
        recent.truncate(COLUMNS);
    });
}

impl State {
    pub(super) fn describe_form(&self, s: &mut Selection) {
        let mut chosen = self.current().elements.iter();
        s.reshapable = chosen.any(|el| self.chosen.contains(&el.id) && el.can_change_shape());
        if let Ok(el) = self.element() {
            s.handles = el.handles().len() as i32;
            if let ElementKind::Shape { shape, .. } = &el.kind {
                s.form = shape.ready().map_or("", |shape| shape.id()).into();
            }
        }
    }

    pub(super) fn sync_handles(&self, ui: &EditorWindow) {
        let handles = self.element().map(SlideElement::handles);
        let handles = handles.unwrap_or_default().into_iter();
        let handles: Vec<_> = handles.map(|(x, y)| ShapeHandle { x, y }).collect();
        let shapes = ui.global::<ReadyShapes>();
        shapes.set_mode(SharedString::default());
        if !shapes.get_handles().iter().eq(handles.iter().cloned()) {
            shapes.set_handles(ModelRc::new(VecModel::from(handles)));
        }
    }

    fn insert_shape(&mut self, shape: Ready, rtl: bool) -> Result<()> {
        let id = shape.id();
        let long = self.deck.width() * 0.25;
        let (w, h) = form(id);
        // The others are a little higher than a wide one.
        let long = if w == 1. && h < 1. { long } else { long * 0.75 };
        let line = [38, 134, 235, 255];
        let kind = ElementKind::Shape {
            shape: match id {
                "rect" => ShapeKind::Rect,
                "roundRect" => ShapeKind::RoundRect,
                "ellipse" => ShapeKind::Ellipse,
                "diamond" => ShapeKind::Diamond,
                "rightArrow" => ShapeKind::Arrow,
                _ => ShapeKind::Ready(shape),
            },
            fill: (!is_open(id)).then_some([231, 240, 253, 255]),
            stroke: Some((line, 2.)),
            paragraphs: vec![TextParagraph::plain("", 22., rtl)],
        };
        self.place_new(w * long, h * long, kind)?;
        remember(shape);
        Ok(())
    }

    fn change_shape(&mut self, shape: Ready) -> Result<()> {
        let index = self.index;
        self.deck.change_shapes(index, &self.chosen, shape)?;
        remember(shape);
        let unseen = |el: &SlideElement| {
            self.chosen.contains(&el.id)
                && matches!(
                    el.kind,
                    ElementKind::Shape {
                        fill: None,
                        stroke: None,
                        ..
                    }
                )
        };
        if shape.id() != "rect" && self.current().elements.iter().any(unseen) {
            self.hint = Some((
                "الشكل بلا تعبئة ولا حدود، فلا يظهر. اختر له لونًا.",
                "The shape has no fill and no outline, so it does not show. Choose a color for it.",
            ));
        }
        Ok(())
    }

    fn pull_yellow(&mut self, which: usize, to: (f32, f32)) -> Result<()> {
        let id = self.element()?.id;
        self.deck.pull_handle(self.index, id, which, to)
    }

    fn nudge_handle(&mut self, which: usize, dx: f32, dy: f32) -> Result<()> {
        let at = self.element()?.handles().get(which).copied();
        let (x, y) = at.context("no such handle")?;
        self.pull_yellow(which, (x + dx, y + dy))
    }

    /// The shape while a handle is pulled.
    fn pulled(&self, which: usize, to: (f32, f32)) -> Option<PulledShape> {
        let el = self.element().ok()?;
        let next = el.pulled(which, to)?;
        let lines = draw(&el.outline_of(next)).into();
        let mut el = el.clone();
        if let ElementKind::Shape { shape, .. } = &mut el.kind {
            *shape = ShapeKind::Ready(next);
        }
        let (x, y) = el.handles().get(which).copied()?;
        Some(PulledShape { lines, x, y })
    }

    /// Where a handle is shown, with the length of a pixel on the slide: it
    /// leaves room for the handles that change the size.
    fn shown(&self, at: (f32, f32), pixel: f32) -> (f32, f32) {
        let el = self.element();
        el.map_or(at, |el| el.handle_beside(at, 13. * pixel))
    }

    fn handle_at(&self, x: f32, y: f32, pixel: f32) -> Option<usize> {
        let far = |at: &(f32, f32)| {
            let at = self.shown(*at, pixel);
            (at.0 - x).hypot(at.1 - y)
        };
        let handles = self.element().ok()?.handles();
        let near = handles.iter().map(far).enumerate();
        let near = near.min_by(|a, b| a.1.total_cmp(&b.1))?;
        (near.1 <= 7. * pixel).then_some(near.0)
    }
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let shapes = ui.global::<ReadyShapes>();
    install_paths(ui, state);
    let weak = ui.as_weak();
    shapes.on_search(move |text| {
        if let Some(ui) = weak.upgrade() {
            let rows = rows(&text, ui.get_ui_rtl());
            ui.global::<ReadyShapes>()
                .set_rows(ModelRc::new(VecModel::from(rows)));
        }
    });
    // None while nothing can be changed.
    let ready = |ui: &slint::Weak<EditorWindow>| {
        ui.upgrade()
            .filter(|ui| !ui.get_update_installing() && !ui.get_read_only() && ui.invoke_flush())
    };
    let shared = state.clone();
    let weak = ui.as_weak();
    shapes.on_insert(move |id| {
        if let (Some(ui), Some(shape)) = (ready(&weak), Ready::find(&id)) {
            let rtl = ui.get_ui_rtl();
            update(&ui, &shared, true, |s| s.insert_shape(shape, rtl));
        }
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    shapes.on_change(move |id| {
        if let (Some(ui), Some(shape)) = (ready(&weak), Ready::find(&id)) {
            update(&ui, &shared, true, |s| s.change_shape(shape));
        }
    });
    let shared = state.clone();
    shapes.on_handle_at(move |x, y, pixel| {
        let state = shared.try_borrow();
        let near = state.ok().and_then(|s| s.handle_at(x, y, pixel));
        near.map_or(-1, |i| i as i32)
    });
    let shared = state.clone();
    shapes.on_shown(move |at, pixel| {
        let state = shared.try_borrow();
        let place = state.map_or((at.x, at.y), |s| s.shown((at.x, at.y), pixel));
        ShapeHandle {
            x: place.0,
            y: place.1,
        }
    });
    let shared = state.clone();
    shapes.on_pulled(move |which, x, y| {
        let state = shared.try_borrow().ok();
        let which = usize::try_from(which).ok();
        let pulled = state.zip(which);
        pulled
            .and_then(|(s, which)| s.pulled(which, (x, y)))
            .unwrap_or_default()
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    shapes.on_pull(move |which, x, y| {
        if let (Some(ui), Ok(which)) = (ready(&weak), usize::try_from(which)) {
            update(&ui, &shared, true, |s| s.pull_yellow(which, (x, y)));
        }
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    shapes.on_nudge(move |which, dx, dy| {
        if let (Some(ui), Ok(which)) = (ready(&weak), usize::try_from(which)) {
            update(&ui, &shared, true, |s| s.nudge_handle(which, dx, dy));
        }
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    shapes.on_step(move |which, more| {
        if let (Some(ui), Ok(which)) = (ready(&weak), usize::try_from(which)) {
            let by = if more { 8. } else { -8. };
            update(&ui, &shared, true, |s| {
                let before = s.deck.revision();
                s.nudge_handle(which, by, 0.)?;
                // It only goes up and down.
                if s.deck.revision() == before {
                    s.nudge_handle(which, 0., -by)?;
                }
                Ok(())
            });
        }
    });
}

#[test]
fn shapes_are_found_in_both_languages() {
    let found = |text: &str, rtl| -> Vec<String> {
        let rows = rows(text, rtl);
        let shapes = rows
            .iter()
            .flat_map(|row| row.shapes.iter().collect::<Vec<_>>());
        shapes.map(|shape| shape.id.to_string()).collect()
    };
    assert_eq!(found("", false).len(), 176);
    assert_eq!(found("heart", true), ["heart"]);
    assert_eq!(found(" CLOUD ", false), ["cloud"]);
    // Without its hamza, the name of the family.
    assert!(found("اسهم", false).contains(&"chevron".to_owned()));
    assert!(found("cloud heart", false).is_empty());
    for row in rows("", true) {
        assert!((1..=COLUMNS).contains(&row.shapes.row_count()));
        for shape in row.shapes.iter() {
            assert!(shape.lines.starts_with('M'), "{}", shape.id);
        }
    }
}

use shara2e7_core::edit::paths::{Merge, Outline};

#[derive(Default)]
struct Draft {
    path: Outline,
    selected: usize,
    dragging: bool,
    control: Option<usize>,
}

impl Draft {
    fn input(&mut self, mode: &str, action: &str, p: [f32; 2]) {
        if !matches!(action, "handle" | "step" | "drag" | "up") {
            self.control = None
        }
        let n = self.path.anchors().count();
        let i = self.selected;
        let at = self.path.anchors().nth(i).unwrap_or_default();
        let distance = |a: [f32; 2]| (a[0] - p[0]).hypot(a[1] - p[1]);
        match action {
            "down" if mode == "edit" => {
                self.control = self
                    .path
                    .controls(i)
                    .iter()
                    .position(|pt| pt.is_some_and(|v| distance(v) < 8.));
                if self.control.is_some() {
                    self.dragging = true;
                    return;
                }
                if let Some((j, _)) = self
                    .path
                    .anchors()
                    .enumerate()
                    .min_by(|(_, a), (_, b)| distance(*a).total_cmp(&distance(*b)))
                {
                    self.selected = j;
                    self.dragging = true;
                }
            }
            "up" => self.dragging = false,
            "drag" if mode == "edit" && self.dragging => {
                let action = match self.control {
                    Some(0) => "in",
                    Some(_) => "out",
                    None => "move",
                };
                self.path.edit(i, action, p);
            }
            "down" | "drag"
                if mode != "edit"
                    && (action == "down" || (mode == "scribble" && distance(at) > 3.)) =>
            {
                if self.path.add(p) {
                    self.selected = n;
                    if mode == "curve" && n > 0 {
                        self.path.edit(n - 1, "smooth", p);
                        self.path.edit(n, "smooth", p);
                    }
                }
            }
            "handle" => {
                self.control = match (self.control, self.path.controls(i)) {
                    (None, [Some(_), _]) => Some(0),
                    (None | Some(0), [_, Some(_)]) => Some(1),
                    _ => None,
                };
            }
            "next" if n > 0 => self.selected = (i + 1) % n,
            "prev" if n > 0 => self.selected = (i + n - 1) % n,
            "step" => {
                let (target, from) = match self
                    .control
                    .and_then(|j| self.path.controls(i)[j].map(|v| (j, v)))
                {
                    Some((0, v)) => ("in", v),
                    Some((_, v)) => ("out", v),
                    None => ("move", at),
                };
                self.path.edit(i, target, [from[0] + p[0], from[1] + p[1]]);
            }
            "insert" if n < 2 => {
                if self.path.add([at[0] + 40., at[1] + 40.]) {
                    self.selected = n
                }
            }
            _ => {
                if self.path.edit(i, action, p) {
                    match action {
                        "insert" => self.selected += 1,
                        "delete" => self.selected = i.min(n - 2),
                        _ => {}
                    }
                }
            }
        }
    }

    fn show(&self, ui: &EditorWindow) {
        let g = ui.global::<ReadyShapes>();
        let points: Vec<_> = self
            .path
            .anchors()
            .map(|[x, y]| ShapeHandle { x, y })
            .collect();
        let n = points.len();
        let mut tangents = String::new();
        let mut controls = vec![];
        if let Some(a) = points.get(self.selected) {
            for [x, y] in self.path.controls(self.selected).into_iter().flatten() {
                let _ = write!(tangents, "M{} {}L{x} {y}", a.x, a.y);
                controls.push(ShapeHandle { x, y });
            }
        }
        g.set_controls(ModelRc::new(VecModel::from(controls)));
        g.set_tangents(tangents.into());
        let title = if ui.get_ui_rtl() {
            "النقطة"
        } else {
            "Point"
        };
        let message = if let Some(p) = points.get(self.selected) {
            format!(
                "{title} {} / {n} · {:.1}, {:.1}",
                self.selected + 1,
                p.x,
                p.y
            )
        } else if ui.get_ui_rtl() {
            "انقر على الشريحة لإضافة نقطة".into()
        } else {
            "Click the slide to add a point".into()
        };
        let message = if let Some(j) = self.control
            && let Some([x, y]) = self.path.controls(self.selected)[j]
        {
            let name = if ui.get_ui_rtl() {
                "مقبض"
            } else {
                "Handle"
            };
            format!("{name} {} · {x:.1}, {y:.1}", j + 1)
        } else {
            message
        };
        g.set_message(message.into());
        g.set_draft(self.path.svg(1.).into());
        g.set_point(self.selected as i32);
        g.set_points(ModelRc::new(VecModel::from(points)));
    }
}

fn install_paths(ui: &EditorWindow, state: &SharedState) {
    let weak = ui.as_weak();
    let shared = state.clone();
    let draft = RefCell::new(Draft::default());
    ui.global::<ReadyShapes>()
        .on_path_action(move |action, x, y| {
            let Some(ui) = weak.upgrade() else { return };
            let g = ui.global::<ReadyShapes>();
            let action = action.as_str();
            let mode = g.get_mode();
            if action == "cancel" {
                g.set_mode(SharedString::default());
                return;
            }
            if ui.get_read_only() || ui.get_update_installing() {
                return;
            }
            let mut d = draft.borrow_mut();
            if matches!(action, "curve" | "polygon" | "scribble" | "edit") {
                if !ui.invoke_flush() {
                    return;
                }
                *d = Draft::default();
                if action == "edit" {
                    let s = shared.borrow();
                    let Ok(path) = s.element().and_then(SlideElement::points) else {
                        ui.set_error(
                            if ui.get_ui_rtl() {
                                "اختر شكلاً واحداً"
                            } else {
                                "Select one shape"
                            }
                            .into(),
                        );
                        return;
                    };
                    d.path = path;
                }
                g.set_mode(action.into());
                d.show(&ui);
                return;
            }
            let op = match action {
                "union" => Some(Merge::Union),
                "xor" => Some(Merge::Xor),
                "fragment" => Some(Merge::Fragment),
                "intersect" => Some(Merge::Intersect),
                "subtract" => Some(Merge::Subtract),
                _ => None,
            };
            if let Some(op) = op {
                if ui.invoke_flush() {
                    update(&ui, &shared, true, |s| {
                        let ids = s.deck.merge_paths(s.index, &s.chosen, op)?;
                        s.choose(ids);
                        s.hint = Some(("تم دمج الأشكال", "Shape operation complete"));
                        Ok(())
                    });
                }
                return;
            }
            if mode.is_empty() {
                return;
            }
            if action == "done" {
                let ok = update(&ui, &shared, true, |s| {
                    if mode == "edit" {
                        let id = s.element()?.id;
                        s.deck.set_points(s.index, id, d.path.clone())?
                    } else {
                        let id = s.deck.draw_path(s.index, d.path.clone(), ui.get_ui_rtl())?;
                        s.choose(vec![id])
                    }
                    s.hint = Some(("تم حفظ المسار", "Path saved"));
                    Ok(())
                });
                if !ok {
                    g.set_mode(mode)
                }
                return;
            }
            d.input(mode.as_str(), action, [x, y]);
            d.show(&ui);
        });
}
