// SPDX-License-Identifier: MPL-2.0
//! Another window of the app: a process of its own, as when a presentation is
//! opened on the desktop. It starts in the language and the appearance of the
//! window it was opened from, and never touches that window.
//!
//! New, Open and the recent files all lead here.
use crate::EditorWindow;
use maktab_kit::files::{self, Answer, Ask, Save};
use shara2e7_core::write::same_file_identity;
use slint::ComponentHandle;
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The first argument of such a start. The desktop never gives it.
const FLAG: &str = "--window=";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    arabic: bool,
    dark: bool,
}

impl Look {
    fn of(ui: &EditorWindow) -> Self {
        Self {
            arabic: ui.get_ui_rtl(),
            dark: ui.get_dark(),
        }
    }

    fn argument(self) -> String {
        let language = if self.arabic { "ar" } else { "en" };
        let appearance = if self.dark { "dark" } else { "light" };
        format!("{FLAG}{language}-{appearance}")
    }

    pub(crate) fn apply(self, ui: &EditorWindow) {
        ui.set_ui_rtl(self.arabic);
        ui.set_dark(self.dark);
    }
}

/// The look a start takes over, and the arguments after it.
pub fn look(args: &[OsString]) -> (Option<Look>, &[OsString]) {
    if let [first, rest @ ..] = args
        && let Some(look) = first.to_str().and_then(|a| a.strip_prefix(FLAG))
    {
        let look = Look {
            arabic: !look.starts_with("en-"),
            dark: look.ends_with("-dark"),
        };
        return (Some(look), rest);
    }
    (None, args)
}

/// Start a window on `file`, or on a new presentation.
fn start(look: Look, file: Option<&Path>) -> io::Result<()> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg(look.argument())
        .args(file)
        .stdin(Stdio::null())
        .spawn()?;
    // Unix keeps an ended process until somebody asks how it ended.
    if cfg!(unix) {
        std::thread::spawn(move || child.wait());
    }
    Ok(())
}

fn open(ui: &EditorWindow, file: Option<&Path>) -> bool {
    start(Look::of(ui), file)
        .inspect_err(|error| tracing::warn!(%error, "could not start another window"))
        .is_ok()
}

pub(crate) fn install(ui: &EditorWindow) {
    let weak = ui.as_weak();
    ui.on_open_file(move |path| {
        weak.upgrade()
            .is_some_and(|ui| open(&ui, Some(Path::new(path.as_str()))))
    });
    let weak = ui.as_weak();
    ui.on_new_presentation(move || weak.upgrade().is_some_and(|ui| open(&ui, None)));
}

/// The folder of this app's own data, the one that "Delete my data" removes.
pub fn data_folder() -> Option<PathBuf> {
    let variable = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = if cfg!(windows) {
        variable("LOCALAPPDATA")
    } else if cfg!(target_os = "macos") {
        variable("HOME").map(|home| home.join("Library/Application Support"))
    } else {
        variable("XDG_DATA_HOME").or_else(|| variable("HOME").map(|home| home.join(".local/share")))
    };
    Some(base?.join("Shara2e7"))
}

/// Open files from this window, and remember them in `folder`: the one it
/// shows now, `file`, and each new name it is saved under.
pub fn remember_files(ui: &EditorWindow, file: Option<&Path>, folder: Option<PathBuf>) {
    let recent =
        maktab_kit::install_recent_files!(ui, crate, folder, |ui: &EditorWindow, path: PathBuf| {
            // The open file is here already.
            if same_file_identity(Path::new(ui.get_document_path().as_str()), &path) {
                ui.invoke_focus_canvas();
            } else if !open(ui, Some(&path)) {
                ui.invoke_window_failed();
            }
        });
    if let Some(file) = file {
        recent.opened(file);
    }
    let places = recent.clone();
    let weak = ui.as_weak();
    ui.on_ask_place(move |export| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        let weak = ui.as_weak();
        files::save(
            ui.window(),
            place(&ui, export, places.folder()),
            move |answer| {
                let Some(ui) = weak.upgrade() else { return };
                match answer {
                    Answer::Files(paths) => choose_place(&ui, paths.first(), export),
                    Answer::Cancelled => ui.invoke_place_chosen("".into(), export),
                    Answer::Unavailable => ui.invoke_ask_typed_place(),
                }
            },
        );
        // While one is open already, that one is the answer.
        true
    });
    let saved = recent.clone();
    ui.on_saved_as(move |path| saved.opened(Path::new(path.as_str())));
    let weak = ui.as_weak();
    ui.on_ask_files(move || {
        let Some(ui) = weak.upgrade() else { return };
        recent.refresh();
        let ask = question(ui.get_ui_rtl(), recent.folder());
        let weak = ui.as_weak();
        files::open(ui.window(), ask, move |answer| {
            let Some(ui) = weak.upgrade() else { return };
            match answer {
                Answer::Files(paths) => {
                    // Every file is tried, also after one that failed.
                    let failed = paths.iter().filter(|path| !open(&ui, Some(path))).count();
                    if failed > 0 {
                        ui.invoke_window_failed();
                    }
                }
                Answer::Cancelled => {}
                Answer::Unavailable => ui.invoke_ask_typed(),
            }
        });
    });
    let weak = ui.as_weak();
    ui.on_open_typed(move |path| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        let path = Path::new(path.as_str());
        if !path.is_file() {
            ui.set_error(
                if ui.get_ui_rtl() {
                    "لا يوجد ملف في هذا المسار. تحقّق منه."
                } else {
                    "There is no file at this path. Check it."
                }
                .into(),
            );
            return false;
        }
        ui.set_error("".into());
        if !open(&ui, Some(path)) {
            ui.invoke_window_failed();
        }
        true
    });
}

/// Next to the open file and under its name. A new presentation goes to the
/// last folder, or to the documents.
fn place(ui: &EditorWindow, export: bool, last: Option<PathBuf>) -> Save {
    let arabic = ui.get_ui_rtl();
    let shown = ui.get_document_path();
    let open = Path::new(shown.as_str());
    let usual = PathBuf::from(ui.invoke_default_save_target(export).as_str());
    let folder = open
        .parent()
        .filter(|folder| folder.is_absolute())
        .map(Path::to_owned)
        .or(last)
        .or_else(|| usual.parent().map(Path::to_owned));
    let name = match open.file_stem() {
        Some(stem) => format!("{}.pptx", stem.to_string_lossy()),
        None => usual
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    };
    let title = match (arabic, export) {
        (true, true) => "تصدير نسخة",
        (true, false) => "حفظ العرض التقديمي",
        (false, true) => "Export a copy",
        (false, false) => "Save the presentation",
    };
    let kind = if arabic {
        "عرض PowerPoint"
    } else {
        "PowerPoint presentation"
    };
    Save {
        title: title.into(),
        kinds: vec![(kind.into(), vec!["pptx".into()])],
        folder,
        name,
    }
}

fn choose_place(ui: &EditorWindow, path: Option<&PathBuf>, export: bool) {
    let Some(path) = path.and_then(|path| path.to_str()) else {
        // The window keeps the path as text, and this one is not.
        ui.invoke_place_chosen("".into(), export);
        ui.set_error(crate::editor::not_saved(true, ui.get_ui_rtl()).into());
        return;
    };
    // Over the open file it is an ordinary save, which has its own questions.
    let open = ui.get_document_path();
    if !export && !path.is_empty() && same_file_identity(Path::new(open.as_str()), Path::new(path))
    {
        ui.invoke_quick_save(false);
    } else {
        ui.invoke_place_chosen(path.into(), export);
    }
}

fn question(arabic: bool, folder: Option<PathBuf>) -> Ask {
    let (title, kind) = if arabic {
        ("فتح عرض تقديمي", "العروض التقديمية")
    } else {
        ("Open a presentation", "Presentations")
    };
    Ask {
        title: title.into(),
        kinds: vec![(kind.into(), vec!["pptx".into(), "odp".into()])],
        folder,
        many: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_is_read_back_and_other_arguments_are_left_alone() {
        for arabic in [true, false] {
            for dark in [true, false] {
                let was = Look { arabic, dark };
                let args = [was.argument().into(), OsString::from("عرض.pptx")];
                assert_eq!(look(&args), (Some(was), &args[1..]));
                assert_eq!(look(&args[..1]), (Some(was), &[][..]));
            }
        }
        for args in [&[][..], &["deck.pptx".into()], &["edit".into()]] {
            assert_eq!(look(args), (None, args));
        }
    }
}
