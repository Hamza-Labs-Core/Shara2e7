// SPDX-License-Identifier: MPL-2.0
use anyhow::{Context, Result, bail};
use shara2e7_core::edit::{DeckSession, SlideAspect, SlideLayoutKind};
use shara2e7_core::write::save_pptx_atomic;
use slint::ComponentHandle;
use std::{
    ffi::OsString,
    fmt::Write as _,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

fn read_bounded(path: &Path) -> Result<Vec<u8>> {
    let mut data = vec![];
    File::open(path)?
        .take(shara2e7_core::MAX_INPUT as u64 + 1)
        .read_to_end(&mut data)?;
    Ok(data)
}

fn run_cli_new(args: &[OsString]) -> Result<()> {
    let mut rtl = false;
    let mut aspect = SlideAspect::Widescreen16x9;
    let mut out: Option<PathBuf> = None;
    for arg in args {
        match arg.to_str() {
            Some("--rtl") => rtl = true,
            Some("--ltr") => rtl = false,
            Some("--aspect=16:9") => aspect = SlideAspect::Widescreen16x9,
            Some("--aspect=4:3") => aspect = SlideAspect::Standard4x3,
            _ if out.is_none() => out = Some(PathBuf::from(arg)),
            _ => bail!("usage: shara2e7 new [--rtl] [--aspect=16:9|4:3] <output.pptx>"),
        }
    }
    let out = out.context("usage: shara2e7 new [--rtl] [--aspect=16:9|4:3] <output.pptx>")?;
    let session = DeckSession::new_with_layout(aspect, SlideLayoutKind::Title, rtl)?;
    save_pptx_atomic(&session, &out)
}

fn run_cli_extract_notes(args: &[OsString]) -> Result<()> {
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut i = 0usize;
    while i < args.len() {
        match args[i].to_str() {
            Some("-o") | Some("--output") => {
                i += 1;
                let val = args.get(i).context("missing value for -o/--output")?;
                output = Some(PathBuf::from(val));
            }
            _ if input.is_none() => input = Some(PathBuf::from(&args[i])),
            _ => bail!("usage: shara2e7 extract-notes <input.pptx|input.odp> [-o <out.txt>]"),
        }
        i += 1;
    }
    let input =
        input.context("usage: shara2e7 extract-notes <input.pptx|input.odp> [-o <out.txt>]")?;
    let data = read_bounded(&input)?;
    let deck = shara2e7_core::open(&data)?;
    let mut out_text = String::new();
    for idx in 0..deck.len() {
        if let Some(slide) = deck.slide(idx)
            && !slide.notes.is_empty()
        {
            let _ = writeln!(out_text, "--- Slide {} ---\n{}", idx + 1, slide.notes);
        }
    }
    if let Some(path) = output {
        fs::write(path, out_text)?;
    } else {
        print!("{out_text}");
    }
    Ok(())
}

fn run_cli_info(args: &[OsString]) -> Result<()> {
    let input = args
        .first()
        .map(PathBuf::from)
        .context("usage: shara2e7 info <input.pptx|input.odp>")?;
    let data = read_bounded(&input)?;
    let deck = shara2e7_core::open(&data)?;
    let hidden = (0..deck.len()).filter(|&i| deck.is_hidden(i)).count();
    println!(
        "slides={} hidden={} truncated={}",
        deck.len(),
        hidden,
        deck.any_truncated()
    );
    Ok(())
}

fn main() -> Result<()> {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(cmd) = args.first().and_then(|a| a.to_str()) {
        if cmd == "new" {
            return run_cli_new(&args[1..]);
        }
        if cmd == "extract-notes" {
            return run_cli_extract_notes(&args[1..]);
        }
        if cmd == "info" {
            return run_cli_info(&args[1..]);
        }
    }
    let mut iter = args.into_iter();
    let path = iter
        .next()
        .map(PathBuf::from)
        .context("usage: shara2e7 FILE [snapshot.png]")?;
    let data = read_bounded(&path)?;
    let deck = shara2e7_core::open(&data)?;
    let ui = shara2e7_slint::viewer(deck)?;
    ui.on_link(|url| eprintln!("Link (not opened): {url:?}"));
    let timer = slint::Timer::default();
    let result = std::rc::Rc::new(std::cell::RefCell::new(Ok(())));
    if let Some(path) = iter.next() {
        let weak = ui.as_weak();
        let output = result.clone();
        let started = std::time::Instant::now();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(100),
            move || {
                let Some(ui) = weak.upgrade() else { return };
                let ready = ui.get_frame().size().width > 0
                    && (0..ui.get_count().min(5)).all(|i| ui.invoke_thumbnail(i).size().width > 0);
                if !ready && ui.get_error().is_empty() && started.elapsed().as_secs() < 30 {
                    return;
                }
                *output.borrow_mut() = if ready {
                    snapshot(&ui, &path)
                } else {
                    Err(anyhow::anyhow!("snapshot unavailable: {}", ui.get_error()))
                };
                let _ = ui.hide();
            },
        );
    }
    ui.run()?;
    timer.stop();
    result.replace(Ok(()))?;
    Ok(())
}
fn snapshot(ui: &shara2e7_slint::ViewerWindow, path: &std::ffi::OsStr) -> Result<()> {
    let shot = ui.window().take_snapshot()?;
    image::save_buffer(
        std::path::Path::new(path),
        shot.as_bytes(),
        shot.width(),
        shot.height(),
        image::ColorType::Rgba8,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_new_and_extract_notes_roundtrip() {
        let dir = std::env::temp_dir().join(format!("shara2e7-cli-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let pptx = dir.join("deck.pptx");
        let notes_out = dir.join("notes.txt");
        run_cli_new(&[
            OsString::from("--rtl"),
            OsString::from("--aspect=16:9"),
            pptx.as_os_str().to_os_string(),
        ])
        .unwrap();
        let mut session = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        session.set_slide_notes(0, "ملاحظة اختبار".into()).unwrap();
        save_pptx_atomic(&session, &pptx).unwrap();
        run_cli_extract_notes(&[
            pptx.as_os_str().to_os_string(),
            OsString::from("-o"),
            notes_out.as_os_str().to_os_string(),
        ])
        .unwrap();
        let notes = fs::read_to_string(&notes_out).unwrap();
        assert!(notes.contains("ملاحظة اختبار"));
        let _ = fs::remove_file(&pptx);
        let _ = fs::remove_file(&notes_out);
        let _ = fs::remove_dir(&dir);
    }
}
