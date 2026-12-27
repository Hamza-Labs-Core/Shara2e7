// SPDX-License-Identifier: MPL-2.0
//! What the editor reads from the clipboard and puts on it. Tests give the
//! window a clipboard of their own, so they never touch the one of the
//! computer.
use anyhow::Result;
use shara2e7_core::edit::{Copied, DeckSession};
use std::path::PathBuf;

/// What was on the clipboard.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Pasted {
    #[default]
    Nothing,
    /// Objects or slides copied in this window or another one, as HTML.
    Objects(String),
    /// Files copied in a file manager.
    Files(Vec<PathBuf>),
    /// Plain pixels, four bytes each: red, green, blue and opacity.
    Picture {
        width: usize,
        height: usize,
        rgba: Vec<u8>,
    },
    /// Text from another app.
    Text(String),
}

pub trait Clipboard {
    fn read(&mut self) -> Result<Pasted>;
    fn write(&mut self, copied: &Copied) -> Result<()>;
    fn write_picture(&mut self, _image: arboard::ImageData<'_>) -> Result<()> {
        anyhow::bail!("image clipboard unavailable")
    }
    /// The HTML of another app, for a text that people write in.
    fn html(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
    /// The plain text that came with it.
    fn text(&mut self) -> Result<Option<String>> {
        Ok(None)
    }
}

/// The clipboard of the computer. It is opened by the first copy or paste.
/// On Linux, what was copied lives as long as the window.
#[derive(Default)]
pub(crate) struct System(Option<arboard::Clipboard>);

impl System {
    fn open(&mut self) -> Result<&mut arboard::Clipboard> {
        Ok(match &mut self.0 {
            Some(open) => open,
            closed => closed.insert(arboard::Clipboard::new()?),
        })
    }
}

impl Clipboard for System {
    fn write_picture(&mut self, image: arboard::ImageData<'_>) -> Result<()> {
        self.open()?.set_image(image)?;
        Ok(())
    }

    fn read(&mut self) -> Result<Pasted> {
        let clipboard = self.open()?;
        // Not every system says "nothing there" in the same way, so a format
        // that can't be read only means the next one is tried.
        match clipboard.get().html() {
            Ok(html) if DeckSession::is_copied(&html) => return Ok(Pasted::Objects(html)),
            Ok(_) | Err(arboard::Error::ContentNotAvailable) => {}
            Err(error) => tracing::debug!(%error, "no HTML on the clipboard"),
        }
        match clipboard.get().file_list() {
            Ok(files) if !files.is_empty() => return Ok(Pasted::Files(files)),
            Ok(_) | Err(arboard::Error::ContentNotAvailable) => {}
            Err(error) => tracing::debug!(%error, "no files on the clipboard"),
        }
        match clipboard.get_image() {
            Ok(image) => {
                return Ok(Pasted::Picture {
                    width: image.width,
                    height: image.height,
                    rgba: image.bytes.into_owned(),
                });
            }
            Err(arboard::Error::ContentNotAvailable) => {}
            Err(error) => tracing::debug!(%error, "no picture on the clipboard"),
        }
        match clipboard.get_text() {
            Ok(text) if !text.trim().is_empty() => Ok(Pasted::Text(text)),
            Ok(_) | Err(arboard::Error::ContentNotAvailable) => Ok(Pasted::Nothing),
            Err(error) => Err(error.into()),
        }
    }

    fn write(&mut self, copied: &Copied) -> Result<()> {
        self.open()?
            .set()
            .html(copied.html.as_str(), Some(copied.text.as_str()))?;
        Ok(())
    }

    fn html(&mut self) -> Result<Option<String>> {
        match self.open()?.get().html() {
            Ok(html) => Ok(Some(html)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn text(&mut self) -> Result<Option<String>> {
        match self.open()?.get_text() {
            Ok(text) => Ok(Some(text)),
            Err(arboard::Error::ContentNotAvailable) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use shara2e7_core::edit::{Arrived, Design, SlideAspect, SlideLayoutKind};

    /// Runs only on CI machines: it replaces what is on the clipboard.
    #[test]
    #[ignore = "uses the clipboard of the computer"]
    fn system_clipboard() {
        if std::env::var_os("SHARA2E7_TEST_SYSTEM_CLIPBOARD").is_none() {
            return;
        }
        let deck = DeckSession::new_with_layout(
            SlideAspect::Widescreen16x9,
            SlideLayoutKind::TitleAndContent,
            true,
        )
        .unwrap();
        let copied = deck.copy_slides(&[0]).unwrap();
        let mut writer = System::default();
        writer.write(&copied).unwrap();
        // Another window reads what this one copied.
        let Pasted::Objects(html) = System::default().read().unwrap() else {
            panic!("the slide is not on the clipboard");
        };
        let mut other = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        assert_eq!(
            other.paste(0, &html, Design::Keep).unwrap(),
            Arrived::Slides(1, 1)
        );
        assert_eq!(
            other.slides()[1].elements.len(),
            deck.slides()[0].elements.len()
        );
        // Other apps get the text.
        let text = arboard::Clipboard::new().unwrap().get_text().unwrap();
        assert_eq!(text.replace("\r\n", "\n"), copied.text);
    }
}
