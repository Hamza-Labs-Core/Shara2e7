// SPDX-License-Identifier: MPL-2.0
//! Wiring of the Maktab-Kit title bar in the editor and viewer windows. The
//! behaviour itself (move, resize, maximize, close, suite switcher, command
//! filter, Snap Layouts) lives in the kit; this only connects the callbacks.
use crate::{EditorWindow, UpdatePhase, ViewerWindow};
use maktab_kit::App;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, SharedString, Timer};
use std::time::Duration;

/// This app in the Maktab suite.
pub const APP: App = App::Shara2e7;

/// Put keyboard focus on the editor's update banner's first actionable button
/// without stealing presentation Tab navigation.
pub fn focus_update_banner_editor(ui: &EditorWindow) {
    if ui.get_update_phase() == UpdatePhase::Idle {
        return;
    }
    ui.invoke_enter_update_banner();
    let weak = ui.as_weak();
    Timer::single_shot(Duration::ZERO, move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_update_banner_entry_has_focus() {
            let tab: SharedString = Key::Tab.into();
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: tab.clone() });
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text: tab });
        }
    });
}

/// Put keyboard focus on the viewer's update banner's first actionable button
/// without stealing slide navigation.
pub fn focus_update_banner_viewer(ui: &ViewerWindow) {
    if ui.get_update_phase() == UpdatePhase::Idle {
        return;
    }
    ui.invoke_enter_update_banner();
    let weak = ui.as_weak();
    Timer::single_shot(Duration::ZERO, move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        if ui.get_update_banner_entry_has_focus() {
            let tab: SharedString = Key::Tab.into();
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: tab.clone() });
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text: tab });
        }
    });
}

/// Wire a window's title bar to the kit. Both windows declare the same
/// chrome properties and callbacks, so one macro serves them.
macro_rules! install {
    ($ui:expr) => {{
        use maktab_kit::{commands, snap, suite, window};
        use slint::ComponentHandle;
        let ui = $ui;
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
        ui.on_filter_commands(|items, query| {
            commands::filter(&items, &query, |c: &$crate::PaletteItem| {
                [c.ar.clone(), c.en.clone(), c.keys.clone()]
            })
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
