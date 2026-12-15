// SPDX-License-Identifier: MPL-2.0
use anyhow::{Context, Result};
use slint::ComponentHandle;
use std::{fs::File, io::Read};
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().context("usage: shara2e7 FILE [snapshot.png]")?;
    let mut data = vec![];
    File::open(path)?
        .take(shara2e7_core::MAX_INPUT as u64 + 1)
        .read_to_end(&mut data)?;
    let deck = shara2e7_core::open(&data)?;
    let ui = shara2e7_slint::viewer(deck)?;
    ui.on_link(|url| eprintln!("Link (not opened): {url:?}"));
    let timer = slint::Timer::default();
    let result = std::rc::Rc::new(std::cell::RefCell::new(Ok(())));
    if let Some(path) = args.next() {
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
