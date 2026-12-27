// SPDX-License-Identifier: MPL-2.0
use super::*;

#[derive(Default)]
struct Schedule {
    progress: Vec<Option<f32>>,
    running: Vec<(usize, Instant)>,
    history: Vec<Vec<usize>>,
}
impl Schedule {
    fn start(&mut self, effects: &[Effect], trigger: Option<u64>, now: Instant) -> bool {
        let mut group = vec![];
        let mut began = now;
        let mut end = now;
        for (i, e) in effects.iter().enumerate() {
            if e.trigger != trigger || self.progress[i].is_some() {
                continue;
            }
            if !group.is_empty() && e.start == 0 {
                break;
            }
            began =
                if e.start == 2 { end } else { began } + Duration::from_millis(u64::from(e.delay));
            end = began + Duration::from_millis(u64::from(e.ms));
            self.running.push((i, began));
            self.progress[i] = Some(0.);
            group.push(i);
        }
        if group.is_empty() {
            return false;
        }
        self.history.push(group);
        true
    }
    fn back(&mut self) -> bool {
        let Some(group) = self.history.pop() else {
            return false;
        };
        for i in group {
            self.progress[i] = None;
        }
        self.running.retain(|(i, _)| self.progress[*i].is_some());
        true
    }
    fn advance(&mut self, effects: &[Effect], now: Instant, reduced: bool) {
        self.running.retain(|&(i, began)| {
            let elapsed = now.saturating_duration_since(began).as_secs_f32() * 1000.;
            let p = if reduced {
                1.
            } else {
                (elapsed / effects[i].ms as f32).min(1.)
            };
            self.progress[i] = Some(p);
            p < 1.
        });
    }
}

struct Tween {
    previous: Buffer,
    before: Option<Slide>,
    transition: Transition,
    start: Instant,
    zoom: Option<(Box2, bool)>,
}

#[derive(Default)]
pub(in crate::editor::preview) struct Playback {
    pub(in crate::editor::preview) timeline: Motion,
    schedule: Schedule,
    frame: Option<Buffer>,
    scene: Option<Slide>,
    tween: Option<Tween>,
    automatic: bool,
    pub(in crate::editor::preview) zoom: Option<(Box2, bool, u32)>,
}
fn publish(frame: Buffer, ui: &EditorWindow, win: &Audience) {
    let image = Image::from_rgba8_premultiplied(frame);
    ui.set_frame(image.clone());
    win.set_frame(image);
}
impl Playback {
    pub(in crate::editor::preview) fn hit_bounds(
        &self,
        id: u64,
        mut bounds: Box2,
        page: &Slide,
    ) -> Option<Box2> {
        if self
            .scene
            .as_ref()?
            .shape_items
            .iter()
            .any(|s| s.id == id && s.items.is_empty())
        {
            return None;
        }
        for (e, p) in self.timeline.effects.iter().zip(&self.schedule.progress) {
            if e.kind == 5
                && e.target == id
                && let Some(p) = p
            {
                let (dx, dy) = e.displacement(*p, page.page.width, page.page.height);
                bounds.x += dx;
                bounds.y += dy;
            }
        }
        Some(bounds)
    }
    pub(in crate::editor::preview) fn begin(
        &mut self,
        timeline: Motion,
        page: &Slide,
        ui: &EditorWindow,
    ) -> Result<Image> {
        self.automatic = timeline
            .effects
            .iter()
            .find(|e| e.trigger.is_none())
            .is_some_and(|e| e.start != 0);
        self.schedule = Schedule {
            progress: vec![None; timeline.effects.len()],
            ..Default::default()
        };
        self.timeline = timeline;
        let scene = self.timeline.frame(page, 0);
        let next = crate::buffer(&scene, 2048)?;
        let mut t = self.timeline.transition;
        let zoom = self.zoom.take().map(|(b, out, ms)| {
            t.ms = ms;
            t.kind = 1;
            (b, out)
        });
        self.tween = None;
        if !ui.get_reduce_motion()
            && t.kind != 0
            && t.kind != 5
            && t.ms > 0
            && let Some(previous) = self.frame.take().and_then(|frame| {
                if frame.width() == next.width() && frame.height() == next.height() {
                    Some(frame)
                } else {
                    // A click can interrupt an animation at preview resolution.
                    crate::buffer(self.scene.as_ref()?, 2048)
                        .ok()
                        .filter(|b| b.width() == next.width() && b.height() == next.height())
                }
            })
        {
            self.tween = Some(Tween {
                previous,
                before: self.scene.take(),
                transition: t,
                start: Instant::now(),
                zoom,
            });
        }
        let first = self.tween.as_ref().map_or(&next, |v| &v.previous).clone();
        self.frame = Some(next);
        self.scene = Some(scene);
        Ok(Image::from_rgba8_premultiplied(first))
    }
    pub(in crate::editor::preview) fn step(
        &mut self,
        page: &Slide,
        forward: bool,
        ui: &EditorWindow,
        win: &Audience,
    ) -> bool {
        self.play(page, forward, None, ui, win)
    }
    pub(in crate::editor::preview) fn play(
        &mut self,
        page: &Slide,
        forward: bool,
        trigger: Option<u64>,
        ui: &EditorWindow,
        win: &Audience,
    ) -> bool {
        if trigger.is_none() {
            self.automatic = false;
        }
        let changed = if forward {
            self.schedule
                .start(&self.timeline.effects, trigger, Instant::now())
        } else {
            self.schedule.back()
        };
        if !changed {
            return false;
        }
        self.tween = None;
        self.draw(page, ui, win);
        let at = self.schedule.progress.iter().flatten().count();
        let count = self.timeline.effects.len();
        let mut view = ui.get_show_view();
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
    pub(in crate::editor::preview) fn pending(&self) -> bool {
        self.tween.is_some() || self.automatic || !self.schedule.running.is_empty()
    }
    fn draw(&mut self, page: &Slide, ui: &EditorWindow, win: &Audience) {
        self.schedule.advance(
            &self.timeline.effects,
            Instant::now(),
            ui.get_reduce_motion(),
        );
        let scene = self.timeline.sample(page, &self.schedule.progress);
        let edge = if self.schedule.running.is_empty() {
            2048
        } else {
            1280
        };
        if let Ok(frame) = crate::buffer(&scene, edge) {
            publish(frame.clone(), ui, win);
            self.frame = Some(frame);
            self.scene = Some(scene);
        }
    }
    /// Show the next picture of an animated image or a recorded screen.
    /// False when a transition or an animation is drawing the slide.
    pub(in crate::editor::preview) fn redraw(
        &mut self,
        page: &Slide,
        moving: &super::super::moving::Moving,
        ui: &EditorWindow,
        win: &Audience,
    ) -> bool {
        if self.tween.is_some() || !self.schedule.running.is_empty() {
            return false;
        }
        if let Some(previous) = &self.frame
            && let Some(screen) = moving.screen(previous.width(), previous.height())
        {
            publish(screen.clone(), ui, win);
            self.frame = Some(screen);
        } else {
            self.draw(page, ui, win);
        }
        true
    }
    pub(in crate::editor::preview) fn tick(
        &mut self,
        page: &Slide,
        ui: &EditorWindow,
        win: &Audience,
    ) {
        if let Some(tween) = &self.tween
            && let Some(next) = &self.frame
        {
            let t = tween.transition;
            let p = tween.start.elapsed().as_secs_f32() * 1000. / t.ms as f32;
            if p < 1. && !ui.get_reduce_motion() {
                let p = p * p * (3. - 2. * p);
                let frame = if let Some((bounds, out)) = tween.zoom {
                    if out {
                        zoom(next, &tween.previous, bounds, 1. - p)
                    } else {
                        zoom(&tween.previous, next, bounds, p)
                    }
                } else if t.kind == 6
                    && let (Some(a), Some(b)) = (&tween.before, &self.scene)
                {
                    shara2e7_render::morph(a, b, p, 1280)
                        .map(|pix| Buffer::clone_from_slice(pix.data(), pix.width(), pix.height()))
                        .unwrap_or_else(|_| blend(&tween.previous, next, t, p))
                } else {
                    blend(&tween.previous, next, t, p)
                };
                publish(frame, ui, win);
                return;
            }
            publish(next.clone(), ui, win);
            self.tween = None;
        }
        if self.automatic {
            self.step(page, true, ui, win);
        } else if !self.schedule.running.is_empty() {
            self.draw(page, ui, win);
        }
    }
}

fn zoom(parent: &Buffer, child: &Buffer, b: Box2, p: f32) -> Buffer {
    let mut frame = parent.clone();
    let (w, h) = (parent.width() as usize, parent.height() as usize);
    let (left, top) = (b.x * (1. - p), b.y * (1. - p));
    let (width, height) = (b.w * (1. - p) + p, b.h * (1. - p) + p);
    let pixels = child.as_slice();
    for (i, px) in frame.make_mut_slice().iter_mut().enumerate() {
        let x = ((i % w) as f32 - left * w as f32) / width;
        let y = ((i / w) as f32 - top * h as f32) / height;
        if x >= 0. && y >= 0. && x < w as f32 && y < h as f32 {
            *px = pixels[y as usize * w + x as usize];
        }
    }
    frame
}

#[test]
fn simultaneous_delayed_and_interactive_steps_have_independent_clocks() {
    let effect = |start, delay, trigger| Effect {
        ms: 100,
        start,
        delay,
        trigger,
        ..Default::default()
    };
    let effects = [
        effect(0, 20, None),
        effect(0, 0, Some(7)),
        effect(1, 10, None),
        effect(2, 30, None),
        effect(0, 0, None),
    ];
    let mut clock = Schedule {
        progress: vec![None; 5],
        ..Default::default()
    };
    let now = Instant::now();
    assert!(clock.start(&effects, None, now));
    clock.advance(&effects, now + Duration::from_millis(80), false);
    assert_eq!(clock.progress, [Some(0.6), None, Some(0.5), Some(0.), None]);
    assert!(clock.start(&effects, Some(7), now));
    clock.advance(&effects, now + Duration::from_millis(210), false);
    assert_eq!(
        clock.progress,
        [Some(1.), Some(1.), Some(1.), Some(0.5), None]
    );
    assert!(clock.back());
    assert_eq!(clock.progress[1], None);
    assert!(clock.start(&effects, None, now));
    clock.advance(&effects, now, true);
    assert!(clock.running.is_empty());
}
