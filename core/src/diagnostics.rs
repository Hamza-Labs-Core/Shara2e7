// SPDX-License-Identifier: MPL-2.0
//! Opt-in diagnostics for document operations.

/// Only fixed categories go to disk. Never pass document contents, paths,
/// error strings or clipboard data to this sink.
#[derive(Debug)]
pub enum Event {
    NarrowText,
    Percent,
    NoOutline,
    PlaceholderGradient,
    PasteLine,
    TranslucentLine,
    DarkLine,
    AcceptLosses,
    SaveError(std::io::ErrorKind),
}

impl Event {
    pub fn record(self) {
        tracing::trace!(event = ?self, "presentation operation");
        #[cfg(not(target_arch = "wasm32"))]
        {
            use std::{
                fs::File,
                sync::{LazyLock, Mutex},
            };
            // A new file per diagnostic run. Never truncate or append to an
            // existing file. A logging failure must not interrupt a save.
            static LOG: LazyLock<Option<Mutex<(File, usize)>>> = LazyLock::new(|| {
                let path = std::env::var_os("SHARA2E7_TRACE_FILE")?;
                Some(Mutex::new((File::create_new(path).ok()?, 4096)))
            });
            if let Some(log) = LOG.as_ref()
                && let Ok(mut state) = log.lock()
            {
                let (file, left) = &mut *state;
                self.write(file, left);
            }
        }
    }

    #[cfg(any(test, not(target_arch = "wasm32")))]
    fn write(&self, out: &mut impl std::io::Write, left: &mut usize) {
        if *left > 0 {
            *left -= 1;
            let _ = writeln!(out, "{self:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diagnostics_only_write_categories_and_stop_at_the_limit() {
        let mut out = Vec::new();
        let mut left = 2;
        let error =
            std::io::Error::new(std::io::ErrorKind::StorageFull, "private-folder/title.pptx");
        for event in [
            Event::NarrowText,
            Event::SaveError(error.kind()),
            Event::PasteLine,
        ] {
            event.write(&mut out, &mut left);
        }
        assert_eq!(out.as_slice(), b"NarrowText\nSaveError(StorageFull)\n");
    }
}
