// SPDX-License-Identifier: MPL-2.0
//! One authenticated Hub exchange. This path never initializes the editor.
use shara2e7_core::{
    diagnostics::{self, DEFAULT_LOG_MAX_BYTES},
    hub::{Mode, Outcome, Request},
    write::replace_file,
};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    process::ExitCode,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub fn run(mode: Mode, input: impl Read, output: impl Write) -> ExitCode {
    let folder = shara2e7_slint::launch::data_folder();
    let logs = folder.as_ref().map(|f| f.join("logs"));
    diagnostics::keep_logs_in(logs.clone());
    let result = folder
        .as_deref()
        .and_then(|state| exchange(mode, state, input, output));
    let accepted = matches!(result, Some(Outcome::Accepted(_)));
    let event = mode.record(accepted, result.is_some());
    if let Some(logs) = logs {
        // The document logger accepts document categories only. Keep the
        // Hub's fixed labels separately, under the same per-file size cap.
        let path = logs.join("hub.log");
        if fs::metadata(&path).is_ok_and(|m| m.len() > DEFAULT_LOG_MAX_BYTES - 64) {
            let _ = fs::rename(&path, logs.join("hub.log.1"));
        }
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(file, "{event} accepted={accepted}");
        }
    }
    if result.is_some() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn exchange(mode: Mode, state: &Path, input: impl Read, output: impl Write) -> Option<Outcome> {
    // Signed out: selection returns no metadata. A well-formed request
    // still gets a correlated reply, but no reference or bookmark is a grant.
    if matches!(mode, Mode::Select) {
        return None;
    }
    let request = Request::read(mode, input)?;
    reserve(state, &request)?;
    let outcome = Outcome::Rejected;
    request.write_reply(output, &outcome).ok()?;
    Some(outcome)
}

const CAPACITY: usize = 4096;
const RECORD: usize = 36 + 8;

// The lock has a stable name across atomic replacements. Never evict a live
// ID, reset an unreadable ledger, or return a reply before persistence.
fn reserve(state: &Path, request: &Request) -> Option<()> {
    let folder = state.join("hub");
    fs::create_dir_all(&folder).ok()?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join("replay.lock"))
        .ok()?;
    lock.try_lock().ok()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
    if request.expires <= now || request.expires - now > 60 {
        return None;
    }
    let path = folder.join("replay.v1");
    let mut previous = Vec::new();
    match File::open(&path) {
        Ok(file) => {
            file.take((CAPACITY * RECORD + 1) as u64)
                .read_to_end(&mut previous)
                .ok()?;
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    let (records, tail) = previous.as_chunks::<RECORD>();
    if !tail.is_empty() {
        return None;
    }
    let mut next = Vec::new();
    for record in records {
        let (id, expiry) = record.split_at(36);
        if u64::from_be_bytes(expiry.try_into().ok()?) > now {
            if id == request.id().as_bytes() {
                return None;
            }
            next.extend_from_slice(record);
        }
    }
    if next.len() >= CAPACITY * RECORD {
        return None;
    }
    next.extend_from_slice(request.id().as_bytes());
    next.extend_from_slice(&request.expires.to_be_bytes());
    replace_file(&next, &path, Duration::ZERO).ok()?;
    Some(())
}
