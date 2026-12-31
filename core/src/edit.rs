// SPDX-License-Identifier: MPL-2.0
//! Bounded presentation editing session with undo/redo, slide organization,
//! element authoring, Arabic/RTL text support, and `.pptx` export integration.

use crate::keep::{ElementOrigin, GroupOrigin, Layout, Origin, SlideOrigin};
use crate::loss::Held;
use anyhow::{Context, Result, bail, ensure};
use image::ImageDecoder;
use rosoom_core::Box2;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Cursor;
use std::sync::Arc;

mod accessibility;
pub use accessibility::ObjectInfo;
mod appearance;
mod arrange;
pub use appearance::*;
pub(crate) use arrange::PaintSlot;
mod case;
mod cells;
pub mod checker;
pub mod compare;
mod diagram;
pub(crate) mod legacy;
pub mod themes;
pub use diagram::Diagram;
mod comments;
mod find;
mod flip;
pub mod footer;
mod layout_size;
pub use layout_size::{Hyperlink, ResizeMode};
mod fragment;
mod grid;
mod guides;
pub(crate) mod ink;
pub use ink::InkStroke;
mod layouts;
pub use crate::keep::design::{DesignEdit, DesignObject, MasterDesign};
pub use comments::{Comment, Message};
pub(crate) use layouts::Binding;
pub mod media;
mod notes;
mod outline;
pub use notes::{NoteFormat, NoteLine, NoteRun};
pub use outline::OutlineEdit;
mod zoom;
pub use zoom::{Zoom, ZoomKind};
mod sections;
pub use sections::Section;
pub(crate) use sections::{Sections, membership};
mod painter;
pub use painter::Formatting;
mod gif_frames;
mod part;
pub mod paths;
mod picture;
pub use gif_frames::{GifFrames, GifInfo};
mod proof;
mod ready;
pub(crate) use ready::Connector;
pub use ready::Route;
mod table;
mod text_box;
pub use crate::lists::{
    ForeignLine, ListItem, Mark, Scheme, begin_at, bullets, copied, deeper, end_item, in_html,
    numbers, put_in, same_words, toggle,
};
pub use crate::paragraph::{MAX_TAB_STOPS, Space, Spacing, TabAlignment, TabStop};
pub use crate::proofing::Proofing;
pub use crate::ready_shapes::{Family, Named, Ready, families};
pub use crate::spacing::can_space;
pub use crate::text_frame::{Anchor, Fit, TextFrame, Turn};
pub(crate) use arrange::frame_of;
pub use arrange::{Align, Stack};
pub use case::{Case, change_case, has_case, next_case};
pub use cells::CellText;
pub use find::{Found, Spot};
pub use flip::Flip;
pub use fragment::{Arrived, Copied, Design};
pub use grid::{Grid, GridError};
pub(crate) use guides::Guides;
pub use guides::{Guide, MAX_GUIDES};
pub use part::{Typed, change_part, lines_of, look_at, part_of, type_text};
pub use picture::{
    Crop, MAX_PICTURE_FILE_BYTES, Mask, Picture, PictureEffects, PictureError, Recolor,
};
pub use proof::Passage;
pub use table::{CellEdit, CellFormat, NARROWEST_COLUMN, TableEdit, TableStyle};
pub(crate) use table::{EDGES, FLAGS, Looks, SIDES, STYLES, relook};

/// Maximum slides in a presentation. The readers use the same limit, so what was saved
/// can be opened again.
pub const MAX_EDIT_SLIDES: usize = 2048;
/// Maximum elements permitted on a single slide.
pub const MAX_ELEMENTS_PER_SLIDE: usize = 1024;
/// Maximum groups inside of each other.
pub const MAX_GROUP_DEPTH: usize = 8;
/// Maximum undo snapshots retained.
pub const MAX_UNDO_STEPS: usize = 100;
/// Maximum retained memory budget for undo + redo metadata history (16 MiB).
pub const MAX_UNDO_BYTES: usize = 16 * 1024 * 1024;
/// Maximum raw bytes for a single embedded image (8 MiB).
pub const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
/// Maximum bytes of all pictures and posters of the deck (24 MiB, inside the
/// reader's [limit](crate::MAX_PLAIN_INPUT) for everything but sound and video).
pub const MAX_DECK_PICTURE_BYTES: usize = 24 * 1024 * 1024;
/// Maximum total embedded media bytes across the entire deck (512 MiB): the
/// pictures, sounds and videos. One used many times counts once.
pub const MAX_DECK_MEDIA_BYTES: usize = 512 * 1024 * 1024;
/// Maximum bytes of what a presenter records in one go (24 MiB).
pub const MAX_RECORDING_BYTES: usize = 24 * 1024 * 1024;
/// Maximum media bytes held by the deck and its undo history together, so that
/// a full deck can still undo a replaced clip. Snapshots share their media.
pub const MAX_RETAINED_MEDIA_BYTES: usize = MAX_DECK_MEDIA_BYTES + media::MAX_CLIP_BYTES;
/// Maximum speaker notes bytes per slide (64 KiB; safely under the 6 MiB XML part limit).
pub const MAX_SLIDE_NOTES_BYTES: usize = 64 * 1024;
/// Maximum body text bytes per slide (64 KiB; safely under reader's 32 MiB typography work budget).
pub const MAX_SLIDE_BODY_TEXT_BYTES: usize = 64 * 1024;
/// Maximum Unicode scalar glyphs per slide (safely under reader's 32,768 glyph budget).
pub const MAX_SLIDE_GLYPHS: usize = 30_000;
/// Maximum aggregate drawn image pixels per slide (matches reader's 33,554,432 pixel budget).
pub const MAX_SLIDE_IMAGE_PIXELS: u64 = 33_554_432;
/// Maximum aggregate text bytes across all slides, notes, shapes, and tables (4 MiB).
pub const MAX_DECK_TEXT_BYTES: usize = 4 * 1024 * 1024;
/// Maximum alt-text bytes per object edit (safely under the 4096-byte XML attribute limit).
pub const MAX_ALT_TEXT_BYTES: usize = 2048;
/// Maximum paragraphs permitted inside a single shape or table cell.
pub const MAX_PARAGRAPHS_PER_BOX: usize = 512;
/// Maximum runs permitted inside a single paragraph (255 + optional bullet span <= 256 reader cap).
pub const MAX_RUNS_PER_PARAGRAPH: usize = 255;
/// Maximum total runs permitted across all paragraphs inside a single shape or table cell.
pub const MAX_RUNS_PER_BOX: usize = 4096;
/// Maximum lines permitted in a single slide's speaker notes (fits reader 100k XML node cap).
pub const MAX_NOTES_LINES: usize = 20_000;

/// Standard slide canvas aspect ratios (CSS pixels at 96 DPI).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SlideAspect {
    /// 16:9 widescreen (960 × 540 px).
    Widescreen16x9,
    /// 4:3 classic (720 × 540 px).
    Standard4x3,
    /// Custom CSS pixel dimensions within PresentationML schema bounds (96–5,376 px at 96 DPI).
    Custom { width: f32, height: f32 },
}

impl SlideAspect {
    pub fn dimensions(self) -> Result<(f32, f32)> {
        let (w, h) = match self {
            Self::Widescreen16x9 => (960.0, 540.0),
            Self::Standard4x3 => (720.0, 540.0),
            Self::Custom { width, height } => (width, height),
        };
        // PresentationML ST_SlideSizeCoordinate: 914,400..=51,206,400 EMU = 96..=5,376 CSS px.
        ensure!(
            w.is_finite()
                && h.is_finite()
                && (96.0..=5376.0).contains(&w)
                && (96.0..=5376.0).contains(&h),
            "invalid slide dimensions (expected 96..=5376 px)"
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
    Comparison,
    TitleOnly,
}

/// Horizontal paragraph alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
    Distribute,
}

/// The fonts of a text, one for each kind of letters. Without a name, the
/// theme says which.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TextFont {
    pub latin: Option<Arc<str>>,
    pub arabic: Option<Arc<str>>,
    pub asian: Option<Arc<str>>,
    pub symbol: Option<Arc<str>>,
}

/// Where text was in the file it was opened from, so that what the editor has
/// no tools for stays with it. New text has none. It is no part of what a
/// person sees. Field kinds and math direction matter when comparing text.
#[derive(Debug, Clone, Copy, Default)]
pub struct Source {
    at: Option<u32>,
    /// It was a field, as the number of the slide, that fills itself in.
    field: bool,
    pub(crate) math: Option<bool>,
    pub(crate) live: Option<footer::Field>,
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        self.live == other.live && self.math == other.math
    }
}

impl Source {
    pub(crate) fn new(at: usize) -> Self {
        Self {
            at: u32::try_from(at).ok(),
            field: false,
            math: None,
            live: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn as_field(self) -> Self {
        Self {
            field: self.at.is_some(),
            ..self
        }
    }

    pub(crate) fn as_text(self) -> Self {
        Self {
            field: false,
            math: None,
            live: None,
            ..self
        }
    }

    pub(crate) fn is_field(self) -> bool {
        self.field
    }

    pub(crate) fn at(self) -> Option<u32> {
        self.at
    }
}

/// DrawingML run details. Empty names use the ordinary single underline
/// and original case. Only names from the schema are serialized.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextEffects {
    pub double_strike: bool,
    pub explicit_strike: bool,
    pub underline: &'static str,
    pub cap: &'static str,
    pub fill: Option<[u8; 4]>,
    pub line: Option<[u8; 4]>,
    /// Width of uLn in English metric units.
    pub width: Option<u32>,
}

pub const UNDERLINES: &[&str] = &[
    "none",
    "sng",
    "words",
    "dbl",
    "heavy",
    "dotted",
    "dottedHeavy",
    "dash",
    "dashHeavy",
    "dashLong",
    "dashLongHeavy",
    "dotDash",
    "dotDashHeavy",
    "dotDotDash",
    "dotDotDashHeavy",
    "wavy",
    "wavyHeavy",
    "wavyDbl",
];

/// A styled run of text inside a paragraph.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub hyperlink: Option<Hyperlink>,
    pub origin: Source,
    pub font: TextFont,
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    /// Whether the underline style is active.
    pub underline: bool,
    pub effects: TextEffects,
    pub strike: bool,
    /// How far the letters are above the line, or below it, in thousandths of
    /// a percent of their size. They are smaller then. 0 for other text.
    pub baseline: i32,
    /// How much further apart the letters are, or closer when it is below 0,
    /// in hundredths of a point.
    pub spacing: i32,
    /// The colour behind the letters.
    pub highlight: Option<[u8; 4]>,
    /// Its language, for the one who checks the spelling.
    pub proofing: Proofing,
    /// Font size in typographic points (e.g. `18.0`, `36.0`).
    pub font_size: f32,
    /// RGBA color bytes (including alpha channel).
    pub color: [u8; 4],
}

impl TextRun {
    pub(crate) fn underline_name(&self) -> &'static str {
        if !self.underline {
            "none"
        } else if UNDERLINES[1..].contains(&self.effects.underline) {
            self.effects.underline
        } else {
            "sng"
        }
    }
    pub(crate) fn strike_name(&self) -> &'static str {
        if !self.strike {
            "noStrike"
        } else if self.effects.double_strike {
            "dblStrike"
        } else {
            "sngStrike"
        }
    }
    pub(crate) fn capitals(&self) -> &'static str {
        match self.effects.cap {
            "small" => "small",
            "all" => "all",
            _ => "none",
        }
    }

    pub fn plain(text: impl Into<String>, font_size: f32) -> Self {
        Self {
            origin: Source::default(),
            hyperlink: None,
            font: TextFont::default(),
            text: text.into(),
            bold: false,
            italic: false,
            underline: false,
            strike: false,
            effects: Default::default(),
            baseline: 0,
            spacing: 0,
            highlight: None,
            proofing: Proofing::default(),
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

    fn text_bytes(&self) -> usize {
        self.text.len()
    }

    fn approx_bytes(&self) -> usize {
        64 + self.text.len()
    }
}

/// A single paragraph inside a text box, shape, or table cell.
#[derive(Debug, Clone, PartialEq)]
pub struct TextParagraph {
    pub origin: Source,
    pub runs: Vec<TextRun>,
    pub rtl: bool,
    pub list: ListItem,
    /// Bullet face still needed when no Unicode equivalent is known.
    pub bullet_font: Option<Arc<str>>,
    pub align: TextAlign,
    /// Between its lines, and before and after it.
    pub space: Spacing,
    pub tabs: std::sync::Arc<[TabStop]>,
}

impl TextParagraph {
    pub fn plain(text: impl Into<String>, font_size: f32, rtl: bool) -> Self {
        Self {
            origin: Source::default(),
            runs: vec![TextRun::plain(text, font_size)],
            rtl,
            list: ListItem::default(),
            bullet_font: None,
            align: if rtl {
                TextAlign::Right
            } else {
                TextAlign::Left
            },
            space: Spacing::default(),
            tabs: Default::default(),
        }
    }

    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for run in &self.runs {
            out.push_str(&run.text);
        }
        out
    }

    /// Copy paragraph formatting without copying runs that will be rebuilt.
    fn without_runs(&self) -> Self {
        Self {
            origin: self.origin,
            runs: Vec::new(),
            rtl: self.rtl,
            list: self.list,
            bullet_font: self.bullet_font.clone(),
            align: self.align,
            space: self.space,
            tabs: self.tabs.clone(),
        }
    }

    /// Apply a plain-text edit to rich text while preserving run styles across
    /// paragraph splits/merges and keeping unaffected imported soft breaks intact.
    pub fn reconcile(old: &[Self], text: &str, size: f32, rtl: bool) -> Result<Vec<Self>> {
        ensure!(text.len() <= MAX_SLIDE_BODY_TEXT_BYTES, "text limit");
        if old.is_empty() {
            return Self::reconcile_char_diff(old, text, size, rtl);
        }
        // Prefer exact whole-paragraph prefix/suffix matches before character-level diffing
        // so deleting a paragraph that shares a leading prefix (e.g. "1. ") with a surviving
        // paragraph never leaks the deleted paragraph's direction, alignment, or bullet.
        let old_texts: Vec<String> = old.iter().map(Self::plain_text).collect();
        let mut p_pref = 0usize;
        let mut rem = text;
        let mut rem_consumed = false;
        while p_pref < old.len() {
            let s = old_texts[p_pref].as_str();
            if rem == s {
                p_pref += 1;
                rem = "";
                rem_consumed = true;
                break;
            }
            if let Some(rest) = rem.strip_prefix(s).and_then(|r| r.strip_prefix('\n')) {
                p_pref += 1;
                rem = rest;
            } else {
                break;
            }
        }
        let mut p_suff = 0usize;
        if !rem_consumed {
            while p_pref + p_suff < old.len() {
                let s = old_texts[old.len() - 1 - p_suff].as_str();
                if rem == s {
                    p_suff += 1;
                    rem = "";
                    rem_consumed = true;
                    break;
                }
                if let Some(rest) = rem.strip_suffix(s).and_then(|r| r.strip_suffix('\n')) {
                    p_suff += 1;
                    rem = rest;
                } else {
                    break;
                }
            }
        }
        if p_pref > 0 || p_suff > 0 {
            let mut combined: Vec<Self> = Vec::with_capacity(old.len());
            combined.extend_from_slice(&old[..p_pref]);
            if !rem_consumed {
                let old_mid = &old[p_pref..old.len() - p_suff];
                let mid = if old_mid.is_empty() {
                    // At least one whole paragraph matched on either side.
                    let template = old[..p_pref].last().unwrap_or(&old[0]);
                    let mut base_run = old[..p_pref]
                        .last()
                        .and_then(|p| p.runs.last())
                        .or_else(|| {
                            old[old.len() - p_suff..]
                                .first()
                                .and_then(|p| p.runs.first())
                        })
                        .cloned()
                        .unwrap_or_else(|| TextRun::plain("", size));
                    base_run.text.clear();
                    let lines: Vec<_> = rem.split('\n').take(MAX_PARAGRAPHS_PER_BOX + 1).collect();
                    ensure!(lines.len() <= MAX_PARAGRAPHS_PER_BOX, "paragraph limit");
                    lines
                        .into_iter()
                        .map(|line| {
                            let mut run = base_run.clone();
                            run.text = line.to_owned();
                            Self {
                                runs: vec![run],
                                ..template.without_runs()
                            }
                        })
                        .collect()
                } else {
                    let mid_rtl = old_mid.first().map_or(rtl, |p| p.rtl);
                    Self::reconcile_char_diff(old_mid, rem, size, mid_rtl)?
                };
                combined.extend(mid);
            }
            combined.extend_from_slice(&old[old.len() - p_suff..]);
            ensure!(combined.len() <= MAX_PARAGRAPHS_PER_BOX, "paragraph limit");
            validate_paragraphs(&combined)?;
            return Ok(combined);
        }
        Self::reconcile_char_diff(old, text, size, rtl)
    }

    fn reconcile_char_diff(old: &[Self], text: &str, size: f32, rtl: bool) -> Result<Vec<Self>> {
        ensure!(text.len() <= MAX_SLIDE_BODY_TEXT_BYTES, "text limit");
        if old.is_empty() {
            let lines: Vec<_> = text.split('\n').take(MAX_PARAGRAPHS_PER_BOX + 1).collect();
            ensure!(lines.len() <= MAX_PARAGRAPHS_PER_BOX, "paragraph limit");
            let result: Vec<_> = lines
                .into_iter()
                .map(|line| Self::plain(line, size, rtl))
                .collect();
            validate_paragraphs(&result)?;
            return Ok(result);
        }

        // Flatten existing paragraphs with hard '\n' separators while recording
        // exact byte ranges for every paragraph and run (leaving internal soft '\n'
        // inside their originating runs).
        let mut old_full = String::new();
        let mut para_spans: Vec<(usize, usize)> = Vec::with_capacity(old.len());
        let mut run_spans: Vec<Vec<(usize, usize)>> = Vec::with_capacity(old.len());
        for (idx, p) in old.iter().enumerate() {
            if idx > 0 {
                old_full.push('\n');
            }
            let p_start = old_full.len();
            let mut r_spans = Vec::with_capacity(p.runs.len());
            for r in &p.runs {
                let r_start = old_full.len();
                old_full.push_str(&r.text);
                r_spans.push((r_start, old_full.len()));
            }
            para_spans.push((p_start, old_full.len()));
            run_spans.push(r_spans);
        }

        if old_full == text {
            validate_paragraphs(old)?;
            return Ok(old.to_vec());
        }

        let prefix: usize = old_full
            .chars()
            .zip(text.chars())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
        let suffix: usize = old_full[prefix..]
            .chars()
            .rev()
            .zip(text[prefix..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum();
        let old_mid_end = old_full.len() - suffix;
        let inserted = &text[prefix..text.len() - suffix];

        let push_run = |runs: &mut Vec<TextRun>, run: TextRun| {
            if run.text.is_empty() {
                return;
            }
            if let Some(last) = runs.last_mut()
                && last.looks_like(&run)
            {
                last.text.push_str(&run.text);
            } else {
                runs.push(run);
            }
        };

        // Pick insertion run style: when replacing characters, inherit the first
        // replaced run's style; on pure insertion, inherit the run preceding/at the caret.
        let mut insert_style: Option<TextRun> = None;
        if old_mid_end > prefix {
            'find_replaced: for (pi, p) in old.iter().enumerate() {
                for (r, &(rs, re)) in p.runs.iter().zip(&run_spans[pi]) {
                    if re > prefix && rs < old_mid_end {
                        insert_style = Some(r.clone());
                        break 'find_replaced;
                    }
                }
            }
        }
        if insert_style.is_none() {
            for (pi, p) in old.iter().enumerate() {
                for (r, &(rs, re)) in p.runs.iter().zip(&run_spans[pi]) {
                    if rs <= prefix && prefix <= re {
                        insert_style = Some(r.clone());
                        if re > rs || prefix == rs {
                            break;
                        }
                    }
                }
            }
        }
        let mut base_run = insert_style
            .or_else(|| old.iter().find_map(|p| p.runs.first().cloned()))
            .unwrap_or_else(|| TextRun::plain("", size));
        base_run.text.clear();

        let mut result: Vec<Self> = Vec::new();
        let mut current = old[0].without_runs();

        // 1. Emit unchanged prefix (preserving existing hard & soft breaks and styles).
        for (pi, p) in old.iter().enumerate() {
            if pi > 0 {
                let sep = para_spans[pi].0 - 1;
                if sep < prefix {
                    result.push(current);
                    ensure!(result.len() < MAX_PARAGRAPHS_PER_BOX, "paragraph limit");
                    current = p.without_runs();
                } else {
                    break;
                }
            }
            for (r, &(rs, re)) in p.runs.iter().zip(&run_spans[pi]) {
                if rs >= prefix {
                    break;
                }
                let take = &r.text[..re.min(prefix) - rs];
                let mut cloned = r.clone();
                cloned.text = take.to_owned();
                push_run(&mut current.runs, cloned);
            }
        }

        // 2. Emit newly inserted text (splitting only new '\n' into new paragraphs).
        if !inserted.is_empty() {
            for (piece_idx, piece) in inserted.split('\n').enumerate() {
                if piece_idx > 0 {
                    result.push(current);
                    ensure!(result.len() < MAX_PARAGRAPHS_PER_BOX, "paragraph limit");
                    let prev = result.last().unwrap();
                    current = prev.without_runs();
                }
                if !piece.is_empty() {
                    let mut run = base_run.clone();
                    run.text = piece.to_owned();
                    push_run(&mut current.runs, run);
                }
            }
        }

        // 3. Emit unchanged suffix (preserving existing hard & soft breaks and styles).
        // When `current` is empty (e.g., an earlier paragraph and its trailing '\n' were
        // deleted) and the surviving suffix starts right on an original paragraph boundary,
        // adopt that surviving paragraph's direction, alignment, and bullet metadata.
        if current.runs.is_empty()
            && let Some(pi) = para_spans.iter().position(|&(ps, _)| ps == old_mid_end)
        {
            current = old[pi].without_runs();
        }
        for (pi, p) in old.iter().enumerate() {
            if pi > 0 {
                let sep = para_spans[pi].0 - 1;
                if sep >= old_mid_end {
                    result.push(current);
                    ensure!(result.len() < MAX_PARAGRAPHS_PER_BOX, "paragraph limit");
                    current = p.without_runs();
                }
            }
            for (r, &(rs, re)) in p.runs.iter().zip(&run_spans[pi]) {
                if re <= old_mid_end {
                    continue;
                }
                let lo = old_mid_end.saturating_sub(rs);
                let mut cloned = r.clone();
                cloned.text = r.text[lo..].to_owned();
                push_run(&mut current.runs, cloned);
            }
        }
        result.push(current);

        // Keep at least one run per paragraph so style metadata is never lost on empty lines.
        for p in &mut result {
            if p.runs.is_empty() {
                p.runs.push(base_run.clone());
            }
        }
        validate_paragraphs(&result)?;
        Ok(result)
    }

    fn glyph_count(&self) -> usize {
        self.runs
            .iter()
            .map(|r| r.text.chars().count())
            .fold(usize::from(self.list.shows()), usize::saturating_add)
    }

    fn text_bytes(&self) -> usize {
        self.runs
            .iter()
            .map(TextRun::text_bytes)
            .fold(0usize, usize::saturating_add)
    }

    fn approx_bytes(&self) -> usize {
        32 + size_of::<ListItem>()
            + self
                .runs
                .iter()
                .map(TextRun::approx_bytes)
                .fold(0usize, usize::saturating_add)
    }
}

/// Preset shapes and editable freeform outlines.
#[derive(Debug, Clone, PartialEq)]
pub enum ShapeKind {
    Custom(Arc<paths::Outline>),
    TextBox,
    Rect,
    RoundRect,
    Ellipse,
    Diamond,
    Line,
    Arrow,
    /// Any other ready shape, or one of these after its handles were used.
    Ready(Ready),
    /// An outline of the opened file this editor does not draw itself. Its
    /// colours and text can be changed.
    Other,
}

impl ShapeKind {
    /// The ready shape it is. None for an outline of the opened file.
    pub fn ready(&self) -> Option<Ready> {
        Ready::find(match self {
            Self::TextBox | Self::Rect => "rect",
            Self::RoundRect => "roundRect",
            Self::Ellipse => "ellipse",
            Self::Diamond => "diamond",
            Self::Line => "line",
            Self::Arrow => "rightArrow",
            Self::Ready(shape) => return Some(*shape),
            Self::Custom(_) | Self::Other => return None,
        })
    }

    /// `bare`: it has no fill and no outline, so a rectangle is a text box.
    pub(crate) fn of(shape: Ready, bare: bool) -> Self {
        if shape != shape.usual() {
            return Self::Ready(shape);
        }
        match shape.id() {
            "rect" if bare => Self::TextBox,
            "rect" => Self::Rect,
            "roundRect" => Self::RoundRect,
            "ellipse" => Self::Ellipse,
            "diamond" => Self::Diamond,
            "line" => Self::Line,
            "rightArrow" => Self::Arrow,
            _ => Self::Ready(shape),
        }
    }
}

/// Which cell a cell of a table is merged into.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Merged {
    #[default]
    No,
    /// The one before it in the row.
    Before,
    /// The one above it.
    Above,
}

/// A single cell in a slide table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableCell {
    pub format: CellFormat,
    pub origin: Source,
    /// For a new cell, the one of the file it looks like.
    pub like: Source,
    pub merged: Merged,
    pub fill: Option<[u8; 4]>,
    pub paragraphs: Vec<TextParagraph>,
}

impl TableCell {
    pub fn text(text: impl Into<String>, rtl: bool) -> Self {
        Self {
            origin: Source::default(),
            like: Source::default(),
            merged: Merged::No,
            format: CellFormat::default(),
            fill: None,
            paragraphs: vec![TextParagraph::plain(text, 14.0, rtl)],
        }
    }

    fn glyph_count(&self) -> usize {
        self.paragraphs
            .iter()
            .map(TextParagraph::glyph_count)
            .fold(0usize, usize::saturating_add)
    }

    fn text_bytes(&self) -> usize {
        self.paragraphs
            .iter()
            .map(TextParagraph::text_bytes)
            .fold(0usize, usize::saturating_add)
    }

    fn approx_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self
                .paragraphs
                .iter()
                .map(TextParagraph::approx_bytes)
                .fold(0usize, usize::saturating_add)
    }
}

/// A single row in a slide table.
#[derive(Debug, Clone, PartialEq)]
pub struct TableRow {
    pub origin: Source,
    pub height: f32,
    pub cells: Vec<TableCell>,
}

impl TableRow {
    fn glyph_count(&self) -> usize {
        self.cells
            .iter()
            .map(TableCell::glyph_count)
            .fold(0usize, usize::saturating_add)
    }

    fn text_bytes(&self) -> usize {
        self.cells
            .iter()
            .map(TableCell::text_bytes)
            .fold(0usize, usize::saturating_add)
    }

    fn approx_bytes(&self) -> usize {
        24 + self
            .cells
            .iter()
            .map(TableCell::approx_bytes)
            .fold(0usize, usize::saturating_add)
    }
}

/// Supported image encodings for slide media embeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Gif,
    Bmp,
    WebP,
    Tiff,
    Svg,
    Emf,
    Wmf,
}

impl ImageFormat {
    /// Recognize an encoding PowerPoint and the slide renderer both read.
    pub(crate) fn of(bytes: &[u8]) -> Option<Self> {
        if bytes.starts_with(&[1, 0, 0, 0]) && bytes.get(40..44) == Some(b" EMF") {
            return Some(Self::Emf);
        }
        if bytes.starts_with(&[215, 205, 198, 154]) || matches!(bytes, [1 | 2, 0, 9, 0, ..]) {
            return Some(Self::Wmf);
        }
        if bytes
            .iter()
            .take(1024)
            .find(|b| !b.is_ascii_whitespace())
            .is_some_and(|b| *b == b'<')
            || bytes.starts_with(&[239, 187, 191])
        {
            return Some(Self::Svg);
        }
        match image::guess_format(bytes).ok()? {
            image::ImageFormat::WebP => Some(Self::WebP),
            image::ImageFormat::Tiff => Some(Self::Tiff),
            image::ImageFormat::Png => Some(Self::Png),
            image::ImageFormat::Jpeg => Some(Self::Jpeg),
            image::ImageFormat::Gif => Some(Self::Gif),
            image::ImageFormat::Bmp => Some(Self::Bmp),
            _ => None,
        }
    }

    pub(crate) fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Gif => "gif",
            Self::Bmp => "bmp",
            Self::WebP => "webp",
            Self::Tiff => "tiff",
            Self::Svg => "svg",
            Self::Emf => "emf",
            Self::Wmf => "wmf",
        }
    }

    pub(crate) fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Bmp => "image/bmp",
            Self::WebP => "image/webp",
            Self::Tiff => "image/tiff",
            Self::Svg => "image/svg+xml",
            Self::Emf => "image/x-emf",
            Self::Wmf => "image/x-wmf",
        }
    }

    pub(crate) fn can_read(self, bytes: &[u8]) -> bool {
        validate_image_payload(self, bytes).is_ok()
    }
}

/// What an object is that the editor keeps as it was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeptKind {
    Chart,
    Diagram,
    Ole,
    Model,
    Outline,
    Effect,
    Media,
    Connector,
    Picture,
    Group,
    Ink,
    Object,
}

/// Content variants for a slide element.
#[derive(Debug, Clone, PartialEq)]
pub enum ElementKind {
    Chart(crate::chart::Chart),
    SmartArt(crate::diagram::SmartArt),
    Shape {
        shape: ShapeKind,
        fill: Option<[u8; 4]>,
        stroke: Option<([u8; 4], f32)>,
        paragraphs: Vec<TextParagraph>,
    },
    Table {
        style: TableStyle,
        rtl: bool,
        col_widths: Vec<f32>,
        rows: Vec<TableRow>,
    },
    Image {
        format: ImageFormat,
        /// Shared immutable image payload so undo snapshots never duplicate media buffers.
        bytes: Arc<[u8]>,
        alt: String,
        /// The parts cut away; `bounds` is the frame of what stays visible.
        crop: Crop,
        effects: PictureEffects,
        /// Resizing by a corner keeps the proportions.
        lock_ratio: bool,
    },
    /// Something of the opened file without tools of its own. It can be
    /// moved, resized, turned, copied and deleted, and is otherwise saved as
    /// it was. The line of a connector can get another colour and width.
    Kept {
        what: KeptKind,
        /// What the file calls it, for people who can't see it.
        name: String,
        /// It is not shown on the slide.
        hidden: bool,
        /// The line of a connector that is shown.
        stroke: Option<([u8; 4], f32)>,
    },
}

impl ElementKind {
    /// Whether it is on the slide without being shown.
    pub fn is_hidden(&self) -> bool {
        matches!(self, Self::Kept { hidden: true, .. })
    }

    /// The outline of a shape or the line of a connector, which
    /// [`DeckSession::set_shape_paint`] can change. None for what has no such
    /// thing, and an inner None for a shape without an outline.
    pub fn outline(&self) -> Option<Option<([u8; 4], f32)>> {
        match self {
            Self::Shape { stroke, .. }
            | Self::Kept {
                what: KeptKind::Connector,
                hidden: false,
                stroke,
                ..
            } => Some(*stroke),
            _ => None,
        }
    }

    /// The cell with the text of a merged cell.
    pub fn cell(&self, mut row: usize, mut col: usize) -> (usize, usize) {
        if let Self::Table { rows, .. } = self {
            while let Some(cell) = rows.get(row).and_then(|row| row.cells.get(col)) {
                match cell.merged {
                    Merged::Before if col > 0 => col -= 1,
                    Merged::Above if row > 0 => row -= 1,
                    _ => break,
                }
            }
        }
        (row, col)
    }

    pub(crate) fn valid_table(&self) -> bool {
        matches!(self, Self::Table { col_widths, rows, .. }
            if validate_table(col_widths, rows).is_ok())
    }

    fn glyph_count(&self) -> usize {
        match self {
            Self::Shape { paragraphs, .. } => paragraphs
                .iter()
                .map(TextParagraph::glyph_count)
                .fold(0usize, usize::saturating_add),
            Self::Table { rows, .. } => rows
                .iter()
                .map(TableRow::glyph_count)
                .fold(0usize, usize::saturating_add),
            Self::Chart(c) => c.bytes(),
            Self::SmartArt(art) => art.bytes(),
            Self::Image { .. } | Self::Kept { .. } => 0,
        }
    }

    fn text_bytes(&self) -> usize {
        match self {
            Self::Shape { paragraphs, .. } => paragraphs
                .iter()
                .map(TextParagraph::text_bytes)
                .fold(0usize, usize::saturating_add),
            Self::Table { rows, .. } => rows
                .iter()
                .map(TableRow::text_bytes)
                .fold(0usize, usize::saturating_add),
            Self::Chart(c) => c.bytes(),
            Self::SmartArt(art) => art.bytes(),
            Self::Image { alt, .. } => alt.len(),
            Self::Kept { .. } => 0,
        }
    }

    /// Approximate snapshot metadata cost (immutable `Arc<[u8]>` image payloads are shared).
    fn approx_snapshot_bytes(&self) -> usize {
        match self {
            Self::Shape {
                shape, paragraphs, ..
            } => {
                96 + shape.path_cost()
                    + paragraphs
                        .iter()
                        .map(TextParagraph::approx_bytes)
                        .fold(0usize, usize::saturating_add)
            }
            Self::Table {
                col_widths,
                rows,
                style,
                ..
            } => {
                64 + style.id.len()
                    + col_widths.len() * 4
                    + rows
                        .iter()
                        .map(TableRow::approx_bytes)
                        .fold(0usize, usize::saturating_add)
            }
            Self::Chart(c) => 128 + c.bytes() + c.categories.len() * 24 + c.series.len() * 56,
            Self::SmartArt(art) => 128 + art.bytes() + art.nodes().len() * 64,
            Self::Image { alt, .. } => 80 + alt.len(),
            Self::Kept { name, .. } => 32 + name.len(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Starter {
    Title,
    CenteredTitle,
    Subtitle,
    Body(u8),
    Heading(u8),
}

/// A positioned element on an editable slide.
#[derive(Debug, Clone, PartialEq)]
pub struct SlideElement {
    pub(crate) clip: Option<Arc<media::Clip>>,
    pub hyperlink: Option<Hyperlink>,
    /// Original or reassigned layout slot, including custom placeholder indices.
    pub(crate) binding: Option<Binding>,
    /// Placeholder role for starter shapes without an XML source.
    pub(crate) starter: Option<Starter>,
    pub(crate) title: bool,
    pub(crate) footer: Option<footer::Slot>,
    pub(crate) appearance: Appearance,
    /// Endpoints use stable session IDs. The original preset allows lossless saves.
    pub(crate) connector: Option<Connector>,
    pub id: u64,
    pub bounds: Box2,
    pub rotation_deg: f32,
    pub flip: Flip,
    /// How its text stands in it. Only shapes have one.
    pub text_frame: TextFrame,
    /// The groups the element is in, from the outermost to its own. Elements
    /// of a group are next to each other in the order of the slide.
    pub groups: Vec<u64>,
    pub(crate) info: ObjectInfo,
    // Same order as groups. Members share each group's immutable information.
    pub(crate) group_info: Vec<Arc<ObjectInfo>>,
    pub kind: ElementKind,
    pub(crate) ink: Option<Arc<[InkStroke]>>,
    pub(crate) origin: Origin<ElementOrigin>,
    /// Colours and fonts by name are those of the presentation it comes from.
    pub(crate) keep_look: bool,
    /// Search-only text travels with the object across copies and undo.
    pub(crate) regions: Arc<[crate::find::Region]>,
    /// Index among the original ODP page children, or a master object.
    pub(crate) odp_node: Option<crate::odp::Object>,
}

impl SlideElement {
    pub(crate) fn fresh(bounds: Box2, kind: ElementKind) -> Self {
        SlideElement {
            hyperlink: None,
            title: false,
            footer: None,
            id: 0,
            bounds,
            rotation_deg: 0.,
            flip: Flip::default(),
            text_frame: TextFrame::default(),
            groups: vec![],
            info: Default::default(),
            group_info: vec![],
            kind,
            origin: Origin::default(),
            regions: Default::default(),
            ink: None,
            clip: None,
            odp_node: None,
            keep_look: false,
            binding: None,
            starter: None,
            appearance: Default::default(),
            connector: None,
        }
    }

    /// Preserved details without editing tools. Position and supported text
    /// remain independent of the original outline or effects.
    pub fn read_only_content(&self) -> impl Iterator<Item = KeptKind> {
        let object = match self.kind {
            ElementKind::Kept {
                what: KeptKind::Ink,
                ..
            } if self.ink.is_some() => None,
            ElementKind::Kept {
                what: KeptKind::Connector,
                ..
            } => None,
            ElementKind::Kept { what, .. } => Some(what),
            ElementKind::Shape {
                shape: ShapeKind::Other,
                ..
            } => Some(KeptKind::Outline),
            _ => None,
        };
        let effect = self.origin.get().is_some_and(|o| o.preserved_effect);
        object.into_iter().chain(effect.then_some(KeptKind::Effect))
    }

    fn fitted_table(&self, bounds: Box2) -> Result<Option<Self>> {
        let ElementKind::Table {
            col_widths, rows, ..
        } = &self.kind
        else {
            return Ok(None);
        };
        ensure!(
            bounds.w >= col_widths.len() as f32 && bounds.h >= rows.len() as f32,
            "table bounds too small for column/row count"
        );
        let total_w: f32 = col_widths.iter().sum();
        let new_cols: Vec<f32> = if total_w > 0.0 {
            let sx = bounds.w / total_w;
            col_widths.iter().map(|cw| (*cw * sx).max(1.0)).collect()
        } else {
            col_widths.clone()
        };
        let total_h: f32 = rows.iter().map(|r| r.height).sum();
        let new_heights: Vec<f32> = if total_h > 0.0 {
            let sy = bounds.h / total_h;
            rows.iter().map(|r| (r.height * sy).max(1.0)).collect()
        } else {
            rows.iter().map(|r| r.height).collect()
        };
        let final_w = if total_w > 0.0 {
            new_cols.iter().sum()
        } else {
            bounds.w
        };
        let final_h = if total_h > 0.0 {
            new_heights.iter().sum()
        } else {
            bounds.h
        };
        let final_bounds = Box2::new(bounds.x, bounds.y, final_w, final_h);
        validate_bounds(final_bounds)?;
        let mut next = self.clone();
        next.bounds = final_bounds;
        if let ElementKind::Table {
            col_widths, rows, ..
        } = &mut next.kind
        {
            *col_widths = new_cols;
            for (row, height) in rows.iter_mut().zip(new_heights) {
                row.height = height;
            }
        }
        Ok(Some(next))
    }

    fn glyph_count(&self) -> usize {
        self.kind.glyph_count()
    }

    // Members of a group are contiguous. Charge the shared properties only
    // on its first member, including during incremental import and paste.
    fn metadata_bytes(&self, previous: Option<&Self>) -> usize {
        self.info.bytes()
            + self
                .group_info
                .iter()
                .enumerate()
                .filter(|(depth, _)| {
                    previous.is_none_or(|el| el.groups.get(*depth) != self.groups.get(*depth))
                })
                .map(|(_, info)| info.bytes())
                .sum::<usize>()
    }
}

pub use crate::keep::show::{Effect, Motion, Transition, Travel};
mod background;
pub use background::{Background, PictureMode};

/// A take waiting to be written to the package. Reopened takes live in
/// their original parts, like any other embedded PowerPoint media.
#[derive(Debug, Clone, PartialEq)]
pub struct Recording {
    pub wav: Arc<[u8]>,
    pub screen: Option<Arc<[u8]>>,
}

/// An editable presentation slide.
#[derive(Debug, Clone, PartialEq)]
pub struct EditableSlide {
    /// Explicit layout direction. Older presentations may only specify paragraph direction.
    pub(crate) layout_rtl: Option<bool>,
    pub(crate) title_layout: bool,
    pub(crate) skip_title: bool,
    /// A simple fade has no references to shapes, media or other slides.
    pub fade: bool,
    pub motion: Motion,
    pub advance_ms: Option<u32>,
    pub recording: Option<Recording>,
    pub id: u64,
    /// The slide of the opened file this one came from, also as a copy.
    pub opened: Option<usize>,
    pub hidden: bool,
    /// Representative colour for contrast checks and the solid swatch.
    pub background: [u8; 4],
    pub background_fill: Option<Background>,
    /// A resolved master fill must follow a new layout, even if its swatch
    /// happens to match a solid colour explicitly chosen on another slide.
    pub(crate) inherits_background: bool,
    pub hide_master_graphics: bool,
    pub notes: String,
    pub(crate) comments: Option<Arc<Vec<Comment>>>,
    pub(crate) formatted_notes: Option<Arc<notes::Page>>,
    pub elements: Vec<SlideElement>,
    pub(crate) origin: Origin<SlideOrigin>,
    pub(crate) layout: Origin<Layout>,
    /// What did not come along when it was pasted. Each has a number, which
    /// copies of the slide share.
    pub(crate) missed: Vec<(crate::loss::LossKind, u64)>,
    /// Somebody has moved it. The others show where the sections are.
    pub(crate) moved: bool,
    /// The elements among the drawings that only the file has. Empty without any.
    pub(crate) paint_order: Arc<Vec<PaintSlot>>,
}

impl EditableSlide {
    pub(crate) fn body_glyph_count(&self) -> usize {
        self.elements
            .iter()
            .map(SlideElement::glyph_count)
            .fold(0usize, usize::saturating_add)
    }

    pub(crate) fn body_text_bytes(&self) -> usize {
        self.elements
            .iter()
            .enumerate()
            .map(|(i, el)| el.kind.text_bytes() + el.metadata_bytes(self.elements[..i].last()))
            .fold(0usize, usize::saturating_add)
    }

    fn text_bytes(&self) -> usize {
        self.notes
            .len()
            .saturating_add(self.body_text_bytes())
            .saturating_add(self.comment_bytes())
    }

    fn approx_snapshot_bytes(&self) -> usize {
        64 + self.notes.len()
            + std::mem::size_of_val(self.motion.effects.as_slice())
            + self
                .motion
                .effects
                .iter()
                .map(|e| e.path.len())
                .sum::<usize>()
            + std::mem::size_of_val(self.motion.zooms.as_slice())
            + match &self.background_fill {
                Some(Background::Linear { stops, .. } | Background::Radial { stops, .. }) => {
                    std::mem::size_of_val(stops.as_slice())
                }
                _ => 0,
            }
            + self.comment_bytes()
            + std::mem::size_of_val(self.paint_order.as_slice())
            + self
                .formatted_notes
                .as_ref()
                .map_or(0, |page| page.xml.len() + page.words.len())
            + self
                .elements
                .iter()
                .enumerate()
                .map(|(i, el)| {
                    64 + el.groups.len() * 16
                        + el.kind.approx_snapshot_bytes()
                        + el.ink
                            .iter()
                            .flat_map(|strokes| strokes.iter())
                            .map(|s| 32 + s.points.len() * 8)
                            .sum::<usize>()
                        + el.appearance.snapshot_bytes()
                        + el.metadata_bytes(self.elements[..i].last())
                })
                .fold(0usize, usize::saturating_add)
    }

    pub fn element(&self, id: u64) -> Option<&SlideElement> {
        self.elements.iter().find(|el| el.id == id)
    }

    /// Whether the slide keeps everything it had in the file it was opened
    /// from, also what the editor has no tools for.
    pub fn is_kept(&self) -> bool {
        self.origin.get().is_some()
    }

    fn element_mut(&mut self, id: u64) -> Result<&mut SlideElement> {
        self.elements
            .iter_mut()
            .find(|el| el.id == id)
            .ok_or_else(|| anyhow::anyhow!("element not found"))
    }
}

/// How a named loss from a paste is remembered.
fn missed(number: u64) -> (Option<u64>, String) {
    (None, format!("missed {number}"))
}

#[derive(Debug, Clone)]
struct DeckSnapshot {
    source_format: Option<crate::DeckFormat>,
    dimensions: (f32, f32),
    designs_edited: bool,
    origin: Option<crate::Deck>,
    groups: Groups,
    theme: Option<themes::Scheme>,
    shows: Shows,
    show: ShowSettings,
    slides: Vec<EditableSlide>,
    pub(crate) sections: Arc<Sections>,
    guides: Vec<Guide>,
    revision: u64,
    bytes: usize,
    /// The pictures, sound and video on the slides, each once. An edit asks how much the
    /// history holds, and that must not take longer with every slide.
    media: Vec<Arc<[u8]>>,
}

pub(crate) type Groups = HashMap<u64, Arc<GroupOrigin>>;

/// Zero-based positions in presentation order, including repeated visits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomShow<T = usize> {
    pub id: u32,
    pub name: String,
    pub slides: Vec<T>,
}

#[derive(Clone, Debug, Default)]
struct Shows {
    items: Vec<CustomShow<u64>>,
    changed: bool,
}

/// One-based inclusive slide range, or a presentation custom show ID.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShowSettings {
    pub looping: bool,
    pub kiosk: bool,
    pub manual: bool,
    pub no_animation: bool,
    pub no_narration: bool,
    pub range: Option<(usize, usize)>,
    pub custom: Option<u32>,
    pub pen: Option<u32>,
}

/// Stateful slide-deck editing session with bounded undo/redo history.
#[derive(Clone)]
pub struct DeckSession {
    source_format: Option<crate::DeckFormat>,
    pub(crate) designs_edited: bool,
    pub(crate) theme: Option<themes::Scheme>,
    shows: Shows,
    next_show: u64,
    pub(crate) first_number: i64,
    pub(crate) show: ShowSettings,
    width: f32,
    height: f32,
    slides: Vec<EditableSlide>,
    pub(crate) sections: Arc<Sections>,
    pub(crate) guides: Guides,
    next_id: u64,
    revision: u64,
    next_revision: u64,
    saved_revision: u64,
    undo: VecDeque<DeckSnapshot>,
    redo: VecDeque<DeckSnapshot>,
    history_bytes: usize,
    importing: bool,
    /// The presentation this one was opened from, whose other content is
    /// saved with it.
    pub(crate) origin: Option<crate::Deck>,
    pub(crate) group_origins: Groups,
    /// What the opened file holds and no save keeps.
    losses: Vec<crate::loss::Found>,
    import_flattened: bool,
    /// Losses that come from an edit and were already named: the slide, and
    /// what it is about.
    accepted: std::collections::HashSet<(Option<u64>, String)>,
    /// The objects in the file that the editor has no way to make again.
    in_file: Vec<(u64, KeptObject)>,
    /// What the slides that are already read hold, while a file is.
    counted: Option<Counted>,
    /// What was copied last, for a paste into the same presentation.
    clip: Arc<std::sync::Mutex<Option<fragment::Clip>>>,
}

/// The text and media of the first slides. Without it, each object that is read would
/// count all slides before it again.
#[derive(Clone, Default)]
struct Counted {
    slides: usize,
    text: usize,
    media: Tally,
    pictures: Tally,
}

/// Payloads by what is in them. The same file can have been inserted twice, or be there
/// as two parts: that is one.
#[derive(Clone, Default)]
struct Payloads {
    /// By their addresses, so what is shared already is not compared. They stay alive here,
    /// for no other one to get the same address.
    seen: HashMap<usize, Arc<[u8]>>,
    known: HashMap<Print, Vec<Arc<[u8]>>>,
}

impl Payloads {
    fn has(&self, bytes: &Arc<[u8]>) -> bool {
        self.seen.contains_key(&address(bytes))
            || self
                .known
                .get(&fingerprint(bytes))
                .is_some_and(|known| known.contains(bytes))
    }

    /// Whether it is a new one.
    fn add(&mut self, bytes: &Arc<[u8]>) -> bool {
        if self.seen.insert(address(bytes), bytes.clone()).is_some() {
            return false;
        }
        let known = self.known.entry(fingerprint(bytes)).or_default();
        let new = !known.contains(bytes);
        if new {
            known.push(bytes.clone());
        }
        new
    }
}

/// Payloads, and the bytes of all of them.
#[derive(Clone, Default)]
struct Tally {
    payloads: Payloads,
    bytes: usize,
}

impl Tally {
    fn add(&mut self, bytes: &Arc<[u8]>) {
        if self.payloads.add(bytes) {
            self.bytes = self.bytes.saturating_add(bytes.len());
        }
    }

    /// The bytes with `more`, each payload once.
    fn with<'a>(this: Option<&Self>, more: impl Iterator<Item = &'a Arc<[u8]>>) -> usize {
        unique_media(more)
            .filter(|bytes| this.is_none_or(|this| !this.payloads.has(bytes)))
            .map(|bytes| bytes.len())
            .fold(this.map_or(0, |this| this.bytes), usize::saturating_add)
    }
}

/// An object the editor only keeps, by its place in the opened file. Copies of it have the
/// same one.
#[derive(Clone, PartialEq, Eq, Hash)]
struct KeptObject {
    kind: crate::loss::LossKind,
    deck: usize,
    path: String,
    start: usize,
}

impl std::fmt::Debug for DeckSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeckSession")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("slides", &self.slides)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

impl DeckSession {
    /// Whether import converted some slides to pictures.
    pub fn import_flattened(&self) -> bool {
        self.import_flattened
    }

    /// Source presentation format tracked from import (or assigned explicitly).
    pub fn source_format(&self) -> Option<crate::DeckFormat> {
        self.source_format
    }

    /// Override the tracked presentation container format for subsequent native saves.
    pub fn set_source_format(&mut self, format: Option<crate::DeckFormat>) {
        self.source_format = format;
    }

    pub(crate) fn set_slide_layout_rtl(&mut self, index: usize, rtl: Option<bool>) {
        if let Some(slide) = self.slides.get_mut(index) {
            slide.layout_rtl = rtl;
        }
    }

    pub(crate) fn set_slide_title_layout(&mut self, index: usize, title_layout: bool) {
        if let Some(slide) = self.slides.get_mut(index) {
            slide.title_layout = title_layout;
        }
    }

    pub(crate) fn mark_element_starter(
        &mut self,
        slide_index: usize,
        id: u64,
        title: bool,
        starter: Starter,
    ) {
        if let Some(slide) = self.slides.get_mut(slide_index)
            && let Ok(el) = slide.element_mut(id)
        {
            el.title = title;
            el.starter = Some(starter);
        }
    }

    pub(crate) fn remap_internal_markdown_links(&mut self, slide_ids: &[u64]) {
        for slide in &mut self.slides {
            for el in &mut slide.elements {
                if let ElementKind::Shape { paragraphs, .. } = &mut el.kind {
                    for run in paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
                        if let Some(Hyperlink::Slide(idx)) = run.hyperlink {
                            run.hyperlink =
                                slide_ids.get(idx as usize).copied().map(Hyperlink::Slide);
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn clear_history_and_mark_clean(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.history_bytes = 0;
        self.revision = 0;
        self.next_revision = 1;
        self.saved_revision = 0;
    }

    /// Project a single slide for the editor's canvas and thumbnail workers.
    /// The isolated session carries neither undo history nor unrelated media.
    pub fn single_slide(&self, index: usize) -> Result<Self> {
        let mut copy = Self::new_blank(SlideAspect::Custom {
            width: self.width,
            height: self.height,
        })?;
        copy.slides[0] = self.slide(index).context("invalid slide")?.clone();
        copy.source_format = self.source_format;
        copy.first_number = self.first_number + index as i64;
        copy.next_id = self.next_id;
        copy.origin = self.origin.clone();
        copy.guides = self.guides.clone();
        copy.show = self.show.clone();
        copy.group_origins = self.group_origins.clone();
        Ok(copy)
    }

    /// This presentation as it is now, without the steps that undo can take back: what
    /// another thread needs to write it.
    pub fn without_history(&self) -> Self {
        Self {
            source_format: self.source_format,
            width: self.width,
            height: self.height,
            theme: self.theme.clone(),
            first_number: self.first_number,
            slides: self.slides.clone(),
            sections: self.sections.clone(),
            guides: self.guides.clone(),
            show: self.show.clone(),
            shows: self.shows.clone(),
            next_show: self.next_show,
            next_id: self.next_id,
            revision: self.revision,
            next_revision: self.next_revision,
            saved_revision: self.saved_revision,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            history_bytes: 0,
            importing: false,
            designs_edited: self.designs_edited,
            origin: self.origin.clone(),
            group_origins: self.group_origins.clone(),
            losses: self.losses.clone(),
            import_flattened: self.import_flattened,
            accepted: self.accepted.clone(),
            in_file: self.in_file.clone(),
            counted: None,
            clip: Default::default(),
        }
    }

    /// Without all that ties it to the file it was opened from. Also tells which objects
    /// are gone, since only that file has them.
    pub(crate) fn apart(&self) -> (Self, Vec<KeptKind>) {
        let mut plain = self.without_history();
        plain.origin = None;
        plain.group_origins = Groups::new();
        let mut gone = vec![];
        for slide in &mut plain.slides {
            slide.origin = Origin::default();
            slide.layout = Origin::default();
            slide.elements.retain_mut(|el| {
                el.origin = Origin::default();
                if let Some(binding) = &mut el.binding {
                    binding.clear_inheritance();
                }
                match &el.kind {
                    ElementKind::Kept { .. } if el.connector.is_some() => true,
                    ElementKind::Kept { what, .. } => {
                        gone.push(*what);
                        false
                    }
                    _ => true,
                }
            });
            slide.fit_paint_order();
        }
        (plain, gone)
    }

    /// Open a presentation for editing. The slides of a PowerPoint file keep
    /// all that is on them. A slide that can't be edited like that becomes a
    /// rendered picture; the host supplies the rasterizer so core stays
    /// renderer-free.
    pub fn import(
        deck: &crate::Deck,
        raster: impl Fn(&crate::Slide) -> Result<Vec<u8>>,
    ) -> Result<(Self, bool)> {
        if let crate::DeckSource::Markdown(src) = &deck.inner.source {
            for i in 0..deck.len() {
                let slide = deck.slide(i).context("missing slide")?;
                ensure!(!slide.truncated, "incomplete slide");
            }
            return Ok(((*src.session).clone(), false));
        }
        // What opens like this can be saved again.
        if let Ok(source) = crate::keep::source(deck)
            && let Ok(opened) = Self::read(deck, &raster, source)
            && crate::keep::assemble(&opened.0).is_ok()
        {
            return Ok(opened);
        }
        if let crate::DeckSource::Odp(src) = &deck.inner.source
            && crate::keep::design::saved(&src.parts)
        {
            let restored = Self::read(deck, &raster, crate::keep::Import::Designs).and_then(
                |(plain, flattened)| {
                    ensure!(!flattened, "a slide became a picture");
                    plain.restore_designs(&src.parts)
                },
            );
            // Not the error: it can have the name of a part.
            let whole = restored.is_ok();
            crate::diagnostics::Event::DesignsRestored { whole }.record();
            if let Ok(restored) = restored {
                return Ok((restored, false));
            }
            // The slides still show what the file has drawn of its designs.
        }
        Self::read(deck, &raster, crate::keep::Import::Objects)
    }

    /// Import a presentation the way one is that can't be put together again.
    #[doc(hidden)]
    pub fn import_apart(
        deck: &crate::Deck,
        raster: impl Fn(&crate::Slide) -> Result<Vec<u8>>,
    ) -> Result<(Self, bool)> {
        if let crate::DeckSource::Markdown(src) = &deck.inner.source {
            for i in 0..deck.len() {
                let slide = deck.slide(i).context("missing slide")?;
                ensure!(!slide.truncated, "incomplete slide");
            }
            return Ok(((*src.session).clone(), false));
        }
        Self::read(deck, &raster, crate::keep::Import::Objects)
    }

    fn read(
        deck: &crate::Deck,
        raster: &impl Fn(&crate::Slide) -> Result<Vec<u8>>,
        source: crate::keep::Import,
    ) -> Result<(Self, bool)> {
        let first = deck.slide(0).context("empty presentation")?;
        let mut session = Self::new_blank(SlideAspect::Custom {
            width: first.page.width,
            height: first.page.height,
        })?;
        session.source_format = deck.source_format();
        let mut held = vec![];
        let mut media = crate::ppt::Media::new(MAX_DECK_MEDIA_BYTES);
        let mut remaining_text = MAX_DECK_TEXT_BYTES;
        let mut search_room = MAX_DECK_TEXT_BYTES;
        if let crate::DeckSource::Pptx(src) = &deck.inner.source {
            session.first_number = src.first_number;
        }
        session.importing = true;
        session.counted = Some(Counted::default());
        ensure!(deck.len() <= MAX_EDIT_SLIDES, "incomplete presentation");
        let mut gave_up = false;
        for i in 0..deck.len() {
            session.count_slides(i);
            let slide = deck.slide(i).context("missing slide")?;
            let mut too_much = false;
            let kept = match &deck.inner.source {
                crate::DeckSource::Pptx(src) if source != crate::keep::Import::Objects => {
                    let before = (media.mark(), remaining_text, search_room);
                    match src.kept(deck, i, &mut media, &mut remaining_text, &mut search_room) {
                        Ok(kept) => kept,
                        Err(error) => {
                            // Too much in the presentation is no fault of this slide. One
                            // that is too much by itself leaves the others as they are.
                            let mut all = crate::ppt::Media::new(MAX_DECK_MEDIA_BYTES);
                            let (mut text, mut room) = (MAX_DECK_TEXT_BYTES, MAX_DECK_TEXT_BYTES);
                            let alone = src.kept(deck, i, &mut all, &mut text, &mut room);
                            if alone.is_ok() {
                                return Err(error);
                            }
                            media.back_to(before.0);
                            (remaining_text, search_room) = (before.1, before.2);
                            too_much = true;
                            None
                        }
                    }
                }
                _ => None,
            };
            gave_up |= too_much;
            // What the viewer can't draw is still in the file when the slide
            // is kept, but would be lost from any other.
            ensure!(kept.is_some() || !slide.truncated, "incomplete slide");
            if i > 0 {
                session.add_slide(None, SlideLayoutKind::Blank, false)?;
            }
            session.set_slide_notes(i, slide.notes.clone())?;
            if !slide.annotations.is_empty() {
                session.slides[i].comments = Some(Arc::new(slide.annotations.clone()));
            }
            remaining_text = remaining_text
                .checked_sub(slide.notes.len())
                .context("deck text budget exceeded")?;
            session.set_slide_hidden(i, deck.is_hidden(i))?;
            session.slides[i].opened = Some(i);
            if let Some(mut opened) = kept {
                let groups = opened
                    .groups
                    .into_iter()
                    .map(|(id, group)| (id, Arc::new(group)))
                    .collect();
                session.renumber(&mut opened.slide.elements, &groups);
                for el in &mut opened.slide.elements {
                    el.id = session.alloc_id();
                }
                let new = &mut session.slides[i];
                new.layout_rtl = opened.slide.layout_rtl;
                new.title_layout = opened.slide.title_layout;
                new.fade = opened.slide.fade;
                new.motion = deck.motion(i);
                new.motion.bind(&opened.slide.elements);
                new.advance_ms = opened.slide.advance_ms;
                new.background = opened.slide.background;
                new.background_fill = opened.slide.background_fill;
                new.inherits_background = opened.slide.inherits_background;
                new.hide_master_graphics = opened.slide.hide_master_graphics;
                new.elements = opened.slide.elements;
                new.resolve_connections();
                new.origin = opened.slide.origin;
                new.layout = opened.slide.layout;
                if source == crate::keep::Import::Package {
                    session.origin = Some(deck.clone());
                }
                held.push(Held::Whole);
                continue;
            }
            let media_before_slide = media.mark();
            let native = match &deck.inner.source {
                crate::DeckSource::Pptx(src) => {
                    match src.editable(i, &mut media, &mut remaining_text, &mut search_room) {
                        // This slide becomes a picture beside those that are kept.
                        Err(_) if too_much => None,
                        native => native?,
                    }
                }
                crate::DeckSource::Odp(src) => src.editable(
                    (i, source == crate::keep::Import::Designs),
                    session.slides[i].clone(),
                    &mut media,
                    &mut remaining_text,
                    &mut search_room,
                    raster,
                )?,
                _ => None,
            };
            let paper = session.slides[i].background;
            let mut place = |source: EditableSlide| -> Result<()> {
                session.slides[i].layout_rtl = source.layout_rtl;
                session.slides[i].title_layout = source.title_layout;
                session.slides[i].fade = source.fade;
                session.slides[i].motion = source.motion;
                session.slides[i].advance_ms = source.advance_ms;
                session.set_slide_background(i, source.background)?;
                session.slides[i].background_fill = source.background_fill;
                session.slides[i].inherits_background = source.inherits_background;
                session.slides[i].hide_master_graphics = source.hide_master_graphics;
                let mut elements = source.elements;
                session.renew_groups(&mut elements);
                let mut ids = Vec::with_capacity(elements.len());
                for el in elements {
                    ids.push(session.add(i, el)?);
                }
                // Until now the order had their places instead of their IDs.
                session.slides[i].paint_order =
                    arrange::renamed(&source.paint_order, |at| ids.get(at as usize).copied());
                Ok(())
            };
            // More than the editor holds on one slide makes a picture of this
            // slide only.
            let placed = native.is_some_and(|source| place(source).is_ok());
            held.push(if placed { Held::Objects } else { Held::Picture });
            if !placed {
                session.slides[i].elements.clear();
                session.slides[i].paint_order = Default::default();
                session.slides[i].background = paper;
                session.slides[i].background_fill = None;
                session.slides[i].hide_master_graphics = false;
                session.slides[i].fade = false;
                session.slides[i].advance_ms = deck.advance_ms(i);
                // Discard unused media, but keep the text charged by editable().
                // The import budget covers all text scanned, even on slides
                // that could not be represented as editable objects.
                media.back_to(media_before_slide);
                // The picture stays as it is, so it waits for the right fonts.
                crate::fonts::wait_for_fonts();
                let slide = deck.slide(i).context("missing slide")?;
                session.add_element(
                    i,
                    slide.canvas(),
                    ElementKind::Image {
                        format: ImageFormat::Png,
                        bytes: raster(&slide)?.into(),
                        alt: String::new(),
                        crop: Crop::default(),
                        effects: Default::default(),
                        lock_ratio: true,
                    },
                )?;
                let el = &mut session.slides[i].elements[0];
                el.regions = match &deck.inner.source {
                    crate::DeckSource::Pptx(src) => {
                        src.picture_regions(i, el.bounds, &mut search_room)
                    }
                    crate::DeckSource::Odp(src) => {
                        src.picture_regions(i, el.bounds, &mut search_room)
                    }
                    _ => Default::default(),
                };
            }
        }
        session.counted = None;
        ensure!(
            !gave_up || held.contains(&Held::Whole),
            "no slide can be kept"
        );
        if let Some(parts) = session.origin.as_ref().and_then(crate::Deck::parts) {
            crate::keep::read_links(parts, &mut session.slides)?;
            let ids: Vec<_> = session.slides.iter().map(|s| s.id).collect();
            for slide in &mut session.slides {
                slide.motion.zooms.retain_mut(|zoom| {
                    let Some(id) = ids.get(zoom.destination as usize) else {
                        return false;
                    };
                    zoom.destination = *id;
                    true
                });
            }
            session.sections = Arc::new(Sections::read(parts, &session.slides));
            session.guides = crate::keep::guides(parts);
            session.show = crate::keep::show::read(parts);
            for show in deck.custom_shows() {
                session.next_show = session.next_show.max(u64::from(show.id) + 1);
                session.shows.items.push(CustomShow {
                    id: show.id,
                    name: show.name,
                    slides: show.slides.iter().map(|i| session.slides[*i].id).collect(),
                });
            }
        }
        if let crate::DeckSource::Odp(src) = &deck.inner.source {
            session.theme = themes::Scheme::from_odp(&src.parts);
            let ids: Vec<_> = session.slides.iter().map(|s| s.id).collect();
            let resolve = |link: &mut Option<Hyperlink>| {
                if let Some(Hyperlink::Slide(i)) = link {
                    *link = ids.get(*i as usize).copied().map(Hyperlink::Slide);
                }
            };
            for el in session.slides.iter_mut().flat_map(|s| &mut s.elements) {
                resolve(&mut el.hyperlink);
                if let ElementKind::Table { rows, .. } = &mut el.kind {
                    let cells = rows.iter_mut().flat_map(|row| &mut row.cells);
                    let paragraphs = cells.flat_map(|cell| &mut cell.paragraphs);
                    for r in paragraphs.flat_map(|p| &mut p.runs) {
                        resolve(&mut r.hyperlink);
                    }
                }
                if let ElementKind::Shape { paragraphs, .. } = &mut el.kind {
                    for r in paragraphs.iter_mut().flat_map(|p| &mut p.runs) {
                        resolve(&mut r.hyperlink);
                        if r.origin.live == Some(footer::Field::Number) {
                            el.footer = Some(footer::Slot::Number);
                        }
                        if matches!(r.origin.live, Some(footer::Field::Date(_))) {
                            el.footer = Some(footer::Slot::Date);
                        }
                    }
                }
            }
        } else if session.origin.is_some() {
            session.theme = themes::Scheme::from_pptx(&session);
        }
        session.refresh_fields();
        session.importing = false;
        session.import_flattened = held.contains(&Held::Picture);
        let count = |kind: Held| held.iter().filter(|h| **h == kind).count();
        crate::diagnostics::Event::SlidesHeld {
            whole: count(Held::Whole),
            objects: count(Held::Objects),
            pictures: count(Held::Picture),
        }
        .record();
        session.losses = match &deck.inner.source {
            crate::DeckSource::Pptx(src) => src.losses(&held),
            crate::DeckSource::Odp(_) => crate::loss::opendocument(&held),
            crate::DeckSource::Static(_) | crate::DeckSource::Markdown(_) => vec![],
        };
        session.mark_clean();
        let flattened = session.import_flattened;
        Ok((session, flattened))
    }

    /// What a save would leave out of the opened file, with the slides as
    /// they are numbered now. A deleted slide takes its losses with it.
    pub fn losses(&self) -> Vec<crate::loss::Loss> {
        let mut found = vec![];
        for &(kind, opened) in &self.losses {
            if opened.is_none() {
                found.push((kind, None));
                continue;
            }
            let here = self.slides.iter().enumerate();
            found.extend(
                here.filter(|(_, s)| s.opened == opened)
                    .map(|(i, _)| (kind, Some(i + 1))),
            );
        }
        for (i, slide) in self.slides.iter().enumerate() {
            for (kind, number) in &slide.missed {
                if !self.accepted.contains(&missed(*number)) {
                    found.push((*kind, Some(i + 1)));
                }
            }
        }
        for lost in crate::keep::lost(self) {
            if !self.accepted.contains(&self.about(&lost)) {
                found.push((lost.kind, lost.slide.map(|i| i + 1)));
            }
        }
        found.sort_unstable();
        found.dedup();
        let mut out: Vec<crate::loss::Loss> = vec![];
        for (kind, slide) in found {
            match out.last_mut() {
                Some(last) if last.kind == kind && last.slides.is_empty() == slide.is_none() => {
                    last.slides.extend(slide);
                }
                _ => out.push(crate::loss::Loss {
                    kind,
                    slides: slide.into_iter().collect(),
                }),
            }
        }
        out
    }

    /// Each with the ID of its slide.
    fn kept_objects(&self) -> Vec<(u64, KeptObject)> {
        use crate::loss::LossKind::{Charts, Embedded, Other, SmartArt, Video};
        let mut found = vec![];
        for slide in &self.slides {
            for el in &slide.elements {
                let ElementKind::Kept { what, .. } = el.kind else {
                    continue;
                };
                let kind = match what {
                    // The editor draws these itself.
                    KeptKind::Connector | KeptKind::Ink => continue,
                    KeptKind::Chart => Charts,
                    KeptKind::Diagram => SmartArt,
                    KeptKind::Ole | KeptKind::Model => Embedded,
                    KeptKind::Media => Video,
                    _ => Other,
                };
                if let Some(origin) = el.origin.get() {
                    let object = KeptObject {
                        kind,
                        deck: origin.deck.key(),
                        path: origin.path.clone(),
                        start: origin.range.start,
                    };
                    found.push((slide.id, object));
                }
            }
        }
        found
    }

    /// What somebody deleted or replaced since the last save that the editor can't make
    /// again. The next save takes it out of the file. One that is on another slide now is
    /// not gone, and a deleted slide takes its objects with it.
    pub fn deleted_objects(&self) -> Vec<crate::loss::Loss> {
        fn take<K: std::hash::Hash + Eq>(counts: &mut HashMap<K, usize>, key: &K) -> bool {
            match counts.get_mut(key) {
                Some(count) if *count > 0 => {
                    *count -= 1;
                    true
                }
                _ => false,
            }
        }
        let numbers: HashMap<_, _> = (1..).zip(&self.slides).map(|(i, s)| (s.id, i)).collect();
        let now = self.kept_objects();
        let mut here = HashMap::<_, usize>::new();
        for (slide, object) in &now {
            *here.entry((*slide, object)).or_default() += 1;
        }
        let missing: Vec<_> = self
            .in_file
            .iter()
            .filter(|(slide, _)| numbers.contains_key(slide))
            .filter(|(slide, object)| !take(&mut here, &(*slide, object)))
            .collect();
        // Those that are left can be the missing ones, on another slide.
        let mut elsewhere = HashMap::<_, usize>::new();
        for ((_, object), count) in here {
            *elsewhere.entry(object).or_default() += count;
        }
        let mut gone = std::collections::BTreeMap::<_, Vec<usize>>::new();
        for (slide, object) in missing {
            if !take(&mut elsewhere, &object) {
                gone.entry(object.kind).or_default().push(numbers[slide]);
            }
        }
        gone.into_iter()
            .map(|(kind, mut slides)| {
                slides.sort_unstable();
                slides.dedup();
                crate::loss::Loss { kind, slides }
            })
            .collect()
    }

    fn about(&self, lost: &crate::keep::Lost) -> (Option<u64>, String) {
        let slide = lost.slide.and_then(|i| self.slides.get(i));
        (slide.map(|slide| slide.id), lost.what.clone())
    }

    /// A preview may be exported after confirmation, but must never take
    /// the place of the original slide. Direct XML patches are still safe.
    pub fn can_rewrite_original(&self) -> bool {
        !self.losses.iter().any(|(kind, opened)| {
            *kind == crate::loss::LossKind::Picture
                && self.slides.iter().any(|s| s.opened == *opened)
        })
    }

    /// Keep the warning for a future conversion to .pptx.
    pub fn accept_pptm_losses(&mut self) {
        let macros = self.losses.contains(&(crate::loss::LossKind::Macros, None));
        self.accept_losses();
        if macros {
            self.losses.push((crate::loss::LossKind::Macros, None));
        }
    }

    /// The document is now a file without this content, so the next save has
    /// nothing more to say about it. A deleted slide that undo brings back does.
    pub fn accept_losses(&mut self) {
        // Undo can put content back on disk. Only losses still present
        // in this save carry the user's consent into the next one.
        crate::diagnostics::Event::AcceptLosses.record();
        self.accepted.clear();
        for lost in crate::keep::lost(self) {
            let about = self.about(&lost);
            self.accepted.insert(about);
        }
        let here = self.slides.iter().flat_map(|slide| &slide.missed);
        self.accepted
            .extend(here.map(|(_, number)| missed(*number)));
        let slides = &self.slides;
        self.losses
            .retain(|(_, opened)| opened.is_some() && !slides.iter().any(|s| s.opened == *opened));
    }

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
            source_format: None,
            theme: None,
            first_number: 1,
            width,
            height,
            slides: Vec::new(),
            guides: Guides::default(),
            sections: Arc::default(),
            show: ShowSettings::default(),
            shows: Shows::default(),
            next_show: 0,
            next_id: 1,
            revision: 0,
            next_revision: 1,
            saved_revision: 0,
            undo: VecDeque::new(),
            redo: VecDeque::new(),
            history_bytes: 0,
            importing: false,
            designs_edited: false,
            origin: None,
            group_origins: Groups::new(),
            losses: vec![],
            accepted: Default::default(),
            in_file: Default::default(),
            counted: None,
            clip: Default::default(),
            import_flattened: false,
        };
        let slide = session.build_layout_slide(None, layout, rtl);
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
        self.revision != self.saved_revision
    }

    pub fn mark_clean(&mut self) {
        self.saved_revision = self.revision;
        self.in_file = self.kept_objects();
    }

    /// The presentation came from somewhere else than its file, and no undo leads back to
    /// what that file has.
    pub fn mark_unsaved(&mut self) {
        self.saved_revision = u64::MAX;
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
        let cur_bytes = self.estimate_snapshot_bytes();
        if cur_bytes <= MAX_UNDO_BYTES {
            let current = self.capture_snapshot(cur_bytes);
            self.history_bytes = self.history_bytes.saturating_add(current.bytes);
            self.redo.push_back(current);
        } else {
            for r in self.redo.drain(..) {
                self.history_bytes = self.history_bytes.saturating_sub(r.bytes);
            }
        }
        self.source_format = prev.source_format;
        (self.width, self.height) = prev.dimensions;
        self.designs_edited = prev.designs_edited;
        self.theme = prev.theme;
        self.origin = prev.origin;
        self.group_origins = prev.groups;
        self.sections = prev.sections;
        self.slides = prev.slides;
        self.show = prev.show;
        self.shows = prev.shows;
        self.guides.lines = prev.guides;
        self.revision = prev.revision;
        self.trim_history();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop_back() else {
            return false;
        };
        self.history_bytes = self.history_bytes.saturating_sub(next.bytes);
        let cur_bytes = self.estimate_snapshot_bytes();
        if cur_bytes <= MAX_UNDO_BYTES {
            let current = self.capture_snapshot(cur_bytes);
            self.history_bytes = self.history_bytes.saturating_add(current.bytes);
            self.undo.push_back(current);
        } else {
            for u in self.undo.drain(..) {
                self.history_bytes = self.history_bytes.saturating_sub(u.bytes);
            }
        }
        self.source_format = next.source_format;
        (self.width, self.height) = next.dimensions;
        self.designs_edited = next.designs_edited;
        self.theme = next.theme;
        self.origin = next.origin;
        self.group_origins = next.groups;
        self.sections = next.sections;
        self.slides = next.slides;
        self.show = next.show;
        self.shows = next.shows;
        self.guides.lines = next.guides;
        self.revision = next.revision;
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
        let beside = self.slides.get(insert_at.saturating_sub(1));
        let beside = beside.and_then(|slide| self.layout_beside(slide, layout));
        let slide = match beside {
            Some(design) if layout != SlideLayoutKind::Blank && !self.importing => {
                self.slide_from_design(design, rtl, Some(layout))?
            }
            _ => self.build_layout_slide(beside, layout, rtl),
        };
        self.insert_new_slide(insert_at, slide)
    }

    fn insert_new_slide(&mut self, insert_at: usize, slide: EditableSlide) -> Result<usize> {
        ensure!(
            self.total_text_bytes().saturating_add(slide.text_bytes()) <= MAX_DECK_TEXT_BYTES,
            "deck text budget exceeded"
        );
        self.push_undo();
        self.slides.insert(insert_at, slide);
        if insert_at + 1 < self.slides.len() {
            self.refresh_fields();
        }
        self.trim_history();
        Ok(insert_at)
    }

    /// Duplicate the slide at `index`, assigning fresh element and slide IDs.
    pub fn duplicate_slide(&mut self, index: usize) -> Result<usize> {
        ensure!(index < self.slides.len(), "slide index out of range");
        ensure!(
            self.slides.len() < MAX_EDIT_SLIDES,
            "slide limit exceeded ({MAX_EDIT_SLIDES})"
        );
        let added_text = self.slides[index].text_bytes();
        ensure!(
            self.total_text_bytes().saturating_add(added_text) <= MAX_DECK_TEXT_BYTES,
            "deck text budget exceeded"
        );
        self.push_undo();
        let mut copy = self.slides[index].clone();
        copy.id = self.alloc_id();
        // There is no page in the file for the copy.
        copy.paint_order = Default::default();
        // Older ones stay older: that tells the one of the file from a copy.
        let mut by_age: Vec<&mut SlideElement> = copy.elements.iter_mut().collect();
        by_age.sort_by_key(|el| el.id);
        let mut ids = HashMap::new();
        for el in by_age {
            let new = self.alloc_id();
            ids.insert(el.id, new);
            el.id = new;
        }
        ready::remap(&mut copy.elements, &ids);
        copy.motion.remap(&ids);
        self.renew_groups(&mut copy.elements);
        let insert_at = index + 1;
        self.slides.insert(insert_at, copy);
        self.refresh_fields();
        self.trim_history();
        Ok(insert_at)
    }

    /// Delete the slide at `index`. Refuses to delete the final remaining slide.
    pub fn delete_slide(&mut self, index: usize) -> Result<()> {
        ensure!(index < self.slides.len(), "slide index out of range");
        ensure!(self.slides.len() > 1, "cannot delete the only slide");
        self.push_undo();
        let deleted = self.slides.remove(index).id;
        // Keep the positions of cut slides. custom_shows resolves only IDs
        // still in the deck, so an ordinary deletion disappears on save.
        self.shows.changed |= self
            .shows
            .items
            .iter()
            .any(|show| show.slides.contains(&deleted));
        self.refresh_fields();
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
        let mut slide = self.slides.remove(from);
        slide.moved = true;
        self.slides.insert(to, slide);
        self.refresh_fields();
        Ok(())
    }

    pub(crate) fn changed_shows(&self) -> Option<Vec<CustomShow>> {
        self.shows.changed.then(|| self.custom_shows())
    }

    pub fn custom_shows(&self) -> Vec<CustomShow> {
        if self.shows.items.is_empty() {
            return vec![];
        }
        let positions: HashMap<_, _> = self
            .slides
            .iter()
            .enumerate()
            .map(|(i, s)| (s.id, i))
            .collect();
        self.shows
            .items
            .iter()
            .map(|s| CustomShow {
                id: s.id,
                name: s.name.clone(),
                slides: s
                    .slides
                    .iter()
                    .filter_map(|id| positions.get(id).copied())
                    .collect(),
            })
            .collect()
    }

    /// Create (None) or replace one show in one undo step.
    pub fn save_custom_show(
        &mut self,
        id: Option<u32>,
        name: &str,
        slides: &[usize],
    ) -> Result<u32> {
        let name = name.trim();
        ensure!(
            !name.is_empty() && !name.chars().any(char::is_control) && !slides.is_empty(),
            "missing name or slides"
        );
        ensure!(
            !self
                .shows
                .items
                .iter()
                .any(|s| Some(s.id) != id && s.name == name),
            "duplicate name"
        );
        let at = id
            .map(|v| {
                self.shows
                    .items
                    .iter()
                    .position(|s| s.id == v)
                    .context("unknown show")
            })
            .transpose()?;
        let id = match id {
            Some(v) => v,
            None => u32::try_from(self.next_show)?,
        };
        let slides = slides
            .iter()
            .map(|i| self.slide(*i).map(|s| s.id).context("unknown slide"))
            .collect::<Result<Vec<_>>>()?;
        let show = CustomShow {
            id,
            name: name.into(),
            slides,
        };
        if at.is_some_and(|i| self.shows.items[i] == show) {
            return Ok(id);
        }
        self.push_undo();
        if let Some(i) = at {
            self.shows.items[i] = show;
        } else {
            self.shows.items.push(show);
            self.next_show += 1;
        }
        self.shows.changed = true;
        Ok(id)
    }

    pub fn delete_custom_show(&mut self, id: u32) -> Result<()> {
        let at = self
            .shows
            .items
            .iter()
            .position(|s| s.id == id)
            .context("unknown show")?;
        self.push_undo();
        self.shows.items.remove(at);
        self.shows.changed = true;
        if self.show.custom == Some(id) {
            self.show.custom = None;
        }
        Ok(())
    }

    pub fn show_settings(&self) -> &ShowSettings {
        &self.show
    }

    /// Commit timings and takes together, including the case where only
    /// the voice changed. Check the resulting package before touching undo.
    pub fn record_show(&mut self, takes: Vec<(usize, u32, Recording)>) -> Result<()> {
        ensure!(!takes.is_empty(), "empty recording");
        let mut candidate = self.without_history();
        candidate.show.manual = false;
        candidate.show.no_narration = false;
        for (i, ms, take) in takes {
            ensure!(
                ms > 0
                    && take.wav.starts_with(b"RIFF")
                    && take.wav.get(8..12) == Some(b"WAVE")
                    && take
                        .screen
                        .as_ref()
                        .is_none_or(|v| v.len() <= MAX_IMAGE_BYTES && v.starts_with(b"GIF")),
                "invalid recording"
            );
            let slide = candidate.slides.get_mut(i).context("invalid slide")?;
            slide.advance_ms = Some(ms);
            // The new take replaces the voice the slide was opened with.
            slide
                .elements
                .retain(|el| el.clip().is_none_or(|c| !c.play.narrates()));
            slide.tidy_groups();
            slide.recording = Some(take);
        }
        ensure!(
            candidate.total_media_bytes() <= MAX_DECK_MEDIA_BYTES,
            "recording too large"
        );
        crate::write::check_size(&candidate)?;
        self.push_undo();
        self.show = candidate.show;
        self.slides = candidate.slides;
        self.trim_history();
        Ok(())
    }

    /// Apply a rehearsal (or a single slide edit) in one undo step.
    pub fn set_show(&mut self, show: ShowSettings, times: &[(usize, Option<u32>)]) -> Result<()> {
        ensure!(
            times.iter().all(|(i, _)| *i < self.slides.len()),
            "invalid slide"
        );
        ensure!(show.pen.is_none_or(|rgb| rgb <= 0xffffff), "invalid pen");
        ensure!(
            show.range.is_none() || show.custom.is_none(),
            "choose a range or custom show"
        );
        if show.custom != self.show.custom
            && let Some(id) = show.custom
        {
            ensure!(
                self.shows.items.iter().any(|s| s.id == id),
                "unknown custom show"
            );
        }
        if show.range != self.show.range
            && let Some((a, b)) = show.range
        {
            ensure!(
                a >= 1 && a <= b && b <= self.slides.len() && show.custom.is_none(),
                "invalid range"
            );
        }
        if self.show == show && times.iter().all(|(i, t)| self.slides[*i].advance_ms == *t) {
            return Ok(());
        }
        self.push_undo();
        self.show = show;
        for &(i, t) in times {
            self.slides[i].advance_ms = t;
        }
        Ok(())
    }

    pub fn set_transition(
        &mut self,
        index: usize,
        transition: Transition,
        all: bool,
    ) -> Result<()> {
        ensure!(
            index < self.slides.len() && transition.valid(),
            "invalid transition"
        );
        let range = if all {
            0..self.slides.len()
        } else {
            index..index + 1
        };
        if !self.slides[range.clone()]
            .iter()
            .any(|s| s.motion.transition != transition || s.fade)
        {
            return Ok(());
        }
        self.push_undo();
        for slide in &mut self.slides[range] {
            slide.fade = false;
            slide.motion.transition = transition;
            slide.motion.changed_transition = true;
        }
        crate::diagnostics::Event::TransitionSet {
            transition_kind: transition.name(),
            direction: transition.direction,
            all,
        }
        .record();
        Ok(())
    }
    /// Copy the source sequence as a single undoable edit. A self-trigger
    /// follows its copy, while a separate button remains the same button.
    pub fn paint_animations(&mut self, index: usize, from: u64, to: u64) -> Result<()> {
        let slide = self.slide(index).context("missing slide")?;
        ensure!(
            from != to && slide.element(to).is_some(),
            "select another object"
        );
        let mut effects: Vec<_> = slide
            .motion
            .effects
            .iter()
            .filter(|e| e.on_slide(slide) && e.target != to)
            .cloned()
            .collect();
        let copies: Vec<_> = effects
            .iter()
            .filter(|e| e.target == from)
            .cloned()
            .map(|mut e| {
                e.target = to;
                if e.trigger == Some(from) {
                    e.trigger = Some(to);
                }
                e
            })
            .collect();
        ensure!(!copies.is_empty(), "missing animations");
        effects.extend(copies);
        self.set_effects(index, effects)
    }
    pub fn set_effects(&mut self, index: usize, effects: Vec<Effect>) -> Result<()> {
        let slide = self.slides.get(index).context("missing slide")?;
        ensure!(
            effects.len() <= 1024 && effects.iter().all(|e| e.valid() && e.on_slide(slide)),
            "invalid animation"
        );
        if slide.motion.effects != effects {
            self.push_undo();
            let slide = &mut self.slides[index].motion;
            let changed = effects
                .iter()
                .enumerate()
                .find(|(i, e)| slide.effects.get(*i) != Some(e))
                .map(|(_, e)| (e.name(), e.direction));
            let (effect_preset, direction) = changed.unwrap_or(("none", 0));
            crate::diagnostics::Event::EffectsSet {
                effect_preset,
                direction,
                effects: effects.len(),
            }
            .record();
            slide.effects = effects;
            slide.changed_effects = true;
        }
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
        self.set_background(index, Background::Solid(background), false)
    }

    pub fn set_slide_notes(&mut self, index: usize, notes: String) -> Result<()> {
        ensure!(index < self.slides.len(), "slide index out of range");
        ensure!(
            notes.len() <= MAX_SLIDE_NOTES_BYTES,
            "speaker notes size limit"
        );
        ensure!(
            notes.split('\n').count() <= MAX_NOTES_LINES,
            "speaker notes line count exceeds reader XML node limit"
        );
        if self.slides[index].notes == notes {
            return Ok(());
        }
        let next_text = self
            .total_text_bytes()
            .saturating_sub(self.slides[index].notes.len())
            .saturating_add(notes.len());
        ensure!(
            next_text <= MAX_DECK_TEXT_BYTES,
            "deck text budget exceeded"
        );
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
        self.add(slide_index, SlideElement::fresh(bounds, kind))
    }

    fn add(&mut self, slide_index: usize, mut el: SlideElement) -> Result<u64> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        ensure!(
            self.slides[slide_index].elements.len() < MAX_ELEMENTS_PER_SLIDE,
            "slide element limit exceeded"
        );
        validate_bounds(el.bounds)?;
        let known = el.origin.get().is_some();
        match &el.kind {
            ElementKind::Chart(c) => {
                c.validate()?;
                if el.regions.is_empty() && !self.importing {
                    el.regions = c.search_regions();
                }
            }
            ElementKind::SmartArt(art) => {
                art.validate()?;
                if el.regions.is_empty() && !self.importing {
                    el.regions = art.search_regions();
                }
            }
            ElementKind::Kept { .. } => ensure!(
                known || el.connector.is_some() || el.ink.is_some(),
                "not an object of a presentation"
            ),
            ElementKind::Shape {
                shape, paragraphs, ..
            } => {
                ensure!(known || *shape != ShapeKind::Other, "unknown shape");
                if let ShapeKind::Custom(path) = shape {
                    ensure!(path.valid(), "invalid custom path");
                }
                if let Some((bytes, format)) = el.appearance.picture() {
                    let pixels = validate_image_payload(format, bytes)?;
                    ensure!(
                        self.picture_fits(bytes)
                            && slide_image_pixels(&self.slides[slide_index])?
                                .saturating_add(pixels)
                                <= MAX_SLIDE_IMAGE_PIXELS,
                        "picture limit"
                    );
                }
                validate_paragraphs(paragraphs)?;
            }
            ElementKind::Image {
                bytes,
                format,
                alt,
                crop,
                effects,
                ..
            } => {
                effects.validate()?;
                ensure!(crop.valid(), "nothing left of the picture");
                ensure!(alt.len() <= MAX_ALT_TEXT_BYTES, "image alt text too long");
                let new_pixels = validate_image_payload(*format, bytes)?;
                if let Some(clip) = &el.clip {
                    ensure!(
                        self.media_bytes_and(clip.payloads().chain([bytes]))
                            <= MAX_DECK_MEDIA_BYTES,
                        "media limit"
                    );
                }
                ensure!(self.picture_fits(bytes), "deck media budget exceeded");
                let existing_pixels = slide_image_pixels(&self.slides[slide_index])?;
                ensure!(
                    existing_pixels.saturating_add(new_pixels) <= MAX_SLIDE_IMAGE_PIXELS,
                    "slide aggregate image pixel budget exceeded"
                );
            }
            ElementKind::Table {
                col_widths, rows, ..
            } => {
                validate_table(col_widths, rows)?;
            }
        }
        let added_text =
            el.kind.text_bytes() + el.metadata_bytes(self.slides[slide_index].elements.last());
        let added_glyphs = el.glyph_count();
        ensure!(
            self.slides[slide_index]
                .body_text_bytes()
                .saturating_add(added_text)
                <= MAX_SLIDE_BODY_TEXT_BYTES,
            "slide text budget exceeded"
        );
        ensure!(
            self.slides[slide_index]
                .body_glyph_count()
                .saturating_add(added_glyphs)
                <= MAX_SLIDE_GLYPHS,
            "slide glyph budget exceeded"
        );
        ensure!(
            self.total_text_bytes().saturating_add(added_text) <= MAX_DECK_TEXT_BYTES,
            "deck text budget exceeded"
        );
        self.push_undo();
        let id = self.alloc_id();
        el.id = id;
        let slide = &mut self.slides[slide_index];
        slide.elements.push(el);
        if !slide.paint_order.is_empty() {
            Arc::make_mut(&mut slide.paint_order).push(PaintSlot::Editable(id));
        }
        self.trim_history();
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
        self.follow_shape(slide_index, id);
        Ok(())
    }

    /// Resize element `id` to `bounds`. For tables, proportionally scales column widths and row
    /// heights so rendered cells stay synchronized with the table frame.
    pub fn resize_element(&mut self, slide_index: usize, id: u64, bounds: Box2) -> Result<()> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        validate_bounds(bounds)?;
        let existing = self.slides[slide_index]
            .element(id)
            .ok_or_else(|| anyhow::anyhow!("element not found"))?;
        if let Some(table) = existing.fitted_table(bounds)? {
            self.push_undo();
            *self.slides[slide_index].element_mut(id)? = table;
        } else {
            let slide = &mut self.slides[slide_index];
            let el = slide.element_mut(id)?;
            let was = el.clone();
            el.bounds = bounds;
            slide.refit(&was);
            let now = std::mem::replace(slide.element_mut(id)?, was.clone());
            // The height of a box that goes by its text is not up to anybody.
            if now != was || bounds == was.bounds {
                self.push_undo();
                *self.slides[slide_index].element_mut(id)? = now;
                self.follow_shape(slide_index, id);
            }
        }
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
        self.follow_shape(slide_index, id);
        Ok(())
    }

    pub fn bring_to_front(&mut self, slide_index: usize, id: u64) -> Result<()> {
        self.stack_elements(slide_index, &[id], Stack::Front)
    }

    pub fn send_to_back(&mut self, slide_index: usize, id: u64) -> Result<()> {
        self.stack_elements(slide_index, &[id], Stack::Back)
    }

    pub fn delete_element(&mut self, slide_index: usize, id: u64) -> Result<()> {
        self.delete_elements(slide_index, &[id])
    }

    /// Update both shape paints in one reversible operation. A connector has
    /// only a line, and no fill.
    pub fn set_shape_paint(
        &mut self,
        index: usize,
        id: u64,
        fill: Option<[u8; 4]>,
        stroke: Option<([u8; 4], f32)>,
    ) -> Result<()> {
        let el = self
            .slide(index)
            .and_then(|s| s.element(id))
            .context("missing element")?;
        let line = el.kind.outline().context("expected shape")?;
        let old = match &el.kind {
            ElementKind::Shape { fill, .. } => *fill,
            _ => None,
        };
        ensure!(
            fill.is_none() || matches!(el.kind, ElementKind::Shape { .. }),
            "a line has no fill"
        );
        ensure!(
            stroke.is_none_or(|(_, w)| w.is_finite() && w > 0. && w <= 5376.),
            "invalid stroke width"
        );
        if (old, line) == (fill, stroke) {
            return Ok(());
        }
        self.push_undo();
        let el = self.slides[index].element_mut(id)?;
        if old != fill {
            el.appearance.angle = None;
            el.appearance.opacity = None;
            el.appearance.fill = Some(Brush::Solid(fill.map(Ink::Rgb)));
        }
        if line.map(|s| s.1) != stroke.map(|s| s.1) {
            el.appearance.width = stroke.map(|s| s.1);
        }
        if line.map(|s| s.0) != stroke.map(|s| s.0) {
            el.appearance.ink = Some(stroke.map(|s| Ink::Rgb(s.0)));
        }
        match &mut el.kind {
            ElementKind::Shape {
                fill: f, stroke: s, ..
            } => (*f, *s) = (fill, stroke),
            ElementKind::Kept { stroke: s, .. } => *s = stroke,
            _ => {}
        }
        Ok(())
    }

    pub fn set_shape_paragraphs(
        &mut self,
        slide_index: usize,
        id: u64,
        paragraphs: Vec<TextParagraph>,
    ) -> Result<()> {
        ensure!(slide_index < self.slides.len(), "slide index out of range");
        validate_paragraphs(&paragraphs)?;
        let (old_bytes, old_glyphs) = match self.slides[slide_index].element(id) {
            Some(SlideElement {
                kind: ElementKind::Shape {
                    paragraphs: old, ..
                },
                ..
            }) => (
                old.iter()
                    .map(TextParagraph::text_bytes)
                    .fold(0usize, usize::saturating_add),
                old.iter()
                    .map(TextParagraph::glyph_count)
                    .fold(0usize, usize::saturating_add),
            ),
            Some(_) => bail!("element is not a text/shape element"),
            None => bail!("element not found"),
        };
        let new_bytes = paragraphs
            .iter()
            .map(TextParagraph::text_bytes)
            .fold(0usize, usize::saturating_add);
        let new_glyphs = paragraphs
            .iter()
            .map(TextParagraph::glyph_count)
            .fold(0usize, usize::saturating_add);
        let next_slide_text = self.slides[slide_index]
            .body_text_bytes()
            .saturating_sub(old_bytes)
            .saturating_add(new_bytes);
        ensure!(
            next_slide_text <= MAX_SLIDE_BODY_TEXT_BYTES,
            "slide text budget exceeded"
        );
        let next_slide_glyphs = self.slides[slide_index]
            .body_glyph_count()
            .saturating_sub(old_glyphs)
            .saturating_add(new_glyphs);
        ensure!(
            next_slide_glyphs <= MAX_SLIDE_GLYPHS,
            "slide glyph budget exceeded"
        );
        let next_total = self
            .total_text_bytes()
            .saturating_sub(old_bytes)
            .saturating_add(new_bytes);
        ensure!(
            next_total <= MAX_DECK_TEXT_BYTES,
            "deck text budget exceeded"
        );
        self.push_undo();
        let was = self.slides[slide_index].element_mut(id)?.clone();
        let el = self.slides[slide_index].element_mut(id)?;
        if let ElementKind::Shape {
            paragraphs: dst, ..
        } = &mut el.kind
        {
            let mut paragraphs = paragraphs;
            footer::detach_replacements(dst, &mut paragraphs);
            *dst = paragraphs;
            el.detach_number_if_replaced();
        }
        self.slides[slide_index].refit(&was);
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
        let (cols, cur_bounds, actual_h) = match self.slides[slide_index].element(id) {
            Some(SlideElement {
                bounds,
                kind:
                    ElementKind::Table {
                        col_widths, rows, ..
                    },
                ..
            }) => {
                ensure!(rows.len() < 256, "table row limit exceeded");
                let sum_h: f32 = rows.iter().map(|r| r.height).sum();
                (col_widths.len(), *bounds, sum_h + height)
            }
            Some(_) => bail!("element is not a table"),
            None => bail!("element not found"),
        };
        let next_bounds = Box2::new(cur_bounds.x, cur_bounds.y, cur_bounds.w, actual_h);
        validate_bounds(next_bounds)?;
        ensure!(cells.len() == cols, "table row cell count mismatch");
        let added_bytes = cells
            .iter()
            .map(String::len)
            .fold(0usize, usize::saturating_add);
        let added_glyphs = cells
            .iter()
            .map(|c| c.chars().count())
            .fold(0usize, usize::saturating_add);
        ensure!(
            self.slides[slide_index]
                .body_text_bytes()
                .saturating_add(added_bytes)
                <= MAX_SLIDE_BODY_TEXT_BYTES,
            "slide text budget exceeded"
        );
        ensure!(
            self.slides[slide_index]
                .body_glyph_count()
                .saturating_add(added_glyphs)
                <= MAX_SLIDE_GLYPHS,
            "slide glyph budget exceeded"
        );
        ensure!(
            self.total_text_bytes().saturating_add(added_bytes) <= MAX_DECK_TEXT_BYTES,
            "deck text budget exceeded"
        );
        self.push_undo();
        let el = self.slides[slide_index].element_mut(id)?;
        let old = el.kind.clone();
        if let ElementKind::Table { rows, .. } = &mut el.kind {
            // In an opened table, it looks like the row above it.
            let above = rows.last().filter(|row| row.origin.at().is_some());
            let new = |(i, text): (usize, String)| {
                let above = above.and_then(|row| row.cells.get(i));
                let Some(above) = above.filter(|cell| !cell.paragraphs.is_empty()) else {
                    return TableCell::text(text, rtl);
                };
                TableCell {
                    origin: Source::default(),
                    like: above.looks_like(),
                    merged: Merged::No,
                    format: above.format,
                    fill: above.fill,
                    paragraphs: TextParagraph::reconcile(&above.paragraphs[..1], &text, 14., rtl)
                        .unwrap_or_else(|_| TableCell::text(text, rtl).paragraphs),
                }
            };
            let cells = cells.into_iter().enumerate().map(new).collect();
            rows.push(TableRow {
                origin: Source::default(),
                height,
                cells,
            });
            el.bounds.h = rows.iter().map(|r| r.height).sum();
            // What was the last row may have looked like one.
            let last = rows.len() - 1;
            let from: Vec<Vec<_>> = (0..=last)
                .map(|row| {
                    (0..cols)
                        .map(|col| (row.min(last.saturating_sub(1)), col))
                        .collect()
                })
                .collect();
            if let Some(origin) = el.origin.get().filter(|_| last > 0) {
                table::restyle(&mut el.kind, &old, &from, origin)?;
            }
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
        let cell = match self.slides[slide_index].element(id) {
            Some(SlideElement {
                kind: ElementKind::Table { rows, .. },
                ..
            }) => {
                ensure!(row < rows.len(), "table row out of range");
                ensure!(col < rows[row].cells.len(), "table column out of range");
                ensure!(
                    rows[row].cells[col].merged == Merged::No,
                    "the cell is merged into another one"
                );
                &rows[row].cells[col]
            }
            Some(_) => bail!("element is not a table"),
            None => bail!("element not found"),
        };
        let paragraphs = TextParagraph::reconcile(&cell.paragraphs, &text, 14., rtl)?;
        self.set_table_cells(slide_index, id, vec![((row, col), paragraphs)])
    }

    /// The presentation as it would be saved now, for a live preview.
    pub fn to_deck(&self) -> Result<crate::Deck> {
        crate::from_parts(crate::keep::assemble(self)?)
    }

    /// The layout a new slide next to `slide` gets.
    fn layout_beside(&self, slide: &EditableSlide, kind: SlideLayoutKind) -> Option<Layout> {
        let kinds: &[&str] = match kind {
            SlideLayoutKind::Blank => &["blank"],
            SlideLayoutKind::Title => &["title"],
            SlideLayoutKind::TitleAndContent => &["obj", "tx", "titleOnly"],
            SlideLayoutKind::SectionHeader => &["secHead", "title"],
            SlideLayoutKind::TitleOnly => &["titleOnly"],
            SlideLayoutKind::Comparison => &["twoTxTwoObj"],
            SlideLayoutKind::TwoContent => &["twoObj", "twoColTx", "titleOnly"],
        };
        let near = slide.layout.get()?;
        // Without a readable layout, the slide is a plain one.
        crate::keep::layout_beside(near, kinds).ok().flatten()
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    fn alloc_revision(&mut self) -> u64 {
        let rev = self.next_revision;
        self.next_revision = self.next_revision.saturating_add(1);
        rev
    }

    fn build_layout_slide(
        &mut self,
        design: Option<Layout>,
        layout: SlideLayoutKind,
        rtl: bool,
    ) -> EditableSlide {
        let (background, ink) = design
            .as_ref()
            .map_or(([255; 4], [28, 32, 38, 255]), |d| (d.background, d.ink));
        let slide_id = self.alloc_id();
        let w = self.width;
        let h = self.height;
        let pad_x = (w * 0.06).round();
        let content_w = (w - 2.0 * pad_x).max(64.0);
        let mut elements = Vec::new();
        let make_text = |id: u64, bounds: Box2, text: &str, size: f32, bold: bool| SlideElement {
            hyperlink: None,
            title: false,
            footer: None,
            id,
            bounds,
            rotation_deg: 0.0,
            flip: Flip::default(),
            text_frame: TextFrame::default(),
            groups: vec![],
            info: Default::default(),
            group_info: vec![],
            origin: Origin::default(),
            regions: Default::default(),
            ink: None,
            clip: None,
            odp_node: None,
            keep_look: false,
            binding: None,
            starter: None,
            appearance: Default::default(),
            connector: None,
            kind: ElementKind::Shape {
                shape: ShapeKind::TextBox,
                fill: None,
                stroke: None,
                paragraphs: vec![TextParagraph {
                    origin: Source::default(),
                    runs: vec![TextRun {
                        bold,
                        ..TextRun::plain(text, size).with_color(ink)
                    }],
                    rtl,
                    list: ListItem::default(),
                    bullet_font: None,
                    align: if rtl {
                        TextAlign::Right
                    } else {
                        TextAlign::Left
                    },
                    space: Spacing::default(),
                    tabs: Default::default(),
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
                    paragraphs[0].list = ListItem::bullet(20.);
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
            SlideLayoutKind::TitleOnly => {
                elements.push(make_text(
                    self.alloc_id(),
                    Box2::new(pad_x, h * 0.08, content_w, h * 0.14),
                    if rtl {
                        "عنوان الشريحة"
                    } else {
                        "Slide Title"
                    },
                    32.,
                    true,
                ));
            }
            SlideLayoutKind::TwoContent | SlideLayoutKind::Comparison => {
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
                let first_text = if rtl {
                    "العمود الأول"
                } else {
                    "Left column"
                };
                let second_text = if rtl {
                    "العمود الثاني"
                } else {
                    "Right column"
                };
                // Mirror column positions for RTL so the first Arabic column sits on the right.
                let (first_x, second_x) = if rtl {
                    (pad_x + col_w + gap, pad_x)
                } else {
                    (pad_x, pad_x + col_w + gap)
                };
                elements.push(make_text(
                    id1,
                    Box2::new(pad_x, h * 0.08, content_w, h * 0.14),
                    title,
                    32.0,
                    true,
                ));
                for (id, x, text) in [(id2, first_x, first_text), (id3, second_x, second_text)] {
                    let comparison = layout == SlideLayoutKind::Comparison;
                    if comparison {
                        elements.push(make_text(
                            self.alloc_id(),
                            Box2::new(x, h * 0.25, col_w, h * 0.1),
                            if rtl {
                                "عنوان المقارنة"
                            } else {
                                "Heading"
                            },
                            22.,
                            true,
                        ));
                    }
                    let top = if comparison { 0.37 } else { 0.26 };
                    elements.push(make_text(
                        id,
                        Box2::new(x, h * top, col_w, h * (0.88 - top)),
                        text,
                        18.,
                        false,
                    ));
                }
            }
        }
        for (index, el) in elements.iter_mut().enumerate() {
            el.title = index == 0;
            el.starter = Some(match (layout, index) {
                (SlideLayoutKind::Title, 0) => Starter::CenteredTitle,
                (SlideLayoutKind::Title, _) => Starter::Subtitle,
                (SlideLayoutKind::Comparison, 1 | 3) => Starter::Heading(index as u8),
                (_, 0) => Starter::Title,
                _ => Starter::Body(index as u8),
            });
        }
        EditableSlide {
            title_layout: layout == SlideLayoutKind::Title,
            layout_rtl: Some(rtl),
            skip_title: false,
            motion: Default::default(),
            recording: None,
            advance_ms: None,
            fade: false,
            id: slide_id,
            opened: None,
            hidden: false,
            background,
            background_fill: None,
            inherits_background: true,
            hide_master_graphics: false,
            notes: String::new(),
            comments: None,
            formatted_notes: None,
            elements,
            origin: Origin::default(),
            layout: design.map(Origin::of).unwrap_or_default(),
            missed: vec![],
            moved: false,
            paint_order: Default::default(),
        }
    }

    /// The bytes of all pictures, clips, captions and recordings of the slides. What is
    /// there more than once counts once.
    pub fn total_media_bytes(&self) -> usize {
        unique_media_bytes(self.slides.iter().flat_map(slide_media))
    }

    /// The bytes of the pictures among them.
    pub fn total_picture_bytes(&self) -> usize {
        unique_media_bytes(self.slides.iter().flat_map(slide_pictures))
    }

    /// Whether the deck is inside both of its budgets.
    fn media_fits(&self) -> bool {
        self.total_picture_bytes() <= MAX_DECK_PICTURE_BYTES
            && self.total_media_bytes() <= MAX_DECK_MEDIA_BYTES
    }

    /// The payload the deck has already, if one is the same, and else this one. So a file
    /// that is inserted again takes no memory.
    fn shared(&self, bytes: Arc<[u8]>) -> Arc<[u8]> {
        let history = self.undo.iter().chain(&self.redo);
        self.slides
            .iter()
            .flat_map(slide_media)
            .chain(history.flat_map(|snap| &snap.media))
            .find(|known| **known == bytes)
            .cloned()
            .unwrap_or(bytes)
    }

    /// The bytes of the pictures, and of all media, once an edit has put `new` where `gone`
    /// says what leaves the slide with that index. What goes can still be elsewhere.
    fn bytes_after(&self, gone: impl Fn(usize) -> Option<Gone>, new: &Arc<[u8]>) -> (usize, usize) {
        let gone = &gone;
        let slides = || {
            let slides = self.slides.iter().enumerate();
            slides.map(move |(i, slide)| (slide, gone(i)))
        };
        let pictures = slides().flat_map(|(slide, gone)| slide_pictures_but(slide, gone));
        let media = slides().flat_map(|(slide, gone)| slide_media_but(slide, gone));
        (
            unique_media_bytes(pictures.chain([new])),
            unique_media_bytes(media.chain([new])),
        )
    }

    /// The media of the deck with one more use of `bytes`. A clip used
    /// again is stored once.
    fn media_bytes_with(&self, bytes: &Arc<[u8]>) -> usize {
        self.media_bytes_and(std::iter::once(bytes))
    }

    fn media_bytes_and<'a>(&'a self, more: impl Iterator<Item = &'a Arc<[u8]>>) -> usize {
        let counted = self.counted.as_ref();
        let first = counted.map_or(0, |counted| counted.slides);
        let rest = self.slides[first..].iter().flat_map(slide_media);
        Tally::with(counted.map(|counted| &counted.media), rest.chain(more))
    }

    /// Whether the deck can hold one more use of the picture `bytes`. Clips
    /// have their own room, so a long film leaves the pictures theirs.
    fn picture_fits(&self, bytes: &Arc<[u8]>) -> bool {
        let counted = self.counted.as_ref();
        let first = counted.map_or(0, |counted| counted.slides);
        let rest = self.slides[first..].iter().flat_map(slide_pictures);
        let pictures = Tally::with(
            counted.map(|counted| &counted.pictures),
            rest.chain(std::iter::once(bytes)),
        );
        pictures <= MAX_DECK_PICTURE_BYTES && self.media_bytes_with(bytes) <= MAX_DECK_MEDIA_BYTES
    }

    /// The first `count` slides are read and stay as they are.
    fn count_slides(&mut self, count: usize) {
        let Some(counted) = &mut self.counted else {
            return;
        };
        for slide in &self.slides[counted.slides..count] {
            counted.text = counted.text.saturating_add(slide.text_bytes());
            slide_media(slide).for_each(|bytes| counted.media.add(bytes));
            slide_pictures(slide).for_each(|bytes| counted.pictures.add(bytes));
        }
        counted.slides = count;
    }

    /// Unique picture, clip and caption bytes across current slides and undo/redo history.
    pub fn retained_media_bytes(&self) -> usize {
        let history = self.undo.iter().chain(&self.redo);
        unique_media_bytes(
            self.slides
                .iter()
                .flat_map(slide_media)
                .chain(history.flat_map(|snap| &snap.media)),
        )
    }

    fn total_text_bytes(&self) -> usize {
        let (first, text) = self
            .counted
            .as_ref()
            .map_or((0, 0), |counted| (counted.slides, counted.text));
        self.slides[first..]
            .iter()
            .map(EditableSlide::text_bytes)
            .fold(text, usize::saturating_add)
    }

    fn estimate_snapshot_bytes(&self) -> usize {
        let shows = self
            .shows
            .items
            .iter()
            .map(|s| std::mem::size_of_val(s) + s.name.len() + s.slides.len() * 8)
            .sum::<usize>();
        self.slides
            .iter()
            .map(EditableSlide::approx_snapshot_bytes)
            .fold(
                shows.saturating_add(self.sections.bytes()),
                usize::saturating_add,
            )
    }

    fn capture_snapshot(&self, bytes: usize) -> DeckSnapshot {
        DeckSnapshot {
            source_format: self.source_format,
            dimensions: (self.width, self.height),
            designs_edited: self.designs_edited,
            origin: self.origin.clone(),
            groups: self.group_origins.clone(),
            theme: self.theme.clone(),
            slides: self.slides.clone(),
            sections: self.sections.clone(),
            guides: self.guides.lines.clone(),
            show: self.show.clone(),
            shows: self.shows.clone(),
            revision: self.revision,
            bytes,
            media: unique_media(self.slides.iter().flat_map(slide_media))
                .cloned()
                .collect(),
        }
    }

    /// Replace a complete grid as one undoable operation.
    pub fn set_chart(&mut self, index: usize, id: u64, chart: crate::chart::Chart) -> Result<()> {
        chart.validate()?;
        let slide = self.slide(index).context("missing slide")?;
        let ElementKind::Chart(old) = &slide.element(id).context("missing chart")?.kind else {
            anyhow::bail!("expected chart")
        };
        if *old == chart {
            return Ok(());
        }
        let extra = chart.bytes().saturating_sub(old.bytes());
        ensure!(
            slide.body_text_bytes() + extra <= MAX_SLIDE_BODY_TEXT_BYTES
                && slide.body_glyph_count() + extra <= MAX_SLIDE_GLYPHS
                && self.total_text_bytes() + extra <= MAX_DECK_TEXT_BYTES,
            "chart exceeds slide budget"
        );
        self.push_undo();
        chart.event().record();
        let el = self.slides[index].element_mut(id)?;
        el.regions = chart.search_regions();
        el.kind = ElementKind::Chart(chart);
        Ok(())
    }

    /// The outline of a diagram on a slide.
    pub fn smart_art(&self, index: usize, id: u64) -> Option<&crate::diagram::SmartArt> {
        match &self.slide(index)?.element(id)?.kind {
            ElementKind::SmartArt(art) => Some(art),
            _ => None,
        }
    }

    /// Give a diagram another outline or layout as one undoable operation.
    pub fn set_smart_art(
        &mut self,
        index: usize,
        id: u64,
        art: crate::diagram::SmartArt,
    ) -> Result<()> {
        art.validate()?;
        let old = self.smart_art(index, id).context("expected SmartArt")?;
        if *old == art {
            return Ok(());
        }
        let extra = art.bytes().saturating_sub(old.bytes());
        let slide = self.slide(index).context("missing slide")?;
        ensure!(
            slide.body_text_bytes() + extra <= MAX_SLIDE_BODY_TEXT_BYTES
                && slide.body_glyph_count() + extra <= MAX_SLIDE_GLYPHS
                && self.total_text_bytes() + extra <= MAX_DECK_TEXT_BYTES,
            "diagram exceeds slide budget"
        );
        self.push_undo();
        art.event().record();
        let el = self.slides[index].element_mut(id)?;
        el.regions = art.search_regions();
        el.kind = ElementKind::SmartArt(art);
        Ok(())
    }
    fn push_undo(&mut self) {
        if self.importing {
            return;
        }
        for r in self.redo.drain(..) {
            self.history_bytes = self.history_bytes.saturating_sub(r.bytes);
        }
        let est = self.estimate_snapshot_bytes();
        if est <= MAX_UNDO_BYTES {
            let snap = self.capture_snapshot(est);
            self.history_bytes = self.history_bytes.saturating_add(snap.bytes);
            self.undo.push_back(snap);
            self.trim_history();
        } else {
            // Snapshot exceeds history budget: clear stale undo history so undo never jumps
            // across skipped edits without a matching redo snapshot.
            self.undo.clear();
            self.history_bytes = 0;
        }
        self.revision = self.alloc_revision();
    }

    fn trim_history(&mut self) {
        if self.undo.is_empty() && self.redo.is_empty() {
            return;
        }
        while self.undo.len() > MAX_UNDO_STEPS {
            if let Some(evicted) = self.undo.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(evicted.bytes);
            }
        }
        while self.redo.len() > MAX_UNDO_STEPS {
            if let Some(evicted) = self.redo.pop_front() {
                self.history_bytes = self.history_bytes.saturating_sub(evicted.bytes);
            }
        }
        while self.history_bytes > MAX_UNDO_BYTES
            || self.retained_media_bytes() > MAX_RETAINED_MEDIA_BYTES
        {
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

/// The renderer draws the poster of a clip as an ordinary picture.
fn slide_pictures(slide: &EditableSlide) -> impl Iterator<Item = &Arc<[u8]>> {
    slide_pictures_but(slide, None)
}

/// What an edit takes from a slide to put something else there.
#[derive(Clone, Copy, PartialEq)]
enum Gone {
    /// The picture of the element with this ID.
    Picture(u64),
    Background,
    /// The captions of the clip with this ID.
    Captions(u64),
}

/// Those pictures without the one that is `gone`.
fn slide_pictures_but(
    slide: &EditableSlide,
    gone: Option<Gone>,
) -> impl Iterator<Item = &Arc<[u8]>> {
    let background = match &slide.background_fill {
        Some(Background::Picture { bytes, .. }) if gone != Some(Gone::Background) => Some(bytes),
        _ => None,
    };
    background
        .into_iter()
        .chain(slide.elements.iter().filter_map(move |el| match &el.kind {
            ElementKind::Image { bytes, .. } => {
                (gone != Some(Gone::Picture(el.id))).then_some(bytes)
            }
            _ => el.appearance.picture().map(|(bytes, _)| bytes),
        }))
}

fn slide_media(slide: &EditableSlide) -> impl Iterator<Item = &Arc<[u8]>> {
    slide_media_but(slide, None)
}

fn slide_media_but(slide: &EditableSlide, gone: Option<Gone>) -> impl Iterator<Item = &Arc<[u8]>> {
    let recorded = slide
        .recording
        .iter()
        .flat_map(|r| std::iter::once(&r.wav).chain(r.screen.iter()));
    slide_pictures_but(slide, gone).chain(recorded).chain(
        slide
            .elements
            .iter()
            .filter_map(|el| Some((el.id, el.clip()?)))
            .flat_map(move |(id, clip)| {
                let captions = clip.captions.as_ref();
                let captions = captions.filter(|_| gone != Some(Gone::Captions(id)));
                std::iter::once(&clip.bytes).chain(captions.map(|track| &track.vtt))
            }),
    )
}

fn unique_media<'a>(
    media: impl Iterator<Item = &'a Arc<[u8]>>,
) -> impl Iterator<Item = &'a Arc<[u8]>> {
    let mut known = Payloads::default();
    media.filter(move |bytes| known.add(bytes))
}

fn address(bytes: &Arc<[u8]>) -> usize {
    bytes.as_ptr() as usize
}

/// How long a payload is, and a hash of a little of it.
pub(crate) type Print = (usize, u64);

/// Payloads with different ones are different. Those with the same one still have to be
/// compared, which is fast for all others: a long film is not read for it.
pub(crate) fn fingerprint(bytes: &[u8]) -> Print {
    use std::hash::{DefaultHasher, Hash, Hasher};
    const SHARE: usize = 256;
    let len = bytes.len();
    let mut hasher = DefaultHasher::new();
    for at in [0, len / 2, len.saturating_sub(SHARE)] {
        bytes[at..len.min(at + SHARE)].hash(&mut hasher);
    }
    (len, hasher.finish())
}

fn unique_media_bytes<'a>(media: impl Iterator<Item = &'a Arc<[u8]>>) -> usize {
    unique_media(media)
        .map(|bytes| bytes.len())
        .fold(0usize, usize::saturating_add)
}

fn validate_paragraphs(paragraphs: &[TextParagraph]) -> Result<()> {
    ensure!(
        paragraphs.len() <= MAX_PARAGRAPHS_PER_BOX,
        "paragraph count limit exceeded"
    );
    let mut total_runs = 0usize;
    for p in paragraphs {
        ensure!(
            p.runs.len() <= MAX_RUNS_PER_PARAGRAPH,
            "run count limit exceeded"
        );
        total_runs = total_runs.saturating_add(p.runs.len());
        ensure!(
            total_runs <= MAX_RUNS_PER_BOX,
            "total run count per text box limit exceeded"
        );
    }
    Ok(())
}

pub(crate) fn valid_paragraphs(paragraphs: &[TextParagraph]) -> bool {
    validate_paragraphs(paragraphs).is_ok()
}

fn validate_table(col_widths: &[f32], rows: &[TableRow]) -> Result<()> {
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
        for cell in &row.cells {
            validate_paragraphs(&cell.paragraphs)?;
        }
    }
    Ok(())
}

fn validate_bounds(b: Box2) -> Result<()> {
    ensure!(
        b.x.is_finite()
            && b.y.is_finite()
            && b.w.is_finite()
            && b.h.is_finite()
            && b.w > 0.0
            && b.h > 0.0
            && b.w <= 5376.0
            && b.h <= 5376.0
            && b.x.abs() <= 16384.0
            && b.y.abs() <= 16384.0,
        "invalid element bounds"
    );
    Ok(())
}

fn slide_image_pixels(slide: &EditableSlide) -> Result<u64> {
    let mut total = 0u64;
    for bytes in slide_pictures(slide) {
        total = total.saturating_add(picture::image_pixels(bytes)?);
    }
    Ok(total)
}

fn validate_image_payload(format: ImageFormat, bytes: &[u8]) -> Result<u64> {
    ensure!(
        !bytes.is_empty() && bytes.len() <= MAX_IMAGE_BYTES,
        "invalid image payload size"
    );
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    ensure!(
        ImageFormat::of(bytes) == Some(format),
        "image format mismatch"
    );
    if format.vector() {
        return picture::image_pixels(bytes);
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let decoder = reader.into_decoder()?;
    let (w, h) = decoder.dimensions();
    let pixels = u64::from(w).saturating_mul(u64::from(h));
    ensure!(
        w > 0 && h > 0 && w <= 8192 && h <= 8192 && pixels <= 16_777_216,
        "image dimensions exceed reader limits"
    );
    ensure!(
        decoder.total_bytes() <= 64 * 1024 * 1024,
        "decoded image exceeds 64 MiB allocation limit"
    );
    let _decoded = image::DynamicImage::from_decoder(decoder).context("corrupt image payload")?;
    Ok(picture::drawn_pixels(w, h))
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

        // Branching dirty tracking: save -> undo -> new edit stays dirty.
        s.mark_clean();
        assert!(!s.is_dirty());
        assert!(s.undo());
        assert!(s.is_dirty());
        s.add_slide(Some(0), SlideLayoutKind::Blank, false).unwrap();
        assert!(s.is_dirty());

        s.set_slide_notes(1, "ملاحظات المتحدث".into()).unwrap();
        s.set_slide_hidden(1, true).unwrap();
        s.set_slide_background(1, [245, 247, 250, 200]).unwrap();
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

        // TwoContent RTL mirrors first column to the right side.
        let rtl_two = DeckSession::new_with_layout(
            SlideAspect::Widescreen16x9,
            SlideLayoutKind::TwoContent,
            true,
        )
        .unwrap();
        let els = &rtl_two.slide(0).unwrap().elements;
        assert!(els[1].bounds.x > els[2].bounds.x);

        // PresentationML custom bounds reject > 5376 px.
        assert!(
            DeckSession::new_blank(SlideAspect::Custom {
                width: 6000.0,
                height: 540.0,
            })
            .is_err()
        );
    }

    #[test]
    fn reconcile_preserves_soft_breaks_inside_a_paragraph() {
        let mut paragraph = TextParagraph::plain("أ\nب", 24., true);
        paragraph.runs.push(TextRun::plain(" example", 16.).bold());
        let mut expected = paragraph.clone();
        expected.runs[0].text = "أ\nت".into();
        let result = TextParagraph::reconcile(&[paragraph], "أ\nت example", 14., false).unwrap();
        assert_eq!(result, [expected]);
    }

    #[test]
    fn reconcile_preserves_run_formatting_on_split_and_soft_breaks_on_append() {
        // Splitting immediately before a bold red run preserves its formatting in the new paragraph.
        let mut p = TextParagraph::plain("plain ", 18., false);
        let styled = TextRun::plain("target", 22.)
            .bold()
            .with_color([200, 20, 20, 255]);
        p.runs.push(styled.clone());
        let split = TextParagraph::reconcile(&[p], "plain \ntarget", 14., false).unwrap();
        assert_eq!(split.len(), 2);
        assert_eq!(split[0].runs.len(), 1);
        assert_eq!(split[0].runs[0].text, "plain ");
        assert_eq!(split[1].runs, vec![styled]);

        // Adding a new paragraph leaves an earlier paragraph's imported soft break untouched.
        let mut soft_p = TextParagraph::plain("line1\nline2", 18., false);
        soft_p.runs[0].italic = true;
        let p2 = TextParagraph::plain("second", 18., false);
        let appended = TextParagraph::reconcile(
            &[soft_p.clone(), p2.clone()],
            "line1\nline2\nsecond\nthird",
            14.,
            false,
        )
        .unwrap();
        assert_eq!(appended.len(), 3);
        assert_eq!(appended[0], soft_p);
        assert_eq!(appended[1], p2);
        assert_eq!(appended[2].plain_text(), "third");
    }

    #[test]
    fn editing_cell_retains_mixed_runs_direction_and_paragraphs() {
        let mut s = DeckSession::new_blank(SlideAspect::Standard4x3).unwrap();
        let mut first = TextParagraph::plain("Item ", 18., false);
        first.align = TextAlign::Center;
        first.list = ListItem::bullet(18.);
        first.bullet_font = Some("Rare Signs".into());
        let mut run = TextRun::plain("one", 23.)
            .bold()
            .with_color([20, 40, 80, 120]);
        run.italic = true;
        run.underline = true;
        first.runs.push(run);
        let last = TextParagraph::plain("العربية", 29., true);
        let mut cell = TableCell::text("", false);
        cell.paragraphs = vec![first.clone(), last.clone()];
        let id = s
            .add_element(
                0,
                Box2::new(10., 10., 300., 100.),
                ElementKind::Table {
                    style: Default::default(),
                    rtl: true,
                    col_widths: vec![300.],
                    rows: vec![TableRow {
                        origin: Source::default(),
                        height: 100.,
                        cells: vec![cell.clone()],
                    }],
                },
            )
            .unwrap();
        s.set_table_cell_text(0, id, 0, 0, "Item اثنان\nInserted\nالعربية".into(), true)
            .unwrap();
        first.runs[1].text = "اثنان".into();
        let ElementKind::Table { rows, .. } = &s.slides()[0].elements[0].kind else {
            panic!()
        };
        let lines = &rows[0].cells[0].paragraphs;
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], first);
        assert_eq!(lines[1].plain_text(), "Inserted");
        assert_eq!(lines[1].bullet_font, first.bullet_font);
        assert_eq!(lines[2], last);
        s.undo();
        let ElementKind::Table { rows, .. } = &s.slides()[0].elements[0].kind else {
            panic!()
        };
        assert_eq!(rows[0].cells[0], cell);
    }

    #[test]
    fn elements_tables_resize_zorder_and_validation() {
        let mut s = DeckSession::new_blank(SlideAspect::Standard4x3).unwrap();
        let rect_id = s
            .add_element(
                0,
                Box2::new(40.0, 40.0, 200.0, 100.0),
                ElementKind::Shape {
                    shape: ShapeKind::RoundRect,
                    fill: Some([40, 110, 210, 180]),
                    stroke: Some(([16, 40, 90, 255], 2.0)),
                    paragraphs: vec![TextParagraph::plain("مرحبا بالعالم", 20.0, true)],
                },
            )
            .unwrap();
        let tbl_id = s
            .add_element(
                0,
                Box2::new(40.0, 180.0, 400.0, 80.0),
                ElementKind::Table {
                    style: Default::default(),
                    rtl: true,
                    col_widths: vec![200.0, 200.0],
                    rows: vec![TableRow {
                        origin: Source::default(),
                        height: 40.0,
                        cells: vec![
                            TableCell::text("Item", false),
                            TableCell::text("Value", false),
                        ],
                    }],
                },
            )
            .unwrap();
        s.add_table_row(0, tbl_id, vec!["Q1".into(), "42".into()], 40.0, false)
            .unwrap();
        s.set_table_cell_text(0, tbl_id, 1, 1, "99".into(), false)
            .unwrap();

        // Resizing a table scales its column widths and row heights proportionally.
        s.resize_element(0, tbl_id, Box2::new(40.0, 180.0, 600.0, 160.0))
            .unwrap();
        if let ElementKind::Table {
            col_widths, rows, ..
        } = &s.slide(0).unwrap().element(tbl_id).unwrap().kind
        {
            assert!((col_widths[0] - 300.0).abs() < 0.1);
            assert!((rows[0].height - 80.0).abs() < 0.1);
        } else {
            panic!("expected table");
        }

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

        // Reject corrupt PNG with valid magic header.
        assert!(
            s.add_element(
                0,
                Box2::new(10.0, 10.0, 50.0, 50.0),
                ElementKind::Image {
                    format: ImageFormat::Png,
                    bytes: Arc::from(b"\x89PNG\r\n\x1a\nnot-valid-chunks".as_slice()),
                    alt: String::new(),
                    crop: Crop::default(),
                    effects: Default::default(),
                    lock_ratio: true,
                },
            )
            .is_err()
        );
    }
}
