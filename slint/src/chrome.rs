// SPDX-License-Identifier: MPL-2.0
//! Window behavior behind the frameless Maktab title bar (move, resize,
//! maximize, close) and the suite switcher.
use slint::winit_030::{WinitWindowAccessor, winit::window::ResizeDirection};
use slint::{
    ComponentHandle, LogicalPosition, Timer,
    platform::{PointerEventButton, WindowEvent},
};
use std::{path::PathBuf, time::Duration};

/// Suite apps in switcher order: (window title, executable stem).
pub const SUITE: [(&str, &str); 7] = [
    ("Maktab", "maktab"),
    ("Nosos", "nosos"),
    ("Jadawel", "jadawel"),
    ("Shara2e7", "shara2e7"),
    ("Wathaeq", "wathaeq"),
    ("Rosoom", "rosoom"),
    ("Bareed", "bareed"),
];
/// This app's row in [`SUITE`].
pub const CURRENT: usize = 3;
const WEBSITE: &str = "https://maktab.hamzalabs.dev";

/// Run one title-bar action: `drag`, `minimize`, `maximize`, `close` or
/// `resize0`..`resize7` (N, S, W, E, NW, NE, SW, SE).
pub fn act<C: ComponentHandle + 'static>(ui: &C, action: &str) {
    let window = ui.window();
    match action {
        "minimize" => window.set_minimized(true),
        "maximize" => window.set_maximized(!window.is_maximized()),
        "close" => {
            // Leave the pointer handler first; the close guard may open a dialog.
            let weak = ui.as_weak();
            Timer::single_shot(Duration::ZERO, move || {
                if let Some(ui) = weak.upgrade() {
                    ui.window().dispatch_event(WindowEvent::CloseRequested);
                }
            });
        }
        _ => {
            let edge = action
                .strip_prefix("resize")
                .and_then(|n| n.parse::<usize>().ok());
            use ResizeDirection::*;
            let started = window.with_winit_window(|w| match edge {
                None if action == "drag" => w.drag_window().is_ok(),
                Some(i) => [
                    North, South, West, East, NorthWest, NorthEast, SouthWest, SouthEast,
                ]
                .get(i)
                .is_some_and(|&d| w.drag_resize_window(d).is_ok()),
                None => false,
            });
            if started == Some(true) {
                // The OS move/size loop consumes the button release. End the
                // press here, or the title bar keeps the pointer grab.
                let weak = ui.as_weak();
                Timer::single_shot(Duration::ZERO, move || {
                    if let Some(ui) = weak.upgrade() {
                        ui.window().dispatch_event(WindowEvent::PointerReleased {
                            position: LogicalPosition::new(-1., -1.),
                            button: PointerEventButton::Left,
                        });
                    }
                });
            }
        }
    }
}

fn executable(stem: &str) -> String {
    format!("{stem}{}", std::env::consts::EXE_SUFFIX)
}

/// Where a sibling app may be: next to this executable, then the per-user
/// install folder the suite installers use.
fn candidates(title: &str, stem: &str) -> Vec<PathBuf> {
    let exe = executable(stem);
    let mut paths = vec![];
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
    {
        paths.push(dir.join(&exe));
    }
    if cfg!(windows)
        && let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    {
        let programs = local.join("Programs").join(title);
        paths.push(programs.join("current").join(&exe));
        paths.push(programs.join(&exe));
    }
    paths
}

fn locate(index: usize) -> Option<PathBuf> {
    let (title, stem) = SUITE.get(index)?;
    candidates(title, stem).into_iter().find(|p| p.is_file())
}

/// Which suite apps are on this device, in switcher order. This app always is.
pub fn installed() -> Vec<bool> {
    (0..SUITE.len())
        .map(|i| i == CURRENT || locate(i).is_some())
        .collect()
}

/// Start a sibling app, or open the suite website when it is not installed.
pub fn launch(index: usize) {
    if index == CURRENT {
        return;
    }
    if let Some(path) = locate(index) {
        let _ = std::process::Command::new(path).spawn();
        return;
    }
    let opener = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(opener).arg(WEBSITE).spawn();
}

/// Wire a window's Maktab title bar: window actions, suite switcher and
/// command field. Every window has its own generated `PaletteItem` type.
macro_rules! install {
    ($ui:expr, $item:ty) => {{
        use slint::{ComponentHandle, Model, ModelRc, VecModel};
        let ui = $ui;
        ui.set_installed(ModelRc::new(VecModel::from($crate::chrome::installed())));
        let weak = ui.as_weak();
        ui.on_chrome(move |action| {
            if let Some(ui) = weak.upgrade() {
                $crate::chrome::act(&ui, &action);
            }
        });
        ui.on_launch(|index| $crate::chrome::launch(index as usize));
        let weak = ui.as_weak();
        ui.on_geometry_changed(move || {
            if let Some(ui) = weak.upgrade() {
                ui.set_is_maximized(ui.window().is_maximized());
            }
        });
        ui.on_filter_commands(|items, query| {
            let found: Vec<$item> = items
                .iter()
                .filter(|c| $crate::chrome::matches(&query, &[&c.ar, &c.en, &c.keys]))
                .collect();
            ModelRc::new(VecModel::from(found))
        });
    }};
}
pub(crate) use install;

/// Case-insensitive match of a command-field query against an entry's texts.
pub fn matches(query: &str, texts: &[&str]) -> bool {
    let query = query.trim().to_lowercase();
    query.is_empty() || texts.iter().any(|t| t.to_lowercase().contains(&query))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_query_matches_either_language_and_shortcut() {
        assert!(matches("", &["حفظ", "Save"]));
        assert!(matches("  save ", &["حفظ", "Save as .pptx"]));
        assert!(matches("حفظ", &["حفظ باسم", "Save"]));
        assert!(matches("ctrl+s", &["", "", "Ctrl+S"]));
        assert!(!matches("table", &["حفظ", "Save"]));
    }

    #[test]
    fn suite_lists_seven_apps_and_this_one_is_installed() {
        let found = installed();
        assert_eq!(found.len(), 7);
        assert!(found[CURRENT]);
        assert_eq!(SUITE[CURRENT].1, "shara2e7");
        for (title, stem) in SUITE {
            let paths = candidates(title, stem);
            assert!(!paths.is_empty());
            assert!(paths.iter().all(|p| p.ends_with(executable(stem))));
        }
    }
}
