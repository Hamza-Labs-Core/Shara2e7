// SPDX-License-Identifier: MPL-2.0
//! What people do with lists. Nothing here changes a letter, so a caret stays
//! where it is, however long the numbers get.
use super::{Counts, DEEPEST, Mark};
use crate::edit::TextParagraph;
use std::ops::Range;

fn size(line: &TextParagraph) -> f32 {
    line.runs.first().map_or(18., |run| run.font_size)
}

fn set(line: &mut TextParagraph, mark: Mark) {
    let size = size(line);
    if line.list.mark() != mark {
        line.bullet_font = None;
    }
    line.list.set(mark, size);
}

/// Whether two marks are the same kind, wherever they start to count.
fn alike(one: Mark, other: Mark) -> bool {
    match (one, other) {
        (Mark::Number(one, _), Mark::Number(other, _)) => one == other,
        _ => one == other,
    }
}

/// Give all lines this mark, or none when they all have it.
pub fn toggle(lines: &mut [TextParagraph], mark: Mark) {
    let off = lines.iter().all(|line| alike(line.list.mark(), mark));
    for line in lines {
        if off {
            set(line, Mark::None);
        } else if !alike(line.list.mark(), mark) {
            set(line, mark);
        }
    }
}

/// Give all lines a sign, or none when they all have one. It is the sign of
/// the layout where that has one. Lines with another sign keep it.
pub fn bullets(lines: &mut [TextParagraph]) {
    let has = |line: &TextParagraph| matches!(line.list.mark(), Mark::Sign(_) | Mark::Other);
    let off = lines.iter().all(has);
    for line in lines {
        if off {
            set(line, Mark::None);
        } else if !has(line) && !line.list.as_level() {
            set(line, Mark::Sign('•'));
        }
    }
}

/// Put lines on a deeper level, or on a higher one. False when none can go.
pub fn deeper(lines: &mut [TextParagraph], more: bool) -> bool {
    let mut moved = false;
    for line in lines {
        let level = line.list.level();
        let next = if more {
            (level + 1).min(DEEPEST)
        } else {
            level.saturating_sub(1)
        };
        if next != level {
            line.list.set_level(next);
            moved = true;
        }
    }
    moved
}

/// Enter in an item without text: it goes one level up, and at the top it is
/// no item any more. False for any other line.
pub fn end_item(line: &mut TextParagraph) -> bool {
    if !line.list.shows() || !line.plain_text().is_empty() {
        return false;
    }
    if !deeper(std::slice::from_mut(line), false) {
        set(line, Mark::None);
    }
    true
}

/// The number that each line has. Lines without one have none.
pub fn numbers(lines: &[TextParagraph]) -> Vec<Option<u32>> {
    let mut counts = Counts::default();
    let number = |line: &TextParagraph| {
        let level = usize::from(line.list.level());
        counts.line(level);
        let Mark::Number(scheme, start) = line.list.mark() else {
            counts.stop(level);
            return None;
        };
        let text = !line.plain_text().trim().is_empty();
        text.then(|| counts.next(level, scheme.name(), start.map(u32::from)))
    };
    lines.iter().map(number).collect()
}

/// Let the numbered lines `on` count from `start`. The rest of their list
/// counts on from there.
pub fn begin_at(lines: &mut [TextParagraph], on: Range<usize>, start: u16) {
    let start = Some(start.clamp(1, 32_767));
    let Some(first) = on
        .clone()
        .find(|i| matches!(lines[*i].list.mark(), Mark::Number(..)))
    else {
        return;
    };
    let level = lines[first].list.level();
    let was = lines[first].list.mark();
    let Mark::Number(scheme, _) = was else { return };
    for (i, line) in lines.iter_mut().enumerate().skip(first) {
        // What is deeper is inside of an item.
        if line.list.level() > level {
            continue;
        }
        let same = line.list.level() == level
            && match line.list.mark() {
                Mark::Number(other, _) if on.contains(&i) => other == scheme,
                // One that starts by itself is another list.
                mark @ Mark::Number(other, own) => {
                    mark == was || (other == scheme && own.is_none())
                }
                _ => false,
            };
        if !same {
            break;
        }
        set(line, Mark::Number(scheme, start));
    }
}
