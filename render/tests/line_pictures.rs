// SPDX-License-Identifier: MPL-2.0
//! Pictures of dashes and line ends for a person to look at. CI keeps them
//! with the other pictures of the editor.
#![cfg(all(feature = "bundled-fonts", not(target_arch = "wasm32")))]
#[allow(dead_code)]
mod line_samples;

#[test]
fn dashes_and_ends_side_by_side() {
    let deck = shara2e7_core::open(&line_samples::everything(true)).unwrap();
    let slide = deck.slide(0).unwrap();
    assert!(!slide.truncated);
    let large = shara2e7_render::render(&slide, 1920).unwrap();
    let small = shara2e7_render::thumbnail(&slide).unwrap();
    let Some(folder) = std::env::var_os("EDITOR_SNAPSHOTS") else {
        return;
    };
    let folder = std::path::PathBuf::from(folder);
    std::fs::create_dir_all(&folder).unwrap();
    large.save_png(folder.join("lines.png")).unwrap();
    small.save_png(folder.join("lines-small.png")).unwrap();
}
