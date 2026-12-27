// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::Buffer;
use shara2e7_core::edit::{Effect, Motion, Transition};

const TIMES: [u32; 5] = [250, 500, 1000, 2000, 3000];
fn speed(ms: u32) -> i32 {
    TIMES.iter().position(|t| *t == ms).unwrap_or(1) as i32
}
fn duration(index: i32) -> u32 {
    TIMES.get(index as usize).copied().unwrap_or(500)
}

pub(super) fn install(ui: &EditorWindow, state: SharedState) {
    if maktab_kit::motion::reduced() {
        ui.set_reduce_motion(true);
    }
    let weak = ui.as_weak();
    ui.on_motion_action(move |cmd| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_read_only() || ui.get_presenting() || ui.get_update_installing() {
            return;
        }
        let rtl = ui.get_ui_rtl();
        let mut pos = ui.get_effect_index().max(0) as usize;
        let action = cmd.as_str();
        if action == "load" {
            let s = state.borrow();
            let t = s.current().motion.transition;
            ui.set_transition_kind(t.kind.into());
            ui.set_transition_direction(if t.kind == 0 && rtl {
                1
            } else {
                t.direction.into()
            });
            ui.set_transition_speed(speed(t.ms));
            ui.set_effect_speed(1);
            pos = 0;
        } else if action == "prev" {
            pos = pos.saturating_sub(1);
        } else if action == "next" {
            pos += 1;
        } else if !update(&ui, &state, false, |s| {
            let i = s.index;
            if matches!(action, "apply" | "all") {
                return s.deck.set_transition(
                    i,
                    Transition {
                        kind: ui.get_transition_kind() as u8,
                        direction: ui.get_transition_direction() as u8,
                        ms: duration(ui.get_transition_speed()),
                    },
                    action == "all",
                );
            }
            let mut effects = s.current().motion.effects.clone();
            effects.retain(|e| s.current().elements.iter().any(|el| el.id == e.target));
            if action != "add" {
                ensure!(pos < effects.len(), "missing animation");
            }
            match action {
                "up" if pos > 0 => {
                    effects.swap(pos, pos - 1);
                    pos -= 1;
                }
                "down" if pos + 1 < effects.len() => {
                    effects.swap(pos, pos + 1);
                    pos += 1;
                }
                "remove" => {
                    effects.remove(pos);
                }
                "edit" | "add" => {
                    let target = if action == "add" {
                        s.selected.context("select an object")?
                    } else {
                        effects[pos].target
                    };
                    let effect = Effect {
                        target,
                        kind: ui.get_effect_kind() as u8,
                        phase: ui.get_effect_phase() as u8,
                        start: ui.get_effect_start() as u8,
                        ms: duration(ui.get_effect_speed()),
                    };
                    if action == "add" {
                        pos = effects.len();
                        effects.push(effect);
                    } else {
                        effects[pos] = effect;
                    }
                }
                _ => return Ok(()),
            }
            s.deck.set_effects(i, effects)
        }) {
            ui.set_motion_status(
                if rtl {
                    "حدد عنصراً أولاً"
                } else {
                    "Select an object first"
                }
                .into(),
            );
            return;
        }
        let s = state.borrow();
        let slide = s.current();
        let effects: Vec<_> = slide
            .motion
            .effects
            .iter()
            .filter(|e| slide.elements.iter().any(|el| el.id == e.target))
            .collect();
        let count = effects.len();
        pos = pos.min(count.saturating_sub(1));
        ui.set_effect_index(pos as i32);
        ui.set_effect_count(count as i32);
        let label = if let Some(e) = effects.get(pos) {
            ui.set_effect_kind(e.kind.into());
            ui.set_effect_phase(e.phase.into());
            ui.set_effect_start(e.start.into());
            ui.set_effect_speed(speed(e.ms));
            let object = slide
                .elements
                .iter()
                .position(|el| el.id == e.target)
                .unwrap_or(0)
                + 1;
            let n = pos + 1;
            if rtl {
                format!("الحركة {n} من {count} · العنصر {object}")
            } else {
                format!("Animation {n} of {count} · Object {object}")
            }
        } else if rtl {
            "لا توجد حركات".into()
        } else {
            "No animations".into()
        };
        ui.set_motion_status(label.into());
    });
}

#[derive(Default)]
pub(super) struct Playback {
    timeline: Motion,
    cursor: usize,
    frame: Option<Buffer>,
    tween: Option<(Buffer, Transition, Instant)>,
}
fn publish(frame: Buffer, ui: &EditorWindow, win: &Audience) {
    let image = Image::from_rgba8_premultiplied(frame);
    ui.set_frame(image.clone());
    win.set_frame(image);
}
impl Playback {
    pub(super) fn begin(
        &mut self,
        timeline: Motion,
        page: &Slide,
        ui: &EditorWindow,
    ) -> Result<Image> {
        self.cursor = 0;
        self.timeline = timeline;
        let next = if self.timeline.effects.is_empty() {
            crate::buffer(page, 2048)?
        } else {
            crate::buffer(&self.timeline.frame(page, 0), 2048)?
        };
        let t = self.timeline.transition;
        self.tween = None;
        if !ui.get_reduce_motion() && (1..=4).contains(&t.kind) {
            let old = self
                .frame
                .take()
                .filter(|b| b.width() == next.width() && b.height() == next.height())
                .unwrap_or_else(|| Buffer::new(next.width(), next.height()));
            self.tween = Some((old, t, Instant::now()));
        }
        let first = self.tween.as_ref().map_or(&next, |v| &v.0).clone();
        self.frame = Some(next);
        Ok(Image::from_rgba8_premultiplied(first))
    }
    pub(super) fn step(
        &mut self,
        page: &Slide,
        forward: bool,
        ui: &EditorWindow,
        win: &Audience,
    ) -> bool {
        let effects = &self.timeline.effects;
        let from = self.cursor;
        if forward {
            if from == effects.len() {
                return false;
            }
            self.cursor += 1;
            while self.cursor < effects.len() && effects[self.cursor].start == 1 {
                self.cursor += 1;
            }
        } else {
            if from == 0 {
                return false;
            }
            self.cursor -= 1;
            while self.cursor > 0 && effects[self.cursor].start != 0 {
                self.cursor -= 1;
            }
        }
        let Ok(next) = crate::buffer(&self.timeline.frame(page, self.cursor), 2048) else {
            self.cursor = from;
            return true;
        };
        let e = effects[from.min(self.cursor)];
        self.tween = None;
        if forward
            && !ui.get_reduce_motion()
            && (e.kind != 0 || e.phase == 1)
            && let Some(old) = self.frame.take()
        {
            let (old, kind) = if e.phase == 1 {
                let mut timeline = self.timeline.clone();
                timeline
                    .effects
                    .insert(self.cursor, Effect { phase: 2, ..e });
                let hidden = timeline.frame(page, self.cursor + 1);
                (crate::buffer(&hidden, 2048).unwrap_or(old), 6)
            } else {
                (
                    old,
                    match e.kind {
                        2 => 7,
                        3 => 3,
                        4 => 8,
                        _ => 1,
                    },
                )
            };
            self.tween = Some((
                old,
                Transition {
                    kind,
                    direction: u8::from(ui.get_ui_rtl()) + 2 * u8::from(e.phase == 2),
                    ms: e.ms,
                },
                Instant::now(),
            ));
        } else {
            publish(next.clone(), ui, win);
        }
        self.frame = Some(next);
        let mut view = ui.get_show_view();
        let at = self.cursor;
        let count = effects.len();
        view.status = if ui.get_ui_rtl() {
            format!("الحركة {at} من {count}")
        } else {
            format!("Animation {at} of {count}")
        }
        .into();
        ui.set_show_view(view.clone());
        win.set_show_view(view);
        true
    }
    pub(super) fn redraw(
        &mut self,
        page: &Slide,
        moving: &super::moving::Moving,
        ui: &EditorWindow,
        win: &Audience,
    ) {
        if self.tween.is_some() {
            return;
        }
        let Some(previous) = &self.frame else { return };
        let frame = if let Some(screen) = moving.screen(previous.width(), previous.height()) {
            screen
        } else {
            let mut page = page.clone();
            moving.apply(&mut page);
            let Ok(buffer) = crate::buffer(&self.timeline.frame(&page, self.cursor), 2048) else {
                return;
            };
            buffer
        };
        self.frame = Some(frame.clone());
        publish(frame, ui, win);
    }
    pub(super) fn pending(&self) -> bool {
        self.tween.is_some()
            || self
                .timeline
                .effects
                .get(self.cursor)
                .is_some_and(|e| e.start != 0)
    }
    pub(super) fn tick(&mut self, page: &Slide, ui: &EditorWindow, win: &Audience) {
        if let Some((old, t, time)) = &self.tween
            && let Some(next) = &self.frame
        {
            let p = time.elapsed().as_secs_f32() * 1000. / t.ms as f32;
            if p < 1. && !ui.get_reduce_motion() {
                publish(blend(old, next, *t, p), ui, win);
                return;
            }
            publish(next.clone(), ui, win);
            self.tween = None;
        }
        if self
            .timeline
            .effects
            .get(self.cursor)
            .is_some_and(|e| e.start != 0)
        {
            self.step(page, true, ui, win);
        }
    }
}

pub(super) fn blend(old: &Buffer, next: &Buffer, t: Transition, p: f32) -> Buffer {
    let mut result = next.clone();
    let w = next.width() as usize;
    let h = next.height() as usize;
    let a = old.as_slice();
    let b = next.as_slice();
    let exiting = t.kind >= 7 && t.direction >= 2;
    let (base, object, fraction) = if exiting { (b, a, 1. - p) } else { (a, b, p) };
    let vertical = t.direction >= 2 && t.kind < 7;
    let size = if vertical { h } else { w };
    let offset = (size as f32 * p) as usize;
    for (i, pixel) in result.make_mut_slice().iter_mut().enumerate() {
        let coord = if vertical { i / w } else { i % w };
        let reversed = t.direction % 2 == 1;
        let x = if reversed { size - 1 - coord } else { coord };
        match t.kind {
            7 | 8 => {
                *pixel = base[i];
                let (x, y) = ((i % w) as f32, (i / w) as f32);
                let (sx, sy) = if t.kind == 7 {
                    let delta = w as f32 * (1. - fraction);
                    (if reversed { x - delta } else { x + delta }, y)
                } else {
                    let scale = 0.25 + 0.75 * fraction;
                    let (cx, cy) = (w as f32 / 2., h as f32 / 2.);
                    ((x - cx) / scale + cx, (y - cy) / scale + cy)
                };
                if sx >= 0. && sy >= 0. && sx < w as f32 && sy < h as f32 {
                    let j = sy as usize * w + sx as usize;
                    if object[j] != base[j] {
                        *pixel = object[j];
                    }
                }
            }
            2 => {
                let source = (x + offset) % size;
                let v = if reversed { size - 1 - source } else { source };
                let j = if vertical {
                    v * w + i % w
                } else {
                    i / w * w + v
                };
                *pixel = if x + offset < size { a[j] } else { b[j] };
            }
            3 if x + offset < size => *pixel = a[i],
            3 => {}
            4 => {
                let distance = (2 * x).abs_diff(size);
                let covered = if reversed {
                    distance > offset
                } else {
                    distance + offset < size
                };
                if covered {
                    *pixel = a[i]
                }
            }
            _ => {
                let p = if t.kind == 6 {
                    1. - 0.55 * (p * std::f32::consts::PI).sin()
                } else {
                    p
                };
                let mix = |v: u8, z: u8| (v as f32 * (1. - p) + z as f32 * p) as u8;
                pixel.r = mix(a[i].r, b[i].r);
                pixel.g = mix(a[i].g, b[i].g);
                pixel.b = mix(a[i].b, b[i].b);
                pixel.a = (a[i].a as f32 * (1. - p) + b[i].a as f32 * p) as u8;
            }
        }
    }
    result
}

#[test]
fn wipe_direction_and_fade_midpoint() {
    let old = Buffer::clone_from_slice(&[0u8; 16], 4, 1);
    let new = Buffer::clone_from_slice(&[255u8; 16], 4, 1);
    let frame = |kind, direction| {
        blend(
            &old,
            &new,
            Transition {
                kind,
                direction,
                ms: 500,
            },
            0.5,
        )
        .as_slice()
        .iter()
        .map(|pixel| pixel.r)
        .collect::<Vec<_>>()
    };
    assert_eq!(frame(3, 0), [0, 0, 255, 255]);
    assert_eq!(frame(3, 1), [255, 255, 0, 0]);
    assert_eq!(frame(1, 0), [127; 4]);
}
