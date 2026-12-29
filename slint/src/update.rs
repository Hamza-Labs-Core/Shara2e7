// SPDX-License-Identifier: MPL-2.0
//! Signed in-app self-update controller for Shara2e7, built on `maktab_kit::update`.
//!
//! Connects `EditorWindow` to:
//! - Manual "Check for updates" from the command palette and banner retry button
//! - Quiet background scheduled checks (~5s after startup, then respecting
//!   `maktab_kit::update::schedule`), silent on up-to-date or offline
//! - Installing through `maktab_kit::update::peers`: every window of the app
//!   is asked first, each saves its presentation or keeps the update from
//!   happening, and the presentations come back afterwards
//! - Answering the same question when another window installs the update
//! - Cooperative cancellation on dismiss or window shutdown

use crate::{EditorWindow, UpdatePhase};
pub use maktab_kit::update::InstallDirSafety;
use maktab_kit::update::{
    AuthenticodePolicy, InstallMode, Lang, StatusState, UpdateConfig, UpdateController,
    UpdateError, UpdateHost, UpdatePhase as Phase, UpdateView, decode_hex, default_install_dir,
    path_is_inside_dir,
    peers::{Answer, Stopped},
    scan_install_dir_safety, verifying_key_from_bytes,
};
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

/// Committed Ed25519 public verification key for `Hamza-Labs-Core/Shara2e7` releases.
pub const RELEASE_PUB_HEX: &str = include_str!("../../packaging/release.pub");

/// GitHub repository slug hosting signed `release.json` feeds and installers.
pub const GITHUB_REPO: &str = "Hamza-Labs-Core/Shara2e7";

/// Delay before the initial quiet background update check after startup.
pub const STARTUP_CHECK_DELAY: Duration = Duration::from_secs(5);

/// How often an update that waits for a file window of the system looks again.
const CHOOSING_TICK: Duration = Duration::from_millis(100);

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
/// directly into the production [`EditorWindow`] constructor
/// (used by integration tests so only one updater lifecycle is attached).
pub struct UpdateInjection {
    pub config: UpdateConfig,
    pub installed: bool,
    pub backend: Option<UpdateBackend>,
    pub on_exit: Arc<dyn Fn() + Send + Sync + 'static>,
    /// Whether a file window of the system is open: `maktab_kit::files::asking`.
    pub choosing: fn() -> bool,
}

/// Returns the managed per-user installation directory for Shara2e7, if determinable.
pub fn managed_install_dir() -> Option<PathBuf> {
    default_install_dir("Shara2e7").ok()
}

/// Returns whether `path` resolves to `dir` itself or anywhere inside `dir`,
/// delegating directly to [`maktab_kit::update::path_is_inside_dir`].
pub fn path_is_within_dir(path: &Path, dir: &Path) -> bool {
    path_is_inside_dir(path, dir)
}

/// Returns whether `path` resides inside the managed `install_dir`,
/// delegating directly to [`maktab_kit::update::path_is_inside_dir`].
pub fn is_inside_install_dir(path: &Path, install_dir: &Path) -> bool {
    path_is_inside_dir(path, install_dir)
}

/// Returns whether `exe` resides inside `install_dir` (case-insensitive on Windows).
pub fn is_installed_executable(exe: &Path, install_dir: &Path) -> bool {
    path_is_inside_dir(exe, install_dir)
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
/// (`<Documents>/Presentation.<ext>` or `<Documents>/Export.<ext>`), honoring
/// the user's Default Presentation Format preference and never inside `install_dir`.
pub fn default_save_path(export: bool, install_dir: Option<&Path>) -> PathBuf {
    let ext = crate::shared::default_format().extension();
    let stem = if export { "Export" } else { "Presentation" };
    default_documents_dir(install_dir).join(format!("{stem}.{ext}"))
}

/// Prefix tagged on [`UpdateError::UnsafePath`] when handoff is aborted because
/// the managed install directory contains user files or could not be verified clean.
pub const INSTALL_DIR_BLOCKED_PREFIX: &str = "install-dir-protected:";

/// Prefix emitted by [`maktab_kit::update::install_tar_gz_atomically`] when its
/// post-rename safety scan rejects replacement and rolls back.
const KIT_INSTALL_DIR_REFUSED_PREFIX: &str = "refusing to replace install directory ";

/// Substring emitted by [`maktab_kit::update::install_tar_gz_atomically`] for
/// both singular (`"contains user or modified file ..."`) and plural
/// (`"contains 2 user or modified files ..."`) user-file refusals.
const KIT_INSTALL_DIR_USER_FILES_MARKER: &str = "user or modified file";

/// Fail-closed scan of `dir` for user documents, symlinks/reparse points,
/// unreadable entries, or depth/entry caps that make in-place replacement unsafe.
///
/// Delegates directly to [`maktab_kit::update::scan_install_dir_safety`]:
/// callers MUST block update handoff unless this returns [`InstallDirSafety::Clean`].
pub fn scan_install_dir(dir: &Path) -> InstallDirSafety {
    scan_install_dir_safety(dir)
}

/// Scans `dir` for user files or unsafe entries, delegating directly to
/// [`maktab_kit::update::scan_install_dir_safety`].
pub fn find_presentations_in_dir(dir: &Path) -> InstallDirSafety {
    scan_install_dir_safety(dir)
}

/// Returns `true` unless `dir` is verified completely clean by
/// [`maktab_kit::update::scan_install_dir_safety`] (fails closed on user files,
/// all root and nested symlinks/reparse points, depth/entry caps, and I/O errors).
pub fn has_presentations_in_dir(dir: &Path) -> bool {
    !matches!(scan_install_dir_safety(dir), InstallDirSafety::Clean)
}

// Setup carries unowned entries over without following nested links.
fn unsafe_install_root(dir: &std::path::Path) -> bool {
    use maktab_kit::update::owned_tree::{is_symlink_or_reparse, normalize_root_path};
    match std::fs::symlink_metadata(normalize_root_path(dir)) {
        Ok(meta) => !meta.is_dir() || is_symlink_or_reparse(&meta),
        Err(err) => err.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Setup handles the contents. Never hand it a linked installation root.
pub fn ensure_install_dir_safe_for_handoff(install_dir: &Path) -> Result<(), UpdateError> {
    if unsafe_install_root(install_dir) {
        return Err(UpdateError::UnsafePath(format!(
            "{INSTALL_DIR_BLOCKED_PREFIX} invalid installation folder: {}",
            install_dir.display()
        )));
    }
    Ok(())
}

/// Returns `true` if `error` represents an install-directory safety block from
/// [`ensure_install_dir_safe_for_handoff`] or from
/// [`maktab_kit::update::install_tar_gz_atomically`]'s post-rename safety guard.
pub fn is_install_dir_blocked_error(error: &UpdateError) -> bool {
    matches!(
        error,
        UpdateError::UnsafePath(msg)
            if msg.starts_with(INSTALL_DIR_BLOCKED_PREFIX)
                || msg.starts_with(KIT_INSTALL_DIR_REFUSED_PREFIX)
                || msg.contains(KIT_INSTALL_DIR_USER_FILES_MARKER)
    )
}

fn current_exe_is_installed(install_dir: &Path) -> bool {
    std::env::current_exe()
        .ok()
        .is_some_and(|exe| is_installed_executable(&exe, install_dir))
}

fn slint_phase(phase: Phase) -> UpdatePhase {
    match phase {
        Phase::Idle => UpdatePhase::Idle,
        Phase::Checking => UpdatePhase::Checking,
        Phase::Downloading => UpdatePhase::Downloading,
        Phase::Latest => UpdatePhase::Latest,
        Phase::Available => UpdatePhase::Available,
        Phase::Paused => UpdatePhase::Paused,
        Phase::Blocked => UpdatePhase::Blocked,
        Phase::Waiting => UpdatePhase::Waiting,
        Phase::Closing => UpdatePhase::Closing,
        Phase::Failed => UpdatePhase::Failed,

        // Only Dismiss is available after an in-place replacement.
        Phase::RelaunchFailed => UpdatePhase::Latest,
    }
}

fn blocked_notice(lang: Lang) -> &'static str {
    match lang {
        Lang::En => {
            "Move presentation files out of the application installation folder before updating."
        }
        Lang::Ar => "انقل ملفات العروض التقديمية خارج مجلد تثبيت التطبيق قبل التحديث.",
    }
}

fn settle(ui: &EditorWindow) -> bool {
    // The question must not end up under the print window.
    crate::editor::print_window::dismiss(ui);
    // It would drop a word that an input method has not finished.
    crate::composing::finish(ui.window());
    ui.invoke_end_show();
    let rtl = ui.get_ui_rtl();
    ui.set_typed_in(false);
    let is_typed = ui.invoke_settle_typed();
    let is_chosen = !is_typed || ui.invoke_settle_dialogs();
    if is_chosen {
        ui.invoke_close_dialogs();
    }
    if !is_typed {
        let reason = if rtl {
            "توقّف التحديث لأن رقمًا كتبته لا يصلح. صحّحه ثم حدّث مرة أخرى."
        } else {
            "The update stopped because a number you typed can't be used. Correct it, then update again."
        };
        ui.set_error(reason.into());
    } else if !is_chosen || !ui.invoke_settle_menus() {
        // The menu stays, with what was typed in it. A dialog says why itself.
        let stopped = if rtl {
            "توقّف التحديث."
        } else {
            "The update stopped."
        };
        let reason = format!("{stopped} {}", ui.get_error());
        ui.set_error(reason.trim_end().into());
    } else {
        crate::editor::keep_words(ui);
        return true;
    }
    crate::reopen::raise(ui.window());
    false
}

struct Session {
    window: slint::Weak<EditorWindow>,
    config: UpdateConfig,
    choosing: fn() -> bool,
    answer: RefCell<Option<Answer>>,
    retry: slint::Timer,
    on_exit: Box<dyn Fn(&EditorWindow)>,
}

impl Session {
    fn blocked(&self, ui: &EditorWindow) -> bool {
        let path = ui.get_document_path();
        unsafe_install_root(&self.config.install_dir)
            || (!path.is_empty()
                && is_inside_install_dir(Path::new(path.as_str()), &self.config.install_dir))
    }

    fn prepare(self: &Rc<Self>) {
        let Some(ui) = self.window.upgrade() else {
            self.answer.take();
            return;
        };
        if (self.choosing)() || crate::editor::print_window::busy(&ui) {
            let weak = Rc::downgrade(self);
            self.retry
                .start(slint::TimerMode::SingleShot, CHOOSING_TICK, move || {
                    if let Some(session) = weak.upgrade() {
                        session.prepare();
                    }
                });
            return;
        }
        if self.blocked(&ui) {
            ui.set_error(blocked_notice(Lang::from_rtl(ui.get_ui_rtl())).into());
            crate::reopen::raise(ui.window());
            self.respond(false);
        } else if !settle(&ui) {
            tracing::info!("an unfinished edit stopped the update");
            self.respond(false);
        } else if ui.get_dirty() {
            tracing::info!("asking to save before the update");
            ui.set_update_asking(true);
            crate::reopen::raise(ui.window());
        } else {
            self.respond(true);
        }
    }

    fn respond(&self, agreed: bool) {
        let Some(ui) = self.window.upgrade() else {
            return;
        };
        // A native save dialog can re-enter the event loop.
        if agreed && (self.choosing)() {
            return;
        }
        let Some(answer) = self.answer.take() else {
            return;
        };
        ui.set_update_asking(false);
        if !agreed {
            tracing::info!("this window declined the update");
            answer.refuse();
            return;
        }
        let path = ui.get_document_path();
        let document =
            (!path.is_empty()).then(|| (PathBuf::from(path.as_str()), crate::reopen::view(&ui)));
        ui.invoke_let_work_go();
        ui.set_update_installing(true);
        answer.ready(document);
    }

    fn release(&self) {
        self.retry.stop();
        self.answer.take();
        if let Some(ui) = self.window.upgrade() {
            ui.set_update_asking(false);
            ui.set_update_installing(false);
        }
    }
}

struct Host(Rc<Session>);
impl UpdateHost for Host {
    fn language(&self) -> Lang {
        Lang::from_rtl(self.0.window.upgrade().is_some_and(|ui| ui.get_ui_rtl()))
    }
    fn dark(&self) -> bool {
        self.0.window.upgrade().is_some_and(|ui| ui.get_dark())
    }
    fn render(&self, mut view: UpdateView) {
        let Some(ui) = self.0.window.upgrade() else {
            return;
        };
        let lang = self.language();
        let config = &self.0.config;
        let mut phase = slint_phase(view.phase);
        // The shared view exposes localized text, not the underlying stop reason.
        match view.phase {
            Phase::Checking => view.message = match lang {
                Lang::En => "Checking for and downloading updates…",
                Lang::Ar => "جارٍ التحقق من وجود تحديثات وتنزيلها…",
            }.into(),
            Phase::Closing if view.message == config.format_status(&StatusState::Closing, lang) => {
                view.message = match lang {
                    Lang::En => "Another Shara2e7 window is updating the app. This window will close, then its presentation comes back.",
                    Lang::Ar => "تُحدّث نافذة أخرى تطبيق «شرائح». ستُغلق هذه النافذة ثم يعود عرضها.",
                }.into();
            }
            Phase::Blocked if view.message == Stopped::Cancelled.message(config, lang) => {
                phase = UpdatePhase::Available;
                view.message = config.format_status(&StatusState::Available(view.version.clone()), lang);
            }
            Phase::Failed if !view.version.is_empty() && view.message == UpdateError::LaunchFailed(String::new()).message(lang) => {
                phase = UpdatePhase::RelaunchFailed;
                view.message = config.format_status(&StatusState::RelaunchFailed, lang);
            }
            Phase::Failed if !view.version.is_empty() && unsafe_install_root(&config.install_dir) => {
                phase = UpdatePhase::Blocked;
                view.message = blocked_notice(lang).into();
            }
            Phase::RelaunchFailed => view.message = match lang {
                Lang::En => "The update was installed, but Shara2e7 could not restart automatically. Close and reopen Shara2e7.",
                Lang::Ar => "ثُبّت التحديث، لكن تعذّرت إعادة تشغيل التطبيق تلقائيًا. أغلقه وأعد فتحه.",
            }.into(),
            _ => {}
        }
        if phase != ui.get_update_phase() {
            tracing::info!(?phase, "update status changed");
        }
        ui.set_update_phase(phase);
        ui.set_update_message(view.message.into());
        ui.set_update_version(if phase == UpdatePhase::Available {
            view.version.into()
        } else {
            Default::default()
        });
        ui.set_update_busy(view.busy && !matches!(view.phase, Phase::Idle | Phase::RelaunchFailed));
        ui.set_update_cancellable(view.can_cancel && phase == UpdatePhase::Waiting);
        // Kit starts preparation before IME and save dialogs finish. Only
        // respond(true) may lock the editor, after those edits are resolved.
        if !view.installing {
            ui.set_update_installing(false);
        }
    }
    fn prepare(&self, answer: Answer) {
        *self.0.answer.borrow_mut() = Some(answer);
        self.0.prepare();
    }
    fn release(&self) {
        tracing::info!("the update was called off; this window stays open");
        self.0.release();
    }
    fn exit(&self) {
        tracing::info!("closing this window for the update");
        if let Some(ui) = self.0.window.upgrade() {
            (self.0.on_exit)(&ui);
        }
    }
}

/// Commands exercised by the editor's scripted integration tests.
#[doc(hidden)]
pub enum Action {
    Check,
    Install,
    Dismiss,
    Refresh,
    Poll,
}
#[doc(hidden)]
pub type Driver = Box<dyn Fn(Action)>;
type ActiveDriver = Rc<dyn Fn(Action)>;
#[doc(hidden)]
pub type UpdateBackend = Box<dyn FnOnce(UpdateConfig, Rc<dyn UpdateHost>) -> Driver>;

pub struct UpdateHandle {
    session: Rc<Session>,
    driver: RefCell<Option<ActiveDriver>>,
    timer: slint::Timer,
}
impl UpdateHandle {
    fn send(&self, action: Action) {
        let driver = self.driver.borrow().clone();
        if let Some(driver) = driver {
            driver(action);
        }
    }
    pub fn shutdown(&self) {
        self.timer.stop();
        self.session.release();
        self.driver.take();
    }
}

fn attach(
    ui: &EditorWindow,
    config: UpdateConfig,
    installed: bool,
    backend: Option<UpdateBackend>,
    on_exit: impl Fn(&EditorWindow) + 'static,
    choosing: fn() -> bool,
) -> Option<Rc<UpdateHandle>> {
    let session = Rc::new(Session {
        window: ui.as_weak(),
        config: config.clone(),
        choosing,
        answer: RefCell::default(),
        retry: slint::Timer::default(),
        on_exit: Box::new(on_exit),
    });
    let host = Host(session.clone());
    let delayed = installed && backend.is_none();
    let driver: Driver = if let Some(factory) = backend {
        factory(config, Rc::new(host))
    } else {
        let controller = UpdateController::new(
            config,
            installed,
            InstallMode::Platform("shara2e7".into()),
            host,
        )
        .inspect_err(|err| tracing::warn!(%err, "could not start in-app updater"))
        .ok()?;
        Box::new(move |action| match action {
            Action::Check => controller.check(),
            Action::Install => controller.install(),
            Action::Dismiss => controller.dismiss(),
            Action::Refresh => {
                // Slint can deliver a language change after the editor has
                // supplied its own banner. An idle controller has no text to
                // translate and must not clear that banner during a click.
                if controller.view().phase != Phase::Idle {
                    controller.refresh();
                }
            }
            Action::Poll => controller.poll(),
        })
    };

    let handle = Rc::new(UpdateHandle {
        session,
        driver: RefCell::new(Some(Rc::from(driver))),
        timer: slint::Timer::default(),
    });
    // Kit's first poll starts the background check. Allow two ticks of
    // headroom for a peer's five-second deadline. Manual checks poll immediately.
    let start = std::time::Instant::now();
    let tick = Duration::from_millis(150);
    let weak = Rc::downgrade(&handle);
    handle
        .timer
        .start(slint::TimerMode::Repeated, tick, move || {
            if let Some(h) = weak.upgrade()
                && (!delayed
                    || start.elapsed() + 2 * tick >= STARTUP_CHECK_DELAY
                    || h.session
                        .window
                        .upgrade()
                        .is_some_and(|ui| ui.get_update_phase() != UpdatePhase::Idle))
            {
                h.send(Action::Poll);
            }
        });
    let h = handle.clone();
    ui.on_check_updates(move || {
        tracing::info!("manual update check requested");
        h.send(Action::Check);
    });
    let h = handle.clone();
    ui.on_install_update(move || {
        let Some(ui) = h.session.window.upgrade() else {
            return;
        };
        if !matches!(
            ui.get_update_phase(),
            UpdatePhase::Available | UpdatePhase::Blocked
        ) || ui.get_update_installing()
        {
            return;
        }
        if h.session.blocked(&ui) {
            tracing::warn!("unsafe installation folder");
            ui.set_update_phase(UpdatePhase::Blocked);
            ui.set_update_version(Default::default());
            ui.set_update_message(blocked_notice(Lang::from_rtl(ui.get_ui_rtl())).into());
            return;
        }
        tracing::info!("installing the update was requested");
        h.send(Action::Install);
    });
    let h = handle.clone();
    ui.on_dismiss_update(move || {
        tracing::info!("dismissing update banner");
        h.send(Action::Dismiss);
    });
    let h = handle.clone();
    ui.on_update_answer(move |agreed| h.session.respond(agreed));
    let h = handle.clone();
    ui.on_ui_rtl_changed(move |rtl| {
        if let Some(ui) = h.session.window.upgrade()
            && ui.get_update_phase() == UpdatePhase::Blocked
            && h.session.blocked(&ui)
        {
            ui.set_update_message(blocked_notice(Lang::from_rtl(rtl)).into());
        } else {
            h.send(Action::Refresh);
        }
    });
    Some(handle)
}

pub(crate) fn attach_editor(ui: &EditorWindow) -> Option<Rc<UpdateHandle>> {
    let _span = tracing::info_span!("shara2e7_update_attach").entered();
    let config = default_update_config()
        .inspect_err(|err| tracing::warn!(%err, "could not initialize in-app updater config"))
        .ok()?;
    let installed = current_exe_is_installed(&config.install_dir);
    attach(
        ui,
        config,
        installed,
        None,
        |ui| {
            let _ = ui.hide();
            let _ = slint::quit_event_loop();
        },
        maktab_kit::files::asking,
    )
}

#[doc(hidden)]
pub fn attach_editor_with_backend(
    ui: &EditorWindow,
    config: UpdateConfig,
    installed: bool,
    backend: Option<UpdateBackend>,
    on_exit: Arc<dyn Fn() + Send + Sync>,
    choosing: fn() -> bool,
) -> Rc<UpdateHandle> {
    attach(ui, config, installed, backend, move |_| on_exit(), choosing).expect("test updater")
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert_eq!(scan_install_dir(&install_dir), InstallDirSafety::Clean);
        assert!(!has_presentations_in_dir(&install_dir));
        let stray = sub_dir.join("legacy.pptx");
        std::fs::write(&stray, b"dummy").unwrap();
        assert!(has_presentations_in_dir(&install_dir));
        assert!(matches!(
            find_presentations_in_dir(&install_dir),
            InstallDirSafety::ContainsUserFiles(files) if files.len() == 1
        ));

        assert!(blocked_notice(Lang::En).contains("installation folder"));
        assert!(blocked_notice(Lang::Ar).contains("مجلد تثبيت التطبيق"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn install_dir_scan_fails_closed_on_depth_cap_non_dir_manifest_and_errors() {
        use maktab_kit::update::{INSTALL_MANIFEST, MAX_INSTALL_SCAN_DEPTH};

        let root = std::env::temp_dir().join(format!(
            "shara2e7-install-scan-failclosed-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();

        // (a) Nesting beyond MAX_INSTALL_SCAN_DEPTH fails closed as Incomplete.
        let deep_root = root.join("deep-install");
        let mut nested = deep_root.clone();
        for level in 1..=(MAX_INSTALL_SCAN_DEPTH + 1) {
            nested = nested.join(format!("d{level}"));
        }
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::write(nested.join("hidden.pptx"), b"pptx").unwrap();

        let deep_scan = scan_install_dir(&deep_root);
        assert!(
            matches!(deep_scan, InstallDirSafety::Incomplete(_)),
            "expected Incomplete when nesting exceeds depth cap, got {deep_scan:?}"
        );
        assert!(has_presentations_in_dir(&deep_root));

        // (b) Non-directory path fails closed.
        let regular_file = root.join("not-a-dir.txt");
        std::fs::write(&regular_file, b"hi").unwrap();
        let file_scan = scan_install_dir(&regular_file);
        assert!(
            matches!(file_scan, InstallDirSafety::Incomplete(_)),
            "expected Incomplete for non-directory install path, got {file_scan:?}"
        );
        assert!(has_presentations_in_dir(&regular_file));

        // (c) Malformed .maktab-manifest fails closed.
        let bad_manifest_root = root.join("bad-manifest");
        std::fs::create_dir_all(&bad_manifest_root).unwrap();
        std::fs::write(
            bad_manifest_root.join(INSTALL_MANIFEST),
            b"corrupt-header\n",
        )
        .unwrap();
        let manifest_scan = scan_install_dir(&bad_manifest_root);
        assert!(
            matches!(manifest_scan, InstallDirSafety::Incomplete(_)),
            "expected Incomplete for malformed manifest, got {manifest_scan:?}"
        );
        assert!(has_presentations_in_dir(&bad_manifest_root));

        // (d) Non-existent install_dir is Clean.
        assert_eq!(
            scan_install_dir(&root.join("does-not-exist")),
            InstallDirSafety::Clean
        );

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
                    matches!(perm_scan, InstallDirSafety::Incomplete(_)),
                    "unreadable subdir must fail closed, got {perm_scan:?}"
                );
                assert!(has_presentations_in_dir(&perm_root));
            }
            let _ = std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755));
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn install_dir_scan_rejects_root_and_resolvable_non_presentation_file_symlinks() {
        let root = std::env::temp_dir().join(format!(
            "shara2e7-install-scan-symlinks-{}",
            std::process::id()
        ));
        let real_install = root.join("real-install");
        let nested_dir = real_install.join("sub");
        let outside_dir = root.join("outside");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&nested_dir).unwrap();
        std::fs::create_dir_all(&outside_dir).unwrap();

        // A resolvable non-presentation file outside install_dir (non-document extension).
        let outside_bin = outside_dir.join("helper.dat");
        std::fs::write(&outside_bin, b"binary-helper").unwrap();
        assert_eq!(scan_install_dir(&real_install), InstallDirSafety::Clean);

        // 1. Root symlink: install_dir itself is a symlink pointing to a clean directory.
        let symlinked_root = root.join("symlink-root");
        #[cfg(unix)]
        let root_link_res = std::os::unix::fs::symlink(&real_install, &symlinked_root);
        #[cfg(windows)]
        let root_link_res = std::os::windows::fs::symlink_dir(&real_install, &symlinked_root);

        match root_link_res {
            Ok(()) => {
                let root_scan = scan_install_dir(&symlinked_root);
                assert!(
                    matches!(root_scan, InstallDirSafety::Incomplete(_)),
                    "root symlink install_dir must fail closed with Incomplete, got {root_scan:?}"
                );
                assert!(has_presentations_in_dir(&symlinked_root));
                let root_err = ensure_install_dir_safe_for_handoff(&symlinked_root)
                    .expect_err("root symlink must abort handoff");
                assert!(is_install_dir_blocked_error(&root_err));

                // Trailing `.` segment must not dereference a symlinked root.
                let trailing_dot_scan = scan_install_dir(&symlinked_root.join("."));
                assert!(
                    matches!(trailing_dot_scan, InstallDirSafety::Incomplete(_)),
                    "root symlink with trailing `.` must fail closed, got {trailing_dot_scan:?}"
                );
            }
            #[cfg(windows)]
            Err(err)
                if err.kind() == std::io::ErrorKind::PermissionDenied
                    || err.raw_os_error() == Some(1314) =>
            {
                // OS denied symlink creation privileges on this Windows host.
            }
            Err(err) => panic!("unexpected error creating root symlink in test: {err}"),
        }

        // 2. Resolvable non-presentation file symlink inside install_dir (both direct and nested).
        let direct_file_link = real_install.join("helper-link.dat");
        #[cfg(unix)]
        let file_link_res = std::os::unix::fs::symlink(&outside_bin, &direct_file_link);
        #[cfg(windows)]
        let file_link_res = std::os::windows::fs::symlink_file(&outside_bin, &direct_file_link);

        match file_link_res {
            Ok(()) => {
                let direct_scan = scan_install_dir(&real_install);
                assert!(
                    matches!(direct_scan, InstallDirSafety::Incomplete(_)),
                    "resolvable non-presentation file symlink in install_dir must fail closed with Incomplete, got {direct_scan:?}"
                );
                assert!(has_presentations_in_dir(&real_install));
                ensure_install_dir_safe_for_handoff(&real_install).unwrap();
                std::fs::remove_file(&direct_file_link).unwrap();
                assert_eq!(scan_install_dir(&real_install), InstallDirSafety::Clean);

                // Nested resolvable non-presentation file symlink inside subdirectory.
                let nested_file_link = nested_dir.join("nested-helper.dat");
                #[cfg(unix)]
                let nested_res = std::os::unix::fs::symlink(&outside_bin, &nested_file_link);
                #[cfg(windows)]
                let nested_res =
                    std::os::windows::fs::symlink_file(&outside_bin, &nested_file_link);
                nested_res.expect("creating nested file symlink");
                let nested_scan = scan_install_dir(&real_install);
                assert!(
                    matches!(nested_scan, InstallDirSafety::Incomplete(_)),
                    "nested resolvable non-presentation file symlink must fail closed with Incomplete, got {nested_scan:?}"
                );
                assert!(has_presentations_in_dir(&real_install));
                std::fs::remove_file(&nested_file_link).unwrap();

                // Dangling/broken file symlink inside install_dir.
                let dangling_link = nested_dir.join("dangling.dat");
                let missing_target = outside_dir.join("missing.dat");
                #[cfg(unix)]
                let dangling_res = std::os::unix::fs::symlink(&missing_target, &dangling_link);
                #[cfg(windows)]
                let dangling_res =
                    std::os::windows::fs::symlink_file(&missing_target, &dangling_link);
                dangling_res.expect("creating dangling symlink");
                let dangling_scan = scan_install_dir(&real_install);
                assert!(
                    matches!(dangling_scan, InstallDirSafety::Incomplete(_)),
                    "dangling symlink in install_dir must fail closed with Incomplete, got {dangling_scan:?}"
                );
                std::fs::remove_file(&dangling_link).unwrap();

                // Nested directory symlink inside install_dir pointing to clean dir outside.
                let nested_dir_link = nested_dir.join("outside-link");
                #[cfg(unix)]
                let dir_link_res = std::os::unix::fs::symlink(&outside_dir, &nested_dir_link);
                #[cfg(windows)]
                let dir_link_res =
                    std::os::windows::fs::symlink_dir(&outside_dir, &nested_dir_link);
                dir_link_res.expect("creating nested dir symlink");
                let dir_link_scan = scan_install_dir(&real_install);
                assert!(
                    matches!(dir_link_scan, InstallDirSafety::Incomplete(_)),
                    "nested directory symlink in install_dir must fail closed with Incomplete, got {dir_link_scan:?}"
                );
                #[cfg(unix)]
                std::fs::remove_file(&nested_dir_link).unwrap();
                #[cfg(windows)]
                std::fs::remove_dir(&nested_dir_link).unwrap();
            }
            #[cfg(windows)]
            Err(err)
                if err.kind() == std::io::ErrorKind::PermissionDenied
                    || err.raw_os_error() == Some(1314) =>
            {
                // OS denied symlink creation privileges on this Windows host.
            }
            Err(err) => panic!("unexpected error creating file symlink in test: {err}"),
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn production_handoff_revalidates_install_dir_and_maps_blocked_cleanly() {
        use maktab_kit::update::MAX_INSTALL_SCAN_DEPTH;

        let root = std::env::temp_dir().join(format!(
            "shara2e7-prod-handoff-guard-{}",
            std::process::id()
        ));
        let install_dir = root.join("install");
        let _ = std::fs::remove_dir_all(&root);
        use maktab_kit::update::owned_tree::{DEFAULT_MAX_MANIFEST_BYTES, write_manifest};
        std::fs::create_dir_all(&install_dir).unwrap();
        std::fs::write(install_dir.join("Shara2e7.exe"), b"bin").unwrap();
        std::fs::write(install_dir.join("Shara2e7.ico"), b"icon").unwrap();
        std::fs::write(install_dir.join("uninstall.exe"), b"uninst").unwrap();
        write_manifest(&install_dir, DEFAULT_MAX_MANIFEST_BYTES).unwrap();
        ensure_install_dir_safe_for_handoff(&install_dir).unwrap();
        let deck = install_dir.join("late.pptx");
        std::fs::write(&deck, b"pptx").unwrap();
        ensure_install_dir_safe_for_handoff(&install_dir).unwrap();
        std::fs::write(install_dir.join("Shara2e7.exe"), b"modified").unwrap();
        ensure_install_dir_safe_for_handoff(&install_dir).unwrap();
        let invalid_root = root.join("file");
        std::fs::write(&invalid_root, b"file").unwrap();
        let err = ensure_install_dir_safe_for_handoff(&invalid_root).unwrap_err();
        assert!(is_install_dir_blocked_error(&err));

        // Post-rename refusal from maktab_kit::update::install_tar_gz_atomically (both singular
        // and plural user-file messages) also maps cleanly to Blocked, while an ordinary
        // staged-file UnsafePath remains Failed.
        let kit_refusal = UpdateError::UnsafePath(
            "refusing to replace install directory /opt/shara2e7: contains user or modified file /opt/shara2e7/deck.pptx"
                .to_owned(),
        );
        let kit_refusal_plural = UpdateError::UnsafePath(
            "refusing to replace install directory /opt/shara2e7: contains 2 user or modified files (including /opt/shara2e7/deck.pptx)"
                .to_owned(),
        );
        let bare_singular = UpdateError::UnsafePath(
            "contains user or modified file /opt/shara2e7/deck.pptx".to_owned(),
        );
        let bare_plural = UpdateError::UnsafePath(
            "contains 2 user or modified files (including /opt/shara2e7/deck.pptx)".to_owned(),
        );
        assert!(is_install_dir_blocked_error(&kit_refusal));
        assert!(is_install_dir_blocked_error(&kit_refusal_plural));
        assert!(is_install_dir_blocked_error(&bare_singular));
        assert!(is_install_dir_blocked_error(&bare_plural));
        assert!(!is_install_dir_blocked_error(&UpdateError::UnsafePath(
            "/tmp/staging/Shara2e7.tar.gz".to_owned()
        )));

        // Setup moves an unrelated deep subtree as one entry.
        std::fs::remove_file(&deck).unwrap();
        let mut deep = install_dir.clone();
        for level in 1..=(MAX_INSTALL_SCAN_DEPTH + 1) {
            deep = deep.join(format!("d{level}"));
        }
        std::fs::create_dir_all(&deep).unwrap();
        ensure_install_dir_safe_for_handoff(&install_dir).unwrap();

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

    #[test]
    fn scan_identifies_presentations_for_setup_to_preserve() {
        let root = std::env::temp_dir().join(format!(
            "shara2e7-v092-presentation-exts-{}",
            std::process::id()
        ));
        let install_dir = root.join("install");
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&install_dir).unwrap();

        for ext in ["ppsx", "pps", "potx", "otp"] {
            assert_eq!(scan_install_dir(&install_dir), InstallDirSafety::Clean);
            let file = install_dir.join(format!("protected-sample.{ext}"));
            std::fs::write(&file, b"presentation-payload").unwrap();

            let scan = scan_install_dir(&install_dir);
            assert!(
                matches!(
                    &scan,
                    InstallDirSafety::ContainsUserFiles(files)
                        if files.len() == 1
                            && files[0].extension().and_then(|e| e.to_str()) == Some(ext)
                ),
                "expected InstallDirSafety::ContainsUserFiles for .{ext}, got {scan:?}"
            );
            assert!(
                has_presentations_in_dir(&install_dir),
                "has_presentations_in_dir must flag .{ext}"
            );

            ensure_install_dir_safe_for_handoff(&install_dir).unwrap();

            std::fs::remove_file(&file).unwrap();
            assert_eq!(scan_install_dir(&install_dir), InstallDirSafety::Clean);
        }

        let _ = std::fs::remove_dir_all(&root);
    }
}
