// SPDX-License-Identifier: MPL-2.0
//! Pictures in the editor window: from a file, a drop or the clipboard, and
//! the crop, replace and description controls of the selected one.
use super::*;
use crate::{
    clipboard::{Clipboard, Pasted},
    picker::{self, Choice},
};
use shara2e7_core::edit::{Crop, MAX_PICTURE_FILE_BYTES, Picture, PictureError};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use std::{cell::Cell, io::Read};

fn read(path: &Path) -> Result<Picture> {
    let mut bytes = vec![];
    std::fs::File::open(path)?
        .take(MAX_PICTURE_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    Ok(Picture::read(&bytes)?)
}

/// What went wrong, in the words of the window.
fn sentence(error: &anyhow::Error, rtl: bool) -> &'static str {
    use PictureError::*;
    let (ar, en) = match error.downcast_ref::<PictureError>() {
        Some(Unsupported) => (
            "هذا الملف ليس صورة مدعومة. استخدم PNG أو JPEG أو GIF أو BMP أو WebP.",
            "This file is not a supported picture. Use PNG, JPEG, GIF, BMP or WebP.",
        ),
        Some(Damaged) => (
            "الصورة تالفة، ولا يمكن قراءتها.",
            "The picture is damaged and can't be read.",
        ),
        Some(TooLarge) => (
            "الصورة أكبر مما يمكن قراءته.",
            "The picture is too large to read.",
        ),
        Some(SlideFull) => (
            "لا تتسع هذه الشريحة لصورة أخرى. أضف الصورة إلى شريحة جديدة.",
            "This slide can't hold another picture. Add it to a new slide.",
        ),
        Some(DeckFull) => (
            "بلغ العرض حد 24 م.ب للصور. احذف صورة لإضافة أخرى.",
            "This presentation has reached its 24 MB limit for pictures. Delete one to add another.",
        ),
        None if error.is::<std::io::Error>() => (
            "تعذّرت قراءة الملف. تحقّق من المسار والأذونات.",
            "Could not read the file. Check the path and permissions.",
        ),
        None => return "",
    };
    if rtl { ar } else { en }
}

/// Whether the presentation can be edited now. Says so when it cannot yet.
fn ready(ui: &EditorWindow) -> bool {
    if ui.get_update_installing() || ui.get_presenting() {
        return false;
    }
    if ui.get_read_only() {
        ui.set_read_only_notice(true);
        return false;
    }
    ui.invoke_flush()
}

fn change(
    ui: &EditorWindow,
    state: &SharedState,
    edit: impl FnOnce(&mut State) -> Result<()>,
) -> bool {
    if !ready(ui) {
        return false;
    }
    let rtl = ui.get_ui_rtl();
    let mut why = "";
    let done = update(ui, state, true, |s| {
        edit(s).inspect_err(|error| {
            tracing::info!(%error, "picture edit refused");
            why = sentence(error, rtl);
        })
    });
    if !why.is_empty() {
        ui.set_error(why.into());
    }
    done
}

impl State {
    fn place(&mut self, picture: Picture) -> Result<()> {
        self.selected = Some(self.deck.insert_picture(self.index, picture)?);
        self.cell = (0, 0);
        Ok(())
    }

    /// The numbers of the crop fields are percentages of the whole picture.
    pub(super) fn crop_side(&mut self, side: Geometry, percent: f32) -> Result<()> {
        let el = self.element()?;
        let id = el.id;
        let ElementKind::Image { mut crop, .. } = el.kind else {
            bail!("select a picture")
        };
        let cut = match side {
            Geometry::CropLeft => &mut crop.left,
            Geometry::CropTop => &mut crop.top,
            Geometry::CropRight => &mut crop.right,
            Geometry::CropBottom => &mut crop.bottom,
            _ => bail!("not a side"),
        };
        *cut = percent / 100.;
        self.deck.set_picture_crop(self.index, id, crop)
    }

    pub(super) fn picture_action(&mut self, cmd: Command) -> Result<()> {
        let el = self.element()?;
        let id = el.id;
        match (cmd, &el.kind) {
            (Command::Forward | Command::Backward, _) => {
                self.deck.restack(self.index, id, cmd == Command::Forward)
            }
            (Command::LockRatio, ElementKind::Image { lock_ratio, .. }) => {
                let locked = !*lock_ratio;
                self.deck.set_picture_lock(self.index, id, locked)
            }
            (Command::ResetCrop, ElementKind::Image { .. }) => {
                self.deck.set_picture_crop(self.index, id, Crop::default())
            }
            _ => bail!("select a picture"),
        }
    }

    /// Select the next or the previous object of the slide. False past the
    /// last one, where the keyboard leaves the slide.
    fn step(&mut self, forward: bool) -> bool {
        if self.reading() {
            return false;
        }
        let elements = &self.current().elements;
        let at = elements.iter().position(|el| Some(el.id) == self.selected);
        let to = match (at, forward) {
            (None, true) => Some(0),
            (None, false) => elements.len().checked_sub(1),
            (Some(i), true) => Some(i + 1),
            (Some(i), false) => i.checked_sub(1),
        };
        self.selected = to.and_then(|i| elements.get(i)).map(|el| el.id);
        self.cell = (0, 0);
        self.selected.is_some()
    }
}

/// Put pictures from files on the slide. The ones that can be read go in,
/// and the message is about the first that cannot.
pub(super) fn insert_files(ui: &EditorWindow, state: &SharedState, files: &[PathBuf]) -> bool {
    let mut refused = SharedString::default();
    let mut placed = false;
    for file in files {
        if change(ui, state, |s| s.place(read(file)?)) {
            placed = true;
        } else if refused.is_empty() {
            refused = ui.get_error();
        }
    }
    if !refused.is_empty() {
        ui.set_error(refused);
    }
    if placed {
        ui.set_inspector_open(true);
    }
    placed
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState, clipboard: Box<dyn Clipboard>) {
    macro_rules! bind {
        ($cb:ident, |$s:ident $(,$arg:ident)*| $body:expr) => {{
            let shared = state.clone();
            let weak = ui.as_weak();
            ui.$cb(move |$($arg),*| {
                if let Some(ui) = weak.upgrade() {
                    change(&ui, &shared, |$s| $body);
                }
            });
        }};
    }
    bind!(on_crop_to, |s, x, y, w, h| {
        let id = s.element()?.id;
        s.deck.crop_picture(s.index, id, Box2::new(x, y, w, h))
    });
    bind!(on_crop_pan, |s, dx, dy| {
        let id = s.element()?.id;
        s.deck.pan_picture(s.index, id, dx, dy)
    });
    bind!(on_nudge, |s, dx, dy| {
        let id = s.element()?.id;
        s.deck.move_element(s.index, id, dx, dy)
    });
    bind!(on_describe, |s, text| {
        let id = s.element()?.id;
        s.deck.set_picture_alt(s.index, id, text.to_string())
    });

    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_select_next(move |forward| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        if ui.get_read_only() || ui.get_update_installing() || !ui.invoke_flush() {
            return false;
        }
        let mut s = shared.borrow_mut();
        let found = s.step(forward);
        s.sync(&ui);
        found
    });

    let shared = state.clone();
    // The key only tells the view when the picture is another one.
    ui.on_whole_picture(move |_key| {
        let s = shared.borrow();
        let Ok(ElementKind::Image { bytes, .. }) = s.element().map(|el| &el.kind) else {
            return Image::default();
        };
        let Ok(whole) = image::load_from_memory(bytes) else {
            return Image::default();
        };
        let whole = if whole.width().max(whole.height()) > 1600 {
            whole.thumbnail(1600, 1600)
        } else {
            whole
        }
        .into_rgba8();
        Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
            whole.as_raw(),
            whole.width(),
            whole.height(),
        ))
    });

    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_use_picture(move |path, replace| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        let path = PathBuf::from(path.as_str());
        if !replace {
            return insert_files(&ui, &shared, &[path]);
        }
        change(&ui, &shared, |s| {
            let id = s.element()?.id;
            s.deck.replace_picture(s.index, id, read(&path)?)
        })
    });

    let weak = ui.as_weak();
    let asking = Rc::new(Cell::new(false));
    let answered = asking.clone();
    ui.on_picture_chosen(move |path, replace, typed| {
        answered.set(false);
        let Some(ui) = weak.upgrade() else { return };
        if typed {
            ui.set_picking(if replace { 2 } else { 1 });
            ui.invoke_ask_path();
        } else if !path.is_empty() {
            ui.invoke_use_picture(path, replace);
        }
    });
    let weak = ui.as_weak();
    ui.on_pick_picture(move |replace| {
        let Some(ui) = weak.upgrade() else { return };
        // One dialog at a time.
        if asking.get() || !ready(&ui) {
            return;
        }
        asking.set(true);
        let (owner, rtl) = (picker::Owner::current(), ui.get_ui_rtl());
        let weak = ui.as_weak();
        let started = std::thread::Builder::new()
            .name("picture dialog".into())
            .spawn(move || {
                let choice = picker::pick_picture(owner, rtl);
                let _ = weak.upgrade_in_event_loop(move |ui| match choice {
                    Choice::File(path) => ui.invoke_picture_chosen(
                        path.to_string_lossy().as_ref().into(),
                        replace,
                        false,
                    ),
                    Choice::Cancelled => {
                        ui.invoke_picture_chosen(SharedString::default(), replace, false)
                    }
                    Choice::Unavailable => {
                        ui.invoke_picture_chosen(SharedString::default(), replace, true)
                    }
                });
            });
        if started.is_err() {
            ui.invoke_picture_chosen(SharedString::default(), replace, true);
        }
    });

    let shared = state.clone();
    let weak = ui.as_weak();
    let clipboard = RefCell::new(clipboard);
    ui.on_paste(move || {
        let Some(ui) = weak.upgrade() else { return };
        if !ready(&ui) {
            return;
        }
        let pasted = clipboard.borrow_mut().read();
        let rtl = ui.get_ui_rtl();
        match pasted {
            Ok(Pasted::Files(files)) => {
                insert_files(&ui, &shared, &files);
            }
            Ok(Pasted::Picture {
                width,
                height,
                rgba,
            }) => {
                if change(&ui, &shared, |s| {
                    s.place(Picture::from_rgba(width, height, rgba)?)
                }) {
                    ui.set_inspector_open(true);
                }
            }
            Ok(Pasted::Nothing) => ui.set_error(
                if rtl {
                    "لا توجد صورة في الحافظة."
                } else {
                    "There is no picture on the clipboard."
                }
                .into(),
            ),
            Err(error) => {
                tracing::warn!(%error, "could not read the clipboard");
                ui.set_error(
                    if rtl {
                        "تعذّرت قراءة الحافظة. حاول مرة أخرى."
                    } else {
                        "Could not read the clipboard. Try again."
                    }
                    .into(),
                );
            }
        }
    });

    // Files dragged from a file manager arrive one by one.
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.window().on_winit_window_event(move |_, event| {
        let Some(ui) = weak.upgrade() else {
            return EventResult::Propagate;
        };
        match event {
            WindowEvent::HoveredFile(_) => ui.set_dropping(!ui.get_read_only()),
            WindowEvent::HoveredFileCancelled => ui.set_dropping(false),
            WindowEvent::DroppedFile(path) => {
                ui.set_dropping(false);
                insert_files(&ui, &shared, std::slice::from_ref(path));
            }
            _ => {}
        }
        EventResult::Propagate
    });
}
