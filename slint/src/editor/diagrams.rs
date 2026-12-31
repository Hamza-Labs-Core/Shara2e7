// SPDX-License-Identifier: MPL-2.0
//! The SmartArt dialog. It works on a draft with a history of its own, so
//! Cancel touches neither the slide nor what can be redone on it.
use super::*;
use crate::{DiagramRow, DiagramStudio};
use shara2e7_core::{
    diagram::{Family, SmartArt},
    edit::SlideAspect,
};
use slint::{Model, ModelRc, VecModel};

/// As many steps as the slide itself could use.
const MAX_STEPS: usize = 100;

struct Draft {
    /// The slide and the diagram on it, or none for a new one.
    target: Option<(usize, u64)>,
    art: SmartArt,
    undo: Vec<SmartArt>,
    redo: Vec<SmartArt>,
    /// The row whose letters are one step for as long as they are typed.
    typing: Option<usize>,
    rows: Rc<VecModel<DiagramRow>>,
}

/// The diagram on a page of its own, as it would be on a slide.
fn picture(art: &SmartArt) -> Result<Image> {
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
    let (w, h) = (deck.width(), deck.height());
    let frame = Box2::new(w * 0.04, h * 0.06, w * 0.92, h * 0.88);
    deck.add_element(0, frame, ElementKind::SmartArt(art.clone()))?;
    let page = deck.to_deck()?.slide(0).context("missing preview")?;
    image(&page, 640)
}

impl Draft {
    fn row(&self, at: usize) -> DiagramRow {
        let node = &self.art.nodes()[at];
        DiagramRow {
            words: node.text.replace('\n', " ").into(),
            level: node.level as i32,
            up: self.art.can_shift(at, false),
            down: self.art.can_shift(at, true),
            promote: self.art.can_promote(at),
            demote: self.art.can_demote(at),
        }
    }

    /// Show the draft. `rebuilt`: there are other rows than before.
    fn show(&mut self, ui: &EditorWindow, row: usize, rebuilt: bool) {
        let studio = ui.global::<DiagramStudio>();
        let count = self.art.nodes().len();
        if rebuilt {
            let row = row.min(count - 1);
            studio.set_row(row as i32);
            self.rows = Rc::new(VecModel::from_iter((0..count).map(|i| self.row(i))));
            studio.set_rows(ModelRc::from(self.rows.clone()));
        }
        let family = Family::ALL.iter().position(|f| *f == self.art.family());
        studio.set_family(family.unwrap_or(0) as i32);
        studio.set_right_to_left(self.art.rtl);
        studio.set_can_undo(!self.undo.is_empty());
        studio.set_can_redo(!self.redo.is_empty());
        let rtl = ui.get_ui_rtl();
        match picture(&self.art) {
            Ok(shown) => {
                studio.set_picture(shown);
                studio.set_status(self.art.summary(rtl).into());
            }
            Err(error) => {
                tracing::info!("diagram preview refused: {error:#}");
                studio.set_status(refusal(rtl));
            }
        }
    }

    fn remember(&mut self) {
        self.redo.clear();
        self.undo.push(self.art.clone());
        if self.undo.len() > MAX_STEPS {
            self.undo.remove(0);
        }
    }

    /// Do one of the commands of the dialog. Returns the row that is chosen
    /// after it, if that is another one.
    fn change(&mut self, command: &str, at: i32) -> Result<Option<usize>> {
        let number = at.max(0) as usize;
        self.typing = None;
        let (from, to) = match command {
            "undo" => (&mut self.undo, &mut self.redo),
            "redo" => (&mut self.redo, &mut self.undo),
            _ => {
                let mut next = self.art.clone();
                let row = match command {
                    "add" => Some(next.add(number, "")?),
                    "below" => Some(next.add_below(number, "")?),
                    "remove" => {
                        next.remove(number)?;
                        Some(number.saturating_sub(1))
                    }
                    "up" => Some(next.shift(number, false)?),
                    "down" => Some(next.shift(number, true)?),
                    "promote" => {
                        next.promote(number)?;
                        Some(number)
                    }
                    "demote" => {
                        next.demote(number)?;
                        Some(number)
                    }
                    "family" => {
                        next.set_family(*Family::ALL.get(number).context("unknown layout")?);
                        None
                    }
                    "direction" => {
                        next.rtl = number == 1;
                        None
                    }
                    _ => bail!("unknown diagram command"),
                };
                if next != self.art {
                    self.remember();
                    self.art = next;
                }
                return Ok(row);
            }
        };
        if let Some(step) = from.pop() {
            to.push(std::mem::replace(&mut self.art, step));
        }
        Ok(None)
    }
}

fn refusal(rtl: bool) -> SharedString {
    if rtl {
        "تعذّر هذا التغيير. الحد الأقصى ٦٤ عنصرًا في سبعة مستويات."
    } else {
        "This change is not possible. A diagram has up to 64 items in seven levels."
    }
    .into()
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let studio = ui.global::<DiagramStudio>();
    let current = Rc::new(RefCell::new(None::<Draft>));
    let (draft, weak, shared) = (current.clone(), ui.as_weak(), state.clone());
    studio.on_begin(move |fresh| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_read_only() || ui.get_update_installing() {
            return;
        }
        let rtl = ui.get_ui_rtl();
        let found = if fresh {
            Some((None, SmartArt::starter(Family::Hierarchy, rtl)))
        } else {
            let s = shared.borrow();
            s.element().ok().and_then(|el| match &el.kind {
                ElementKind::SmartArt(art) => Some((Some((s.index, el.id)), art.clone())),
                _ => None,
            })
        };
        let Some((target, art)) = found else {
            let message = if rtl {
                "اختر رسم SmartArt قابلًا للتعديل أولًا"
            } else {
                "Select a SmartArt diagram that can be edited first"
            };
            ui.set_error(message.into());
            return;
        };
        let mut opened = Draft {
            target,
            art,
            undo: vec![],
            redo: vec![],
            typing: None,
            rows: Rc::default(),
        };
        opened.show(&ui, 0, true);
        *draft.borrow_mut() = Some(opened);
        let studio = ui.global::<DiagramStudio>();
        studio.set_fresh(fresh);
        studio.set_open(true);
    });
    let (draft, weak) = (current.clone(), ui.as_weak());
    studio.on_change(move |command, at| {
        let Some(ui) = weak.upgrade() else { return };
        let mut draft = draft.borrow_mut();
        let Some(draft) = draft.as_mut() else { return };
        let rtl = ui.get_ui_rtl();
        let studio = ui.global::<DiagramStudio>();
        let kept = studio.get_row().max(0) as usize;
        match draft.change(&command, at) {
            Ok(row) => {
                let stays = matches!(command.as_str(), "family" | "direction");
                draft.show(&ui, row.unwrap_or(kept), !stays);
            }
            Err(error) => {
                tracing::info!("diagram change refused: {error:#}");
                studio.set_status(refusal(rtl));
            }
        }
    });
    let (draft, weak) = (current.clone(), ui.as_weak());
    studio.on_relabel(move |row, words| {
        let Some(ui) = weak.upgrade() else { return };
        let mut draft = draft.borrow_mut();
        let Some(draft) = draft.as_mut() else { return };
        let at = row.max(0) as usize;
        let before = draft.art.clone();
        if let Err(error) = draft.art.relabel(at, words.as_str()) {
            tracing::info!("diagram label refused: {error:#}");
            let studio = ui.global::<DiagramStudio>();
            studio.set_status(refusal(ui.get_ui_rtl()));
            return;
        }
        if draft.art == before {
            return;
        }
        if draft.typing != Some(at) {
            let after = std::mem::replace(&mut draft.art, before);
            draft.remember();
            draft.art = after;
            draft.typing = Some(at);
        }
        if at < draft.rows.row_count() {
            draft.rows.set_row_data(at, draft.row(at));
        }
        draft.show(&ui, at, false);
    });
    let (weak, shared) = (ui.as_weak(), state.clone());
    studio.on_finish(move |commit| {
        let Some(ui) = weak.upgrade() else { return };
        let studio = ui.global::<DiagramStudio>();
        if commit {
            let draft = current.borrow();
            let Some(draft) = draft.as_ref() else { return };
            if ui.get_read_only() || ui.get_update_installing() {
                return;
            }
            let art = draft.art.clone();
            let placed = update(&ui, &shared, true, |s| match draft.target {
                Some((index, id)) => {
                    ensure!(
                        s.index == index && s.element()?.id == id,
                        "selection changed"
                    );
                    s.deck.set_smart_art(index, id, art)
                }
                None => s.place_new(
                    s.deck.width() * 0.7,
                    s.deck.height() * 0.6,
                    ElementKind::SmartArt(art),
                ),
            });
            if !placed {
                studio.set_status(ui.get_error());
                return;
            }
        }
        *current.borrow_mut() = None;
        studio.set_open(false);
    });
}
