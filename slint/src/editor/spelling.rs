// SPDX-License-Identifier: MPL-2.0
//! Spelling: the lines under words that may be wrong, and the card with what
//! may have been meant.
//!
//! The slide on show is checked where it is drawn, on the thread of the
//! preview, so that typing does not wait. The word lists are read on threads
//! of their own.
use super::*;
use crate::{
    SpellingState,
    words::{Dictionary, Trouble},
};
use i_slint_core::{
    accessibility::AccessibleStringProperty,
    item_tree::{ItemRc, ItemWeak},
    items::{
        TextCursorAffinity::{NextCharacter, PreviousCharacter},
        TextInput,
    },
    lengths::{LogicalPoint, LogicalRect},
    window::WindowInner,
};
use nosos_spell::{Language, Tags, words};
use shara2e7_core::{
    Slide,
    edit::{Found, Passage, Spot},
    proofing::{has_arabic, has_latin},
};
use slint::Model;
use slint::{ModelRc, VecModel};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use unicode_segmentation::UnicodeSegmentation;

/// How long the window may wait for the next word.
const AT_ONCE: Duration = Duration::from_millis(20);
#[cfg(test)]
thread_local! {
    /// The window does not wait at all.
    static LATER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How many questions other threads got.
    static ASKED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Words to choose from.
const MOST: usize = 5;
/// Lines under words on one slide. More of them say nothing.
const WAVES: usize = 400;
/// Words whose answer is kept.
const KEPT: usize = 60_000;

/// Words that are right for the user.
#[derive(Clone, Default)]
struct Leave {
    words: Dictionary,
    /// Only in this presentation.
    ignored: Dictionary,
}

/// A word that may be wrong.
#[derive(Clone)]
struct Mistake {
    found: Found,
    /// As it is in the text, and without the places where it may be divided.
    raw: String,
    word: String,
    language: Language,
}

/// What the card is about.
struct Card {
    of: Mistake,
    /// Words that may have been meant.
    words: Vec<String>,
    /// They are being looked for, by the question with this number.
    waits: Option<u64>,
    /// It is in the user's own dictionary.
    own: bool,
    /// The next word follows when this one is done.
    walk: bool,
    /// Where it is on the slide.
    area: Box2,
    /// What is on show while the card is open.
    at: Place,
}

/// What is on show: the edits, the slide and what is chosen on it.
type Place = (u64, usize, Vec<u64>, (usize, usize), Option<Range<usize>>);

/// A search on a thread. It stops when nobody waits for it any more.
struct Underway {
    id: u64,
    /// Where it was asked for.
    at: Place,
    stop: Arc<AtomicBool>,
}

impl Drop for Underway {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Speller {
    /// Write the words that wait for the dictionary. It waits this long for another app, and
    /// tries once when that is nothing.
    pub(super) fn keep_words(&mut self, patience: Duration) -> Result<(), Trouble> {
        if !self.leave.words.waits() {
            return Ok(());
        }
        Arc::make_mut(&mut self.leave).words.keep(patience)
    }
}

enum Answer {
    Words(Vec<String>),
    Found(Option<Mistake>),
}

pub(super) struct Speller {
    off: bool,
    leave: Arc<Leave>,
    card: Option<Card>,
    /// Goes up with every word on the card.
    turn: i32,
    fresh: bool,
    /// What other threads found, by the number of the question.
    answers: Arc<Mutex<Vec<(u64, Answer)>>>,
    asked: u64,
    search: Option<Underway>,
    /// The caret is behind letters that were just typed: the word may go on.
    pub(super) typing: bool,
}

/// The file that is there while words are not marked. Tests have none.
fn off_file() -> Option<PathBuf> {
    if cfg!(any(test, feature = "test-settings")) {
        return None;
    }
    Some(crate::launch::data_folder()?.join("spelling-off.txt"))
}

impl Default for Speller {
    fn default() -> Self {
        Self {
            off: off_file().is_some_and(|file| file.exists()),
            leave: Arc::new(Leave {
                words: Dictionary::user(),
                ignored: Dictionary::default(),
            }),
            card: None,
            turn: 0,
            fresh: false,
            answers: Arc::default(),
            asked: 0,
            search: None,
            typing: false,
        }
    }
}

impl Leave {
    fn has(&self, word: &str) -> bool {
        self.words.knows(word) || self.ignored.knows(word)
    }
}

/// Whether a word is spelled right. What is known of it is kept.
fn is_right(word: &str, language: Language) -> bool {
    thread_local!(static KNOWN: RefCell<HashMap<(Language, String), bool>> = RefCell::default());
    KNOWN.with_borrow_mut(|known| {
        if known.len() >= KEPT {
            known.clear();
        }
        let right = known.entry((language, word.to_owned()));
        *right.or_insert_with(|| language.knows(word))
    })
}

/// The words of a text that can be checked, with their languages.
fn checked(passage: &Passage) -> impl Iterator<Item = Mistake> {
    passage
        .sections()
        .flat_map(|section| {
            words(&passage.text[section.clone()]).map(move |mut word| {
                word.range.start += section.start;
                word.range.end += section.start;
                word
            })
        })
        .filter_map(|word| {
            let proofing = passage.language(&word.range);
            if proofing.off {
                return None;
            }
            let (latin, complex) = passage.tags(&proofing);
            let language = Language::of(word.text, Tags { latin, complex })?;
            Some(Mistake {
                found: passage.found(word.range.clone()),
                raw: word.text.to_owned(),
                word: word.text.replace('\u{ad}', ""),
                language,
            })
        })
}

/// What the preview needs to mark the words of a slide.
pub(super) struct Checking {
    passages: Vec<Passage>,
    leave: Arc<Leave>,
    /// Where someone types: this word may go on.
    caret: Option<(Spot, usize, usize)>,
}

impl Checking {
    pub(super) fn notes(
        &self,
        ready: &mut impl FnMut(Language) -> bool,
    ) -> (String, Vec<Range<usize>>) {
        let Some(notes) = self.passages.last().filter(|p| p.spot == Spot::Notes) else {
            return Default::default();
        };
        let ranges = checked(notes)
            .filter(|word| {
                ready(word.language)
                    && !self.leave.has(&word.word)
                    && !is_right(&word.word, word.language)
            })
            .map(|word| word.found.range)
            .collect();
        (notes.text.clone(), ranges)
    }

    /// Wavy lines under the words that may be wrong, as one path in the units
    /// of the slide. `ready` says whether a word list can be asked.
    pub(super) fn wave(&self, slide: &Slide, ready: &mut impl FnMut(Language) -> bool) -> String {
        let mut path = String::new();
        let mut count = 0;
        for (passage, place) in self.passages.iter().zip(slide.proof_places(&self.passages)) {
            let Some(place) = place else { continue };
            for word in checked(passage) {
                let Found {
                    spot,
                    paragraph,
                    range,
                    ..
                } = &word.found;
                if self.caret == Some((*spot, *paragraph, range.end))
                    || !ready(word.language)
                    || self.leave.has(&word.word)
                    || is_right(&word.word, word.language)
                {
                    continue;
                }
                let Some(displayed) = place.displayed(range) else {
                    continue;
                };
                slide.wave(place.paragraph, &displayed, &mut path);
                count += 1;
                if count >= WAVES {
                    return path;
                }
            }
        }
        path
    }
}

/// Reads word lists on threads of their own, each once, and draws the slide
/// again when one is there.
#[derive(Default)]
pub(super) struct Lists(Vec<Language>);

impl Lists {
    pub(super) fn ready(&mut self, language: Language, ui: &slint::Weak<EditorWindow>) -> bool {
        if language.is_loaded() {
            return true;
        }
        if !self.0.contains(&language) {
            self.0.push(language);
            let ui = ui.clone();
            // Without a thread there are no lines, and nothing else is lost.
            let _ = std::thread::Builder::new()
                .name("spelling".into())
                .spawn(move || {
                    language.load();
                    // The window may be closed meanwhile.
                    let _ = ui.upgrade_in_event_loop(|ui| {
                        if !ui.get_presenting() {
                            ui.invoke_refresh();
                        }
                    });
                });
        }
        false
    }
}

/// Show these lines over the slide.
pub(super) fn show(ui: &EditorWindow, wave: &str) {
    let spelling = ui.global::<crate::Spelling>();
    if spelling.get_wave() != wave {
        spelling.set_wave(wave.into());
    }
}

pub(super) fn show_notes(ui: &EditorWindow, (text, ranges): (String, Vec<Range<usize>>)) {
    let tools = ui.global::<crate::Spelling>();
    tools.set_note_marks(ModelRc::new(VecModel::from_iter(ranges.into_iter().map(
        |range| crate::NoteMark {
            start: range.start as i32,
            end: range.end as i32,
        },
    ))));
    tools.set_checked_notes(text.into());
}

// Use the actual TextInput, including its fallback fonts, alignment, wrapping
// and device scale. A weak handle keeps the window free to close.
fn notes_input(ui: &EditorWindow, cache: &RefCell<ItemWeak>) -> Option<ItemRc> {
    fn find(item: ItemRc) -> Option<ItemRc> {
        if item.downcast::<TextInput>().is_some()
            && item
                .accessible_string_property(AccessibleStringProperty::Id)
                .as_deref()
                == Some("speaker-notes")
        {
            return Some(item);
        }
        let mut child = item.first_child();
        while let Some(next) = child {
            child = next.next_sibling();
            if let Some(input) = find(next) {
                return Some(input);
            }
        }
        None
    }
    if let Some(item) = cache.borrow().upgrade() {
        return Some(item);
    }
    let item = find(ItemRc::new_root(
        WindowInner::from_pub(ui.window()).try_component()?,
    ))?;
    cache.replace(item.downgrade());
    Some(item)
}

fn note_lines(ui: &EditorWindow, item: &ItemRc, top: f32, height: f32) -> String {
    let Some(input) = item.downcast::<TextInput>() else {
        return String::new();
    };
    let input = input.as_pin_ref();
    if !input.preedit_text().is_empty() {
        return String::new();
    }
    let adapter = WindowInner::from_pub(ui.window()).window_adapter();
    let rect = |at, side| {
        adapter
            .renderer()
            .text_input_cursor_rect_for_byte_offset(input, item, at, side)
    };
    let mut path = String::new();
    let mut draw = |a: LogicalRect, b: LogicalRect| {
        let y = a.max_y() - 1.5;
        if y >= top - 1. && y <= top + height + 1. {
            shara2e7_core::proofing::wave((a.min_x(), y), (b.min_x(), y), a.height(), &mut path);
        }
    };
    let tools = ui.global::<crate::Spelling>();
    let text = tools.get_checked_notes();
    let marks = tools.get_note_marks();
    // Skip off-screen words without laying out every preceding word.
    let mut low = 0;
    let mut high = marks.row_count();
    while low < high {
        let mid = (low + high) / 2;
        let Some(mark) = marks.row_data(mid) else {
            break;
        };
        if rect(mark.end as usize, PreviousCharacter).max_y() < top {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    for index in low..marks.row_count() {
        let Some(mark) = marks.row_data(index) else {
            break;
        };
        let range = mark.start as usize..mark.end as usize;
        let Some(word) = text.get(range.clone()) else {
            continue;
        };
        let mut a = rect(range.start, NextCharacter);
        if a.min_y() > top + height {
            break;
        }
        let b = rect(range.end, PreviousCharacter);
        if a.min_y() != b.min_y() {
            for (offset, _) in word.grapheme_indices(true).skip(1) {
                let at = range.start + offset;
                let next = rect(at, NextCharacter);
                if next.min_y() != a.min_y() {
                    draw(a, rect(at, PreviousCharacter));
                    a = next;
                }
            }
        }
        draw(a, b);
    }
    path
}

/// The search for the next word that may be wrong, from a place on and then
/// from the beginning.
struct Search {
    passages: Vec<Passage>,
    first: usize,
    offset: usize,
    leave: Arc<Leave>,
}

impl Search {
    /// None when `stop` says so before a word is looked up.
    fn run(&self, mut stop: impl FnMut(Language) -> bool) -> Option<Option<Mistake>> {
        let count = self.passages.len();
        for step in 0..=count {
            let Some(passage) = self.passages.get((self.first + step) % count.max(1)) else {
                break;
            };
            let within = match step {
                0 => self.offset..usize::MAX,
                _ if step == count => 0..self.offset,
                _ => 0..usize::MAX,
            };
            for word in checked(passage) {
                if !within.contains(&word.found.range.start) || self.leave.has(&word.word) {
                    continue;
                }
                if stop(word.language) {
                    return None;
                }
                if !is_right(&word.word, word.language) {
                    return Some(Some(word));
                }
            }
        }
        Some(None)
    }
}

/// A place to go on from: the slide, the paragraph of an object, and the place
/// in it.
type Start = (usize, Option<(Spot, usize)>, usize);

/// The paragraph with a place of a text, and the place in it.
fn place_in(lines: &[TextParagraph], mut at: usize) -> (usize, usize) {
    for (i, line) in lines.iter().enumerate() {
        let length = line.runs.iter().map(|run| run.text.len()).sum::<usize>();
        if at <= length {
            return (i, at);
        }
        at -= length + 1;
    }
    (0, 0)
}

/// The place of a paragraph in the text around it.
fn start_of(lines: &[TextParagraph], paragraph: usize) -> usize {
    let before = lines.iter().take(paragraph);
    before.map(|line| line.plain_text().len() + 1).sum()
}

const DONE: (&str, &str) = (
    "انتهى التدقيق الإملائي، ولا توجد كلمات أخرى للمراجعة.",
    "The spelling check is complete. There are no more words to check.",
);
const SEARCHING: (&str, &str) = ("يجري التدقيق الإملائي…", "Checking the spelling…");
const NOT_KEPT: (&str, &str) = ("تعذّر حفظ القاموس.", "Could not save the dictionary.");
const IN_USE: (&str, &str) = (
    "قاموسك قيد الاستخدام الآن. سيواصل تطبيق شرائح محاولة حفظ كلمتك.",
    "Your dictionary is in use. Shara2e7 will keep trying to save your word.",
);
const FULL: (&str, &str) = (
    "قاموسك ممتلئ، فلم تُحفظ الكلمة. أزل كلمة منه، ثم أضفها مرة أخرى.",
    "Your dictionary is full, so the word was not saved. Remove a word from it, then add this one again.",
);
/// How often a word that waits for the dictionary is tried again.
const AGAIN: Duration = Duration::from_secs(10);
const NO_LATIN: (&str, &str) = (
    "لا توجد أحرف لاتينية في النص المحدد.",
    "The selected text has no Latin letters.",
);
const NO_ARABIC: (&str, &str) = (
    "لا توجد أحرف عربية في النص المحدد.",
    "The selected text has no Arabic letters.",
);

fn say(trouble: Trouble) -> (&'static str, &'static str) {
    match trouble {
        Trouble::InUse => IN_USE,
        Trouble::Full => FULL,
        Trouble::NotKept => NOT_KEPT,
    }
}

impl State {
    /// What to check on the slide on show.
    pub(super) fn checking(&self) -> Option<Checking> {
        if self.reading() || self.spelling.off {
            return None;
        }
        let passages = self.deck.passages(self.index);
        let caret = self.part.as_ref().filter(|part| part.is_empty());
        let caret = caret.filter(|_| self.spelling.typing).and_then(|part| {
            let (paragraph, at) = place_in(self.first_text()?, part.start);
            Some((self.spot()?, paragraph, at))
        });
        Some(Checking {
            passages,
            leave: self.spelling.leave.clone(),
            caret,
        })
    }

    /// The one chosen object with text, or the chosen cell.
    fn spot(&self) -> Option<Spot> {
        let el = self.element().ok()?;
        match &el.kind {
            ElementKind::Shape { .. } => Some(Spot::Shape(el.id)),
            ElementKind::Table { .. } => Some(Spot::Cell(el.id, self.cell.0, self.cell.1)),
            _ => None,
        }
    }

    /// Where a check starts. `notes`: the caret is in them.
    fn here(&self, notes: Option<usize>) -> Start {
        if let Some(card) = &self.spelling.card {
            let Found {
                slide,
                spot,
                paragraph,
                range,
            } = card.of.found.clone();
            return (slide, Some((spot, paragraph)), range.end);
        }
        if let Some(at) = notes {
            return (self.index, Some((Spot::Notes, 0)), at);
        }
        let Some(spot) = self.spot() else {
            return (self.index, None, 0);
        };
        let place = self.part.as_ref().and_then(|part| {
            // The word with the caret, or with the start of what is chosen, is
            // the first one.
            let (paragraph, at) = place_in(self.first_text()?, part.start);
            let text = self.first_text()?.get(paragraph)?.plain_text();
            let own = words(&text).find(|w| w.range.start <= at && at <= w.range.end);
            Some((paragraph, own.map_or(at, |word| word.range.start)))
        });
        let (paragraph, at) = place.unwrap_or((0, 0));
        (self.index, Some((spot, paragraph)), at)
    }

    /// Do some work on a thread. Gives the number of the question.
    fn ask(
        &mut self,
        ui: &EditorWindow,
        work: impl FnOnce() -> Answer + Send + 'static,
    ) -> Option<u64> {
        #[cfg(test)]
        ASKED.set(ASKED.get() + 1);
        self.spelling.asked += 1;
        let id = self.spelling.asked;
        let answers = self.spelling.answers.clone();
        let ui = ui.as_weak();
        let started = std::thread::Builder::new()
            .name("spelling".into())
            .spawn(move || {
                let answer = work();
                answers.lock().unwrap().push((id, answer));
                // The window may be closed meanwhile.
                let _ = ui.upgrade_in_event_loop(|ui| {
                    let spelling = ui.global::<crate::Spelling>();
                    spelling.invoke_run("found".into(), "".into());
                });
            });
        started.ok().map(|_| id)
    }

    /// Look for the next word that may be wrong, and open the card on it. When
    /// that takes long it goes on without the window.
    fn walk(&mut self, ui: &EditorWindow, (slide, here, offset): Start) {
        self.spelling.card = None;
        self.spelling.search = None;
        let passages = self.deck.all_passages();
        let exact = here.and_then(|(spot, paragraph)| {
            passages
                .iter()
                .position(|p| (p.slide, p.spot, p.paragraph) == (slide, spot, paragraph))
        });
        let (first, offset) = match exact {
            Some(first) => (first, offset),
            None => {
                let next = passages.iter().position(|p| p.slide >= slide);
                (next.unwrap_or(0), 0)
            }
        };
        let search = Search {
            passages,
            first,
            offset,
            leave: self.spelling.leave.clone(),
        };
        let until = Instant::now() + AT_ONCE;
        #[cfg(test)]
        let until = if LATER.get() { Instant::now() } else { until };
        let late = |language: Language| !language.is_loaded() || Instant::now() >= until;
        if let Some(found) = search.run(late) {
            self.found_mistake(ui, found);
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let id = self.ask(ui, move || {
            let found = search.run(|_| stopped.load(Ordering::Relaxed));
            Answer::Found(found.flatten())
        });
        if let Some(id) = id {
            let at = self.on_show();
            self.spelling.search = Some(Underway { id, at, stop });
            self.hint = Some(SEARCHING);
        }
    }

    fn on_show(&self) -> Place {
        (
            self.deck.revision(),
            self.index,
            self.chosen.clone(),
            self.cell,
            self.part.clone(),
        )
    }

    /// Whether the search under way is for what is on show.
    fn searching(&self) -> bool {
        let search = self.spelling.search.as_ref();
        search.is_some_and(|search| search.at == self.on_show())
    }

    /// Nobody waits for the next word any more.
    fn stop_search(&mut self, ui: &EditorWindow) {
        if self.spelling.search.take().is_some() {
            let told = ui.get_error();
            if told == SEARCHING.0 || told == SEARCHING.1 {
                ui.set_error("".into());
            }
        }
    }

    fn found_mistake(&mut self, ui: &EditorWindow, found: Option<Mistake>) {
        match found {
            Some(word) => self.open_card(ui, word, false, true),
            None => self.hint = Some(DONE),
        }
    }

    /// Show the card on a word, with its slide and its object.
    fn open_card(&mut self, ui: &EditorWindow, of: Mistake, own: bool, walk: bool) {
        self.spelling.search = None;
        let Found {
            slide,
            spot,
            paragraph,
            range,
        } = of.found.clone();
        if slide != self.index {
            self.select_slide(slide);
        }
        if self.part.is_some() && self.spot() == Some(spot) {
            // Whoever writes here goes on here.
            let start = self
                .first_text()
                .map_or(0, |lines| start_of(lines, paragraph));
            self.part = Some(start + range.start..start + range.end);
            self.next = None;
        } else {
            ui.set_inline_open(false);
            match spot {
                Spot::Shape(id) | Spot::ReadOnly(id, _) => self.choose(vec![id]),
                Spot::Cell(id, row, column) => {
                    self.choose(vec![id]);
                    self.cell = (row, column);
                }
                Spot::Notes | Spot::Rendered(_) => self.choose(vec![]),
            }
        }
        self.spelling.typing = false;
        let area = self.area_of(&of.found).unwrap_or_else(|| {
            let whole = Box2::new(0., 0., self.deck.width(), 0.);
            self.element().map_or(whole, |el| el.bounds)
        });
        let waits = (!own).then(|| {
            let (language, word) = (of.language, of.word.clone());
            self.ask(ui, move || Answer::Words(language.suggest(&word, MOST)))
        });
        self.spelling.turn = self.spelling.turn.wrapping_add(1);
        self.spelling.fresh = true;
        self.spelling.card = Some(Card {
            of,
            words: vec![],
            waits: waits.flatten(),
            own,
            walk,
            area,
            at: self.on_show(),
        });
    }

    /// An object by itself as it is drawn, with its texts.
    fn alone(&self, id: u64) -> Option<(Arc<Slide>, Vec<Passage>)> {
        let deck = self.deck.only(self.index, id).ok()?.to_deck().ok()?;
        let mut passages = self.deck.shown_passages(self.index);
        passages.retain(
            |p| matches!(p.spot, Spot::Shape(other) | Spot::Cell(other, ..) if other == id),
        );
        Some((deck.slide(0)?, passages))
    }

    /// Where a word is on the slide on show.
    fn area_of(&self, found: &Found) -> Option<Box2> {
        let (Spot::Shape(id) | Spot::Cell(id, ..)) = found.spot else {
            return None;
        };
        let (slide, passages) = self.alone(id)?;
        let at = passages
            .iter()
            .position(|p| (p.spot, p.paragraph) == (found.spot, found.paragraph))?;
        let places = slide.proof_places(&passages);
        let place = places[at].as_ref()?;
        slide
            .areas(place.paragraph, &place.displayed(&found.range)?)
            .first()
            .copied()
    }

    /// Open the card on a word at a place, if there is something to say about
    /// it.
    fn open_at(&mut self, ui: &EditorWindow, passage: &Passage, at: usize) -> bool {
        let leave = self.spelling.leave.clone();
        let mut near =
            checked(passage).filter(|w| w.found.range.start <= at && at <= w.found.range.end);
        let Some(word) = near.next() else {
            return false;
        };
        let own = leave.words.can_forget(&word.word);
        let wrong = || {
            word.language.is_loaded()
                && !leave.has(&word.word)
                && !is_right(&word.word, word.language)
        };
        if !own && !wrong() {
            return false;
        }
        self.open_card(ui, word, own, false);
        true
    }

    /// The word under a point of the slide.
    fn open_under(&mut self, ui: &EditorWindow, x: f32, y: f32) -> bool {
        let elements = self.current().elements.iter().rev();
        let over = elements.filter(|el| {
            let b = el.bounds;
            let (dx, dy) = (x - b.x - b.w / 2., y - b.y - b.h / 2.);
            let (sin, cos) = el.rotation_deg.to_radians().sin_cos();
            let (dx, dy) = (dx * cos + dy * sin, dy * cos - dx * sin);
            dx.abs() <= b.w / 2. && dy.abs() <= b.h / 2.
        });
        let place = over.map(|el| el.id).find_map(|id| {
            let (slide, passages) = self.alone(id)?;
            let (paragraph, at) = slide.letter_at(x, y)?;
            let places = slide.proof_places(&passages);
            let (own, place) = places.iter().enumerate().find_map(|(own, place)| {
                let place = place.as_ref()?;
                (place.paragraph == paragraph).then_some((own, place))
            })?;
            Some((passages[own].clone(), place.stored(at)?))
        });
        place.is_some_and(|(passage, at)| self.open_at(ui, &passage, at))
    }

    /// The word with the caret, for the keyboard.
    fn open_here(&mut self, ui: &EditorWindow) {
        let place = self.part.as_ref().and_then(|part| {
            let (paragraph, at) = place_in(self.first_text()?, part.start);
            let spot = self.spot()?;
            let mut passages = self.deck.shown_passages(self.index).into_iter();
            let own = passages.find(|p| (p.spot, p.paragraph) == (spot, paragraph))?;
            Some((own, at))
        });
        if let Some((passage, at)) = place {
            self.open_at(ui, &passage, at);
        }
    }

    /// Done with the word on the card: go on from a place, or close it.
    fn go_on(&mut self, ui: &EditorWindow, card: &Card, end: usize) {
        self.spelling.card = None;
        if card.walk {
            let Found {
                slide,
                spot,
                paragraph,
                ..
            } = card.of.found;
            self.walk(ui, (slide, Some((spot, paragraph)), end));
        }
    }

    fn change_words(&mut self, change: impl FnOnce(&mut Leave) -> Result<(), Trouble>) -> bool {
        let kept = change(Arc::make_mut(&mut self.spelling.leave));
        if let Err(trouble) = kept {
            self.hint = Some(say(trouble));
        }
        kept.is_ok()
    }

    fn spelling_deed(&mut self, ui: &EditorWindow, deed: &str, value: &str) -> Result<()> {
        match deed {
            // The one that is under way will find it.
            "next" if self.searching() => self.hint = Some(SEARCHING),
            "next" => self.walk(ui, self.here(value.parse().ok())),
            "here" => self.open_here(ui),
            "close" => self.spelling.card = None,
            "mark" => {
                self.spelling.off = !self.spelling.off;
                keep_off(self.spelling.off)?;
            }
            "language" => self.set_language(value, ui.get_ui_rtl())?,
            "use" => {
                let Some(card) = self.spelling.card.take() else {
                    return Ok(());
                };
                let with = value.parse().ok().and_then(|i: usize| card.words.get(i));
                let with = with.context("no such word")?;
                self.deck.correct(&card.of.found, &card.of.raw, with)?;
                if let Some(part) = &mut self.part {
                    let end = part.start + with.len();
                    *part = end..end;
                }
                self.go_on(ui, &card, card.of.found.range.start + with.len());
            }
            "ignore" | "add" | "forget" => {
                let Some(card) = self.spelling.card.take() else {
                    return Ok(());
                };
                let word = &card.of.word;
                let kept = self.change_words(|leave| match deed {
                    "ignore" => leave.ignored.add(word),
                    "add" => leave.words.add(word),
                    _ => leave.words.forget(word),
                });
                if kept {
                    self.go_on(ui, &card, card.of.found.range.end);
                } else {
                    self.spelling.card = Some(card);
                }
            }
            _ => bail!("no such command"),
        }
        Ok(())
    }

    /// Say in which language the chosen letters are, or that they are not to be
    /// checked. Other letters keep their own language.
    fn set_language(&mut self, tag: &str, rtl: bool) -> Result<()> {
        let mut now = Selection::default();
        self.describe_text(&mut now);
        if tag == "off" {
            let off = !now.unchecked;
            return self.letters(rtl, |lines| {
                for run in lines.iter_mut().flat_map(|line| &mut line.runs) {
                    run.proofing.off = off;
                }
            });
        }
        ensure!(matches!(tag, "en-US" | "en-GB" | "ar-SA"), "language");
        let arabic = tag == "ar-SA";
        let fits = |text: &str| {
            text.is_empty()
                || if arabic {
                    has_arabic(text)
                } else {
                    has_latin(text)
                }
        };
        let chosen = match &self.part {
            Some(part) => self.letters_of(part),
            None => self.texts().into_iter().flatten().cloned().collect(),
        };
        let mut runs = chosen.iter().flat_map(|line| &line.runs);
        if !runs.any(|run| fits(&run.text)) {
            self.hint = Some(if arabic { NO_ARABIC } else { NO_LATIN });
            return Ok(());
        }
        self.letters(rtl, |lines| {
            let runs = lines.iter_mut().flat_map(|line| &mut line.runs);
            for run in runs.filter(|run| fits(&run.text)) {
                run.proofing.off = false;
                // Arabic of a country stays that.
                if !(arabic && run.proofing.is_arabic()) {
                    run.proofing.language = Some(tag.into());
                }
            }
        })
    }

    /// Take what other threads found. Gives whether a search came to its end.
    fn answered(&mut self, ui: &EditorWindow) -> bool {
        let answers = std::mem::take(&mut *self.spelling.answers.lock().unwrap());
        let mut ended = false;
        for (id, answer) in answers {
            match answer {
                Answer::Words(words) => {
                    let card = self.spelling.card.as_mut();
                    if let Some(card) = card.filter(|card| card.waits == Some(id)) {
                        card.words = words;
                        card.waits = None;
                    }
                }
                Answer::Found(found) => {
                    let of = self.spelling.search.as_ref().map(|search| search.id);
                    if of == Some(id) && self.searching() {
                        self.spelling.search = None;
                        ended = true;
                        self.found_mistake(ui, found);
                    }
                }
            }
        }
        ended
    }

    /// Show the card. It closes when the text or what is chosen changes.
    pub(super) fn sync_spelling(&mut self, ui: &EditorWindow) {
        let tools = ui.global::<crate::Spelling>();
        tools.set_marking(!self.spelling.off);
        let here = self.on_show();
        drop(self.spelling.card.take_if(|card| card.at != here));
        if !self.searching() {
            self.stop_search(ui);
        }
        tools.set_searching(self.spelling.search.is_some());
        let turn = self.spelling.turn;
        let was = tools.get_card();
        let Some(card) = &self.spelling.card else {
            if was.shown {
                tools.set_card(SpellingState {
                    shown: false,
                    ..was
                });
            }
            return;
        };
        let words: Vec<SharedString> = card.words.iter().map(|word| word.as_str().into()).collect();
        let notes = card.of.found.spot == Spot::Notes;
        tools.set_card(SpellingState {
            shown: true,
            turn,
            word: card.of.word.as_str().into(),
            words: ModelRc::new(VecModel::from(words)),
            own: card.own,
            waiting: card.waits.is_some(),
            in_notes: notes,
            x: card.area.x,
            y: card.area.y,
            w: card.area.w,
            h: card.area.h,
        });
        let range = card.of.found.range.clone();
        if std::mem::take(&mut self.spelling.fresh) && notes {
            ui.invoke_mark_notes(range.start as i32, range.end as i32);
        }
    }
}

fn keep_off(off: bool) -> Result<()> {
    let Some(file) = off_file() else {
        return Ok(());
    };
    if off {
        std::fs::create_dir_all(file.parent().context("no folder")?)?;
        std::fs::write(file, "")?;
    } else if file.exists() {
        std::fs::remove_file(file)?;
    }
    Ok(())
}

pub(super) fn describe(runs: &[&TextRun], s: &mut Selection) {
    s.unchecked = !runs.is_empty() && runs.iter().all(|run| run.proofing.off);
    let mut latin = runs
        .iter()
        .filter(|run| run.text.is_empty() || has_latin(&run.text))
        .map(|run| run.proofing.tags().0.unwrap_or_default());
    let first = latin.next().unwrap_or_default();
    s.language = if latin.all(|tag| tag == first) {
        first.into()
    } else {
        SharedString::default()
    };
    let mut arabic = runs
        .iter()
        .filter(|run| has_arabic(&run.text))
        .map(|run| run.proofing.tags().1.is_none() || run.proofing.is_arabic())
        .peekable();
    s.arabic_text = arabic.peek().is_some() && arabic.all(|is| is);
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    let tools = ui.global::<crate::Spelling>();
    let weak = ui.as_weak();
    let shared = state.clone();
    let cache = std::rc::Rc::new(RefCell::new(ItemWeak::default()));
    let lookup = cache.clone();
    let window = ui.as_weak();
    tools.on_note_lines(move |_, _, top, height, _, _| {
        let Some(ui) = window.upgrade() else {
            return Default::default();
        };
        let Some(item) = notes_input(&ui, &lookup) else {
            return Default::default();
        };
        note_lines(&ui, &item, top, height).into()
    });
    let window = ui.as_weak();
    let editor = state.clone();
    tools.on_note_at(move |x, y, caret| {
        let Some(ui) = window.upgrade() else { return };
        if ui.get_update_installing()
            || ui.get_read_only()
            || ui.get_presenting()
            || !ui.invoke_flush()
        {
            return;
        }
        let at = if caret >= 0 {
            caret as usize
        } else {
            let Some(item) = notes_input(&ui, &cache) else {
                return;
            };
            let Some(input) = item.downcast::<TextInput>() else {
                return;
            };
            let adapter = WindowInner::from_pub(ui.window()).window_adapter();
            let (at, side) = input.as_pin_ref().byte_offset_for_position(
                LogicalPoint::new(x, y),
                &adapter,
                &item,
            );
            let rect = adapter.renderer().text_input_cursor_rect_for_byte_offset(
                input.as_pin_ref(),
                &item,
                at,
                side,
            );
            if y < rect.min_y() || y > rect.max_y() || (x - rect.min_x()).abs() > rect.height() {
                return;
            }
            at
        };
        let mut s = editor.borrow_mut();
        if let Some(passage) = s.deck.passages(s.index).pop()
            && passage.spot == Spot::Notes
            && passage.text == ui.get_notes().as_str()
            && s.open_at(&ui, &passage, at)
        {
            s.sync(&ui);
        }
    });
    // Runs while words wait for the dictionary.
    let later = slint::Timer::default();
    tools.on_run(move |deed, value| {
        let Some(ui) = weak.upgrade() else { return };
        if deed == "stop" {
            let mut s = shared.borrow_mut();
            s.stop_search(&ui);
            s.sync(&ui);
            return;
        }
        if ui.get_update_installing() || ui.get_read_only() || ui.get_presenting() {
            return;
        }
        if deed == "found" {
            let mut s = shared.borrow_mut();
            if ui.get_covered() {
                s.stop_search(&ui);
            }
            let ended = s.answered(&ui);
            let hint = s.hint.take();
            s.sync(&ui);
            if ended {
                let rtl = ui.get_ui_rtl();
                let hint = hint.map(|(ar, en)| if rtl { ar } else { en });
                ui.set_error(hint.unwrap_or_default().into());
            }
            return;
        }
        if deed == "closed" {
            let mut s = shared.borrow_mut();
            if s.spelling.leave.words.waits() {
                Arc::make_mut(&mut s.spelling.leave).words.keep_last();
            }
            return;
        }
        if matches!(deed.as_str(), "look" | "later") {
            let mut s = shared.borrow_mut();
            let words = &mut Arc::make_mut(&mut s.spelling.leave).words;
            let waited = words.waits();
            let trouble = if deed == "later" {
                words.keep_later()
            } else {
                // Only a wait that takes longer is worth a word.
                let trouble = words.keep(Duration::ZERO).err();
                trouble.filter(|trouble| *trouble != Trouble::InUse)
            };
            let waits = words.waits();
            // Nothing to do while nothing changed.
            let changed = words.look() || waited && !waits;
            drop(s);
            if !waits {
                later.stop();
            }
            if changed {
                ui.invoke_refresh();
            }
            if let Some(trouble) = trouble {
                let (ar, en) = say(trouble);
                ui.set_error(if ui.get_ui_rtl() { ar } else { en }.into());
            }
            return;
        }
        if !ui.invoke_flush() {
            return;
        }
        let redraw = !matches!(deed.as_str(), "here" | "close");
        update(&ui, &shared, redraw, |s| {
            s.spelling_deed(&ui, &deed, &value)
        });
        if shared.borrow().spelling.leave.words.waits() && !later.running() {
            let weak = ui.as_weak();
            later.start(slint::TimerMode::Repeated, AGAIN, move || {
                if let Some(ui) = weak.upgrade() {
                    let tools = ui.global::<crate::Spelling>();
                    tools.invoke_run("later".into(), "".into());
                }
            });
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    tools.on_at(move |x, y| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        if ui.get_update_installing()
            || ui.get_read_only()
            || ui.get_presenting()
            || !ui.invoke_flush()
        {
            return false;
        }
        let mut s = shared.borrow_mut();
        let opened = s.open_under(&ui, x, y);
        if opened {
            s.sync(&ui);
        }
        opened
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck(text: &str) -> DeckSession {
        let mut deck =
            DeckSession::new_blank(shara2e7_core::edit::SlideAspect::Widescreen16x9).unwrap();
        let kind = ElementKind::Shape {
            shape: ShapeKind::TextBox,
            fill: None,
            stroke: None,
            paragraphs: vec![TextParagraph::plain(text, 24., false)],
        };
        deck.add_element(0, Box2::new(60., 60., 800., 80.), kind)
            .unwrap();
        deck
    }

    #[test]
    fn only_wrong_words_get_a_line_and_not_the_one_being_typed() {
        crate::document_fonts().unwrap();
        for language in [Language::Arabic, Language::English] {
            language.load();
        }
        let deck = deck("The harbuor and الميناا are wrogn");
        let slide = deck.to_deck().unwrap().slide(0).unwrap();
        let passages = deck.passages(0);
        let end = passages[0].text.len();
        let spot = passages[0].spot;
        let mut checking = Checking {
            passages,
            leave: Arc::default(),
            caret: None,
        };
        let count = |checking: &Checking| {
            let wave = checking.wave(&slide, &mut |_| true);
            wave.matches('M').count()
        };
        assert_eq!(count(&checking), 3);
        checking.caret = Some((spot, 0, end));
        assert_eq!(count(&checking), 2);
        let mut leave = Leave::default();
        leave.ignored.add("harbuor").unwrap();
        checking.leave = Arc::new(leave);
        assert_eq!(count(&checking), 1);
        // Without its list, a word is not wrong.
        assert_eq!(checking.wave(&slide, &mut |_| false), "");
    }

    #[test]
    fn notes_are_checked_separately_from_the_page_and_rendered_images() {
        crate::document_fonts().unwrap();
        Language::English.load();
        Language::Arabic.load();
        let mut deck = deck("harbuor");
        let notes = "السفيننة and agian";
        deck.set_slide_notes(0, notes.into()).unwrap();
        let slide = deck.to_deck().unwrap().slide(0).unwrap();
        let checking = Checking {
            passages: deck.passages(0),
            leave: Arc::default(),
            caret: None,
        };
        let images = || {
            // Thumbnails and the clean images shared by presentation, print and export.
            [
                shara2e7_render::thumbnail(&slide).unwrap().data().to_vec(),
                shara2e7_render::render(&slide, 640)
                    .unwrap()
                    .data()
                    .to_vec(),
            ]
        };
        let clean = images();
        let (text, marks) = checking.notes(&mut |_| true);
        assert_eq!(
            marks.into_iter().map(|r| &text[r]).collect::<Vec<_>>(),
            ["السفيننة", "agian"]
        );
        assert_eq!(checking.wave(&slide, &mut |_| true).matches('M').count(), 1);
        assert_eq!(clean, images());
    }

    /// Take what other threads found, once they are done.
    fn wait(ui: &EditorWindow) {
        std::thread::sleep(Duration::from_millis(300));
        let tools = ui.global::<crate::Spelling>();
        tools.invoke_run("found".into(), "".into());
    }

    #[test]
    fn a_search_that_nobody_waits_for_opens_no_card() {
        use i_slint_backend_testing::mock_elapsed_time;
        use slint::platform::{Key, WindowEvent};
        i_slint_backend_testing::init_no_event_loop();
        Language::English.load();
        let ui = editor(deck("The harbuor is open"), None).unwrap();
        ui.set_ui_rtl(false);
        ui.show().unwrap();
        ui.window().set_size(slint::PhysicalSize::new(1440, 840));
        ui.invoke_focus_canvas();
        mock_elapsed_time(Duration::from_millis(1));
        LATER.set(true);
        let tools = ui.global::<crate::Spelling>();
        let press = |key: Key| {
            let text = SharedString::from(key);
            ui.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            ui.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
            mock_elapsed_time(Duration::from_millis(1));
        };
        let start = || {
            press(Key::F7);
            assert!(tools.get_searching() && ui.get_error() == SEARCHING.1);
        };
        let nothing = |why: &str| {
            mock_elapsed_time(Duration::from_millis(1));
            assert!(!tools.get_searching() && ui.get_error().is_empty(), "{why}");
            wait(&ui);
            assert!(!tools.get_card().shown, "{why}");
        };
        start();
        press(Key::Escape);
        nothing("Escape");
        start();
        ui.invoke_hit(100., 90.);
        assert!(ui.get_selection().active);
        nothing("something else is chosen");
        start();
        ui.set_confirm_close(true);
        nothing("a dialog is open");
        ui.set_confirm_close(false);
        mock_elapsed_time(Duration::from_millis(1));
        ui.invoke_focus_canvas();
        // The same key again waits for the same search.
        start();
        let asked = ASKED.get();
        press(Key::F7);
        assert!(tools.get_searching() && ASKED.get() == asked);
        wait(&ui);
        assert!(!tools.get_searching() && tools.get_card().shown);
        assert_eq!(tools.get_card().word, "harbuor");
    }

    /// A word that is added while another app has its turn is right at once. It
    /// is in the dictionary when that app is done, at the latest as the window
    /// closes.
    #[test]
    fn a_word_waits_for_the_dictionary() {
        use i_slint_backend_testing::mock_elapsed_time;
        use slint::platform::WindowEvent;
        i_slint_backend_testing::init_no_event_loop();
        Language::English.load();
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().to_path_buf();
        crate::words::FOLDER.set(Some(folder.clone()));
        let mut deck = deck("The harbuor is open");
        deck.mark_clean();
        let ui = editor(deck, None).unwrap();
        crate::words::FOLDER.set(None);
        ui.set_ui_rtl(false);
        ui.show().unwrap();
        ui.invoke_focus_canvas();
        mock_elapsed_time(Duration::from_millis(1));
        let other = std::fs::File::create(folder.join("words.lock")).unwrap();
        other.lock().unwrap();
        let tools = ui.global::<crate::Spelling>();
        let run = |deed: &str| {
            tools.invoke_run(deed.into(), "".into());
            wait(&ui);
        };
        run("next");
        assert_eq!(tools.get_card().word, "harbuor");
        run("add");
        assert!(!tools.get_card().shown);
        // The user is told when it takes longer, but only once.
        assert!(!ui.get_error().contains("in use"), "{}", ui.get_error());
        mock_elapsed_time(AGAIN);
        assert!(ui.get_error().contains("in use"), "{}", ui.get_error());
        ui.set_error(SharedString::new());
        mock_elapsed_time(AGAIN);
        assert_eq!(ui.get_error(), "");
        // The other one has added a word of its own.
        let file = folder.join("words.txt");
        std::fs::write(&file, "tide\n").unwrap();
        drop(other);
        ui.window().dispatch_event(WindowEvent::CloseRequested);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "harbuor\ntide\n");
    }

    /// The session of the computer ends while another app has the dictionary. The copy of
    /// the work does not wait for a word, and the word is kept when there is time.
    #[test]
    fn the_end_of_the_session_keeps_the_words_that_wait() {
        i_slint_backend_testing::init_no_event_loop();
        Language::English.load();
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().to_path_buf();
        let kept = folder.join("recovery");
        std::fs::create_dir(&kept).unwrap();
        crate::words::FOLDER.set(Some(folder.clone()));
        crate::keep_unsaved_work_in(Some(kept.clone()));
        let mut deck = deck("The harbuor is wiide");
        deck.mark_clean();
        let ui = editor(deck, None).unwrap();
        crate::words::FOLDER.set(None);
        crate::keep_no_unsaved_work();
        ui.set_ui_rtl(false);
        ui.show().unwrap();
        ui.invoke_focus_canvas();
        let copies = || {
            let files = std::fs::read_dir(&kept).unwrap().flatten();
            files
                .filter(|file| file.path().extension().is_some_and(|e| e == "pptx"))
                .count()
        };
        let written = || std::fs::read_to_string(folder.join("words.txt")).unwrap_or_default();
        let hold = || {
            let other = std::fs::File::create(folder.join("words.lock")).unwrap();
            other.lock().unwrap();
            other
        };
        let tools = ui.global::<crate::Spelling>();
        let add = |word: &str| {
            tools.invoke_run("next".into(), "".into());
            wait(&ui);
            assert_eq!(tools.get_card().word, word);
            tools.invoke_run("add".into(), "".into());
        };

        // Nothing is unsaved, and only the word waits.
        let other = hold();
        add("harbuor");
        assert!(!ui.get_dirty() && !ui.invoke_keep_now(0));
        drop(other);
        assert!(ui.invoke_keep_now(60_000));
        assert_eq!(written(), "harbuor\n");
        assert_eq!(copies(), 0);

        // The dictionary stays in use, and the work is not saved.
        let other = hold();
        add("wiide");
        ui.invoke_action(crate::Command::TextBox);
        assert!(ui.get_dirty() && !ui.invoke_keep_now(5_000));
        assert_eq!(copies(), 1);
        assert_eq!(written(), "harbuor\n");
        drop(other);
        assert!(ui.invoke_keep_now(60_000));
        assert_eq!(written(), "harbuor\nwiide\n");
        assert_eq!(copies(), 1);
        ui.invoke_discard();
        assert_eq!(copies(), 0);
    }

    #[test]
    fn places_go_from_the_text_to_its_lines_and_back() {
        let lines = ["ab", "", "cde"].map(|text| TextParagraph::plain(text, 18., false));
        for (at, place) in [
            (0, (0, 0)),
            (2, (0, 2)),
            (3, (1, 0)),
            (4, (2, 0)),
            (7, (2, 3)),
        ] {
            assert_eq!(place_in(&lines, at), place);
            assert_eq!(start_of(&lines, place.0) + place.1, at);
        }
        assert_eq!(place_in(&lines, 90), (0, 0));
    }
}
