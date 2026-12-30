// SPDX-License-Identifier: MPL-2.0
//! The app as it is started. On Windows it is a GUI program, with no console
//! window of its own; the command line still writes to its streams, and an
//! error still reaches standard error and ends the app.
use std::{
    ffi::OsStr,
    process::{Command, Output, Stdio},
    time::{Duration, Instant},
};

const EXE: &str = env!("CARGO_BIN_EXE_shara2e7");

/// Runs the app with its three streams redirected, as a script does, and
/// waits for it to end. A window or a message box left open fails the test.
fn run<I, S>(args: I) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut child = Command::new(EXE)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let started = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > Duration::from_secs(120) {
            let _ = child.kill();
            panic!("the app did not end: it waits on a window or a message box");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.wait_with_output().unwrap()
}

/// The app is a GUI program on Windows: started from the Start menu, it
/// opens no console window. The subsystem is a field of the PE header.
#[cfg(windows)]
#[test]
fn the_app_is_a_gui_program_on_windows() {
    let exe = std::fs::read(EXE).unwrap();
    let word = |at: usize| u16::from_le_bytes([exe[at], exe[at + 1]]);
    // The PE header is where the DOS header says, at 0x3c.
    let pe = u32::from_le_bytes(exe[0x3c..0x40].try_into().unwrap()) as usize;
    assert_eq!(&exe[pe..pe + 4], b"PE\0\0");
    // After the signature (4 bytes) and the COFF header (20), the optional
    // header holds the subsystem at 68: 2 is GUI, 3 is the console.
    assert_eq!(word(pe + 4 + 20 + 68), 2, "{EXE} opens a console window");
}

#[test]
fn the_command_line_writes_to_its_streams() {
    let dir = std::env::temp_dir().join(format!("shara2e7-launch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let pptx = dir.join("deck.pptx");
    let _ = std::fs::remove_file(&pptx);
    let made = run([OsStr::new("new"), OsStr::new("--rtl"), pptx.as_os_str()]);
    assert!(made.status.success(), "{made:?}");
    let info = run([OsStr::new("info"), pptx.as_os_str()]);
    assert!(info.status.success(), "{info:?}");
    assert!(String::from_utf8_lossy(&info.stdout).contains("slides=1"));
    let _ = std::fs::remove_file(&pptx);
    let _ = std::fs::remove_dir(&dir);
}

#[test]
fn an_error_reaches_standard_error_and_ends_the_app() {
    // A command of the terminal.
    let usage = run(["info"]);
    assert!(!usage.status.success());
    assert!(String::from_utf8_lossy(&usage.stderr).contains("usage: shara2e7 info"));
    // A picture of a file that is not there. Without the picture, a window
    // opens and names the file. With standard error redirected there is no
    // message box to wait on.
    let missing = std::env::temp_dir().join(format!("shara2e7-none-{}.pptx", std::process::id()));
    let _ = std::fs::remove_file(&missing);
    let failed = run([missing.as_os_str(), OsStr::new("shot.png")]);
    assert!(!failed.status.success());
    assert!(!failed.stderr.is_empty());
    let editor = run(["edit", "a.pptx", "b.pptx"]);
    assert!(!editor.status.success());
    assert!(String::from_utf8_lossy(&editor.stderr).contains("usage: shara2e7 edit"));
}

#[test]
fn extra_hub_arguments_follow_normal_cli_usage() {
    for flag in ["--hub-select", "--hub-request", "--hub-recent", "--help"] {
        let out = run([flag, "extra"]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("usage: shara2e7 [FILE"));
    }
    for command in ["new", "export"] {
        let out = run([command]);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("usage: shara2e7"));
    }
}

#[test]
fn ci_reuses_workspace_builds_and_only_saves_main_caches() {
    let manifest = include_str!("../../Cargo.toml");
    let (_, overrides) = manifest.split_once("[profile.dev.package.\"*\"]").unwrap();
    assert_eq!(
        overrides.lines().find(|line| !line.trim().is_empty()),
        Some("opt-level = 2")
    );

    let ci = include_str!("../../.github/workflows/ci.yml");
    let caches = ci.matches("uses: Swatinem/rust-cache@").count();
    assert!(caches > 0);
    assert_eq!(
        ci.matches("save-if: ${{ github.ref == 'refs/heads/main' }}")
            .count(),
        caches
    );
    assert!(!ci.contains("SLINT_EMIT_DEBUG_INFO"));
    assert!(!ci.contains("-p shara2e7-slint --test"));
    assert!(ci.contains("--workspace --lib system_clipboard -- --ignored"));
    assert!(ci.contains("--workspace --lib shots_tests::shots -- --ignored"));
    assert!(
        ci.contains("cargo clippy --release --locked --workspace --all-targets -- -D warnings")
    );
}
