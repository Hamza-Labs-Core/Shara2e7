// SPDX-License-Identifier: MPL-2.0
//! Copies of unsaved work, for when the window does not get to close: the app or the
//! computer stops, or the session ends. The next start offers them. The Kit keeps the files
//! and makes them beside the window's thread; this says what is in them.
use super::*;
use crate::{RecoveredAnswer, words::Trouble};
use maktab_kit::recovery::{self, About, Failure, Found, Kind, Made, Recovery, State as Edits};
use shara2e7_core::{loss::LossKind, recovery as copy};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// The copies are PowerPoint files. The format goes up when an older version of Shara2e7
/// could not read them. Every version reads those of all older ones.
const KIND: Kind = Kind {
    extension: "pptx",
    format: 1,
};
/// Between two looks at whether there is something to copy.
const ROUND: Duration = Duration::from_secs(2);
/// The presentation is cloned on the window's thread, so a copy waits for a pause in the
/// work, but not for more than this many rounds.
const ROUNDS_WITHOUT_PAUSE: u32 = 10;

thread_local! {
    static FOLDER: RefCell<Option<Option<PathBuf>>> = const { RefCell::new(None) };
}

/// Keep copies of unsaved work in this folder, for the windows that open after this. With
/// `None` there is no place for them, and the window says so. A host that never calls this
/// gets no copies.
pub fn keep_unsaved_work_in(folder: Option<PathBuf>) {
    FOLDER.set(Some(folder));
}

/// The next windows are not for work, as one that only gives a picture.
pub fn keep_no_unsaved_work() {
    FOLDER.set(None);
}

/// Something to tell once nothing else is said or asked.
enum Notice {
    /// A copy that only a newer version of the app can read.
    Newer,
    NoCopy(Failure),
}

#[derive(Default)]
pub(super) struct Copies {
    folder: Option<PathBuf>,
    recovery: Option<Recovery>,
    found: Found,
    timer: slint::Timer,
    /// The edits at the last look, and how many looks they have been put off.
    seen: Option<(Edits, u32)>,
    /// The window closes for an update, and its changes are saved or may go.
    let_go: bool,
    notices: VecDeque<Notice>,
    warned: bool,
    /// Of the file as it was opened or saved last.
    stamp: Option<String>,
    /// What the file has, and the copy that was restored has not.
    missing: Vec<LossKind>,
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_keep_now(move |left| {
        let Some(ui) = weak.upgrade() else {
            return true;
        };
        let start = Instant::now();
        let left = Duration::from_millis(left.try_into().unwrap_or_default());
        let rest = || left.saturating_sub(start.elapsed());
        // This can come in the middle of a command. The last copy has to do then.
        let Ok(mut s) = shared.try_borrow_mut() else {
            return false;
        };
        // An update has asked about the changes already.
        if s.work_may_go(&ui) {
            return s.spelling.keep_words(rest()).is_ok();
        }
        drop(s);
        // A number that is typed and can be used belongs to the work.
        ui.invoke_settle_typed();
        ui.invoke_settle_menus();
        let mut s = shared.borrow_mut();
        if !s.deck.is_dirty() {
            return s.spelling.keep_words(rest()).is_ok();
        }
        // Another app can hold the dictionary for long, so the copy does not wait for the
        // words: they get one try now, and the time that the copy leaves.
        let mut words = s.spelling.keep_words(Duration::ZERO);
        let kept = s.copy_now(&ui, rest());
        if words == Err(Trouble::InUse) {
            words = s.spelling.keep_words(rest());
        }
        kept && words.is_ok()
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_tell_offer(move || {
        if let (Some(ui), Ok(s)) = (weak.upgrade(), shared.try_borrow()) {
            s.tell_offer(&ui);
        }
    });
    let shared = state.clone();
    ui.on_let_work_go(move || {
        let mut s = shared.borrow_mut();
        s.copies.let_go = true;
        s.drop_copy();
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_answer_offer(move |answer| {
        if let Some(ui) = weak.upgrade() {
            answer_offer(&ui, &shared, answer);
        }
    });
    let Some(folder) = FOLDER.with_borrow(Clone::clone) else {
        return;
    };
    state.borrow_mut().start_copies(folder);
    offer(ui, state);
    let weak = ui.as_weak();
    let shared = Rc::downgrade(state);
    let look = move || {
        if let (Some(ui), Some(state)) = (weak.upgrade(), shared.upgrade()) {
            look_at_copies(&ui, &state);
        }
    };
    let s = state.borrow();
    s.copies
        .timer
        .start(slint::TimerMode::Repeated, ROUND, look);
}

/// One round: copy what is new, and say or offer what waits.
fn look_at_copies(ui: &EditorWindow, state: &SharedState) {
    // A dialog of the system can run this in the middle of a command.
    let Ok(mut s) = state.try_borrow_mut() else {
        return;
    };
    if s.work_may_go(ui) {
        return;
    }
    if s.deck.is_dirty() {
        s.copy_after_pause(ui);
    } else {
        s.drop_needless_copy();
    }
    drop(s);
    offer(ui, state);
    tell_notice(ui, state);
}

/// Offer the first copy that was found, as soon as nothing else is asked. Not over work: it
/// is restored in this window.
fn offer(ui: &EditorWindow, state: &SharedState) {
    let found = state.borrow().tell_offer(ui);
    if found && ui.get_nothing_asked() && !ui.get_dirty() {
        ui.invoke_offer_work();
    }
}

fn kinds(lost: Option<&[String]>) -> Vec<LossKind> {
    let names = lost.unwrap_or_default().iter();
    names.map(|name| copy::loss_named(name)).collect()
}

fn answer_offer(ui: &EditorWindow, state: &SharedState, answer: RecoveredAnswer) {
    if state.borrow().copies.found.offers.is_empty() {
        return;
    }
    let restored = answer == RecoveredAnswer::Restore && restore(ui, state);
    let mut s = state.borrow_mut();
    if restored {
        // The others wait for the next start.
        s.copies.found.offers.clear();
        return;
    }
    let found = s.copies.found.offers.remove(0);
    drop(s);
    match answer {
        // The copy stays for the next start.
        RecoveredAnswer::Restore => ui.set_error(unread(ui.get_ui_rtl()).into()),
        RecoveredAnswer::Later => {}
        RecoveredAnswer::Delete => found.discard(),
    }
    offer(ui, state);
}

/// Show the work on offer in this window, as unsaved changes of its file.
fn restore(ui: &EditorWindow, state: &SharedState) -> bool {
    let mut s = state.borrow_mut();
    let Some(found) = s.copies.found.offers.first() else {
        return false;
    };
    let read = || -> Result<_> {
        let deck = copy::open(&found.read()?)?;
        let (session, flattened) = import_deck(&deck)?;
        Ok((deck, session, flattened))
    };
    let (deck, session, flattened) = match read() {
        Ok(read) => read,
        Err(error) => {
            tracing::warn!(%error, "a copy of unsaved work could not be read");
            return false;
        }
    };
    let found = s.copies.found.offers.remove(0);
    let About { path, stamp, more } = found.about.clone();
    let (view, mark) = more.split_once('\n').unwrap_or((more.as_str(), ""));
    s.mark = Mark::recovered(mark, path.as_deref());
    s.copies.missing = kinds(found.lost.as_deref());
    let flattened = flattened || s.copies.missing.contains(&LossKind::Picture);
    s.document = path.as_deref().map_or_else(Default::default, |path| {
        crate::store::Document::restored(path, stamp.as_deref())
    });
    s.copies.stamp = stamp;
    s.copies.seen = None;
    s.copies.recovery = Some(found.adopt());
    s.source = path;
    s.show_deck(deck, session);
    let path = s.source.as_deref();
    ui.set_document_name(path.map(label).unwrap_or_default());
    let path = path.map(|path| path.to_string_lossy().into_owned());
    ui.set_document_path(path.unwrap_or_default().into());
    ui.set_can_replace(s.replaceable());
    ui.set_pending_edit(false);
    ui.set_page_width(s.deck.width());
    ui.set_page_height(s.deck.height());
    fonts::look(ui, &s.deck);
    s.sync(ui);
    drop(s);
    ui.set_read_only(false);
    ui.set_read_only_notice(false);
    ui.set_flattened(flattened);
    crate::reopen::restore_view(ui, view);
    ui.invoke_refresh();
    true
}

fn tell_notice(ui: &EditorWindow, state: &SharedState) {
    if !ui.get_error().is_empty() || !ui.get_nothing_asked() {
        return;
    }
    let copies = &mut state.borrow_mut().copies;
    let Some(notice) = copies.notices.pop_front() else {
        return;
    };
    let rtl = ui.get_ui_rtl();
    let text = match notice {
        Notice::Newer => recovery::newer_text(if rtl { "شرائح" } else { "Shara2e7" }, rtl),
        Notice::NoCopy(failure) => {
            if let Failure::Document(reason) = &failure {
                tracing::warn!(%reason, "no copy of unsaved work");
            }
            let folder = copies.folder.as_deref();
            no_copy(folder.filter(|_| failure == Failure::Folder), rtl)
        }
    };
    ui.set_error(text.into());
}

impl State {
    /// What is on offer, in the language of the window. Whether there is anything.
    fn tell_offer(&self, ui: &EditorWindow) -> bool {
        let Some(found) = self.copies.found.offers.first() else {
            return false;
        };
        let rtl = ui.get_ui_rtl();
        ui.set_offer_name(found.name("").into());
        ui.set_offer_when(recovery::ago(found.when, rtl).into());
        ui.set_offer_note(copy::message(&kinds(found.lost.as_deref()), rtl).into());
        true
    }

    fn start_copies(&mut self, folder: Option<PathBuf>) {
        let copies = &mut self.copies;
        copies.stamp = self.document.input().map(recovery::stamp);
        if let Some(folder) = &folder {
            copies.found = recovery::found(folder, KIND);
            // Another file waits for a window without one, or for its own.
            copies.found.only_of(self.source.as_deref());
            let own = self.source.as_deref().and_then(Path::file_name);
            let own = own.map(|name| name.to_string_lossy());
            let newer = &copies.found.newer;
            if own.map_or(!newer.is_empty(), |own| newer.iter().any(|n| *n == own)) {
                copies.notices.push_back(Notice::Newer);
            }
            copies.recovery = Recovery::start(folder, KIND);
        }
        if copies.recovery.is_none() {
            copies.warned = true;
            copies.notices.push_back(Notice::NoCopy(Failure::Folder));
        }
        copies.folder = folder;
    }

    fn about_work(&self, ui: &EditorWindow) -> About {
        About {
            path: (self.source.as_deref()).and_then(|path| std::path::absolute(path).ok()),
            stamp: self.copies.stamp.clone(),
            // The view, and the download mark in a line of its own.
            more: format!("{}\n{}", crate::reopen::view(ui), self.mark.noted()),
        }
    }

    /// Everything a copy needs, for another thread to write it.
    fn copy_maker(&self) -> impl FnOnce() -> std::result::Result<Made, String> + Send + use<> {
        let deck = self.deck.without_history();
        // A save starts from the opened file while the slides are the same.
        let input = self.document.input();
        let same = input.filter(|_| self.baseline.len() == self.deck.slide_count());
        let source = same.map(|input| copy::Source {
            bytes: input.to_vec(),
            slides: self.baseline.clone(),
        });
        let mut lost = self.copies.missing.clone();
        move || {
            let copy = copy::write(&deck, source.as_ref()).map_err(|error| format!("{error:#}"))?;
            lost.extend(copy.lost);
            lost.sort_unstable();
            lost.dedup();
            Ok(Made {
                bytes: copy.bytes,
                lost: (!lost.is_empty()).then(|| lost.into_iter().map(copy::loss_name).collect()),
            })
        }
    }

    /// Whether the window closes for an update, with nothing to keep. An update that was
    /// called off gives the window back.
    fn work_may_go(&mut self, ui: &EditorWindow) -> bool {
        self.copies.let_go &= ui.get_update_installing();
        self.copies.let_go
    }

    fn copy_after_pause(&mut self, ui: &EditorWindow) {
        let edits = (self.deck.revision(), 0);
        let Some(mut recovery) = self.copies.recovery.take() else {
            return;
        };
        if let Some(failure) = recovery.failed().filter(|_| !self.copies.warned) {
            self.copies.warned = true;
            self.copies.notices.push_back(Notice::NoCopy(failure));
        }
        if recovery.is_due(edits) {
            let put_off = match self.copies.seen {
                Some((seen, _)) if seen == edits => ROUNDS_WITHOUT_PAUSE,
                Some((_, rounds)) => rounds + 1,
                None => 0,
            };
            if put_off >= ROUNDS_WITHOUT_PAUSE {
                recovery.copy(edits, self.about_work(ui), || self.copy_maker());
                self.copies.seen = None;
            } else {
                self.copies.seen = Some((edits, put_off));
            }
        }
        self.copies.recovery = Some(recovery);
    }

    /// The session ends. Whether nothing is missing in the copy when this returns, after no
    /// longer than `left`.
    fn copy_now(&mut self, ui: &EditorWindow, left: Duration) -> bool {
        if self.work_may_go(ui) || !self.deck.is_dirty() {
            return true;
        }
        let Some(mut recovery) = self.copies.recovery.take() else {
            return false;
        };
        let (edits, about) = ((self.deck.revision(), 0), self.about_work(ui));
        let kept = recovery.copy_now(edits, about, left, || self.copy_maker());
        tracing::info!(kept, "the session ends with unsaved work");
        self.copies.recovery = Some(recovery);
        kept
    }

    /// The work is saved, or undone to what is saved.
    pub(super) fn drop_needless_copy(&mut self) {
        if self.deck.is_dirty() {
            return;
        }
        if let Some(recovery) = self.copies.recovery.as_mut().filter(|r| r.is_kept()) {
            recovery.clear();
        }
        self.copies.seen = None;
    }

    /// The work is saved, or not wanted, and the window goes. A copy that is being written
    /// ends first, so that the end of the app does not leave it behind.
    fn drop_copy(&mut self) {
        if let Some(recovery) = &mut self.copies.recovery {
            recovery.clear();
            recovery.finish();
        }
    }

    /// The window is closed, and its changes are saved or discarded.
    pub(super) fn close_copies(&mut self) {
        self.copies.timer.stop();
        self.drop_copy();
    }

    /// The work is in its file, which has these bytes now, and nothing of it is missing.
    pub(super) fn is_in_file(&mut self, stamp: String) {
        self.copies.stamp = Some(stamp);
        self.copies.missing.clear();
        self.drop_needless_copy();
    }

    /// What the file has and the copy that was restored had not.
    pub(super) fn missing(&self) -> &[LossKind] {
        &self.copies.missing
    }

    /// Everything that belongs to the presentation starts over with this one.
    fn show_deck(&mut self, deck: Deck, mut session: DeckSession) {
        session.mark_unsaved();
        self.original = Some(opened::Original::restored(deck, &session));
        self.deck = session;
        // The file is not where these slides are from: a save writes all of them.
        self.baseline = vec![];
        self.importing = None;
        self.adopted = false;
        self.pending = None;
        self.index = 0;
        self.chosen = vec![];
        self.selected = None;
        self.lead = None;
        self.held = false;
        self.marks = vec![];
        self.cell = (0, 0);
        self.cells = None;
        self.part = None;
        self.next = None;
        self.shown = Default::default();
        self.hint = None;
        self.finder = None;
        self.spelling = Default::default();
    }
}

fn unread(rtl: bool) -> &'static str {
    if rtl {
        "تعذّرت استعادة العمل. ما زالت النسخة محفوظة، وسيعرضها شرائح من جديد عند تشغيله."
    } else {
        "The work could not be restored. The copy is still there, and Shara2e7 offers it again at the next start."
    }
}

/// Unsaved work has no copy: this folder cannot be written, or the presentation cannot.
fn no_copy(folder: Option<&Path>, rtl: bool) -> String {
    let because = match (folder, rtl) {
        (Some(folder), false) => format!(
            "because the recovery folder cannot be written to: \u{2066}{}\u{2069}",
            folder.display()
        ),
        (Some(folder), true) => format!(
            "لأن مجلد النسخ الاحتياطية لا يقبل الكتابة: \u{2066}{}\u{2069}",
            folder.display()
        ),
        (None, false) => "because it cannot be written now".into(),
        (None, true) => "لأنه لا يمكن كتابته الآن".into(),
    };
    if rtl {
        format!("لا يمكن الاحتفاظ بنسخة احتياطية من هذا العرض، {because}. احفظ عملك كثيرًا.")
    } else {
        format!(
            "No recovery copy can be kept of this presentation, {because}. Save your work often."
        )
    }
}
