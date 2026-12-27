// SPDX-License-Identifier: MPL-2.0
use super::*;
use shara2e7_core::edit::Formatting;

#[derive(Default)]
pub(super) struct Painter {
    sample: Option<Formatting>,
    mode: Option<Command>,
    message: Option<(&'static str, &'static str)>,
}

impl Painter {
    pub(super) fn sync(&mut self, ui: &EditorWindow) {
        ui.set_has_format(self.sample.is_some());
        ui.set_painting(matches!(
            self.mode,
            Some(Command::FormatPainter | Command::LockPainter)
        ));
        ui.set_painter_locked(self.mode == Some(Command::LockPainter));
        if let Some((ar, en)) = self.message.take() {
            ui.set_format_status(if ui.get_ui_rtl() { ar } else { en }.into());
        }
    }
}

impl State {
    pub(super) fn paint_format(&mut self, cmd: Command) -> Result<()> {
        use Command::*;
        let message = match cmd {
            StopPainter => {
                self.painter = Painter::default();
                ("توقف نسخ التنسيق", "Format Painter off")
            }
            CopyFormatting | FormatPainter | LockPainter => {
                if cmd != LockPainter || self.painter.sample.is_none() {
                    let sample = Formatting::copy(self.element()?, self.cell, self.part.as_ref())
                        .context("select a format source")?;
                    self.painter.sample = Some(sample);
                }
                self.painter.mode = Some(cmd);
                match cmd {
                    LockPainter => (
                        "نسخ التنسيق مثبت. اضغط Esc للإيقاف",
                        "Format Painter locked. Press Esc to stop",
                    ),
                    FormatPainter => (
                        "انقر على العنصر المطلوب لتطبيق التنسيق",
                        "Click a target to apply formatting",
                    ),
                    _ => ("نُسخ التنسيق", "Formatting copied"),
                }
            }
            PasteFormatting | ClearFormatting => {
                let clear = Formatting::clear();
                let sample = if cmd == ClearFormatting {
                    &clear
                } else {
                    self.painter
                        .sample
                        .as_ref()
                        .context("copy formatting first")?
                };
                ensure!(!self.chosen.is_empty(), "select a target");
                let targets: Vec<_> = self
                    .current()
                    .elements
                    .iter()
                    .filter(|el| self.chosen.contains(&el.id))
                    .map(|el| (el.id, self.picked(el)))
                    .collect();
                let index = self.index;
                let part = self.part.as_ref();
                self.deck.together(|deck| {
                    for (id, cells) in targets {
                        deck.apply_formatting(index, id, &cells, part, sample)?;
                    }
                    Ok(())
                })?;
                self.next = None;
                if cmd == ClearFormatting {
                    ("مُسح تنسيق النص", "Text formatting cleared")
                } else if self.painter.mode == Some(LockPainter) {
                    (
                        "طُبّق التنسيق. الفرشاة مثبتة",
                        "Formatting applied. Painter locked",
                    )
                } else {
                    self.painter = Painter::default();
                    ("طُبّق التنسيق", "Formatting applied")
                }
            }
            _ => unreachable!(),
        };
        self.painter.message = Some(message);
        Ok(())
    }
}
