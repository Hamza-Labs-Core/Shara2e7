// SPDX-License-Identifier: MPL-2.0
//! Script network and installer results while exercising the actual editor
//! host, peer protocol and save dialogs. Kit has no injectable transport.
use maktab_kit::update::{
    Lang, StagedUpdate, StatusState, TransferError, UpdateConfig, UpdateError, UpdateHost,
    UpdatePhase, UpdateView,
    peers::{self, Handoff, Initiator, Progress, Request, Stopped},
};
use shara2e7_slint::update::{Action, UpdateBackend as Factory};
use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
};

pub trait UpdateBackend: Send + Sync + 'static {
    /// Checks the signed feed and downloads/verifies any newer release,
    /// honoring `asked` (manual promotion) and `cancelled` (cooperative cancel).
    fn check_and_stage(
        &self,
        config: &UpdateConfig,
        asked: &AtomicBool,
        cancelled: &AtomicBool,
    ) -> Result<Option<StagedUpdate>, TransferError>;

    /// Installs `staged` once every window agreed. Runs on a worker thread.
    fn install(
        &self,
        initiator: &Initiator,
        config: &UpdateConfig,
        staged: &StagedUpdate,
        lang: Lang,
        cancel: &AtomicBool,
        progress: &mut dyn FnMut(Progress),
    ) -> Result<Handoff<()>, Stopped>;

    /// Returns `true` when [`Self::install`] replaces the installation folder
    /// itself (Unix), instead of starting a setup that waits for this process
    /// to exit (Windows).
    fn replaces_in_place(&self) -> bool {
        false
    }
}

enum Event {
    Checked(
        Arc<AtomicBool>,
        Box<Result<Option<StagedUpdate>, TransferError>>,
    ),
    Progress(Progress),
    Installed(Box<Result<Handoff<()>, Stopped>>),
}

#[derive(Default)]
struct Script {
    status: StatusState,
    staged: Option<StagedUpdate>,
    stopped: Option<Stopped>,
    step: Option<Progress>,
    cancel: Option<Arc<AtomicBool>>,
    replaced: bool,
}
impl Drop for Script {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Release);
        }
    }
}
impl Script {
    fn render(&self, host: &dyn UpdateHost, cfg: &UpdateConfig) {
        let lang = host.language();
        let (phase, message) = if let Some(step) = self.step {
            (
                if step == Progress::Installing {
                    UpdatePhase::Closing
                } else {
                    UpdatePhase::Waiting
                },
                step.message(cfg, lang),
            )
        } else {
            (
                UpdatePhase::from(&self.status),
                self.stopped.as_ref().map_or_else(
                    || cfg.format_status(&self.status, lang),
                    |reason| reason.message(cfg, lang),
                ),
            )
        };
        host.render(UpdateView {
            phase,
            message,
            version: self
                .staged
                .as_ref()
                .map_or_else(String::new, |u| u.version.clone()),
            busy: self.cancel.is_some(),
            installing: self.step.is_some(),
            can_cancel: self.cancel.is_some() && self.step != Some(Progress::Installing),
        });
    }
}

pub fn scripted(backend: Arc<dyn UpdateBackend>) -> Factory {
    Box::new(move |cfg, host| {
        let peer = host.clone();
        let window = peers::Window::register(&cfg, move |r| match r {
            Request::Prepare(answer) => peer.prepare(answer),
            Request::Release => peer.release(),
            Request::Close => peer.exit(),
        });
        let (tx, rx) = mpsc::channel();
        let state = RefCell::new(Script::default());
        Box::new(move |action| {
            let mut s = state.borrow_mut();
            match action {
                Action::Check if !s.replaced && s.cancel.is_none() => {
                    s.stopped = None;
                    if let Some(staged) = &s.staged {
                        s.status = StatusState::Available(staged.version.clone());
                    } else {
                        s.status = StatusState::Checking;
                        let cancel = Arc::new(AtomicBool::new(false));
                        s.cancel = Some(cancel.clone());
                        let (tx, cfg, backend) = (tx.clone(), cfg.clone(), backend.clone());
                        std::thread::spawn(move || {
                            let result =
                                backend.check_and_stage(&cfg, &AtomicBool::new(true), &cancel);
                            let _ = tx.send(Event::Checked(cancel, Box::new(result)));
                        });
                    }
                }
                Action::Dismiss if s.step == Some(Progress::Installing) => return,
                Action::Dismiss => {
                    if let Some(cancel) = s.cancel.take() {
                        cancel.store(true, Ordering::Release);
                    }
                    if s.step.is_some() {
                        return;
                    }
                    s.status = StatusState::Idle;
                    s.stopped = None;
                }
                Action::Install if !s.replaced && s.cancel.is_none() => {
                    let Some(staged) = s.staged.clone() else {
                        return;
                    };

                    s.stopped = None;
                    s.step = Some(Progress::Asking);
                    let cancel = Arc::new(AtomicBool::new(false));
                    s.cancel = Some(cancel.clone());
                    let (tx, cfg, backend) = (tx.clone(), cfg.clone(), backend.clone());
                    let initiator = window.initiator();
                    let lang = host.language();
                    std::thread::spawn(move || {
                        let result = backend.install(
                            &initiator,
                            &cfg,
                            &staged,
                            lang,
                            &cancel,
                            &mut |step| {
                                let _ = tx.send(Event::Progress(step));
                            },
                        );
                        let _ = tx.send(Event::Installed(Box::new(result)));
                    });
                }
                Action::Poll => {
                    drop(s);
                    window.poll();
                    s = state.borrow_mut();
                    let mut changed = false;
                    for event in rx.try_iter() {
                        changed = true;
                        match event {
                            Event::Checked(cancel, result) => {
                                if cancel.load(Ordering::Acquire) {
                                    continue;
                                }
                                s.cancel = None;
                                match *result {
                                    Ok(Some(update)) => {
                                        s.status = StatusState::Available(update.version.clone());
                                        s.staged = Some(update);
                                    }
                                    Ok(None) => s.status = StatusState::Latest,
                                    Err(err) => {
                                        s.status = StatusState::Failed(String::new());
                                        s.stopped = Some(Stopped::Failed(err.error));
                                    }
                                }
                            }
                            Event::Progress(step) => s.step = Some(step),
                            Event::Installed(result) => {
                                s.cancel = None;
                                s.step = None;
                                match *result {
                                    Ok(handoff) => {
                                        handoff.accepted();
                                        host.exit();
                                        return;
                                    }
                                    Err(Stopped::Failed(UpdateError::LaunchFailed(_)))
                                        if backend.replaces_in_place() =>
                                    {
                                        s.replaced = true;
                                        s.staged = None;
                                        s.status = StatusState::RelaunchFailed;
                                    }
                                    Err(reason) => {
                                        s.status = if matches!(reason, Stopped::Failed(_)) {
                                            StatusState::Failed(String::new())
                                        } else {
                                            StatusState::Blocked
                                        };
                                        s.stopped = Some(reason);
                                    }
                                }
                            }
                        }
                    }
                    if !changed {
                        return;
                    }
                }
                Action::Refresh => {}
                _ => return,
            }
            s.render(host.as_ref(), &cfg);
        })
    })
}
