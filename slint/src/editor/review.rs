// SPDX-License-Identifier: MPL-2.0
//! File commands for protecting a presentation and reviewing another version.
use super::*;
use shara2e7_core::{
    edit::compare::{Change, Kind, Review},
    protection,
};

impl State {
    pub(super) fn apply_policy(&self, ui: &EditorWindow) {
        let lock = self.policy.marked || self.policy.recommended || self.policy.requires_verifier();
        ui.set_marked_final(self.policy.marked);
        ui.set_has_password(self.policy.protected());
        ui.set_write_password(self.policy.requires_verifier());
        ui.set_read_only_reason(if lock { 3 } else { 0 });
        ui.set_read_only(lock);
    }
}

fn heading(c: &Change, rtl: bool) -> String {
    let (en, ar) = match c.kind {
        Kind::InsertSlide => ("Added slide", "شريحة مضافة"),
        Kind::RemoveSlide => ("Deleted slide", "شريحة محذوفة"),
        Kind::MoveSlide => ("Moved slide", "تغيير ترتيب الشريحة"),
        Kind::Notes => ("Speaker notes", "ملاحظات المتحدث"),
        Kind::Visibility if c.after == "true" => ("Hide slide", "إخفاء الشريحة"),
        Kind::Visibility => ("Show slide", "إظهار الشريحة"),
        Kind::MasterGraphics if c.after == "true" => {
            ("Hide master graphics", "إخفاء رسومات القالب")
        }
        Kind::MasterGraphics => ("Show master graphics", "إظهار رسومات القالب"),
        Kind::Backdrop => ("Slide background", "خلفية الشريحة"),
        Kind::Timing => ("Transition and timing", "الانتقال والتوقيت"),
        Kind::InsertObject => ("Added object", "عنصر مضاف"),
        Kind::RemoveObject => ("Deleted object", "عنصر محذوف"),
        Kind::MoveObject => ("Stacking order", "ترتيب الطبقات"),
        Kind::Text => ("Object text", "نص العنصر"),
        Kind::Object => (
            "Object position, content or formatting",
            "موضع العنصر أو محتواه أو تنسيقه",
        ),
    };
    let n = c.slide + 1;
    let mut title = if rtl {
        format!("الشريحة {n} · {ar}")
    } else {
        format!("Slide {n} · {en}")
    };
    if let Some(at) = c.object {
        title.push_str(&format!(" #{}", at + 1));
    }
    title
}
fn describe(c: &Change, rtl: bool) -> String {
    let mut title = heading(c, rtl);
    if matches!(c.kind, Kind::Visibility | Kind::MasterGraphics) {
        return title;
    }
    if c.before != c.after {
        let (before, after) = if rtl {
            ("الحالي", "المقترح")
        } else {
            ("Current", "Proposed")
        };
        title.push_str(&format!("\n{before}  {}\n{after}  {}", c.before, c.after));
    } else if !c.after.is_empty() {
        title.push_str(&format!("\n{}", c.after));
    }
    title
}
struct Decision {
    index: usize,
    edited: bool,
}
struct Comparison {
    review: Review,
    pending: Vec<usize>,
    cursor: usize,
    undo: Vec<Decision>,
    redo: Vec<Decision>,
}
impl Comparison {
    fn show(&self, ui: &EditorWindow, rebuild: bool) {
        let rtl = ui.get_ui_rtl();
        if rebuild {
            let labels = self
                .pending
                .iter()
                .map(|&n| SharedString::from(heading(&self.review.changes()[n], rtl)));
            ui.set_differences(slint::ModelRc::new(slint::VecModel::from_iter(labels)));
        }
        ui.set_active_difference(self.cursor as i32);
        let count = self.pending.len();
        let text = if let Some(&n) = self.pending.get(self.cursor) {
            format!(
                "{} / {count}\n{}",
                self.cursor + 1,
                describe(&self.review.changes()[n], rtl)
            )
        } else if rtl {
            "لا توجد تغييرات أخرى للمراجعة".into()
        } else {
            "No changes left to review".into()
        };
        ui.set_difference(text.into());
        ui.set_more_changes(count > 0);
        ui.set_review_back(!self.undo.is_empty());
        ui.set_review_forward(!self.redo.is_empty());
    }
    fn step(&mut self, s: &mut State, action: &str) -> Result<()> {
        let len = self.pending.len();
        match action {
            "next" if len > 0 => self.cursor = (self.cursor + 1) % len,
            "previous" if len > 0 => self.cursor = (self.cursor + len - 1) % len,
            "accept" | "reject" if len > 0 => {
                let index = self.pending[self.cursor];
                let was = s.deck.revision();
                if action == "accept" {
                    let at = self.review.accept(&mut s.deck, index)?;
                    s.select_slide(at);
                }
                self.undo.push(Decision {
                    index,
                    edited: s.deck.revision() != was,
                });
                self.redo.clear();
                self.pending.remove(self.cursor);
            }
            "undo" if !self.undo.is_empty() => {
                let decision = self.undo.last().context("decision")?;
                ensure!(!decision.edited || s.deck.undo(), "cannot undo");
                self.cursor = self.pending.partition_point(|i| *i < decision.index);
                self.pending.insert(self.cursor, decision.index);
                self.redo.push(self.undo.pop().context("decision")?);
                s.select_slide(s.index);
            }
            "redo" if !self.redo.is_empty() => {
                let decision = self.redo.last().context("decision")?;
                self.cursor = self
                    .pending
                    .binary_search(&decision.index)
                    .map_err(|_| anyhow::anyhow!("missing change"))?;
                ensure!(!decision.edited || s.deck.redo(), "cannot redo");
                self.pending.remove(self.cursor);
                self.undo.push(self.redo.pop().context("decision")?);
                s.select_slide(s.index);
            }
            _ => (),
        }
        self.cursor = self.cursor.min(self.pending.len().saturating_sub(1));
        Ok(())
    }
}

fn open_sealed(ui: &EditorWindow, shared: &SharedState, secret: &str) -> Result<()> {
    let original = {
        let s = shared.borrow();
        ensure!(s.private_source && !s.policy.protected(), "not pending");
        protection::unlock(s.document.input().context("missing input")?, secret)?
    };
    original.slide(0).context("empty deck")?;
    let mut policy = protection::Protection::read(&original)?;
    policy.set_password(secret.to_owned())?;
    let drawn = opened::import(ui, shared, original.clone())?;
    {
        let mut s = shared.borrow_mut();
        s.policy = policy;
        s.original = Some(opened::Original::new(original));
        s.sync(ui);
    }
    drawn.send(())?;
    ui.invoke_refresh();
    Ok(())
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let weak = ui.as_weak();
    let shared = state.clone();
    let mut_review = RefCell::new(None::<Comparison>);
    ui.on_deck_action(move |action, value, flag, clear| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        if ui.get_update_installing() {
            return false;
        }
        let run = || -> Result<()> {
            let mut review = mut_review.borrow_mut();
            if action == "cancel" {
                *review = None;
                ui.set_differences(Default::default());
                ui.set_difference(Default::default());
                if ui.get_deck_dialog() == 1 {
                    let mut s = shared.borrow_mut();
                    s.source = None;
                    s.document = Default::default();
                    s.private_source = false;
                    ui.set_document_name(Default::default());
                    ui.set_document_path(Default::default());
                    ui.set_can_replace(false);
                    ui.set_read_only(false);
                }
                ui.set_deck_dialog(0);
                return Ok(());
            }
            if action == "open" && ui.get_deck_dialog() == 1 {
                open_sealed(&ui, &shared, &value)?;
                ui.set_deck_dialog(0);
                return Ok(());
            }
            let mut s = shared.borrow_mut();
            if action == "edit" && ui.get_read_only_reason() == 3 {
                ensure!(s.policy.can_edit(&value), "write password required");
                ui.set_read_only(false);
                ui.set_read_only_reason(0);
                ui.set_read_only_notice(false);
                ui.set_deck_dialog(0);
                return Ok(());
            }
            ensure!(!ui.get_read_only(), "read only");
            match action.as_str() {
                "protect" => {
                    if clear {
                        s.policy.remove_password();
                    } else if !value.is_empty() {
                        s.policy.set_password(value.to_string())?;
                        s.drop_copy();
                    }
                    s.policy.mark(flag);
                    s.deck.mark_unsaved();
                    ui.set_marked_final(flag);
                    ui.set_has_password(s.policy.protected());
                    ui.set_deck_dialog(0);
                }
                "compare" => {
                    let bytes = reuse::read(value.trim().trim_matches('"'))?;
                    let (other, _) = import_deck(&shara2e7_core::open(&bytes)?)?;
                    let diff = Review::new(&s.deck, other, flag);
                    let list = Comparison {
                        pending: (0..diff.changes().len()).collect(),
                        review: diff,
                        cursor: 0,
                        undo: vec![],
                        redo: vec![],
                    };
                    list.show(&ui, true);
                    *review = Some(list);
                    ui.set_deck_dialog(5);
                }
                _ => {
                    let list = review.as_mut().context("no review")?;
                    if action == "choose" {
                        let index = value.parse::<usize>()?;
                        ensure!(index < list.pending.len(), "unknown change");
                        list.cursor = index;
                    } else {
                        list.step(&mut s, &action)?;
                    }
                    let edited = matches!(action.as_str(), "accept" | "reject" | "undo" | "redo");
                    list.show(&ui, edited);
                    if !edited {
                        return Ok(());
                    }
                }
            }
            s.sync(&ui);
            drop(s);
            ui.invoke_refresh();
            Ok(())
        };
        run().is_ok()
    });
}
