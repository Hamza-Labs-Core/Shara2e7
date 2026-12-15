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
    if let Some(path) = args.next() {
        let weak = ui.as_weak();
        slint::Timer::single_shot(std::time::Duration::from_millis(750), move || {
            if let Some(ui) = weak.upgrade() {
                if let Err(e) = snapshot(&ui, &path) {
                    eprintln!("{e}")
                }
                let _ = ui.hide();
            }
        });
    }
    ui.run()?;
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
