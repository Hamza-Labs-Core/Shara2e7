// SPDX-License-Identifier: MPL-2.0
//! Another window of the app: a process of its own, as when a presentation is
//! opened on the desktop. It starts in the language and the appearance of the
//! window it was opened from, and never touches that window.
use crate::EditorWindow;
use slint::ComponentHandle;
use std::{
    ffi::OsString,
    io,
    path::Path,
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

pub(crate) fn install(ui: &EditorWindow) {
    let open = |ui: &slint::Weak<EditorWindow>, file: Option<&Path>| {
        let Some(ui) = ui.upgrade() else { return false };
        start(Look::of(&ui), file)
            .inspect_err(|error| tracing::warn!(%error, "could not start another window"))
            .is_ok()
    };
    let weak = ui.as_weak();
    ui.on_open_file(move |path| open(&weak, Some(Path::new(path.as_str()))));
    let weak = ui.as_weak();
    ui.on_new_presentation(move || open(&weak, None));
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
