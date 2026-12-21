// SPDX-License-Identifier: MPL-2.0
//! Signed in-app self-update controller for Shara2e7, built on `maktab_kit::update`.
//!
//! Connects both `EditorWindow` and `ViewerWindow` to:
//! - Manual "Check for updates" from the command palette and banner retry button
//! - Quiet background scheduled checks (~5s after startup, then respecting
//!   `maktab_kit::update::schedule`), silent on up-to-date or offline
//! - Safe install handoff that flushes pending edits, blocks whenever the
//!   presentation has unsaved changes or an active text/notes/inspector/dialog
//!   edit, freezes ALL presentation mutations while handoff runs, revalidates
//!   clean state on the UI thread before exiting, and unfreezes cleanly on
//!   handoff failure
//! - Cooperative cancellation on dismiss or window shutdown

use crate::{EditorWindow, UpdatePhase, ViewerWindow};
use maktab_kit::update::{
    AuthenticodePolicy, Gate, Lang, RECHECK_TICK, Recheck, StagedUpdate, StatusState,
    TransferCause, TransferError, UpdateConfig, UpdateError, Updater, awake, clock, decode_hex,
    default_install_dir, random_sample, recover_interrupted_install, verifying_key_from_bytes,
};
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    path::{Component, Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Committed Ed25519 public verification key for `Hamza-Labs-Core/Shara2e7` releases.
pub const RELEASE_PUB_HEX: &str = include_str!("../../packaging/release.pub");

/// GitHub repository slug hosting signed `release.json` feeds and installers.
pub const GITHUB_REPO: &str = "Hamza-Labs-Core/Shara2e7";

/// Delay before the initial quiet background update check after startup.
pub const STARTUP_CHECK_DELAY: Duration = Duration::from_secs(5);

/// Whether an update check was requested explicitly by the user or triggered
/// quietly by the background scheduler.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckKind {
    Manual,
    Background,
}

/// Action to take after a manual check request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManualCheckAction {
    /// Start a new background worker thread for a manual check.
    StartWorker,
    /// An existing quiet background check was promoted to manual; signal its
    /// `asked` flag without spawning a duplicate worker or download.
    PromotedExisting,
    /// A manual check is already in flight; ignore duplicate trigger.
    AlreadyInFlight,
    /// A verified update is already staged (e.g., recovering from `Blocked` or
    /// re-showing a dismissed `Available` banner); keep/restore `Available`
    /// without auto-installing or starting a redundant worker.
    RestoredAvailable,
    /// Rejected because an installation handoff is currently in progress.
    RejectedInstalling,
}

/// Outcome of requesting an install handoff for the currently staged update.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandoffDecision {
    /// Safe to hand off the staged update to the platform installer.
    Proceed(StagedUpdate),
    /// The active presentation has unsaved edits; handoff is refused safely.
    BlockedDirty,
    /// An inline text, inspector, notes, drag, presenting, or modal dialog edit
    /// is currently active; handoff is refused safely.
    BlockedEditing,
    /// The currently open presentation or existing presentation files reside
    /// inside the managed installation directory, which updates replace.
    BlockedInstallDirPresentations,
    /// A check or install handoff is already in progress.
    Busy,
    /// No verified staged update is currently available.
    NoStagedUpdate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlockedReason {
    UnsavedOrEditing,
    InstallDirPresentations,
}

/// Pure UI projection applied to `UpdateBanner` and the installation freeze
/// guard on `EditorWindow` / `ViewerWindow`.
#[derive(Clone, Debug, PartialEq)]
pub struct BannerView {
    pub phase: UpdatePhase,
    pub message: String,
    pub version: String,
    pub busy: bool,
    pub installing: bool,
}

impl BannerView {
    fn hidden(installing: bool) -> Self {
        Self {
            phase: UpdatePhase::Idle,
            message: String::new(),
            version: String::new(),
            busy: installing,
            installing,
        }
    }
}

/// Injectable backend for network update checks/downloads and platform
/// installer handoff.
///
/// Production code uses [`maktab_kit::update::Updater`] via
/// `check_and_stage_with_cancel` and `handoff_windows_in_app` /
/// `handoff_unix_archive`. Integration tests inject a deterministic mock to
/// exercise the real production controller without network or process launch.
pub trait UpdateBackend: Send + Sync + 'static {
    /// Checks the signed feed and downloads/verifies any newer release,
    /// honoring `asked` (manual promotion) and `cancelled` (cooperative cancel).
    fn check_and_stage(
        &self,
        config: &UpdateConfig,
        asked: &AtomicBool,
        cancelled: &AtomicBool,
    ) -> Result<Option<StagedUpdate>, TransferError>;

    /// Executes the platform installer handoff for a verified staged update.
    fn handoff(
        &self,
        config: &UpdateConfig,
        staged: &StagedUpdate,
        lang: Lang,
        relaunch_args: &[&str],
    ) -> Result<(), UpdateError>;
}

struct ProductionUpdateBackend;

impl UpdateBackend for ProductionUpdateBackend {
    fn check_and_stage(
        &self,
        config: &UpdateConfig,
        asked: &AtomicBool,
        cancelled: &AtomicBool,
    ) -> Result<Option<StagedUpdate>, TransferError> {
        let updater = Updater::new(config.clone());
        updater.check_and_stage_with_cancel(asked, cancelled)
    }

    fn handoff(
        &self,
        config: &UpdateConfig,
        staged: &StagedUpdate,
        lang: Lang,
        relaunch_args: &[&str],
    ) -> Result<(), UpdateError> {
        // Revalidate install-directory safety right at the destructive replacement
        // boundary before invoking either platform installer.
        ensure_install_dir_safe_for_handoff(&config.install_dir)?;
        let updater = Updater::new(config.clone());
        #[cfg(windows)]
        {
            let _ = relaunch_args;
            run_platform_handoff(&updater, staged, lang)
        }
        #[cfg(not(windows))]
        {
            let _ = lang;
            run_platform_handoff(&updater, staged, relaunch_args)
        }
    }
}

/// Decodes and validates the 64-hex Ed25519 release public key.
pub fn parse_release_public_key(hex: &str) -> Result<[u8; 32], UpdateError> {
    let bytes = decode_hex::<32>(hex.trim())?;
    let _ = verifying_key_from_bytes(&bytes)?;
    Ok(bytes)
}

/// Builds the production [`UpdateConfig`] for Shara2e7 with the embedded
/// Ed25519 public key and strict Windows Authenticode verification.
pub fn default_update_config() -> Result<UpdateConfig, UpdateError> {
    build_update_config(env!("CARGO_PKG_VERSION"), RELEASE_PUB_HEX)
}

/// Builds an [`UpdateConfig`] for Shara2e7 from an explicit version and hex public key.
pub fn build_update_config(
    current_version: &str,
    release_pub_hex: &str,
) -> Result<UpdateConfig, UpdateError> {
    let verifying_key = parse_release_public_key(release_pub_hex)?;
    let mut config = UpdateConfig::for_github_repo(
        "Shara2e7",
        "شرائح",
        current_version,
        GITHUB_REPO,
        verifying_key,
    )?;
    config.authenticode_policy = AuthenticodePolicy::RequireValid;
    Ok(config)
}

/// Configuration for injecting a custom [`UpdateBackend`] and exit hook
/// directly into the production [`EditorWindow`] / [`ViewerWindow`] constructors
/// (used by integration tests so only one updater lifecycle is attached).
pub struct UpdateInjection {
    pub config: UpdateConfig,
    pub installed: bool,
    pub backend: Arc<dyn UpdateBackend>,
    pub on_exit: Arc<dyn Fn() + Send + Sync + 'static>,
}

/// Returns the managed per-user installation directory for Shara2e7, if determinable.
pub fn managed_install_dir() -> Option<PathBuf> {
    default_install_dir("Shara2e7").ok()
}

/// Resolves relative paths, `.`/`..`, and symlinks along existing ancestors so
/// containment checks remain accurate even for files that do not exist yet.
pub fn normalize_path_for_comparison(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };
    if let Ok(canon) = std::fs::canonicalize(&abs) {
        return canon;
    }
    let mut resolved = PathBuf::new();
    for component in abs.components() {
        match component {
            Component::Prefix(prefix) => resolved.push(prefix.as_os_str()),
            Component::RootDir => resolved.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if resolved.exists()
                    && let Ok(canon) = std::fs::canonicalize(&resolved)
                {
                    resolved = canon;
                }
                if matches!(
                    resolved.components().next_back(),
                    Some(Component::Normal(_))
                ) {
                    resolved.pop();
                }
            }
            Component::Normal(part) => {
                resolved.push(part);
                if (resolved.exists() || std::fs::symlink_metadata(&resolved).is_ok())
                    && let Ok(canon) = std::fs::canonicalize(&resolved)
                {
                    resolved = canon;
                }
            }
        }
    }
    resolved
}

#[cfg(windows)]
fn strip_windows_verbatim(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.into_owned()
    };
    stripped.replace('/', "\\").to_ascii_lowercase()
}

fn normalize_lexical_path(path: &Path) -> PathBuf {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };
    let mut normalized = PathBuf::new();
    for component in abs.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(
                    normalized.components().next_back(),
                    Some(Component::Normal(_))
                ) {
                    normalized.pop();
                }
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}

fn normalized_path_is_within(norm_path: &Path, norm_dir: &Path) -> bool {
    #[cfg(windows)]
    {
        let path_s = strip_windows_verbatim(norm_path);
        let dir_s = strip_windows_verbatim(norm_dir);
        let dir_trimmed = dir_s.trim_end_matches('\\');
        if path_s == dir_trimmed {
            return true;
        }
        path_s
            .strip_prefix(dir_trimmed)
            .is_some_and(|rest| rest.starts_with('\\'))
    }
    #[cfg(not(windows))]
    {
        norm_path.starts_with(norm_dir)
    }
}

/// Returns whether `path` resolves to `dir` itself or anywhere inside `dir`
/// (handling relative paths, symlinks on existing ancestors, and Windows case
/// insensitivity / verbatim prefixes).
pub fn path_is_within_dir(path: &Path, dir: &Path) -> bool {
    if path.as_os_str().is_empty() || dir.as_os_str().is_empty() {
        return false;
    }
    let norm_path = normalize_path_for_comparison(path);
    let norm_dir = normalize_path_for_comparison(dir);
    normalized_path_is_within(&norm_path, &norm_dir)
}

/// Returns whether `path` resides inside the managed `install_dir`.
///
/// Validates ALL of:
/// 1. The canonicalized / normalized destination target (if it exists or via ancestors),
/// 2. The lexically normalized destination path (without following a leaf symlink), and
/// 3. The canonicalized parent directory of the destination independently — so a
///    symlink located inside `install_dir` (or a symlinked directory pointing to
///    `install_dir`) whose target lives outside `install_dir` is still rejected
///    before atomic rename replaces the symlink with a file inside `install_dir`.
pub fn is_inside_install_dir(path: &Path, install_dir: &Path) -> bool {
    if path.as_os_str().is_empty() || install_dir.as_os_str().is_empty() {
        return false;
    }
    let norm_dir = normalize_path_for_comparison(install_dir);
    let lex_dir = normalize_lexical_path(install_dir);

    let norm_target = normalize_path_for_comparison(path);
    if normalized_path_is_within(&norm_target, &norm_dir)
        || normalized_path_is_within(&norm_target, &lex_dir)
    {
        return true;
    }

    let lex_path = normalize_lexical_path(path);
    if normalized_path_is_within(&lex_path, &norm_dir)
        || normalized_path_is_within(&lex_path, &lex_dir)
    {
        return true;
    }

    let abs_path = if path.is_absolute() {
        path.to_path_buf()
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(path)
    } else {
        path.to_path_buf()
    };
    for parent in [abs_path.parent(), lex_path.parent()].into_iter().flatten() {
        if parent.as_os_str().is_empty() {
            continue;
        }
        let norm_parent = normalize_path_for_comparison(parent);
        if normalized_path_is_within(&norm_parent, &norm_dir)
            || normalized_path_is_within(&norm_parent, &lex_dir)
        {
            return true;
        }
    }

    false
}

/// Returns whether `exe` resides inside `install_dir` (case-insensitive on Windows).
pub fn is_installed_executable(exe: &Path, install_dir: &Path) -> bool {
    path_is_within_dir(exe, install_dir)
}

fn user_home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        if let Some(profile) = std::env::var_os("USERPROFILE").map(PathBuf::from)
            && profile.is_absolute()
        {
            return Some(profile);
        }
        if let (Some(drive), Some(home)) =
            (std::env::var_os("HOMEDRIVE"), std::env::var_os("HOMEPATH"))
        {
            let mut combined = drive;
            combined.push(home);
            let path = PathBuf::from(combined);
            if path.is_absolute() {
                return Some(path);
            }
        }
        None
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    }
}

/// Resolves a safe default user documents directory (Documents -> home dir ->
/// non-install CWD -> temp dir) that never resolves inside `install_dir`.
pub fn default_documents_dir(install_dir: Option<&Path>) -> PathBuf {
    let is_safe = |candidate: &Path| {
        candidate.is_absolute()
            && !install_dir.is_some_and(|dir| is_inside_install_dir(candidate, dir))
    };

    #[cfg(all(unix, not(target_os = "macos")))]
    if let Some(xdg_docs) = std::env::var_os("XDG_DOCUMENTS_DIR").map(PathBuf::from)
        && is_safe(&xdg_docs)
        && xdg_docs.is_dir()
    {
        return xdg_docs;
    }

    if let Some(home) = user_home_dir() {
        let docs = home.join("Documents");
        if is_safe(&docs) && docs.is_dir() {
            return docs;
        }
        if is_safe(&home) {
            return home;
        }
    }

    if let Ok(cwd) = std::env::current_dir()
        && is_safe(&cwd)
    {
        return cwd;
    }

    std::env::temp_dir()
}

/// Returns a safe absolute default destination path for Save As or Export
/// (`<Documents>/Presentation.pptx` or `<Documents>/Export.pptx`), never a bare
/// relative path and never inside `install_dir`.
pub fn default_save_path(export: bool, install_dir: Option<&Path>) -> PathBuf {
    let filename = if export {
        "Export.pptx"
    } else {
        "Presentation.pptx"
    };
    default_documents_dir(install_dir).join(filename)
}

fn is_presentation_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "pptx" | "ppt" | "odp" | "ppsx" | "pps" | "potx" | "otp"
            )
        })
}

/// Result of scanning the managed installation directory for user presentations.
///
/// Updates MUST only proceed when the scan returns [`InstallDirScan::Clean`];
/// any discovered presentation files or incomplete/errored scan fails closed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallDirScan {
    /// Directory was scanned completely and contains no presentation files.
    Clean,
    /// One or more user presentation files were found inside the directory.
    ContainsPresentations(Vec<PathBuf>),
    /// The directory scan could not complete (depth/entry cap, symlink/directory
    /// error, or I/O error) and must fail closed.
    Incomplete(String),
}

impl InstallDirScan {
    /// Returns `true` only when the scan completed cleanly with zero presentations.
    pub fn is_clean(&self) -> bool {
        matches!(self, Self::Clean)
    }
}

const INSTALL_DIR_SCAN_MAX_DEPTH: usize = 8;
const INSTALL_DIR_SCAN_MAX_ENTRIES: usize = 4096;

/// Prefix tagged on [`UpdateError::UnsafePath`] when handoff is aborted because
/// the managed install directory contains user presentations or could not be
/// verified clean.
pub const INSTALL_DIR_BLOCKED_PREFIX: &str = "install-dir-protected:";

enum ScannedEntryKind {
    Dir,
    File,
    Symlink,
    Other,
}

struct ScannedEntry {
    path: PathBuf,
    kind: std::io::Result<ScannedEntryKind>,
}

fn scan_install_dir_with<F, I>(
    dir: &Path,
    max_depth: usize,
    max_entries: usize,
    mut read_entries: F,
) -> InstallDirScan
where
    F: FnMut(&Path) -> std::io::Result<I>,
    I: Iterator<Item = std::io::Result<ScannedEntry>>,
{
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return InstallDirScan::Incomplete(format!(
                    "install directory '{}' is a symlink and cannot be verified safely",
                    dir.display()
                ));
            }
            if !meta.is_dir() {
                return InstallDirScan::Incomplete(format!(
                    "install path '{}' is not a directory",
                    dir.display()
                ));
            }
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return InstallDirScan::Clean;
        }
        Err(err) => {
            return InstallDirScan::Incomplete(format!(
                "failed to inspect install directory '{}': {err}",
                dir.display()
            ));
        }
    }

    let mut found = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), 0usize)];
    let mut visited = 0usize;

    while let Some((current, depth)) = stack.pop() {
        let entries = match read_entries(&current) {
            Ok(entries) => entries,
            Err(err) => {
                return InstallDirScan::Incomplete(format!(
                    "failed to read directory '{}': {err}",
                    current.display()
                ));
            }
        };
        for entry_res in entries {
            let entry = match entry_res {
                Ok(entry) => entry,
                Err(err) => {
                    return InstallDirScan::Incomplete(format!(
                        "failed to read directory entry in '{}': {err}",
                        current.display()
                    ));
                }
            };
            visited += 1;
            if visited > max_entries {
                return InstallDirScan::Incomplete(format!(
                    "install directory '{}' exceeds maximum scan entry limit ({max_entries})",
                    dir.display()
                ));
            }
            let kind = match entry.kind {
                Ok(kind) => kind,
                Err(err) => {
                    return InstallDirScan::Incomplete(format!(
                        "failed to inspect entry '{}': {err}",
                        entry.path.display()
                    ));
                }
            };
            match kind {
                ScannedEntryKind::Symlink => {
                    if is_presentation_file(&entry.path) {
                        found.push(entry.path);
                    } else {
                        let target_meta = match std::fs::metadata(&entry.path) {
                            Ok(meta) => meta,
                            Err(err) => {
                                return InstallDirScan::Incomplete(format!(
                                    "failed to inspect symlink '{}': {err}",
                                    entry.path.display()
                                ));
                            }
                        };
                        if target_meta.is_dir() {
                            return InstallDirScan::Incomplete(format!(
                                "symlinked directory '{}' inside install directory cannot be verified safely",
                                entry.path.display()
                            ));
                        }
                        let canonical = match std::fs::canonicalize(&entry.path) {
                            Ok(canonical) => canonical,
                            Err(err) => {
                                return InstallDirScan::Incomplete(format!(
                                    "failed to resolve symlink '{}': {err}",
                                    entry.path.display()
                                ));
                            }
                        };
                        if is_presentation_file(&canonical) {
                            found.push(entry.path);
                        }
                    }
                }
                ScannedEntryKind::Dir => {
                    if depth >= max_depth {
                        return InstallDirScan::Incomplete(format!(
                            "install directory nesting at '{}' exceeds maximum scan depth ({max_depth})",
                            entry.path.display()
                        ));
                    }
                    stack.push((entry.path, depth + 1));
                }
                ScannedEntryKind::File | ScannedEntryKind::Other => {
                    if is_presentation_file(&entry.path) {
                        found.push(entry.path);
                    }
                }
            }
        }
    }

    if found.is_empty() {
        InstallDirScan::Clean
    } else {
        InstallDirScan::ContainsPresentations(found)
    }
}

fn scan_install_dir_with_limits(
    dir: &Path,
    max_depth: usize,
    max_entries: usize,
) -> InstallDirScan {
    scan_install_dir_with(dir, max_depth, max_entries, |current| {
        let rd = std::fs::read_dir(current)?;
        Ok(rd.map(|res| {
            res.map(|entry| {
                let path = entry.path();
                let kind = entry.file_type().map(|ft| {
                    if ft.is_symlink() {
                        ScannedEntryKind::Symlink
                    } else if ft.is_dir() {
                        ScannedEntryKind::Dir
                    } else if ft.is_file() {
                        ScannedEntryKind::File
                    } else {
                        ScannedEntryKind::Other
                    }
                });
                ScannedEntry { path, kind }
            })
        }))
    })
}

/// Fail-closed scan of `dir` for user presentation files (`.pptx`, `.ppt`, `.odp`,
/// etc.) that an in-place update would destroy.
///
/// Never silently treats depth/entry caps, symlink/directory errors, or `read_dir`
/// failures as clean — callers MUST block update handoff unless this returns
/// [`InstallDirScan::Clean`].
pub fn scan_install_dir(dir: &Path) -> InstallDirScan {
    scan_install_dir_with_limits(
        dir,
        INSTALL_DIR_SCAN_MAX_DEPTH,
        INSTALL_DIR_SCAN_MAX_ENTRIES,
    )
}

/// Scans `dir` for user presentation files, returning a fail-closed
/// [`InstallDirScan`] outcome.
pub fn find_presentations_in_dir(dir: &Path) -> InstallDirScan {
    scan_install_dir(dir)
}

/// Returns `true` unless `dir` is verified completely clean of user presentation
/// files (fails closed on depth/entry caps, symlink errors, and I/O errors).
pub fn has_presentations_in_dir(dir: &Path) -> bool {
    !scan_install_dir(dir).is_clean()
}

/// Fail-closed guard run immediately before any destructive platform installer
/// handoff (`handoff_unix_archive` or `handoff_windows_in_app`).
///
/// Returns `Ok(())` ONLY when [`scan_install_dir`] returns [`InstallDirScan::Clean`].
pub fn ensure_install_dir_safe_for_handoff(install_dir: &Path) -> Result<(), UpdateError> {
    match scan_install_dir(install_dir) {
        InstallDirScan::Clean => Ok(()),
        InstallDirScan::ContainsPresentations(files) => {
            tracing::warn!(
                install_dir = %install_dir.display(),
                count = files.len(),
                first = ?files.first(),
                "aborting update handoff: presentation files exist inside managed install directory"
            );
            Err(UpdateError::UnsafePath(format!(
                "{INSTALL_DIR_BLOCKED_PREFIX} presentation files exist inside managed install directory '{}'",
                install_dir.display()
            )))
        }
        InstallDirScan::Incomplete(reason) => {
            tracing::warn!(
                install_dir = %install_dir.display(),
                reason = %reason,
                "aborting update handoff: install directory scan incomplete (fail-closed)"
            );
            Err(UpdateError::UnsafePath(format!(
                "{INSTALL_DIR_BLOCKED_PREFIX} incomplete install directory scan: {reason}"
            )))
        }
    }
}

/// Returns `true` if `error` represents an install-directory safety block from
/// [`ensure_install_dir_safe_for_handoff`].
pub fn is_install_dir_blocked_error(error: &UpdateError) -> bool {
    matches!(error, UpdateError::UnsafePath(msg) if msg.starts_with(INSTALL_DIR_BLOCKED_PREFIX))
}

fn current_exe_is_installed(install_dir: &Path) -> bool {
    std::env::current_exe()
        .ok()
        .is_some_and(|exe| is_installed_executable(&exe, install_dir))
}

/// Maps `maktab_kit::update::StatusState` to the Slint `UpdatePhase` enum.
pub fn status_to_phase(status: &StatusState) -> UpdatePhase {
    match status {
        StatusState::Idle => UpdatePhase::Idle,
        StatusState::Checking => UpdatePhase::Checking,
        StatusState::Downloading => UpdatePhase::Downloading,
        StatusState::Latest => UpdatePhase::Latest,
        StatusState::Available(_) => UpdatePhase::Available,
        StatusState::Paused => UpdatePhase::Paused,
        StatusState::Blocked => UpdatePhase::Blocked,
        StatusState::Waiting(_) => UpdatePhase::Waiting,
        StatusState::Closing => UpdatePhase::Closing,
        StatusState::RelaunchFailed => UpdatePhase::RelaunchFailed,
        StatusState::Failed(_) => UpdatePhase::Failed,
    }
}

/// Pure, deterministic state machine for in-app update checks, background
/// scheduling, dirty/mid-edit handoff guards, installation freeze state, and
/// bilingual banner formatting.
#[derive(Debug)]
pub struct UpdateModel {
    config: UpdateConfig,
    recheck: Recheck,
    status: StatusState,
    staged: Option<StagedUpdate>,
    in_flight: Option<CheckKind>,
    check_generation: u64,
    cancelled: bool,
    last_clock: Duration,
    installing: bool,
    dismissed: bool,
    dismissed_version: Option<String>,
    installed: bool,
    startup_check_pending: bool,
    lang: Lang,
    last_error: Option<UpdateError>,
    blocked_reason: Option<BlockedReason>,
}

impl UpdateModel {
    /// Creates a new [`UpdateModel`] in the idle state.
    pub fn new(config: UpdateConfig, installed: bool, lang: Lang) -> Self {
        Self {
            config,
            recheck: Recheck::new(),
            status: StatusState::Idle,
            staged: None,
            in_flight: None,
            check_generation: 0,
            cancelled: false,
            last_clock: Duration::ZERO,
            installing: false,
            dismissed: false,
            dismissed_version: None,
            installed,
            startup_check_pending: installed,
            lang,
            last_error: None,
            blocked_reason: None,
        }
    }

    /// Returns the active [`UpdateConfig`].
    pub fn config(&self) -> &UpdateConfig {
        &self.config
    }

    /// Returns the current [`StatusState`].
    pub fn status(&self) -> &StatusState {
        &self.status
    }

    /// Returns the currently staged verified update, if any.
    pub fn staged(&self) -> Option<&StagedUpdate> {
        self.staged.as_ref()
    }

    /// Returns whether an update check is currently in flight.
    pub fn in_flight(&self) -> Option<CheckKind> {
        self.in_flight
    }

    /// Returns the monotonic generation counter of the current/last check.
    pub fn check_generation(&self) -> u64 {
        self.check_generation
    }

    /// Returns whether an installation handoff is currently in progress.
    pub fn is_installing(&self) -> bool {
        self.installing
    }

    /// Returns whether the banner is blocked on unsaved/active edits with a staged update ready.
    pub fn is_blocked_with_staged(&self) -> bool {
        self.status == StatusState::Blocked && self.staged.is_some()
    }

    /// Updates the display language and re-localizes any active error message.
    pub fn set_lang(&mut self, lang: Lang) {
        if self.lang == lang {
            return;
        }
        self.lang = lang;
        if matches!(self.status, StatusState::Failed(_))
            && let Some(err) = &self.last_error
        {
            self.status = StatusState::Failed(err.message(lang));
        }
    }

    /// Projects the current state into the update banner properties and the
    /// installation freeze flag.
    pub fn banner_view(&self) -> BannerView {
        if self.dismissed || self.status == StatusState::Idle {
            return BannerView::hidden(self.installing);
        }
        let version = match &self.status {
            StatusState::Available(v) => v.clone(),
            _ => String::new(),
        };
        let busy = self.installing
            || self.in_flight == Some(CheckKind::Manual)
            || matches!(
                self.status,
                StatusState::Checking | StatusState::Waiting(_) | StatusState::Closing
            );
        let message = match (&self.status, self.blocked_reason) {
            (StatusState::Checking, _) => match self.lang {
                Lang::En => "Checking for and downloading updates...".to_owned(),
                Lang::Ar => "جارٍ التحقق من وجود تحديثات وتنزيلها...".to_owned(),
            },
            (StatusState::Blocked, Some(BlockedReason::InstallDirPresentations)) => {
                match self.lang {
                    Lang::En => {
                        "Move presentation files out of the application installation folder before updating."
                            .to_owned()
                    }
                    Lang::Ar => {
                        "انقل ملفات العروض التقديمية خارج مجلد تثبيت التطبيق قبل التحديث."
                            .to_owned()
                    }
                }
            }
            _ => self.config.format_status(&self.status, self.lang),
        };
        BannerView {
            phase: status_to_phase(&self.status),
            message,
            version,
            busy,
            installing: self.installing,
        }
    }

    /// Handles an explicit user request to check for updates (from the command
    /// palette, menu, or retry after error).
    ///
    /// - Always rejects while installation handoff is in progress (`installing` / `Closing`).
    /// - Never auto-installs: if a verified update is already staged and the state is
    ///   `Blocked`, `Available`, or `Idle`, restores/keeps `Available` and requires an
    ///   explicit **Update now** click.
    pub fn request_manual_check(&mut self, now: Duration) -> ManualCheckAction {
        if self.installing || self.status == StatusState::Closing {
            tracing::warn!(
                "rejecting manual update check while installation handoff is in progress"
            );
            return ManualCheckAction::RejectedInstalling;
        }

        self.last_clock = now;
        self.dismissed = false;
        self.dismissed_version = None;
        self.startup_check_pending = false;
        self.recheck.record_manual(now);

        match self.in_flight {
            Some(CheckKind::Manual) => {
                tracing::debug!("ignoring duplicate manual update check while already in flight");
                ManualCheckAction::AlreadyInFlight
            }
            Some(CheckKind::Background) => {
                tracing::info!("promoting in-flight background update check to manual");
                self.in_flight = Some(CheckKind::Manual);
                self.cancelled = false;
                self.last_error = None;
                self.blocked_reason = None;
                self.status = StatusState::Checking;
                ManualCheckAction::PromotedExisting
            }
            None => {
                if let Some(staged) = &self.staged
                    && matches!(
                        self.status,
                        StatusState::Blocked | StatusState::Available(_) | StatusState::Idle
                    )
                {
                    let version = staged.version.clone();
                    tracing::info!(
                        version = %version,
                        prev_status = ?self.status,
                        "restoring Available banner for already-staged update without auto-installing"
                    );
                    self.last_error = None;
                    self.blocked_reason = None;
                    self.status = StatusState::Available(version);
                    return ManualCheckAction::RestoredAvailable;
                }
                self.check_generation = self.check_generation.wrapping_add(1);
                self.in_flight = Some(CheckKind::Manual);
                self.cancelled = false;
                self.last_error = None;
                self.blocked_reason = None;
                self.status = StatusState::Checking;
                ManualCheckAction::StartWorker
            }
        }
    }

    /// Evaluates whether a quiet background check is due and permitted at `(now, awake_now)`.
    pub fn request_background_check(&mut self, now: Duration, awake_now: Duration) -> bool {
        if self.installing || self.status == StatusState::Closing {
            return false;
        }
        self.last_clock = now;
        let is_due = self.recheck.due(now, awake_now)
            || (self.startup_check_pending && self.recheck.next_check().is_none());
        if !is_due {
            return false;
        }
        let gate = Gate {
            installed: self.installed,
            staged: self.staged.is_some(),
            busy: self.in_flight.is_some()
                || self.installing
                || self.status == StatusState::Closing,
            blocked: matches!(
                self.status,
                StatusState::Blocked
                    | StatusState::Paused
                    | StatusState::RelaunchFailed
                    | StatusState::Failed(_)
            ),
        };
        match self.recheck.allow_background(now, gate) {
            Ok(()) => {
                self.startup_check_pending = false;
                self.check_generation = self.check_generation.wrapping_add(1);
                self.in_flight = Some(CheckKind::Background);
                self.cancelled = false;
                true
            }
            Err(skip) => {
                tracing::debug!(?skip, "skipping background update check");
                false
            }
        }
    }

    fn ensure_future_recheck_scheduled(&mut self, now: Duration, sample: u64) {
        if self.installed && self.staged.is_none() && self.recheck.next_check().is_none() {
            self.recheck.plan(now, TransferCause::Settled, sample);
        }
    }

    /// Completes an in-flight check matching `generation` and schedules the next
    /// background recheck. Returns `false` if the completion is stale, cancelled,
    /// or no check is in flight (preserving future background recheck scheduling).
    pub fn finish_check_for_generation(
        &mut self,
        generation: u64,
        now: Duration,
        sample: u64,
        result: Result<Option<StagedUpdate>, TransferError>,
    ) -> bool {
        if generation != self.check_generation || self.in_flight.is_none() || self.cancelled {
            tracing::debug!(
                generation,
                current_generation = self.check_generation,
                in_flight = ?self.in_flight,
                cancelled = self.cancelled,
                "rejecting stale or cancelled update check completion"
            );
            self.ensure_future_recheck_scheduled(now, sample);
            return false;
        }

        let Some(kind) = self.in_flight.take() else {
            self.ensure_future_recheck_scheduled(now, sample);
            return false;
        };
        self.last_clock = now;
        self.startup_check_pending = false;

        match result {
            Ok(Some(staged)) => {
                self.recheck.plan(now, TransferCause::Settled, sample);
                let version = staged.version.clone();
                let already_dismissed = kind == CheckKind::Background
                    && self.dismissed_version.as_deref() == Some(version.as_str());
                self.staged = Some(staged);
                self.last_error = None;
                self.blocked_reason = None;
                self.status = StatusState::Available(version);
                self.dismissed = already_dismissed;
            }
            Ok(None) => {
                self.recheck.plan(now, TransferCause::Settled, sample);
                self.staged = None;
                self.last_error = None;
                self.blocked_reason = None;
                self.dismissed_version = None;
                match kind {
                    CheckKind::Manual => {
                        self.dismissed = false;
                        self.status = StatusState::Latest;
                    }
                    CheckKind::Background => {
                        self.dismissed = false;
                        self.status = StatusState::Idle;
                    }
                }
            }
            Err(transfer_err) => {
                if transfer_err.error == UpdateError::Cancelled {
                    tracing::info!(?kind, "update check cancelled cooperatively");
                    self.last_error = None;
                    self.blocked_reason = None;
                    self.ensure_future_recheck_scheduled(now, sample);
                    if self.status == StatusState::Checking {
                        self.status = StatusState::Idle;
                    }
                    return true;
                }
                self.recheck.plan(now, transfer_err.cause, sample);
                if transfer_err.error == UpdateError::BackgroundPaused {
                    self.last_error = None;
                    self.blocked_reason = None;
                    self.dismissed = false;
                    self.status = StatusState::Paused;
                    return true;
                }
                match kind {
                    CheckKind::Manual => {
                        self.dismissed = false;
                        self.blocked_reason = None;
                        self.status = StatusState::Failed(transfer_err.error.message(self.lang));
                        self.last_error = Some(transfer_err.error);
                    }
                    CheckKind::Background => {
                        // Stay completely silent when offline or unreachable on background checks.
                        self.last_error = None;
                        self.blocked_reason = None;
                        self.dismissed = false;
                        self.status = StatusState::Idle;
                    }
                }
            }
        }
        true
    }

    /// Completes the current in-flight check and schedules the next background recheck.
    pub fn finish_check(
        &mut self,
        now: Duration,
        sample: u64,
        result: Result<Option<StagedUpdate>, TransferError>,
    ) {
        let generation = self.check_generation;
        let _ = self.finish_check_for_generation(generation, now, sample, result);
    }

    /// Attempts to begin install handoff for the staged update, refusing safely
    /// if the active presentation has unsaved edits OR an active edit/dialog.
    pub fn begin_handoff(&mut self, dirty: bool, editing_active: bool) -> HandoffDecision {
        self.begin_handoff_checked(dirty, editing_active, false)
    }

    /// Attempts to begin install handoff for the staged update, refusing safely
    /// if presentations reside inside the managed install directory, if the
    /// active presentation has unsaved edits, or if an active edit/dialog is open.
    pub fn begin_handoff_checked(
        &mut self,
        dirty: bool,
        editing_active: bool,
        install_dir_has_presentations: bool,
    ) -> HandoffDecision {
        if self.in_flight.is_some() || self.installing || self.status == StatusState::Closing {
            return HandoffDecision::Busy;
        }
        let Some(staged) = self.staged.clone() else {
            return HandoffDecision::NoStagedUpdate;
        };
        if install_dir_has_presentations {
            self.dismissed = false;
            self.last_error = None;
            self.blocked_reason = Some(BlockedReason::InstallDirPresentations);
            self.status = StatusState::Blocked;
            return HandoffDecision::BlockedInstallDirPresentations;
        }
        if dirty {
            self.dismissed = false;
            self.last_error = None;
            self.blocked_reason = Some(BlockedReason::UnsavedOrEditing);
            self.status = StatusState::Blocked;
            return HandoffDecision::BlockedDirty;
        }
        if editing_active {
            self.dismissed = false;
            self.last_error = None;
            self.blocked_reason = Some(BlockedReason::UnsavedOrEditing);
            self.status = StatusState::Blocked;
            return HandoffDecision::BlockedEditing;
        }
        self.installing = true;
        self.dismissed = false;
        self.last_error = None;
        self.blocked_reason = None;
        self.status = StatusState::Closing;
        HandoffDecision::Proceed(staged)
    }

    /// Aborts exit if UI-thread revalidation detects unsaved changes, an active
    /// edit, or presentations inside the managed installation directory right
    /// before closing, unfreezing editing and showing the blocked notice.
    pub fn abort_handoff_blocked(&mut self, install_dir_has_presentations: bool) {
        self.installing = false;
        self.dismissed = false;
        self.last_error = None;
        self.blocked_reason = Some(if install_dir_has_presentations {
            BlockedReason::InstallDirPresentations
        } else {
            BlockedReason::UnsavedOrEditing
        });
        self.status = StatusState::Blocked;
    }

    /// Aborts exit if UI-thread revalidation detects unsaved changes or an active
    /// edit right before closing, unfreezing editing and showing the blocked notice.
    pub fn abort_handoff_dirty(&mut self) {
        self.abort_handoff_blocked(false);
    }

    /// Records a handoff failure, unfreezing editing without losing user state
    /// or the staged update so the user can retry.
    ///
    /// Install-directory safety blocks map cleanly back to [`StatusState::Blocked`]
    /// with the localized install-directory guidance.
    pub fn handoff_failed(&mut self, error: UpdateError) {
        self.installing = false;
        self.dismissed = false;
        if is_install_dir_blocked_error(&error) {
            self.last_error = None;
            self.blocked_reason = Some(BlockedReason::InstallDirPresentations);
            self.status = StatusState::Blocked;
            return;
        }
        self.blocked_reason = None;
        match error {
            UpdateError::LaunchFailed(_) => {
                self.last_error = None;
                self.status = StatusState::RelaunchFailed;
            }
            other => {
                self.status = StatusState::Failed(other.message(self.lang));
                self.last_error = Some(other);
            }
        }
    }

    /// Hides the banner cleanly and cancels any active check when dismissed,
    /// synchronously invalidating `check_generation` while preserving future
    /// background recheck scheduling.
    pub fn dismiss_at(&mut self, now: Duration, sample: u64) -> bool {
        if self.installing || matches!(self.status, StatusState::Closing | StatusState::Waiting(_))
        {
            return false;
        }
        let had_in_flight = self.in_flight.take().is_some();
        self.check_generation = self.check_generation.wrapping_add(1);
        self.cancelled = true;
        self.dismissed = true;
        self.blocked_reason = None;
        if had_in_flight {
            self.ensure_future_recheck_scheduled(now, sample);
        }
        match &self.status {
            StatusState::Available(v) => {
                self.dismissed_version = Some(v.clone());
            }
            StatusState::Blocked => {
                if let Some(staged) = &self.staged {
                    self.dismissed_version = Some(staged.version.clone());
                }
                self.status = StatusState::Idle;
                self.last_error = None;
            }
            _ => {
                self.status = StatusState::Idle;
                self.last_error = None;
            }
        }
        true
    }

    /// Hides the banner cleanly and cancels any active check when dismissed.
    /// Returns `true` if dismissal succeeded (and any active worker should be
    /// signalled to cancel), or `false` if blocked by an in-progress install.
    pub fn dismiss(&mut self) -> bool {
        let now = self.last_clock;
        self.dismiss_at(now, 0)
    }
}

trait UpdateHost: ComponentHandle + 'static {
    fn is_rtl(&self) -> bool;
    fn flush_pending_edits(&self) -> bool;
    fn is_dirty(&self) -> bool;
    fn is_editing_active(&self) -> bool;
    fn open_document_path(&self) -> Option<PathBuf>;
    fn relaunch_args(&self, lang: Lang) -> Vec<&'static str>;
    fn apply_update_banner(&self, view: &BannerView);
    fn on_check_updates_action(&self, f: impl FnMut() + 'static);
    fn on_install_update_action(&self, f: impl FnMut() + 'static);
    fn on_dismiss_update_action(&self, f: impl FnMut() + 'static);
    fn on_ui_rtl_changed_action(&self, f: impl FnMut(bool) + 'static);
}

impl UpdateHost for ViewerWindow {
    fn is_rtl(&self) -> bool {
        self.get_ui_rtl()
    }
    fn flush_pending_edits(&self) -> bool {
        true
    }
    fn is_dirty(&self) -> bool {
        false
    }
    fn is_editing_active(&self) -> bool {
        self.get_presenting()
    }
    fn open_document_path(&self) -> Option<PathBuf> {
        let p = self.get_document_path();
        (!p.is_empty()).then(|| PathBuf::from(p.as_str()))
    }
    fn relaunch_args(&self, _lang: Lang) -> Vec<&'static str> {
        Vec::new()
    }
    fn apply_update_banner(&self, view: &BannerView) {
        self.set_update_phase(view.phase);
        self.set_update_message(view.message.as_str().into());
        self.set_update_version(view.version.as_str().into());
        self.set_update_busy(view.busy);
        self.set_update_installing(view.installing);
    }
    fn on_check_updates_action(&self, f: impl FnMut() + 'static) {
        self.on_check_updates(f);
    }
    fn on_install_update_action(&self, f: impl FnMut() + 'static) {
        self.on_install_update(f);
    }
    fn on_dismiss_update_action(&self, f: impl FnMut() + 'static) {
        self.on_dismiss_update(f);
    }
    fn on_ui_rtl_changed_action(&self, f: impl FnMut(bool) + 'static) {
        self.on_ui_rtl_changed(f);
    }
}

impl UpdateHost for EditorWindow {
    fn is_rtl(&self) -> bool {
        self.get_ui_rtl()
    }
    fn flush_pending_edits(&self) -> bool {
        self.invoke_flush()
    }
    fn is_dirty(&self) -> bool {
        self.get_dirty()
    }
    fn is_editing_active(&self) -> bool {
        self.get_editing_active()
            || self.get_pending_edit()
            || self.get_confirm_close()
            || self.get_presenting()
    }
    fn open_document_path(&self) -> Option<PathBuf> {
        let p = self.get_document_path();
        (!p.is_empty()).then(|| PathBuf::from(p.as_str()))
    }
    fn relaunch_args(&self, _lang: Lang) -> Vec<&'static str> {
        vec!["edit"]
    }
    fn apply_update_banner(&self, view: &BannerView) {
        self.set_update_phase(view.phase);
        self.set_update_message(view.message.as_str().into());
        self.set_update_version(view.version.as_str().into());
        self.set_update_busy(view.busy);
        self.set_update_installing(view.installing);
    }
    fn on_check_updates_action(&self, f: impl FnMut() + 'static) {
        self.on_check_updates(f);
    }
    fn on_install_update_action(&self, f: impl FnMut() + 'static) {
        self.on_install_update(f);
    }
    fn on_dismiss_update_action(&self, f: impl FnMut() + 'static) {
        self.on_dismiss_update(f);
    }
    fn on_ui_rtl_changed_action(&self, f: impl FnMut(bool) + 'static) {
        self.on_ui_rtl_changed(f);
    }
}

struct UpdateState {
    model: UpdateModel,
    active_asked: Option<Arc<AtomicBool>>,
    active_cancel: Option<Arc<AtomicBool>>,
    shutdown: Arc<AtomicBool>,
}

impl UpdateState {
    fn sync_ui<W: UpdateHost>(&mut self, ui: &W) {
        self.model.set_lang(Lang::from_rtl(ui.is_rtl()));
        ui.apply_update_banner(&self.model.banner_view());
    }

    fn cancel_active_check(&mut self) {
        if let Some(cancel) = self.active_cancel.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        self.active_asked = None;
    }

    fn mark_shutdown(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.cancel_active_check();
    }
}

type ExitHook<W> = Arc<dyn Fn(&W) + Send + Sync + 'static>;

struct UpdateRuntime<W: UpdateHost> {
    window: slint::Weak<W>,
    state: Arc<Mutex<UpdateState>>,
    backend: Arc<dyn UpdateBackend>,
    on_exit: ExitHook<W>,
    startup_timer: RefCell<Option<slint::Timer>>,
    timer: RefCell<Option<slint::Timer>>,
}

impl<W: UpdateHost> UpdateRuntime<W> {
    fn shutdown(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.mark_shutdown();
        }
        *self.startup_timer.borrow_mut() = None;
        *self.timer.borrow_mut() = None;
    }

    fn refresh_language(&self, rtl: bool) {
        if let Ok(mut state) = self.state.try_lock() {
            let next = Lang::from_rtl(rtl);
            state.model.set_lang(next);
            if let Some(ui) = self.window.upgrade() {
                ui.apply_update_banner(&state.model.banner_view());
            }
        }
    }

    fn spawn_check(&self, kind: CheckKind) {
        let (config, check_id, asked, check_cancel, shutdown, weak_win, weak_state) = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state.shutdown.load(Ordering::Acquire) {
                return;
            }
            state.cancel_active_check();
            let check_id = state.model.check_generation();
            let asked = Arc::new(AtomicBool::new(kind == CheckKind::Manual));
            let check_cancel = Arc::new(AtomicBool::new(false));
            state.active_asked = Some(asked.clone());
            state.active_cancel = Some(check_cancel.clone());
            (
                state.model.config().clone(),
                check_id,
                asked,
                check_cancel,
                state.shutdown.clone(),
                self.window.clone(),
                Arc::downgrade(&self.state),
            )
        };

        let backend = self.backend.clone();
        std::thread::spawn(move || {
            let _span = tracing::info_span!(
                "shara2e7_update_check",
                kind = ?kind,
                check_id,
                version = %config.current_version
            )
            .entered();
            if shutdown.load(Ordering::Acquire) || check_cancel.load(Ordering::Acquire) {
                tracing::debug!("update check cancelled before start");
                return;
            }
            tracing::info!("checking signed release feed and staging updates");
            let result = backend.check_and_stage(&config, &asked, &check_cancel);

            if shutdown.load(Ordering::Acquire) {
                tracing::debug!("update check discarded after shutdown");
                return;
            }

            let now = clock();
            let sample = random_sample();
            let _ = weak_win.upgrade_in_event_loop(move |ui| {
                let Some(state_arc) = weak_state.upgrade() else {
                    return;
                };
                let Ok(mut state) = state_arc.lock() else {
                    return;
                };
                if state.shutdown.load(Ordering::Acquire)
                    || state.model.check_generation() != check_id
                {
                    tracing::debug!(check_id, "ignoring stale update check completion");
                    return;
                }
                state.active_asked = None;
                state.active_cancel = None;
                match &result {
                    Ok(Some(staged)) => {
                        tracing::info!(version = %staged.version, "update staged and ready");
                    }
                    Ok(None) => {
                        tracing::info!("update check completed: up to date");
                    }
                    Err(err) if err.error == UpdateError::Cancelled => {
                        tracing::info!("update check stopped on cancellation");
                    }
                    Err(err) => {
                        tracing::warn!(
                            error = %err.error,
                            cause = ?err.cause,
                            "update check/stage failed"
                        );
                    }
                }
                if state
                    .model
                    .finish_check_for_generation(check_id, now, sample, result)
                {
                    state.sync_ui(&ui);
                }
            });
        });
    }

    fn trigger_manual_check(&self) {
        let action = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state.shutdown.load(Ordering::Acquire) {
                return;
            }
            let action = state.model.request_manual_check(clock());
            match action {
                ManualCheckAction::RejectedInstalling => {
                    // Never touch banner state or spawn a worker while installing.
                    return;
                }
                ManualCheckAction::PromotedExisting => {
                    if let Some(asked) = &state.active_asked {
                        asked.store(true, Ordering::SeqCst);
                    }
                }
                ManualCheckAction::StartWorker
                | ManualCheckAction::AlreadyInFlight
                | ManualCheckAction::RestoredAvailable => {}
            }
            if let Some(ui) = self.window.upgrade() {
                state.sync_ui(&ui);
            }
            action
        };
        if action == ManualCheckAction::StartWorker {
            self.spawn_check(CheckKind::Manual);
        }
    }

    fn trigger_background_tick(&self) {
        let start = {
            let Ok(mut state) = self.state.try_lock() else {
                return;
            };
            if state.shutdown.load(Ordering::Acquire) {
                return;
            }
            state.model.request_background_check(clock(), awake())
        };
        if start {
            self.spawn_check(CheckKind::Background);
        }
    }

    fn trigger_install(&self) {
        let Some(ui) = self.window.upgrade() else {
            return;
        };
        let lang = Lang::from_rtl(ui.is_rtl());
        let relaunch_args = ui.relaunch_args(lang);
        let decision = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state.shutdown.load(Ordering::Acquire) {
                return;
            }
            // Reject early if already busy/installing without touching presentation state.
            if state.model.in_flight().is_some()
                || state.model.is_installing()
                || *state.model.status() == StatusState::Closing
            {
                tracing::debug!("update install handoff ignored: updater busy");
                return;
            }
            if state.model.staged().is_none() {
                tracing::debug!("update install handoff ignored: no staged update");
                return;
            }
            // Check whether the open presentation or existing files reside inside
            // the managed installation directory (which updates replace and delete).
            let install_dir = state.model.config().install_dir.clone();
            let open_in_install_dir = ui
                .open_document_path()
                .is_some_and(|p| is_inside_install_dir(&p, &install_dir));
            let install_dir_scan = scan_install_dir(&install_dir);
            let install_dir_blocked = open_in_install_dir || !install_dir_scan.is_clean();

            // Flush any pending inspector/number/text edits before checking clean state.
            let flushed = ui.flush_pending_edits();
            let dirty = ui.is_dirty();
            let editing_active = !flushed || ui.is_editing_active();
            state.model.set_lang(lang);
            let decision =
                state
                    .model
                    .begin_handoff_checked(dirty, editing_active, install_dir_blocked);
            match &decision {
                HandoffDecision::Proceed(staged) => {
                    tracing::info!(
                        version = %staged.version,
                        "freezing presentation edits and starting update installation handoff"
                    );
                }
                HandoffDecision::BlockedInstallDirPresentations => {
                    tracing::warn!(
                        open_in_install_dir,
                        install_dir_scan = ?install_dir_scan,
                        install_dir = %install_dir.display(),
                        "update install handoff blocked: install directory not verified clean"
                    );
                }
                HandoffDecision::BlockedDirty => {
                    tracing::warn!(
                        "update install handoff blocked: active presentation has unsaved changes"
                    );
                }
                HandoffDecision::BlockedEditing => {
                    tracing::warn!(
                        flushed,
                        "update install handoff blocked: active text, inspector, notes, or dialog edit"
                    );
                }
                HandoffDecision::Busy => {
                    tracing::debug!("update install handoff ignored: updater busy");
                }
                HandoffDecision::NoStagedUpdate => {
                    tracing::debug!("update install handoff ignored: no staged update");
                }
            }
            // Applies `update-installing = true` synchronously before spawning worker.
            state.sync_ui(&ui);
            decision
        };

        let HandoffDecision::Proceed(staged) = decision else {
            return;
        };

        let (config, shutdown, weak_win, weak_state) = {
            let Ok(state) = self.state.lock() else {
                return;
            };
            (
                state.model.config().clone(),
                state.shutdown.clone(),
                self.window.clone(),
                Arc::downgrade(&self.state),
            )
        };
        let backend = self.backend.clone();
        let on_exit = self.on_exit.clone();

        std::thread::spawn(move || {
            let _span = tracing::info_span!(
                "shara2e7_update_handoff",
                version = %staged.version,
                target = %staged.target
            )
            .entered();
            if shutdown.load(Ordering::Acquire) {
                return;
            }
            let outcome = ensure_install_dir_safe_for_handoff(&config.install_dir)
                .and_then(|()| backend.handoff(&config, &staged, lang, &relaunch_args));
            let _ = weak_win.upgrade_in_event_loop(move |ui| {
                let Some(state_arc) = weak_state.upgrade() else {
                    return;
                };
                match outcome {
                    Ok(()) => {
                        let already_shutdown = state_arc
                            .lock()
                            .ok()
                            .is_some_and(|s| s.shutdown.load(Ordering::Acquire));
                        if already_shutdown {
                            return;
                        }
                        // Defense-in-depth: revalidate clean state and install-dir safety
                        // on UI thread right before closing so user presentations can never
                        // be lost.
                        let open_in_install_dir = ui
                            .open_document_path()
                            .is_some_and(|p| is_inside_install_dir(&p, &config.install_dir));
                        let install_dir_scan = scan_install_dir(&config.install_dir);
                        let install_dir_blocked =
                            open_in_install_dir || !install_dir_scan.is_clean();
                        if install_dir_blocked || ui.is_dirty() || ui.is_editing_active() {
                            tracing::warn!(
                                version = %staged.version,
                                install_dir_blocked,
                                install_dir_scan = ?install_dir_scan,
                                dirty = ui.is_dirty(),
                                editing_active = ui.is_editing_active(),
                                "presentation became unsafe before exit; aborting update exit and unfreezing editor"
                            );
                            if let Ok(mut state) = state_arc.lock() {
                                state.model.abort_handoff_blocked(install_dir_blocked);
                                state.sync_ui(&ui);
                            }
                            return;
                        }
                        tracing::info!(
                            version = %staged.version,
                            "update handoff succeeded and presentation verified clean; closing window"
                        );
                        if let Ok(mut state) = state_arc.lock() {
                            state.mark_shutdown();
                        }
                        on_exit(&ui);
                    }
                    Err(err) => {
                        tracing::warn!(
                            version = %staged.version,
                            error = %err,
                            blocked = is_install_dir_blocked_error(&err),
                            "update handoff failed; unfreezing editor and preserving user session"
                        );
                        if let Ok(mut state) = state_arc.lock() {
                            if state.shutdown.load(Ordering::Acquire) {
                                return;
                            }
                            state.model.handoff_failed(err);
                            state.sync_ui(&ui);
                        }
                    }
                }
            });
        });
    }

    fn trigger_dismiss(&self) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        if !state.model.dismiss_at(clock(), random_sample()) {
            tracing::debug!("ignoring dismiss while installation handoff is in progress");
            return;
        }
        tracing::info!(
            generation = state.model.check_generation(),
            "dismissing update banner, invalidating active generation, and cancelling any in-flight check"
        );
        state.cancel_active_check();
        if let Some(ui) = self.window.upgrade() {
            state.sync_ui(&ui);
        }
    }
}

impl<W: UpdateHost> Drop for UpdateRuntime<W> {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(windows)]
fn run_platform_handoff(
    updater: &Updater,
    staged: &StagedUpdate,
    lang: Lang,
) -> Result<(), UpdateError> {
    let result = updater.handoff_windows_in_app(staged, lang)?;
    tracing::info!(
        version = %staged.version,
        ?result,
        "launched Windows maktab-setup installer for in-app self-update"
    );
    Ok(())
}

#[cfg(not(windows))]
fn run_platform_handoff(
    updater: &Updater,
    staged: &StagedUpdate,
    relaunch_args: &[&str],
) -> Result<(), UpdateError> {
    let installed_dir = updater.handoff_unix_archive(staged, Some(Path::new("shara2e7")))?;
    let exe = installed_dir.join("shara2e7");
    tracing::info!(
        version = %staged.version,
        exe = %exe.display(),
        args = ?relaunch_args,
        "installed Unix update archive; launching updated executable"
    );
    std::process::Command::new(&exe)
        .args(relaunch_args)
        .spawn()
        .map_err(|e| UpdateError::LaunchFailed(e.to_string()))?;
    Ok(())
}

/// Handle held by window close handlers (and tests) to cancel background checks
/// cleanly when a window closes or the handle is dropped.
pub struct UpdateHandle {
    shutdown: Box<dyn Fn()>,
}

impl UpdateHandle {
    pub fn shutdown(&self) {
        (self.shutdown)();
    }
}

impl Drop for UpdateHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn attach_host_with_backend<W: UpdateHost>(
    ui: &W,
    config: UpdateConfig,
    installed: bool,
    backend: Arc<dyn UpdateBackend>,
    on_exit: ExitHook<W>,
) -> Rc<UpdateHandle> {
    let lang = Lang::from_rtl(ui.is_rtl());
    tracing::debug!(installed, ?lang, "attached in-app updater controller");
    let shared = Rc::new(UpdateRuntime {
        window: ui.as_weak(),
        state: Arc::new(Mutex::new(UpdateState {
            model: UpdateModel::new(config, installed, lang),
            active_asked: None,
            active_cancel: None,
            shutdown: Arc::new(AtomicBool::new(false)),
        })),
        backend,
        on_exit,
        startup_timer: RefCell::new(None),
        timer: RefCell::new(None),
    });

    if let Ok(mut state) = shared.state.lock() {
        state.sync_ui(ui);
    }

    if installed {
        let startup_timer = slint::Timer::default();
        let weak_rt = Rc::downgrade(&shared);
        startup_timer.start(
            slint::TimerMode::SingleShot,
            STARTUP_CHECK_DELAY,
            move || {
                if let Some(rt) = weak_rt.upgrade() {
                    rt.trigger_background_tick();
                }
            },
        );
        *shared.startup_timer.borrow_mut() = Some(startup_timer);

        let timer = slint::Timer::default();
        let weak_rt = Rc::downgrade(&shared);
        timer.start(slint::TimerMode::Repeated, RECHECK_TICK, move || {
            if let Some(rt) = weak_rt.upgrade() {
                rt.trigger_background_tick();
            }
        });
        *shared.timer.borrow_mut() = Some(timer);
    }

    let c = shared.clone();
    ui.on_check_updates_action(move || c.trigger_manual_check());
    let c = shared.clone();
    ui.on_install_update_action(move || c.trigger_install());
    let c = shared.clone();
    ui.on_dismiss_update_action(move || c.trigger_dismiss());
    let weak_lang = Rc::downgrade(&shared);
    ui.on_ui_rtl_changed_action(move |rtl| {
        if let Some(rt) = weak_lang.upgrade() {
            rt.refresh_language(rtl);
        }
    });

    let weak_stop = Rc::downgrade(&shared);
    Rc::new(UpdateHandle {
        shutdown: Box::new(move || {
            if let Some(rt) = weak_stop.upgrade() {
                rt.shutdown();
            }
        }),
    })
}

fn attach_host<W: UpdateHost>(ui: &W) -> Option<Rc<UpdateHandle>> {
    let _span = tracing::info_span!("shara2e7_update_attach").entered();
    let config = match default_update_config() {
        Ok(cfg) => cfg,
        Err(err) => {
            tracing::warn!(error = %err, "could not initialize in-app updater config");
            return None;
        }
    };
    if let Err(err) = recover_interrupted_install(&config.install_dir, &config.app_name) {
        tracing::warn!(error = %err, "failed to recover interrupted install backup");
    }
    let installed = current_exe_is_installed(&config.install_dir);
    let backend: Arc<dyn UpdateBackend> = Arc::new(ProductionUpdateBackend);
    let on_exit: ExitHook<W> = Arc::new(|ui: &W| {
        let _ = ui.hide();
        let _ = slint::quit_event_loop();
    });
    Some(attach_host_with_backend(
        ui, config, installed, backend, on_exit,
    ))
}

/// Attaches the signed in-app updater to a [`ViewerWindow`].
pub(crate) fn attach_viewer(ui: &ViewerWindow) -> Option<Rc<UpdateHandle>> {
    attach_host(ui)
}

/// Attaches the signed in-app updater to an [`EditorWindow`].
pub(crate) fn attach_editor(ui: &EditorWindow) -> Option<Rc<UpdateHandle>> {
    attach_host(ui)
}

/// Attaches the real production update controller to an [`EditorWindow`] with
/// an injectable [`UpdateBackend`] and exit hook (for integration tests).
pub fn attach_editor_with_backend(
    ui: &EditorWindow,
    config: UpdateConfig,
    installed: bool,
    backend: Arc<dyn UpdateBackend>,
    on_exit: Arc<dyn Fn() + Send + Sync + 'static>,
) -> Rc<UpdateHandle> {
    let exit_hook: ExitHook<EditorWindow> = Arc::new(move |_ui| {
        on_exit();
    });
    attach_host_with_backend(ui, config, installed, backend, exit_hook)
}

/// Attaches the real production update controller to a [`ViewerWindow`] with
/// an injectable [`UpdateBackend`] and exit hook (for integration tests).
pub fn attach_viewer_with_backend(
    ui: &ViewerWindow,
    config: UpdateConfig,
    installed: bool,
    backend: Arc<dyn UpdateBackend>,
    on_exit: Arc<dyn Fn() + Send + Sync + 'static>,
) -> Rc<UpdateHandle> {
    let exit_hook: ExitHook<ViewerWindow> = Arc::new(move |_ui| {
        on_exit();
    });
    attach_host_with_backend(ui, config, installed, backend, exit_hook)
}

#[cfg(test)]
mod tests {
    use super::*;
    use maktab_kit::update::{RECHECK_FLOOR, ReleaseAsset};
    use std::path::PathBuf;

    fn sample_staged(version: &str) -> StagedUpdate {
        StagedUpdate {
            version: version.to_owned(),
            target: "windows-x64".to_owned(),
            path: PathBuf::from("Shara2e7Setup-test.exe"),
            asset: ReleaseAsset {
                size: 1024,
                sha256: "0".repeat(64),
                url: None,
                filename: None,
            },
        }
    }

    fn test_config() -> UpdateConfig {
        let key = parse_release_public_key(RELEASE_PUB_HEX).unwrap();
        let mut cfg = UpdateConfig::with_dirs(
            "Shara2e7",
            "شرائح",
            "0.1.6",
            "https://github.com/Hamza-Labs-Core/Shara2e7/releases/latest/download/release.json",
            key,
            PathBuf::from("/tmp/shara2e7-install"),
            PathBuf::from("/tmp/shara2e7-staging"),
        );
        cfg.authenticode_policy = AuthenticodePolicy::RequireValid;
        cfg
    }

    #[test]
    fn release_pub_decodes_to_valid_ed25519_key_and_builds_require_valid_config() {
        assert_eq!(RELEASE_PUB_HEX.trim().len(), 64);
        assert_eq!(
            RELEASE_PUB_HEX.trim(),
            "4270b7b73dc50a417c3b0dbec9c2c04ae5182ca0900a831fc344202195a72464"
        );
        let key_bytes = parse_release_public_key(RELEASE_PUB_HEX)
            .expect("packaging/release.pub must decode to a valid 32-byte Ed25519 key");
        let verifying_key = verifying_key_from_bytes(&key_bytes)
            .expect("decoded bytes must form a valid Ed25519 VerifyingKey");
        assert_eq!(verifying_key.as_bytes(), &key_bytes);

        let cfg = build_update_config("0.1.6", RELEASE_PUB_HEX)
            .expect("UpdateConfig::for_github_repo must succeed");
        assert_eq!(cfg.app_name, "Shara2e7");
        assert_eq!(cfg.app_name_ar, "شرائح");
        assert_eq!(cfg.verifying_key, key_bytes);
        assert_eq!(cfg.authenticode_policy, AuthenticodePolicy::RequireValid);
        assert_eq!(
            cfg.feed_url,
            "https://github.com/Hamza-Labs-Core/Shara2e7/releases/latest/download/release.json"
        );
        assert!(
            cfg.log_file
                .as_ref()
                .is_some_and(|p| p.ends_with("update.log"))
        );
    }

    #[test]
    fn invalid_release_pub_hex_is_rejected() {
        assert!(parse_release_public_key("not-hex").is_err());
        assert!(parse_release_public_key("abcd").is_err());
    }

    #[test]
    fn manual_up_to_date_shows_bilingual_status_while_auto_stays_silent() {
        let mut auto_model = UpdateModel::new(test_config(), true, Lang::En);
        assert!(
            auto_model.request_background_check(Duration::from_secs(5), Duration::from_secs(5))
        );
        assert_eq!(auto_model.banner_view().phase, UpdatePhase::Idle);
        auto_model.finish_check(Duration::from_secs(6), 0, Ok(None));
        assert_eq!(*auto_model.status(), StatusState::Idle);
        assert_eq!(auto_model.banner_view().phase, UpdatePhase::Idle);
        assert!(auto_model.banner_view().message.is_empty());

        let mut manual_model = UpdateModel::new(test_config(), false, Lang::En);
        assert_eq!(
            manual_model.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::StartWorker
        );
        assert_eq!(manual_model.banner_view().phase, UpdatePhase::Checking);
        assert!(manual_model.banner_view().busy);
        assert!(!manual_model.banner_view().installing);
        manual_model.finish_check(Duration::from_secs(11), 0, Ok(None));
        assert_eq!(*manual_model.status(), StatusState::Latest);
        let en_view = manual_model.banner_view();
        assert_eq!(en_view.phase, UpdatePhase::Latest);
        assert_eq!(en_view.message, "You have the latest version.");
        assert!(!en_view.busy);

        manual_model.set_lang(Lang::Ar);
        let ar_view = manual_model.banner_view();
        assert_eq!(ar_view.phase, UpdatePhase::Latest);
        assert_eq!(ar_view.message, "لديك أحدث إصدار.");
    }

    #[test]
    fn auto_offline_error_is_silent_and_manual_error_can_retry() {
        let mut bg = UpdateModel::new(test_config(), true, Lang::En);
        assert!(bg.request_background_check(Duration::from_secs(5), Duration::from_secs(5)));
        bg.finish_check(
            Duration::from_secs(6),
            0,
            Err(TransferError {
                error: UpdateError::Network("offline".into()),
                cause: TransferCause::Offline,
            }),
        );
        assert_eq!(bg.banner_view().phase, UpdatePhase::Idle);
        assert!(bg.banner_view().message.is_empty());

        let mut manual = UpdateModel::new(test_config(), false, Lang::En);
        assert_eq!(
            manual.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::StartWorker
        );
        manual.finish_check(
            Duration::from_secs(12),
            0,
            Err(TransferError {
                error: UpdateError::Network("offline".into()),
                cause: TransferCause::Offline,
            }),
        );
        let err_en = manual.banner_view();
        assert_eq!(err_en.phase, UpdatePhase::Failed);
        assert!(
            err_en
                .message
                .contains("Could not reach the update server.")
        );
        assert!(!err_en.busy);

        manual.set_lang(Lang::Ar);
        let err_ar = manual.banner_view();
        assert_eq!(err_ar.phase, UpdatePhase::Failed);
        assert!(err_ar.message.contains("تعذّر الوصول إلى خادم التحديثات."));

        assert_eq!(
            manual.request_manual_check(Duration::from_secs(20)),
            ManualCheckAction::StartWorker
        );
        assert_eq!(manual.banner_view().phase, UpdatePhase::Checking);
        assert!(manual.banner_view().busy);
    }

    #[test]
    fn available_handoff_is_blocked_when_dirty_or_mid_edit_and_freezes_while_installing() {
        let mut model = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(5)),
            ManualCheckAction::StartWorker
        );
        let staged = sample_staged("0.2.0");
        model.finish_check(Duration::from_secs(6), 0, Ok(Some(staged.clone())));

        let avail = model.banner_view();
        assert_eq!(avail.phase, UpdatePhase::Available);
        assert_eq!(avail.version, "0.2.0");
        assert_eq!(avail.message, "Shara2e7 0.2.0 is available.");
        assert!(!avail.installing);

        model.set_lang(Lang::Ar);
        assert_eq!(
            model.banner_view().message,
            "الإصدار 0.2.0 من شرائح متاح الآن."
        );
        model.set_lang(Lang::En);

        // Dirty presentation refuses handoff safely and does not freeze.
        assert_eq!(
            model.begin_handoff(true, false),
            HandoffDecision::BlockedDirty
        );
        assert!(model.is_blocked_with_staged());
        assert!(!model.is_installing());
        let blocked = model.banner_view();
        assert_eq!(blocked.phase, UpdatePhase::Blocked);
        assert_eq!(blocked.message, "Finish saving before updating.");
        assert!(!blocked.busy);
        assert!(!blocked.installing);

        // Manual check after Blocked restores Available without auto-installing!
        assert_eq!(
            model.request_manual_check(Duration::from_secs(7)),
            ManualCheckAction::RestoredAvailable
        );
        assert_eq!(model.banner_view().phase, UpdatePhase::Available);
        assert!(!model.is_installing());

        // Active edit blocks handoff safely.
        assert_eq!(
            model.begin_handoff(false, true),
            HandoffDecision::BlockedEditing
        );
        assert!(model.is_blocked_with_staged());
        assert!(!model.is_installing());
        model.set_lang(Lang::Ar);
        assert_eq!(model.banner_view().message, "أكمل الحفظ قبل التحديث.");

        // Clean state proceeds and sets installing=true.
        assert_eq!(
            model.begin_handoff(false, false),
            HandoffDecision::Proceed(staged)
        );
        assert!(model.is_installing());
        let closing = model.banner_view();
        assert_eq!(closing.phase, UpdatePhase::Closing);
        assert!(closing.busy);
        assert!(closing.installing);

        // Manual checks, background checks, dismiss, and duplicate handoffs are all
        // rejected while installation is in progress.
        assert_eq!(
            model.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::RejectedInstalling
        );
        assert_eq!(model.banner_view().phase, UpdatePhase::Closing);
        assert!(model.is_installing());
        assert!(!model.request_background_check(
            Duration::from_secs(10) + RECHECK_FLOOR + Duration::from_secs(60),
            Duration::from_secs(10) + RECHECK_FLOOR + Duration::from_secs(60)
        ));
        assert!(!model.dismiss());
        assert_eq!(model.begin_handoff(false, false), HandoffDecision::Busy);

        // If handoff fails, installing clears (unfreezing edits) and staged is preserved.
        model.handoff_failed(UpdateError::LaunchFailed("spawn failed".into()));
        assert!(!model.is_installing());
        assert_eq!(model.banner_view().phase, UpdatePhase::RelaunchFailed);
        assert!(!model.banner_view().busy);
        assert!(!model.banner_view().installing);
        assert!(model.staged().is_some());
    }

    #[test]
    fn abort_handoff_dirty_unfreezes_and_restores_blocked_notice() {
        let mut model = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(5)),
            ManualCheckAction::StartWorker
        );
        model.finish_check(Duration::from_secs(6), 0, Ok(Some(sample_staged("0.2.0"))));
        assert!(matches!(
            model.begin_handoff(false, false),
            HandoffDecision::Proceed(_)
        ));
        assert!(model.is_installing());

        model.abort_handoff_dirty();
        assert!(!model.is_installing());
        assert_eq!(model.banner_view().phase, UpdatePhase::Blocked);
        assert!(!model.banner_view().installing);
        assert!(model.staged().is_some());
    }

    #[test]
    fn cancelled_check_returns_idle_without_error_banner() {
        let mut model = UpdateModel::new(test_config(), false, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::StartWorker
        );
        model.finish_check(
            Duration::from_secs(11),
            0,
            Err(TransferError {
                error: UpdateError::Cancelled,
                cause: TransferCause::Stalled,
            }),
        );
        assert_eq!(*model.status(), StatusState::Idle);
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);
        assert!(!model.banner_view().busy);
        assert!(model.banner_view().message.is_empty());

        // Dismiss during active manual check cancels cleanly.
        assert_eq!(
            model.request_manual_check(Duration::from_secs(12)),
            ManualCheckAction::StartWorker
        );
        assert!(model.dismiss());
        assert_eq!(model.in_flight(), None);
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);
    }

    #[test]
    fn dismiss_hides_banner_and_concurrent_background_check_promotes_cleanly() {
        let mut model = UpdateModel::new(test_config(), true, Lang::En);
        assert!(model.request_background_check(Duration::from_secs(5), Duration::from_secs(5)));
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);

        assert_eq!(
            model.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::PromotedExisting
        );
        let checking_en = model.banner_view();
        assert_eq!(checking_en.phase, UpdatePhase::Checking);
        assert!(checking_en.busy);
        assert!(
            checking_en.message.contains("Checking") && checking_en.message.contains("downloading")
        );
        model.set_lang(Lang::Ar);
        let checking_ar = model.banner_view();
        assert!(checking_ar.message.contains("التحقق") && checking_ar.message.contains("تنزيلها"));
        model.set_lang(Lang::En);

        assert_eq!(
            model.request_manual_check(Duration::from_secs(11)),
            ManualCheckAction::AlreadyInFlight
        );

        model.finish_check(Duration::from_secs(15), 0, Ok(Some(sample_staged("0.2.0"))));
        assert_eq!(model.banner_view().phase, UpdatePhase::Available);
        assert!(model.dismiss());
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);
        assert!(model.banner_view().message.is_empty());

        let later = Duration::from_secs(15) + RECHECK_FLOOR + Duration::from_secs(10);
        assert!(!model.request_background_check(later, later));
    }

    #[test]
    fn dismissed_check_cannot_resurrect_and_preserves_future_background_recheck() {
        use maktab_kit::update::{RECHECK_INTERVAL, RECHECK_JITTER};
        let mut model = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(10)),
            ManualCheckAction::StartWorker
        );
        let gen1 = model.check_generation();
        assert!(model.dismiss_at(Duration::from_secs(11), 0));
        assert_ne!(model.check_generation(), gen1);
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);

        // Stale completion for old generation is rejected cleanly.
        assert!(!model.finish_check_for_generation(
            gen1,
            Duration::from_secs(12),
            0,
            Ok(Some(sample_staged("0.2.0"))),
        ));
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);
        assert!(model.staged().is_none());

        // Even a completion with the current generation while in_flight is None is rejected.
        let gen2 = model.check_generation();
        assert!(!model.finish_check_for_generation(
            gen2,
            Duration::from_secs(12),
            0,
            Ok(Some(sample_staged("0.2.0"))),
        ));
        assert_eq!(model.banner_view().phase, UpdatePhase::Idle);
        assert!(model.staged().is_none());

        // Future background recheck remains scheduled and runs when due.
        let future =
            Duration::from_secs(11) + RECHECK_INTERVAL + RECHECK_JITTER + Duration::from_secs(60);
        assert!(model.request_background_check(future, future));
    }

    #[test]
    fn install_dir_presentations_block_handoff_with_bilingual_notice_and_path_helpers_work() {
        let root = std::env::temp_dir().join(format!(
            "shara2e7-install-guard-unit-{}",
            std::process::id()
        ));
        let install_dir = root.join("Shara2e7");
        let sub_dir = install_dir.join("nested");
        let sibling_dir = root.join("Shara2e7-other");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&sub_dir).unwrap();
        std::fs::create_dir_all(&sibling_dir).unwrap();

        // Default save path is always absolute and outside install_dir.
        let save = default_save_path(false, Some(&install_dir));
        let export = default_save_path(true, Some(&install_dir));
        assert!(save.is_absolute());
        assert!(export.is_absolute());
        assert_eq!(save.file_name().unwrap(), "Presentation.pptx");
        assert_eq!(export.file_name().unwrap(), "Export.pptx");
        assert!(!is_inside_install_dir(&save, &install_dir));
        assert!(!is_inside_install_dir(&export, &install_dir));

        // Direct, nested, non-existent parent traversal, and case-differing paths inside install_dir are caught.
        assert!(is_inside_install_dir(
            &install_dir.join("deck.pptx"),
            &install_dir
        ));
        assert!(is_inside_install_dir(
            &install_dir.join("missing").join("..").join("deck.pptx"),
            &install_dir
        ));
        assert!(is_inside_install_dir(
            &sub_dir.join("deep.pptx"),
            &install_dir
        ));
        assert!(!is_inside_install_dir(
            &sibling_dir.join("deck.pptx"),
            &install_dir
        ));
        #[cfg(windows)]
        {
            let upper =
                PathBuf::from(install_dir.to_string_lossy().to_ascii_uppercase()).join("CASE.PPTX");
            assert!(is_inside_install_dir(&upper, &install_dir));
        }

        // Scanning install_dir detects .pptx / .odp / .ppt files.
        assert_eq!(scan_install_dir(&install_dir), InstallDirScan::Clean);
        assert!(!has_presentations_in_dir(&install_dir));
        let stray = sub_dir.join("legacy.pptx");
        std::fs::write(&stray, b"dummy").unwrap();
        assert!(has_presentations_in_dir(&install_dir));
        assert!(matches!(
            find_presentations_in_dir(&install_dir),
            InstallDirScan::ContainsPresentations(files) if files.len() == 1
        ));

        // Model blocks handoff with bilingual install-dir notice.
        let mut model = UpdateModel::new(test_config(), true, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(5)),
            ManualCheckAction::StartWorker
        );
        model.finish_check(Duration::from_secs(6), 0, Ok(Some(sample_staged("0.2.0"))));
        assert_eq!(
            model.begin_handoff_checked(false, false, true),
            HandoffDecision::BlockedInstallDirPresentations
        );
        let en = model.banner_view();
        assert_eq!(en.phase, UpdatePhase::Blocked);
        assert!(en.message.contains("installation folder"));
        model.set_lang(Lang::Ar);
        let ar = model.banner_view();
        assert_eq!(ar.phase, UpdatePhase::Blocked);
        assert!(ar.message.contains("مجلد تثبيت التطبيق"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn not_installed_skips_background_checks() {
        let mut model = UpdateModel::new(test_config(), false, Lang::En);
        assert!(
            !model.request_background_check(Duration::from_secs(120), Duration::from_secs(120))
        );
        assert_eq!(model.in_flight(), None);
    }

    #[test]
    fn install_dir_scan_fails_closed_on_depth_cap_entry_cap_and_errors() {
        let root = std::env::temp_dir().join(format!(
            "shara2e7-install-scan-failclosed-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        // (a) Presentation nested >8 levels deep hits depth cap -> Incomplete (blocked).
        let deep_root = root.join("deep-install");
        let mut nested = deep_root.clone();
        for level in 1..=9 {
            nested = nested.join(format!("d{level}"));
        }
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("hidden.pptx"), b"pptx").unwrap();

        let deep_scan = scan_install_dir(&deep_root);
        assert!(
            matches!(deep_scan, InstallDirScan::Incomplete(_)),
            "expected Incomplete when nesting exceeds depth cap, got {deep_scan:?}"
        );
        assert!(!deep_scan.is_clean());
        assert!(has_presentations_in_dir(&deep_root));

        // Entry cap hit -> Incomplete (blocked), never silently Clean.
        let cap_root = root.join("cap-install");
        std::fs::create_dir_all(&cap_root).unwrap();
        for i in 0..5 {
            std::fs::write(cap_root.join(format!("file-{i}.txt")), b"ok").unwrap();
        }
        let cap_scan = scan_install_dir_with_limits(&cap_root, 8, 4);
        assert!(
            matches!(cap_scan, InstallDirScan::Incomplete(_)),
            "expected Incomplete when entry count exceeds cap, got {cap_scan:?}"
        );

        // (b) Non-directory path fails closed.
        let regular_file = root.join("not-a-dir.txt");
        std::fs::write(&regular_file, b"hi").unwrap();
        let file_scan = scan_install_dir(&regular_file);
        assert!(
            matches!(file_scan, InstallDirScan::Incomplete(_)),
            "expected Incomplete for non-directory install path, got {file_scan:?}"
        );
        assert!(has_presentations_in_dir(&regular_file));

        // (c) read_dir error, ReadDir item error, and file_type error all fail closed.
        let err_root = root.join("err-install");
        std::fs::create_dir_all(&err_root).unwrap();

        let read_dir_err = scan_install_dir_with(
            &err_root,
            8,
            64,
            |_| -> std::io::Result<std::iter::Empty<std::io::Result<ScannedEntry>>> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "simulated read_dir failure",
                ))
            },
        );
        assert!(matches!(read_dir_err, InstallDirScan::Incomplete(_)));

        let entry_err = scan_install_dir_with(&err_root, 8, 64, |_| {
            Ok(std::iter::once(Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "simulated unreadable entry",
            ))))
        });
        assert!(matches!(entry_err, InstallDirScan::Incomplete(_)));

        let ft_err = scan_install_dir_with(&err_root, 8, 64, |dir| {
            Ok(std::iter::once(Ok(ScannedEntry {
                path: dir.join("unreadable"),
                kind: Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "simulated file_type failure",
                )),
            })))
        });
        assert!(matches!(ft_err, InstallDirScan::Incomplete(_)));

        // On Unix (non-root), verify an actual chmod 0o000 subdirectory fails closed.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perm_root = root.join("perm-install");
            let locked = perm_root.join("locked");
            std::fs::create_dir_all(&locked).unwrap();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            if std::fs::read_dir(&locked).is_err() {
                let perm_scan = scan_install_dir(&perm_root);
                assert!(
                    matches!(perm_scan, InstallDirScan::Incomplete(_)),
                    "unreadable subdir must fail closed, got {perm_scan:?}"
                );
                assert!(has_presentations_in_dir(&perm_root));
            }
            let _ = std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755));
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn production_handoff_revalidates_install_dir_and_maps_blocked_cleanly() {
        let root = std::env::temp_dir().join(format!(
            "shara2e7-prod-handoff-guard-{}",
            std::process::id()
        ));
        let install_dir = root.join("install");
        let staging_dir = root.join("staging");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&install_dir).unwrap();
        std::fs::create_dir_all(&staging_dir).unwrap();

        let key = parse_release_public_key(RELEASE_PUB_HEX).unwrap();
        let mut cfg = UpdateConfig::with_dirs(
            "Shara2e7",
            "شرائح",
            "0.1.6",
            "https://github.com/Hamza-Labs-Core/Shara2e7/releases/latest/download/release.json",
            key,
            install_dir.clone(),
            staging_dir,
        );
        cfg.authenticode_policy = AuthenticodePolicy::RequireValid;
        let staged = sample_staged("0.2.0");

        // Place a presentation inside install_dir -> ProductionUpdateBackend::handoff
        // must abort with an install-dir blocked error BEFORE invoking platform handoff.
        let deck = install_dir.join("late.pptx");
        std::fs::write(&deck, b"pptx").unwrap();
        let backend = ProductionUpdateBackend;
        let err = backend
            .handoff(&cfg, &staged, Lang::En, &[])
            .expect_err("handoff must abort when presentation exists in install_dir");
        assert!(
            is_install_dir_blocked_error(&err),
            "expected install-dir blocked error, got {err:?}"
        );

        // UpdateModel maps the blocked handoff error back to Blocked + unfreezes editing.
        let mut model = UpdateModel::new(cfg.clone(), true, Lang::En);
        assert_eq!(
            model.request_manual_check(Duration::from_secs(5)),
            ManualCheckAction::StartWorker
        );
        model.finish_check(Duration::from_secs(6), 0, Ok(Some(staged.clone())));
        assert!(matches!(
            model.begin_handoff(false, false),
            HandoffDecision::Proceed(_)
        ));
        assert!(model.is_installing());

        model.handoff_failed(err);
        assert!(!model.is_installing());
        assert!(model.staged().is_some());
        let view_en = model.banner_view();
        assert_eq!(view_en.phase, UpdatePhase::Blocked);
        assert!(view_en.message.contains("installation folder"));
        model.set_lang(Lang::Ar);
        let view_ar = model.banner_view();
        assert_eq!(view_ar.phase, UpdatePhase::Blocked);
        assert!(view_ar.message.contains("مجلد تثبيت التطبيق"));

        // Incomplete scan (>8 levels deep) also aborts ProductionUpdateBackend::handoff.
        std::fs::remove_file(&deck).unwrap();
        let mut deep = install_dir.clone();
        for level in 1..=9 {
            deep = deep.join(format!("d{level}"));
        }
        std::fs::create_dir_all(&deep).unwrap();
        let deep_err = backend
            .handoff(&cfg, &staged, Lang::En, &[])
            .expect_err("handoff must abort on incomplete install-dir scan");
        assert!(
            is_install_dir_blocked_error(&deep_err),
            "expected install-dir blocked error for incomplete scan, got {deep_err:?}"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn is_inside_install_dir_validates_destination_parent_and_symlinks() {
        let root = std::env::temp_dir().join(format!(
            "shara2e7-symlink-parent-guard-{}",
            std::process::id()
        ));
        let install_dir = root.join("install");
        let outside_dir = root.join("outside");
        let sibling_dir = root.join("install-other");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&install_dir).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();
        std::fs::create_dir_all(&sibling_dir).unwrap();

        let outside_file = outside_dir.join("target.pptx");
        std::fs::write(&outside_file, b"outside").unwrap();
        let inside_file = install_dir.join("inside.pptx");
        std::fs::write(&inside_file, b"inside").unwrap();

        // Parent-path validation always catches direct and lexical parent paths inside install_dir.
        assert!(is_inside_install_dir(
            &install_dir.join("new.pptx"),
            &install_dir
        ));
        assert!(is_inside_install_dir(
            &install_dir.join("nonexistent").join("..").join("new.pptx"),
            &install_dir
        ));
        assert!(!is_inside_install_dir(&outside_file, &install_dir));
        assert!(!is_inside_install_dir(
            &sibling_dir.join("safe.pptx"),
            &install_dir
        ));
        assert!(!is_inside_install_dir(
            &root.join("safe.pptx"),
            &install_dir
        ));

        // Symlink inside install_dir pointing to an existing file outside install_dir
        // MUST still be rejected because atomic rename replaces the symlink inside install_dir.
        let link_in_install = install_dir.join("escape.pptx");
        #[cfg(unix)]
        let symlink_res = std::os::unix::fs::symlink(&outside_file, &link_in_install);
        #[cfg(windows)]
        let symlink_res = std::os::windows::fs::symlink_file(&outside_file, &link_in_install);

        match symlink_res {
            Ok(()) => {
                assert!(
                    is_inside_install_dir(&link_in_install, &install_dir),
                    "symlink inside install_dir pointing outside must be rejected"
                );
                assert!(
                    is_inside_install_dir(
                        &install_dir.join("missing").join("..").join("escape.pptx"),
                        &install_dir
                    ),
                    "traversing to symlink inside install_dir must be rejected"
                );

                // Reverse case: symlink outside install_dir pointing inside install_dir.
                let link_outside = outside_dir.join("to-install.pptx");
                #[cfg(unix)]
                let rev_res = std::os::unix::fs::symlink(&inside_file, &link_outside);
                #[cfg(windows)]
                let rev_res = std::os::windows::fs::symlink_file(&inside_file, &link_outside);
                if rev_res.is_ok() {
                    assert!(
                        is_inside_install_dir(&link_outside, &install_dir),
                        "symlink outside install_dir pointing inside must be rejected"
                    );
                }
            }
            #[cfg(windows)]
            Err(err)
                if err.kind() == std::io::ErrorKind::PermissionDenied
                    || err.raw_os_error() == Some(1314) =>
            {
                // OS denied symlink creation privileges on this Windows host;
                // parent-path logic was still verified directly above.
            }
            Err(err) => panic!("unexpected error creating symlink in test: {err}"),
        }

        let _ = std::fs::remove_dir_all(&root);
    }
}
