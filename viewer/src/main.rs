// SPDX-License-Identifier: MPL-2.0
// A GUI program on Windows: starting it from the Start menu opens no console
// window. `console` keeps the command line and the errors working.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
use anyhow::{Context, Result, bail, ensure};
use maktab_kit::console;
use shara2e7_core::edit::{DeckSession, SlideAspect, SlideLayoutKind};
use shara2e7_core::write::{same_file_identity, save_pptx_atomic};
use slint::ComponentHandle;
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

/// The name of the app, for the title of a message box.
const APP: &str = "Shara2e7 · شرائح";

/// Maximum total UTF-8 bytes streamed by `extract-notes` (prevents repeated-slide amplification).
const MAX_NOTES_EXPORT_BYTES: usize = 16 * 1024 * 1024;

fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    let mut data = vec![];
    File::open(path)?
        .take(shara2e7_core::MAX_INPUT as u64 + 1)
        .read_to_end(&mut data)?;
    Ok(data)
}

fn run_cli_new(args: &[OsString]) -> Result<()> {
    let install_dir = shara2e7_slint::update::managed_install_dir();
    run_cli_new_with_install_dir(args, install_dir.as_deref())
}

fn run_cli_new_with_install_dir(args: &[OsString], install_dir: Option<&Path>) -> Result<()> {
    let mut rtl = false;
    let mut force = false;
    let mut aspect = SlideAspect::Widescreen16x9;
    let mut out: Option<PathBuf> = None;
    let mut positional_only = false;
    for arg in args {
        if !positional_only {
            match arg.to_str() {
                Some("--") => {
                    positional_only = true;
                    continue;
                }
                Some("--rtl") => {
                    rtl = true;
                    continue;
                }
                Some("--ltr") => {
                    rtl = false;
                    continue;
                }
                Some("--force") => {
                    force = true;
                    continue;
                }
                Some("--aspect=16:9") => {
                    aspect = SlideAspect::Widescreen16x9;
                    continue;
                }
                Some("--aspect=4:3") => {
                    aspect = SlideAspect::Standard4x3;
                    continue;
                }
                Some(s) if s.starts_with('-') => {
                    bail!(
                        "usage: shara2e7 new [--rtl|--ltr] [--force] [--aspect=16:9|4:3] [--] <out.pptx>"
                    );
                }
                _ => {}
            }
        }
        if out.is_none() {
            out = Some(PathBuf::from(arg));
        } else {
            bail!(
                "usage: shara2e7 new [--rtl|--ltr] [--force] [--aspect=16:9|4:3] [--] <out.pptx>"
            );
        }
    }
    let out = out.context(
        "usage: shara2e7 new [--rtl|--ltr] [--force] [--aspect=16:9|4:3] [--] <out.pptx>",
    )?;
    if let Some(dir) = install_dir
        && shara2e7_slint::update::is_inside_install_dir(&out, dir)
    {
        bail!(
            "cannot create presentation inside the application installation folder ({}) because updates replace it; choose another folder such as Documents. / لا يمكن إنشاء عرض تقديمي داخل مجلد تثبيت التطبيق لأن التحديثات تستبدله؛ اختر مجلدًا آخر مثل المستندات.",
            dir.display()
        );
    }
    let session = DeckSession::new_with_layout(aspect, SlideLayoutKind::Title, rtl)?;
    save_pptx_atomic(&session, &out, None, force)
}

fn stream_notes_to<W: Write>(
    deck: &shara2e7_core::Deck,
    allow_partial: bool,
    mut writer: W,
) -> Result<()> {
    ensure!(
        allow_partial || !deck.any_truncated(),
        "refusing to extract notes from truncated presentation (pass --allow-partial to override)"
    );
    let mut written = 0usize;
    for idx in 0..deck.len() {
        if let Some(slide) = deck.slide(idx) {
            ensure!(
                allow_partial || !slide.truncated,
                "refusing to extract notes from incomplete slide (pass --allow-partial to override)"
            );
            if !slide.notes.is_empty() {
                let header = format!("--- Slide {} ---\n", idx + 1);
                let chunk_len = header.len() + slide.notes.len() + 1;
                written = written.saturating_add(chunk_len);
                ensure!(
                    written <= MAX_NOTES_EXPORT_BYTES,
                    "extracted notes exceed 16 MiB export limit"
                );
                writer.write_all(header.as_bytes())?;
                writer.write_all(slide.notes.as_bytes())?;
                writer.write_all(b"\n")?;
            }
        }
    }
    writer.flush()?;
    Ok(())
}

fn run_cli_extract_notes(args: &[OsString]) -> Result<()> {
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut force = false;
    let mut allow_partial = false;
    let mut positional_only = false;
    let mut i = 0usize;
    while i < args.len() {
        if !positional_only {
            match args[i].to_str() {
                Some("--") => {
                    positional_only = true;
                    i += 1;
                    continue;
                }
                Some("--force") => {
                    force = true;
                    i += 1;
                    continue;
                }
                Some("--allow-partial") => {
                    allow_partial = true;
                    i += 1;
                    continue;
                }
                Some("-o") | Some("--output") => {
                    i += 1;
                    let val = args.get(i).context("missing value for -o/--output")?;
                    output = Some(PathBuf::from(val));
                    i += 1;
                    continue;
                }
                Some(s) if s.starts_with('-') => {
                    bail!(
                        "usage: shara2e7 extract-notes [--force] [--allow-partial] <in> [-o <out.txt>]"
                    );
                }
                _ => {}
            }
        }
        if input.is_none() {
            input = Some(PathBuf::from(&args[i]));
        } else {
            bail!("usage: shara2e7 extract-notes [--force] [--allow-partial] <in> [-o <out.txt>]");
        }
        i += 1;
    }
    let input = input
        .context("usage: shara2e7 extract-notes [--force] [--allow-partial] <in> [-o <out.txt>]")?;
    let data = read_bounded(&input)?;
    let deck = shara2e7_core::open(&data)?;
    if let Some(target) = output {
        ensure!(
            !same_file_identity(&input, &target),
            "refusing to overwrite input presentation"
        );
        ensure!(
            force || !target.exists(),
            "destination file already exists (pass --force to overwrite)"
        );
        let parent = target
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let stem = target
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("notes.txt");
        let pid = std::process::id();
        let existing_perms = if force {
            fs::metadata(&target).ok().map(|m| m.permissions())
        } else {
            None
        };
        let mut created: Option<(PathBuf, File)> = None;
        for attempt in 0u32..64 {
            let candidate = parent.join(format!(".{stem}.tmp.{pid}.{attempt}"));
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            match opts.open(&candidate) {
                Ok(file) => {
                    created = Some((candidate, file));
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err).context("create temporary notes file"),
            }
        }
        let Some((temp, file)) = created else {
            bail!("failed to allocate unique temporary notes file");
        };
        let mut bw = BufWriter::new(file);
        if let Err(err) = stream_notes_to(&deck, allow_partial, &mut bw) {
            drop(bw);
            let _ = fs::remove_file(&temp);
            return Err(err);
        }
        let file = match bw.into_inner() {
            Ok(f) => f,
            Err(err) => {
                let _ = fs::remove_file(&temp);
                return Err(err.into_error().into());
            }
        };
        let sync_res = (|| -> std::io::Result<()> {
            if let Some(perms) = existing_perms {
                file.set_permissions(perms)?;
            }
            file.sync_all()
        })();
        if let Err(err) = sync_res {
            drop(file);
            let _ = fs::remove_file(&temp);
            return Err(err.into());
        }
        drop(file);
        if force {
            if let Err(err) = fs::rename(&temp, &target) {
                let _ = fs::remove_file(&temp);
                return Err(err).context("commit notes file");
            }
        } else {
            let link_res = fs::hard_link(&temp, &target);
            let _ = fs::remove_file(&temp);
            match link_res {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    bail!("destination file already exists (pass --force to overwrite)");
                }
                Err(err) => return Err(err).context("commit notes file without overwrite"),
            }
        }
        #[cfg(unix)]
        {
            File::open(parent)
                .and_then(|dir| dir.sync_all())
                .context("sync parent directory")?;
        }
    } else {
        let stdout = std::io::stdout();
        let handle = stdout.lock();
        stream_notes_to(&deck, allow_partial, BufWriter::new(handle))?;
    }
    Ok(())
}

fn run_cli_info(args: &[OsString]) -> Result<()> {
    let input = args
        .first()
        .map(PathBuf::from)
        .context("usage: shara2e7 info <input.pptx|input.odp>")?;
    let data = read_bounded(&input)?;
    let deck = shara2e7_core::open(&data)?;
    let open_truncated = deck.any_truncated();
    let mut slides_truncated = 0usize;
    for i in 0..deck.len() {
        if deck.slide(i).is_some_and(|s| s.truncated) {
            slides_truncated += 1;
        }
    }
    let hidden = (0..deck.len()).filter(|&i| deck.is_hidden(i)).count();
    println!(
        "slides={} hidden={} open_truncated={} slides_truncated={} any_truncated={}",
        deck.len(),
        hidden,
        open_truncated,
        slides_truncated,
        deck.any_truncated()
    );
    Ok(())
}

fn run_editor(args: &[OsString], view: Option<&str>, failed: bool) -> Result<()> {
    ensure!(args.len() <= 1, "usage: shara2e7 edit [FILE]");
    let source = args.first().map(PathBuf::from);
    let (session, flattened) = if let Some(path) = &source {
        let deck = shara2e7_core::open(&read_bounded(path)?)?;
        shara2e7_slint::import_deck(&deck)?
    } else {
        (DeckSession::new_blank(SlideAspect::Widescreen16x9)?, false)
    };
    let ui = shara2e7_slint::editor(session, source)?;
    ui.set_flattened(flattened);
    if let Some(data) = view {
        shara2e7_slint::update::resume_editor(&ui, data)
    }
    if failed {
        ui.set_error("Could not reopen the presentation after the update.".into())
    }
    // The window outlives the terminal the app was started from.
    console::detach();
    ui.run()?;
    Ok(())
}

fn main() -> ExitCode {
    console::attach();
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    // The commands of the terminal open no window: their errors go to
    // standard error alone.
    let terminal = matches!(
        args.first().and_then(|a| a.to_str()),
        Some("new" | "extract-notes" | "info")
    );
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let message = format!("{error:#}");
            if terminal {
                eprintln!("{message}");
            } else {
                console::fail(APP, &message);
            }
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<OsString>) -> Result<()> {
    shara2e7_slint::document_fonts()?;
    let empty = args.is_empty() || (args.len() == 1 && (args[0] == "edit" || args[0] == "--edit"));
    let (resume, failed) = maktab_kit::update::reopen::plain_start(
        &args,
        shara2e7_slint::update::default_update_config,
    );
    if let Some((path, data)) = resume {
        if !shara2e7_slint::update::valid_restart_view(&data) {
            return run_editor(&[], None, true);
        }
        let args = vec![path.into_os_string()];
        let opened = if shara2e7_slint::update::editor_request(&data) {
            run_editor(&args, Some(&data), false)
        } else {
            run_viewer(args, Some(&data))
        };
        return opened.or_else(|_| run_editor(&[], None, true));
    }
    if empty {
        return run_editor(&[], None, failed);
    }
    if let Some(cmd) = args.first().and_then(|a| a.to_str()) {
        if matches!(cmd, "edit" | "--edit") {
            return run_editor(&args[1..], None, false);
        }
        if cmd == "new" {
            return run_cli_new(&args[1..]);
        }
        if cmd == "extract-notes" {
            return run_cli_extract_notes(&args[1..]);
        }
        if cmd == "info" {
            return run_cli_info(&args[1..]);
        }
    }
    run_viewer(args, None)
}
fn run_viewer(args: Vec<OsString>, view: Option<&str>) -> Result<()> {
    let mut iter = args.into_iter();
    let path = iter
        .next()
        .map(PathBuf::from)
        .context("usage: shara2e7 FILE [snapshot.png]")?;
    let data = read_bounded(&path)?;
    let deck = shara2e7_core::open(&data)?;
    let ui = shara2e7_slint::viewer(deck)?;
    if let Some(name) = path.file_name() {
        ui.set_document_name(name.to_string_lossy().as_ref().into());
    }
    ui.set_document_path(path.to_string_lossy().as_ref().into());
    if let Some(data) = view {
        shara2e7_slint::update::resume_viewer(&ui, data)
    }
    ui.on_link(|url| eprintln!("Link (not opened): {url:?}"));
    let timer = slint::Timer::default();
    let result = std::rc::Rc::new(std::cell::RefCell::new(Ok(())));
    let picture = iter.next();
    if picture.is_none() {
        // The window outlives the terminal the app was started from. A
        // snapshot is a command of the terminal, and stays with it.
        console::detach();
    }
    if let Some(path) = picture {
        let weak = ui.as_weak();
        let output = result.clone();
        let started = std::time::Instant::now();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(100),
            move || {
                let Some(ui) = weak.upgrade() else { return };
                let ready = ui.get_frame().size().width > 0
                    && (0..ui.get_count().min(5)).all(|i| ui.invoke_thumbnail(i).size().width > 0);
                if !ready && ui.get_error().is_empty() && started.elapsed().as_secs() < 30 {
                    return;
                }
                *output.borrow_mut() = if ready {
                    snapshot(&ui, &path)
                } else {
                    Err(anyhow::anyhow!("snapshot unavailable: {}", ui.get_error()))
                };
                let _ = ui.hide();
            },
        );
    }
    ui.run()?;
    timer.stop();
    result.replace(Ok(()))?;
    Ok(())
}
fn snapshot(ui: &shara2e7_slint::ViewerWindow, path: &std::ffi::OsStr) -> Result<()> {
    let shot = ui.window().take_snapshot()?;
    image::save_buffer(
        std::path::Path::new(path),
        shot.as_bytes(),
        shot.width(),
        shot.height(),
        image::ColorType::Rgba8,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_new_and_extract_notes_roundtrip_and_safety() {
        let dir = std::env::temp_dir().join(format!("shara2e7-cli-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let pptx = dir.join("deck.pptx");
        let notes_out = dir.join("notes.txt");
        let _ = fs::remove_file(&pptx);
        let _ = fs::remove_file(&notes_out);
        // Unknown flag rejected cleanly.
        assert!(
            run_cli_new(&[OsString::from("--unknown"), pptx.as_os_str().to_os_string()]).is_err()
        );
        run_cli_new(&[
            OsString::from("--rtl"),
            OsString::from("--aspect=16:9"),
            pptx.as_os_str().to_os_string(),
        ])
        .unwrap();
        // Existing file refused without --force.
        assert!(run_cli_new(&[pptx.as_os_str().to_os_string()]).is_err());

        let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        session.set_slide_notes(0, "ملاحظة اختبار".into()).unwrap();
        save_pptx_atomic(&session, &pptx, None, true).unwrap();

        // Refuses to clobber input presentation even with --force.
        assert!(
            run_cli_extract_notes(&[
                OsString::from("--force"),
                pptx.as_os_str().to_os_string(),
                OsString::from("-o"),
                pptx.as_os_str().to_os_string(),
            ])
            .is_err()
        );

        run_cli_extract_notes(&[
            pptx.as_os_str().to_os_string(),
            OsString::from("-o"),
            notes_out.as_os_str().to_os_string(),
        ])
        .unwrap();
        let notes = fs::read_to_string(&notes_out).unwrap();
        assert!(notes.contains("ملاحظة اختبار"));
        let _ = fs::remove_file(&pptx);
        let _ = fs::remove_file(&notes_out);
        let _ = fs::remove_dir(&dir);
    }

    #[test]
    fn cli_new_rejects_destinations_inside_install_dir() {
        let root =
            std::env::temp_dir().join(format!("shara2e7-cli-install-guard-{}", std::process::id()));
        let install_dir = root.join("Shara2e7");
        let safe_dir = root.join("Documents");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&install_dir).unwrap();
        fs::create_dir_all(&safe_dir).unwrap();

        let direct = install_dir.join("Presentation.pptx");
        let err =
            run_cli_new_with_install_dir(&[direct.as_os_str().to_os_string()], Some(&install_dir))
                .unwrap_err();
        let msg = format!("{err:#}");
        assert!(msg.contains("installation folder"));
        assert!(msg.contains("مجلد تثبيت التطبيق"));
        assert!(!direct.exists());

        // Traversal via non-existent child back into install_dir is also rejected.
        let traversal = install_dir.join("missing").join("..").join("nested.pptx");
        assert!(
            run_cli_new_with_install_dir(
                &[traversal.as_os_str().to_os_string()],
                Some(&install_dir),
            )
            .is_err()
        );
        assert!(!install_dir.join("nested.pptx").exists());

        // Destination outside install_dir succeeds cleanly.
        let ok_path = safe_dir.join("Safe.pptx");
        run_cli_new_with_install_dir(&[ok_path.as_os_str().to_os_string()], Some(&install_dir))
            .unwrap();
        assert!(ok_path.is_file());

        // A symlink inside install_dir pointing to an outside file MUST still be rejected
        // even with --force, so atomic rename never replaces the symlink with a file inside
        // install_dir.
        let link_in_install = install_dir.join("link-to-safe.pptx");
        #[cfg(unix)]
        let symlink_res = std::os::unix::fs::symlink(&ok_path, &link_in_install);
        #[cfg(windows)]
        let symlink_res = std::os::windows::fs::symlink_file(&ok_path, &link_in_install);
        match symlink_res {
            Ok(()) => {
                assert!(
                    run_cli_new_with_install_dir(
                        &[
                            OsString::from("--force"),
                            link_in_install.as_os_str().to_os_string(),
                        ],
                        Some(&install_dir),
                    )
                    .is_err()
                );
                assert!(
                    fs::symlink_metadata(&link_in_install)
                        .unwrap()
                        .file_type()
                        .is_symlink()
                );
            }
            #[cfg(windows)]
            Err(err)
                if err.kind() == std::io::ErrorKind::PermissionDenied
                    || err.raw_os_error() == Some(1314) => {}
            Err(err) => panic!("unexpected error creating symlink in CLI test: {err}"),
        }

        let _ = fs::remove_dir_all(&root);
    }
}
