// SPDX-License-Identifier: MPL-2.0
//! What the system hears when it wants to end the app: at a shutdown, when the
//! user signs out, for an installer, and with Quit from the Dock.
use crate::EditorWindow;
use crate::editor::print_window::busy;
use maktab_kit::session::{self, Unsaved};

/// None of these close the window the usual way. With unsaved work it asks as
/// its close button does, and the session waits for the answer.
pub fn hear_the_end(ui: &EditorWindow) {
    session::install(
        ui,
        |ui, left| ui.invoke_keep_now(left.as_millis() as i64),
        unsaved,
        is_closing,
    );
}

/// What closing the window now would lose or cut off. `keep-now` comes right
/// before it, and has brought in what was typed and not applied.
pub fn unsaved(ui: &EditorWindow) -> Unsaved {
    // It has asked already, before it agreed to the update.
    if ui.get_update_installing() {
        return Unsaved::NOTHING;
    }
    let is_saving = ui.get_placing() || ui.get_closing();
    Unsaved::of(ui.invoke_has_unsaved(), busy(ui) || is_saving)
}

/// The question is open, for closing or for an update, or its save, with
/// everything that is asked on the way, or a print job is not done.
pub fn is_closing(ui: &EditorWindow) -> bool {
    ui.get_unsaved_open() || ui.get_closing() || ui.get_update_asking() || busy(ui)
}
