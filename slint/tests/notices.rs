// SPDX-License-Identifier: MPL-2.0
//! The licenses of the icons and fonts inside the app come with it, and the guide
//! promises no more than the apps do.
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
    let trimmed = |text: &str| {
        let lines: Vec<_> = text.lines().map(str::trim_end).collect();
        lines.join("\n").trim().to_string()
    };
    assert!(tabler.contains("MIT License") && notices.contains(&trimmed(&tabler)));
    let mut fonts = 0;
    for file in std::fs::read_dir(root.join("docs/font-licenses")).unwrap() {
        let file = file.unwrap().path();
        assert!(notices.contains(&trimmed(&read(&file))), "{file:?}");
        fonts += 1;
    }
    assert!(fonts >= 8);
    // The word lists of the spelling: where they are from, and each license.
    for part in nosos_spell::NOTICES.split("\n\n") {
        let part = part.replace("\r\n", "\n");
        assert!(notices.contains(&trimmed(&part)), "{part}");
    }
    assert!(notices.contains("Used here under **MPL 1.1**"));
    assert!(notices.contains("Mozilla Public License Version 1.1"));
    // What the release puts beside the app on every system.
    let release = read(root.join(".github/workflows/release.yml"));
    let files = release.split_once("extra-files: |\n").unwrap().1;
    let files: Vec<_> = files.lines().map(str::trim).take(2).collect();
    assert_eq!(files, ["LICENSE", "THIRD-PARTY-NOTICES.txt"]);
}

/// Every font file in the packages that the app is made of, on any system,
/// has its license in the list.
#[test]
fn every_bundled_font_has_its_license_in_the_list() {
    fn fonts(folder: &Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(folder).unwrap().flatten() {
            let (path, name) = (entry.path(), entry.file_name());
            let name = name.to_string_lossy().into_owned();
            let kind = path.extension().unwrap_or_default().to_ascii_lowercase();
            if path.is_dir() {
                // What these hold is not in the app.
                let skipped = ["tests", "examples", "benches", "target"];
                if !skipped.contains(&name.as_str()) && !name.starts_with('.') {
                    fonts(&path, found);
                }
            } else if ["ttf", "otf", "ttc", "woff", "woff2"]
                .iter()
                .any(|k| kind == *k)
            {
                found.push(name);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let run = std::process::Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--locked"])
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let metadata = String::from_utf8(run.stdout).unwrap();
    let mut found = vec![];
    for part in metadata.split("\"manifest_path\":\"").skip(1) {
        let manifest = part.split('"').next().unwrap().replace("\\\\", "/");
        fonts(Path::new(&manifest).parent().unwrap(), &mut found);
    }
    found.sort();
    found.dedup();
    assert!(found.len() > 20, "{found:?}");
    let licenses: Vec<_> = std::fs::read_dir(root.join("docs/font-licenses"))
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    for font in found {
        // Slint has it only in web pages.
        if font == "Inter-VariableFont.ttf" {
            continue;
        }
        let listed = licenses
            .iter()
            .any(|file| font.starts_with(file.trim_end_matches("-OFL.txt")));
        assert!(listed, "{font} needs a license in docs/font-licenses");
    }
}

/// Bareed does not use them yet.
#[test]
fn the_guide_does_not_promise_settings_for_every_app() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let guide = "08-settings-and-themes.md";
    for (file, apps, which) in [
        (
            "README.md".to_string(),
            "all Maktab apps",
            " that use the shared Settings",
        ),
        (
            format!("docs/guide/en/{guide}"),
            "all Maktab apps",
            " that use the shared Settings",
        ),
        (
            format!("docs/guide/ar/{guide}"),
            "كل تطبيقات مكتب",
            " التي تستخدم الإعدادات المشتركة",
        ),
    ] {
        let text = read(root.join(&file));
        let mut found = text.split(apps).skip(1).peekable();
        assert!(found.peek().is_some(), "{file}");
        assert!(found.all(|rest| rest.starts_with(which)), "{file}");
    }
}
