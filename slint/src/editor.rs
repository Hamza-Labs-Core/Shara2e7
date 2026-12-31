// SPDX-License-Identifier: MPL-2.0
//! Standalone editor. Only this controller owns mutable document state.
use crate::download_mark::Mark;
use crate::store::{Refused, retry_while_in_use};
use crate::{
    Audience, Command, EditorWindow, Geometry, Kept, Paint, PrintRow, PrintRowKind, PrintState,
    Selection, image,
};
use anyhow::{Context, Result, bail, ensure};
use shara2e7_core::{
    Box2, Deck,
    edit::{
        Case, DeckSession, ElementKind, KeptKind, ShapeKind, SlideElement, SlideLayoutKind,
        TableCell, TableRow, TextAlign, TextParagraph, TextRun, change_case,
    },
    write::same_file_identity,
};
use slint::{Color, ComponentHandle, Image, SharedString};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

mod accessibility;
mod appearance;
mod case;
mod cells;
mod charts;
mod comments;
mod design_canvas;
mod diagrams;
mod finder;
mod fonts;
mod format;
mod guides;
mod lists;
mod masters;
mod media;
mod notes;
mod objects;
mod on_slide;
mod opened;
mod painter;
mod paragraph;
mod part;
mod pictures;
mod preview;
pub mod print;
mod reuse;
mod review;
mod saving;
mod shapes;
mod slide_pictures;
mod special;
mod spelling;
mod text_box;
mod unsaved_copy;
pub use print::export_deck_pdf_bytes;
pub(crate) use saving::not_saved;
pub use slide_pictures::export_slide_svg_bytes;
pub use unsaved_copy::{keep_last_copy, keep_no_unsaved_work, keep_unsaved_work_in};
#[cfg(test)]
mod tests;

maktab_kit::print_window!(EditorWindow);

pub fn open_presentation_bytes(path: Option<&Path>, bytes: &[u8]) -> Result<Deck> {
    if path
        .and_then(Path::extension)
        .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
    {
        return shara2e7_core::open_markdown_deck(bytes);
    }
    shara2e7_core::open(bytes)
}

pub fn import_deck(deck: &Deck) -> Result<(DeckSession, bool)> {
    DeckSession::import(deck, |s| {
        Ok(shara2e7_render::render(s, IMPORT_EDGE)?.encode_png()?)
    })
}

/// The longer edge of the picture that stands for an unsupported slide.
const IMPORT_EDGE: u32 = 1280;

#[derive(Clone)]
struct InspectorEdit {
    index: usize,
    elements: Vec<u64>,
    cell: (usize, usize),
    value: EditValue,
}

#[derive(Clone)]
enum EditValue {
    Number(Geometry, SharedString),
    Text(SharedString, bool),
    Notes(SharedString),
}

struct State {
    policy: shara2e7_core::protection::Protection,
    // Keep recovery disabled until an encrypted source was deliberately
    // saved without protection, even if the password field was just cleared.
    private_source: bool,
    painter: painter::Painter,
    baseline: Vec<shara2e7_core::edit::EditableSlide>,
    document: crate::store::Document,
    recovered: Option<crate::store::Recovered>,
    reduction: Option<pictures::Reduction>,
    pending: Option<InspectorEdit>,
    ticket: i32,
    deck: DeckSession,
    index: usize,
    /// The chosen objects, and the one of them when it is alone.
    chosen: Vec<u64>,
    nudge: Option<pictures::Nudge>,
    connector_start: Option<(u64, u64)>,
    selected: Option<u64>,
    // A text caret keeps its box selected for formatting. Ctrl+K should
    // target the box only when the object itself was chosen.
    object_selected: bool,
    /// The one that was chosen first gives the size to the others.
    lead: Option<u64>,
    /// The pointer went down on something that was already chosen.
    held: bool,
    /// Slides chosen together with the one on show.
    marks: Vec<u64>,
    folded: std::collections::HashSet<String>,
    /// The cell of a table that text is typed into.
    cell: (usize, usize),
    /// The cells that are formatted together, when they are more than it.
    cells: Option<cells::Range>,
    /// The chosen letters while people write in a text, or the caret.
    part: Option<std::ops::Range<usize>>,
    /// The look of what is typed next, when it was chosen at the caret.
    next: Option<TextRun>,
    shown: on_slide::Shown,
    /// What an edit that was made has to say, in Arabic and in English.
    hint: Option<(&'static str, &'static str)>,
    finder: Option<finder::Finder>,
    findings: Vec<shara2e7_core::edit::checker::Finding>,
    spelling: spelling::Speller,
    source: Option<PathBuf>,
    /// The download mark of the file it was opened from, for its copies. It
    /// stays after Save as: the new file has the same one.
    mark: Mark,
    original: Option<opened::Original>,
    importing: Option<opened::Stop>,
    /// The editable session just took over from the opened slides.
    adopted: bool,
    /// The copies of what is not saved yet.
    copies: unsaved_copy::Copies,
    /// The master or layout on the canvas of the Master View.
    design_sheet: Option<design_canvas::Sheet>,
}

fn preserved_notice(kinds: &[KeptKind], rtl: bool) -> String {
    if kinds.is_empty() {
        return String::new();
    }
    let names = kinds
        .iter()
        .map(|kind| {
            let (en, ar) = match kind {
                KeptKind::Chart => ("Chart", "مخطط بياني"),
                KeptKind::Diagram => ("SmartArt", "SmartArt"),
                KeptKind::Ole => ("OLE object", "كائن OLE"),
                KeptKind::Model => ("3D model", "نموذج ثلاثي الأبعاد"),
                KeptKind::Media => ("Audio or video", "صوت أو فيديو"),
                KeptKind::Picture => ("Picture", "صورة"),
                KeptKind::Group => ("Group", "مجموعة"),
                KeptKind::Ink => ("Ink", "رسم بالقلم"),
                KeptKind::Object => ("Embedded object", "عنصر مضمن"),
                KeptKind::Connector => ("Connector", "رابط بين العناصر"),
                KeptKind::Outline => ("Shape outline", "محيط الشكل"),
                KeptKind::Effect => ("Visual effect", "تأثير مرئي"),
            };
            if rtl { ar } else { en }
        })
        .collect::<Vec<_>>();
    if rtl {
        format!("محتوى للقراءة فقط: {}", names.join("، "))
    } else {
        format!("Read-only content: {}", names.join(", "))
    }
}

fn color([r, g, b, a]: [u8; 4]) -> Color {
    Color::from_argb_u8(a, r, g, b)
}
fn rgba(c: Color) -> [u8; 4] {
    [c.red(), c.green(), c.blue(), c.alpha()]
}

enum SaveFailure {
    InsideInstallDir,
    /// The file that was to be replaced is as another program left it.
    Refused(Refused),
    Full,
    ReadOnly,
    Missing,
    Other,
}

impl State {
    fn edit(&self, value: EditValue) -> InspectorEdit {
        InspectorEdit {
            index: self.index,
            elements: self.chosen.clone(),
            cell: self.cell,
            value,
        }
    }

    fn apply(&mut self, edit: InspectorEdit) -> Result<()> {
        ensure!(
            (edit.index, &edit.elements, edit.cell) == (self.index, &self.chosen, self.cell),
            "stale inspector edit"
        );
        match edit.value {
            EditValue::Notes(text) => self.deck.set_slide_notes(edit.index, text.to_string()),
            EditValue::Text(text, rtl) => self.edit_text(text.to_string(), rtl),
            EditValue::Number(field, text) => {
                let value: f32 = text.trim().parse()?;
                ensure!(value.is_finite(), "invalid number");
                if self.chosen.len() > 1 {
                    return self.place_several(field, value);
                }
                let el = self.element()?;
                let id = el.id;
                let mut b = el.bounds;
                if matches!(
                    field,
                    Geometry::CropLeft
                        | Geometry::CropTop
                        | Geometry::CropRight
                        | Geometry::CropBottom
                ) {
                    return self.crop_side(field, value);
                }
                if matches!(
                    field,
                    Geometry::Brightness
                        | Geometry::Contrast
                        | Geometry::Saturation
                        | Geometry::Transparency
                        | Geometry::BorderWidth
                ) {
                    let ElementKind::Image { mut effects, .. } = el.kind else {
                        bail!("select a picture")
                    };
                    ensure!((-100. ..=100.).contains(&value), "picture adjustment range");
                    let n = value.round() as i16;
                    match field {
                        Geometry::Brightness => effects.brightness = n,
                        Geometry::Contrast => effects.contrast = n,
                        Geometry::Saturation => effects.saturation = n,
                        Geometry::Transparency => effects.transparency = n.try_into()?,
                        Geometry::BorderWidth => effects.border = n.try_into()?,
                        _ => unreachable!(),
                    }
                    return self.deck.set_picture_effects(edit.index, id, effects);
                }
                if matches!(field, Geometry::RowHeight | Geometry::ColumnWidth) {
                    return self.size_cells(field, value);
                }
                let locked = matches!(
                    el.kind,
                    ElementKind::Image {
                        lock_ratio: true,
                        ..
                    }
                );
                match field {
                    Geometry::Left if value != b.x => {
                        return self.deck.move_element(edit.index, id, value - b.x, 0.);
                    }
                    Geometry::Left => return Ok(()),
                    Geometry::Top if value != b.y => {
                        return self.deck.move_element(edit.index, id, 0., value - b.y);
                    }
                    Geometry::Top => return Ok(()),
                    Geometry::Width => {
                        if locked {
                            b.h *= value / b.w;
                        }
                        b.w = value;
                    }
                    Geometry::Height => {
                        if locked {
                            b.w *= value / b.h;
                        }
                        b.h = value;
                    }
                    Geometry::Angle => return self.deck.rotate_element(edit.index, id, value),
                    _ => bail!("not a side of the frame"),
                }
                if b == el.bounds {
                    return Ok(());
                }
                self.deck.resize_element(edit.index, id, b)
            }
        }
    }

    /// A number for the box around several objects.
    fn place_several(&mut self, field: Geometry, value: f32) -> Result<()> {
        let slide = self.current();
        let mut b = slide.frame(&self.chosen).context("select an element")?;
        let mut s = Selection::default();
        self.describe_several(&mut s);
        let (i, ids) = (self.index, self.chosen.clone());
        match field {
            Geometry::Left => b.x = value,
            Geometry::Top => b.y = value,
            Geometry::Width => {
                if s.locked {
                    b.h *= value / b.w;
                }
                b.w = value;
            }
            Geometry::Height => {
                if s.locked {
                    b.w *= value / b.h;
                }
                b.h = value;
            }
            Geometry::Angle => return self.deck.turn_elements(i, &ids, value),
            _ => bail!("not a side of the frame"),
        }
        self.deck.fit_elements(i, &ids, b)
    }

    fn current(&self) -> &shara2e7_core::edit::EditableSlide {
        &self.deck.slides()[self.index]
    }
    fn element(&self) -> Result<&SlideElement> {
        self.selected
            .and_then(|id| self.current().element(id))
            .context("select an element")
    }
    fn select_slide(&mut self, index: usize) {
        self.index = index.min(self.count() - 1);
        self.choose(vec![]);
        self.marks.clear();
    }
    fn sync_sections(&self, ui: &EditorWindow) {
        use slint::{Model, ModelRc, VecModel};
        let mut rows = vec![];
        let mut headers = vec![];
        let mut at = 0;
        let mut current = -1;
        let mut before = 0;
        let mut heading = false;
        let groups = if self.reading() {
            vec![]
        } else {
            self.deck.sections()
        };
        for (index, g) in groups.iter().enumerate() {
            let folded = self.folded.contains(&g.id);
            headers.push(crate::SectionHeader {
                name: g.name.as_str().into(),
                count: g.len as i32,
                folded,
            });
            if (at..at + g.len).contains(&self.index) {
                current = index as i32;
                before = rows.len();
                heading = folded;
            }
            // Negative rows are headings, including sections with no slides.
            rows.push(-1 - index as i32);
            if !folded {
                rows.extend((at..at + g.len).map(|i| i as i32));
            }
            at += g.len;
        }
        if groups.is_empty() {
            rows.extend(0..ui.get_count());
        }
        let row = rows
            .iter()
            .position(|i| *i == self.index as i32)
            .unwrap_or(before);
        ui.set_active_section(current);
        ui.set_header_count_before(current + 1 - i32::from(heading));
        ui.set_active_row(row as i32);
        if !ui.get_section_headers().iter().eq(headers.iter().cloned()) {
            ui.set_section_headers(ModelRc::new(VecModel::from(headers)));
        }
        if !ui.get_film_rows().iter().eq(rows.iter().copied()) {
            ui.set_film_rows(ModelRc::new(VecModel::from(rows)));
        }
    }

    fn sync(&mut self, ui: &EditorWindow) {
        self.painter.sync(ui);
        if self.reading() {
            return self.sync_reading(ui);
        }
        ui.set_scheme_fonts(slint::ModelRc::new(slint::VecModel::from(
            self.deck.theme_fonts().map(SharedString::from).to_vec(),
        )));
        self.index = self.index.min(self.deck.slide_count() - 1);
        self.prune();
        self.prune_cells();
        self.look();
        if !ui.get_presenting() && ui.get_clip_view().active {
            ui.invoke_media_event("stop".into(), 0., 0.);
        }
        ui.set_clip_selected(self.element().is_ok_and(|e| e.clip().is_some()));
        ui.set_page_width(self.deck.width());
        ui.set_page_height(self.deck.height());
        ui.set_count(self.deck.slide_count() as i32);
        self.sync_sections(ui);
        if ui.get_deck_view() == 1 {
            ui.set_mark_count(self.marked().len() as i32);
        } else if ui.get_deck_view() == 2 {
            let mut rows = Vec::new();
            let mut active = 0;
            let wanted = ui.get_line_number().max(0);
            for (slide, page) in self.deck.slides().iter().enumerate() {
                for (line, (level, text)) in page.outline_lines().enumerate() {
                    if slide == self.index && (line as i32) <= wanted {
                        active = rows.len();
                    }
                    rows.push(crate::OutlineRow {
                        slide: slide as i32,
                        line: line as i32,
                        level: i32::from(level),
                        words: text.into(),
                    });
                }
            }
            let selected = &rows[active];
            ui.set_active_line(active as i32);
            ui.set_line_number(selected.line);
            if ui.get_line_text() != selected.words {
                ui.set_line_text(selected.words.clone());
            }
            ui.set_outline_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
        }
        if ui.get_current() != self.index as i32 && ui.get_comments_open() {
            ui.set_comment_mode("add".into());
            ui.set_comment_draft("".into());
        }
        ui.set_current(self.index as i32);
        ui.set_dirty(self.deck.is_dirty());
        ui.set_can_undo(self.deck.can_undo());
        ui.set_can_redo(self.deck.can_redo());
        ui.set_slide_hidden(self.current().hidden);
        let mut preserved = Vec::new();
        for el in &self.current().elements {
            for what in el.read_only_content() {
                if !preserved.contains(&what) {
                    preserved.push(what);
                }
            }
        }
        let notice = preserved_notice(&preserved, false);
        if ui.get_preserved_en().as_str() != notice {
            tracing::debug!(
                slide = self.index,
                kinds = preserved.len(),
                "read-only content changed"
            );
            ui.set_preserved_en(notice.into());
            ui.set_preserved_ar(preserved_notice(&preserved, true).into());
        }
        self.show_comments(ui);
        let comments = self.deck.comment_count(self.index) as i32;
        if ui.get_comment_count() != comments {
            tracing::debug!(slide = self.index, comments, "slide comment count changed");
            ui.set_comment_count(comments);
        }
        ui.set_paper(color(self.current().background));
        ui.set_master_hidden(self.current().hide_master_graphics);
        ui.set_notes(self.current().notes.as_str().into());
        notes::show(ui, self.current().note_lines());
        let mut s = Selection {
            group_depth: self.current().scope(&self.chosen).len() as i32,
            ..Default::default()
        };
        let mut text = String::new();

        if self.chosen.len() > 1 {
            self.describe_several(&mut s);
        } else if let Ok(el) = self.element() {
            s.objects = 1;
            s.flat_preview = el.has_3d();
            let b = el.bounds;
            s.active = true;
            (s.left, s.top, s.w, s.h, s.angle) = (b.x, b.y, b.w, b.h, el.rotation_deg);
            let lines = match &el.kind {
                ElementKind::Shape {
                    paragraphs,
                    fill,
                    stroke,
                    ..
                } => {
                    s.shape = true;
                    s.wordart_ready = paragraphs.iter().any(|p| !p.runs.is_empty());
                    s.fill = fill.map(color).unwrap_or_default();
                    s.stroke = stroke.map(|(c, _)| color(c)).unwrap_or_default();
                    Some(paragraphs)
                }
                ElementKind::Table { rows, .. } => {
                    let (r, c) = self.cell;
                    self.describe_cells(el, &mut s);
                    rows.get(r)
                        .and_then(|row| row.cells.get(c))
                        .map(|cell| &cell.paragraphs)
                }
                ElementKind::Image {
                    bytes,
                    crop,
                    effects,
                    lock_ratio,
                    ..
                } => {
                    use shara2e7_core::edit::Recolor;
                    s.brightness = effects.brightness.into();
                    s.contrast = effects.contrast.into();
                    s.saturation = effects.saturation.into();
                    s.transparency = effects.transparency.into();
                    s.border_width = effects.border.into();
                    s.oval = effects.mask == shara2e7_core::edit::Mask::Oval;
                    s.mask = shara2e7_core::edit::Mask::ALL
                        .iter()
                        .position(|mask| *mask == effects.mask)
                        .map_or(-1, |at| at as i32);
                    s.grayscale = effects.recolor == Recolor::Grayscale;
                    s.sepia = matches!(effects.recolor, Recolor::Duotone(..));
                    s.clear_background = effects.background.is_some();
                    s.picture = true;
                    if let Some(rgb) = el.kind.icon_color() {
                        s.library_icon = true;
                        s.fill = color(rgb);
                    }
                    s.locked = *lock_ratio;
                    let flip = el.flip;
                    s.picture_key = format!(
                        "{:p} {} {} {effects:?}",
                        bytes.as_ptr(),
                        flip.across,
                        flip.down
                    )
                    .into();
                    let crop = crop.seen(flip);
                    (s.crop_left, s.crop_top) = (crop.left, crop.top);
                    (s.crop_right, s.crop_bottom) = (crop.right, crop.bottom);
                    None
                }
                ElementKind::Chart(c) => {
                    s.chart = true;
                    s.kept_name = c.summary(ui.get_ui_rtl()).into();
                    None
                }
                ElementKind::SmartArt(art) => {
                    s.smart_art = true;
                    s.kept_name = art.summary(ui.get_ui_rtl()).into();
                    None
                }
                ElementKind::Kept { what, name, .. } => {
                    if let Some(line) = el.kind.outline() {
                        s.line = true;
                        s.stroke = line.map(|(c, _)| color(c)).unwrap_or_default();
                    }
                    s.kept = match what {
                        KeptKind::Chart => Kept::Chart,
                        KeptKind::Diagram => Kept::Diagram,
                        KeptKind::Model => Kept::Model,
                        KeptKind::Ole => Kept::Ole,
                        KeptKind::Outline | KeptKind::Effect => Kept::Object,
                        KeptKind::Media => Kept::Media,
                        KeptKind::Connector => Kept::Connector,
                        KeptKind::Picture => Kept::Picture,
                        KeptKind::Group => Kept::Group,
                        KeptKind::Ink => Kept::Ink,
                        KeptKind::Object => Kept::Object,
                    };
                    s.kept_name = name.as_str().into();
                    None
                }
            };
            if let Some(lines) = lines {
                s.writable = true;
                text = part::body(lines);
                self.describe_text(&mut s);
            }
        }
        ui.set_body(text.into());
        let info = self.current().object_info(&self.chosen).unwrap_or_default();
        ui.set_object_name(info.name.unwrap_or_default().into());
        let first = info.description.chars().find(|c| c.is_alphabetic());
        ui.set_description_rtl(first.map_or_else(
            || ui.get_ui_rtl(),
            |c| shara2e7_core::proofing::has_arabic(&c.to_string()),
        ));
        ui.set_description(info.description.into());
        ui.set_decorative(info.decorative);
        s.flippable = self.current().can_flip(&self.chosen);
        if let (Some(lead), slide) = (self.lead, self.current()) {
            let fits = |sides| slide.can_match(&self.chosen, lead, sides);
            (s.same_width, s.same_height) = (fits((true, false)), fits((false, true)));
            s.same_size = fits((true, true));
        }
        self.sync_guides(ui);
        self.describe_form(&mut s);
        self.sync_handles(ui);
        text_box::describe(&self.text_frames(), &mut s);
        s.cased = self.has_case();
        s.spaceable = self.can_space();
        s.list_number = self.list_number();
        self.show_part(ui);
        if std::mem::take(&mut self.shown.moved) {
            ui.invoke_resume();
        }
        self.show_on_slide(ui);
        ui.set_object_selected(self.object_selected);
        ui.set_selection(s);
        self.sync_finder(ui);
        self.sync_spelling(ui);
        self.drop_needless_copy();
    }

    fn insert(&mut self, cmd: Command, rtl: bool) -> Result<()> {
        let (bw, bh, kind) = new_object(cmd, self.deck.width(), self.deck.height(), rtl)?;
        self.place_new(bw, bh, kind)
    }

    /// Put a new object in the middle of the slide, beside those before it.
    fn place_new(&mut self, bw: f32, bh: f32, kind: ElementKind) -> Result<()> {
        let (w, h) = (self.deck.width(), self.deck.height());
        let stagger = (self.current().elements.len() % 7) as f32 * w.min(h) * 0.025;
        let b = Box2::new((w - bw) / 2. + stagger, (h - bh) / 2. + stagger, bw, bh);
        let id = self.deck.add_element(self.index, b, kind)?;
        self.choose(vec![id]);
        Ok(())
    }

    /// Change the text of every chosen shape, and of the chosen cells of a
    /// table, as one step.
    fn paragraphs(&mut self, rtl: bool, change: impl Fn(&mut Vec<TextParagraph>)) -> Result<()> {
        let index = self.index;
        let slide = self.current();
        let mut changes = vec![];
        for el in slide
            .elements
            .iter()
            .filter(|el| self.chosen.contains(&el.id))
        {
            if let ElementKind::Shape { paragraphs, .. } = &el.kind {
                let mut lines = paragraphs.clone();
                if lines.is_empty() {
                    lines.push(TextParagraph::plain("", 22., rtl));
                }
                change(&mut lines);
                changes.push((el.id, lines));
            }
        }
        let tables = self.changed_cells(change);
        ensure!(!changes.is_empty() || !tables.is_empty(), "expected text");
        self.deck.together(|deck| {
            for (id, lines) in changes {
                deck.set_shape_paragraphs(index, id, lines)?;
            }
            tables
                .into_iter()
                .try_for_each(|(id, cells)| deck.set_table_cells(index, id, cells))
        })
    }

    fn edit_text(&mut self, text: String, rtl: bool) -> Result<()> {
        let (text, _) = part::with_breaks(&text, 0);
        let el = self.element()?;
        if let ElementKind::Table { rtl, .. } = &el.kind {
            return self.deck.set_table_cell_text(
                self.index,
                el.id,
                self.cell.0,
                self.cell.1,
                text,
                *rtl,
            );
        }
        let ElementKind::Shape { paragraphs, .. } = &el.kind else {
            bail!("expected shape")
        };
        let lines = TextParagraph::reconcile(paragraphs, &text, 22., rtl)?;
        if &lines == paragraphs {
            return Ok(());
        }
        self.deck.set_shape_paragraphs(self.index, el.id, lines)
    }

    fn action(&mut self, cmd: Command, rtl: bool, on_slide: bool) -> Result<()> {
        use Command::*;
        let i = self.index;
        match cmd {
            CopyFormatting | FormatPainter | LockPainter | StopPainter | PasteFormatting
            | ClearFormatting => return self.paint_format(cmd),
            Undo | Redo => {
                self.next = None;
                let slide = self.current().id;
                if cmd == Undo {
                    self.deck.undo();
                } else {
                    self.deck.redo();
                }
                if let Some(index) = self.deck.slides().iter().position(|s| s.id == slide) {
                    self.index = index;
                }
            }
            Blank | Title | TitleContent | Columns => {
                let layout = match cmd {
                    Title => SlideLayoutKind::Title,
                    TitleContent => SlideLayoutKind::TitleAndContent,
                    Columns => SlideLayoutKind::TwoContent,
                    _ => SlideLayoutKind::Blank,
                };
                let index = self.deck.add_slide(Some(i), layout, rtl)?;
                self.select_slide(index);
            }
            Duplicate => {
                let slides = self.marked();
                let index = self.deck.duplicate_slides(&slides)?;
                self.mark_slides(index, slides.len());
            }
            Earlier | Later => {
                let slides = self.marked();
                let shown = self.current().id;
                self.deck.shift_slides(&slides, cmd == Earlier)?;
                if let Some(index) = self.deck.slides().iter().position(|s| s.id == shown) {
                    self.index = index;
                }
            }
            RemoveSlide => {
                let slides = self.marked();
                self.deck.delete_slides(&slides)?;
                self.select_slide(slides[0]);
            }
            Visibility => {
                let (slides, hidden) = (self.marked(), !self.current().hidden);
                self.deck.together(|deck| {
                    slides
                        .iter()
                        .try_for_each(|slide| deck.set_slide_hidden(*slide, hidden))
                })?;
            }
            DiagramProcess | DiagramCycle | DiagramTree | DiagramList => {
                use shara2e7_core::edit::Diagram;
                let kind = match cmd {
                    DiagramProcess => Diagram::Process,
                    DiagramCycle => Diagram::Cycle,
                    DiagramTree => Diagram::Tree,
                    _ => Diagram::List,
                };
                ensure!(self.chosen.len() <= 1, "choose one list");
                if let Ok(el) = self.element()
                    && let ElementKind::Shape { paragraphs, .. } = &el.kind
                {
                    let count: usize = paragraphs
                        .iter()
                        .map(|p| {
                            p.plain_text()
                                .lines()
                                .filter(|l| !l.trim().is_empty())
                                .count()
                        })
                        .sum();
                    if !(2..=12).contains(&count) {
                        self.hint = Some((
                            "اختر قائمة من سطرين إلى ١٢ سطرًا.",
                            "Choose a list with 2 to 12 nonempty lines.",
                        ));
                        return Ok(());
                    }
                }
                let first = self.deck.diagram(i, self.selected, kind, rtl)?;
                self.choose(vec![first]);
                self.connector_start = None;
                self.hint = Some((
                    "أُنشئ الرسم. حُدّد الشكل الأول لتعديله.",
                    "Diagram created. First editable shape selected.",
                ));
            }
            StartConnector => {
                let id = self.selected.context("choose a start shape")?;
                self.connector_start = Some((self.current().id, id));
                self.hint = Some((
                    "اختر الشكل الثاني ثم نوع الموصل",
                    "Choose the second shape, then a connector type",
                ));
            }
            StraightConnector | ElbowConnector | CurvedConnector => {
                use shara2e7_core::edit::Route;
                let route = match cmd {
                    StraightConnector => Route::Straight,
                    ElbowConnector => Route::Elbow,
                    _ => Route::Curve,
                };
                if let Some(id) = self.selected
                    && self.current().element(id).is_some_and(|el| {
                        matches!(
                            el.kind,
                            ElementKind::Kept {
                                what: KeptKind::Connector,
                                ..
                            }
                        )
                    })
                {
                    self.deck.reroute(i, id, route)?;
                    tracing::info!(?route, "connector rerouted");
                } else {
                    let (from, to) = match self.chosen.as_slice() {
                        [a, b] => (*a, *b),
                        [b] if self
                            .connector_start
                            .is_some_and(|(slide, _)| slide == self.current().id) =>
                        {
                            (self.connector_start.context("missing start")?.1, *b)
                        }
                        _ => {
                            self.hint =
                                Some(("حدّد شكلين للربط بينهما", "Select two shapes to connect"));
                            return Ok(());
                        }
                    };
                    let rtl = self
                        .current()
                        .elements
                        .iter()
                        .find_map(|el| match &el.kind {
                            ElementKind::Shape { paragraphs, .. } => paragraphs
                                .iter()
                                .find(|p| !p.runs.is_empty())
                                .map(|p| p.rtl),
                            _ => None,
                        })
                        .unwrap_or(rtl);
                    let id = self.deck.connect(i, from, to, route, rtl)?;
                    self.choose(vec![id]);
                    tracing::info!(?route, rtl, "connector created");
                }
                self.connector_start = None;
            }
            TextBox | Rectangle | Rounded | Ellipse | Diamond | Arrow | Table => {
                self.insert(cmd, rtl)?
            }
            LockRatio | ResetCrop => self.picture_action(cmd)?,
            RowAbove | RowBelow | ColumnLeft | ColumnRight | DeleteRows | DeleteColumns
            | EqualRows | EqualColumns | MergeCells | SplitCell | AccentOne | AccentTwo
            | AccentThree | HeaderRow | TotalRow | FirstColumn | LastColumn | BandRows
            | BandColumns | CellBorders | ClearBorders | ShadeBlue | ShadeGold | ClearShade
            | CellTop | CellMiddle | CellBottom | TightMargins | NormalMargins | WideMargins => {
                self.table_action(cmd)?
            }
            Front | Forward | Backward | Back | RemoveElement | DuplicateElement | Group
            | Ungroup | ObjectLeft | ObjectCenter | ObjectRight | ObjectTop | ObjectMiddle
            | ObjectBottom | SpreadAcross | SpreadDown | FlipAcross | FlipDown | SameWidth
            | SameHeight | SameSize => self.arrange(cmd, on_slide)?,
            _ => {
                self.first_text().context("expected text")?;
                if let Some(case) = self.case_of(cmd) {
                    return self.change_case(case, rtl);
                }
                // The text gets the opposite of what the controls show.
                let mut now = Selection::default();
                if cmd == Bullet {
                    return self.bullets(rtl);
                }
                let underline = match cmd {
                    UnderlineSingle => Some("sng"),
                    UnderlineWordsOnly => Some("words"),
                    UnderlineDouble => Some("dbl"),
                    UnderlineHeavy => Some("heavy"),
                    UnderlineDotted => Some("dotted"),
                    UnderlineHeavyDotted => Some("dottedHeavy"),
                    UnderlineDashed => Some("dash"),
                    UnderlineHeavyDashed => Some("dashHeavy"),
                    UnderlineLongDashed => Some("dashLong"),
                    UnderlineHeavyLongDashed => Some("dashLongHeavy"),
                    UnderlineDotDash => Some("dotDash"),
                    UnderlineHeavyDotDash => Some("dotDashHeavy"),
                    UnderlineDotDotDash => Some("dotDotDash"),
                    UnderlineHeavyDotDotDash => Some("dotDotDashHeavy"),
                    UnderlineWavy => Some("wavy"),
                    UnderlineHeavyWavy => Some("wavyHeavy"),
                    UnderlineDoubleWavy => Some("wavyDbl"),
                    _ => None,
                };
                let spacing = Self::spacing_of(cmd);
                if spacing.is_some() && !self.can_space() {
                    return Ok(());
                }
                self.describe_text(&mut now);
                let change = |lines: &mut Vec<TextParagraph>| {
                    for p in lines {
                        match cmd {
                            Ltr | Rtl => {
                                p.rtl = cmd == Rtl;
                                p.align = if p.rtl {
                                    TextAlign::Right
                                } else {
                                    TextAlign::Left
                                };
                            }
                            Left => p.align = TextAlign::Left,
                            Center => p.align = TextAlign::Center,
                            Right => p.align = TextAlign::Right,
                            Justify => p.align = TextAlign::Justify,
                            Distribute => p.align = TextAlign::Distribute,
                            _ => {
                                for run in &mut p.runs {
                                    if let Some(kind) = underline {
                                        run.underline = true;
                                        run.effects.underline = kind;
                                    }
                                    run.spacing = spacing.unwrap_or(run.spacing);
                                    match cmd {
                                        Alexandria => run.font.set("Alexandria"),
                                        Naskh => run.font.set("Noto Naskh Arabic"),
                                        Bold => run.bold = !now.bold,
                                        Italic => run.italic = !now.italic,
                                        Underline => run.underline = !now.underline,
                                        Strikethrough => {
                                            run.strike = !now.strike;
                                            run.effects.double_strike = false;
                                        }
                                        DoubleStrike => {
                                            run.strike = true;
                                            run.effects.double_strike = true;
                                        }
                                        SingleStrike => {
                                            run.strike = true;
                                            run.effects.double_strike = false;
                                        }
                                        AllCaps => {
                                            run.effects.cap = "all";
                                        }
                                        SmallCaps => {
                                            run.effects.cap = "small";
                                        }
                                        OriginalCaps => {
                                            run.effects.cap = "none";
                                        }
                                        UnderlineRed => {
                                            run.underline = true;
                                            run.effects.fill = Some([220, 38, 38, 255]);
                                        }
                                        UnderlineBlue => {
                                            run.underline = true;
                                            run.effects.fill = Some([29, 78, 216, 255]);
                                        }
                                        UnderlineAuto => {
                                            run.underline = true;
                                            run.effects.fill = None;
                                            run.effects.line = None;
                                        }
                                        UnderlineThick => {
                                            run.underline = true;
                                            run.effects.width = Some(25400);
                                        }
                                        UnderlineNormal => {
                                            run.underline = true;
                                            run.effects.width = None;
                                        }
                                        // As high and as low as PowerPoint has them.
                                        Superscript => {
                                            run.baseline = if now.raised > 0 { 0 } else { 30_000 }
                                        }
                                        Subscript => {
                                            run.baseline = if now.raised < 0 { 0 } else { -25_000 }
                                        }
                                        Larger => run.font_size = (run.font_size + 2.).min(400.),
                                        Smaller => run.font_size = (run.font_size - 2.).max(4.),
                                        _ => {}
                                    }
                                }
                            }
                        }
                    }
                };
                match cmd {
                    Ltr | Rtl | Left | Center | Right | Justify | Distribute => {
                        self.lines(rtl, change)?;
                        tracing::debug!(?cmd, "paragraph alignment or direction");
                    }
                    _ => {
                        tracing::debug!(?cmd, "format selected letters");
                        self.letters(rtl, change)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn paint(&mut self, kind: Paint, c: Color) -> Result<()> {
        let value = rgba(c);
        if kind == Paint::Background {
            self.deck.set_slide_background(self.index, value)?;
            tracing::info!(slide = self.index, "solid slide background");
            self.hint = Some(("تغيّرت خلفية الشريحة", "Slide background changed"));
            return Ok(());
        }
        if kind == Paint::Fill
            && self
                .element()
                .is_ok_and(|el| el.kind.icon_color().is_some())
        {
            let id = self.element()?.id;
            let [r, g, b, _] = value;
            return self.deck.color_icon(self.index, id, [r, g, b]);
        }
        let next = (c.alpha() != 0).then_some(value);
        if kind == Paint::Fill {
            use shara2e7_core::edit::{Brush, Decoration, Ink};
            return self.decorate(Decoration::Fill(Brush::Solid(next.map(Ink::Rgb))));
        }
        if matches!(kind, Paint::Ink | Paint::Highlight) {
            return self.letters(false, |lines| {
                for r in lines.iter_mut().flat_map(|p| &mut p.runs) {
                    match kind {
                        Paint::Ink => r.color = value,
                        _ => r.highlight = next,
                    }
                }
            });
        }
        use shara2e7_core::edit::{Decoration, Ink};
        self.decorate(Decoration::Outline(next.map(Ink::Rgb)))
    }

    fn save(
        &mut self,
        path: &Path,
        export: bool,
        replace: bool,
        install_dir: Option<&Path>,
        rtl: bool,
    ) -> std::result::Result<Option<Refused>, SaveFailure> {
        if install_dir.is_some_and(|dir| crate::update::is_inside_install_dir(path, dir)) {
            tracing::warn!("refusing to save presentation inside managed installation directory");
            return Err(SaveFailure::InsideInstallDir);
        }
        use shara2e7_core::write::PowerPointFormat;
        let allowed = match saving::powerpoint(path) {
            Some(PowerPointFormat::Presentation) => true,
            Some(PowerPointFormat::Show | PowerPointFormat::Template) => !export,
            Some(PowerPointFormat::MacroEnabled) => false,
            None => saving::odp(path) || saving::markdown(path) || saving::render_export_only(path),
        };
        if !allowed {
            return Err(SaveFailure::Other);
        }
        let export_only = export || saving::render_export_only(path);

        // The user agreed to replace the file as it is now, and nothing that
        // another program writes from here on.
        let seen = match replace.then(|| retry_while_in_use(|| std::fs::read(path))) {
            Some(Ok(seen)) => Some(seen),
            Some(Err(error)) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(SaveFailure::from_io(&error));
            }
            _ => None,
        };
        let source = self.source.as_deref();
        if seen.is_some() && source.is_some_and(|source| same_file_identity(source, path)) {
            return Err(SaveFailure::Other);
        }

        let (bytes, retained) = self.packed(path, rtl).map_err(|_| SaveFailure::Other)?;
        if !self.reads_back_for(path, &bytes) {
            return Err(SaveFailure::Other);
        }
        let kept = match seen {
            None => {
                saving::first(path, &bytes, source, &self.mark, replace)?;
                None
            }
            Some(seen) => match saving::over(path, &bytes, &seen, &self.mark, rtl) {
                Ok(()) => None,
                // It was saved, and another version is beside it.
                Err(kept @ Refused::Kept(_)) => Some(kept),
                Err(Refused::Failed) => return Err(SaveFailure::Other),
                Err(refused) => return Err(SaveFailure::Refused(refused)),
            },
        };
        if !export_only {
            let stamp = maktab_kit::recovery::stamp(&bytes);
            self.document.saved(path.to_owned(), bytes);
            if retained {
                self.update_source();
            } else {
                self.deck.accept_losses();
            }
            if let Some(fmt) = path
                .extension()
                .and_then(|e| e.to_str())
                .and_then(shara2e7_core::DeckFormat::from_extension)
            {
                self.deck.set_source_format(Some(fmt));
            }
            self.source = Some(path.to_owned());
            self.deck.mark_clean();
            self.private_source = self.policy.protected();
            self.is_in_file(stamp);
        }
        Ok(kept)
    }
}

fn label(path: &Path) -> SharedString {
    path.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .as_ref()
        .into()
}

/// A new object with its first width and height on a page of this size.
fn new_object(cmd: Command, w: f32, h: f32, rtl: bool) -> Result<(f32, f32, ElementKind)> {
    Ok(if cmd == Command::Table {
        let bw = w * 0.6;
        let bh = h * 0.3;
        let mut rows = vec![
            TableRow {
                origin: Default::default(),
                height: bh / 3.,
                cells: vec![TableCell::text("", rtl); 3]
            };
            3
        ];
        for (i, c) in rows[0].cells.iter_mut().enumerate() {
            *c = TableCell::text(
                format!("{} {}", if rtl { "عمود" } else { "Column" }, i + 1),
                rtl,
            );
            c.fill = Some([231, 240, 253, 255]);
        }
        (
            bw,
            bh,
            ElementKind::Table {
                style: Default::default(),
                rtl,
                col_widths: vec![bw / 3.; 3],
                rows,
            },
        )
    } else {
        let shape = match cmd {
            Command::TextBox => ShapeKind::TextBox,
            Command::Rectangle => ShapeKind::Rect,
            Command::Rounded => ShapeKind::RoundRect,
            Command::Ellipse => ShapeKind::Ellipse,
            Command::Diamond => ShapeKind::Diamond,
            Command::Arrow => ShapeKind::Arrow,
            _ => bail!("invalid preset"),
        };
        let text = shape == ShapeKind::TextBox;
        let label = if !text {
            ""
        } else if rtl {
            "نص جديد"
        } else {
            "New text"
        };
        (
            w * if text { 0.42 } else { 0.25 },
            h * if text { 0.16 } else { 0.25 },
            ElementKind::Shape {
                shape,
                fill: (!text).then_some([231, 240, 253, 255]),
                stroke: (!text).then_some(([38, 134, 235, 255], 2.)),
                paragraphs: vec![TextParagraph::plain(label, 22., rtl)],
            },
        )
    })
}

type SharedState = Rc<RefCell<State>>;

/// Words may wait for the dictionary. This is their last chance, and it can
/// take two seconds: a window that closes is hidden before.
pub(crate) fn keep_words(ui: &EditorWindow) {
    ui.global::<crate::Spelling>()
        .invoke_run("closed".into(), "".into());
}

fn update(
    ui: &EditorWindow,
    state: &SharedState,
    redraw: bool,
    change: impl FnOnce(&mut State) -> Result<()>,
) -> bool {
    let mut s = state.borrow_mut();
    ui.set_direction_notice(Default::default());
    s.hint = None;
    let result = change(&mut s);
    let hint = s.hint.take();
    s.sync(ui);
    drop(s);
    if let Err(error) = &result {
        tracing::info!("edit refused: {error:#}");
        let (ar, en) = error
            .downcast_ref::<shara2e7_core::edit::GridError>()
            .map_or(
                (
                    "تعذّر تطبيق التعديل. تحقّق من القيم وحدود الشريحة.",
                    "Could not apply edit. Check the values and slide limits.",
                ),
                |error| cells::refusal(*error),
            );
        ui.set_error(if ui.get_ui_rtl() { ar } else { en }.into());
    } else {
        let rtl = ui.get_ui_rtl();
        let hint = hint.map(|(ar, en)| if rtl { ar } else { en });
        ui.set_error(hint.unwrap_or_default().into());
        if redraw {
            ui.invoke_refresh();
        }
    }
    result.is_ok()
}

/// Apply what is typed in the inspector, and note whether that changed something.
fn bring_in(ui: &EditorWindow, state: &SharedState, edit: InspectorEdit) -> bool {
    let before = state.borrow().deck.revision();
    let applied = update(ui, state, true, |s| s.apply(edit));
    if applied && state.borrow().deck.revision() != before {
        ui.set_typed_in(true);
    }
    applied
}

/// Change it like `update`. Gives what is wrong, or nothing.
fn try_update(
    ui: &EditorWindow,
    state: &SharedState,
    change: impl FnOnce(&mut State) -> Result<()>,
) -> SharedString {
    if update(ui, state, true, change) {
        SharedString::default()
    } else {
        ui.get_error()
    }
}

/// Open a file with its editable session ready. Saving compares the file on
/// disk with these bytes.
pub fn open_editor(path: PathBuf, bytes: Vec<u8>) -> Result<EditorWindow> {
    if shara2e7_core::protection::encrypted(&bytes) {
        return open_file(path, bytes);
    }
    let (deck, _) = import_deck(&open_presentation_bytes(Some(&path), &bytes)?)?;
    let document = crate::store::Document::from_input(&path, bytes);
    editor_internal(deck, Some(path), document, None, None, None)
}

/// Without parser bytes, Save asks for a new path. Use
/// [`open_file`] to save in place.
pub fn editor(deck: DeckSession, source: Option<PathBuf>) -> Result<EditorWindow> {
    editor_internal(deck, source, Default::default(), None, None, None)
}

/// Open a standalone editor that pastes from the given clipboard instead of
/// the one of the computer.
pub fn editor_with_clipboard(
    deck: DeckSession,
    source: Option<PathBuf>,
    clipboard: Box<dyn crate::clipboard::Clipboard>,
) -> Result<EditorWindow> {
    editor_internal(
        deck,
        source,
        Default::default(),
        None,
        None,
        Some(clipboard),
    )
}

/// Open a presentation in the editor window. Its slides show at once and
/// become editable when the import ends. A presentation the editor cannot
/// hold stays open for reading, and the window says why.
pub fn open_deck(deck: Deck, source: Option<PathBuf>) -> Result<EditorWindow> {
    open_deck_with(deck, source, Default::default(), None)
}

/// Open the bytes of a file like [`open_deck`], with Ctrl+S saving in place.
pub fn open_file(path: PathBuf, bytes: Vec<u8>) -> Result<EditorWindow> {
    if shara2e7_core::protection::encrypted(&bytes) {
        let document = crate::store::Document::from_input(&path, bytes);
        return locked_file(path, document, None);
    }
    let deck = open_presentation_bytes(Some(&path), &bytes)?;
    let document = crate::store::Document::from_input(&path, bytes);
    open_deck_with(deck, Some(path), document, None)
}

/// Open a standalone editor with an injected update backend and exit hook so
/// integration tests exercise the single production updater and close handler.
pub fn editor_with_updater(
    deck: DeckSession,
    source: Option<PathBuf>,
    injection: crate::update::UpdateInjection,
) -> Result<EditorWindow> {
    editor_internal(
        deck,
        source,
        Default::default(),
        Some(injection),
        None,
        None,
    )
}

/// The print window, over the slides as they are at that moment.
fn wire_print(ui: &EditorWindow, state: &SharedState, install_dir: Option<PathBuf>) {
    let weak = ui.as_weak();
    let state = state.clone();
    ui.on_print(move |pdf| {
        let Some(ui) = weak.upgrade() else { return };
        let arabic = ui.get_ui_rtl();
        let file = PathBuf::from(ui.get_document_path().as_str());
        let title = match file.file_stem() {
            Some(name) => name.to_string_lossy().into_owned(),
            None if arabic => "عرض تقديمي".into(),
            None => "Presentation".into(),
        };
        // Beside the presentation, but never among the files of the program.
        let folder = match &install_dir {
            Some(dir) if crate::update::is_inside_install_dir(&file, dir) => None,
            _ => file.parent().filter(|dir| dir.is_dir()),
        };
        let name = format!("{title}.pdf");
        let suggested = match folder {
            Some(folder) => folder.join(name),
            None => {
                crate::update::default_save_path(true, install_dir.as_deref()).with_file_name(name)
            }
        };
        let paper = print::Paper::new(&state.borrow(), title);
        match paper {
            Ok(paper) => print::open(&ui, paper, suggested, pdf, Default::default()),
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "the slides could not be laid out for printing"
                );
                ui.set_error(
                    if arabic {
                        "تعذّرت طباعة هذا العرض."
                    } else {
                        "Could not print this presentation."
                    }
                    .into(),
                );
            }
        }
    });
}

/// [`open_deck`] of a `document`, with an injected update backend and exit hook.
pub(crate) fn open_deck_with(
    deck: Deck,
    source: Option<PathBuf>,
    document: crate::store::Document,
    injection: Option<crate::update::UpdateInjection>,
) -> Result<EditorWindow> {
    ensure!(!deck.is_empty(), "empty presentation");
    // Stands in until the import ends; nothing reads or writes it before.
    let session = DeckSession::new_blank(shara2e7_core::edit::SlideAspect::Widescreen16x9)?;
    // The window opens in the shape of the first slide.
    deck.slide(0).context("missing slide")?;
    editor_internal(session, source, document, injection, Some(deck), None)
}

pub(crate) fn locked_file(
    path: PathBuf,
    document: crate::store::Document,
    injection: Option<crate::update::UpdateInjection>,
) -> Result<EditorWindow> {
    let blank = DeckSession::new_blank(shara2e7_core::edit::SlideAspect::Widescreen16x9)?;
    editor_internal(blank, Some(path), document, injection, None, None)
}

fn editor_internal(
    deck: DeckSession,
    source: Option<PathBuf>,
    document: crate::store::Document,
    injection: Option<crate::update::UpdateInjection>,
    original: Option<Deck>,
    clipboard: Option<Box<dyn crate::clipboard::Clipboard>>,
) -> Result<EditorWindow> {
    use shara2e7_core::write::PowerPointFormat;
    let mark = source.as_deref().map(Mark::of).unwrap_or_default();
    let format = source.as_deref().and_then(saving::powerpoint);
    let sealed = original.is_none()
        && document
            .input()
            .is_some_and(shara2e7_core::protection::encrypted);
    let policy = if let Some(source) = &original {
        shara2e7_core::protection::Protection::read(source)?
    } else if !sealed && let Some(bytes) = document.input() {
        shara2e7_core::protection::Protection::read(&open_presentation_bytes(
            source.as_deref(),
            bytes,
        )?)?
    } else {
        Default::default()
    };
    let template = !sealed
        && (format == Some(PowerPointFormat::Template)
            || source
                .as_deref()
                .and_then(Path::extension)
                .is_some_and(|e| e.eq_ignore_ascii_case("otp")));
    let auto_show = original.is_some() && format == Some(PowerPointFormat::Show);
    tracing::info!(?format, template, auto_show, "opening presentation");
    // A new document must have neither a save target nor the template's recovery identity.
    let (source, document) = if template {
        (None, Default::default())
    } else {
        (source, document)
    };
    crate::document_fonts()?;
    let ui = EditorWindow::new()?;
    ui.set_from_template(template);
    ui.set_from_show(auto_show);
    // First: the messages below are in the language of the window.
    crate::shared::install(&ui);
    ui.set_flattened(deck.import_flattened());
    fonts::install(&ui);
    fonts::look(&ui, &deck);
    ui.set_version(env!("CARGO_PKG_VERSION").into());
    ui.set_read_only(original.is_some() || sealed);
    if sealed {
        ui.set_deck_dialog(1);
    }
    ui.on_open_link(|link| opened::open_link(&link));
    ui.set_page_width(deck.width());
    ui.set_page_height(deck.height());
    if let Some(path) = &source {
        ui.set_document_name(label(path));
        ui.set_document_path(path.to_string_lossy().as_ref().into());
    }
    let install_dir = injection
        .as_ref()
        .map(|inj| inj.config.install_dir.clone())
        .or_else(crate::update::managed_install_dir);
    let default_dir = install_dir.clone();
    ui.on_default_save_target(move |export| {
        crate::update::default_save_path(export, default_dir.as_deref())
            .to_string_lossy()
            .as_ref()
            .into()
    });
    let recovered = document.take_recovery(ui.get_ui_rtl());
    if let Some(found) = &recovered {
        mark.add_to(found.path());
    }
    let state = Rc::new(RefCell::new(State {
        policy,
        private_source: sealed,
        baseline: deck.slides().to_vec(),
        deck,
        document,
        recovered,
        pending: None,
        ticket: 0,
        index: 0,
        chosen: vec![],
        nudge: None,
        connector_start: None,
        selected: None,
        object_selected: false,
        lead: None,
        held: false,
        marks: vec![],
        folded: Default::default(),
        cell: (0, 0),
        cells: None,
        part: None,
        next: None,
        shown: Default::default(),
        hint: None,
        painter: Default::default(),
        reduction: None,
        finder: None,
        findings: vec![],
        spelling: Default::default(),
        source,
        mark,
        original: original.clone().map(opened::Original::new),
        importing: None,
        adopted: false,
        copies: Default::default(),
        design_sheet: None,
    }));
    review::install(&ui, &state);
    if original.is_none() && !sealed {
        state.borrow().apply_policy(&ui);
    }
    let offer = state.borrow().recovery_offer(ui.get_ui_rtl());
    ui.set_can_replace(state.borrow().replaceable());
    state.borrow_mut().sync(&ui);
    let drawn = original
        .map(|deck| opened::import(&ui, &state, deck))
        .transpose()?;
    let weak = ui.as_weak();
    ui.on_text_input_focused(move || {
        weak.upgrade()
            .is_some_and(|ui| crate::composing::text_input_focused(ui.window()))
    });

    // Numeric fields can contain incomplete numbers. Store edits at input
    // time, and let blur acknowledge only its own still-pending ticket.
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_flush(move || {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        if ui.get_update_installing() {
            tracing::warn!("ignoring flush while update installation is in progress");
            return false;
        }
        let mut s = shared.borrow_mut();
        let Some(edit) = s.pending.take() else {
            ui.set_pending_edit(false);
            return true;
        };
        ui.set_pending_edit(false);
        ui.set_completed(s.ticket);
        drop(s);
        bring_in(&ui, &shared, edit)
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_settle_typed(move || {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        let Some(edit) = shared.borrow_mut().pending.take() else {
            return true;
        };
        let typed = edit.clone();
        let applied = bring_in(&ui, &shared, edit);
        if applied {
            ui.set_pending_edit(false);
            ui.set_completed(shared.borrow().ticket);
        } else {
            // It is still typed, and can be put right.
            shared.borrow_mut().pending = Some(typed);
            ui.set_pending_edit(true);
            ui.set_dirty(true);
            ui.set_can_undo(true);
        }
        applied
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_draft(move |field, text| {
        let Some(ui) = weak.upgrade() else { return 0 };
        if ui.get_update_installing() {
            tracing::warn!(
                ?field,
                "ignoring inspector draft while update installation is in progress"
            );
            return 0;
        }
        if ui.get_read_only() {
            return 0;
        }
        let switching = matches!(shared.borrow().pending.as_ref().map(|edit| &edit.value),
            Some(EditValue::Number(previous, _)) if *previous != field);
        if switching {
            ui.invoke_flush();
        }
        let mut s = shared.borrow_mut();
        s.ticket = s.ticket.wrapping_add(1).max(1);
        s.pending = Some(s.edit(EditValue::Number(field, text)));
        ui.set_pending_edit(true);
        ui.set_dirty(true);
        ui.set_can_undo(true);
        s.ticket
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_finish(move |ticket| {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_update_installing() {
            tracing::warn!("ignoring inspector finish while update installation is in progress");
            return;
        }
        let current = shared.borrow().ticket;
        if current == ticket {
            ui.invoke_flush();
        }
    });
    // Callbacks use weak handles so closing an editor releases the session.
    // `view` callbacks also work while the presentation is read-only.
    macro_rules! bind {
        ($cb:ident, $render:expr, |$($rest:tt)*) => {
            bind!(@ $cb, $render, false, |$($rest)*)
        };
        (view $cb:ident, $render:expr, |$($rest:tt)*) => {
            bind!(@ $cb, $render, true, |$($rest)*)
        };
        (@ $cb:ident, $render:expr, $view:expr, |$s:ident,$window:ident $(,$arg:ident)*| $body:block) => {{
            let shared=state.clone();
            let weak=ui.as_weak();
            ui.$cb(move |$($arg),*|{
                let Some($window)=weak.upgrade() else {
                    return;
                };
                if $window.get_update_installing() {
                    tracing::warn!(
                        callback = stringify!($cb),
                        "ignoring editor mutation while update installation is in progress"
                    );
                    return;
                }
                if !$view && $window.get_read_only() {
                    return;
                }
                if !$window.get_presenting() && $window.invoke_flush() {
                    update(&$window,&shared,$render,|$s|$body);
                }
            });
        }};
    }
    charts::install(&ui, &state);
    diagrams::install(&ui, &state);
    special::install(&ui, &state);
    masters::install(&ui, &state);
    design_canvas::install(&ui, &state);
    let layouts = state.clone();
    let weak = ui.as_weak();
    ui.on_load_layouts(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        match layouts.borrow().deck.layout_names() {
            Ok(names) => {
                let fallback = if ui.get_ui_rtl() {
                    "تخطيط"
                } else {
                    "Layout"
                };
                let labels = names.iter().enumerate().map(|(i, name)| {
                    let label = if name.is_empty() { fallback } else { name };
                    slint::SharedString::from(format!("{}. {label}", i + 1))
                });
                ui.set_file_layouts(slint::ModelRc::new(slint::VecModel::from_iter(labels)));
            }
            Err(_) => {
                ui.set_file_layouts(Default::default());
                tracing::warn!("could not read presentation layouts");
            }
        }
    });
    bind!(on_apply_layout, true, |s, ui, from_file, index| {
        let slides = s.marked();
        let rtl = ui.get_ui_rtl();
        if from_file {
            s.deck.apply_from_layout(&slides, index as usize, rtl)?;
        } else {
            use SlideLayoutKind::*;
            let kinds = [
                Title,
                TitleAndContent,
                SectionHeader,
                TwoContent,
                Comparison,
                TitleOnly,
                Blank,
            ];
            let kind = *kinds.get(index as usize).context("invalid layout")?;
            s.deck.apply_layout(&slides, kind, rtl)?;
        }
        s.choose(vec![]);
        s.connector_start = None;
        s.hint = Some(if slides.len() == 1 {
            ("طُبّق التخطيط على الشريحة.", "Layout applied to the slide.")
        } else {
            (
                "طُبّق التخطيط على الشرائح المحددة.",
                "Layout applied to the selected slides.",
            )
        });
        Ok(())
    });
    bind!(on_insert_layout, true, |s, ui, index| {
        let rtl = ui.get_ui_rtl();
        let at = s.deck.add_from_layout(s.index, index as usize, rtl)?;
        tracing::info!(index, rtl, "inserted slide from presentation layout");
        s.select_slide(at);
        Ok(())
    });
    bind!(on_section_action, true, |s, ui, action, index, name| {
        use crate::SectionAction::*;
        let i = index as usize;
        let slide = s.current().id;
        tracing::debug!(?action, index, "section command");
        match action {
            Add => s.deck.add_section(
                s.index,
                &name,
                if ui.get_ui_rtl() {
                    "البداية"
                } else {
                    "Start"
                },
            )?,
            Rename => s.deck.rename_section(i, &name)?,
            Remove => s.deck.remove_section(i)?,
            Earlier | Later => {
                ensure!(index >= 0, "invalid section");
                s.deck.move_section(
                    i,
                    if action == Earlier {
                        i.saturating_sub(1)
                    } else {
                        i + 1
                    },
                )?;
                if let Some(at) = s.deck.slides().iter().position(|x| x.id == slide) {
                    s.index = at;
                }
            }
            Fold => {
                let groups = s.deck.sections();
                let id = &groups.get(i).context("invalid section")?.id;
                if !s.folded.remove(id) {
                    s.folded.insert(id.clone());
                }
            }
        }
        Ok(())
    });
    {
        let shared = state.clone();
        let weak = ui.as_weak();
        ui.on_load_footers(move || {
            let Some(ui) = weak.upgrade() else { return };
            let s = shared.borrow();
            let values = s.deck.footers(s.index);
            ui.set_footer_number(values.number);
            ui.set_footer_time(values.include_time);
            ui.set_footer_date(values.date.is_some());
            ui.set_footer_auto(values.date.as_ref().is_none_or(String::is_empty));
            ui.set_footer_fixed(values.date.unwrap_or_default().into());
            ui.set_footer_visible(values.footer.is_some());
            ui.set_footer_text(values.footer.unwrap_or_default().into());
            ui.set_footer_skip_title(values.skip_title);
        });
    }
    {
        use shara2e7_core::edit::{Hyperlink, ResizeMode, SlideAspect};
        let shared = state.clone();
        let weak = ui.as_weak();
        ui.on_load_destination(move || {
            let Some(ui) = weak.upgrade() else { return };
            let s = shared.borrow();
            let selected = if let Some(part) = s.part.as_ref().filter(|r| !r.is_empty()) {
                s.letters_of(part)
                    .into_iter()
                    .flat_map(|p| p.runs)
                    .find_map(|r| r.hyperlink)
            } else {
                s.element().ok().and_then(|e| e.hyperlink.clone())
            };
            let (kind, value) = match selected {
                Some(Hyperlink::External(url)) => (0, url.to_string()),
                Some(link @ Hyperlink::Slide(_)) => (
                    1,
                    link.destination(&s.deck, s.index)
                        .map(|i| (i + 1).to_string())
                        .unwrap_or_default(),
                ),
                Some(Hyperlink::First) => (2, String::new()),
                Some(Hyperlink::Last) => (3, String::new()),
                Some(Hyperlink::Next) => (4, String::new()),
                Some(Hyperlink::Previous) => (5, String::new()),
                _ => (0, String::new()),
            };
            ui.set_destination_kind(kind);
            ui.set_destination(value.into());
        });
        let shared = state.clone();
        let weak = ui.as_weak();
        ui.on_page_preset(move |preset| {
            let Some(ui) = weak.upgrade() else { return };
            let s = shared.borrow();
            let (w, h) = match preset {
                0 => (960., 540.),
                1 => (720., 540.),
                2 => (960., 600.),
                3 => (297. * 96. / 25.4, 210. * 96. / 25.4),
                4 => (1056., 816.),
                _ => (s.deck.width(), s.deck.height()),
            };
            ui.set_page_w(w.to_string().into());
            ui.set_page_h(h.to_string().into());
        });
        bind!(on_change_page, true, |s, ui| {
            let width = opened::digits(&ui.get_page_w()).parse()?;
            let height = opened::digits(&ui.get_page_h()).parse()?;
            let mode = match ui.get_page_mode() {
                1 => ResizeMode::Maximize,
                2 => ResizeMode::Keep,
                _ => ResizeMode::Fit,
            };
            s.deck
                .resize_slides(SlideAspect::Custom { width, height }, mode)?;
            s.hint = Some(("تم تغيير حجم الشرائح", "Slide size changed"));
            Ok(())
        });
        bind!(on_change_destination, true, |s, ui, action| {
            let value = ui.get_destination();
            let link = if action == 2 {
                Hyperlink::Removed
            } else {
                match ui.get_destination_kind() {
                    1 => {
                        let index = opened::digits(&value)
                            .parse::<usize>()?
                            .checked_sub(1)
                            .context("slide number")?;
                        Hyperlink::Slide(s.deck.slide(index).context("unknown slide")?.id)
                    }
                    2 => Hyperlink::First,
                    3 => Hyperlink::Last,
                    4 => Hyperlink::Next,
                    5 => Hyperlink::Previous,
                    _ => Hyperlink::external(&value)?,
                }
            };
            if action == 1 {
                if let Hyperlink::External(url) = link {
                    let address = opened::preview_address(&url, s.source.as_deref())
                        .context("unsupported link")?;
                    ui.set_link(address.into());
                } else {
                    s.select_slide(
                        link.destination(&s.deck, s.index)
                            .context("unknown slide")?,
                    );
                }
            } else {
                if s.part.as_ref().is_some_and(|r| !r.is_empty()) {
                    s.letters(ui.get_ui_rtl(), |lines| {
                        for r in lines.iter_mut().flat_map(|p| &mut p.runs) {
                            r.hyperlink = Some(link.clone());
                        }
                    })?;
                } else {
                    let id = s.element()?.id;
                    s.deck.set_shape_link(s.index, id, link)?;
                }
                s.hint = Some(if action == 2 {
                    ("تمت إزالة الارتباط", "Link removed")
                } else {
                    ("تم تحديث الارتباط", "Link updated")
                });
            }
            Ok(())
        });
    }
    bind!(on_apply_footers, true, |s, ui, all| {
        let rtl = ui.get_ui_rtl();
        let settings = shara2e7_core::edit::footer::Footers {
            number: ui.get_footer_number(),
            include_time: ui.get_footer_auto() && ui.get_footer_time(),
            date: ui.get_footer_date().then(|| {
                if ui.get_footer_auto() {
                    String::new()
                } else {
                    ui.get_footer_fixed().to_string()
                }
            }),
            footer: ui
                .get_footer_visible()
                .then(|| ui.get_footer_text().to_string()),
            skip_title: ui.get_footer_skip_title(),
        };
        tracing::debug!(
            all,
            rtl,
            number = settings.number,
            date = settings.date.is_some(),
            footer = settings.footer.is_some(),
            skip_title = settings.skip_title,
            "applying slide footers"
        );
        s.deck.set_footers(s.index, all, settings, rtl)?;
        s.hint = Some(("تم تحديث التذييل", "Footer settings updated"));
        Ok(())
    });
    bind!(on_review, true, |s, ui, action, row, value| {
        s.review(&ui, &action, row, &value)
    });
    bind!(on_turn_slides, true, |s, ui, rtl, all| {
        let indices = if all {
            (0..s.deck.slide_count()).collect()
        } else {
            s.marked()
        };
        let count = s.deck.turn_slides(&indices, rtl)?;
        let notice = match (ui.get_ui_rtl(), rtl) {
            (true, true) => format!("عدد الشرائح التي حُوّلت من اليمين إلى اليسار: {count}"),
            (true, false) => format!("عدد الشرائح التي حُوّلت من اليسار إلى اليمين: {count}"),
            (false, true) => format!("Slides turned right to left: {count}"),
            (false, false) => format!("Slides turned left to right: {count}"),
        };
        ui.set_told(Default::default());
        ui.set_direction_notice(notice.into());
        Ok(())
    });
    bind!(on_action, true, |s, ui, cmd| {
        s.action(cmd, ui.get_ui_rtl(), ui.get_align_to_slide())
    });
    bind!(view on_switch_view, true, |s, ui, mode| {
        ensure!((0..=5).contains(&mode) && (!s.reading() || mode != 2), "view unavailable");
        s.choose(vec![]);
        // Keep the selection when returning to the ribbon to apply a layout.
        // Enter in the sorter already navigates to a single focused slide.
        if mode > 1 {
            s.marks.clear();
        }
        if mode != 2 && ui.get_deck_view() == 2 {
            ui.set_outline_rows(Default::default());
            ui.set_line_text(Default::default());
        }
        ui.set_deck_view(mode);
        ui.set_line_number(0);
        ui.set_range_start(-1);
        ui.set_grid_cursor(s.index as i32);
        Ok(())
    });
    bind!(on_grid_select, true, |s, _ui, target, anchor| {
        let (at, from) = (usize::try_from(target)?, usize::try_from(anchor)?);
        ensure!(at < s.count() && from < s.count(), "missing slide");
        s.select_slide(at);
        s.marks = s.deck.slides()[from.min(at)..=from.max(at)]
            .iter()
            .map(|slide| slide.id)
            .collect();
        Ok(())
    });
    bind!(on_drop_selection, true, |s, _ui, source, target| {
        let (from, to) = (usize::try_from(source)?, usize::try_from(target)?);
        let mut selected = s.marked();
        if !selected.contains(&from) {
            selected = vec![from];
        }
        if !selected.contains(&to) {
            let at = s.deck.drop_slides(&selected, to)?;
            s.mark_slides(at, selected.len());
        }
        Ok(())
    });
    bind!(on_outline_action, true, |s, ui, action, value| {
        use shara2e7_core::edit::OutlineEdit::*;
        ensure!(ui.get_deck_view() == 2, "outline closed");
        let edit = match action.as_str() {
            "text" => Text(value.as_str()),
            "insert" => Insert,
            "promote" => Promote,
            "demote" => Demote,
            "up" => Earlier,
            "down" => Later,
            "remove" => Remove,
            _ => bail!("unknown outline action"),
        };
        let (index, line) = s.deck.edit_outline(
            s.index,
            ui.get_line_number() as usize,
            edit,
            objects::goes_left(&value, ui.get_ui_rtl()),
        )?;
        s.select_slide(index);
        ui.set_line_number(line as i32);
        Ok(())
    });
    bind!(view on_navigate, true, |s, ui, i| {
        ensure!((0..ui.get_count()).contains(&i), "slide index");
        s.select_slide(i as usize);
        Ok(())
    });
    bind!(view on_hit, ui.get_painting(), |s, ui, x, y| {
        s.hit(x, y);
        if ui.get_painting() && !ui.get_read_only() && !s.chosen.is_empty() {
            s.paint_format(Command::PasteFormatting)?;
        }
        Ok(())
    });
    bind!(on_bounds, true, |s, ui, x, y, w, h| {
        if s.chosen.len() > 1 {
            let ids = s.chosen.clone();
            return s.deck.fit_elements(s.index, &ids, Box2::new(x, y, w, h));
        }
        let el = s.element()?;
        let (id, b) = (el.id, el.bounds);
        if (b.w, b.h) == (w, h) {
            if (b.x, b.y) == (x, y) {
                return Ok(());
            }
            s.deck.move_element(s.index, id, x - b.x, y - b.y)
        } else {
            s.deck.resize_element(s.index, id, Box2::new(x, y, w, h))
        }
    });
    bind!(on_angle, true, |s, ui, angle| {
        let id = s.element()?.id;
        s.deck.rotate_element(s.index, id, angle)
    });
    bind!(on_rename_object, false, |s, ui, name| {
        let mut info = s
            .current()
            .object_info(&s.chosen)
            .context("choose one object")?;
        info.name = Some(name.to_string());
        tracing::debug!("editing object name");
        s.deck.set_object_info(s.index, &s.chosen, info)
    });
    bind!(on_describe, false, |s, ui, text| {
        let mut info = s
            .current()
            .object_info(&s.chosen)
            .context("choose one object")?;
        info.description = text.to_string();
        tracing::debug!("editing object description");
        s.deck.set_object_info(s.index, &s.chosen, info)
    });
    bind!(on_mark_decorative, false, |s, ui, marked| {
        let mut info = s
            .current()
            .object_info(&s.chosen)
            .context("choose one object")?;
        info.decorative = marked;
        tracing::debug!(marked, "editing decorative status");
        s.deck.set_object_info(s.index, &s.chosen, info)
    });
    bind!(on_format_notes, false, |s, ui, key, anchor, caret| {
        use shara2e7_core::edit::NoteFormat;
        let style = match key.as_str() {
            "b" => NoteFormat::Bold,
            "i" => NoteFormat::Italic,
            "u" => NoteFormat::Underline,
            "bullet" => NoteFormat::Bullets,
            "number" => NoteFormat::Numbers,
            "l" => NoteFormat::Left,
            "r" => NoteFormat::Right,
            _ => bail!("unknown notes format"),
        };
        let range = usize::try_from(anchor.min(caret))?..usize::try_from(anchor.max(caret))?;
        tracing::debug!(?style, "formatting speaker notes");
        s.deck.format_notes(s.index, range, style)
    });
    bind!(on_comment_action, true, |s, ui, command, row| {
        s.comment_command(&ui, command.as_str(), row)
    });
    bind!(on_notes_changed, true, |s, ui, notes| {
        s.apply(s.edit(EditValue::Notes(notes)))
    });
    bind!(on_text_changed, true, |s, ui, text| {
        s.apply(s.edit(EditValue::Text(text, ui.get_ui_rtl())))
    });
    bind!(on_typed, true, |s, ui, text, caret| {
        s.type_in(&text, usize::try_from(caret)?, ui.get_ui_rtl())
    });
    bind!(
        on_edit_background,
        true,
        |s, ui, key, choice, a, b, value| {
            appearance::background(
                s,
                key.as_str(),
                choice,
                a.as_str(),
                b.as_str(),
                value.as_str(),
            )
        }
    );
    bind!(on_decorate, true, |s, ui, key, choice, a, b, value| {
        let edit = appearance::read(key.as_str(), choice, a.as_str(), b.as_str(), value.as_str())
            .context("invalid appearance")?;
        s.decorate(edit)
    });
    bind!(on_paint, true, |s, ui, kind, c| { s.paint(kind, c) });

    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_has_effects(move |i| {
        let _ = weak.upgrade().map(|ui| ui.get_epoch());
        let present = shared.borrow().has_effects(i as usize);
        tracing::trace!(slide_index = i, present, "slide effect indicator");
        present
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_hidden(move |i| {
        let _ = weak.upgrade().map(|ui| ui.get_epoch());
        shared.borrow().is_hidden(i as usize)
    });
    saving::install(&ui, &state, install_dir.clone());
    wire_print(&ui, &state, install_dir.clone());
    let weak = ui.as_weak();
    let shared = state.clone();
    let save_install_dir = install_dir.clone();
    let save_to = Rc::new(move |path: SharedString, export: bool, replace: bool| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        if ui.get_update_installing() {
            tracing::warn!("ignoring save while update installation is in progress");
            return false;
        }
        if ui.get_read_only() {
            ui.set_read_only_notice(true);
            return false;
        }
        if !ui.invoke_flush() {
            return false;
        }
        let path = Path::new(path.as_str());
        let mut s = shared.borrow_mut();
        let rtl = ui.get_ui_rtl();
        let kept = match s.save(path, export, replace, save_install_dir.as_deref(), rtl) {
            Err(failure) => {
                ui.set_error(failure.message(replace, rtl).into());
                return false;
            }
            Ok(kept) => kept,
        };
        if !export && !saving::render_export_only(path) {
            s.apply_policy(&ui);
            ui.set_from_show(false);
            ui.set_can_replace(true);
            ui.set_flattened(s.document.imported() && ui.get_flattened());
            ui.set_document_name(label(path));
            ui.set_document_path(path.to_string_lossy().as_ref().into());
            ui.set_dirty(s.deck.is_dirty());
        }
        let note = kept.map(|kept| kept.message(rtl));
        ui.set_error(note.unwrap_or_default().into());
        true
    });
    let save = save_to.clone();
    ui.on_save_to(move |path, export| save(path, export, false));
    // The system's own window has asked before replacing a file.
    ui.on_save_over(move |path, export| save_to(path, export, true));
    finder::install(&ui, &state);
    format::install(&ui, &state);
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_design(move |index, font| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_read_only()
            || ui.get_presenting()
            || ui.get_update_installing()
            || !ui.invoke_flush()
        {
            return;
        }
        update(&ui, &shared, true, |s| {
            if font.is_empty() {
                s.deck.apply_theme(index as usize)?;
                s.hint = Some(("تم تطبيق النسق", "Theme applied"));
            } else {
                s.deck.set_theme_font(index as usize, &font)?;
                s.hint = Some(("تم تغيير خط العرض", "Presentation font changed"));
            }
            s.select_slide(s.index);
            fonts::look(&ui, &s.deck);
            Ok(())
        });
    });
    part::install(&ui, &state);
    on_slide::install(&ui, &state);
    pictures::install(&ui, &state);
    let clipboard = clipboard.unwrap_or_else(|| Box::<crate::clipboard::System>::default());
    let clipboard = Rc::new(RefCell::new(clipboard));
    slide_pictures::install(&ui, &state, clipboard.clone(), install_dir);
    lists::install(&ui, &state, &clipboard);
    paragraph::install(&ui, &state);
    spelling::install(&ui, &state);
    reuse::install(&ui, &state);
    objects::install(&ui, &state, clipboard);
    guides::install(&ui, &state);
    shapes::install(&ui, &state);
    preview::install(&ui, state.clone(), drawn)?;
    crate::chrome::install!(&ui);
    crate::dark::install(&ui);
    let weak_banner = ui.as_weak();
    ui.on_focus_update_banner(move || {
        if let Some(ui) = weak_banner.upgrade() {
            crate::chrome::focus_update_banner_editor(&ui);
        }
    });
    let updater = match injection {
        Some(inj) => Some(crate::update::attach_editor_with_backend(
            &ui,
            inj.config,
            inj.installed,
            inj.backend,
            inj.on_exit,
            inj.choosing,
        )),
        None => crate::update::attach_editor(&ui),
    };
    let weak = ui.as_weak();
    let updater_close = updater.clone();
    let closing = state.clone();
    ui.window().on_close_requested(move || {
        if let Some(ui) = weak.upgrade() {
            if ui.get_update_installing() {
                tracing::warn!("ignoring close request while update installation is in progress");
                return slint::CloseRequestResponse::KeepWindowShown;
            }
            // The question about the update comes first.
            if ui.get_update_asking() {
                return slint::CloseRequestResponse::KeepWindowShown;
            }
            // A job on its way to the printer: the print window asks first. So
            // does the window that asks where to save the PDF.
            if print_window::hold_close(&ui) || print_window::busy(&ui) {
                return slint::CloseRequestResponse::KeepWindowShown;
            }
            // The question must not end up under the print window.
            print_window::dismiss(&ui);
            // It would drop a word that an input method has not finished.
            crate::composing::finish(ui.window());
            ui.invoke_end_show();
            ui.set_typed_in(closing.borrow_mut().take_brought());
            // A number that cannot be used stays in its field: gone from there, nobody would
            // be asked the next time.
            let settled =
                ui.invoke_settle_typed() && ui.invoke_settle_dialogs() && ui.invoke_settle_menus();
            closing.borrow_mut().tell_refused(!settled);
            if !settled {
                crate::reopen::raise(ui.window());
                return slint::CloseRequestResponse::KeepWindowShown;
            }
            if ui.get_dirty() {
                ui.invoke_focus_canvas();
                ui.invoke_ask_close();
                return slint::CloseRequestResponse::KeepWindowShown;
            }
        }
        if let Some(ui) = weak.upgrade() {
            let _ = ui.hide();
            closing.borrow_mut().close_copies();
            keep_words(&ui);
        }
        if let Some(updater) = &updater_close {
            updater.shutdown();
        }
        slint::CloseRequestResponse::HideWindow
    });
    let weak = ui.as_weak();
    let discarded = state.clone();
    ui.on_discard(move || {
        if let Some(ui) = weak.upgrade() {
            if ui.get_update_installing() {
                tracing::warn!("ignoring discard while update installation is in progress");
                return;
            }
            let _ = ui.hide();
            discarded.borrow_mut().close_copies();
            keep_words(&ui);
            if let Some(updater) = &updater {
                updater.shutdown();
            }
        }
    });
    ui.invoke_refresh();
    maktab_kit::install_unsaved! { ui: ui, types: crate }
    saving::offer(&ui, offer);
    // Last: what an interrupted save left is asked about first.
    unsaved_copy::install(&ui, &state);
    if auto_show {
        let weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            if let Some(ui) = weak.upgrade() {
                ui.invoke_present(false);
            }
        });
    }
    Ok(ui)
}
