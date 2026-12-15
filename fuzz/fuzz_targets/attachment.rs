// SPDX-License-Identifier: MPL-2.0
#![no_main]
use libfuzzer_sys::fuzz_target;
use std::io::{Cursor, Write};

fn exercise(input: &[u8]) {
    if let Ok(deck) = shara2e7_core::open(input) {
        for slide in deck.slides.iter().take(3) {
            let _ = shara2e7_render::thumbnail(slide);
        }
    }
}

fuzz_target!(|input: &[u8]| {
    exercise(input);
    // Exercise the XML path without requiring the mutator to preserve ZIP checksums.
    if input.len() > 256 * 1024 {
        return;
    }
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    if zip
        .start_file("content.xml", zip::write::SimpleFileOptions::default())
        .is_ok()
        && zip.write_all(input).is_ok()
        && let Ok(buffer) = zip.finish()
    {
        exercise(buffer.get_ref());
    }
});
