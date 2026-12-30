// SPDX-License-Identifier: MPL-2.0
// A GUI program on Windows: starting it from the Start menu opens no console
// window. `console` keeps the command line and the errors working.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
mod hub;
use anyhow::{Context, Result, bail, ensure};
use maktab_kit::{
    console,
    update::{UpdateConfig, UpdateError},
};
use shara2e7_core::DeckFormat;
use shara2e7_core::edit::{DeckSession, SlideAspect, SlideLayoutKind};
use shara2e7_core::write::{
    same_file_identity, save_deck_atomic, write_bytes_atomic, write_deck_bytes,
};
use shara2e7_slint::EditorWindow;
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
    time::{Duration, Instant},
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
    const USAGE: &str = "usage: shara2e7 new [--rtl|--ltr] [--force] [--aspect=16:9|4:3] [--format=pptx|odp|fodp|otp|md] [--template=pitch|report|roadmap|lesson|product|quarter] [--] <out.pptx|out.odp|out.fodp|out.otp|out.md> / الاستخدام: shara2e7 new ... <المسار>";
    let mut rtl = false;
    let mut force = false;
    let mut template = None;
    let mut explicit_format: Option<DeckFormat> = None;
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
                Some(s) if s.starts_with("--format=") => {
                    let fmt = DeckFormat::from_extension(&s[9..])
                        .filter(|f| !matches!(f, DeckFormat::Ppt | DeckFormat::Pptm))
                        .context("unsupported format (expected pptx, odp, fodp, otp, or md) / صيغة غير مدعومة")?;
                    explicit_format = Some(fmt);
                    continue;
                }
                Some(s) if s.starts_with("--template=") => {
                    template = Some(
                        shara2e7_core::edit::themes::TEMPLATES
                            .iter()
                            .position(|name| *name == &s[11..])
                            .context("unknown template / قالب غير معروف")?,
                    );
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
                    bail!("{USAGE}");
                }
                _ => {}
            }
        }
        if out.is_none() {
            out = Some(PathBuf::from(arg));
        } else {
            bail!("{USAGE}");
        }
    }
    let mut out = out.context(USAGE)?;
    let format = match explicit_format {
        Some(fmt) => {
            if out.extension().is_none() {
                out.set_extension(fmt.extension());
            }
            fmt
        }
        None => match out.extension().and_then(|e| e.to_str()) {
            Some(ext) => DeckFormat::from_extension(ext)
                .filter(|f| !matches!(f, DeckFormat::Ppt | DeckFormat::Pptm))
                .context("unsupported output format (expected .pptx, .odp, .fodp, .otp, or .md) / صيغة ملف غير مدعومة")?,
            None => {
                let fmt = shara2e7_slint::default_format().deck_format();
                out.set_extension(fmt.extension());
                fmt
            }
        },
    };
    if let Some(dir) = install_dir
        && shara2e7_slint::update::is_inside_install_dir(&out, dir)
    {
        bail!(
            "cannot create presentation inside the application installation folder ({}) because updates replace it; choose another folder such as Documents. / لا يمكن إنشاء عرض تقديمي داخل مجلد تثبيت التطبيق لأن التحديثات تستبدله؛ اختر مجلدًا آخر مثل المستندات.",
            dir.display()
        );
    }
    let mut session = match template {
        Some(i) => DeckSession::from_template(aspect, i, rtl)?,
        None => DeckSession::new_with_layout(aspect, SlideLayoutKind::Title, rtl)?,
    };
    session.set_source_format(Some(format));
    save_deck_atomic(&session, format, &out, None, force)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CliExportFormat {
    Deck(DeckFormat),
    Svg,
    Pdf,
}

impl CliExportFormat {
    fn parse(value: &str) -> Option<Self> {
        let lower = value.trim().trim_start_matches('.').to_ascii_lowercase();
        match lower.as_str() {
            "svg" => Some(Self::Svg),
            "pdf" => Some(Self::Pdf),
            _ => DeckFormat::from_extension(&lower)
                .filter(|f| !matches!(f, DeckFormat::Ppt | DeckFormat::Pptm))
                .map(Self::Deck),
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Deck(f) => f.extension(),
            Self::Svg => "svg",
            Self::Pdf => "pdf",
        }
    }
}

fn run_cli_export(args: &[OsString]) -> Result<()> {
    let install_dir = shara2e7_slint::update::managed_install_dir();
    run_cli_export_with_install_dir(args, install_dir.as_deref())
}

fn run_cli_export_with_install_dir(args: &[OsString], install_dir: Option<&Path>) -> Result<()> {
    const USAGE: &str = "usage: shara2e7 export [--force] [--slide=<1-based>] [--format=pptx|odp|fodp|otp|md|svg|pdf] <in> -o <out> / الاستخدام: shara2e7 export [--force] [--slide=<رقم>] [--format=...] <المدخل> -o <المخرج>";
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut force = false;
    let mut slide_one_based: Option<usize> = None;
    let mut explicit_format: Option<CliExportFormat> = None;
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
                Some("-o") | Some("--output") => {
                    i += 1;
                    let val = args
                        .get(i)
                        .context("missing value for -o/--output / قيمة المسار مفقودة")?;
                    output = Some(PathBuf::from(val));
                    i += 1;
                    continue;
                }
                Some(s) if s.starts_with("--slide=") => {
                    let num: usize = s[8..]
                        .parse()
                        .context("invalid --slide number / رقم شريحة غير صالح")?;
                    ensure!(num >= 1, "slide index is 1-based / ترقيم الشرائح يبدأ من 1");
                    slide_one_based = Some(num);
                    i += 1;
                    continue;
                }
                Some(s) if s.starts_with("--format=") => {
                    explicit_format = Some(
                        CliExportFormat::parse(&s[9..]).context(
                            "unsupported export format (expected pptx, odp, fodp, otp, md, svg, or pdf) / صيغة تصدير غير مدعومة",
                        )?,
                    );
                    i += 1;
                    continue;
                }
                Some(s) if s.starts_with('-') => {
                    bail!("{USAGE}");
                }
                _ => {}
            }
        }
        if input.is_none() {
            input = Some(PathBuf::from(&args[i]));
        } else if output.is_none() {
            output = Some(PathBuf::from(&args[i]));
        } else {
            bail!("{USAGE}");
        }
        i += 1;
    }

    let input = input.context(USAGE)?;
    let mut target = output.context(USAGE)?;
    let format = match explicit_format {
        Some(fmt) => {
            if target.extension().is_none() {
                target.set_extension(fmt.extension());
            }
            fmt
        }
        None => CliExportFormat::parse(
            target
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default(),
        )
        .context(
            "unsupported export format (expected .pptx, .odp, .fodp, .otp, .md, .svg, or .pdf) / صيغة التصدير غير مدعومة",
        )?,
    };

    if let Some(dir) = install_dir
        && shara2e7_slint::update::is_inside_install_dir(&target, dir)
    {
        bail!(
            "cannot export presentation inside the application installation folder ({}) because updates replace it; choose another folder such as Documents. / لا يمكن تصدير العرض داخل مجلد تثبيت التطبيق لأن التحديثات تستبدله؛ اختر مجلدًا آخر مثل المستندات.",
            dir.display()
        );
    }
    ensure!(
        !same_file_identity(&input, &target),
        "refusing to overwrite input presentation / لا يمكن الكتابة فوق ملف الإدخال نفسه"
    );

    let data = read_bounded(&input)?;
    let deck = shara2e7_slint::open_presentation_bytes(Some(&input), &data)?;
    let bytes = match format {
        CliExportFormat::Svg => {
            let idx = slide_one_based.unwrap_or(1) - 1;
            let slide = deck
                .slide(idx)
                .context("slide index out of range / رقم الشريحة خارج النطاق")?;
            shara2e7_slint::export_slide_svg_bytes(&slide)?
        }
        CliExportFormat::Pdf => {
            let title = input
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Presentation".into());
            shara2e7_slint::export_deck_pdf_bytes(&deck, &title, false)?
        }
        CliExportFormat::Deck(deck_fmt) => {
            let (session, _) = shara2e7_slint::import_deck(&deck)?;
            write_deck_bytes(&session, deck_fmt, None)?
        }
    };
    write_bytes_atomic(&bytes, &target, Some(&input), force)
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
    let deck = shara2e7_slint::open_presentation_bytes(Some(&input), &data)?;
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
            let published = shara2e7_core::new_name::publish(&temp, &target);
            if published.is_err() {
                let _ = fs::remove_file(&temp);
            }
            match published {
                Ok(()) => {}
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    bail!("destination file already exists (pass --force to overwrite)");
                }
                Err(err) => return Err(err).context("commit notes file without overwrite"),
            }
        }
        #[cfg(unix)]
        {
            // The file is there, also on a drive that cannot flush a folder.
            let _ = File::open(parent).and_then(|dir| dir.sync_all());
        }
    } else {
        let stdout = std::io::stdout();
        let handle = stdout.lock();
        stream_notes_to(&deck, allow_partial, BufWriter::new(handle))?;
    }
    Ok(())
}

fn run_cli_info(args: &[OsString]) -> Result<()> {
    let input = args.first().map(PathBuf::from).context(
        "usage: shara2e7 info <input.pptx|input.odp|input.fodp|input.otp|input.md|input.ppt> / الاستخدام: shara2e7 info <الملف>",
    )?;
    let data = read_bounded(&input)?;
    let deck = shara2e7_slint::open_presentation_bytes(Some(&input), &data)?;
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

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(mode) = shara2e7_core::hub::Mode::from_args(&args) {
        if !shara2e7_core::hub::parent::authenticated() {
            return ExitCode::FAILURE;
        }
        return hub::run(mode, std::io::stdin().lock(), std::io::stdout().lock());
    }
    console::attach();
    // The commands of the terminal open no window: their errors go to
    // standard error alone.
    let terminal = matches!(
        args.first().and_then(|a| a.to_str()),
        Some("new" | "extract-notes" | "info" | "export")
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

/// What the arguments ask for, once the terminal commands are done.
enum Start {
    Done,
    Window {
        ui: EditorWindow,
        file: Option<PathBuf>,
        picture: Option<PathBuf>,
    },
}

fn run(args: Vec<OsString>) -> Result<()> {
    let folder = shara2e7_slint::launch::data_folder();
    shara2e7_core::diagnostics::keep_logs_in(folder.as_ref().map(|folder| folder.join("logs")));
    shara2e7_slint::keep_unsaved_work_in(folder.map(|folder| folder.join("recovery")));
    match start(&args, shara2e7_slint::update::default_update_config)? {
        Start::Done => Ok(()),
        Start::Window {
            ui,
            file,
            picture: None,
        } => {
            // The window outlives the terminal the app was started from. A
            // snapshot is a command of the terminal, and stays with it.
            console::detach();
            let folder = shara2e7_slint::launch::data_folder();
            shara2e7_slint::launch::remember_files(&ui, file.as_deref(), folder);
            ui.set_app_menu(cfg!(target_os = "macos"));
            shara2e7_slint::leaving::hear_the_end(&ui);
            let run = ui.run();
            shara2e7_slint::keep_last_copy(&ui);
            run?;
            Ok(())
        }
        Start::Window {
            ui,
            picture: Some(path),
            ..
        } => run_snapshot(&ui, path),
    }
}

fn start(
    args: &[OsString],
    updates: impl FnOnce() -> Result<UpdateConfig, UpdateError>,
) -> Result<Start> {
    shara2e7_slint::document_fonts()?;
    let rest = args.get(1..).unwrap_or_default();
    let (source, picture) = match args.first().and_then(|a| a.to_str()) {
        // Another window of the app started this one.
        _ if let (true, files) = shara2e7_slint::launch::from_window(args) => {
            ensure!(files.len() <= 1, "usage: shara2e7 [FILE]");
            (files.first(), None)
        }
        Some("new") => return run_cli_new(rest).map(|()| Start::Done),
        Some("export") => return run_cli_export(rest).map(|()| Start::Done),
        Some("extract-notes") => return run_cli_extract_notes(rest).map(|()| Start::Done),
        Some("info") => return run_cli_info(rest).map(|()| Start::Done),
        Some("edit" | "--edit") => {
            ensure!(rest.len() <= 1, "usage: shara2e7 edit [FILE]");
            (rest.first(), None)
        }
        _ => {
            // Two presentations dropped on the icon also arrive as two
            // arguments: only a .png is ever written.
            ensure!(
                rest.len() <= 1
                    && rest.iter().all(|p| {
                        Path::new(p)
                            .extension()
                            .is_some_and(|e| e.eq_ignore_ascii_case("png"))
                    }),
                "usage: shara2e7 [FILE [snapshot.png]]"
            );
            (args.first(), rest.first())
        }
    };
    let file = source.map(PathBuf::from);
    if let (Some(file), Some(picture)) = (&file, picture) {
        ensure!(
            !same_file_identity(file, Path::new(picture)),
            "the picture would replace the presentation"
        );
    }
    shara2e7_core::use_installed_fonts();
    if picture.is_some() {
        shara2e7_slint::keep_no_unsaved_work();
        shara2e7_core::wait_for_fonts();
    }
    let ui = shara2e7_slint::reopen::start_window(args, file.clone(), updates, None)?;
    Ok(Start::Window {
        // One that could not be read is no recent file.
        file: file.filter(|_| !ui.get_document_path().is_empty()),
        ui,
        picture: picture.map(PathBuf::from),
    })
}

/// The slides are drawn and the import has ended, one way or the other.
fn settled(ui: &EditorWindow) -> bool {
    ui.get_frame().size().width > 0
        && (!ui.get_read_only() || ui.get_read_only_reason() != 0)
        && (0..ui.get_count().min(5)).all(|i| ui.invoke_thumbnail(i).size().width > 0)
}

fn run_snapshot(ui: &EditorWindow, path: PathBuf) -> Result<()> {
    let timer = slint::Timer::default();
    let result = Rc::new(RefCell::new(Ok(())));
    let weak = ui.as_weak();
    let output = result.clone();
    let started = Instant::now();
    timer.start(
        slint::TimerMode::Repeated,
        Duration::from_millis(100),
        move || {
            let Some(ui) = weak.upgrade() else { return };
            let ready = settled(&ui);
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
    ui.run()?;
    timer.stop();
    result.replace(Ok(()))
}

fn snapshot(ui: &EditorWindow, path: &Path) -> Result<()> {
    let shot = ui.window().take_snapshot()?;
    image::save_buffer(
        path,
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
    use shara2e7_core::write::save_pptx_atomic;

    #[test]
    fn cli_new_and_extract_notes_roundtrip_and_safety() {
        // CI runs this again on USB sticks.
        let place = std::env::var_os("STICK_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = place.join(format!("shara2e7-cli-test-{}", std::process::id()));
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

    /// The tests never look for what an update left on this computer.
    fn no_updates() -> Result<UpdateConfig, UpdateError> {
        Err(UpdateError::Cancelled)
    }

    /// The window of a start of the app, as the shortcut, a double-click or
    /// an old `edit` shortcut starts it.
    fn window(args: &[&std::ffi::OsStr]) -> EditorWindow {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        match start(&args, no_updates).unwrap() {
            Start::Window { ui, picture, .. } => {
                assert!(picture.is_none());
                ui
            }
            Start::Done => panic!("no window"),
        }
    }

    #[test]
    fn the_shortcut_opens_the_editor_on_a_blank_presentation() {
        i_slint_backend_testing::init_no_event_loop();
        for args in [&[][..], &["edit".as_ref()], &["--edit".as_ref()]] {
            let ui = window(args);
            assert!(ui.get_document_name().is_empty());
            assert_eq!(ui.get_count(), 1);
            assert!(!ui.get_read_only() && !ui.get_dirty());
        }
    }

    #[test]
    fn an_opened_file_opens_the_editor_on_it() {
        i_slint_backend_testing::init_no_event_loop();
        let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs");
        for (name, slides) in [("Tideline.pptx", 6), ("arabic.odp", 3)] {
            let file = docs.join(name);
            for args in [
                &[file.as_os_str()][..],
                &["edit".as_ref(), file.as_os_str()],
            ] {
                let ui = window(args);
                assert_eq!(ui.get_document_name(), name);
                assert_eq!(ui.get_document_path(), file.to_string_lossy().as_ref());
                assert_eq!(ui.get_count(), slides);
                assert!(!ui.get_dirty());
            }
        }
    }

    #[test]
    fn a_window_opened_from_another_follows_the_shared_settings() {
        use maktab_kit::settings;
        use maktab_kit::shared::{Choices, Language, Theme};
        i_slint_backend_testing::init_no_event_loop();
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/Tideline.pptx");
        // The second flag is that of a window from before the shared settings.
        for flag in ["--window", "--window=ar-light"] {
            let blank = window(&[flag.as_ref()]);
            assert!(blank.get_document_name().is_empty() && !blank.get_dirty());
            assert_eq!(blank.get_count(), 1);
            let opened = window(&[flag.as_ref(), file.as_os_str()]);
            assert_eq!(opened.get_document_name(), "Tideline.pptx");
            for (language, theme, rtl, dark) in [
                (Language::English, Theme::Dark, false, true),
                (Language::Arabic, Theme::Light, true, false),
            ] {
                settings::change(Choices {
                    language: Some(language),
                    theme: Some(theme),
                    ..Choices::default()
                });
                let later = window(&[flag.as_ref()]);
                for ui in [&blank, &opened, &later] {
                    assert_eq!((ui.get_ui_rtl(), ui.get_dark()), (rtl, dark));
                }
            }
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_still_gives_a_window_that_says_so() {
        i_slint_backend_testing::init_no_event_loop();
        let path = std::env::temp_dir().join(format!("locked-{}.pptx", std::process::id()));
        // How a password-protected Office file begins.
        fs::write(&path, [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]).unwrap();
        let name = path.file_name().unwrap().to_string_lossy();
        let file = path.clone().into_os_string();
        // From another window, from the desktop, and from an old shortcut.
        let starts = [
            vec!["--window".into(), file.clone()],
            vec![file.clone()],
            vec!["edit".into(), file.clone()],
        ]
        .map(|args| start(&args, no_updates));
        let picture = start(&[file, "shot.png".into()], no_updates);
        fs::remove_file(&path).unwrap();
        for started in starts {
            let Start::Window { ui, file, .. } = started.expect("a window, not a silent exit")
            else {
                panic!("no window")
            };
            assert!(file.is_none() && ui.get_document_name().is_empty());
            assert_eq!(ui.get_unread_document(), &*name);
            assert!(!ui.get_dirty() && !ui.get_read_only());
        }
        assert!(picture.is_err(), "a command of the terminal just fails");
    }

    /// Neither one that cannot be read nor one that opens is replaced by its
    /// own picture, however its path is written.
    #[test]
    fn a_picture_never_replaces_the_presentation() {
        i_slint_backend_testing::init_no_event_loop();
        let dir = std::env::temp_dir().join(format!("shara2e7-picture-{}", std::process::id()));
        fs::create_dir_all(dir.join("in")).unwrap();
        let file = dir.join("pic.png");
        let deck = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/Tideline.pptx");
        for bytes in [b"a picture".to_vec(), fs::read(deck).unwrap()] {
            fs::write(&file, bytes).unwrap();
            for picture in [file.clone(), dir.join("in/../pic.png")] {
                let args = [file.clone().into(), picture.into()];
                let error = start(&args, no_updates).err().expect("refused");
                assert!(error.to_string().contains("would replace"), "{error}");
            }
        }
        fs::remove_dir_all(&dir).unwrap();
        // Nor is there a picture of a file that is not there.
        let args = [file.clone().into(), file.into()];
        assert!(start(&args, no_updates).is_err());
    }

    #[test]
    fn every_way_to_open_a_window_reads_this_computers_fonts() {
        const WAY: &str = "SHARA2E7_TEST_WAY";
        let deck = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs/Tideline.pptx");
        let deck = deck.into_os_string();
        let ways: [Vec<OsString>; 6] = [
            // A plain start, and a window reopened after an update.
            vec![],
            // New.
            vec!["--window".into()],
            // Open, and the recent files.
            vec!["--window".into(), deck.clone()],
            vec![deck.clone()],
            vec!["edit".into()],
            vec!["edit".into(), deck],
        ];
        // The fonts are read once in a process, so each way has its own.
        let Some(way) = std::env::var_os(WAY) else {
            for (i, way) in ways.iter().enumerate() {
                let status = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "tests::every_way_to_open_a_window_reads_this_computers_fonts",
                    ])
                    .env(WAY, i.to_string())
                    .status()
                    .unwrap();
                assert!(status.success(), "{way:?}");
            }
            return;
        };
        i_slint_backend_testing::init_no_event_loop();
        let way: usize = way.to_str().unwrap().parse().unwrap();
        let _window = start(&ways[way], no_updates).unwrap();
        // Only the first request in a process is served. If this one is,
        // `start` never asked for the fonts.
        let (asked, answer) = std::sync::mpsc::channel();
        shara2e7_core::use_fonts_of(move || {
            asked.send(()).unwrap();
            std::env::temp_dir().join("no-fonts-here")
        });
        shara2e7_core::wait_for_fonts();
        assert!(answer.try_recv().is_err(), "start did not read the fonts");
    }

    #[test]
    fn a_second_argument_is_never_a_presentation_to_overwrite() {
        let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs");
        let deck = docs.join("english.odp").into_os_string();
        let other = docs.join("arabic.odp").into_os_string();
        assert!(start(&[deck.clone(), other], no_updates).is_err());
        i_slint_backend_testing::init_no_event_loop();
        let Start::Window { picture, .. } = start(&[deck, "shot.png".into()], no_updates).unwrap()
        else {
            panic!("no window")
        };
        assert_eq!(picture.unwrap(), Path::new("shot.png"));
    }

    #[test]
    fn cli_new_info_extract_notes_and_export_support_all_open_formats_svg_and_pdf() {
        use shara2e7_slint::{DefaultFormat, set_default_format};

        shara2e7_slint::document_fonts().unwrap();
        let root =
            std::env::temp_dir().join(format!("shara2e7-cli-open-formats-{}", std::process::id()));
        let install_dir = root.join("InstallDir");
        let work_dir = root.join("Work");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&install_dir).unwrap();
        fs::create_dir_all(&work_dir).unwrap();

        // `shara2e7 new` creates .odp, .fodp, .otp, and .md directly by extension.
        for (file, expected_fmt) in [
            ("created.odp", DeckFormat::Odp),
            ("created.fodp", DeckFormat::Fodp),
            ("created.otp", DeckFormat::Otp),
            ("created.md", DeckFormat::Markdown),
        ] {
            let target = work_dir.join(file);
            run_cli_new_with_install_dir(
                &[
                    OsString::from("--rtl"),
                    OsString::from("--template=pitch"),
                    target.as_os_str().to_os_string(),
                ],
                Some(&install_dir),
            )
            .unwrap();
            let raw = fs::read(&target).unwrap();
            let deck = shara2e7_slint::open_presentation_bytes(Some(&target), &raw).unwrap();
            assert_eq!(deck.source_format(), Some(expected_fmt));
            assert_eq!(deck.len(), 3);
            run_cli_info(&[target.as_os_str().to_os_string()]).unwrap();
        }

        // Extensionless `shara2e7 new` honors the Default Presentation Format preference.
        set_default_format(DefaultFormat::Odp);
        let stem_only = work_dir.join("defaulted_deck");
        run_cli_new_with_install_dir(&[stem_only.as_os_str().to_os_string()], Some(&install_dir))
            .unwrap();
        let defaulted_odp = work_dir.join("defaulted_deck.odp");
        assert!(defaulted_odp.is_file());
        set_default_format(DefaultFormat::Pptx);

        // `shara2e7 extract-notes` works on Markdown and Flat ODF decks.
        let md_source = work_dir.join("notes_deck.md");
        fs::write(
            &md_source,
            "# شريحة ماركداون\n\n- عنصر أول\n\n> ملاحظة من ملف ماركداون\n",
        )
        .unwrap();
        let notes_txt = work_dir.join("md_notes.txt");
        run_cli_extract_notes(&[
            md_source.as_os_str().to_os_string(),
            OsString::from("-o"),
            notes_txt.as_os_str().to_os_string(),
        ])
        .unwrap();
        assert!(
            fs::read_to_string(notes_txt)
                .unwrap()
                .contains("ملاحظة من ملف ماركداون")
        );

        // `shara2e7 export` converts across .odp, .fodp, .otp, .md, .pptx, .svg, and .pdf.
        for (out_name, check_fmt) in [
            ("exported.odp", Some(DeckFormat::Odp)),
            ("exported.fodp", Some(DeckFormat::Fodp)),
            ("exported.otp", Some(DeckFormat::Otp)),
            ("exported.md", Some(DeckFormat::Markdown)),
            ("exported.pptx", Some(DeckFormat::Pptx)),
            ("exported.svg", None),
            ("exported.pdf", None),
        ] {
            let out_path = work_dir.join(out_name);
            run_cli_export_with_install_dir(
                &[
                    md_source.as_os_str().to_os_string(),
                    OsString::from("-o"),
                    out_path.as_os_str().to_os_string(),
                ],
                Some(&install_dir),
            )
            .unwrap();
            let bytes = fs::read(&out_path).unwrap();
            if let Some(fmt) = check_fmt {
                let deck =
                    shara2e7_slint::open_presentation_bytes(Some(&out_path), &bytes).unwrap();
                assert_eq!(deck.source_format(), Some(fmt));
            } else if out_name.ends_with(".svg") {
                assert!(bytes.starts_with(b"<svg"));
            } else if out_name.ends_with(".pdf") {
                assert!(bytes.starts_with(b"%PDF-"));
            }
        }

        // `shara2e7 export` refuses overwriting input or writing inside install_dir.
        assert!(
            run_cli_export_with_install_dir(
                &[
                    OsString::from("--force"),
                    md_source.as_os_str().to_os_string(),
                    OsString::from("-o"),
                    md_source.as_os_str().to_os_string(),
                ],
                Some(&install_dir),
            )
            .is_err()
        );
        let inside_install = install_dir.join("bad.odp");
        assert!(
            run_cli_export_with_install_dir(
                &[
                    md_source.as_os_str().to_os_string(),
                    OsString::from("-o"),
                    inside_install.as_os_str().to_os_string(),
                ],
                Some(&install_dir),
            )
            .is_err()
        );

        let _ = fs::remove_dir_all(root);
    }
}
