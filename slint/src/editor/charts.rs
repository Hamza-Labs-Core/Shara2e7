// SPDX-License-Identifier: MPL-2.0
//! Preview a draft separately so Cancel never touches the deck's redo stack.
use super::*;
use crate::ChartSeries;
use shara2e7_core::chart::{Chart, Kind};
use slint::{Model, ModelRc, VecModel};

/// Where the chart goes when it is applied.
#[derive(Clone, Copy)]
enum Target {
    New,
    /// On this slide, in place of this one.
    Slide(usize, u64),
    /// On the open master or layout, in place of this one if there is one.
    Design(Option<u64>),
}
struct Draft {
    target: Target,
    data: Chart,
    rows: Vec<Rc<VecModel<SharedString>>>,
    series: Rc<VecModel<ChartSeries>>,
    totals: Rc<VecModel<bool>>,
}

/// Bring a list on screen up to date without building its rows again.
pub(super) fn renew<T: Clone + PartialEq + 'static>(model: &VecModel<T>, now: Vec<T>) {
    if model.row_count() != now.len() {
        model.set_vec(now);
        return;
    }
    for (i, value) in now.into_iter().enumerate() {
        if model.row_data(i).as_ref() != Some(&value) {
            model.set_row_data(i, value);
        }
    }
}
impl Draft {
    fn load(ui: &EditorWindow, state: &State, new: bool) -> Option<Self> {
        let ar = ui.get_ui_rtl();
        let design = state.design_sheet.as_ref();
        let (target, data) = if new {
            let target = design.map_or(Target::New, |_| Target::Design(None));
            (target, Chart::starter(ar))
        } else {
            let el = match design {
                Some(sheet) => sheet.element()?,
                None => state.element().ok()?,
            };
            let ElementKind::Chart(c) = &el.kind else {
                return None;
            };
            let target = match design {
                Some(_) => Target::Design(Some(el.id)),
                None => Target::Slide(state.index, el.id),
            };
            (target, c.clone())
        };
        ui.set_chart_title(data.title.as_str().into());
        ui.set_chart_type(Kind::ALL.iter().position(|k| *k == data.kind)? as i32);
        ui.set_chart_legend(data.legend);
        ui.set_chart_rtl(data.rtl);
        ui.set_chart_stacked(data.stacked);
        ui.set_chart_labels(data.labels);
        ui.set_chart_connectors(data.connectors);
        ui.set_chart_second_title(data.second_axis.as_str().into());
        let mut draft = Self {
            target,
            data,
            rows: vec![],
            series: Rc::default(),
            totals: Rc::default(),
        };
        ui.set_chart_series(ModelRc::from(draft.series.clone()));
        ui.set_chart_totals(ModelRc::from(draft.totals.clone()));
        draft.lay_out(ui);
        draft.refresh(ui);
        Some(draft)
    }

    /// Build the table again: it has other rows or columns than before.
    fn lay_out(&mut self, ui: &EditorWindow) {
        let ar = ui.get_ui_rtl();
        let data = &self.data;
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
                    // What is still being typed is no number yet.
                    let value = Some(s.values[i - 1]).filter(|v| v.is_finite());
                    value.map(|v| v.to_string()).unwrap_or_default().into()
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
        self.rows = rows;
    }

    /// One of the choices for a series or a row, or a new or removed one.
    fn set(&mut self, ui: &EditorWindow, what: &str, at: usize, value: i32) -> Result<()> {
        let c = &mut self.data;
        let ar = ui.get_ui_rtl();
        match what {
            "kind" => {
                let kind = usize::try_from(value - 1)
                    .ok()
                    .and_then(|i| Kind::COMBINED.get(i));
                c.series.get_mut(at).context("missing series")?.kind = kind.copied();
                return Ok(());
            }
            "axis" => {
                c.series.get_mut(at).context("missing series")?.secondary = value == 1;
                return Ok(());
            }
            "total" => {
                c.totals.retain(|i| *i != at);
                if value == 1 {
                    c.totals.push(at);
                    c.totals.sort_unstable();
                }
                return Ok(());
            }
            "add-series" => {
                let name = if ar { "السلسلة" } else { "Series" };
                c.add_series(format!("{name} {}", c.series.len() + 1))?;
            }
            "add-row" => c.add_category((c.categories.len() + 1).to_string())?,
            "drop-series" => c.remove_series(at)?,
            "drop-row" => c.remove_category(at)?,
            _ => bail!("unknown chart command"),
        }
        self.lay_out(ui);
        Ok(())
    }

    fn refresh(&mut self, ui: &EditorWindow) {
        let c = &mut self.data;
        let ar = ui.get_ui_rtl();
        c.title = ui.get_chart_title().to_string();
        c.kind = Kind::ALL
            .get(ui.get_chart_type() as usize)
            .copied()
            .unwrap_or(Kind::Column);
        c.legend = ui.get_chart_legend();
        c.rtl = ui.get_chart_rtl();
        c.labels = ui.get_chart_labels();
        c.stacked = ui.get_chart_stacked() && c.kind.combines();
        c.connectors = ui.get_chart_connectors();
        c.second_axis = ui.get_chart_second_title().to_string();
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
        let count = c.series.len();
        let bars = |i| c.kind_of(i) == Kind::Bar;
        // Bars lie, so beside anything that stands they have an axis of their own.
        let fixed = count < 2 || (1..count).any(|i| bars(i) != bars(0));
        let series = (0..count).map(|i| {
            let one = &c.series[i];
            let own = one.kind.filter(|_| c.kind.combines());
            ChartSeries {
                kind: own
                    .and_then(|kind| Kind::COMBINED.iter().position(|k| *k == kind))
                    .map_or(0, |i| i as i32 + 1),
                second: c.on_second(i),
                fixed,
                swatch: color(one.color),
            }
        });
        renew(&self.series, series.collect());
        let totals = (0..c.categories.len()).map(|i| c.totals.contains(&i));
        renew(&self.totals, totals.collect());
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
    let draft = current.clone();
    let weak = ui.as_weak();
    ui.on_chart_set(move |what, at, value| {
        let Some(ui) = weak.upgrade() else { return };
        let mut stored = draft.borrow_mut();
        let Some(d) = stored.as_mut() else { return };
        // Letters that are still being typed count before the table changes.
        d.refresh(&ui);
        if let Err(error) = d.set(&ui, &what, at.max(0) as usize, value) {
            tracing::info!("chart table edit refused: {error:#}");
        }
        d.refresh(&ui);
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
            let chart = d.data.clone();
            match d.target {
                Target::Slide(index, id) => {
                    ensure!(
                        s.index == index && s.element()?.id == id,
                        "selection changed"
                    );
                    s.deck.set_chart(index, id, chart)
                }
                Target::Design(id) => s.design_chart(id, chart),
                Target::New => s.place_new(
                    s.deck.width() * 0.6,
                    s.deck.height() * 0.6,
                    ElementKind::Chart(chart),
                ),
            }
        });
        if ok && matches!(d.target, Target::Design(_)) {
            design_canvas::show(&ui, &shared.borrow());
        }
        if !ok {
            ui.set_chart_status(ui.get_error())
        }
        ok
    });
}
