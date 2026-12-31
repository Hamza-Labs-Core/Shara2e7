// SPDX-License-Identifier: MPL-2.0
//! The canvas of the Master View. A master or a layout opens as a page of its
//! own, where shapes, groups, tables and charts are edited like those of a
//! slide. Every change goes back to the presentation as one step to undo.
use super::*;
use crate::{MasterObject, MasterStudio};
use shara2e7_core::{
    chart::Chart,
    edit::{Background, DesignEdit, Focus, Radial, Stack},
};
use slint::{Model, ModelRc, VecModel};

/// What was typed beside the canvas and is not applied yet.
struct Typed<'a> {
    words: Option<&'a str>,
    fill: Option<&'a str>,
    /// A row, a column and the text of that cell.
    cell: Option<(usize, usize, &'a str)>,
}

/// The master or layout on the canvas.
pub(super) struct Sheet {
    path: String,
    deck: DeckSession,
    chosen: Vec<u64>,
}

impl Sheet {
    fn slide(&self) -> Option<&shara2e7_core::edit::EditableSlide> {
        self.deck.slide(0)
    }

    /// The chosen object when it is alone.
    pub(super) fn element(&self) -> Option<&SlideElement> {
        match self.chosen[..] {
            [id] => self.slide()?.element(id),
            _ => None,
        }
    }
}

impl State {
    /// Open the master or layout at a place in the list.
    fn open_design(&mut self, at: usize) -> Result<()> {
        let designs = self.deck.designs()?;
        let design = designs
            .get(at)
            .or(designs.first())
            .context("missing design")?;
        self.design_sheet = Some(Sheet {
            deck: self.deck.design_sheet(&design.path)?,
            path: design.path.clone(),
            chosen: vec![],
        });
        Ok(())
    }

    /// Read the open design again, after the presentation changed. The chosen
    /// objects stay chosen when there are as many as before.
    fn reopen_design(&mut self) -> Result<()> {
        let sheet = self.design_sheet.as_mut().context("no open design")?;
        let places = |sheet: &Sheet| -> (usize, Vec<usize>) {
            let elements = sheet.slide().map_or(&[][..], |s| s.elements.as_slice());
            let chosen = elements
                .iter()
                .enumerate()
                .filter(|(_, el)| sheet.chosen.contains(&el.id))
                .map(|(i, _)| i)
                .collect();
            (elements.len(), chosen)
        };
        let (count, chosen) = places(sheet);
        sheet.deck = self.deck.design_sheet(&sheet.path)?;
        let elements = sheet
            .deck
            .slide(0)
            .map_or(&[][..], |s| s.elements.as_slice());
        sheet.chosen = if elements.len() == count {
            chosen.into_iter().map(|i| elements[i].id).collect()
        } else {
            vec![]
        };
        Ok(())
    }

    /// Change the open design and everything that follows it. The change
    /// returns what is chosen after it.
    fn design(
        &mut self,
        change: impl FnOnce(&mut DeckSession, &[u64]) -> Result<Vec<u64>>,
    ) -> Result<()> {
        let sheet = self.design_sheet.as_mut().context("no open design")?;
        let before = sheet.deck.clone();
        let done = change(&mut sheet.deck, &sheet.chosen).and_then(|chosen| {
            self.deck.set_design_sheet(&sheet.path, &sheet.deck)?;
            Ok(chosen)
        });
        match done {
            Ok(chosen) => sheet.chosen = chosen,
            Err(error) => {
                sheet.deck = before;
                return Err(error);
            }
        }
        self.select_slide(self.index);
        self.reopen_design()
    }

    /// Put a chart on the open design, or change the one that is there.
    pub(super) fn design_chart(&mut self, id: Option<u64>, chart: Chart) -> Result<()> {
        self.design(|deck, chosen| match id {
            Some(id) => {
                deck.set_chart(0, id, chart)?;
                Ok(chosen.to_vec())
            }
            None => place(deck, 0.5, 0.5, ElementKind::Chart(chart)),
        })
    }

    /// Apply all that was typed as one step. Nothing changes when a part of it is not
    /// possible.
    fn write_design(&mut self, typed: &Typed, rtl: bool) -> Result<()> {
        let fill = typed.fill.map(paint).transpose()?;
        self.design(|deck, chosen| {
            deck.together(|deck| {
                let id = *chosen.first().context("nothing chosen")?;
                if let Some(words) = typed.words {
                    let el = deck.slide(0).and_then(|s| s.element(id));
                    let Some(ElementKind::Shape { paragraphs, .. }) = el.map(|el| &el.kind) else {
                        bail!("select a shape")
                    };
                    let lines = TextParagraph::reconcile(paragraphs, words, 24., rtl)?;
                    deck.set_shape_paragraphs(0, id, lines)?;
                }
                if let Some(fill) = fill {
                    let el = deck.slide(0).and_then(|s| s.element(id));
                    let Some(ElementKind::Shape { stroke, .. }) = el.map(|el| &el.kind) else {
                        bail!("select a shape")
                    };
                    let stroke = *stroke;
                    deck.set_shape_paint(0, id, fill, stroke)?;
                }
                if let Some((row, column, text)) = typed.cell {
                    deck.set_table_cell_text(0, id, row, column, text.to_owned(), rtl)?;
                }
                Ok(chosen.to_vec())
            })
        })
    }

    /// Give the open design a background.
    fn backdrop(&mut self, way: i32, focus: i32, first: &str, second: &str) -> Result<()> {
        let color = |text: &str| paint(text)?.context("missing color");
        let stops = |last| -> Result<_> { Ok(vec![(0, color(first)?), (100000, last)]) };
        let fill = match way {
            0 => Background::Solid(color(first)?),
            1 => Background::Linear {
                angle: 5400000,
                stops: stops(color(second)?)?,
            },
            _ => Background::Radial {
                radial: Radial {
                    focus: *Focus::ALL.get(focus as usize).context("unknown place")?,
                    ..Radial::default()
                },
                stops: stops(color(second)?)?,
            },
        };
        let path = &self.design_sheet.as_ref().context("no open design")?.path;
        let fill = fill.design().context("no such background")?;
        self.deck.edit_design(path, DesignEdit::Background(fill))?;
        self.select_slide(self.index);
        self.reopen_design()
    }

    fn design_action(&mut self, action: &str, rtl: bool) -> Result<()> {
        if matches!(action, "undo" | "redo") {
            if action == "undo" {
                self.deck.undo();
            } else {
                self.deck.redo();
            }
            self.select_slide(self.index);
            // The design that is open can be one that this step took away.
            return self.reopen_design().or_else(|_| self.open_design(0));
        }
        self.design(|deck, chosen| {
            let new = match action {
                "text" => Command::TextBox,
                "rect" => Command::Rectangle,
                "round" => Command::Rounded,
                "ellipse" => Command::Ellipse,
                "diamond" => Command::Diamond,
                "table" => Command::Table,
                _ => {
                    match action {
                        "group" => deck.group_elements(0, chosen)?,
                        "ungroup" => deck.ungroup_elements(0, chosen)?,
                        "front" => deck.stack_elements(0, chosen, Stack::Front)?,
                        "back" => deck.stack_elements(0, chosen, Stack::Back)?,
                        "delete" => {
                            deck.delete_elements(0, chosen)?;
                            return Ok(vec![]);
                        }
                        _ => bail!("unknown design command"),
                    }
                    return Ok(chosen.to_vec());
                }
            };
            let (w, h, kind) = new_object(new, deck.width(), deck.height(), rtl)?;
            place(deck, w / deck.width(), h / deck.height(), kind)
        })
    }
}

/// A new object in the middle of the page, beside those before it.
fn place(deck: &mut DeckSession, w: f32, h: f32, kind: ElementKind) -> Result<Vec<u64>> {
    let (pw, ph) = (deck.width(), deck.height());
    let count = deck.slide(0).map_or(0, |s| s.elements.len());
    let step = (count % 7) as f32 * pw.min(ph) * 0.025;
    let (w, h) = (w * pw, h * ph);
    let bounds = Box2::new((pw - w) / 2. + step, (ph - h) / 2. + step, w, h);
    Ok(vec![deck.add_element(0, bounds, kind)?])
}

fn name(el: &SlideElement, rtl: bool) -> SharedString {
    let own = el.object_name();
    if !own.trim().is_empty() {
        return own.into();
    }
    let (ar, en) = match &el.kind {
        ElementKind::Shape { .. } => ("شكل", "Shape"),
        ElementKind::Chart(_) => ("مخطط بياني", "Chart"),
        ElementKind::SmartArt(_) => ("SmartArt", "SmartArt"),
        ElementKind::Image { .. } => ("صورة", "Picture"),
        ElementKind::Table { .. } => ("جدول", "Table"),
        ElementKind::Kept { .. } => ("عنصر", "Object"),
    };
    if rtl { ar } else { en }.into()
}

/// Bring the canvas up to date with the open design.
pub(super) fn show(ui: &EditorWindow, s: &State) {
    let studio = ui.global::<MasterStudio>();
    let Some(sheet) = &s.design_sheet else {
        studio.set_open(false);
        return;
    };
    let rtl = ui.get_ui_rtl();
    let page = sheet.deck.to_deck().map(|deck| deck.slide(0));
    if let Ok(Some(page)) = page
        && let Ok(shown) = image(&page, 1200)
    {
        studio.set_picture(shown);
    }
    let designs = s.deck.designs().unwrap_or_default();
    let at = designs.iter().position(|d| d.path == sheet.path);
    studio.set_design(at.unwrap_or(0) as i32);
    let labels = designs.iter().map(|d| {
        let role = match (rtl, d.master) {
            (true, true) => "رئيسية",
            (true, false) => "تخطيط",
            (false, true) => "Master",
            (false, false) => "Layout",
        };
        SharedString::from(format!("{role} · {}", d.name))
    });
    studio.set_designs(ModelRc::new(VecModel::from_iter(labels)));
    let (w, h) = (sheet.deck.width(), sheet.deck.height());
    studio.set_page_width(w);
    studio.set_page_height(h);
    studio.set_can_undo(s.deck.can_undo());
    studio.set_can_redo(s.deck.can_redo());
    let Some(slide) = sheet.slide() else { return };
    let objects = slide.elements.iter().map(|el| {
        let b = slide.frame(&[el.id]).unwrap_or(el.bounds);
        MasterObject {
            name: name(el, rtl),
            left: b.x / w,
            top: b.y / h,
            w: b.w / w,
            h: b.h / h,
            chosen: sheet.chosen.contains(&el.id),
            grouped: !el.groups.is_empty(),
        }
    });
    // The rows stay where they are: the pointer can be holding one of them.
    let shown = studio.get_objects();
    match shown.as_any().downcast_ref::<VecModel<MasterObject>>() {
        Some(shown) => charts::renew(shown, objects.collect()),
        None => studio.set_objects(ModelRc::new(VecModel::from_iter(objects))),
    }
    let frame = slide.frame(&sheet.chosen);
    let b = frame.unwrap_or(Box2::new(0., 0., 0., 0.));
    studio.set_any(frame.is_some());
    studio.set_left(b.x / w);
    studio.set_top(b.y / h);
    studio.set_wide(b.w / w);
    studio.set_high(b.h / h);
    let kind = |id: &u64| slide.element(*id).map(|el| &el.kind);
    let table = |id: &u64| matches!(kind(id), Some(ElementKind::Table { .. }));
    studio.set_can_group(slide.units(&sheet.chosen).len() > 1 && !sheet.chosen.iter().any(table));
    studio.set_can_ungroup(slide.grouped(&sheet.chosen));
    let one = sheet.element().map(|el| &el.kind);
    studio.set_chart(matches!(one, Some(ElementKind::Chart(_))));
    let words = match one {
        Some(ElementKind::Shape { paragraphs, .. }) => Some(
            paragraphs
                .iter()
                .map(TextParagraph::plain_text)
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => None,
    };
    studio.set_writable(words.is_some());
    studio.set_words(words.unwrap_or_default().into());
    let fill = match one {
        Some(ElementKind::Shape {
            fill: Some([r, g, b, _]),
            ..
        }) => format!("{r:02X}{g:02X}{b:02X}"),
        _ => String::new(),
    };
    studio.set_fill(fill.into());
    let rows = match one {
        Some(ElementKind::Table { rows, .. }) => &rows[..],
        _ => &[],
    };
    let cells: Vec<Vec<SharedString>> = rows
        .iter()
        .map(|row| {
            row.cells
                .iter()
                .map(|cell| {
                    let lines: Vec<_> = cell
                        .paragraphs
                        .iter()
                        .map(TextParagraph::plain_text)
                        .collect();
                    lines.join(" ").into()
                })
                .collect()
        })
        .collect();
    show_cells(&studio, cells);
    studio.set_revision(studio.get_revision().wrapping_add(1));
}

/// The cells of a table of the same size change in place, so the one with the
/// caret keeps it.
fn show_cells(studio: &MasterStudio, cells: Vec<Vec<SharedString>>) {
    let shown = studio.get_cells();
    let same = shown.row_count() == cells.len()
        && shown
            .iter()
            .zip(&cells)
            .all(|(row, now)| row.row_count() == now.len());
    if !same {
        let rows = cells
            .into_iter()
            .map(|row| ModelRc::new(VecModel::from(row)));
        studio.set_cells(ModelRc::new(VecModel::from_iter(rows)));
        return;
    }
    for (row, now) in shown.iter().zip(cells) {
        for (i, text) in now.into_iter().enumerate() {
            if row.row_data(i).as_ref() != Some(&text) {
                row.set_row_data(i, text);
            }
        }
    }
}

/// Six digits, or none for no fill.
fn paint(text: &str) -> Result<Option<[u8; 4]>> {
    let hex = text.trim().trim_start_matches('#');
    if hex.is_empty() {
        return Ok(None);
    }
    ensure!(
        hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid color"
    );
    let [_, r, g, b] = u32::from_str_radix(hex, 16)?.to_be_bytes();
    Ok(Some([r, g, b, 255]))
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let studio = ui.global::<MasterStudio>();
    /// Run a change, show it, and say whether it was made.
    fn run(
        ui: &EditorWindow,
        state: &SharedState,
        change: impl FnOnce(&mut State) -> Result<()>,
    ) -> bool {
        if ui.get_read_only() || ui.get_update_installing() || ui.get_presenting() {
            return false;
        }
        let done = update(ui, state, true, change);
        let rtl = ui.get_ui_rtl();
        let message = match (done, rtl) {
            (true, true) => "تم تحديث التصميم والشرائح",
            (true, false) => "Design and slides updated",
            (false, true) => "تعذّر هذا التغيير. تحقّق من القيم والعناصر المحددة.",
            (false, false) => {
                "This change is not possible. Check the values and the selected objects."
            }
        };
        show(ui, &state.borrow());
        ui.global::<MasterStudio>().set_status(message.into());
        done
    }
    macro_rules! bind {
        ($callback:ident, |$ui:ident, $state:ident $(,$arg:ident)*| $body:block) => {{
            let (weak, $state) = (ui.as_weak(), state.clone());
            studio.$callback(move |$($arg),*| {
                let Some($ui) = weak.upgrade() else { return };
                $body
            });
        }};
    }
    bind!(on_begin, |ui, state, at| {
        if ui.get_read_only() || ui.get_update_installing() || ui.get_presenting() {
            return;
        }
        let opened = state.borrow_mut().open_design(at.max(0) as usize);
        if let Err(error) = opened {
            tracing::info!("design canvas refused: {error:#}");
            let message = if ui.get_ui_rtl() {
                "تعذّر فتح التصميم على اللوحة."
            } else {
                "Could not open this design on the canvas."
            };
            ui.set_design_status(message.into());
            ui.set_error(message.into());
            return;
        }
        show(&ui, &state.borrow());
        let studio = ui.global::<MasterStudio>();
        studio.set_status(SharedString::default());
        studio.set_open(true);
    });
    bind!(on_close, |ui, state| {
        state.borrow_mut().design_sheet = None;
        ui.global::<MasterStudio>().set_open(false);
    });
    bind!(on_pick, |ui, state, at, more| {
        if let Some(sheet) = &mut state.borrow_mut().design_sheet {
            let slide = sheet.deck.slide(0);
            let id = usize::try_from(at)
                .ok()
                .and_then(|at| slide?.elements.get(at))
                .map(|el| el.id);
            // A member stands for its whole group.
            let unit = id.and_then(|id| Some(slide?.whole(&[id])));
            let unit = unit.unwrap_or_default();
            let held = unit.iter().any(|id| sheet.chosen.contains(id));
            if !more {
                if !held {
                    sheet.chosen = unit;
                }
            } else if held {
                sheet.chosen.retain(|id| !unit.contains(id));
            } else {
                sheet.chosen.extend(unit);
            }
        }
        show(&ui, &state.borrow());
    });
    bind!(on_pick_all, |ui, state| {
        if let Some(sheet) = &mut state.borrow_mut().design_sheet {
            let elements = sheet
                .deck
                .slide(0)
                .map_or(&[][..], |s| s.elements.as_slice());
            sheet.chosen = elements.iter().map(|el| el.id).collect();
        }
        show(&ui, &state.borrow());
    });
    bind!(on_fit, |ui, state, x, y, w, h| {
        run(&ui, &state, |s| {
            s.design(|deck, chosen| {
                let (pw, ph) = (deck.width(), deck.height());
                let to = Box2::new(x * pw, y * ph, w * pw, h * ph);
                deck.fit_elements(0, chosen, to)?;
                Ok(chosen.to_vec())
            })
        });
    });
    bind!(on_nudge, |ui, state, dx, dy| {
        run(&ui, &state, |s| {
            s.design(|deck, chosen| {
                deck.move_elements(0, chosen, dx, dy)?;
                Ok(chosen.to_vec())
            })
        });
    });
    bind!(on_action, |ui, state, action| {
        let rtl = ui.get_ui_rtl();
        run(&ui, &state, |s| s.design_action(&action, rtl));
    });
    let (weak, shared) = (ui.as_weak(), state.clone());
    studio.on_apply(move |writes, words, paints, fill, row, column, text| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        let place = usize::try_from(row).ok().zip(usize::try_from(column).ok());
        let typed = Typed {
            words: writes.then_some(words.as_str()),
            fill: paints.then_some(fill.as_str()),
            cell: place.map(|(row, column)| (row, column, text.as_str())),
        };
        let (rtl, studio) = (ui.get_ui_rtl(), ui.global::<MasterStudio>());
        let before = studio.get_revision();
        let done = run(&ui, &shared, |s| s.write_design(&typed, rtl));
        if !done {
            // The fields keep what was typed.
            studio.set_revision(before);
        }
        done
    });
    bind!(on_backdrop, |ui, state, way, focus, first, second| {
        run(&ui, &state, |s| s.backdrop(way, focus, &first, &second));
    });
}
