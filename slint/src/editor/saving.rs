// SPDX-License-Identifier: MPL-2.0
//! Saving over the open file, and the offer after an interrupted save.
use super::*;
use crate::store::Stop;
use shara2e7_core::write::{with_original_slides, write_pptx_bytes};

impl State {
    /// Whether Ctrl+S writes to the file as it was opened. Other formats, and
    /// a file without its bytes, ask for a new name.
    pub fn replaceable(&self) -> bool {
        self.document.input().is_some()
            && self
                .source
                .as_ref()
                .and_then(|path| path.extension())
                .is_some_and(|e| e.eq_ignore_ascii_case("pptx"))
    }

    /// The file to write, and whether it is the opened one with only the
    /// edited places changed.
    pub fn packed(&self) -> Result<(Vec<u8>, bool)> {
        let kept = self
            .document
            .input()
            .and_then(|input| with_original_slides(input, &self.baseline, &self.deck));
        Ok(match kept {
            Some(bytes) => (bytes, true),
            None => (write_pptx_bytes(&self.deck)?, false),
        })
    }

    pub fn reads_back(&self, bytes: &[u8]) -> bool {
        shara2e7_core::open(bytes).is_ok_and(|deck| deck.len() == self.deck.slide_count())
    }

    /// The opened file stays the base of the next save.
    pub fn update_source(&mut self) {
        self.document.keep_source();
        self.baseline = self.deck.slides().to_vec();
    }

    pub fn recovery_offer(&self, rtl: bool) -> Option<String> {
        self.recovered.as_ref().map(|found| found.message(rtl))
    }

    /// What the file loses when it is written again from the slides. It
    /// compares the slides as they were opened, so an edit is no loss.
    fn lost(&self, flattened: bool, rtl: bool) -> String {
        let Some(input) = self.document.input() else {
            return String::new();
        };
        let rebuilt = write_pptx_bytes(&self.deck.with_slides(self.baseline.clone())).ok();
        let mut text = maktab_kit::ooxml::Loss::inspect(input, rebuilt.as_deref()).warning(rtl);
        if flattened {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(if rtl {
                "فُتحت بعض الشرائح كصور، وسيحفظها الملف صورًا لا يمكن تعديل عناصرها."
            } else {
                "Some slides opened as pictures. The file will keep them as pictures, without their editable contents."
            });
        }
        text
    }
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState, install_dir: Option<PathBuf>) {
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_save_current(move |confirmed| {
        let Some(ui) = weak.upgrade() else { return };
        if ui.get_update_installing() || ui.get_read_only() || !ui.invoke_flush() {
            return;
        }
        let mut s = shared.borrow_mut();
        let Some(path) = s.source.clone() else { return };
        let rtl = ui.get_ui_rtl();
        if install_dir
            .as_deref()
            .is_some_and(|dir| crate::update::is_inside_install_dir(&path, dir))
        {
            ui.set_error(inside_install_dir(rtl).into());
            return;
        }
        let Ok((bytes, kept)) = s.packed() else {
            ui.set_error(crate::store::failure(rtl).into());
            return;
        };
        let loss = if kept {
            String::new()
        } else {
            s.lost(s.deck.import_flattened() || ui.get_flattened(), rtl)
        };
        let count = s.deck.slide_count();
        let result = s
            .document
            .save(&path, bytes, &loss, rtl, confirmed, |data| {
                shara2e7_core::open(data).is_ok_and(|deck| deck.len() == count)
            });
        match result {
            Ok(()) => {
                if kept {
                    s.update_source();
                } else {
                    ui.set_flattened(false);
                }
                s.deck.mark_clean();
                ui.set_dirty(false);
            }
            Err(Stop::Copy(message)) => {
                ui.set_copy_only(true);
                ui.set_save_warning(message.into());
            }
            Err(Stop::Ask(message)) => ui.set_save_warning(message.into()),
            Err(Stop::Failed) => {
                ui.set_error(crate::store::failure(rtl).into());
                return;
            }
        }
        ui.set_error(Default::default());
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_answer_recovered(move |open| {
        let Some(ui) = weak.upgrade() else { return };
        let Some(found) = shared.borrow_mut().recovered.take() else {
            return;
        };
        let done = if open {
            ui.invoke_open_file(found.path().to_string_lossy().as_ref().into())
        } else {
            found.discard()
        };
        if !done {
            ui.set_error(recovered_failed(open, ui.get_ui_rtl()).into());
        }
    });
}

pub(super) fn offer(ui: &EditorWindow, message: Option<String>) {
    if let Some(message) = message {
        ui.invoke_offer_recovered(message.into());
    }
}

pub(super) fn inside_install_dir(rtl: bool) -> &'static str {
    if rtl {
        "لا يمكن الحفظ داخل مجلد تثبيت التطبيق لأنه يُستبدل عند التحديث. اختر مجلدًا آخر مثل المستندات."
    } else {
        "Cannot save inside the application installation folder because updates replace it. Choose another folder such as Documents."
    }
}

fn recovered_failed(opening: bool, rtl: bool) -> &'static str {
    match (opening, rtl) {
        (true, false) => "Could not open the other version. It is still beside the file.",
        (true, true) => "تعذّر فتح النسخة الأخرى. ما زالت بجوار الملف.",
        (false, false) => "Could not delete the other version. It is still beside the file.",
        (false, true) => "تعذّر حذف النسخة الأخرى. ما زالت بجوار الملف.",
    }
}
