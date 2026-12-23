// SPDX-License-Identifier: MPL-2.0
//! Wiring of the Maktab-Kit title bar in the editor window. The
//! behaviour itself (move, resize, maximize, close, suite switcher, command
//! filter, Snap Layouts) lives in the kit; this only connects the callbacks.
use crate::{EditorWindow, UpdatePhase};
use maktab_kit::App;

/// This app in the Maktab suite.
pub const APP: App = App::Shara2e7;

/// Put keyboard focus directly on the editor's update banner's primary
/// actionable button without synthetic Tab events (immune to held modifiers).
pub fn focus_update_banner_editor(ui: &EditorWindow) {
    if ui.get_update_phase() == UpdatePhase::Idle || ui.get_update_installing() {
        return;
    }
    ui.invoke_enter_update_banner();
}

/// Wire the window's title bar to the kit.
macro_rules! install {
    ($ui:expr) => {{
        use maktab_kit::{commands, snap, suite, window};
        use slint::ComponentHandle;
        let ui = $ui;
        ui.global::<$crate::Tokens>().set_document_chrome(true);
        ui.global::<$crate::Tokens>()
            .set_accent($crate::chrome::APP.accent());
        // The app opens in the light appearance, as before the kit.
        ui.global::<$crate::Tokens>().set_dark(false);
        ui.set_installed(suite::installed_model($crate::chrome::APP));
        let weak = ui.as_weak();
        ui.on_chrome(move |action| {
            if let Some(ui) = weak.upgrade() {
                window::act(&ui, &action);
            }
        });
        ui.on_launch(|index| suite::launch($crate::chrome::APP, index));
        let weak = ui.as_weak();
        ui.on_filter_commands(move |items, query| {
            use slint::Model;
            let found = commands::filter(&items, &query, |c: &$crate::PaletteItem| {
                [c.ar.clone(), c.en.clone(), c.keys.clone()]
            });
            // The page is only ever dark in the dark appearance.
            if weak.upgrade().is_some_and(|ui| ui.get_dark()) {
                return found;
            }
            let rest: Vec<_> = found
                .iter()
                .filter(|c| c.id != $crate::dark::COMMAND)
                .collect();
            std::rc::Rc::new(slint::VecModel::from(rest)).into()
        });
        snap::install(
            ui,
            snap::Hooks {
                rect: |ui| snap::ButtonRect {
                    x: ui.get_maximize_x(),
                    y: ui.get_maximize_y(),
                    width: ui.get_maximize_width(),
                    height: ui.get_maximize_height(),
                },
                state: |ui, hovered, pressed| {
                    ui.set_maximize_hovered(hovered);
                    ui.set_maximize_pressed(pressed);
                },
                toggle: |ui| ui.invoke_chrome("maximize".into()),
                // Dialogs open below the title bar; none covers its buttons.
                covered: |_| false,
            },
        );
    }};
}
pub(crate) use install;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_app_is_shara2e7_in_the_suite() {
        assert_eq!(APP.index(), 3);
        assert_eq!(APP.stem(), "shara2e7");
        let found = maktab_kit::suite::installed(APP);
        assert_eq!(found.len(), 7);
        assert!(found[APP.index() as usize]);
    }
}
