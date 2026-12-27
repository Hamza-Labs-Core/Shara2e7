// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::MasterFields;
use shara2e7_core::edit::{DesignEdit, DesignObject, MasterDesign};

const KINDS: [&str; 14] = [
    "title",
    "body",
    "obj",
    "subTitle",
    "pic",
    "two",
    "comparison",
    "ftr",
    "dt",
    "sldNum",
    "rect",
    "ellipse",
    "roundRect",
    "triangle",
];

fn display(ui: &EditorWindow, designs: &[MasterDesign], index: usize, item: usize) -> Result<()> {
    let rtl = ui.get_ui_rtl();
    let design = designs.get(index).context("missing design")?;
    let labels = designs.iter().enumerate().map(|(i, d)| {
        let role = match (rtl, d.master) {
            (true, true) => "رئيسية",
            (true, false) => "تخطيط",
            (false, true) => "Master",
            (false, false) => "Layout",
        };
        SharedString::from(format!("{} · {role}  {}", i + 1, d.name))
    });
    let mut items = vec![SharedString::from(if rtl {
        "عنصر جديد"
    } else {
        "New object"
    })];
    items.extend(
        design
            .objects
            .iter()
            .map(|o| SharedString::from(format!("{} · {} ({})", o.id, o.name, o.kind))),
    );
    let obj = item.checked_sub(1).and_then(|i| design.objects.get(i));
    let [x, y, w, h] = obj.map_or([64., 64., 480., 120.], |o| o.bounds);
    let color = obj.map_or("", |o| o.color.as_str());
    ui.set_designs(slint::ModelRc::new(slint::VecModel::from_iter(labels)));
    ui.set_design_items(slint::ModelRc::new(slint::VecModel::from(items)));
    ui.set_design_fields(MasterFields {
        design: index as i32,
        item: item as i32,
        master: design.master,
        label: design.name.as_str().into(),
        object_name: obj.map_or("", |o| o.name.as_str()).into(),
        x_pos: x.to_string().into(),
        y_pos: y.to_string().into(),
        box_w: w.to_string().into(),
        box_h: h.to_string().into(),
        hex: if color.is_empty() { "2563EB" } else { color }.into(),
        points: obj.map_or(24, |o| o.points).to_string().into(),
        rtl: obj.map_or(rtl, |o| o.rtl),
        logo: Default::default(),
    });
    Ok(())
}

fn action(s: &mut State, ui: &EditorWindow, cmd: &str, arg: usize) -> Result<()> {
    let fields = ui.get_design_fields();
    let index = fields.design as usize;
    let item = fields.item as usize;
    let designs = s.deck.designs()?;
    match cmd {
        "open" | "select" => return display(ui, &designs, arg, 0),
        "item" => return display(ui, &designs, index, arg),
        "undo" | "redo" => {
            if cmd == "undo" {
                s.deck.undo();
            } else {
                s.deck.redo();
            }
            s.select_slide(s.index);
            let all = s.deck.designs()?;
            return display(ui, &all, index.min(all.len().saturating_sub(1)), 0);
        }
        _ => {}
    }
    let d = designs.get(index).context("missing design")?;
    let selected = || {
        item.checked_sub(1)
            .and_then(|i| d.objects.get(i))
            .context("select an object")
    };
    let object = || -> Result<DesignObject> {
        let kind = if cmd == "update" {
            &selected()?.kind
        } else {
            KINDS.get(arg).copied().context("unknown type")?
        };
        Ok(DesignObject {
            id: if cmd == "update" { selected()?.id } else { 0 },
            kind: kind.into(),
            name: if fields.object_name.is_empty() {
                kind.to_owned()
            } else {
                fields.object_name.to_string()
            },
            bounds: [
                fields.x_pos.trim().parse()?,
                fields.y_pos.trim().parse()?,
                fields.box_w.trim().parse()?,
                fields.box_h.trim().parse()?,
            ],
            color: fields.hex.to_string(),
            points: fields.points.trim().parse()?,
            rtl: fields.rtl,
        })
    };
    let label = fields.label.trim();
    let name = |fallback: &str| {
        if label.is_empty() || label == d.name {
            fallback.to_owned()
        } else {
            label.to_owned()
        }
    };
    let rtl = ui.get_ui_rtl();
    let edit = match cmd {
        "master" => DesignEdit::AddMaster(name(if rtl { "رئيسية" } else { "Master" })),
        "layout" => DesignEdit::AddLayout(name(if rtl { "تخطيط" } else { "Layout" })),
        "rename" => {
            ensure!(!label.is_empty(), "empty name");
            DesignEdit::Rename(label.into())
        }
        "copy" => DesignEdit::Duplicate(name(&format!(
            "{} {}",
            d.name,
            if rtl { "نسخة" } else { "Copy" }
        ))),
        "mirror" => DesignEdit::Mirror(name(&format!("{} RTL", d.name))),
        "delete" => DesignEdit::Delete,
        "apply" => DesignEdit::Apply(s.index),
        "put" | "update" => DesignEdit::Put(object()?),
        "logo" => DesignEdit::Logo(object()?, pictures::read(Path::new(fields.logo.trim()))?),
        "remove" => DesignEdit::Remove(selected()?.id),
        "background" => DesignEdit::Background(fields.hex.to_string()),
        _ => bail!("unknown design command"),
    };
    let path = s.deck.edit_design(&d.path, edit)?;
    s.select_slide(s.index);
    let all = s.deck.designs()?;
    let at = all
        .iter()
        .position(|d| d.path == path)
        .context("missing design")?;
    let next = match cmd {
        "update" => item,
        "put" | "logo" => all[at].objects.len(),
        _ => 0,
    };
    display(ui, &all, at, next)
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_design_action(move |cmd, arg| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_read_only()
            || ui.get_update_installing()
            || ui.get_presenting()
            || arg < 0
            || !ui.invoke_flush()
        {
            return;
        }
        let view = matches!(cmd.as_str(), "open" | "select" | "item");
        let ok = update(&ui, &shared, !view, |s| {
            action(s, &ui, cmd.as_str(), arg as usize)
        });
        let rtl = ui.get_ui_rtl();
        let message = match (ok, view, rtl) {
            (false, _, true) => "تحقق من القيم. لا يمكن حذف تصميم مستخدم أو أخير.",
            (false, _, false) => "Check the values. An in-use or last design cannot be deleted.",
            (true, true, true) => "تم تحديد التصميم",
            (true, true, false) => "Design selected",
            (true, false, true) => "تم تحديث التصميم والشرائح",
            (true, false, false) => "Design and slides updated",
        };
        ui.set_design_status(format!("{message} · {}", ui.get_design_fields().label).into());
    });
}
