// SPDX-License-Identifier: MPL-2.0
//! Find and replace in the text and the notes of all slides.
use super::{
    DeckSession, EditableSlide, ElementKind, MAX_DECK_TEXT_BYTES, MAX_SLIDE_BODY_TEXT_BYTES,
    MAX_SLIDE_GLYPHS, MAX_SLIDE_NOTES_BYTES, SlideElement, TextParagraph, validate_paragraphs,
};
use crate::find::{Find, Needle};
use anyhow::{Context, Result, ensure};
use std::ops::Range;

/// Where on a slide some text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Spot {
    /// In an object, by its id.
    Shape(u64),
    /// In a table: its id, row and column.
    Cell(u64, usize, usize),
    ReadOnly(u64, crate::find::Source),
    /// Index in the rendered slide’s marks, without an editable object.
    Rendered(usize),
    Notes,
}

/// Text that was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub slide: usize,
    pub spot: Spot,
    /// The paragraph of the object; notes are one text.
    pub paragraph: usize,
    pub range: Range<usize>,
}

pub(super) fn lines(slide: &EditableSlide) -> impl Iterator<Item = (Spot, &[TextParagraph])> {
    slide.elements.iter().flat_map(element_lines)
}

fn element_lines(el: &SlideElement) -> impl Iterator<Item = (Spot, &[TextParagraph])> {
    let one = match &el.kind {
        ElementKind::Shape { paragraphs, .. } => Some((Spot::Shape(el.id), &paragraphs[..])),
        _ => None,
    };
    let rows = match &el.kind {
        ElementKind::Table { rows, .. } => &rows[..],
        _ => &[],
    };
    let cells = rows.iter().enumerate().flat_map(move |(r, row)| {
        let cells = row.cells.iter().enumerate();
        cells.map(move |(c, cell)| (Spot::Cell(el.id, r, c), &cell.paragraphs[..]))
    });
    one.into_iter().chain(cells)
}

fn lines_mut(slide: &mut EditableSlide, spot: Spot) -> Option<&mut Vec<TextParagraph>> {
    let (Spot::Shape(id) | Spot::Cell(id, ..)) = spot else {
        return None;
    };
    let el = slide.elements.iter_mut().find(|el| el.id == id)?;
    match (&mut el.kind, spot) {
        (ElementKind::Shape { paragraphs, .. }, Spot::Shape(_)) => Some(paragraphs),
        (ElementKind::Table { rows, .. }, Spot::Cell(_, r, c)) => {
            Some(&mut rows.get_mut(r)?.cells.get_mut(c)?.paragraphs)
        }
        _ => None,
    }
}

/// Put text in place of a part of a paragraph. It looks like the first letter
/// of what it replaces, and the runs around it stay as they are.
fn swap(paragraph: &mut TextParagraph, range: &Range<usize>, with: &str) {
    // The same text again would only lose the look of its later letters.
    if paragraph.plain_text().get(range.clone()) == Some(with) {
        return;
    }
    let mut from = 0;
    let mut with = Some(with);
    for run in &mut paragraph.runs {
        let end = from + run.text.len();
        if from < range.end && range.start < end {
            let part = range.start.max(from) - from..range.end.min(end) - from;
            run.origin = run.origin.as_text();
            run.text.replace_range(part, with.take().unwrap_or(""));
        }
        from = end;
    }
    // A field may have no cached text and still expand on the slide.
    let keep = |run: &super::TextRun| !run.text.is_empty() || run.origin.is_field();
    if paragraph.runs.iter().any(keep) {
        paragraph.runs.retain(keep);
    } else {
        paragraph.runs.truncate(1);
    }
}

/// What is typed in one line goes into one paragraph.
fn one_line(text: &str) -> String {
    text.replace(['\r', '\n', '\u{b}'], " ")
}

impl crate::Deck {
    /// Search the slides as drawn, including those that cannot be imported.
    pub fn find(&self, find: &Find) -> Vec<Found> {
        let Some(needle) = Needle::new(find) else {
            return vec![];
        };
        let mut found = Vec::new();
        for slide in 0..self.len() {
            let Some(page) = self.slide(slide) else {
                continue;
            };
            for (index, mark) in page.marks(find).into_iter().enumerate() {
                found.push(Found {
                    slide,
                    spot: Spot::Rendered(index),
                    paragraph: 0,
                    range: mark.start..mark.end,
                });
            }
            found.extend(needle.places(&page.notes).into_iter().map(|range| Found {
                slide,
                spot: Spot::Notes,
                paragraph: 0,
                range,
            }));
        }
        found
    }
}

impl DeckSession {
    /// Changes with every edit, and comes back with undo.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// All places of some text, slide by slide; on each slide first the
    /// objects from back to front, then the notes.
    pub fn find(&self, find: &Find) -> Vec<Found> {
        let Some(needle) = Needle::new(find) else {
            return vec![];
        };
        let mut out = vec![];
        for (index, slide) in self.slides.iter().enumerate() {
            let mut add = |spot, paragraph, text: &str| {
                out.extend(needle.places(text).into_iter().map(|range| Found {
                    slide: index,
                    spot,
                    paragraph,
                    range,
                }));
            };
            for el in &slide.elements {
                for (i, region) in el.regions.iter().enumerate() {
                    add(Spot::ReadOnly(el.id, region.source), i, &region.text);
                }
                for (spot, paragraphs) in element_lines(el) {
                    for (i, p) in paragraphs.iter().enumerate() {
                        add(spot, i, &p.plain_text());
                    }
                }
            }
            add(Spot::Notes, 0, &slide.notes);
        }
        out
    }

    /// Project imported text into the current placement of its object.
    pub fn read_only_area(&self, found: &Found) -> Option<crate::Box2> {
        let Spot::ReadOnly(id, _) = found.spot else {
            return None;
        };
        let el = self
            .slide(found.slide)?
            .elements
            .iter()
            .find(|e| e.id == id)?;
        let region = el.regions.get(found.paragraph)?;
        let b = el.bounds;
        let r = region.relative;
        if el.rotation_deg != 0. || el.flip != Default::default() {
            return Some(b);
        }
        Some(crate::Box2::new(
            b.x + b.w * r.x,
            b.y + b.h * r.y,
            b.w * r.w,
            b.h * r.h,
        ))
    }

    /// The paragraph, or the notes, something was found in.
    pub fn text_around(&self, found: &Found) -> Option<String> {
        let slide = self.slide(found.slide)?;
        if let Spot::ReadOnly(id, _) = found.spot {
            return Some(
                slide
                    .elements
                    .iter()
                    .find(|e| e.id == id)?
                    .regions
                    .get(found.paragraph)?
                    .text
                    .clone(),
            );
        }
        if found.spot == Spot::Notes {
            return Some(slide.notes.clone());
        }
        let (_, paragraphs) = lines(slide).find(|(spot, _)| *spot == found.spot)?;
        Some(paragraphs.get(found.paragraph)?.plain_text())
    }

    /// Replace one place. It has to be found there still.
    pub fn replace(&mut self, find: &Find, found: &Found, with: &str) -> Result<()> {
        ensure!(
            !matches!(found.spot, Spot::ReadOnly(..) | Spot::Rendered(_)),
            "read-only text"
        );
        let needle = Needle::new(find).context("nothing to find")?;
        let text = self.text_around(found).context("text not found")?;
        ensure!(
            needle.places(&text).contains(&found.range),
            "text not found"
        );
        self.put(std::slice::from_ref(found), &one_line(with))
    }

    /// Replace all places as one step, and say how many there were.
    pub fn replace_all(&mut self, find: &Find, with: &str) -> Result<usize> {
        let mut found = self.find(find);
        found.retain(|f| !matches!(f.spot, Spot::ReadOnly(..)));
        if found.is_empty() {
            return Ok(0);
        }
        self.put(&found, &one_line(with))?;
        Ok(found.len())
    }

    pub(super) fn put(&mut self, found: &[Found], with: &str) -> Result<()> {
        self.together(|s| {
            for on_slide in found.chunk_by(|a, b| a.slide == b.slide) {
                let index = on_slide[0].slide;
                let slide = s.slides.get_mut(index).context("invalid slide")?;
                let here =
                    |el: &&SlideElement| on_slide.iter().any(|one| one.spot == Spot::Shape(el.id));
                let before: Vec<_> = slide.elements.iter().filter(here).cloned().collect();
                for at in on_slide.chunk_by(|a, b| (a.spot, a.paragraph) == (b.spot, b.paragraph)) {
                    let Found {
                        spot, paragraph, ..
                    } = at[0];
                    if spot == Spot::Notes {
                        let mut notes = String::with_capacity(slide.notes.len());
                        let mut from = 0;
                        for one in at {
                            notes.push_str(&slide.notes[from..one.range.start]);
                            notes.push_str(with);
                            from = one.range.end;
                        }
                        notes.push_str(&slide.notes[from..]);
                        ensure!(
                            notes.len() <= MAX_SLIDE_NOTES_BYTES,
                            "speaker notes size limit"
                        );
                        slide.notes = notes;
                        continue;
                    }
                    let paragraphs = lines_mut(slide, spot).context("text not found")?;
                    let p = paragraphs.get_mut(paragraph).context("text not found")?;
                    // From the end, so that the places before stay right.
                    for one in at.iter().rev() {
                        swap(p, &one.range, with);
                    }
                }
                for (_, paragraphs) in lines(slide) {
                    validate_paragraphs(paragraphs)?;
                }
                ensure!(
                    slide.body_text_bytes() <= MAX_SLIDE_BODY_TEXT_BYTES,
                    "slide text budget exceeded"
                );
                ensure!(
                    slide.body_glyph_count() <= MAX_SLIDE_GLYPHS,
                    "slide glyph budget exceeded"
                );
                for was in &before {
                    slide.element_mut(was.id)?.detach_number_if_replaced();
                    slide.refit(was);
                }
            }
            ensure!(
                s.total_text_bytes() <= MAX_DECK_TEXT_BYTES,
                "deck text budget exceeded"
            );
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn correcting_a_word_keeps_an_empty_neighboring_field() {
        let mut line = TextParagraph::plain("harbuor", 18., false);
        let mut field = super::super::TextRun::plain("", 18.);
        field.origin = field.origin.with_field("slidenum");
        line.runs.insert(0, field);
        swap(&mut line, &(0..7), "harbor");
        assert!(line.runs[0].origin.is_field());
        assert_eq!(line.runs[1].text, "harbor");
    }
}
