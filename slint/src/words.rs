// SPDX-License-Identifier: MPL-2.0
//! The words the user added to the dictionary, for all Maktab apps.
//!
//! They are in `Maktab/Dictionary/words.txt` in the folder for the settings of
//! the user, one on each line. Whoever changes the file holds `words.lock`, so
//! that two apps never write at the same time. Nosos has kept its own list
//! since before there was this one, in the same format. Its words count here
//! too, but its file belongs to it: Shara2e7 only reads it.
use anyhow::{Result, ensure};
use shara2e7_core::write::replace_file;
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    io::{self, ErrorKind},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const WORDS: &str = "words.txt";
const LOCK: &str = "words.lock";
/// How long the window waits for another app that writes, which takes no time
/// as a rule, and how long when it closes.
const PATIENCE: Duration = Duration::from_millis(200);
const LAST: Duration = Duration::from_secs(2);
/// The time between two attempts.
const PAUSE: Duration = Duration::from_millis(5);
/// How often in a row Windows may refuse the list, at the tries from time to
/// time, before it is no longer taken for one that another program holds.
const DENIALS: u32 = 6;
/// No word is added to a list with this many, and the longest file that is
/// read.
const MOST: usize = 50_000;
const LONGEST: u64 = 4 * 1024 * 1024;

/// Why a word is not in the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trouble {
    /// Another app or program holds it now. The word waits.
    InUse,
    /// The word does not fit.
    Full,
    /// Anything else: trying again would not help.
    NotKept,
}

#[derive(Debug, Clone)]
pub struct Dictionary {
    /// Where the shared words are. None: only in memory.
    folder: Option<PathBuf>,
    /// The folder of Nosos.
    nosos: Option<PathBuf>,
    shared: HashSet<String>,
    others: HashSet<String>,
    /// Words to add to the shared ones, or to take out where the second is
    /// false, while another app holds them. They count at once.
    waiting: Vec<(String, bool)>,
    /// Someone asked why they wait, and has the answer.
    told: bool,
    /// How often in a row Windows refused it at the tries from time to time.
    denied: u32,
    patience: Duration,
}

impl Default for Dictionary {
    fn default() -> Self {
        Self {
            folder: None,
            nosos: None,
            shared: HashSet::new(),
            others: HashSet::new(),
            waiting: vec![],
            told: false,
            denied: 0,
            patience: PATIENCE,
        }
    }
}

/// A word as it is kept: vowel marks make no difference, and neither does the
/// kind of the apostrophe.
fn plain(word: &str) -> String {
    nosos_spell::letters(word)
        .chars()
        .filter(|c| !matches!(c, '\u{64b}'..='\u{652}' | '\u{670}' | '\u{640}'))
        .map(|c| if c == '\u{2019}' { '\'' } else { c })
        .collect()
}

fn has(words: &HashSet<String>, word: &str) -> bool {
    words.contains(word) || words.contains(&word.to_lowercase())
}

/// The lines of a file, as they are. A file that is not there has none.
fn read(path: &Path) -> Result<BTreeSet<String>> {
    let text = match fs::metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeSet::new()),
        Err(error) => return Err(error.into()),
        Ok(file) => {
            ensure!(file.len() <= LONGEST, "the dictionary is too long");
            fs::read_to_string(path)?
        }
    };
    Ok(text
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect())
}

/// What the lines say. Someone may have written them by hand.
fn known(lines: &BTreeSet<String>) -> HashSet<String> {
    let words = lines.iter().map(|line| plain(line));
    words.filter(|word| !word.is_empty()).collect()
}

/// The file that is behind a link, which stays a link.
fn behind(path: PathBuf) -> Result<PathBuf> {
    match fs::symlink_metadata(&path) {
        Ok(file) if file.is_symlink() => Ok(fs::canonicalize(&path)?),
        _ => Ok(path),
    }
}

/// The number Windows has for what went wrong.
fn code(error: &anyhow::Error) -> Option<i32> {
    let error = error.downcast_ref::<io::Error>()?;
    error.raw_os_error().filter(|_| cfg!(windows))
}

/// Whether another app has its turn, or another program holds the file at this
/// moment: a sharing violation or a lock violation of Windows.
fn in_use(error: &anyhow::Error) -> bool {
    matches!(code(error), Some(32 | 33))
        || error
            .downcast_ref::<io::Error>()
            .is_some_and(|error| error.kind() == ErrorKind::WouldBlock)
}

/// Try until then while another program holds the file.
fn again<T>(until: Instant, mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
    loop {
        match attempt() {
            Err(error) if in_use(&error) && Instant::now() < until => std::thread::sleep(PAUSE),
            done => return done,
        }
    }
}

/// Hold the file at `path` until the result is dropped.
fn turn(path: &Path, until: Instant) -> Result<fs::File> {
    let mut options = fs::File::options();
    options.write(true).create(true).truncate(false);
    let file = again(until, || Ok(options.open(path)?))?;
    again(until, || match file.try_lock() {
        Err(fs::TryLockError::WouldBlock) => Err(io::Error::from(ErrorKind::WouldBlock).into()),
        // Some file systems have no locks.
        Ok(()) | Err(fs::TryLockError::Error(_)) => Ok(()),
    })?;
    Ok(file)
}

/// Whether the word is in the list in these letters, or will be.
fn holds(shared: &HashSet<String>, waiting: &[(String, bool)], word: &str) -> bool {
    // Taking a word out takes out its small letters too.
    let about =
        |(other, keep): &&(String, bool)| other == word || !keep && other.to_lowercase() == word;
    match waiting.iter().rev().find(about) {
        Some((_, keep)) => *keep,
        None => shared.contains(word),
    }
}

/// Make the changes, first the words that go, which makes room. Gives whether
/// anything is new, and whether some words did not fit.
fn change(lines: &mut BTreeSet<String>, changes: &[(String, bool)]) -> (bool, bool) {
    let before = lines.len();
    for (word, _) in changes.iter().filter(|(_, keep)| !keep) {
        let small = word.to_lowercase();
        lines.retain(|line| {
            let line = plain(line);
            line != *word && line != small
        });
    }
    let (mut new, mut full) = (lines.len() != before, false);
    let mut length: usize = lines.iter().map(|line| line.len() + 1).sum();
    let mut have = known(lines);
    for (word, _) in changes.iter().filter(|(_, keep)| *keep) {
        if have.contains(word) {
            continue;
        }
        let longer = length + word.len() + 1;
        if lines.len() >= MOST || longer as u64 > LONGEST {
            full = true;
            continue;
        }
        length = longer;
        have.insert(word.clone());
        lines.insert(word.clone());
        new = true;
    }
    (new, full)
}

#[cfg(test)]
thread_local! {
    /// Where a test wants the words of its windows.
    pub static FOLDER: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

impl Dictionary {
    /// The words of the person at the computer. Tests keep theirs in memory,
    /// unless they name a folder of their own.
    pub fn user() -> Self {
        #[cfg(test)]
        if let Some(folder) = FOLDER.with_borrow(Clone::clone) {
            return Self::at(Some(folder), None);
        }
        let absolute = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        let home = || absolute("HOME");
        let named = absolute("MAKTAB_SETTINGS_DIR").map(|folder| folder.join("Dictionary"));
        if cfg!(any(test, feature = "test-settings")) {
            return Self::at(named, None);
        }
        let (own, nosos) = if cfg!(windows) {
            (absolute("APPDATA"), absolute("LOCALAPPDATA"))
        } else if cfg!(target_os = "macos") {
            let support = home().map(|home| home.join("Library/Application Support"));
            (support.clone(), support)
        } else {
            (
                absolute("XDG_CONFIG_HOME").or_else(|| Some(home()?.join(".config"))),
                absolute("XDG_STATE_HOME").or_else(|| Some(home()?.join(".local/state"))),
            )
        };
        Self::at(
            named.or_else(|| Some(own?.join("Maktab").join("Dictionary"))),
            nosos.map(|folder| folder.join("Nosos")),
        )
    }

    /// The shared words in `folder`, and those in the folder of Nosos.
    pub fn at(folder: Option<PathBuf>, nosos: Option<PathBuf>) -> Self {
        let mut new = Self {
            folder,
            nosos,
            ..Self::default()
        };
        new.look();
        new
    }

    /// Read them again: another app may have changed them. Gives whether there
    /// is anything new. A file that cannot be read now leaves them as they are.
    pub fn look(&mut self) -> bool {
        let mut changed = false;
        for (folder, words) in [
            (&self.folder, &mut self.shared),
            (&self.nosos, &mut self.others),
        ] {
            let Some(folder) = folder else { continue };
            if let Ok(lines) = read(&folder.join(WORDS)) {
                let now = known(&lines);
                changed |= now != *words;
                *words = now;
            }
        }
        changed
    }

    pub fn knows(&self, word: &str) -> bool {
        let word = plain(word);
        self.holds(&word) || has(&self.others, &word)
    }

    /// Whether a word is among the shared ones, or will be.
    fn holds(&self, word: &str) -> bool {
        holds(&self.shared, &self.waiting, word)
            || holds(&self.shared, &self.waiting, &word.to_lowercase())
    }

    /// Whether a word can be taken out here. One that is only in the list of
    /// Nosos is taken out there.
    pub fn can_forget(&self, word: &str) -> bool {
        let word = plain(word);
        self.holds(&word) && !has(&self.others, &word)
    }

    /// Whether there are words that another app keeps from the list.
    pub fn waits(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// A word that cannot be kept because another app holds the list counts
    /// from now on, and waits.
    pub fn add(&mut self, word: &str) -> Result<(), Trouble> {
        self.change(word, true)
    }

    pub fn forget(&mut self, word: &str) -> Result<(), Trouble> {
        self.change(word, false)
    }

    fn change(&mut self, word: &str, keep: bool) -> Result<(), Trouble> {
        let word = plain(word);
        if word.trim().is_empty() {
            return Err(Trouble::NotKept);
        }
        let small = word.to_lowercase();
        self.waiting
            .retain(|(other, _)| *other != word && (keep || *other != small));
        self.waiting.push((word, keep));
        match self.keep(self.patience) {
            Err(Trouble::InUse) => Ok(()),
            done => done,
        }
    }

    /// Write the words that wait. In all it waits this long for others, and
    /// tries once when that is nothing. After [`Trouble::InUse`] they go on
    /// waiting.
    pub fn keep(&mut self, patience: Duration) -> Result<(), Trouble> {
        if self.waiting.is_empty() {
            return Ok(());
        }
        let done = self.write(Instant::now() + patience);
        if let Err(error) = &done {
            tracing::warn!("dictionary: {error:#}");
            // Windows says "access denied" of a file that may not be written,
            // but also of one that is held. Only trying again tells which.
            let denied = code(error) == Some(5);
            if !denied {
                self.denied = 0;
            }
            if in_use(error) || denied && self.denied < DENIALS {
                return Err(Trouble::InUse);
            }
        }
        self.waiting.clear();
        self.told = false;
        self.denied = 0;
        match done {
            Ok(false) => Ok(()),
            Ok(true) => Err(Trouble::Full),
            Err(_) => Err(Trouble::NotKept),
        }
    }

    /// The same from time to time. Gives what to tell the user: once, when the
    /// list is still in use.
    pub fn keep_later(&mut self) -> Option<Trouble> {
        if !self.waits() {
            return None;
        }
        // Only these are far enough apart to tell: words can be added quickly.
        self.denied += 1;
        let trouble = self.keep(Duration::ZERO).err()?;
        let known = trouble == Trouble::InUse && std::mem::replace(&mut self.told, true);
        (!known).then_some(trouble)
    }

    /// The same as the window closes.
    pub fn keep_last(&mut self) {
        // The log has the reason.
        let _ = self.keep(LAST);
    }

    /// Gives whether some words did not fit.
    fn write(&mut self, until: Instant) -> Result<bool> {
        let Some(folder) = &self.folder else {
            let mut lines = self.shared.iter().cloned().collect();
            let (_, full) = change(&mut lines, &self.waiting);
            self.shared = known(&lines);
            return Ok(full);
        };
        fs::create_dir_all(folder)?;
        // Another window may add a word at this moment: one after the other.
        let _turn = turn(&folder.join(LOCK), until)?;
        // What the others wrote until now is read again each time. A file that
        // is there and cannot be read is not written over.
        let path = behind(folder.join(WORDS))?;
        let mut lines = again(until, || read(&path))?;
        let (new, full) = change(&mut lines, &self.waiting);
        if new {
            let mut text = String::new();
            for line in &lines {
                text.push_str(line);
                text.push('\n');
            }
            // One that is longer would not be read again.
            ensure!(text.len() as u64 <= LONGEST, "the dictionary is too long");
            let left = until.saturating_duration_since(Instant::now());
            replace_file(text.as_bytes(), &path, left)?;
        }
        self.shared = known(&lines);
        Ok(full)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_added_in_one_app_counts_in_the_others() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("Maktab").join("Dictionary");
        let open = || Dictionary::at(Some(folder.clone()), None);
        let (mut one, mut two) = (open(), open());
        assert!(!one.knows("Shara2e7") && !one.look());
        one.add("Rosoom").unwrap();
        // The other one still has the words from before, and loses none.
        two.add("مَكتَب").unwrap();
        assert!(one.look() && !one.look());
        for app in [&one, &two, &open()] {
            assert!(app.knows("Rosoom") && app.knows("مكتب") && app.knows("مكتـب"));
            assert!(app.can_forget("مكتب"));
            assert!(!app.knows("rosoom"));
        }
        assert_eq!(
            fs::read_to_string(folder.join(WORDS)).unwrap(),
            "Rosoom\nمكتب\n"
        );
        one.forget("Rosoom").unwrap();
        assert!(two.look() && !two.knows("Rosoom") && two.knows("مكتب"));
        // A small word counts at the start of a sentence too.
        one.add("backend").unwrap();
        assert!(one.knows("Backend") && one.knows("backend"));
        one.forget("Backend").unwrap();
        assert!(!one.knows("backend"));
    }

    #[test]
    fn the_words_of_nosos_count_and_its_file_stays_as_it_is() {
        let home = tempfile::tempdir().unwrap();
        let nosos = home.path().join("Nosos");
        fs::create_dir_all(&nosos).unwrap();
        let file = nosos.join(WORDS);
        fs::write(&file, "\u{feff}Bareed\r\nنصوص\r\n").unwrap();
        let shared = home.path().join("shared");
        let mut words = Dictionary::at(Some(shared.clone()), Some(nosos.clone()));
        assert!(words.knows("Bareed") && words.knows("نصوص"));
        assert!(!words.can_forget("Bareed"));
        words.add("Jadawel").unwrap();
        words.forget("Bareed").unwrap();
        assert!(words.knows("Bareed") && words.knows("Jadawel"));
        let now = fs::read_to_string(&file).unwrap();
        assert_eq!(now, "\u{feff}Bareed\r\nنصوص\r\n");
        assert_eq!(fs::read_dir(&nosos).unwrap().count(), 1);
        assert_eq!(fs::read_to_string(shared.join(WORDS)).unwrap(), "Jadawel\n");
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_written_over() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().to_path_buf();
        let file = folder.join(WORDS);
        let mut words = Dictionary::at(Some(folder), None);
        words.add("tide").unwrap();
        fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
        assert_eq!(words.add("port"), Err(Trouble::NotKept));
        assert!(!words.knows("port"));
        assert_eq!(fs::read(&file).unwrap(), [0xff, 0xfe, 0x00]);
        // What was read before still counts.
        assert!(!words.look() && words.knows("tide"));
    }

    #[test]
    fn many_windows_at_once_lose_no_word() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().to_path_buf();
        let names = ["ab", "cd", "ef", "gh"];
        std::thread::scope(|scope| {
            for name in names {
                let folder = folder.clone();
                scope.spawn(move || {
                    let mut words = Dictionary::at(Some(folder), None);
                    // A slow computer is not what this is about.
                    words.patience = Duration::from_secs(60);
                    for i in 0..10 {
                        let letter = char::from(b'a' + i);
                        words.add(&format!("{name}{letter}")).unwrap();
                    }
                });
            }
        });
        assert_eq!(read(&folder.join(WORDS)).unwrap().len(), 40);
    }

    #[test]
    fn a_long_list_is_never_cut() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().to_path_buf();
        let file = folder.join(WORDS);
        let name = |i: usize| -> String {
            let letter = |by: usize| char::from(b'a' + (i / by % 26) as u8);
            [26 * 26 * 26, 26 * 26, 26, 1].map(letter).iter().collect()
        };
        let long: String = (0..=MOST).map(|i| name(i) + "\n").collect();
        fs::write(&file, &long).unwrap();
        let mut words = Dictionary::at(Some(folder), None);
        assert!(words.knows(&name(MOST)));
        assert_eq!(words.add("harbour"), Err(Trouble::Full));
        assert!(!words.knows("harbour"));
        assert_eq!(fs::read_to_string(&file).unwrap(), long);
        // One that is taken out is the only one that is gone.
        words.forget(&name(7)).unwrap();
        assert_eq!(read(&file).unwrap().len(), MOST);
    }

    #[test]
    fn lines_that_were_written_by_hand_count_and_stay() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().to_path_buf();
        let file = folder.join(WORDS);
        fs::write(&file, "مَكتَب\r\n  o\u{2019}clocky \r\n\r\n").unwrap();
        let mut words = Dictionary::at(Some(folder), None);
        assert!(words.knows("مكتب") && words.knows("o'clocky"));
        words.add("مكتب").unwrap();
        words.add("tide").unwrap();
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "o\u{2019}clocky\ntide\nمَكتَب\n"
        );
        words.forget("مكتب").unwrap();
        assert!(!words.knows("مكتب") && words.knows("tide"));
    }

    /// A word that comes while another app has its turn counts at once, and is
    /// in the list when that app is done.
    #[test]
    fn a_word_waits_for_another_app() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().to_path_buf();
        let held = turn(&folder.join(LOCK), Instant::now()).unwrap();
        let mut words = Dictionary::at(Some(folder.clone()), None);
        let start = Instant::now();
        words.add("tide").unwrap();
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(words.waits() && words.knows("Tide") && words.can_forget("tide"));
        assert!(!folder.join(WORDS).exists());
        // The user is told when it takes longer, but only once.
        assert_eq!(words.keep_later(), Some(Trouble::InUse));
        assert_eq!(words.keep_later(), None);
        // The other one has added a word of its own.
        fs::write(folder.join(WORDS), "port\nquay\n").unwrap();
        assert!(words.look() && words.knows("tide") && words.knows("port"));
        // A word that is taken out does not come back with one that waits.
        words.add("pier").unwrap();
        words.forget("Pier").unwrap();
        words.forget("quay").unwrap();
        assert!(!words.knows("pier") && !words.knows("quay"));
        drop(held);
        words.keep(Duration::from_secs(60)).unwrap();
        assert!(!words.waits() && words.knows("tide") && !words.knows("quay"));
        let text = fs::read_to_string(folder.join(WORDS)).unwrap();
        assert_eq!(text, "port\ntide\n");
    }

    /// Another program that lets the list be read but not replaced does not stop
    /// the window, which tries again from time to time.
    #[cfg(windows)]
    #[test]
    fn a_list_that_is_held_does_not_hold_the_window() {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().to_path_buf();
        let file = folder.join(WORDS);
        fs::write(&file, "port\n").unwrap();
        for share in [0, FILE_SHARE_READ] {
            let mut options = fs::File::options();
            options.read(true).share_mode(share);
            let held = options.open(&file).unwrap();
            let mut words = Dictionary::at(Some(folder.clone()), None);
            let word = format!("tide{share}");
            words.add(&word).unwrap();
            // The fastest of a few: the disk may be slow, the wait is not to be.
            let mut fastest = Duration::MAX;
            for _ in 0..3 {
                let start = Instant::now();
                words.keep_later();
                fastest = fastest.min(start.elapsed());
                assert!(words.waits() && words.knows(&word));
            }
            assert!(fastest < Duration::from_millis(200), "{fastest:?}");
            drop(held);
            words.keep(Duration::from_secs(60)).unwrap();
        }
        assert_eq!(read(&file).unwrap().len(), 3);
    }

    /// Windows says of a folder what it says of a file that may not be written.
    /// That is not tried for ever.
    #[test]
    fn a_list_that_is_always_refused_is_given_up() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().to_path_buf();
        fs::create_dir_all(folder.join(WORDS)).unwrap();
        let mut words = Dictionary::at(Some(folder), None);
        let first = words.add("tide");
        if cfg!(windows) {
            assert_eq!(first, Ok(()));
            // Any number of words can come at once.
            for _ in 0..DENIALS {
                assert_eq!(words.keep(Duration::ZERO), Err(Trouble::InUse));
            }
            let told: Vec<_> = (0..DENIALS).filter_map(|_| words.keep_later()).collect();
            assert_eq!(told, [Trouble::InUse, Trouble::NotKept]);
        } else {
            assert_eq!(first, Err(Trouble::NotKept));
        }
        assert!(!words.waits() && !words.knows("tide"));
        assert_eq!(words.keep_later(), None);
    }

    /// A list that is full refuses the word that does not fit, and nothing else.
    #[test]
    fn a_full_list_refuses_only_what_does_not_fit() {
        let changes = [("one", true), ("two", true), ("w7", false)];
        let changes = changes.map(|(word, keep)| (word.to_owned(), keep));
        let mut lines: BTreeSet<String> = (0..MOST).map(|i| format!("w{i}")).collect();
        assert_eq!(change(&mut lines, &changes), (true, true));
        assert!(lines.len() == MOST && lines.contains("one"));
        assert!(!lines.contains("two") && !lines.contains("w7"));
        // The same for a file that would be too long to be read again.
        let long = "x".repeat(LONGEST as usize - 5);
        let mut lines = BTreeSet::from([long]);
        let changes = ["three", "one"].map(|word| (word.to_owned(), true));
        assert_eq!(change(&mut lines, &changes), (true, true));
        assert!(lines.len() == 2 && lines.contains("one"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_list_stays_a_link() {
        let home = tempfile::tempdir().unwrap();
        let [folder, other] = ["one", "two"].map(|name| home.path().join(name));
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&other).unwrap();
        let (link, file) = (folder.join(WORDS), other.join("mine.txt"));
        fs::write(&file, "tide\n").unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let mut words = Dictionary::at(Some(folder), None);
        words.add("port").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&file).unwrap(), "port\ntide\n");
        // One that leads nowhere is left alone.
        fs::remove_file(&file).unwrap();
        assert!(words.add("quay").is_err());
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    }

    #[test]
    fn tests_never_see_the_words_of_the_user() {
        let words = Dictionary::user();
        assert!(words.nosos.is_none());
        if std::env::var_os("MAKTAB_SETTINGS_DIR").is_none() {
            assert!(words.folder.is_none());
        }
    }
}
