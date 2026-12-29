// SPDX-License-Identifier: MPL-2.0
//! Another window of the app: a process of its own, as when a presentation is
//! opened on the desktop. It reads the shared settings like every start, and
//! never touches the window it was opened from.
//!
//! New, Open and the recent files all lead here.
use crate::EditorWindow;
use maktab_kit::files::{self, Answer, Ask, Save};
use shara2e7_core::write::same_path;
use slint::ComponentHandle;
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The first argument of such a start. The desktop never gives it.
const FLAG: &str = "--window";

/// Whether another window of the app made this start, and the arguments after
/// that. A window from before 0.1.34 also names its language and theme, as in
/// `--window=ar-dark`: they are in the shared settings now.
pub fn from_window(args: &[OsString]) -> (bool, &[OsString]) {
    if let [first, rest @ ..] = args
        && let Some(look) = first.to_str().and_then(|a| a.strip_prefix(FLAG))
        && (look.is_empty() || look.starts_with('='))
    {
        return (true, rest);
    }
    (false, args)
}

/// Start a window on `file`, or on a new presentation.
fn start(file: Option<&Path>, flag: &str) -> io::Result<()> {
    let mut child = Command::new(std::env::current_exe()?)
        .arg(flag)
        .args(file)
        .stdin(Stdio::null())
        .spawn()?;
    // Unix keeps an ended process until somebody asks how it ended.
    if cfg!(unix) {
        std::thread::spawn(move || child.wait());
    }
    Ok(())
}

fn open(file: Option<&Path>) -> bool {
    start(file, FLAG)
        .inspect_err(|error| tracing::warn!(%error, "could not start another window"))
        .is_ok()
}

pub(crate) fn install(ui: &EditorWindow) {
    ui.on_open_file(|path| open(Some(Path::new(path.as_str()))));
    ui.on_new_template(|index, rtl| {
        start(
            None,
            &format!(
                "--window=template-{index}-{}",
                if rtl { "ar" } else { "en" }
            ),
        )
        .is_ok()
    });
    ui.on_new_presentation(|| open(None));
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
            if same_path(Path::new(ui.get_document_path().as_str()), &path) {
                ui.invoke_focus_canvas();
            } else if !open(Some(&path)) {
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
        let asked = files::save(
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
        if !asked {
            // Another one is open already. Nothing waits for this one.
            ui.invoke_place_chosen("".into(), export);
            ui.set_error(
                if ui.get_ui_rtl() {
                    "نافذة اختيار الملفات مفتوحة. أكمل فيها أو أغلقها أولًا."
                } else {
                    "The window for choosing files is already open. Finish there or close it first."
                }
                .into(),
            );
        }
        true
    });
    let saved = recent.clone();
    ui.on_saved_as(move |path| saved.saved(Path::new(path.as_str())));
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
                    let failed = paths.iter().filter(|path| !open(Some(path))).count();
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
        if !open(Some(path)) {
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
        Some(stem) => {
            let ext = match open
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .as_deref()
            {
                Some("odp" | "otp") => "odp",
                Some("fodp") => "fodp",
                Some("md" | "markdown") => "md",
                _ => "pptx",
            };
            format!("{}.{ext}", stem.to_string_lossy())
        }
        None => usual
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    };
    let primary_ext = Path::new(&name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("pptx")
        .to_ascii_lowercase();
    let title = match (arabic, export) {
        (true, true) => "تصدير نسخة",
        (true, false) => "حفظ العرض التقديمي",
        (false, true) => "Export a copy",
        (false, false) => "Save the presentation",
    };
    let mut entries: Vec<(&str, &str)> = vec![
        (
            "pptx",
            if arabic {
                "عرض PowerPoint"
            } else {
                "PowerPoint presentation"
            },
        ),
        (
            "odp",
            if arabic {
                "عرض تقديمي OpenDocument"
            } else {
                "OpenDocument Presentation"
            },
        ),
        (
            "fodp",
            if arabic {
                "عرض OpenDocument XML مسطح"
            } else {
                "Flat XML OpenDocument Presentation"
            },
        ),
        (
            "otp",
            if arabic {
                "قالب عرض OpenDocument"
            } else {
                "OpenDocument Presentation Template"
            },
        ),
        (
            "md",
            if arabic {
                "عرض شرائح ماركداون"
            } else {
                "Markdown Slide Deck"
            },
        ),
        (
            "svg",
            if arabic {
                "صورة شريحة SVG"
            } else {
                "SVG Slide Image"
            },
        ),
        (
            "pdf",
            if arabic {
                "مستند PDF"
            } else {
                "PDF Document"
            },
        ),
    ];
    if !export {
        entries.push((
            "ppsx",
            if arabic {
                "عرض شرائح PowerPoint"
            } else {
                "PowerPoint Show"
            },
        ));
        entries.push((
            "potx",
            if arabic {
                "قالب PowerPoint"
            } else {
                "PowerPoint Template"
            },
        ));
    }
    if let Some(pos) = entries
        .iter()
        .position(|(ext, _)| *ext == primary_ext.as_str())
        && pos > 0
    {
        let chosen = entries.remove(pos);
        entries.insert(0, chosen);
    }
    let kinds = entries
        .into_iter()
        .map(|(ext, label)| (label.into(), vec![ext.into()]))
        .collect();
    Save {
        title: title.into(),
        kinds,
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
    if !export && !path.is_empty() && same_path(Path::new(open.as_str()), Path::new(path)) {
        ui.invoke_quick_save(false);
    } else {
        ui.invoke_place_chosen(path.into(), export);
    }
}

fn question(arabic: bool, folder: Option<PathBuf>) -> Ask {
    let (title, kind, all_kind, odp_kind, fodp_kind, otp_kind, md_kind) = if arabic {
        (
            "فتح عرض تقديمي",
            "العروض التقديمية",
            "كل العروض التقديمية وماركداون",
            "عرض تقديمي OpenDocument",
            "عرض OpenDocument XML مسطح",
            "قالب عرض OpenDocument",
            "عرض شرائح ماركداون",
        )
    } else {
        (
            "Open a presentation",
            "Presentations",
            "All presentations and Markdown",
            "OpenDocument Presentation",
            "Flat XML OpenDocument Presentation",
            "OpenDocument Presentation Template",
            "Markdown Slide Deck",
        )
    };
    Ask {
        title: title.into(),
        kinds: vec![
            (
                kind.into(),
                vec![
                    "pptx".into(),
                    "ppt".into(),
                    "pptm".into(),
                    "ppsx".into(),
                    "potx".into(),
                    "odp".into(),
                    "otp".into(),
                ],
            ),
            (
                all_kind.into(),
                vec![
                    "pptx".into(),
                    "ppt".into(),
                    "pptm".into(),
                    "ppsx".into(),
                    "potx".into(),
                    "odp".into(),
                    "fodp".into(),
                    "otp".into(),
                    "md".into(),
                    "markdown".into(),
                ],
            ),
            (
                odp_kind.into(),
                vec!["odp".into(), "fodp".into(), "otp".into()],
            ),
            (fodp_kind.into(), vec!["fodp".into()]),
            (otp_kind.into(), vec!["otp".into()]),
            (md_kind.into(), vec!["md".into(), "markdown".into()]),
        ],
        folder,
        many: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_from_a_window_is_told_from_the_others() {
        // As now, and as a window from before 0.1.34 still does it.
        for flag in ["--window", "--window=ar-light", "--window=en-dark"] {
            let args = [flag.into(), OsString::from("عرض.pptx")];
            assert_eq!(from_window(&args), (true, &args[1..]));
            assert_eq!(from_window(&args[..1]), (true, &[][..]));
        }
        for args in [
            &[][..],
            &["deck.pptx".into()],
            &["edit".into()],
            &["--windows.pptx".into()],
        ] {
            assert_eq!(from_window(args), (false, args));
        }
    }
}
