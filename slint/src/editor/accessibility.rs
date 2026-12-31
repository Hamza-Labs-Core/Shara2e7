// SPDX-License-Identifier: MPL-2.0
use super::*;
use shara2e7_core::edit::{Stack, checker::Problem};

fn words(problem: Problem, rtl: bool) -> (&'static str, &'static str) {
    use Problem::*;
    match (problem, rtl) {
        (Title, false) => ("Missing title", "Add title"),
        (Title, true) => ("العنوان مفقود", "إضافة عنوان"),
        (Description, false) => ("Missing description", "Save description"),
        (Description, true) => ("الوصف مفقود", "حفظ الوصف"),
        (Contrast, false) => ("Weak contrast", "Use black or white text"),
        (Contrast, true) => ("تباين ضعيف", "استخدام نص أسود أو أبيض"),
        (Order, false) => ("Check reading order", "Read earlier"),
        (Order, true) => ("راجع ترتيب القراءة", "تقديم القراءة"),
        (Header, false) => ("No header row", "Mark header row"),
        (Header, true) => ("لا يوجد صف عناوين", "تعيين صف العناوين"),
        (Arabic, false) => ("Check Arabic language and direction", "Set Arabic and RTL"),
        (Arabic, true) => (
            "راجع لغة النص العربي واتجاهه",
            "ضبط العربية والكتابة من اليمين إلى اليسار",
        ),
    }
}

fn label(el: &SlideElement, rtl: bool) -> String {
    let (ar, en) = match &el.kind {
        ElementKind::Shape { paragraphs, .. } => {
            if let Some(run) = paragraphs
                .iter()
                .flat_map(|p| &p.runs)
                .find(|r| !r.text.trim().is_empty())
            {
                return run.text.trim().chars().take(24).collect();
            }
            ("شكل", "Shape")
        }
        ElementKind::Chart(c) => return c.summary(rtl),
        ElementKind::SmartArt(art) => return art.summary(rtl),
        ElementKind::Image { .. } => ("صورة", "Picture"),
        ElementKind::Table { .. } => ("جدول", "Table"),
        ElementKind::Kept { name, .. } => ("عنصر", name.as_str()),
    };
    [
        el.description(),
        el.object_name(),
        if rtl { ar } else { en },
    ]
    .into_iter()
    .find(|s| !s.trim().is_empty())
    .unwrap_or(en)
    .chars()
    .take(24)
    .collect()
}

impl State {
    pub(super) fn review(
        &mut self,
        ui: &EditorWindow,
        action: &str,
        row: i32,
        value: &str,
    ) -> Result<()> {
        let rtl = ui.get_ui_rtl();
        let order = ui.get_review_order();
        let mut row = row.max(0) as usize;
        let mut selected = self.selected;
        if !order && action == "open" {
            self.findings = self.deck.accessibility();
        }
        match action {
            "fix" => {
                let f = *self.findings.get(row).context("missing finding")?;
                selected = Some(self.deck.repair(f, value)?);
                self.findings = self.deck.accessibility();
            }
            "earlier" | "later" => {
                let id = selected.context("missing selection")?;
                self.deck.stack_elements(
                    self.index,
                    &[id],
                    if action == "earlier" {
                        Stack::Backward
                    } else {
                        Stack::Forward
                    },
                )?;
            }
            "undo" | "redo" => {
                self.action(
                    if action == "undo" {
                        Command::Undo
                    } else {
                        Command::Redo
                    },
                    rtl,
                    false,
                )?;
                if !order {
                    self.findings = self.deck.accessibility();
                }
            }
            _ => {}
        }
        let mut fix = "";
        let mut input = false;
        let count = if order {
            self.current().elements.len()
        } else {
            self.findings.len()
        };
        if order && action != "select" {
            row = self
                .current()
                .elements
                .iter()
                .position(|el| Some(el.id) == selected)
                .unwrap_or(0);
        }
        row = row.min(count.saturating_sub(1));
        if order {
            if let Some(el) = self.current().elements.get(row) {
                self.choose(vec![el.id]);
            }
        } else if let Some(&f) = self.findings.get(row) {
            self.select_slide(f.index);
            self.choose(f.object.into_iter().collect());
            fix = words(f.problem, rtl).1;
            input = matches!(f.problem, Problem::Title | Problem::Description);
        } else if action == "fix" {
            self.choose(selected.into_iter().collect());
        }
        let slide = if rtl { "شريحة" } else { "Slide" };
        let start = row / 5 * 5;
        let rows: Vec<SharedString> = (start..count.min(start + 5))
            .map(|n| {
                if order {
                    format!(
                        "{} · {slide} {} · \u{2068}{}\u{2069}",
                        n + 1,
                        self.index + 1,
                        label(&self.current().elements[n], rtl)
                    )
                    .into()
                } else {
                    let f = self.findings[n];
                    let object = f
                        .object
                        .and_then(|id| {
                            self.deck.slides()[f.index]
                                .elements
                                .iter()
                                .enumerate()
                                .find(|(_, e)| e.id == id)
                        })
                        .map(|(pos, e)| format!(" · {} \u{2068}{}\u{2069}", pos + 1, label(e, rtl)))
                        .unwrap_or_default();
                    format!(
                        "{slide} {} · {}{object}",
                        f.index + 1,
                        words(f.problem, rtl).0
                    )
                    .into()
                }
            })
            .collect();
        let status: SharedString = if count == 0 {
            match (order, rtl) {
                (true, true) => "لا توجد عناصر",
                (true, false) => "No objects",
                (false, true) => "لم نعثر على مشكلات",
                (false, false) => "No issues found",
            }
            .into()
        } else {
            format!("{} / {}   {}", row + 1, count, rows[row - start]).into()
        };
        let feedback = match (action, rtl) {
            ("fix", false) => "Applied. ",
            ("fix", true) => "تم التطبيق. ",
            ("undo", false) => "Undone. ",
            ("undo", true) => "تم التراجع. ",
            ("redo", false) => "Redone. ",
            ("redo", true) => "تمت الإعادة. ",
            _ => "",
        };
        ui.set_review_status(format!("{feedback}{status}").into());
        ui.set_review_rows(slint::ModelRc::new(slint::VecModel::from(rows)));
        ui.set_review_start(start as i32);
        ui.set_review_row(row as i32);
        ui.set_review_count(count as i32);
        ui.set_review_fix(fix.into());
        ui.set_review_input(input);
        Ok(())
    }
}
