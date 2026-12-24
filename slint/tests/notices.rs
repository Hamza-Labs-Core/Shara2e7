// SPDX-License-Identifier: MPL-2.0
//! The licenses of the icons and fonts inside the app come with it.
use std::path::Path;

fn read(path: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    text.replace("\r\n", "\n")
}

#[test]
fn every_download_has_the_licenses_of_icons_and_fonts() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let notices = read(root.join("THIRD-PARTY-NOTICES.txt"));
    let kit = Path::new(env!("MAKTAB_KIT_UI_DIR"));
    let tabler = read(kit.join("icons/tabler-LICENSE.txt"));
    assert!(tabler.contains("MIT License") && notices.contains(tabler.trim()));
    let mut fonts = 0;
    for file in std::fs::read_dir(root.join("docs/font-licenses")).unwrap() {
        let file = file.unwrap().path();
        assert!(notices.contains(read(&file).trim()), "{file:?}");
        fonts += 1;
    }
    assert!(fonts >= 7);
    // What the release puts beside the app on every system.
    let release = read(root.join(".github/workflows/release.yml"));
    let files = release.split_once("extra-files: |\n").unwrap().1;
    let files: Vec<_> = files.lines().map(str::trim).take(2).collect();
    assert_eq!(files, ["LICENSE", "THIRD-PARTY-NOTICES.txt"]);
}
