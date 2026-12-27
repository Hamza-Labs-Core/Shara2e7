// SPDX-License-Identifier: MPL-2.0
//! Preview a draft separately so Cancel never touches the deck's redo stack.
use super::*;
use shara2e7_core::chart::{Chart, Kind};
use slint::{Model, ModelRc, VecModel};

const KINDS: [Kind; 7] = [
    Kind::Column,
    Kind::Bar,
    Kind::Line,
    Kind::Pie,
    Kind::Doughnut,
    Kind::Area,
    Kind::Scatter,
];
struct Draft {
    target: Option<(usize, u64)>,
    data: Chart,
    rows: Vec<Rc<VecModel<SharedString>>>,
}
impl Draft {
    fn load(ui: &EditorWindow, state: &State, new: bool) -> Option<Self> {
        let ar = ui.get_ui_rtl();
        let (target, data) = if new {
            (None, Chart::starter(ar))
        } else {
            let el = state.element().ok()?;
            let ElementKind::Chart(c) = &el.kind else {
                return None;
            };
            (Some((state.index, el.id)), c.clone())
        };
        ui.set_chart_title(data.title.as_str().into());
        ui.set_chart_type(KINDS.iter().position(|k| *k == data.kind)? as i32);
        ui.set_chart_legend(data.legend);
        ui.set_chart_rtl(data.rtl);
        ui.set_chart_stacked(data.stacked);
        ui.set_chart_labels(data.labels);
        let mut rows = vec![];
        for i in 0..=data.categories.len() {
            let name = if i == 0 {
                if ar { "الفئة" } else { "Category" }
            } else {
                &data.categories[i - 1]
            };
            let mut row = vec![SharedString::from(name)];
            for s in &data.series {
                row.push(if i == 0 {
                    s.name.as_str().into()
                } else {
                    s.values[i - 1].to_string().into()
                })
            }
            rows.push(Rc::new(VecModel::from(row)));
        }
        ui.set_chart_rows(ModelRc::new(VecModel::from(
            rows.iter()
                .cloned()
                .map(ModelRc::from)
                .collect::<Vec<ModelRc<SharedString>>>(),
        )));
        let mut draft = Self { target, data, rows };
        draft.refresh(ui);
        Some(draft)
    }

    fn refresh(&mut self, ui: &EditorWindow) {
        let c = &mut self.data;
        let ar = ui.get_ui_rtl();
        c.title = ui.get_chart_title().to_string();
        c.kind = KINDS
            .get(ui.get_chart_type() as usize)
            .copied()
            .unwrap_or(Kind::Column);
        c.legend = ui.get_chart_legend();
        c.rtl = ui.get_chart_rtl();
        c.labels = ui.get_chart_labels();
        c.stacked = ui.get_chart_stacked()
            && matches!(c.kind, Kind::Column | Kind::Bar | Kind::Line | Kind::Area);
        c.percent &= c.stacked;
        for (i, row) in self.rows.iter().enumerate() {
            if i > 0 {
                c.categories[i - 1] = row.row_data(0).unwrap_or_default().to_string()
            }
            for (j, s) in c.series.iter_mut().enumerate() {
                let value = row.row_data(j + 1).unwrap_or_default();
                if i == 0 {
                    s.name = value.to_string()
                } else {
                    s.values[i - 1] = value
                        .trim()
                        .chars()
                        .map(|c| match c {
                            '٠'..='٩' => char::from(b'0' + (c as u32 - 0x660) as u8),
                            '٫' => '.',
                            '−' => '-',
                            _ => c,
                        })
                        .collect::<String>()
                        .parse()
                        .unwrap_or(f64::NAN)
                }
            }
        }
        match c.preview().and_then(|slide| image(&slide, 400)) {
            Ok(preview) => {
                ui.set_chart_preview(preview);
                ui.set_chart_valid(true);
                ui.set_chart_status(c.summary(ar).into())
            }
            Err(_) => {
                ui.set_chart_valid(false);
                ui.set_chart_status(
                    if ar {
                        "تحقق من الأرقام. يتطلب المخطط المبعثر فئات رقمية."
                    } else {
                        "Check numeric values. Scatter needs numeric categories."
                    }
                    .into(),
                )
            }
        }
    }
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let current = Rc::new(RefCell::new(None));
    let draft = current.clone();
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_load_chart(move |new| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        if ui.get_read_only() || ui.get_update_installing() {
            return false;
        }
        *draft.borrow_mut() = Draft::load(&ui, &shared.borrow(), new);
        let opened = draft.borrow().is_some();
        if !opened {
            ui.set_error(
                if ui.get_ui_rtl() {
                    "اختر مخططًا أولًا"
                } else {
                    "Select a chart first"
                }
                .into(),
            )
        }
        opened
    });
    let draft = current.clone();
    let weak = ui.as_weak();
    ui.on_chart_change(move |row, col, text| {
        let Some(ui) = weak.upgrade() else { return };
        let mut stored = draft.borrow_mut();
        if let Some(d) = stored.as_mut() {
            if let Some(r) = d.rows.get(row as usize)
                && (col as usize) < r.row_count()
            {
                r.set_row_data(col as usize, text)
            }
            d.refresh(&ui);
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_apply_chart(move || {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        if ui.get_read_only() || ui.get_update_installing() || !ui.get_chart_open() {
            return false;
        }
        let mut stored = current.borrow_mut();
        let Some(d) = stored.as_mut() else {
            return false;
        };
        d.refresh(&ui);
        if !ui.get_chart_valid() {
            return false;
        }
        let ok = update(&ui, &shared, true, |s| {
            if let Some((index, id)) = d.target {
                ensure!(
                    s.index == index && s.element()?.id == id,
                    "selection changed"
                );
                s.deck.set_chart(index, id, d.data.clone())
            } else {
                s.place_new(
                    s.deck.width() * 0.6,
                    s.deck.height() * 0.6,
                    ElementKind::Chart(d.data.clone()),
                )
            }
        });
        if !ok {
            ui.set_chart_status(ui.get_error())
        }
        ok
    });
}
