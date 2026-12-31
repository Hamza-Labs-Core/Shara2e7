// SPDX-License-Identifier: MPL-2.0
//! Where the boxes of a diagram go in its frame.
use super::{Family, SmartArt};
use crate::Box2;

/// What a part of the picture is, which also says how it is painted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// A filled box with a label.
    Node,
    /// A lighter box with what belongs to a label.
    Detail,
    Arrow,
    Line,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Part {
    pub mark: Mark,
    pub bounds: Box2,
    /// Degrees clockwise.
    pub turn: f32,
    /// The name of a ready-made shape.
    pub shape: &'static str,
    /// The labels in it, each with how far it stands below the first.
    pub lines: Vec<(usize, usize)>,
    pub size: f32,
}

/// The largest text that fits, from how wide letters are on average.
fn fit(lines: &[&str], w: f32, h: f32) -> f32 {
    let mut size = 40.;
    while size > 6. {
        let across = (w / (size * 0.56)).max(1.);
        let rows: f32 = lines
            .iter()
            .flat_map(|text| text.split('\n'))
            .map(|line| (line.chars().count() as f32 / across).ceil().max(1.))
            .sum();
        let word = lines
            .iter()
            .flat_map(|text| text.split_whitespace())
            .map(|word| word.chars().count())
            .max()
            .unwrap_or(0) as f32;
        if rows * size * 1.25 <= h && word <= across {
            break;
        }
        size -= 1.;
    }
    size
}

impl SmartArt {
    /// The parts of the picture in a frame of this size, from the back to the
    /// front.
    pub(crate) fn parts(&self, w: f32, h: f32) -> Vec<Part> {
        let mut parts = match self.family {
            Family::Hierarchy => self.tree(w, h),
            Family::List => self.rows(w, h),
            Family::Process => self.steps(w, h),
            Family::Cycle => self.ring(w, h),
        };
        for part in &mut parts {
            // Arabic begins at the right, and so does the picture.
            if self.rtl {
                part.bounds.x = w - part.bounds.x - part.bounds.w;
                part.turn = match (part.mark, part.turn) {
                    (Mark::Arrow, turn) => (180. - turn).rem_euclid(360.),
                    (_, turn) => turn,
                };
            }
        }
        // Boxes of one kind have text of one size.
        for mark in [Mark::Node, Mark::Detail] {
            let size = parts
                .iter()
                .filter(|p| p.mark == mark)
                .map(|p| {
                    let lines: Vec<&str> = p
                        .lines
                        .iter()
                        .map(|(i, _)| self.nodes[*i].text.as_str())
                        .collect();
                    fit(&lines, p.bounds.w * 0.86, p.bounds.h * 0.84)
                })
                .fold(40f32, f32::min);
            for part in parts.iter_mut().filter(|p| p.mark == mark) {
                part.size = size;
            }
        }
        parts
    }

    /// The first labels, each with all that belongs to it.
    fn roots(&self) -> Vec<std::ops::Range<usize>> {
        let mut roots = vec![];
        let mut at = 0;
        while at < self.nodes.len() {
            let branch = self.branch(at);
            at = branch.end;
            roots.push(branch);
        }
        roots
    }

    fn lines(&self, range: std::ops::Range<usize>) -> Vec<(usize, usize)> {
        range.map(|i| (i, self.nodes[i].level)).collect()
    }

    fn tree(&self, w: f32, h: f32) -> Vec<Part> {
        let n = self.nodes.len();
        let mut centers = vec![0f32; n];
        let mut leaves = 0;
        // A label stands above the middle of what belongs to it. Those come
        // later in the outline, so go through it from the end.
        let ends: Vec<_> = (0..n).map(|i| self.branch(i).end).collect();
        for (i, end) in ends.iter().enumerate() {
            if *end == i + 1 {
                centers[i] = leaves as f32 + 0.5;
                leaves += 1;
            }
        }
        let below = |i: usize| {
            (i + 1..ends[i])
                .filter(|j| self.nodes[*j].level == self.nodes[i].level + 1)
                .collect::<Vec<_>>()
        };
        for i in (0..n).rev() {
            let children = below(i);
            if let (Some(first), Some(last)) = (children.first(), children.last()) {
                centers[i] = (centers[*first] + centers[*last]) / 2.;
            }
        }
        let slot = w / leaves.max(1) as f32;
        let row = h / self.depth() as f32;
        let height = row * 0.6;
        let width = (slot * 0.88).min(height * 3.2);
        let top = |level: usize| row * level as f32 + (row - height) / 2.;
        let line = |x: f32, y: f32, w: f32, h: f32| Part {
            mark: Mark::Line,
            bounds: Box2::new(x, y, w, h),
            turn: 0.,
            shape: "line",
            lines: vec![],
            size: 0.,
        };
        let mut parts = vec![];
        for i in 0..n {
            let children = below(i);
            let (Some(first), Some(last)) = (children.first(), children.last()) else {
                continue;
            };
            let from = top(self.nodes[i].level) + height;
            let to = top(self.nodes[i].level + 1);
            let middle = (from + to) / 2.;
            parts.push(line(centers[i] * slot, from, 0., middle - from));
            if first != last {
                let (left, right) = (centers[*first] * slot, centers[*last] * slot);
                parts.push(line(left, middle, right - left, 0.));
            }
            for child in children {
                parts.push(line(centers[child] * slot, middle, 0., to - middle));
            }
        }
        for (i, node) in self.nodes.iter().enumerate() {
            parts.push(Part {
                mark: Mark::Node,
                bounds: Box2::new(
                    centers[i] * slot - width / 2.,
                    top(node.level),
                    width,
                    height,
                ),
                turn: 0.,
                shape: "roundRect",
                lines: vec![(i, 0)],
                size: 0.,
            });
        }
        parts
    }

    fn rows(&self, w: f32, h: f32) -> Vec<Part> {
        let roots = self.roots();
        let row = h / roots.len() as f32;
        let height = row * 0.86;
        let split = roots.iter().any(|root| root.len() > 1);
        let width = if split { w * 0.36 } else { w };
        let mut parts = vec![];
        for (i, root) in roots.into_iter().enumerate() {
            let y = row * i as f32 + (row - height) / 2.;
            if split {
                parts.push(Part {
                    mark: Mark::Detail,
                    bounds: Box2::new(width, y + height * 0.06, w - width, height * 0.88),
                    turn: 0.,
                    shape: "rect",
                    lines: self
                        .lines(root.start + 1..root.end)
                        .into_iter()
                        .map(|(i, level)| (i, level - 1))
                        .collect(),
                    size: 0.,
                });
            }
            parts.push(Part {
                mark: Mark::Node,
                bounds: Box2::new(0., y, width, height),
                turn: 0.,
                shape: "roundRect",
                lines: vec![(root.start, 0)],
                size: 0.,
            });
        }
        parts
    }

    fn steps(&self, w: f32, h: f32) -> Vec<Part> {
        let roots = self.roots();
        let count = roots.len();
        // Long processes go on in the next row, back the other way.
        let across = if count <= 5 {
            count
        } else {
            (count as f32).sqrt().ceil().max(3.) as usize
        };
        let down = count.div_ceil(across);
        let (slot, row) = (w / across as f32, h / down as f32);
        let gap = if across > 1 { slot * 0.26 } else { 0. };
        // The gap after the last box of a row would leave it off the middle.
        let width = (w - gap * (across - 1) as f32) / across as f32;
        let height = (row * if down > 1 { 0.7 } else { 0.9 }).min(width * 1.2);
        let place = |i: usize| {
            let (r, c) = (i / across, i % across);
            let c = if r % 2 == 1 { across - 1 - c } else { c };
            (
                c as f32 * (width + gap),
                r as f32 * row + (row - height) / 2.,
            )
        };
        let mut parts = vec![];
        for (i, root) in roots.into_iter().enumerate() {
            let (x, y) = place(i);
            if i + 1 < count {
                let (nx, ny) = place(i + 1);
                let turned = ny > y;
                let room = if turned { ny - y - height } else { gap };
                let long = room * 0.7;
                let wide = (long * 1.1).min(height * 0.5);
                let (cx, cy, turn) = if turned {
                    (x + width / 2., y + height + room / 2., 90.)
                } else if nx > x {
                    (x + width + gap / 2., y + height / 2., 0.)
                } else {
                    (x - gap / 2., y + height / 2., 180.)
                };
                parts.push(arrow(cx, cy, long, wide, turn));
            }
            parts.push(Part {
                mark: Mark::Node,
                bounds: Box2::new(x, y, width, height),
                turn: 0.,
                shape: "roundRect",
                lines: self.lines(root),
                size: 0.,
            });
        }
        parts
    }

    fn ring(&self, w: f32, h: f32) -> Vec<Part> {
        use std::f32::consts::{FRAC_PI_2, TAU};
        let roots = self.roots();
        let count = roots.len();
        let n = count as f32;
        let width = if count == 1 {
            w * 0.6
        } else {
            (w * 0.34).min(w * 1.5 / n)
        };
        let height = if count == 1 {
            h * 0.6
        } else {
            (h * 0.28).min(h * 1.3 / n)
        };
        let (rx, ry) = ((w - width) / 2., (h - height) / 2.);
        let point = |k: f32| {
            let a = TAU * k / n - FRAC_PI_2;
            if count == 1 {
                (w / 2., h / 2.)
            } else {
                (w / 2. + rx * a.cos(), h / 2. + ry * a.sin())
            }
        };
        let mut parts = vec![];
        for (i, root) in roots.into_iter().enumerate() {
            let k = i as f32;
            let (x, y) = point(k);
            if count > 1 {
                let (cx, cy) = point(k + 0.5);
                let (ahead, behind) = (point(k + 0.55), point(k + 0.45));
                let turn = (ahead.1 - behind.1)
                    .atan2(ahead.0 - behind.0)
                    .to_degrees()
                    .rem_euclid(360.);
                let next = point(k + 1.);
                let apart = (next.0 - x).hypot(next.1 - y);
                let long = (apart * 0.18).min(height * 0.7).min(width * 0.4);
                parts.push(arrow(cx, cy, long, long * 1.1, turn));
            }
            parts.push(Part {
                mark: Mark::Node,
                bounds: Box2::new(x - width / 2., y - height / 2., width, height),
                turn: 0.,
                shape: "roundRect",
                lines: self.lines(root),
                size: 0.,
            });
        }
        parts
    }
}

fn arrow(cx: f32, cy: f32, long: f32, wide: f32, turn: f32) -> Part {
    let (long, wide) = (long.max(1.), wide.max(1.));
    Part {
        mark: Mark::Arrow,
        bounds: Box2::new(cx - long / 2., cy - wide / 2., long, wide),
        turn,
        shape: "rightArrow",
        lines: vec![],
        size: 0.,
    }
}
