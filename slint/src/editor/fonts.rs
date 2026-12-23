// SPDX-License-Identifier: MPL-2.0
//! The line that names the fonts a presentation asks for and this computer
//! does not have.
use super::*;
use slint::{Model, ModelRc, VecModel};

/// Longer lists end with a number.
const SHOWN: usize = 3;

pub(super) fn install(ui: &EditorWindow) {
    let weak = ui.as_weak();
    shara2e7_core::when_fonts_are_read(move || {
        let _ = weak.upgrade_in_event_loop(|ui| ui.invoke_fonts_read());
    });
    ui.on_fonts_note(|names, rtl| {
        let names: Vec<_> = names.iter().map(String::from).collect();
        note(&names, rtl).into()
    });
}

/// Name the missing fonts of a presentation that just became editable.
pub(super) fn look(ui: &EditorWindow, deck: &DeckSession) {
    let names: Vec<SharedString> = deck.missing_fonts().into_iter().map(Into::into).collect();
    ui.set_missing_fonts(ModelRc::new(VecModel::from(names)));
}

fn note(names: &[String], rtl: bool) -> String {
    let more = names.len().saturating_sub(SHOWN);
    // A Latin name keeps its direction between Arabic words.
    let mut list = names[..names.len().min(SHOWN)]
        .iter()
        .map(|name| format!("\u{2068}{name}\u{2069}"))
        .collect::<Vec<_>>()
        .join(if rtl { "، " } else { ", " });
    if more > 0 {
        list.push_str(&if rtl {
            format!(" وغيرها ({more})")
        } else {
            format!(" and {more} more")
        });
    }
    if rtl {
        format!(
            "خطوط غير موجودة على هذا الجهاز: {list}. تظهر مكانها خطوط قريبة منها، وتبقى أسماؤها في الملف."
        )
    } else {
        format!(
            "Fonts not on this computer: {list}. Similar ones are shown, and the file keeps the names."
        )
    }
}

#[test]
fn the_note_stays_short() {
    let names = ["Georgia", "Sakkal Majalla", "Segoe UI", "Tahoma", "Verdana"].map(String::from);
    let plain = |text: String| text.replace(['\u{2068}', '\u{2069}'], "");
    assert_eq!(
        plain(note(&names, false)),
        "Fonts not on this computer: Georgia, Sakkal Majalla, Segoe UI and 2 more. \
         Similar ones are shown, and the file keeps the names."
    );
    assert!(plain(note(&names[..2], true)).contains("Georgia، Sakkal Majalla."));
}
