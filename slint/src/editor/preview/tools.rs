// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{ShowTile, ShowView};
use shara2e7_core::edit::InkStroke;
use slint::{ModelRc, SharedPixelBuffer, VecModel, platform::Key};
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

type Point = (f32, f32);

#[derive(Clone)]
struct Mark {
    shape: bool,
    marker: bool,
    points: Vec<Point>,
}

impl Mark {
    fn stroke(&self, w: f32, h: f32, pen: Option<u32>) -> InkStroke {
        let points = self.points.iter().map(|&(x, y)| (x * w, y * h)).collect();
        InkStroke::pen(points, self.marker, pen.unwrap_or(0xe62432), w)
    }
    fn outline(&self, w: f32, h: f32) -> Option<Vec<Point>> {
        let (shape, b, angle) = self.stroke(w, h, None).recognized()?;
        let (cx, cy) = b.center();
        let (s, c) = angle.to_radians().sin_cos();
        let points = match shape {
            ShapeKind::Line => vec![(-1., 0.), (1., 0.)],
            ShapeKind::Arrow => vec![
                (-1., -0.5),
                (0.45, -0.5),
                (0.45, -1.),
                (1., 0.),
                (0.45, 1.),
                (0.45, 0.5),
                (-1., 0.5),
                (-1., -0.5),
            ],
            ShapeKind::Rect => vec![(-1., -1.), (1., -1.), (1., 1.), (-1., 1.), (-1., -1.)],
            ShapeKind::Ellipse => (0..=64)
                .map(|i| (i as f32 * std::f32::consts::TAU / 64.).sin_cos())
                .collect(),
            _ => vec![(0., -1.), (-1., 1.), (1., 1.), (0., -1.)],
        };
        Some(
            points
                .into_iter()
                .map(|(x, y)| {
                    let (x, y) = (x * b.w * 0.5, y * b.h * 0.5);
                    ((cx + c * x - s * y) / w, (cy + c * y + s * x) / h)
                })
                .collect(),
        )
    }
}

#[derive(Default)]
pub(super) struct Tools {
    view: ShowView,
    grid: Option<usize>,
    digits: String,
    drag: Option<Point>,
    marks: HashMap<i32, Vec<Mark>>,
    undo: Vec<(i32, Vec<Mark>)>,
    redo: Vec<(i32, Vec<Mark>)>,
}

impl Tools {
    pub(super) fn new(rtl: bool) -> Self {
        Self {
            view: ShowView {
                rtl,
                zoom: 1.,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    pub(super) fn sync(&self, ui: &EditorWindow, win: &Audience) {
        ui.set_show_view(self.view.clone());
        win.set_show_view(self.view.clone());
    }

    pub(super) fn drawing(&self) -> bool {
        matches!(self.view.tool.as_str(), "i" | "h" | "e" | "x")
    }

    pub(super) fn browsing(&self) -> bool {
        self.grid.is_some() || self.view.blank != 0 || !self.digits.is_empty()
    }

    fn remember(&mut self, index: i32) {
        self.redo.clear();
        if self.undo.len() >= 32 {
            self.undo.remove(0);
        }
        self.undo
            .push((index, self.marks.get(&index).cloned().unwrap_or_default()));
    }

    fn raster(&self, index: i32, pen: Option<u32>, w: u32, h: u32) -> Option<Pixmap> {
        let marks = self.marks.get(&index).filter(|m| !m.is_empty())?;
        let mut pixels = Pixmap::new(w, h)?;
        let [_, r, g, b] = pen.unwrap_or(0xe62432).to_be_bytes();
        for mark in marks {
            let mut path = PathBuilder::new();
            let outline = if mark.shape {
                mark.outline(w as f32, h as f32)
            } else {
                None
            };
            let points = outline.as_deref().unwrap_or(&mark.points);
            let (x, y) = points[0];
            path.move_to(x * w as f32, y * h as f32);
            path.line_to(x * w as f32 + 0.01, y * h as f32);
            for &(x, y) in &points[1..] {
                path.line_to(x * w as f32, y * h as f32);
            }
            let mut paint = Paint::default();
            if mark.marker {
                paint.set_color_rgba8(255, 218, 0, 110);
            } else {
                paint.set_color_rgba8(r, g, b, 255);
            }
            let stroke = Stroke {
                width: w as f32 * if mark.marker { 0.022 } else { 0.0035 },
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Default::default()
            };
            pixels.stroke_path(
                &path.finish()?,
                &paint,
                &stroke,
                Transform::identity(),
                None,
            );
        }
        Some(pixels)
    }

    fn redraw(&mut self, index: i32, pen: Option<u32>, ui: &EditorWindow) {
        let size = ui.get_frame().size();
        let w = (size.width / 2).max(1);
        let h = (size.height / 2).max(1);
        self.view.ink = self
            .raster(index, pen, w, h)
            .map(|p| {
                Image::from_rgba8_premultiplied(SharedPixelBuffer::clone_from_slice(p.data(), w, h))
            })
            .unwrap_or_default();
    }

    pub(super) fn save(&self, deck: &mut DeckSession, pen: Option<u32>) -> Result<()> {
        if !self.view.keep || self.marks.values().all(Vec::is_empty) {
            return Ok(());
        }
        deck.together(|deck| {
            let (width, height) = (deck.width(), deck.height());
            for (&index, marks) in &self.marks {
                for mark in marks {
                    let i = index as usize;
                    let id = deck.draw_ink(i, mark.stroke(width, height, pen))?;
                    if mark.shape {
                        deck.ink_to_shape(i, id)?;
                    }
                }
            }
            Ok(())
        })
    }

    fn close_grid(&mut self) {
        self.grid = None;
        self.view.tiles = Default::default();
    }

    pub(super) fn display(
        &mut self,
        index: i32,
        pen: Option<u32>,
        ui: &EditorWindow,
        win: &Audience,
    ) {
        self.close_grid();
        self.digits.clear();
        self.drag = None;
        self.view.cursor = false;
        self.view.blank = 0;
        self.view.laser = false;
        self.view.zoom = 1.;
        self.view.dx = 0.;
        self.view.dy = 0.;
        self.view.status = format!(
            "{} {}",
            if ui.get_ui_rtl() {
                "الشريحة"
            } else {
                "Slide"
            },
            index + 1
        )
        .into();
        self.redraw(index, pen, ui);
        self.sync(ui, win);
    }

    pub(super) fn point(
        &mut self,
        kind: i32,
        x: f32,
        y: f32,
        index: i32,
        pen: Option<u32>,
        ui: &EditorWindow,
    ) {
        let v = &self.view;
        if self.grid.is_some() || v.blank != 0 {
            return;
        }
        let u = 0.5 + (x - 0.5 - v.dx) / v.zoom;
        let t = 0.5 + (y - 0.5 - v.dy) / v.zoom;
        let inside = (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&t);
        if kind == 1 && inside && matches!(v.tool.as_str(), "i" | "h" | "e" | "x") {
            self.remember(index);
        }
        let v = &mut self.view;
        if v.tool == "l" {
            v.laser = inside && x >= 0. && y >= 0.;
            (v.lx, v.ly) = (u, t);
            return;
        }
        if kind == 1 && inside {
            self.drag = Some((x, y));
        }
        let Some((a, b)) = self.drag else { return };
        if kind == 0 {
            return;
        }
        self.drag = (kind != 3).then_some((x, y));
        if kind == 3 && (a, b) == (x, y) {
            return;
        }
        match v.tool.as_str() {
            "" if v.zoom > 1. => {
                let limit = (v.zoom - 1.) / 2.;
                v.dx = (v.dx + x - a).clamp(-limit, limit);
                v.dy = (v.dy + y - b).clamp(-limit, limit);
                return;
            }
            "i" | "h" => {
                let marks = self.marks.entry(index).or_default();
                if kind == 1 {
                    if marks.len() >= 1024
                        || marks.iter().map(|m| m.points.len()).sum::<usize>() >= 16384
                    {
                        self.drag = None;
                        return;
                    }
                    marks.push(Mark {
                        shape: false,
                        marker: v.tool == "h",
                        points: vec![(u, t)],
                    });
                } else if let Some(mark) = marks.last_mut()
                    && mark.points.len() < 4096
                {
                    mark.points.push((u.clamp(0., 1.), t.clamp(0., 1.)));
                }
            }
            "e" | "x" => {
                let (w, h) = (ui.get_page_width(), ui.get_page_height());
                if let Some(marks) = self.marks.get_mut(&index) {
                    let dx = (x - a) / v.zoom;
                    let dy = (y - b) / v.zoom;
                    let steps = ((dx * w).hypot(dy * h) / (w * 0.012))
                        .ceil()
                        .clamp(1., 256.) as usize;
                    for step in 1..=steps {
                        let left = 1. - step as f32 / steps as f32;
                        let center = ((u - dx * left) * w, (t - dy * left) * h);
                        let mut next = vec![];
                        for mark in marks.drain(..) {
                            if let Some(parts) =
                                mark.stroke(w, h, pen)
                                    .erase(center, w * 0.012, v.tool == "e")
                            {
                                next.extend(parts.into_iter().map(|s| Mark {
                                    shape: false,
                                    marker: mark.marker,
                                    points:
                                        s.points.into_iter().map(|(x, y)| (x / w, y / h)).collect(),
                                }));
                            } else {
                                next.push(mark);
                            }
                        }
                        *marks = next;
                    }
                }
            }
            _ => return,
        }
        self.redraw(index, pen, ui);
    }
}

const PAGE: usize = 6;

impl Show {
    fn grid_at(&mut self, pos: usize, arabic: bool) {
        let start = pos / PAGE * PAGE;
        if self.tools.grid.map(|i| i / PAGE) != Some(pos / PAGE) {
            let tiles = self
                .order
                .iter()
                .skip(start)
                .take(PAGE)
                .map(|&i| {
                    let frame = self
                        .slide(i as i32)
                        .and_then(|page| image(&page, 320))
                        .unwrap_or_default();
                    ShowTile {
                        frame,
                        number: i as i32 + 1,
                    }
                })
                .collect::<Vec<_>>();
            self.tools.view.tiles = ModelRc::new(VecModel::from(tiles));
        }
        self.tools.grid = Some(pos);
        self.tools.view.selected = (pos % PAGE) as i32;
        self.tools.view.status = format!(
            "{} {}",
            if arabic {
                "الشبكة · الشريحة"
            } else {
                "Grid · Slide"
            },
            self.order[pos] + 1
        )
        .into();
    }

    pub(super) fn pick(
        &mut self,
        slot: i32,
        ui: &EditorWindow,
        win: &Audience,
        state: &SharedState,
    ) {
        if let Some(pos) = self.tools.grid
            && (0..PAGE as i32).contains(&slot)
        {
            self.jump(pos / PAGE * PAGE + slot as usize, ui, win, state);
        }
    }

    fn jump(&mut self, pos: usize, ui: &EditorWindow, win: &Audience, state: &SharedState) {
        if pos >= self.order.len() || (self.settings.kiosk && !self.rehearsal) {
            return;
        }
        self.record();
        let old = self.position;
        self.position = pos;
        if self
            .display(win, ui, state, self.order[pos] as i32)
            .is_err()
        {
            self.position = old;
            ui.set_error("تعذّر العرض · Presentation failed".into());
        }
    }

    pub(super) fn key(
        &mut self,
        key: &str,
        ui: &EditorWindow,
        win: &Audience,
        state: &SharedState,
    ) -> bool {
        let arabic = ui.get_ui_rtl();
        let label = |en: &str, ar: &str| SharedString::from(if arabic { ar } else { en });
        let is = |k: Key| SharedString::from(k) == key;
        let horizontal = if is(Key::LeftArrow) {
            -1
        } else if is(Key::RightArrow) {
            1
        } else {
            0
        };
        let horizontal = if self.tools.view.rtl {
            -horizontal
        } else {
            horizontal
        };
        let manual = !self.settings.kiosk || self.rehearsal;
        if let Some(pos) = self.tools.grid {
            if is(Key::Return) || key == " " {
                self.jump(pos, ui, win, state);
                return true;
            }
            if is(Key::Escape) || key.eq_ignore_ascii_case("g") {
                self.tools.close_grid();
                self.tools.view.status = label("Grid closed", "أُغلقت الشبكة");
            } else if is(Key::F5) {
                return false;
            } else {
                let delta = if is(Key::UpArrow) {
                    -3
                } else if is(Key::DownArrow) {
                    3
                } else if is(Key::PageUp) {
                    -6
                } else if is(Key::PageDown) {
                    6
                } else if is(Key::Home) {
                    -(pos as isize)
                } else if is(Key::End) {
                    self.order.len() as isize
                } else {
                    horizontal
                };
                self.grid_at(
                    pos.saturating_add_signed(delta).min(self.order.len() - 1),
                    arabic,
                );
            }
            self.tools.sync(ui, win);
            return true;
        }

        let tools = &mut self.tools;
        let key = key.to_ascii_lowercase();
        let index = self.index;
        if tools.drawing()
            && tools.view.blank == 0
            && (key == " " || horizontal != 0 || is(Key::DownArrow) || is(Key::UpArrow))
        {
            let v = &mut tools.view;
            if !v.cursor {
                v.lx = 0.5;
                v.ly = 0.5;
                v.cursor = true;
            }
            let dx = if is(Key::LeftArrow) {
                -1.
            } else if is(Key::RightArrow) {
                1.
            } else {
                0.
            };
            let dy = if is(Key::UpArrow) {
                -1.
            } else if is(Key::DownArrow) {
                1.
            } else {
                0.
            };
            v.lx = (v.lx + dx * 0.01 / v.zoom).clamp(0., 1.);
            v.ly = (v.ly + dy * 0.01 / v.zoom).clamp(0., 1.);
            let (x, y) = (
                0.5 + (v.lx - 0.5) * v.zoom + v.dx,
                0.5 + (v.ly - 0.5) * v.zoom + v.dy,
            );
            let phase = match (key.as_str(), tools.drag.is_some()) {
                (" ", true) => 3,
                (" ", false) => 1,
                (_, true) => 2,
                _ => 0,
            };
            v.status = format!("X {:.0}% Y {:.0}%", v.lx * 100., v.ly * 100.).into();
            tools.point(phase, x, y, index, self.settings.pen, ui);
            tools.sync(ui, win);
            return true;
        }
        if matches!(key.as_str(), "z" | "y" | "t") {
            if key == "t" {
                if tools
                    .marks
                    .get(&index)
                    .and_then(|m| m.last())
                    .is_some_and(|m| {
                        m.stroke(ui.get_page_width(), ui.get_page_height(), None)
                            .recognized()
                            .is_some()
                    })
                {
                    tools.remember(index);
                    if let Some(m) = tools.marks.get_mut(&index).and_then(|m| m.last_mut()) {
                        m.shape = true;
                    }
                    tools.view.status = label("Ink to shape", "تحويل الحبر إلى شكل");
                } else {
                    tools.view.status = label("Draw a shape first", "ارسم شكلاً أولاً");
                }
            } else {
                let (from, to) = if key == "z" {
                    (&mut tools.undo, &mut tools.redo)
                } else {
                    (&mut tools.redo, &mut tools.undo)
                };
                if let Some(at) = from.iter().rposition(|(i, _)| *i == index) {
                    let (_, before) = from.remove(at);
                    to.push((index, tools.marks.insert(index, before).unwrap_or_default()));
                    tools.view.status = if key == "z" {
                        label("Undo ink", "تراجع عن الحبر")
                    } else {
                        label("Redo ink", "إعادة الحبر")
                    };
                }
            }
            tools.drag = None;
            tools.redraw(index, self.settings.pen, ui);
            tools.sync(ui, win);
            return true;
        }
        let digit = key
            .parse::<char>()
            .ok()
            .map(western_digit)
            .filter(char::is_ascii_digit);
        if manual && let Some(n) = digit {
            if tools.digits.len() < 9 {
                tools.digits.push(n);
            }
            tools.view.status = format!(
                "{} {}",
                label("Go to slide", "انتقل إلى الشريحة"),
                tools.digits
            )
            .into();
        } else if is(Key::Return) && !tools.digits.is_empty() {
            let number = std::mem::take(&mut tools.digits)
                .parse::<usize>()
                .unwrap_or_default();
            if let Some(pos) = self.order.iter().position(|i| i + 1 == number) {
                self.jump(pos, ui, win, state);
                return true;
            }
            tools.view.status = label("Slide unavailable", "الشريحة غير متاحة");
        } else if is(Key::Escape) && !tools.digits.is_empty() {
            tools.digits.clear();
            tools.view.status = label("Cancelled", "أُلغي الانتقال");
        } else if key == "g" && manual {
            tools.digits.clear();
            tools.view.blank = 0;
            self.grid_at(self.position, arabic);
        } else {
            let v = &mut tools.view;
            v.status = match key.as_str() {
                "b" | "." | "w" | "," | "،" => {
                    let blank = if matches!(key.as_str(), "b" | ".") {
                        1
                    } else {
                        2
                    };
                    v.blank = if v.blank == blank { 0 } else { blank };
                    match v.blank {
                        1 => label("Black screen", "شاشة سوداء"),
                        2 => label("White screen", "شاشة بيضاء"),
                        _ => label("Slide visible", "الشريحة ظاهرة"),
                    }
                }
                "l" | "i" | "h" | "e" | "x" => {
                    v.tool = if v.tool == key.as_str() {
                        Default::default()
                    } else {
                        key.as_str().into()
                    };
                    match v.tool.as_str() {
                        "l" => label("Laser pointer", "مؤشر ليزر"),
                        "i" => label("Pen", "قلم"),
                        "h" => label("Marker", "تمييز"),
                        "e" => label("Eraser", "ممحاة"),
                        "x" => label("Point eraser", "ممحاة النقاط"),
                        _ => label("Pointer", "المؤشر"),
                    }
                }
                "+" | "=" | "-" => {
                    v.zoom = (v.zoom * if key == "-" { 0.5 } else { 2. }).clamp(1., 8.);
                    v.dx = 0.;
                    v.dy = 0.;
                    v.tool = Default::default();
                    format!("{} {}%", label("Zoom", "التكبير"), v.zoom * 100.).into()
                }
                "d" => {
                    v.rtl = !v.rtl;
                    if v.rtl {
                        label("RTL arrows", "أسهم من اليمين إلى اليسار")
                    } else {
                        label("LTR arrows", "أسهم من اليسار إلى اليمين")
                    }
                }
                "k" if !ui.get_read_only() => {
                    v.keep = !v.keep;
                    if v.keep {
                        label("Keep ink on exit", "حفظ الحبر عند الإنهاء")
                    } else {
                        label("Discard ink on exit", "تجاهل الحبر عند الإنهاء")
                    }
                }
                _ => return false,
            };
            tools.drag = None;
            v.laser = false;
            v.cursor = false;
        }
        self.tools.sync(ui, win);
        true
    }
}

#[test]
fn kept_marks_round_trip_through_pptx_as_editable_ink() -> Result<()> {
    use shara2e7_core::{edit::SlideAspect, open, write::write_pptx_bytes};
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
    deck.add_slide(None, SlideLayoutKind::Blank, false)?;
    let mut tools = Tools::new(false);
    for index in 0..2 {
        tools.marks.insert(
            index,
            vec![Mark {
                shape: false,
                marker: index == 1,
                points: vec![(0.25, 0.5), (0.75, 0.5)],
            }],
        );
    }
    let before = deck.revision();
    tools.save(&mut deck, None)?;
    assert_eq!(deck.revision(), before);
    tools.view.keep = true;
    tools.save(&mut deck, Some(0x00ff00))?;
    let bytes = write_pptx_bytes(&deck)?;
    let reopened = open(&bytes)?;
    let (editable, _) = import_deck(&reopened)?;
    for i in 0..2 {
        let slide = editable.slide(i).unwrap();
        let overlay = slide.elements.last().unwrap();
        let strokes = overlay.ink_strokes();
        assert_eq!(strokes.len(), 1);
        assert_eq!(strokes[0].points.len(), 2);
        let pixel = strokes[0].color;
        if i == 0 {
            assert_eq!(pixel, [0, 255, 0, 255]);
        } else {
            assert!((100..120).contains(&pixel[3]));
        }
        let page = reopened.slide(i).unwrap();
        let rendered = shara2e7_render::render(&page, 640)?;
        let center = (rendered.height() / 2 * rendered.width() + rendered.width() / 2) as usize * 4;
        assert!(rendered.data()[center + 2] < 240);
    }
    assert!(deck.undo());
    assert_eq!(deck.revision(), before);
    Ok(())
}
