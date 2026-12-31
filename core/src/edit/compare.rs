// SPDX-License-Identifier: MPL-2.0
//! A review is a set of proposed edits, never part of a saved package.
//! References into the live session use stable ids, not positions that
//! earlier decisions may have invalidated.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    InsertSlide,
    RemoveSlide,
    MoveSlide,
    Notes,
    Visibility,
    MasterGraphics,
    Backdrop,
    Timing,
    InsertObject,
    RemoveObject,
    MoveObject,
    Text,
    Object,
}
use Kind::*;
#[derive(Clone, Debug)]
pub struct Change {
    pub kind: Kind,
    pub slide: usize,
    pub object: Option<usize>,
    pub before: String,
    pub after: String,
    target: Option<u64>,
    item: Option<u64>,
    source: usize,
}
pub struct Review {
    other: DeckSession,
    changes: Vec<Change>,
    slides: Vec<Option<u64>>,
    objects: Vec<Vec<Option<u64>>>,
}
fn normalized(mut s: String, ignore: bool) -> String {
    if ignore {
        s.retain(|c| !crate::find::is_mark(c));
    }
    s
}
fn content(el: &SlideElement) -> String {
    let paragraphs = |p: &[TextParagraph]| {
        p.iter()
            .map(TextParagraph::plain_text)
            .collect::<Vec<_>>()
            .join("\n")
    };
    match &el.kind {
        ElementKind::Shape { paragraphs: p, .. } => paragraphs(p),
        ElementKind::Table { rows, .. } => rows
            .iter()
            .flat_map(|r| &r.cells)
            .map(|c| paragraphs(&c.paragraphs))
            .collect::<Vec<_>>()
            .join(" | "),
        ElementKind::Image { alt, .. } => alt.clone(),
        ElementKind::Kept { name, .. } => name.clone(),
        ElementKind::Chart(_) | ElementKind::SmartArt(_) => el
            .regions
            .iter()
            .map(|r| r.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
    }
}
fn label(s: &EditableSlide) -> String {
    s.elements
        .iter()
        .map(content)
        .find(|s| !s.trim().is_empty())
        .unwrap_or_else(|| s.notes.clone())
}
fn short(s: &str) -> String {
    s.chars().take(140).collect()
}
fn remove_marks(el: &mut SlideElement) {
    let clean = |p: &mut TextParagraph| {
        for run in &mut p.runs {
            run.text.retain(|c| !crate::find::is_mark(c));
        }
    };
    match &mut el.kind {
        ElementKind::Shape { paragraphs, .. } => paragraphs.iter_mut().for_each(clean),
        ElementKind::Table { rows, .. } => rows
            .iter_mut()
            .flat_map(|r| &mut r.cells)
            .flat_map(|c| &mut c.paragraphs)
            .for_each(clean),
        _ => (),
    }
}
fn same(a: &SlideElement, b: &SlideElement, ignore: bool) -> bool {
    let clean = |el: &SlideElement| {
        let mut el = el.clone();
        el.id = 0;
        el.groups.clear();
        el.group_info.clear();
        el.odp_node = None;
        el.regions = Default::default();
        if ignore {
            remove_marks(&mut el);
        }
        el
    };
    clean(a) == clean(b)
}
struct Pairing {
    old: Vec<Option<usize>>,
    removed: Vec<usize>,
    moved: HashSet<usize>,
}
// Match content first (including across formats), then use the package id
// for edited text. Keep duplicate keys in their original relative order.
fn pair(before: Vec<(String, String)>, after: Vec<(String, String)>) -> Pairing {
    let mut old = vec![None; after.len()];
    let mut used = vec![false; before.len()];
    for pass in 0..2 {
        let mut keys: HashMap<&str, VecDeque<usize>> = HashMap::new();
        for (i, (words, id)) in before.iter().enumerate() {
            let key = if pass == 0 { words } else { id };
            if !used[i] && !key.is_empty() {
                keys.entry(key).or_default().push_back(i);
            }
        }
        for (i, (words, id)) in after.iter().enumerate() {
            let key = if pass == 0 { words } else { id };
            if old[i].is_none()
                && let Some(at) = keys.get_mut(key.as_str()).and_then(VecDeque::pop_front)
            {
                old[i] = Some(at);
                used[at] = true;
            }
        }
    }
    for (i, slot) in old.iter_mut().enumerate().take(used.len()) {
        if slot.is_none()
            && !used[i]
            && (before[i].1.is_empty() || after[i].1.is_empty() || before.len() == after.len())
        {
            *slot = Some(i);
            used[i] = true;
        }
    }
    // The longest increasing subsequence stays put. A single insertion
    // therefore does not label every following item as a move.
    let mut tails: Vec<usize> = vec![];
    let mut prev = vec![None; old.len()];
    let mut moved = HashSet::new();
    for (i, at) in old.iter().enumerate() {
        if at.is_none() {
            continue;
        }
        moved.insert(i);
        let k = tails.partition_point(|&j| old[j] < *at);
        if k > 0 {
            prev[i] = Some(tails[k - 1]);
        }
        if k == tails.len() {
            tails.push(i)
        } else {
            tails[k] = i
        }
    }
    let mut next = tails.last().copied();
    while let Some(i) = next {
        moved.remove(&i);
        next = prev[i];
    }
    let removed = (0..used.len()).filter(|&i| !used[i]).collect();
    Pairing {
        old,
        removed,
        moved,
    }
}
fn position(ids: &[Option<u64>], index: usize, live: impl Iterator<Item = u64>) -> usize {
    let positions: HashMap<_, _> = live.enumerate().map(|(i, id)| (id, i)).collect();
    ids[..index]
        .iter()
        .rev()
        .flatten()
        .find_map(|id| positions.get(id))
        .map_or(0, |i| i + 1)
}
impl Review {
    pub fn new(current: &DeckSession, other: DeckSession, ignore: bool) -> Self {
        let keys = |d: &DeckSession| {
            d.slides
                .iter()
                .map(|s| {
                    (
                        normalized(label(s), ignore),
                        s.origin.get().map(|o| o.path.clone()).unwrap_or_default(),
                    )
                })
                .collect()
        };
        let pairs = pair(keys(current), keys(&other));
        let slides: Vec<_> = pairs
            .old
            .iter()
            .map(|at| at.map(|i| current.slides[i].id))
            .collect();
        let mut changes = vec![];
        let mut objects = vec![vec![]; other.slide_count()];
        for (j, b) in other.slides.iter().enumerate() {
            let base = Change {
                kind: InsertSlide,
                slide: j,
                source: j,
                object: None,
                target: slides[j],
                item: None,
                before: String::new(),
                after: String::new(),
            };
            let Some(i) = pairs.old[j] else {
                changes.push(Change {
                    after: short(&label(b)),
                    ..base
                });
                continue;
            };
            let a = &current.slides[i];
            if pairs.moved.contains(&j) {
                changes.push(Change {
                    kind: MoveSlide,
                    before: (i + 1).to_string(),
                    after: (j + 1).to_string(),
                    ..base.clone()
                });
            }
            if normalized(a.notes.clone(), ignore) != normalized(b.notes.clone(), ignore) {
                changes.push(Change {
                    kind: Notes,
                    before: short(&a.notes),
                    after: short(&b.notes),
                    ..base.clone()
                });
            }
            for (kind, was, now) in [
                (Visibility, a.hidden, b.hidden),
                (
                    MasterGraphics,
                    a.hide_master_graphics,
                    b.hide_master_graphics,
                ),
            ] {
                if was != now {
                    changes.push(Change {
                        kind,
                        before: was.to_string(),
                        after: now.to_string(),
                        ..base.clone()
                    });
                }
            }
            if a.background != b.background || a.background_fill != b.background_fill {
                let swatch = |[r, g, b, _]: [u8; 4]| format!("#{r:02X}{g:02X}{b:02X}");
                changes.push(Change {
                    kind: Backdrop,
                    before: swatch(a.background),
                    after: swatch(b.background),
                    ..base.clone()
                });
            }
            if a.fade != b.fade
                || a.advance_ms != b.advance_ms
                || a.motion.transition != b.motion.transition
            {
                let time = |s: &EditableSlide| {
                    let ms = s.motion.transition.ms;
                    s.advance_ms
                        .map_or_else(|| format!("{ms} ms"), |at| format!("{ms} ms · {at} ms"))
                };
                changes.push(Change {
                    kind: Timing,
                    before: time(a),
                    after: time(b),
                    ..base.clone()
                });
            }
            let keys = |s: &EditableSlide| {
                s.elements
                    .iter()
                    .map(|el| {
                        let words = normalized(content(el), ignore);
                        let key = if words.is_empty() {
                            format!("{:?} {:?}", std::mem::discriminant(&el.kind), el.bounds)
                        } else {
                            words
                        };
                        (
                            key,
                            el.origin
                                .get()
                                .map(|o| o.number.clone())
                                .unwrap_or_default(),
                        )
                    })
                    .collect()
            };
            let matched = pair(keys(a), keys(b));
            objects[j] = matched
                .old
                .iter()
                .map(|at| at.map(|i| a.elements[i].id))
                .collect();
            for (n, new) in b.elements.iter().enumerate() {
                let mut change = Change {
                    kind: InsertObject,
                    object: Some(n),
                    item: objects[j][n],
                    after: short(&content(new)),
                    ..base.clone()
                };
                if let Some(k) = matched.old[n] {
                    let old = &a.elements[k];
                    change.before = short(&content(old));
                    let reordered = matched.moved.contains(&n);
                    if reordered {
                        changes.push(Change {
                            kind: MoveObject,
                            before: (k + 1).to_string(),
                            after: (n + 1).to_string(),
                            ..change.clone()
                        });
                    }
                    if same(old, new, ignore) {
                        continue;
                    }
                    change.kind =
                        if normalized(content(old), ignore) != normalized(content(new), ignore) {
                            Text
                        } else {
                            Object
                        };
                    if old.bounds != new.bounds && change.kind == Object {
                        let rect =
                            |b: Box2| format!("{:.1}, {:.1} · {:.1} × {:.1}", b.x, b.y, b.w, b.h);
                        change.before = rect(old.bounds);
                        change.after = rect(new.bounds);
                    }
                }
                changes.push(change);
            }
            for k in matched.removed {
                let el = &a.elements[k];
                changes.push(Change {
                    kind: RemoveObject,
                    item: Some(el.id),
                    object: Some(k),
                    before: short(&content(el)),
                    ..base.clone()
                });
            }
        }
        for i in pairs.removed {
            let a = &current.slides[i];
            changes.push(Change {
                kind: RemoveSlide,
                slide: i,
                object: None,
                source: 0,
                target: Some(a.id),
                item: None,
                before: short(&label(a)),
                after: String::new(),
            });
        }
        Self {
            other,
            changes,
            slides,
            objects,
        }
    }
    pub fn changes(&self) -> &[Change] {
        &self.changes
    }

    /// A refusal leaves the presentation intact. An acceptance commits
    /// through the same bounded, atomic undo step as an ordinary edit.
    pub fn accept(&mut self, deck: &mut DeckSession, number: usize) -> Result<usize> {
        let c = self.changes.get(number).context("unknown change")?;
        let j = c.source;
        let from = &self.other.slides[j];
        let index = deck.slides.iter().position(|s| Some(s.id) == c.target);
        if c.kind == InsertSlide {
            let at = position(&self.slides, j, deck.slides.iter().map(|s| s.id));
            let mut slide = from.clone();
            slide.opened = None;
            deck.together(|d| {
                let end = d.slide_count();
                d.arrive(
                    end - 1,
                    "slides",
                    vec![slide],
                    &self.other.group_origins,
                    (0., 0.),
                    false,
                )?;
                d.move_slide(end, at)
            })?;
            self.slides[j] = Some(deck.slides[at].id);
            return Ok(at);
        }
        let i = index.context("missing slide")?;
        deck.together(|d| {
            match c.kind {
                RemoveSlide => d.delete_slide(i)?,
                MoveSlide => {
                    let at = position(
                        &self.slides,
                        j,
                        d.slides
                            .iter()
                            .filter(|s| Some(s.id) != c.target)
                            .map(|s| s.id),
                    );
                    d.move_slide(i, at)?;
                    return Ok(at);
                }
                Notes => {
                    d.set_slide_notes(i, from.notes.clone())?;
                    d.slides[i]
                        .formatted_notes
                        .clone_from(&from.formatted_notes);
                }
                Visibility => d.set_slide_hidden(i, from.hidden)?,
                MasterGraphics => d.slides[i].hide_master_graphics = from.hide_master_graphics,
                Backdrop => {
                    d.set_background(
                        i,
                        from.background_fill
                            .clone()
                            .unwrap_or(Background::Solid(from.background)),
                        false,
                    )?;
                }
                Timing => {
                    d.set_transition(i, from.motion.transition, false)?;
                    let slide = &mut d.slides[i];
                    slide.fade = from.fade;
                    slide.advance_ms = from.advance_ms;
                }
                _ => {
                    let n = c.object.context("missing object")?;
                    let slide = &mut d.slides[i];
                    let previous = slide.elements.iter().position(|e| Some(e.id) == c.item);
                    let mut at = previous.unwrap_or(slide.elements.len());
                    ensure!(
                        previous.is_some() || c.kind == InsertObject,
                        "missing object"
                    );
                    let old = previous.map(|k| slide.elements.remove(k));
                    if c.kind == RemoveObject {
                        let id = c.item.context("missing object")?;
                        let previous = slide.motion.effects.len();
                        slide.motion.effects.retain(|e| e.target != id);
                        slide.motion.changed_effects |= previous != slide.motion.effects.len();
                        slide.fit_paint_order();
                        slide.tidy_groups();
                        return Ok(i);
                    }
                    if matches!(c.kind, InsertObject | MoveObject) {
                        at = position(&self.objects[j], n, slide.elements.iter().map(|e| e.id));
                    }
                    if c.kind == MoveObject {
                        slide.fit_paint_order();
                        slide.elements.insert(at, old.context("missing object")?);
                        slide.fit_paint_order();
                        return Ok(i);
                    }
                    let mut el = from.elements[n].clone();
                    el.groups.clear();
                    el.group_info.clear();
                    el.odp_node = None;
                    if let Some(was) = &old {
                        el.groups.clone_from(&was.groups);
                        el.group_info.clone_from(&was.group_info);
                    }
                    let ids = from
                        .elements
                        .iter()
                        .zip(&self.objects[j])
                        .filter_map(|(el, id)| Some((el.id, (*id)?)))
                        .collect();
                    ready::remap(std::slice::from_mut(&mut el), &ids);
                    let link = |h: &mut Option<Hyperlink>| {
                        if let Some(Hyperlink::Slide(id)) = h {
                            *h = Some(
                                self.other
                                    .slides
                                    .iter()
                                    .position(|s| s.id == *id)
                                    .and_then(|at| self.slides[at])
                                    .map_or(Hyperlink::Removed, Hyperlink::Slide),
                            );
                        }
                    };
                    link(&mut el.hyperlink);
                    if let ElementKind::Shape { paragraphs, .. } = &mut el.kind {
                        for run in paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
                            link(&mut run.hyperlink);
                        }
                    }
                    let id = d.add(i, el)?;
                    let slide = &mut d.slides[i];
                    let mut added = slide.pop_element().context("missing object")?;
                    added.id = c.item.unwrap_or(id);
                    self.objects[j][n] = Some(added.id);
                    slide.elements.insert(at, added);
                    slide.fit_paint_order();
                }
            }
            Ok(i.min(d.slide_count() - 1))
        })
    }
}
