// SPDX-License-Identifier: MPL-2.0
//! Diagrams are ordinary shapes and attached lines from the first edit.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Diagram {
    Process,
    Cycle,
    Tree,
    List,
}

fn right_to_left(p: &TextParagraph) -> bool {
    p.rtl
        || p.runs.iter().any(|r| {
            r.text.chars().any(|c| {
                matches!(
                    c,
                    '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'
                )
            })
        })
}

impl DeckSession {
    /// Replace a text shape, or start with three sample labels on an empty selection.
    pub fn diagram(
        &mut self,
        index: usize,
        source: Option<u64>,
        kind: Diagram,
        ui_rtl: bool,
    ) -> Result<u64> {
        let slide = self.slide(index).context("missing slide")?;
        let mut rtl = slide.elements.iter().any(|el| match &el.kind {
            ElementKind::Shape { paragraphs, .. } => paragraphs.iter().any(right_to_left),
            _ => false,
        });
        let mut labels = vec![];
        if let Some(id) = source {
            let el = slide.element(id).context("missing list")?;
            ensure!(el.groups.is_empty(), "choose an ungrouped text shape");
            let ElementKind::Shape { paragraphs, .. } = &el.kind else {
                bail!("choose a list")
            };
            for p in paragraphs {
                let text = p.plain_text();
                for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
                    ensure!(labels.len() < 12, "diagram item limit");
                    labels.push((line.to_owned(), p.list.level()));
                }
            }
            ensure!(labels.len() >= 2, "choose at least two items");
        } else {
            rtl |= ui_rtl;
            for i in 1..=3 {
                labels.push((format!("{} {i}", if ui_rtl { "عنصر" } else { "Item" }), 0));
            }
        }
        let (w, h) = (self.width, self.height);
        let n = labels.len();
        let count = n as f32;
        // A flat list has a root followed by siblings. For indented lists,
        // attach each child to the closest preceding shallower item.
        let mut parents = vec![0; n];
        let mut depths = vec![0usize; n];
        for i in 1..n {
            parents[i] = (0..i)
                .rev()
                .find(|&j| labels[j].1 < labels[i].1)
                .unwrap_or(0);
            depths[i] = depths[parents[i]] + 1;
        }
        let rows = (1 + depths.iter().max().copied().unwrap_or_default()) as f32;
        self.together(|deck| {
            if let Some(id) = source {
                deck.delete_element(index, id)?;
            }
            let mut nodes = Vec::with_capacity(n);
            for (i, (text, _)) in labels.into_iter().enumerate() {
                let k = i as f32;
                // Centres and sizes as fractions of the slide.
                let (x, y, bw, bh) = match kind {
                    Diagram::Process => (0.05 + 0.9 * (k + 0.5) / count, 0.55, 0.72 / count, 0.18),
                    Diagram::Cycle => {
                        let a = std::f32::consts::TAU * k / count;
                        (
                            0.5 - 0.34 * a.cos(),
                            0.54 - 0.32 * a.sin(),
                            (1.28 / count).min(0.22),
                            (1.2 / count).min(0.16),
                        )
                    }
                    Diagram::List => (
                        0.38 + 0.24 * k / (count - 1.),
                        0.16 + 0.78 * (k + 0.5) / count,
                        0.56,
                        0.6 / count,
                    ),
                    Diagram::Tree => {
                        let same = |d: &&usize| **d == depths[i];
                        let cols = depths.iter().filter(same).count() as f32;
                        let col = depths[..i].iter().filter(same).count() as f32;
                        (
                            0.05 + 0.9 * (col + 0.5) / cols,
                            0.12 + 0.82 * (depths[i] as f32 + 0.5) / rows,
                            (0.74 / cols).min(0.3),
                            (0.55 / rows).min(0.16),
                        )
                    }
                };
                let x = if rtl { 1. - x } else { x };
                let bounds = Box2::new((x - bw / 2.) * w, (y - bh / 2.) * h, bw * w, bh * h);
                let size = (bounds.h * 0.45).clamp(8., 24.);
                let mut paragraph = TextParagraph::plain(text, size, rtl);
                paragraph.align = TextAlign::Center;
                nodes.push(deck.add_element(
                    index,
                    bounds,
                    ElementKind::Shape {
                        shape: ShapeKind::RoundRect,
                        paragraphs: vec![paragraph],
                        fill: Some([231, 240, 253, 255]),
                        stroke: Some(([38, 134, 235, 255], 2.)),
                    },
                )?);
            }
            deck.set_text_frame(index, &nodes, |frame| {
                frame.anchor = Anchor::Middle;
                frame.fit = Fit::SHRINK;
                frame.margins = [38100, 19050, 38100, 19050];
            })?;
            for i in 1..n {
                let from = if kind == Diagram::Tree {
                    parents[i]
                } else {
                    i - 1
                };
                deck.connect(index, nodes[from], nodes[i], Route::Straight, rtl)?;
            }
            if kind == Diagram::Cycle {
                deck.connect(index, nodes[n - 1], nodes[0], Route::Straight, rtl)?;
            }
            Ok(nodes[0])
        })
    }
}
