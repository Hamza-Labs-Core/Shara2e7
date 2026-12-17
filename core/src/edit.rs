// SPDX-License-Identifier: MPL-2.0
//! Bounded presentation editing session with undo/redo, slide organization,
//! element authoring, Arabic/RTL text support, and `.pptx` export integration.

use anyhow::{Result, bail, ensure};
use rosoom_core::Box2;
use std::collections::VecDeque;

/// Maximum slides permitted in an editable deck (matches `shara2e7-core` reader cap).
pub const MAX_EDIT_SLIDES: usize = 512;
/// Maximum elements permitted on a single slide.
pub const MAX_ELEMENTS_PER_SLIDE: usize = 1024;
/// Maximum undo snapshots retained.
pub const MAX_UNDO_STEPS: usize = 100;
/// Maximum retained memory budget for undo + redo history (16 MiB).
pub const MAX_UNDO_BYTES: usize = 16 * 1024 * 1024;
/// Maximum raw bytes for a single embedded image (8 MiB).
pub const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
/// Maximum total embedded media bytes across the entire deck (16 MiB).
pub const MAX_DECK_MEDIA_BYTES: usize = 16 * 1024 * 1024;

/// Standard slide canvas aspect ratios (CSS pixels at 96 DPI).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SlideAspect {
    /// 16:9 widescreen (960 × 540 px).
    Widescreen16x9,
    /// 4:3 classic (720 × 540 px).
    Standard4x3,
    /// Custom CSS pixel dimensions (clamped to valid presentation bounds).
    Custom { width: f32, height: f32 },
}

impl SlideAspect {
    pub fn dimensions(self) -> Result<(f32, f32)> {
        let (w, h) = match self {
            Self::Widescreen16x9 => (960.0, 540.0),
            Self::Standard4x3 => (720.0, 540.0),
            Self::Custom { width, height } => (width, height),
        };
        ensure!(
            w.is_finite()
                && h.is_finite()
                && (64.0..=32768.0).contains(&w)
                && (64.0..=32768.0).contains(&h),
            "invalid slide dimensions"
        );
        Ok((w, h))
    }
}

/// Starter slide layout templates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlideLayoutKind {
    Blank,
    Title,
    TitleAndContent,
    SectionHeader,
    TwoContent,
}

/// Horizontal paragraph alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

/// A styled run of text inside a paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// Font size in typographic points (e.g. `18.0`, `36.0`).
    pub font_size: f32,
    /// RGBA color bytes.
    pub color: [u8; 4],
}

impl TextRun {
    pub fn plain(text: impl Into<String>, font_size: f32) -> Self {
        Self {
            text: text.into(),
            bold: false,
            italic: false,
            underline: false,
            font_size: font_size.clamp(4.0, 400.0),
            color: [28, 32, 38, 255],
        }
    }

    pub fn bold(mut self) -> Self {
        self.bold = true;
        self
    }

    pub fn with_color(mut self, color: [u8; 4]) -> Self {
        self.color = color;
        self
    }

    fn approx_bytes(&self) -> usize {
        64 + self.text.len()
    }
}

/// A single paragraph inside a text box, shape, or table cell.
#[derive(Debug, Clone, PartialEq)]
pub struct TextParagraph {
    pub runs: Vec<TextRun>,
    pub rtl: bool,
    pub bullet: bool,
    pub align: TextAlign,
}

impl TextParagraph {
    pub fn plain(text: impl Into<String>, font_size: f32, rtl: bool) -> Self {
        Self {
            runs: vec![TextRun::plain(text, font_size)],
            rtl,
            bullet: false,
            align: if rtl {
                TextAlign::Right
            } else {
                TextAlign::Left
            },
        }
    }

    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for run in &self.runs {
            out.push_str(&run.text);
        }
        out
    }

    fn approx_bytes(&self) -> usize {
        32 + self.runs.iter().map(TextRun::approx_bytes).sum::<usize>()
    }
}

/// Primitive vector shape presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    TextBox,
    Rect,
    RoundRect,
    Ellipse,
    Line,
    Arrow,
}

/// A single cell in a slide table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableCell {
    pub fill: Option<[u8; 4]>,
    pub paragraphs: Vec<TextParagraph>,
}

impl TableCell {
    pub fn text(text: impl Into<String>, rtl: bool) -> Self {
        Self {
            fill: None,
            paragraphs: vec![TextParagraph::plain(text, 14.0, rtl)],
        }
    }

    fn approx_bytes(&self) -> usize {
        32 + self
            .paragraphs
            .iter()
            .map(TextParagraph::approx_bytes)
            .sum::<usize>()
    }
}

/// A single row in a slide table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableRow {
    pub height: f32,
    pub cells: Vec<TableCell>,
}

impl TableRow {
    fn approx_bytes(&self) -> usize {
        24 + self
            .cells
            .iter()
            .map(TableCell::approx_bytes)
            .sum::<usize>()
    }
}

/// Supported image encodings for slide media embeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
}

/// Content variants for a slide element.
#[derive(Debug, Clone, PartialEq)]
pub enum ElementKind {
    Shape {
        shape: ShapeKind,
        fill: Option<[u8; 4]>,
        stroke: Option<([u8; 4], f32)>,
        paragraphs: Vec<TextParagraph>,
    },
    Table {
        col_widths: Vec<f32>,
        rows: Vec<TableRow>,
    },
    Image {
        format: ImageFormat,
        bytes: Vec<u8>,
        alt: String,
    },
}

impl ElementKind {
    fn approx_bytes(&self) -> usize {
        match self {
            Self::Shape { paragraphs, .. } => {
                96 + paragraphs
                    .iter()
                    .map(TextParagraph::approx_bytes)
                    .sum::<usize>()
            }
            Self::Table { col_widths, rows } => {
                64 + col_widths.len() * 4 + rows.iter().map(TableRow::approx_bytes).sum::<usize>()
            }
            Self::Image { bytes, alt, .. } => 64 + bytes.len() + alt.len(),
        }
    }
}

/// A positioned element on an editable slide.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideElement {
    pub id: u64,
    pub bounds: Box2,
    pub rotation_deg: f32,
    pub kind: ElementKind,
}

impl SlideElement {
    fn approx_bytes(&self) -> usize {
        64 + self.kind.approx_bytes()
    }
}

/// An editable presentation slide.
#[derive(Debug, Clone, PartialEq)]
pub struct EditableSlide {
    pub id: u64,
    pub hidden: bool,
    pub background: [u8; 4],
    pub notes: String,
    pub elements: Vec<SlideElement>,
}

impl EditableSlide {
    fn approx_bytes(&self) -> usize {
        64 + self.notes.len()
            + self
                .elements
                .iter()
                .map(SlideElement::approx_bytes)
                .sum::<usize>()
    }

    pub fn element(&self, id: u64) -> Option<&SlideElement> {
        self.elements.iter().find(|el| el.id == id)
    }

    fn element_mut(&mut self, id: u64) -> Result<&mut SlideElement> {
        self.elements
            .iter_mut()
            .find(|el| el.id == id)
            .ok_or_else(|| anyhow::anyhow!("element not found"))
    }
}

#[derive(Debug, Clone)]
struct DeckSnapshot {
    slides: Vec<EditableSlide>,
    next_id: u64,
    bytes: usize,
}

/// Stateful slide-deck editing session with bounded undo/redo history.
#[derive(Debug, Clone)]
pub struct DeckSession {
    width: f32,
    height: f32,
    slides: Vec<EditableSlide>,
    next_id: u64,
    dirty: bool,
    undo: VecDeque<DeckSnapshot>,
    redo: VecDeque<DeckSnapshot>,
    history_bytes: usize,
}

impl DeckSession {
    /// Create a new single-slide blank deck with the given aspect ratio.
    pub fn new_blank(aspect: SlideAspect) -> Result<Self> {
        Self::new_with_layout(aspect, SlideLayoutKind::Blank, false)
    }

    /// Create a new single-slide deck seeded with a starter layout.
    pub fn new_with_layout(
        aspect: SlideAspect,
        layout: SlideLayoutKind,
        rtl: bool,
    ) -> Result<Self> {
        let (width, height) = aspect.dimensions()?;
        let mut session = Self {
            width,
            height,
            slides: Vec::new(),
            next_id: 1,
            dirty: false,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            history_bytes: 0,
        };
        let slide = session.build_layout_slide(layout, rtl);
        session.slides.push(slide);
        Ok(session)
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn slides(&self) -> &[EditableSlide] {
        &self.slides
    }

    pub fn slide(&self, index: usize) -> Option<&EditableSlide> {
        self.slides.get(index)
    }

    pub fn slide_count(&self) -> usize {
        self.slides.len()
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    pub fn mark_clean(&mut self) {
        self.dirty = false;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo.pop_back() else {
            return false;
        };
        self.history_bytes = self.history_bytes.saturating_sub(prev.bytes);
        let current = self.capture_snapshot();
        self.history_bytes = self.history_bytes.saturating_add(current.bytes);
        self.redo.push_back(current);
        self.slides = prev.slides;
        self.next_id = prev.next_id;
        self.dirty = true;
        self.trim_history();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop_back() else {
            return false;
        };
        self.history_bytes = self.history_bytes.saturating_sub(next.bytes);
        let current = self.capture_snapshot();
        self.history_bytes = self.history_bytes.saturating_add(current.bytes);
        self.undo.push_back(current);
        self.slides = next.slides;
        self.next_id = next.next_id;
        self.dirty = true;
        self.trim_history();
        true
    }

    /// Insert a new slide with `layout` after `after_index` (or at the end if `None`).
    pub fn add_slide(
        &mut self,
        after_index: Option<usize>,
        layout: SlideLayoutKind,
        rtl: bool,
    ) -> Result<usize> {
        ensure!(
            self.slides.len() < MAX_EDIT_SLIDES,
            "slide limit exceeded ({MAX_EDIT_SLIDES})"
        );
        let insert_at = match after_index {
            Some(idx) => {
                ensure!(idx < self.slides.len(), "slide index out of range");
                idx + 1
            }
            None => self.slides.len(),
        };
        self.push_undo();
        let slide = self.build_layout_slide(layout, rtl);
        self.slides.insert(insert_at, slide);
        Ok(insert_at)
    }

    /// Duplicate the slide at `index`, assigning fresh element and slide IDs.
    pub fn duplicate_slide(&mut self, index: usize) -> Result<usize> {
        ensure!(index < self.slides.len(), "slide index out of range");
        ensure!(
            self.slides.len() < MAX_EDIT_SLIDES,
            "slide limit exceeded ({MAX_EDIT_SLIDES})"
        );
        let added_media = slide_media_bytes(&self.slides[index]);
        ensure!(
            self.total_media_bytes().saturating_add(added_media) <= MAX_DECK_MEDIA_BYTES,
            "deck media budget exceeded"
        );
        self.push_undo();
        let mut copy = self.slides[index].clone();
        copy.id = self.alloc_id();
        for el in &mut copy.elements {
            el.id = self.alloc_id();
        }
        let insert_at = index + 1;
        self.slides.insert(insert_at, copy);
        Ok(insert_at)
    }

    /// Delete the slide at `index`. Refuses to delete the final remaining slide.
    pub fn delete_slide(&mut self, index: usize) -> Result<()> {
        ensure!(index < self.slides.len(), "slide index out of range");
        ensure!(self.slides.len() > 1, "cannot delete the only slide");
        self.push_undo();
        self.slides.remove(index);
        Ok(())
    }

    /// Move slide from `from` to `to`.
    pub fn move_slide(&mut self, from: usize, to: usize) -> Result<()> {
        ensure!(
            from < self.slides.len() && to < self.slides.len(),
            "slide index out of range"
        );
        if from == to {
            return Ok(());
        }
        self.push_undo();
        let slide = self.slides.remove(from);
        self.slides.insert(to, slide);
        Ok(())
    }

    pub fn set_slide_hidden(&mut self, index: usize, hidden: bool) -> Result<()> {
        ensure!(index < self.slides.len(), "slide index out of range");
        if self.slides[index].hidden == hidden {
            return Ok(());
        }
        self.push_undo();
        self.slides[index].hidden = hidden;
        Ok(())
    }

    pub fn set_slide_background(&mut self, index: usize, background: [u8; 4]) -> Result<()> {
        ensure!(index < self.slides.len(), "slide index out of range");
        if self.slides[index].background == background {
            return Ok(());
        }
        self.push_undo();
        self.slides[index].background = background;
        Ok(())
    }

    pub fn set_slide_notes(&mut self, index: usize, notes: String) -> Result<()> {
        ensure!(index < self.slides.len(), "slide index out of range");
        ensure!(notes.len() <= 256 * 1024, "speaker notes size limit");
        if self.slides[index].notes == notes {
            return Ok(());
        }
        self.push_undo();
        self.slides[index].notes = notes;
        Ok(())
    }

    /// Add a new element to slide `slide_index`, returning its unique element ID.
    pub fn add_element(
        &mut self,
        slide_index: usize,
        bounds: Box2,
        kind: ElementKind,
    ) -> Result<u64> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        ensure!(
            self.slides[slide_index].elements.len() < MAX_ELEMENTS_PER_SLIDE,
            "slide element limit exceeded"
        );
        validate_bounds(bounds)?;
        if let ElementKind::Image { bytes, format, .. } = &kind {
            validate_image_payload(*format, bytes)?;
            ensure!(
                self.total_media_bytes().saturating_add(bytes.len()) <= MAX_DECK_MEDIA_BYTES,
                "deck media budget exceeded"
            );
        }
        if let ElementKind::Table { col_widths, rows } = &kind {
            ensure!(
                !col_widths.is_empty() && col_widths.len() <= 64,
                "invalid table column count"
            );
            ensure!(rows.len() <= 256, "invalid table row count");
            for &cw in col_widths {
                ensure!(cw.is_finite() && cw > 0.0, "invalid table column width");
            }
            for row in rows {
                ensure!(
                    row.height.is_finite() && row.height > 0.0,
                    "invalid table row height"
                );
                ensure!(
                    row.cells.len() == col_widths.len(),
                    "table row cell count mismatch"
                );
            }
        }
        self.push_undo();
        let id = self.alloc_id();
        self.slides[slide_index].elements.push(SlideElement {
            id,
            bounds,
            rotation_deg: 0.0,
            kind,
        });
        Ok(id)
    }

    pub fn move_element(&mut self, slide_index: usize, id: u64, dx: f32, dy: f32) -> Result<()> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        ensure!(dx.is_finite() && dy.is_finite(), "invalid translation");
        let existing = self.slides[slide_index]
            .element(id)
            .ok_or_else(|| anyhow::anyhow!("element not found"))?
            .bounds;
        let next = Box2::new(existing.x + dx, existing.y + dy, existing.w, existing.h);
        validate_bounds(next)?;
        self.push_undo();
        self.slides[slide_index].element_mut(id)?.bounds = next;
        Ok(())
    }

    pub fn resize_element(&mut self, slide_index: usize, id: u64, bounds: Box2) -> Result<()> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        validate_bounds(bounds)?;
        let _ = self.slides[slide_index]
            .element(id)
            .ok_or_else(|| anyhow::anyhow!("element not found"))?;
        self.push_undo();
        self.slides[slide_index].element_mut(id)?.bounds = bounds;
        Ok(())
    }

    pub fn rotate_element(&mut self, slide_index: usize, id: u64, rotation_deg: f32) -> Result<()> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        ensure!(rotation_deg.is_finite(), "invalid rotation");
        let normalized = rotation_deg.rem_euclid(360.0);
        let _ = self.slides[slide_index]
            .element(id)
            .ok_or_else(|| anyhow::anyhow!("element not found"))?;
        self.push_undo();
        self.slides[slide_index].element_mut(id)?.rotation_deg = normalized;
        Ok(())
    }

    pub fn bring_to_front(&mut self, slide_index: usize, id: u64) -> Result<()> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        let pos = self.slides[slide_index]
            .elements
            .iter()
            .position(|el| el.id == id)
            .ok_or_else(|| anyhow::anyhow!("element not found"))?;
        if pos + 1 == self.slides[slide_index].elements.len() {
            return Ok(());
        }
        self.push_undo();
        let el = self.slides[slide_index].elements.remove(pos);
        self.slides[slide_index].elements.push(el);
        Ok(())
    }

    pub fn send_to_back(&mut self, slide_index: usize, id: u64) -> Result<()> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        let pos = self.slides[slide_index]
            .elements
            .iter()
            .position(|el| el.id == id)
            .ok_or_else(|| anyhow::anyhow!("element not found"))?;
        if pos == 0 {
            return Ok(());
        }
        self.push_undo();
        let el = self.slides[slide_index].elements.remove(pos);
        self.slides[slide_index].elements.insert(0, el);
        Ok(())
    }

    pub fn delete_element(&mut self, slide_index: usize, id: u64) -> Result<()> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        let pos = self.slides[slide_index]
            .elements
            .iter()
            .position(|el| el.id == id)
            .ok_or_else(|| anyhow::anyhow!("element not found"))?;
        self.push_undo();
        self.slides[slide_index].elements.remove(pos);
        Ok(())
    }

    pub fn set_shape_paragraphs(
        &mut self,
        slide_index: usize,
        id: u64,
        paragraphs: Vec<TextParagraph>,
    ) -> Result<()> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        let Some(el) = self.slides[slide_index].element(id) else {
            bail!("element not found");
        };
        ensure!(
            matches!(el.kind, ElementKind::Shape { .. }),
            "element is not a text/shape element"
        );
        self.push_undo();
        if let ElementKind::Shape {
            paragraphs: dst, ..
        } = &mut self.slides[slide_index].element_mut(id)?.kind
        {
            *dst = paragraphs;
        }
        Ok(())
    }

    pub fn add_table_row(
        &mut self,
        slide_index: usize,
        id: u64,
        cells: Vec<String>,
        height: f32,
        rtl: bool,
    ) -> Result<()> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        ensure!(height.is_finite() && height > 0.0, "invalid row height");
        let cols = match self.slides[slide_index].element(id) {
            Some(SlideElement {
                kind: ElementKind::Table { col_widths, rows },
                ..
            }) => {
                ensure!(rows.len() < 256, "table row limit exceeded");
                col_widths.len()
            }
            Some(_) => bail!("element is not a table"),
            None => bail!("element not found"),
        };
        ensure!(cells.len() == cols, "table row cell count mismatch");
        self.push_undo();
        if let ElementKind::Table { rows, .. } = &mut self.slides[slide_index].element_mut(id)?.kind
        {
            rows.push(TableRow {
                height,
                cells: cells
                    .into_iter()
                    .map(|text| TableCell::text(text, rtl))
                    .collect(),
            });
        }
        Ok(())
    }

    pub fn set_table_cell_text(
        &mut self,
        slide_index: usize,
        id: u64,
        row: usize,
        col: usize,
        text: String,
        rtl: bool,
    ) -> Result<()> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        match self.slides[slide_index].element(id) {
            Some(SlideElement {
                kind: ElementKind::Table { rows, .. },
                ..
            }) => {
                ensure!(row < rows.len(), "table row out of range");
                ensure!(col < rows[row].cells.len(), "table column out of range");
            }
            Some(_) => bail!("element is not a table"),
            None => bail!("element not found"),
        }
        self.push_undo();
        if let ElementKind::Table { rows, .. } = &mut self.slides[slide_index].element_mut(id)?.kind
        {
            rows[row].cells[col].paragraphs = vec![TextParagraph::plain(text, 14.0, rtl)];
        }
        Ok(())
    }

    /// Render the current editable deck through the `.pptx` writer + `shara2e7_core::open`
    /// pipeline to guarantee 100% WYSIWYG parity between live editing and saved `.pptx` output.
    pub fn to_deck(&self) -> Result<crate::Deck> {
        let bytes = crate::write::write_pptx_bytes(self)?;
        crate::open(&bytes)
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn build_layout_slide(&mut self, layout: SlideLayoutKind, rtl: bool) -> EditableSlide {
        let slide_id = self.alloc_id();
        let w = self.width;
        let h = self.height;
        let pad_x = (w * 0.06).round();
        let content_w = (w - 2.0 * pad_x).max(64.0);
        let mut elements = Vec::new();
        let make_text = |id: u64, bounds: Box2, text: &str, size: f32, bold: bool| SlideElement {
            id,
            bounds,
            rotation_deg: 0.0,
            kind: ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: vec![TextParagraph {
                    runs: vec![if bold {
                        TextRun::plain(text, size).bold()
                    } else {
                        TextRun::plain(text, size)
                    }],
                    rtl,
                    bullet: false,
                    align: if rtl {
                        TextAlign::Right
                    } else {
                        TextAlign::Left
                    },
                }],
            },
        };
        match layout {
            SlideLayoutKind::Blank => {}
            SlideLayoutKind::Title => {
                let id1 = self.alloc_id();
                let id2 = self.alloc_id();
                let title = if rtl {
                    "عنوان العرض"
                } else {
                    "Presentation Title"
                };
                let sub = if rtl {
                    "العنوان الفرعي"
                } else {
                    "Subtitle"
                };
                elements.push(make_text(
                    id1,
                    Box2::new(pad_x, h * 0.28, content_w, h * 0.20),
                    title,
                    40.0,
                    true,
                ));
                elements.push(make_text(
                    id2,
                    Box2::new(pad_x, h * 0.52, content_w, h * 0.14),
                    sub,
                    22.0,
                    false,
                ));
            }
            SlideLayoutKind::TitleAndContent => {
                let id1 = self.alloc_id();
                let id2 = self.alloc_id();
                let title = if rtl {
                    "عنوان الشريحة"
                } else {
                    "Slide Title"
                };
                let body = if rtl {
                    "نقطة رئيسية"
                } else {
                    "Key point"
                };
                elements.push(make_text(
                    id1,
                    Box2::new(pad_x, h * 0.08, content_w, h * 0.14),
                    title,
                    32.0,
                    true,
                ));
                let mut body_el = make_text(
                    id2,
                    Box2::new(pad_x, h * 0.26, content_w, h * 0.62),
                    body,
                    20.0,
                    false,
                );
                if let ElementKind::Shape { paragraphs, .. } = &mut body_el.kind {
                    paragraphs[0].bullet = true;
                }
                elements.push(body_el);
            }
            SlideLayoutKind::SectionHeader => {
                let id1 = self.alloc_id();
                let title = if rtl {
                    "عنوان القسم"
                } else {
                    "Section Header"
                };
                elements.push(make_text(
                    id1,
                    Box2::new(pad_x, h * 0.36, content_w, h * 0.20),
                    title,
                    36.0,
                    true,
                ));
            }
            SlideLayoutKind::TwoContent => {
                let id1 = self.alloc_id();
                let id2 = self.alloc_id();
                let id3 = self.alloc_id();
                let gap = 24.0;
                let col_w = ((content_w - gap) * 0.5).max(32.0);
                let title = if rtl {
                    "عنوان الشريحة"
                } else {
                    "Slide Title"
                };
                let left_text = if rtl {
                    "العمود الأول"
                } else {
                    "Left column"
                };
                let right_text = if rtl {
                    "العمود الثاني"
                } else {
                    "Right column"
                };
                elements.push(make_text(
                    id1,
                    Box2::new(pad_x, h * 0.08, content_w, h * 0.14),
                    title,
                    32.0,
                    true,
                ));
                elements.push(make_text(
                    id2,
                    Box2::new(pad_x, h * 0.26, col_w, h * 0.62),
                    left_text,
                    18.0,
                    false,
                ));
                elements.push(make_text(
                    id3,
                    Box2::new(pad_x + col_w + gap, h * 0.26, col_w, h * 0.62),
                    right_text,
                    18.0,
                    false,
                ));
            }
        }
        EditableSlide {
            id: slide_id,
            hidden: false,
            background: [255, 255, 255, 255],
            notes: String::new(),
            elements,
        }
    }

    fn total_media_bytes(&self) -> usize {
        self.slides
            .iter()
            .map(slide_media_bytes)
            .fold(0usize, usize::saturating_add)
    }

    fn capture_snapshot(&self) -> DeckSnapshot {
        let bytes = self
            .slides
            .iter()
            .map(EditableSlide::approx_bytes)
            .fold(0usize, usize::saturating_add);
        DeckSnapshot {
            slides: self.slides.clone(),
            next_id: self.next_id,
            bytes,
        }
    }

    fn push_undo(&mut self) {
        for r in self.redo.drain(..) {
            self.history_bytes = self.history_bytes.saturating_sub(r.bytes);
        }
        let snap = self.capture_snapshot();
        self.history_bytes = self.history_bytes.saturating_add(snap.bytes);
        self.undo.push_back(snap);
        self.dirty = true;
        self.trim_history();
    }

    fn trim_history(&mut self) {
        while self.undo.len() > MAX_UNDO_STEPS {
            if let Some(evicted) = self.undo.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(evicted.bytes);
            }
        }
        while self.history_bytes > MAX_UNDO_BYTES {
            if let Some(evicted) = self.redo.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(evicted.bytes);
            } else if let Some(evicted) = self.undo.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(evicted.bytes);
            } else {
                break;
            }
        }
    }
}

fn slide_media_bytes(slide: &EditableSlide) -> usize {
    slide
        .elements
        .iter()
        .map(|el| match &el.kind {
            ElementKind::Image { bytes, .. } => bytes.len(),
            _ => 0,
        })
        .fold(0usize, usize::saturating_add)
}

fn validate_bounds(b: Box2) -> Result<()> {
    ensure!(
        b.x.is_finite()
            && b.y.is_finite()
            && b.w.is_finite()
            && b.h.is_finite()
            && b.w > 0.0
            && b.h > 0.0
            && b.w <= 32768.0
            && b.h <= 32768.0
            && b.x.abs() <= 65536.0
            && b.y.abs() <= 65536.0,
        "invalid element bounds"
    );
    Ok(())
}

fn validate_image_payload(format: ImageFormat, bytes: &[u8]) -> Result<()> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= MAX_IMAGE_BYTES,
        "invalid image payload size"
    );
    match format {
        ImageFormat::Png => ensure!(
            bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n",
            "invalid PNG header"
        ),
        ImageFormat::Jpeg => ensure!(
            bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF,
            "invalid JPEG header"
        ),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slide_crud_reorder_hide_and_undo_redo() {
        let mut s = DeckSession::new_with_layout(
            SlideAspect::Widescreen16x9,
            SlideLayoutKind::Title,
            false,
        )
        .unwrap();
        assert_eq!(s.slide_count(), 1);
        assert!(!s.is_dirty());
        assert!(s.delete_slide(0).is_err());

        let idx = s
            .add_slide(Some(0), SlideLayoutKind::TitleAndContent, true)
            .unwrap();
        assert_eq!(idx, 1);
        assert_eq!(s.slide_count(), 2);
        assert!(s.is_dirty());

        s.set_slide_notes(1, "ملاحظات المتحدث".into()).unwrap();
        s.set_slide_hidden(1, true).unwrap();
        s.set_slide_background(1, [245, 247, 250, 255]).unwrap();
        let dup = s.duplicate_slide(1).unwrap();
        assert_eq!(dup, 2);
        assert_eq!(s.slide(2).unwrap().notes, "ملاحظات المتحدث");
        assert_ne!(s.slide(1).unwrap().id, s.slide(2).unwrap().id);

        s.move_slide(2, 0).unwrap();
        assert!(s.slide(0).unwrap().hidden);
        assert!(s.undo());
        assert!(!s.slide(0).unwrap().hidden);
        assert!(s.redo());
        assert!(s.slide(0).unwrap().hidden);

        s.delete_slide(0).unwrap();
        assert_eq!(s.slide_count(), 2);
    }

    #[test]
    fn elements_tables_zorder_and_validation() {
        let mut s = DeckSession::new_blank(SlideAspect::Standard4x3).unwrap();
        let rect_id = s
            .add_element(
                0,
                Box2::new(40.0, 40.0, 200.0, 100.0),
                ElementKind::Shape {
                    shape: ShapeKind::RoundRect,
                    fill: Some([40, 110, 210, 255]),
                    stroke: Some(([16, 40, 90, 255], 2.0)),
                    paragraphs: vec![TextParagraph::plain("مرحبا بالعالم", 20.0, true)],
                },
            )
            .unwrap();
        let tbl_id = s
            .add_element(
                0,
                Box2::new(40.0, 180.0, 400.0, 120.0),
                ElementKind::Table {
                    col_widths: vec![200.0, 200.0],
                    rows: vec![TableRow {
                        height: 40.0,
                        cells: vec![
                            TableCell::text("Item", false),
                            TableCell::text("Value", false),
                        ],
                    }],
                },
            )
            .unwrap();
        s.add_table_row(0, tbl_id, vec!["Q1".into(), "42".into()], 36.0, false)
            .unwrap();
        s.set_table_cell_text(0, tbl_id, 1, 1, "99".into(), false)
            .unwrap();

        s.move_element(0, rect_id, 15.0, 25.0).unwrap();
        assert_eq!(s.slide(0).unwrap().element(rect_id).unwrap().bounds.x, 55.0);
        s.rotate_element(0, rect_id, -45.0).unwrap();
        assert_eq!(
            s.slide(0).unwrap().element(rect_id).unwrap().rotation_deg,
            315.0
        );

        s.bring_to_front(0, rect_id).unwrap();
        assert_eq!(s.slide(0).unwrap().elements.last().unwrap().id, rect_id);
        s.send_to_back(0, rect_id).unwrap();
        assert_eq!(s.slide(0).unwrap().elements[0].id, rect_id);

        // Reject malformed PNG payload.
        assert!(
            s.add_element(
                0,
                Box2::new(10.0, 10.0, 50.0, 50.0),
                ElementKind::Image {
                    format: ImageFormat::Png,
                    bytes: b"not-a-png".to_vec(),
                    alt: String::new(),
                },
            )
            .is_err()
        );
    }
}
