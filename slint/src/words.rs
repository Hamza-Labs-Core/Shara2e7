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
    collections::HashSet,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const WORDS: &str = "words.txt";
const LOCK: &str = "words.lock";
/// The most words that are kept, and the longest file that is read.
const MOST: usize = 50_000;
const LONGEST: u64 = 4 * 1024 * 1024;

#[derive(Debug, Clone, Default)]
pub struct Dictionary {
    /// Where the shared words are. None: only in memory.
    folder: Option<PathBuf>,
    /// The folder of Nosos.
    nosos: Option<PathBuf>,
    shared: HashSet<String>,
    others: HashSet<String>,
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

/// The words in a file. A file that is not there has none.
fn read(path: &Path) -> Result<HashSet<String>> {
    let text = match fs::metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(HashSet::new()),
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
        .take(MOST)
        .map(str::to_owned)
        .collect())
}

/// Hold the file at `path` until the result is dropped. None when another app
/// does not let go of it: a word takes no time to write.
fn turn(path: &Path) -> Option<fs::File> {
    let mut options = fs::File::options();
    options.write(true).create(true).truncate(false);
    let file = options.open(path).ok()?;
    let start = Instant::now();
    loop {
        match file.try_lock() {
            Err(fs::TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(2) => {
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
            if let Ok(now) = read(&folder.join(WORDS))
                && now != *words
            {
                *words = now;
                changed = true;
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
        self.change(|words| {
            ensure!(words.len() < MOST, "the dictionary is full");
            words.insert(word);
            Ok(())
        })
    }

    pub fn forget(&mut self, word: &str) -> Result<()> {
        let word = plain(word);
        let small = word.to_lowercase();
        self.change(|words| {
            words.retain(|w| *w != word && *w != small);
            Ok(())
        })
    }

    fn change(&mut self, change: impl FnOnce(&mut HashSet<String>) -> Result<()>) -> Result<()> {
        let Some(folder) = &self.folder else {
            return change(&mut self.shared);
        };
        fs::create_dir_all(folder)?;
        // Another window may add a word at this moment: one after the other.
        let turn = turn(&folder.join(LOCK));
        ensure!(turn.is_some(), "another app holds the dictionary");
        // A file that is there and cannot be read is not written over.
        let path = folder.join(WORDS);
        let mut words = read(&path)?;
        change(&mut words)?;
        let mut lines: Vec<_> = words.iter().map(String::as_str).collect();
        lines.sort_unstable();
        let mut text = lines.join("\n");
        text.push('\n');
        write_bytes_atomic(text.as_bytes(), &path, None, true)?;
        self.shared = words;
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
    fn tests_never_see_the_words_of_the_user() {
        let words = Dictionary::user();
        assert!(words.nosos.is_none());
        if std::env::var_os("MAKTAB_SETTINGS_DIR").is_none() {
            assert!(words.folder.is_none());
        }
    }
}
