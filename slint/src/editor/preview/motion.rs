// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::Buffer;
use shara2e7_core::edit::{Effect, Motion, Picture, Transition, ZoomKind};

const TIMES: [u32; 5] = [250, 500, 1000, 2000, 3000];
fn speed(ms: u32) -> i32 {
    TIMES.iter().position(|t| *t == ms).unwrap_or(1) as i32
}
fn duration(index: i32) -> u32 {
    TIMES.get(index as usize).copied().unwrap_or(500)
}

fn strings(values: impl IntoIterator<Item = String>) -> slint::ModelRc<SharedString> {
    let values: Vec<SharedString> = values.into_iter().map(Into::into).collect();
    Rc::new(slint::VecModel::from(values)).into()
}
fn millis(text: SharedString) -> Result<u32> {
    let value = text
        .trim()
        .chars()
        .map(western_digit)
        .collect::<String>()
        .parse::<u32>()?;
    ensure!(value <= 60000, "invalid time");
    Ok(value)
}

/// The rows of the list after the paths, and what they are in the file.
const MORE: [u8; 4] = [Effect::SPLIT, Effect::SPIN, Effect::GROW, Effect::TEETER];

/// The effect that the inspector shows, without its object and times: kinds 0
/// to 4, a ready path at 5 to 8, a path of its own at 9, and then `MORE`.
fn chosen(ui: &EditorWindow) -> Result<Effect> {
    let choice = ui.get_effect_kind().max(0) as usize;
    let direction = ui.get_effect_direction().clamp(0, 3) as u8;
    let phase = ui.get_effect_phase().clamp(0, 2) as u8;
    let mut effect = Effect {
        kind: choice.min(5) as u8,
        phase,
        ..Default::default()
    };
    match choice {
        0..5 => {}
        5 => effect.path = Effect::LINES[usize::from(direction)].into(),
        6..9 => effect.path = Effect::PATHS[choice - 5].into(),
        9 => effect.path = ui.get_effect_path().to_string(),
        _ => {
            effect.kind = *MORE.get(choice - 10).context("unknown effect")?;
            // A split comes or goes; the others move what is there.
            effect.phase = match (effect.kind, phase) {
                (Effect::SPLIT, 2) => 2,
                (Effect::SPLIT, _) => 0,
                _ => 1,
            };
        }
    }
    if effect.kind == Effect::PATH {
        effect.phase = 1;
    } else {
        effect.delivery = ui.get_effect_delivery().clamp(0, 2) as u8;
    }
    if effect.has_side() || effect.kind == Effect::SPLIT {
        effect.direction = direction;
    }
    Ok(effect)
}

/// The row of an effect in the list, and its direction there.
fn choice(e: &Effect) -> (i32, i32) {
    if e.kind != Effect::PATH {
        let row = MORE
            .iter()
            .position(|kind| *kind == e.kind)
            .map_or(i32::from(e.kind), |i| 10 + i as i32);
        return (row, e.direction.into());
    }
    if let Some(way) = Effect::LINES.iter().position(|p| *p == e.path) {
        return (5, way as i32);
    }
    let ready = Effect::PATHS.iter().position(|p| *p == e.path);
    (ready.map_or(9, |i| 5 + i as i32), 1)
}

/// What the list calls an effect.
fn title(e: &Effect, rtl: bool) -> String {
    let (ar, en) = match (e.phase, e.kind) {
        (_, Effect::PATH) => ("مسار", "Motion path"),
        (_, Effect::SPIN) => ("دوران", "Spin"),
        (_, Effect::GROW) => ("تكبير وتصغير", "Grow and shrink"),
        (_, Effect::TEETER) => ("تأرجح", "Teeter"),
        (1, _) => ("نبض", "Pulse"),
        (2, 0) => ("اختفاء", "Disappear"),
        (2, 1) => ("تلاشٍ للخارج", "Fade out"),
        (2, 2) => ("طيران للخارج", "Fly out"),
        (2, 3) => ("مسح للخارج", "Wipe out"),
        (2, 4) => ("انكماش", "Shrink out"),
        (2, _) => ("انقسام للخارج", "Split out"),
        (_, 0) => ("ظهور", "Appear"),
        (_, 1) => ("تلاشٍ", "Fade"),
        (_, 2) => ("طيران للداخل", "Fly in"),
        (_, 3) => ("مسح", "Wipe"),
        (_, 4) => ("تكبير", "Zoom"),
        _ => ("انقسام", "Split"),
    };
    let mut title = if rtl { ar } else { en }.to_owned();
    if e.has_side() {
        let sides = if rtl {
            ["يسار", "يمين", "أعلى", "أسفل"]
        } else {
            ["left", "right", "top", "bottom"]
        };
        let side = sides[usize::from(e.direction.min(3))];
        title.push_str(&match (rtl, e.phase) {
            (true, 2) => format!(" إلى {side}"),
            (true, _) => format!(" من {side}"),
            (false, 2) => format!(" to the {side}"),
            (false, _) => format!(" from the {side}"),
        });
    }
    title
}

fn load(ui: &EditorWindow, s: &State) {
    let rtl = ui.get_ui_rtl();
    let slide = s.current();
    let t = slide.motion.transition;
    ui.set_transition_kind(t.kind.into());
    ui.set_transition_direction(if t.kind == 0 && rtl {
        1
    } else {
        t.direction.into()
    });
    ui.set_transition_speed(speed(t.ms));
    ui.set_effect_length("500".into());
    ui.set_effect_delay("0".into());
    ui.set_effect_trigger(0);
    ui.set_effect_delivery(0);
    ui.set_effect_kind(0);
    ui.set_effect_direction(0);
    ui.set_effect_phase(0);
    ui.set_effect_start(0);
    ui.set_effect_path("M 0 0".into());
    let objects: Vec<_> = slide
        .elements
        .iter()
        .enumerate()
        .map(|(i, el)| {
            let name = el.object_name();
            if rtl {
                format!("العنصر {} · {name}", i + 1)
            } else {
                format!("Object {} · {name}", i + 1)
            }
        })
        .collect();
    ui.set_motion_objects(strings(objects.clone()));
    let none = if rtl {
        "بدون مشغّل"
    } else {
        "No trigger"
    };
    ui.set_trigger_objects(strings(std::iter::once(none.into()).chain(objects)));
    ui.set_paint_target(
        slide
            .elements
            .iter()
            .position(|el| Some(el.id) == s.selected)
            .unwrap_or(0) as i32,
    );
    ui.set_zoom_member(0);
    let members = slide
        .motion
        .zooms
        .iter()
        .filter(|z| Some(z.object) == s.selected)
        .filter_map(|z| z.member);
    ui.set_zoom_members(strings(members.map(|member| {
        let n = member + 1;
        if rtl {
            format!("صورة الملخص {n}")
        } else {
            format!("Summary tile {n}")
        }
    })));
    load_zoom(ui, s);
}

fn load_zoom(ui: &EditorWindow, s: &State) {
    let rtl = ui.get_ui_rtl();
    let zoom = s
        .current()
        .motion
        .zooms
        .iter()
        .filter(|z| Some(z.object) == s.selected)
        .nth(ui.get_zoom_member().max(0) as usize);
    ui.set_has_zoom(zoom.is_some());
    ui.set_zoom_kind(match zoom.map(|z| z.kind) {
        Some(ZoomKind::Section) => 1,
        Some(ZoomKind::Summary) => 2,
        _ => 0,
    });
    ui.set_zoom_return(zoom.is_none_or(|z| z.return_to_parent));
    let destination = zoom
        .and_then(|z| {
            s.deck
                .slides()
                .iter()
                .position(|slide| slide.id == z.destination)
        })
        .unwrap_or((s.index + 1) % s.deck.slide_count());
    ui.set_zoom_slide(destination as i32);
    ui.set_zoom_slides(strings((1..=s.deck.slide_count()).map(|i| {
        if rtl {
            format!("الشريحة {i}")
        } else {
            format!("Slide {i}")
        }
    })));
    let sections = s.deck.zoom_sections();
    ui.set_zoom_section(
        sections
            .iter()
            .position(|(i, _)| *i == destination)
            .or_else(|| sections.iter().position(|(i, _)| *i != s.index))
            .unwrap_or(0) as i32,
    );
    ui.set_zoom_sections(strings(
        sections
            .into_iter()
            .map(|(i, g)| format!("{} · {}", i + 1, g.name)),
    ));
}

fn zoom_edit(ui: &EditorWindow, s: &mut State, cmd: &str) -> Result<()> {
    let kind = match ui.get_zoom_kind() {
        1 => ZoomKind::Section,
        2 => ZoomKind::Summary,
        _ => ZoomKind::Slide,
    };
    let sections = s.deck.zoom_sections();
    let targets = if cmd == "summary" {
        sections
            .into_iter()
            .map(|(i, _)| i)
            .filter(|i| *i != s.index)
            .collect::<Vec<_>>()
    } else if kind == ZoomKind::Slide {
        vec![ui.get_zoom_slide() as usize]
    } else {
        vec![
            sections
                .get(ui.get_zoom_section() as usize)
                .context("select a section")?
                .0,
        ]
    };
    ensure!(!targets.is_empty(), "select sections");
    let object = if cmd == "zoom-edit" {
        Some(s.selected.context("select zoom")?)
    } else {
        None
    };
    let index = s.index;
    let returns = ui.get_zoom_return();
    if let Some(object) = object
        && let Some(member) = s
            .current()
            .motion
            .zooms
            .iter()
            .filter(|z| z.object == object)
            .nth(ui.get_zoom_member().max(0) as usize)
            .and_then(|z| z.member)
    {
        ensure!(kind == ZoomKind::Summary, "select a summary section");
        return s
            .deck
            .edit_summary_tile(index, object, member, targets[0], returns);
    }
    let count = targets.len();
    let deck = s.deck.to_deck()?;
    let rtl = ui.get_ui_rtl();
    let ids = s.deck.together(|s| {
        let mut ids = vec![];
        let columns = (count as f32).sqrt().ceil() as usize;
        let rows = count.div_ceil(columns);
        for (slot, to) in targets.into_iter().enumerate() {
            let page = deck.slide(to).context("missing zoom destination")?;
            let preview = shara2e7_render::render(&page, 480)?.encode_png()?;
            let id = s.set_zoom(index, object, kind, to, returns, Picture::read(&preview)?)?;
            if cmd == "summary" {
                let size = 0.88 / columns.max(rows) as f32;
                let x = if rtl {
                    columns - 1 - slot % columns
                } else {
                    slot % columns
                };
                let b = Box2::new(
                    s.width() * (0.06 + x as f32 * size),
                    s.height() * (0.06 + (slot / columns) as f32 * size),
                    s.width() * size * 0.94,
                    s.height() * size * 0.94,
                );
                s.resize_element(index, id, b)?;
            }
            ids.push(id);
        }
        Ok(ids)
    })?;
    s.choose(ids);
    Ok(())
}

fn timeline(ui: &EditorWindow, s: &State, pos: usize) {
    let rtl = ui.get_ui_rtl();
    let slide = s.current();
    let effects: Vec<_> = slide
        .motion
        .effects
        .iter()
        .filter(|e| e.on_slide(slide))
        .collect();
    let count = effects.len();
    let pos = pos.min(count.saturating_sub(1));
    ui.set_effect_index(pos as i32);
    ui.set_effect_count(count as i32);
    let ordinal = |id| {
        slide
            .elements
            .iter()
            .position(|el| el.id == id)
            .map_or(0, |n| n + 1)
    };
    let starts = if rtl {
        ["عند النقر", "مع السابق", "بعد السابق"]
    } else {
        ["On click", "With previous", "After previous"]
    };
    let labels: Vec<_> = effects
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let object = ordinal(e.target);
            let kind = title(e, rtl);
            let start = starts[e.start as usize];
            let trigger = e.trigger.map_or_else(String::new, |id| {
                if rtl {
                    format!(" · مشغّل {}", ordinal(id))
                } else {
                    format!(" · Trigger {}", ordinal(id))
                }
            });
            if rtl {
                format!(
                    "{} · العنصر {object} · {kind} · {start} · {} مللي ث · تأخير {}{trigger}",
                    i + 1,
                    e.ms,
                    e.delay
                )
            } else {
                format!(
                    "{} · Object {object} · {kind} · {start} · {} ms · Delay {} ms{trigger}",
                    i + 1,
                    e.ms,
                    e.delay
                )
            }
        })
        .collect();
    if let Some(e) = effects.get(pos) {
        let (row, direction) = choice(e);
        ui.set_effect_kind(row);
        ui.set_effect_direction(direction);
        ui.set_effect_phase(e.phase.into());
        ui.set_effect_start(e.start.into());
        ui.set_effect_delivery(e.delivery.into());
        ui.set_effect_length(e.ms.to_string().into());
        ui.set_effect_delay(e.delay.to_string().into());
        ui.set_effect_trigger(e.trigger.map_or(0, ordinal) as i32);
        if e.kind == 5 {
            ui.set_effect_path(e.path.as_str().into());
        }
    }
    let status = labels.get(pos).cloned().unwrap_or_else(|| {
        if rtl {
            "لا توجد حركات".into()
        } else {
            "No animations".into()
        }
    });
    ui.set_motion_status(status.into());
    ui.set_effect_rows(strings(labels));
}

fn path_preview(ui: &EditorWindow, s: &State) {
    let slide = s.current();
    let el = s.element().ok().or_else(|| {
        slide
            .motion
            .effects
            .get(ui.get_effect_index() as usize)
            .and_then(|e| slide.element(e.target))
    });
    let (w, h) = (s.deck.width(), s.deck.height());
    let (x, y) = el.map_or((w / 2., h / 2.), |el| el.bounds.center());
    ui.set_path_x(x / w);
    ui.set_path_y(y / h);
    let path = ui.get_effect_path();
    let effect = Effect {
        path: path.to_string(),
        ..Default::default()
    };
    let commands: String = effect
        .points()
        .unwrap_or_default()
        .into_iter()
        .enumerate()
        .map(|(i, (a, b))| {
            let cmd = if i == 0 { "M" } else { "L" };
            format!("{cmd} {} {} ", x + a * w, y + b * h)
        })
        .collect();
    ui.set_path_preview(commands.into());
}
pub(super) fn install(ui: &EditorWindow, state: SharedState) {
    if maktab_kit::motion::reduced() {
        ui.set_reduce_motion(true);
    }
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_path_point(move |x, y| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_read_only() || ui.get_presenting() || ui.get_update_installing() {
            return;
        }
        let path = ui.get_effect_path();
        if path.len() < 4050 {
            ui.set_effect_path(
                format!(
                    "{} L {:.5} {:.5} E",
                    path.trim().trim_end_matches('E').trim(),
                    x - ui.get_path_x(),
                    y - ui.get_path_y()
                )
                .into(),
            );
            path_preview(&ui, &shared.borrow());
        }
    });
    let weak = ui.as_weak();
    ui.on_motion_action(move |cmd| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_read_only() || ui.get_presenting() || ui.get_update_installing() {
            return;
        }
        let mut pos = ui.get_effect_index().max(0) as usize;
        let action = cmd.as_str();
        match action {
            "load" => {
                load(&ui, &state.borrow());
                pos = 0;
            }
            "prev" => pos = pos.saturating_sub(1),
            "next" => pos += 1,
            "select" => {}
            "path" => {
                path_preview(&ui, &state.borrow());
                return;
            }
            "member" => {
                load_zoom(&ui, &state.borrow());
                return;
            }
            "zoom-add" | "zoom-edit" | "summary" => {
                if update(&ui, &state, true, |s| zoom_edit(&ui, s, action)) {
                    load(&ui, &state.borrow());
                    ui.set_motion_status(
                        if ui.get_ui_rtl() {
                            "تم تحديث التكبير"
                        } else {
                            "Zoom saved"
                        }
                        .into(),
                    );
                } else {
                    ui.set_motion_status(
                        if ui.get_ui_rtl() {
                            "اختر شريحة أخرى أو أضف قسماً أولاً"
                        } else {
                            "Choose a different slide or add a section first"
                        }
                        .into(),
                    );
                }
                return;
            }
            _ => {
                if !update(&ui, &state, false, |s| {
                    let i = s.index;
                    if matches!(action, "apply" | "all") {
                        let kind = ui.get_transition_kind().max(0) as u8;
                        // The corners belong to covering and uncovering.
                        let most = Transition::directions(kind).max(4) - 1;
                        let direction = ui.get_transition_direction().max(0) as u8;
                        return s.deck.set_transition(
                            i,
                            Transition {
                                kind,
                                direction: if direction > most { 0 } else { direction },
                                ms: duration(ui.get_transition_speed()),
                            },
                            action == "all",
                        );
                    }
                    let mut effects = s.current().motion.effects.clone();
                    effects.retain(|e| e.on_slide(s.current()));
                    if action != "add" {
                        ensure!(pos < effects.len(), "missing animation");
                    }
                    match action {
                        "up" | "down" | "drop" => {
                            let to = match action {
                                "up" => pos.saturating_sub(1),
                                "down" => pos + 1,
                                _ => ui.get_effect_drop().max(0) as usize,
                            }
                            .min(effects.len() - 1);
                            let e = effects.remove(pos);
                            effects.insert(to, e);
                            pos = to;
                        }
                        "remove" => {
                            effects.remove(pos);
                        }
                        "paint" => {
                            let from = effects[pos].target;
                            let to = s
                                .current()
                                .elements
                                .get(ui.get_paint_target() as usize)
                                .context("target")?
                                .id;
                            return s.deck.paint_animations(i, from, to);
                        }
                        "edit" | "add" => {
                            let target = if action == "add" {
                                s.selected.context("select an object")?
                            } else {
                                effects[pos].target
                            };
                            let trigger = match ui.get_effect_trigger() {
                                n if n > 0 => Some(
                                    s.current()
                                        .elements
                                        .get(n as usize - 1)
                                        .context("trigger")?
                                        .id,
                                ),
                                _ => None,
                            };
                            let effect = Effect {
                                target,
                                start: ui.get_effect_start() as u8,
                                ms: millis(ui.get_effect_length())?,
                                delay: millis(ui.get_effect_delay())?,
                                trigger,
                                ..chosen(&ui)?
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
                        if ui.get_ui_rtl() {
                            "تحقق من العنصر والوقت والمسار"
                        } else {
                            "Check the object, time and path"
                        }
                        .into(),
                    );
                    return;
                }
            }
        }
        let s = state.borrow();
        timeline(&ui, &s, pos);
        path_preview(&ui, &s);
    });
}

mod playback;
pub(super) use playback::Playback;

pub(super) fn blend(old: &Buffer, next: &Buffer, t: Transition, p: f32) -> Buffer {
    let mut result = next.clone();
    let w = next.width() as usize;
    let h = next.height() as usize;
    let a = old.as_slice();
    let b = next.as_slice();
    if let Some(travel) = t.travel(p) {
        // Whole pixels, so that the edges of the two meet.
        let shift = |[x, y]: [f32; 2]| {
            [
                (x * w as f32).round() as isize,
                (y * h as f32).round() as isize,
            ]
        };
        let (old_at, new_at) = (shift(travel.old), shift(travel.new));
        let at = |i: usize, [x, y]: [isize; 2]| {
            let u = (i % w).checked_add_signed(-x).filter(|u| *u < w)?;
            let v = (i / w).checked_add_signed(-y).filter(|v| *v < h)?;
            Some(v * w + u)
        };
        for (i, pixel) in result.make_mut_slice().iter_mut().enumerate() {
            let before = at(i, old_at).map(|j| a[j]);
            let after = at(i, new_at).map(|j| b[j]);
            let shown = if travel.old_above {
                before.or(after)
            } else {
                after.or(before)
            };
            if let Some(shown) = shown {
                *pixel = shown;
            }
        }
        return result;
    }
    let vertical = t.direction >= 2;
    let size = if vertical { h } else { w };
    let offset = (size as f32 * p) as usize;
    for (i, pixel) in result.make_mut_slice().iter_mut().enumerate() {
        let coord = if vertical { i / w } else { i % w };
        let reversed = !t.direction.is_multiple_of(2);
        let x = if reversed { size - 1 - coord } else { coord };
        match t.kind {
            7 => {
                // Shallow spiral, outer corners following the centre.
                let (dx, dy) = (
                    (i % w) as f32 / w as f32 - 0.5,
                    (i / w) as f32 / h as f32 - 0.5,
                );
                let turn = if reversed { -1. } else { 1. };
                let angle = turn * (p * std::f32::consts::PI).sin() * (1. - dx.hypot(dy)) * 1.5;
                let (sin, cos) = angle.sin_cos();
                let u = ((dx * cos - dy * sin + 0.5) * w as f32).clamp(0., (w - 1) as f32) as usize;
                let v = ((dx * sin + dy * cos + 0.5) * h as f32).clamp(0., (h - 1) as f32) as usize;
                let j = v * w + u;
                let mix = |a: u8, b: u8| (a as f32 * (1. - p) + b as f32 * p) as u8;
                pixel.r = mix(a[j].r, b[j].r);
                pixel.g = mix(a[j].g, b[j].g);
                pixel.b = mix(a[j].b, b[j].b);
                pixel.a = mix(a[j].a, b[j].a);
            }
            8 => {
                let split = ((1. - p) * size as f32) as usize;
                let (source, at) = if x < split {
                    (a, x * size / split.max(1))
                } else {
                    (b, (x - split) * size / (size - split).max(1))
                };
                let v = if reversed { size - 1 - at } else { at };
                *pixel = source[if vertical {
                    v * w + i % w
                } else {
                    i / w * w + v
                }];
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
