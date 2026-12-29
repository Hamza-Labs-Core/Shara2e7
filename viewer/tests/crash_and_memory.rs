// SPDX-License-Identifier: MPL-2.0
//! End-to-end Debug & Release crash detection and resident-memory range verification
//! for the real `shara2e7` executable and headless `EditorWindow` presentation lifecycle.

use shara2e7_core::{
    DeckFormat,
    diagnostics::{self, Event as DiagnosticEvent},
};
use shara2e7_slint::{
    Command, DefaultFormat, image as render_slide_image, open_editor, open_presentation_bytes,
    set_default_format,
};
use slint::ComponentHandle;
use std::{
    ffi::OsStr,
    fs::{self, OpenOptions},
    io::Write as _,
    path::{Path, PathBuf},
    process::{Command as ProcessCommand, Output, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const EXE: &str = env!("CARGO_BIN_EXE_shara2e7");
const MIB: u64 = 1024 * 1024;
const PROFILE: &str = if cfg!(debug_assertions) {
    "debug"
} else {
    "release"
};

const MIN_VALID_RSS_BYTES: u64 = MIB;
const MAX_CLI_PEAK_BYTES: u64 = if cfg!(debug_assertions) {
    350 * MIB
} else {
    250 * MIB
};
const MAX_UI_PEAK_BYTES: u64 = if cfg!(debug_assertions) {
    450 * MIB
} else {
    320 * MIB
};
const MAX_CYCLE_GROWTH_BYTES: u64 = if cfg!(debug_assertions) {
    96 * MIB
} else {
    64 * MIB
};

#[cfg(target_os = "linux")]
mod os_mem {
    use std::{fs, process::Child};

    pub const OS_LABEL: &str = "Linux";

    #[repr(C)]
    struct TimeVal {
        _tv_sec: i64,
        _tv_usec: i64,
    }

    #[repr(C)]
    struct RUsage {
        _ru_utime: TimeVal,
        _ru_stime: TimeVal,
        ru_maxrss: isize,
        _rest: [isize; 32],
    }

    unsafe extern "C" {
        fn getrusage(who: i32, usage: *mut RUsage) -> i32;
    }

    fn parse_proc_kib(status: &str, key: &str) -> Option<u64> {
        status.lines().find_map(|line| {
            let rest = line.strip_prefix(key)?.trim();
            let num = rest.split_whitespace().next()?;
            num.parse::<u64>().ok()
        })
    }

    pub fn sample_self_bytes() -> (u64, u64) {
        let status = fs::read_to_string("/proc/self/status").expect("read /proc/self/status");
        let rss_bytes = parse_proc_kib(&status, "VmRSS:")
            .expect("VmRSS in /proc/self/status")
            .saturating_mul(1024);
        let hwm_bytes = parse_proc_kib(&status, "VmHWM:")
            .unwrap_or(rss_bytes / 1024)
            .saturating_mul(1024)
            .max(rss_bytes);
        (rss_bytes, hwm_bytes)
    }

    pub fn child_peak_after_wait(_child: &Child) -> Option<u64> {
        None
    }

    pub fn accumulated_children_peak_bytes() -> u64 {
        let mut usage = RUsage {
            _ru_utime: TimeVal {
                _tv_sec: 0,
                _tv_usec: 0,
            },
            _ru_stime: TimeVal {
                _tv_sec: 0,
                _tv_usec: 0,
            },
            ru_maxrss: 0,
            _rest: [0; 32],
        };
        // SAFETY: `RUSAGE_CHILDREN` is `-1` on Linux and `usage` is a writable `RUsage` buffer
        // with trailing slack space. `ru_maxrss` is reported in KiB on Linux.
        let rc = unsafe { getrusage(-1, &mut usage) };
        assert_eq!(rc, 0, "getrusage(RUSAGE_CHILDREN) failed");
        u64::try_from(usage.ru_maxrss)
            .unwrap_or(0)
            .saturating_mul(1024)
    }
}

#[cfg(target_os = "macos")]
mod os_mem {
    use std::process::{Child, Command};

    pub const OS_LABEL: &str = "macOS";

    #[repr(C)]
    struct TimeVal {
        _tv_sec: i64,
        _tv_usec: i32,
        _pad: i32,
    }

    #[repr(C)]
    struct RUsage {
        _ru_utime: TimeVal,
        _ru_stime: TimeVal,
        ru_maxrss: isize,
        _rest: [isize; 32],
    }

    unsafe extern "C" {
        fn getrusage(who: i32, usage: *mut RUsage) -> i32;
    }

    fn rusage_maxrss_bytes(who: i32) -> u64 {
        let mut usage = RUsage {
            _ru_utime: TimeVal {
                _tv_sec: 0,
                _tv_usec: 0,
                _pad: 0,
            },
            _ru_stime: TimeVal {
                _tv_sec: 0,
                _tv_usec: 0,
                _pad: 0,
            },
            ru_maxrss: 0,
            _rest: [0; 32],
        };
        // SAFETY: `who` is `0` (`RUSAGE_SELF`) or `-1` (`RUSAGE_CHILDREN`) on Darwin and
        // `usage` is a valid writable `RUsage` buffer. Darwin reports `ru_maxrss` in bytes.
        let rc = unsafe { getrusage(who, &mut usage) };
        assert_eq!(rc, 0, "getrusage({who}) failed");
        u64::try_from(usage.ru_maxrss).unwrap_or(0)
    }

    pub fn sample_self_bytes() -> (u64, u64) {
        let pid = std::process::id().to_string();
        let out = Command::new("/bin/ps")
            .args(["-o", "rss=", "-p", &pid])
            .output()
            .expect("invoke /bin/ps for RSS");
        assert!(out.status.success(), "ps failed: {out:?}");
        let rss_kib: u64 = String::from_utf8_lossy(&out.stdout)
            .trim()
            .parse()
            .expect("numeric RSS KiB from ps");
        let current = rss_kib.saturating_mul(1024);
        let peak = rusage_maxrss_bytes(0).max(current);
        (current, peak)
    }

    pub fn child_peak_after_wait(_child: &Child) -> Option<u64> {
        None
    }

    pub fn accumulated_children_peak_bytes() -> u64 {
        rusage_maxrss_bytes(-1)
    }
}

#[cfg(windows)]
mod os_mem {
    use std::{
        mem::size_of,
        os::windows::io::{AsRawHandle, RawHandle},
        process::Child,
    };

    pub const OS_LABEL: &str = "Windows";

    #[repr(C)]
    struct ProcessMemoryCounters {
        _cb: u32,
        _page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        _quota_peak_paged_pool_usage: usize,
        _quota_paged_pool_usage: usize,
        _quota_peak_non_paged_pool_usage: usize,
        _quota_non_paged_pool_usage: usize,
        _pagefile_usage: usize,
        _peak_pagefile_usage: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> RawHandle;
        fn K32GetProcessMemoryInfo(
            process: RawHandle,
            ppsmemcounters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }

    fn query_handle_bytes(handle: RawHandle) -> Option<(u64, u64)> {
        let cb = u32::try_from(size_of::<ProcessMemoryCounters>()).ok()?;
        let mut pmc = ProcessMemoryCounters {
            _cb: cb,
            _page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            _quota_peak_paged_pool_usage: 0,
            _quota_paged_pool_usage: 0,
            _quota_peak_non_paged_pool_usage: 0,
            _quota_non_paged_pool_usage: 0,
            _pagefile_usage: 0,
            _peak_pagefile_usage: 0,
        };
        // SAFETY: `handle` is an open Win32 process handle (or `GetCurrentProcess()` pseudo-handle)
        // and `pmc` points to a properly sized `ProcessMemoryCounters` structure.
        let ok = unsafe { K32GetProcessMemoryInfo(handle, &mut pmc, cb) };
        if ok == 0 {
            return None;
        }
        let current = u64::try_from(pmc.working_set_size).unwrap_or(0);
        let peak = u64::try_from(pmc.peak_working_set_size)
            .unwrap_or(0)
            .max(current);
        Some((current, peak))
    }

    pub fn sample_self_bytes() -> (u64, u64) {
        // SAFETY: `GetCurrentProcess()` returns the constant pseudo-handle for this process.
        let current_handle = unsafe { GetCurrentProcess() };
        query_handle_bytes(current_handle).expect("K32GetProcessMemoryInfo on current process")
    }

    pub fn child_peak_after_wait(child: &Child) -> Option<u64> {
        query_handle_bytes(child.as_raw_handle()).map(|(_, peak)| peak)
    }

    pub fn accumulated_children_peak_bytes() -> u64 {
        0
    }
}

fn init_headless_backend() {
    thread_local!(static READY: std::sync::Once = const { std::sync::Once::new() });
    READY.with(|once| once.call_once(i_slint_backend_testing::init_no_event_loop));
}

fn assert_clean_process_exit(output: &Output, context: &str) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt as _;
        assert!(
            output.status.signal().is_none(),
            "shara2e7 terminated by signal {:?} during {context}; stderr={stderr}",
            output.status.signal()
        );
    }
    assert!(
        output.status.success(),
        "shara2e7 exited non-zero ({:?}) during {context}; stdout={stdout} stderr={stderr}",
        output.status.code()
    );
    assert!(
        !stderr.contains("panicked at") && !stderr.contains("attempt to "),
        "unexpected panic or arithmetic overflow diagnostic during {context}: {stderr}"
    );
}

fn run_cli_checked<I, S>(
    args: I,
    context: &str,
    cli_runs: &mut usize,
    max_child_peak: &mut u64,
) -> Output
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut child = ProcessCommand::new(EXE)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn shara2e7 binary");
    let started = Instant::now();
    loop {
        match child.try_wait().expect("poll shara2e7 child status") {
            Some(_) => break,
            None => {
                if started.elapsed() > Duration::from_secs(90) {
                    let _ = child.kill();
                    panic!("shara2e7 hung (>90s) during {context}");
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
    if let Some(peak) = os_mem::child_peak_after_wait(&child) {
        *max_child_peak = (*max_child_peak).max(peak);
    }
    let output = child.wait_with_output().expect("collect shara2e7 output");
    *cli_runs += 1;
    assert_clean_process_exit(&output, context);
    output
}

fn docs_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../docs")
}

fn exercise_ui_cycle(work_dir: &Path, cycle: usize) {
    set_default_format(DefaultFormat::Pptx);
    let docs = docs_dir();
    let fixtures = [
        docs.join("Tideline.pptx"),
        docs.join("مرافئ.pptx"),
        docs.join("arabic.odp"),
        work_dir.join("pitch.fodp"),
        work_dir.join("pitch.otp"),
        work_dir.join("pitch.md"),
    ];

    for (idx, fixture) in fixtures.iter().enumerate() {
        let bytes = fs::read(fixture).expect("read fixture bytes");
        let parsed = open_presentation_bytes(Some(fixture), &bytes).expect("parse presentation");
        assert!(!parsed.is_empty());

        // Rasterize first and last slides at 1280px to exercise text shaping, RTL layout, and paint budgets.
        let first_slide = parsed.slide(0).expect("first slide");
        let rendered = render_slide_image(&first_slide, 1280).expect("render first slide");
        assert_eq!(rendered.size().width, 1280);
        if parsed.len() > 1 {
            let last_slide = parsed.slide(parsed.len() - 1).expect("last slide");
            let rendered_last = render_slide_image(&last_slide, 960).expect("render last slide");
            assert_eq!(rendered_last.size().width, 960);
        }

        // Open editable copies inside headless EditorWindow, mutate, undo/redo, export, and close.
        let ext = fixture
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("pptx");
        let scratch_copy = work_dir.join(format!("cycle_{cycle}_{idx}.{ext}"));
        fs::write(&scratch_copy, &bytes).expect("write scratch deck");

        let ui = open_editor(scratch_copy.clone(), bytes).expect("open headless EditorWindow");
        ui.show().expect("show headless EditorWindow");
        ui.invoke_action(Command::Rectangle);
        ui.invoke_notes_changed(format!("Cycle {cycle} note / ملاحظة {cycle}").into());
        ui.invoke_action(Command::Undo);
        ui.invoke_action(Command::Redo);

        // Exercise SVG & PDF export on the first fixture of each cycle and native in-place save on non-templates.
        if idx == 0 {
            let svg_out = work_dir.join(format!("cycle_{cycle}.svg"));
            let pdf_out = work_dir.join(format!("cycle_{cycle}.pdf"));
            assert!(ui.invoke_save_to(svg_out.to_str().unwrap().into(), true));
            assert!(ui.invoke_save_to(pdf_out.to_str().unwrap().into(), true));
            assert!(fs::read(&svg_out).unwrap().starts_with(b"<svg"));
            assert!(fs::read(&pdf_out).unwrap().starts_with(b"%PDF-"));
            let _ = fs::remove_file(svg_out);
            let _ = fs::remove_file(pdf_out);
        }
        if ext.eq_ignore_ascii_case("otp") {
            let saved_otp = work_dir.join(format!("cycle_{cycle}_saved.otp"));
            assert!(ui.invoke_save_to(saved_otp.to_str().unwrap().into(), false));
            assert!(
                !ui.get_dirty(),
                "save_to failed for {}: {}",
                saved_otp.display(),
                ui.get_error()
            );
            let _ = fs::remove_file(saved_otp);
        } else {
            ui.invoke_quick_save(false);
            if !ui.get_save_warning().is_empty() && !ui.get_copy_only() {
                ui.invoke_quick_save(true);
            }
            assert!(
                !ui.get_dirty(),
                "quick_save failed for {}: error={} warning={}",
                scratch_copy.display(),
                ui.get_error(),
                ui.get_save_warning()
            );
        }
        ui.hide().expect("hide headless EditorWindow");
        drop(ui);
        let _ = fs::remove_file(scratch_copy);
    }
}

fn format_mib(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / MIB as f64)
}

#[test]
fn app_runs_cleanly_without_crashes_and_within_memory_bounds() {
    std::thread::Builder::new()
        .name("crash-and-memory".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(run_crash_and_memory_suite)
        .expect("spawn 16 MiB test thread")
        .join()
        .expect("crash_and_memory suite panicked");
}

fn run_crash_and_memory_suite() {
    if let Ok(expected_profile) = std::env::var("SHARA2E7_EXPECT_PROFILE") {
        assert_eq!(
            PROFILE,
            expected_profile.trim(),
            "test profile mismatch against SHARA2E7_EXPECT_PROFILE"
        );
    }

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let work_dir = std::env::temp_dir().join(format!(
        "shara2e7-canary-health-{PROFILE}-{}-{stamp}",
        std::process::id()
    ));
    fs::create_dir_all(&work_dir).expect("create temporary work directory");
    let log_dir = work_dir.join("canary-logs");
    diagnostics::keep_logs_in_with_limit(Some(log_dir.clone()), 64 * 1024);

    // 1. Real compiled `shara2e7` binary crash & memory gate across all CLI subcommands and formats.
    let mut cli_runs = 0usize;
    let mut cli_peak_bytes = 0u64;

    for (ext, expected_fmt) in [
        ("pptx", DeckFormat::Pptx),
        ("odp", DeckFormat::Odp),
        ("fodp", DeckFormat::Fodp),
        ("otp", DeckFormat::Otp),
        ("md", DeckFormat::Markdown),
    ] {
        let created = work_dir.join(format!("pitch.{ext}"));
        run_cli_checked(
            [
                OsStr::new("new"),
                OsStr::new("--rtl"),
                OsStr::new("--template=pitch"),
                created.as_os_str(),
            ],
            &format!("cli new .{ext}"),
            &mut cli_runs,
            &mut cli_peak_bytes,
        );
        let raw = fs::read(&created).expect("read CLI-created presentation");
        let parsed = open_presentation_bytes(Some(&created), &raw).expect("open CLI presentation");
        assert_eq!(parsed.source_format(), Some(expected_fmt));
        assert_eq!(parsed.len(), 3);

        let info_out = run_cli_checked(
            [OsStr::new("info"), created.as_os_str()],
            &format!("cli info .{ext}"),
            &mut cli_runs,
            &mut cli_peak_bytes,
        );
        let info_stdout = String::from_utf8_lossy(&info_out.stdout);
        assert!(
            info_stdout.contains("slides=3") && info_stdout.contains("truncated=false"),
            "unexpected info output for .{ext}: {info_stdout}"
        );
    }

    let docs = docs_dir();
    for fixture_name in ["Tideline.pptx", "مرافئ.pptx", "arabic.odp", "english.odp"] {
        let fixture = docs.join(fixture_name);
        run_cli_checked(
            [OsStr::new("info"), fixture.as_os_str()],
            "cli info docs fixture",
            &mut cli_runs,
            &mut cli_peak_bytes,
        );
    }

    let notes_deck = work_dir.join("notes_source.md");
    fs::write(
        &notes_deck,
        "# شريحة الاختبار\n\n- نقطة أولى\n- Second item\n\n> ملاحظات المتحدث للفحص\n",
    )
    .expect("write markdown fixture");
    let extracted_notes = work_dir.join("extracted_notes.txt");
    run_cli_checked(
        [
            OsStr::new("extract-notes"),
            notes_deck.as_os_str(),
            OsStr::new("-o"),
            extracted_notes.as_os_str(),
        ],
        "cli extract-notes .md",
        &mut cli_runs,
        &mut cli_peak_bytes,
    );
    assert!(
        fs::read_to_string(extracted_notes)
            .expect("read extracted notes")
            .contains("ملاحظات المتحدث للفحص")
    );

    let tideline = docs.join("Tideline.pptx");
    for ext in ["pptx", "odp", "fodp", "otp", "md", "svg", "pdf"] {
        let exported = work_dir.join(format!("converted.{ext}"));
        run_cli_checked(
            [
                OsStr::new("export"),
                tideline.as_os_str(),
                OsStr::new("-o"),
                exported.as_os_str(),
            ],
            &format!("cli export .{ext}"),
            &mut cli_runs,
            &mut cli_peak_bytes,
        );
        let data = fs::read(&exported).expect("read exported artifact");
        assert!(!data.is_empty());
        if ext == "svg" {
            assert!(data.starts_with(b"<svg"));
        } else if ext == "pdf" {
            assert!(data.starts_with(b"%PDF-"));
        } else {
            assert!(open_presentation_bytes(Some(&exported), &data).is_ok());
        }
        let _ = fs::remove_file(exported);
    }

    cli_peak_bytes = cli_peak_bytes.max(os_mem::accumulated_children_peak_bytes());

    // 2. Headless `shara2e7-slint` real-app open/render/edit/export lifecycle & leak-bound verification.
    init_headless_backend();
    shara2e7_slint::document_fonts().expect("register document fonts");

    // Two warmup passes initialize one-time font faces, Slint component caches, and English/Arabic dictionaries.
    exercise_ui_cycle(&work_dir, 0);
    exercise_ui_cycle(&work_dir, 1);
    std::thread::sleep(Duration::from_millis(120));
    let (warmup_rss_bytes, _) = os_mem::sample_self_bytes();

    // Four measured full multi-format English & Arabic deck cycles to verify steady-state memory stability.
    for cycle in 2..6 {
        exercise_ui_cycle(&work_dir, cycle);
    }
    let (final_rss_bytes, ui_peak_bytes) = os_mem::sample_self_bytes();
    let cycle_growth_bytes = final_rss_bytes.saturating_sub(warmup_rss_bytes);

    // 3. Emit privacy-redacted structured telemetry to tracing + rotating file logger.
    DiagnosticEvent::RuntimeHealthCheck {
        debug_mode: cfg!(debug_assertions),
        cli_runs,
        cli_peak_kib: cli_peak_bytes / 1024,
        ui_peak_kib: ui_peak_bytes / 1024,
    }
    .record();
    diagnostics::keep_logs_in(None);

    let active_log = fs::read_to_string(log_dir.join("shara2e7.log")).unwrap_or_default();
    let rotated_log = fs::read_to_string(log_dir.join("shara2e7.log.1")).unwrap_or_default();
    let combined_log = format!("{active_log}\n{rotated_log}");
    assert!(
        combined_log.contains("RuntimeHealthCheck"),
        "expected RuntimeHealthCheck in rotating diagnostics log"
    );
    assert!(
        !combined_log.to_ascii_lowercase().contains("canary"),
        "diagnostics log leaked path or slide content"
    );

    eprintln!(
        "[crash_and_memory] os={} profile={} cli_runs={} cli_peak={} MiB (limit {} MiB) ui_warmup={} MiB ui_final={} MiB ui_growth={} MiB (limit {} MiB) ui_peak={} MiB (limit {} MiB)",
        os_mem::OS_LABEL,
        PROFILE,
        cli_runs,
        format_mib(cli_peak_bytes),
        MAX_CLI_PEAK_BYTES / MIB,
        format_mib(warmup_rss_bytes),
        format_mib(final_rss_bytes),
        format_mib(cycle_growth_bytes),
        MAX_CYCLE_GROWTH_BYTES / MIB,
        format_mib(ui_peak_bytes),
        MAX_UI_PEAK_BYTES / MIB,
    );

    let cli_ok = (MIN_VALID_RSS_BYTES..=MAX_CLI_PEAK_BYTES).contains(&cli_peak_bytes);
    let final_ok = (MIN_VALID_RSS_BYTES..=MAX_UI_PEAK_BYTES).contains(&final_rss_bytes);
    let peak_ok = (MIN_VALID_RSS_BYTES..=MAX_UI_PEAK_BYTES).contains(&ui_peak_bytes);
    let growth_ok = cycle_growth_bytes <= MAX_CYCLE_GROWTH_BYTES;
    let verdict = if cli_ok && final_ok && peak_ok && growth_ok {
        "PASS"
    } else {
        "FAIL"
    };

    if let Ok(report_path) = std::env::var("SHARA2E7_MEMORY_REPORT")
        && !report_path.trim().is_empty()
    {
        if let Some(parent) = Path::new(&report_path).parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = fs::create_dir_all(parent);
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(report_path)
            .expect("open SHARA2E7_MEMORY_REPORT");
        writeln!(
            file,
            "| {} | `{}` | {} | {} MiB (<= {} MiB) | {} MiB (<= {} MiB) | +{} MiB (<= {} MiB) | {} |",
            os_mem::OS_LABEL,
            PROFILE,
            cli_runs,
            format_mib(cli_peak_bytes),
            MAX_CLI_PEAK_BYTES / MIB,
            format_mib(ui_peak_bytes),
            MAX_UI_PEAK_BYTES / MIB,
            format_mib(cycle_growth_bytes),
            MAX_CYCLE_GROWTH_BYTES / MIB,
            verdict,
        )
        .expect("append memory summary row");
    }

    let _ = fs::remove_dir_all(work_dir);

    assert!(
        cli_ok,
        "CLI peak RSS {} bytes ({} MiB) out of range [1 MiB, {} MiB] in {PROFILE} mode",
        cli_peak_bytes,
        format_mib(cli_peak_bytes),
        MAX_CLI_PEAK_BYTES / MIB
    );
    assert!(
        final_ok,
        "UI final RSS {} bytes ({} MiB) out of range [1 MiB, {} MiB] in {PROFILE} mode",
        final_rss_bytes,
        format_mib(final_rss_bytes),
        MAX_UI_PEAK_BYTES / MIB
    );
    assert!(
        peak_ok,
        "UI peak RSS {} bytes ({} MiB) out of range [1 MiB, {} MiB] in {PROFILE} mode",
        ui_peak_bytes,
        format_mib(ui_peak_bytes),
        MAX_UI_PEAK_BYTES / MIB
    );
    assert!(
        growth_ok,
        "unbounded UI RSS growth +{} MiB across 4 multi-deck cycles exceeded {} MiB limit in {PROFILE} mode",
        format_mib(cycle_growth_bytes),
        MAX_CYCLE_GROWTH_BYTES / MIB
    );
}
