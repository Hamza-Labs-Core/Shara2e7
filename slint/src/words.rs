// SPDX-License-Identifier: MPL-2.0
//! The words the user added to the dictionary, for all Maktab apps.
//!
//! They are in `Maktab/Dictionary/words.txt` in the folder for the settings of
//! the user, one on each line. Whoever changes the file holds `words.lock`, so
//! that two apps never write at the same time. Nosos has kept its own list
//! since before there was this one, in the same format. Its words count here
//! too, but its file belongs to it: Shara2e7 only reads it.
use anyhow::{Result, ensure};
use shara2e7_core::write::write_bytes_atomic;
use std::{
    collections::{BTreeSet, HashSet},
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const WORDS: &str = "words.txt";
const LOCK: &str = "words.lock";
/// How long the window waits for another app that writes. That takes no time.
const PATIENCE: Duration = Duration::from_millis(200);
/// No word is added to a list with this many, and the longest file that is
/// read.
const MOST: usize = 50_000;
const LONGEST: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct Dictionary {
    /// Where the shared words are. None: only in memory.
    folder: Option<PathBuf>,
    /// The folder of Nosos.
    nosos: Option<PathBuf>,
    shared: HashSet<String>,
    others: HashSet<String>,
    patience: Duration,
}

impl Default for Dictionary {
    fn default() -> Self {
        Self {
            folder: None,
            nosos: None,
            shared: HashSet::new(),
            others: HashSet::new(),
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

/// Hold the file at `path` until the result is dropped. None when another app
/// does not let go of it in time.
fn turn(path: &Path, patience: Duration) -> Option<fs::File> {
    let mut options = fs::File::options();
    options.write(true).create(true).truncate(false);
    let file = options.open(path).ok()?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Err(fs::TryLockError::WouldBlock) if start.elapsed() < patience => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(fs::TryLockError::WouldBlock) => return None,
            // Some file systems have no locks.
            Ok(()) | Err(fs::TryLockError::Error(_)) => return Some(file),
        }
    }
}

impl Dictionary {
    /// The words of the person at the computer. Tests keep theirs in memory,
    /// unless they name a folder of their own.
    pub fn user() -> Self {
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
        has(&self.shared, &word) || has(&self.others, &word)
    }

    /// Whether a word can be taken out here. One that is only in the list of
    /// Nosos is taken out there.
    pub fn can_forget(&self, word: &str) -> bool {
        let word = plain(word);
        has(&self.shared, &word) && !has(&self.others, &word)
    }

    pub fn add(&mut self, word: &str) -> Result<()> {
        let word = plain(word);
        ensure!(!word.trim().is_empty(), "no word");
        self.change(|lines| {
            if !known(lines).contains(&word) {
                ensure!(lines.len() < MOST, "the dictionary is full");
                lines.insert(word);
            }
            Ok(())
        })
    }

    pub fn forget(&mut self, word: &str) -> Result<()> {
        let word = plain(word);
        let small = word.to_lowercase();
        self.change(|lines| {
            lines.retain(|line| {
                let line = plain(line);
                line != word && line != small
            });
            Ok(())
        })
    }

    fn change(&mut self, change: impl FnOnce(&mut BTreeSet<String>) -> Result<()>) -> Result<()> {
        let Some(folder) = &self.folder else {
            let mut lines = self.shared.iter().cloned().collect();
            change(&mut lines)?;
            self.shared = known(&lines);
            return Ok(());
        };
        fs::create_dir_all(folder)?;
        // Another window may add a word at this moment: one after the other.
        let turn = turn(&folder.join(LOCK), self.patience);
        ensure!(turn.is_some(), "another app holds the dictionary");
        // A file that is there and cannot be read is not written over.
        let path = behind(folder.join(WORDS))?;
        let mut lines = read(&path)?;
        change(&mut lines)?;
        let mut text = String::new();
        for line in &lines {
            text.push_str(line);
            text.push('\n');
        }
        ensure!(text.len() as u64 <= LONGEST, "the dictionary is too long");
        write_bytes_atomic(text.as_bytes(), &path, None, true)?;
        self.shared = known(&lines);
        Ok(())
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
        assert!(words.add("port").is_err());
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
        assert!(words.add("harbour").is_err());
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

    #[test]
    fn an_app_that_holds_the_list_does_not_hold_the_window() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().to_path_buf();
        let held = turn(&folder.join(LOCK), PATIENCE).unwrap();
        let mut words = Dictionary::at(Some(folder), None);
        let start = Instant::now();
        assert!(words.add("tide").is_err() && !words.knows("tide"));
        assert!(start.elapsed() < Duration::from_secs(2));
        drop(held);
        words.add("tide").unwrap();
        assert!(words.knows("tide"));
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
