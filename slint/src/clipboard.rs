// SPDX-License-Identifier: MPL-2.0
//! What the editor reads from the clipboard. Tests give the window a
//! clipboard of their own, so they never touch the one of the computer.
use anyhow::Result;
use std::path::PathBuf;

/// What was on the clipboard.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Pasted {
    #[default]
    Nothing,
    /// Files copied in a file manager.
    Files(Vec<PathBuf>),
    /// Plain pixels, four bytes each: red, green, blue and opacity.
    Picture {
        width: usize,
        height: usize,
        rgba: Vec<u8>,
    },
}

pub trait Clipboard {
    fn read(&mut self) -> Result<Pasted>;
}

/// The clipboard of the computer. It is opened by the first paste.
#[derive(Default)]
pub(crate) struct System(Option<arboard::Clipboard>);

impl Clipboard for System {
    fn read(&mut self) -> Result<Pasted> {
        let clipboard = match &mut self.0 {
            Some(open) => open,
            closed => closed.insert(arboard::Clipboard::new()?),
        };
        match clipboard.get().file_list() {
            Ok(files) if !files.is_empty() => return Ok(Pasted::Files(files)),
            Ok(_) | Err(arboard::Error::ContentNotAvailable) => {}
            Err(error) => tracing::debug!(%error, "no files on the clipboard"),
        }
        match clipboard.get_image() {
            Ok(image) => Ok(Pasted::Picture {
                width: image.width,
                height: image.height,
                rgba: image.bytes.into_owned(),
            }),
            Err(arboard::Error::ContentNotAvailable) => Ok(Pasted::Nothing),
            Err(error) => Err(error.into()),
        }
    }
}
