// SPDX-License-Identifier: MPL-2.0
//! The displays of the computer, and which of them shows the slides to the
//! audience. A choice is kept by the place and size of the display, never by
//! its name or serial number.
use crate::{EditorWindow, launch};
use shara2e7_core::diagnostics::Event;
use slint::winit_030::{WinitWindowAccessor, winit};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use std::{
    path::PathBuf,
    sync::{LazyLock, Mutex},
    time::Duration,
};

/// One display, as the system describes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Display {
    /// Its place in the list of the system, from 0.
    pub index: usize,
    /// Where its corner is on the desktop, in its own pixels.
    pub position: (i32, i32),
    /// How many pixels it has.
    pub size: (u32, u32),
    /// How many of its pixels make one point.
    pub scale: f64,
    pub primary: bool,
}

impl Display {
    /// Its size in points, as windows are measured.
    pub fn logical(&self) -> (u32, u32) {
        let scale = if self.scale.is_finite() && self.scale > 0. {
            self.scale
        } else {
            1.
        };
        let points = |pixels: u32| (f64::from(pixels) / scale).round() as u32;
        (points(self.size.0), points(self.size.1))
    }

    /// What the list calls it. The mark in the Arabic name keeps the width
    /// before the height.
    pub fn label(&self, rtl: bool) -> String {
        let (number, (width, height)) = (self.index + 1, self.size);
        match (rtl, self.primary) {
            (false, false) => format!("Display {number} ({width}×{height})"),
            (false, true) => format!("Display {number} ({width}×{height}) — Primary"),
            (true, false) => format!("الشاشة {number} (\u{200e}{width}×{height})"),
            (true, true) => format!("الشاشة {number} (\u{200e}{width}×{height}) — الرئيسية"),
        }
    }

    fn kept(&self) -> Kept {
        Kept {
            index: self.index,
            position: self.position,
            size: self.size,
        }
    }
}

/// A chosen display, as it is remembered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kept {
    pub index: usize,
    pub position: (i32, i32),
    pub size: (u32, u32),
}

impl Kept {
    /// The display that was chosen, if it is still there: the one at the same
    /// place, or else the one of that number with the same size.
    fn among(&self, displays: &[Display]) -> Option<usize> {
        displays
            .iter()
            .find(|d| d.position == self.position && d.size == self.size)
            .or_else(|| {
                displays
                    .iter()
                    .find(|d| d.index == self.index && d.size == self.size)
            })
            .map(|d| d.index)
    }

    fn write(&self) -> String {
        let (x, y) = self.position;
        let (width, height) = self.size;
        format!("{} {x} {y} {width} {height}\n", self.index)
    }

    fn read(text: &str) -> Option<Self> {
        let mut parts = text.split_whitespace();
        let kept = Self {
            index: parts.next()?.parse().ok()?,
            position: (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?),
            size: (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?),
        };
        parts.next().is_none().then_some(kept)
    }
}

/// Where the slides go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Placement {
    /// The display they fill. Without one they stay in a window that can be
    /// moved.
    pub display: Option<usize>,
    /// The chosen display is not connected, so another place was taken.
    pub fallback: bool,
}

/// Where the slides go with these displays, while the window of the presenter
/// is on `host`. Without a choice they go to a display other than that one.
pub fn place_audience(
    displays: &[Display],
    host: Option<usize>,
    chosen: Option<&Kept>,
) -> Placement {
    if let Some(display) = chosen.and_then(|kept| kept.among(displays)) {
        return Placement {
            display: Some(display),
            fallback: false,
        };
    }
    Placement {
        display: crate::secondary(host, displays.iter().map(|d| d.index)),
        fallback: chosen.is_some(),
    }
}

#[derive(Default)]
struct Preference {
    /// A folder of its own, or none at all.
    folder: Option<Option<PathBuf>>,
    chosen: Option<Kept>,
    read: bool,
}

impl Preference {
    fn file(&self) -> Option<PathBuf> {
        let folder = match &self.folder {
            Some(folder) => folder.clone(),
            None if cfg!(any(test, feature = "test-settings")) => None,
            None => launch::data_folder(),
        };
        folder.map(|folder| folder.join("audience-display"))
    }
}

static PREFERENCE: LazyLock<Mutex<Preference>> = LazyLock::new(Mutex::default);

/// Keep the choice in this folder, or only as long as the app runs.
pub fn keep_audience_display_in(folder: Option<PathBuf>) {
    if let Ok(mut preference) = PREFERENCE.lock() {
        *preference = Preference {
            folder: Some(folder),
            ..Preference::default()
        };
    }
}

/// The display chosen for the slides. None leaves it to the app.
pub fn audience_display() -> Option<Kept> {
    let mut preference = PREFERENCE.lock().ok()?;
    if !preference.read {
        preference.read = true;
        let text = preference
            .file()
            .and_then(|file| std::fs::read_to_string(file).ok());
        preference.chosen = text.as_deref().and_then(Kept::read);
    }
    preference.chosen
}

/// Show the slides on this display from now on, or let the app choose.
pub fn set_audience_display(display: Option<&Display>) {
    let Ok(mut preference) = PREFERENCE.lock() else {
        return;
    };
    preference.read = true;
    preference.chosen = display.map(Display::kept);
    let Some(file) = preference.file() else {
        return;
    };
    match preference.chosen {
        Some(kept) => {
            if let Some(folder) = file.parent() {
                let _ = std::fs::create_dir_all(folder);
            }
            let _ = shara2e7_core::write::replace_file(
                kept.write().as_bytes(),
                &file,
                Duration::from_millis(100),
            );
        }
        None => {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// The names in the list: the choice of the app first, then every display.
pub fn audience_names(displays: &[Display], rtl: bool) -> Vec<String> {
    let automatic = if rtl { "تلقائي" } else { "Automatic" };
    std::iter::once(automatic.to_string())
        .chain(displays.iter().map(|d| d.label(rtl)))
        .collect()
}

/// The displays there are now, and the one this window is on.
fn found(window: &slint::Window) -> (Vec<Display>, Option<usize>) {
    window
        .with_winit_window(|w| {
            let primary = w.primary_monitor();
            let here = w.current_monitor();
            let mut host = None;
            let displays = w
                .available_monitors()
                .enumerate()
                .map(|(index, monitor)| {
                    if here.as_ref() == Some(&monitor) {
                        host = Some(index);
                    }
                    let (position, size) = (monitor.position(), monitor.size());
                    Display {
                        index,
                        position: (position.x, position.y),
                        size: (size.width, size.height),
                        scale: monitor.scale_factor(),
                        primary: primary.as_ref() == Some(&monitor),
                    }
                })
                .collect();
            (displays, host)
        })
        .unwrap_or_default()
}

/// Bring the list of displays in the window up to date.
pub(crate) fn list(ui: &EditorWindow) {
    let (displays, _) = found(ui.window());
    let names: Vec<SharedString> = audience_names(&displays, ui.get_ui_rtl())
        .into_iter()
        .map(Into::into)
        .collect();
    let chosen = audience_display()
        .and_then(|kept| kept.among(&displays))
        .map_or(0, |index| index as i32 + 1);
    ui.set_audience_displays(ModelRc::new(VecModel::from(names)));
    ui.set_audience_display(chosen);
}

/// Remember the row of the list that was chosen.
pub(crate) fn choose(ui: &EditorWindow, row: i32) {
    let (displays, _) = found(ui.window());
    let display = usize::try_from(row)
        .ok()
        .and_then(|row| row.checked_sub(1))
        .and_then(|index| displays.get(index));
    set_audience_display(display);
    list(ui);
}

/// Put the window with the slides on its display.
pub(crate) fn place(host: &slint::Window, audience: &slint::Window) -> Placement {
    let (displays, here) = found(host);
    let placement = place_audience(&displays, here, audience_display().as_ref());
    Event::AudienceMonitor {
        monitor_count: displays.len(),
        selected_monitor_index: placement.display,
        fallback: placement.fallback,
    }
    .record();
    audience.with_winit_window(|w| {
        let monitor = placement
            .display
            .and_then(|index| w.available_monitors().nth(index));
        // With no display of its own the regular movable window stays visible.
        w.set_fullscreen(monitor.map(|m| winit::window::Fullscreen::Borderless(Some(m))));
        w.focus_window();
    });
    placement
}
