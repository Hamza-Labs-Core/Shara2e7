// SPDX-License-Identifier: MPL-2.0
//! Pictures in the editor window: from a file or a drop, and
//! the crop, replace and description controls of the selected one.
use super::*;
use crate::PictureAction;
use crate::picker::{self, Choice};
use shara2e7_core::edit::Recolor;
use shara2e7_core::edit::{Crop, MAX_PICTURE_FILE_BYTES, Picture, PictureError};
use slint::winit_030::{EventResult, WinitWindowAccessor, winit::event::WindowEvent};
use std::{cell::Cell, io::Read};

pub(super) enum Reduction {
    File {
        bytes: Vec<u8>,
        replace: bool,
        remaining: Vec<PathBuf>,
    },
    Fill {
        bytes: Vec<u8>,
        opacity: u8,
        tiled: bool,
    },
    Clipboard(usize, usize, Vec<u8>),
}

fn read(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    std::fs::File::open(path)?
        .take(MAX_PICTURE_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= MAX_PICTURE_FILE_BYTES,
        PictureError::TooLarge
    );
    Ok(bytes)
}

/// What went wrong, in the words of the window.
fn sentence(error: &anyhow::Error, rtl: bool) -> &'static str {
    use PictureError::*;
    let (ar, en) = match error.downcast_ref::<PictureError>() {
        Some(Unsupported) => (
            "هذا الملف ليس صورة مدعومة. استخدم PNG أو JPEG أو GIF أو BMP أو WebP أو TIFF أو SVG أو EMF أو WMF.",
            "This file is not a supported picture. Use PNG, JPEG, GIF, BMP, WebP, TIFF, SVG, EMF or WMF.",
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
pub(super) fn ready(ui: &EditorWindow) -> bool {
    if ui.get_update_installing() || ui.get_presenting() || ui.get_reducing() {
        return false;
    }
    if ui.get_read_only() {
        ui.set_read_only_notice(true);
        return false;
    }
    ui.invoke_flush()
}

pub(super) fn change(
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
        edit(s).map_err(|error| {
            tracing::info!(reason=?error.downcast_ref::<PictureError>(), "picture edit refused");
            why = sentence(&error, rtl);
            anyhow::anyhow!("picture edit refused")
        })
    });
    if !why.is_empty() {
        ui.set_error(why.into());
    }
    done
}

impl State {
    pub(super) fn place(&mut self, picture: Picture) -> Result<()> {
        let id = self.deck.insert_picture(self.index, picture)?;
        self.choose(vec![id]);
        Ok(())
    }

    /// The numbers of the crop fields are percentages of the whole picture.
    pub(super) fn crop_side(&mut self, side: Geometry, percent: f32) -> Result<()> {
        let el = self.element()?;
        let (id, flip) = (el.id, el.flip);
        let ElementKind::Image { crop, .. } = el.kind else {
            bail!("select a picture")
        };
        let mut crop = crop.seen(flip);
        let cut = match side {
            Geometry::CropLeft => &mut crop.left,
            Geometry::CropTop => &mut crop.top,
            Geometry::CropRight => &mut crop.right,
            Geometry::CropBottom => &mut crop.bottom,
            _ => bail!("not a side"),
        };
        *cut = percent / 100.;
        self.deck.set_picture_crop(self.index, id, crop.seen(flip))
    }

    pub(super) fn picture_action(&mut self, cmd: Command) -> Result<()> {
        let el = self.element()?;
        let id = el.id;
        match (cmd, &el.kind) {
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
}

/// Put pictures from files on the slide. The ones that can be read go in,
/// and the message is about the first that cannot.
pub(super) fn insert_files(ui: &EditorWindow, state: &SharedState, files: &[PathBuf]) -> bool {
    use_files(ui, state, files, false)
}

fn apply_fill(s: &mut State, bytes: &[u8], opacity: u8, tiled: bool) -> Result<()> {
    use shara2e7_core::edit::{Brush, Decoration};
    let picture = Picture::read(bytes)?;
    s.decorate(Decoration::Fill(Brush::Picture(
        picture.format,
        picture.bytes,
        opacity,
        tiled,
    )))
}

fn apply_file(s: &mut State, bytes: &[u8], replace: bool) -> Result<()> {
    let picture = Picture::read(bytes)?;
    if replace {
        let id = s.element()?.id;
        s.deck.replace_picture(s.index, id, picture)
    } else {
        s.place(picture)
    }
}

pub(super) fn paste_pixels(
    ui: &EditorWindow,
    state: &SharedState,
    w: usize,
    h: usize,
    rgba: Vec<u8>,
) {
    if !ready(ui) {
        return;
    }
    if Picture::large_bitmap(w, h) {
        state.borrow_mut().reduction = Some(Reduction::Clipboard(w, h, rgba));
        ui.set_reducing(true);
    } else if change(ui, state, |s| s.place(Picture::from_rgba(w, h, rgba)?)) {
        ui.set_inspector_open(true);
    }
}

fn use_files(ui: &EditorWindow, state: &SharedState, files: &[PathBuf], replace: bool) -> bool {
    if !ready(ui) {
        return false;
    }
    let mut refused = SharedString::default();
    let mut placed = false;
    for (index, file) in files.iter().enumerate() {
        let bytes = match read(file) {
            Ok(bytes) if Picture::needs_reduction(&bytes) => {
                state.borrow_mut().reduction = Some(Reduction::File {
                    bytes,
                    replace,
                    remaining: files[index + 1..].to_vec(),
                });
                ui.set_reducing(true);
                break;
            }
            result => result,
        };
        if change(ui, state, |s| apply_file(s, &bytes?, replace)) {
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

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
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
    bind!(on_adjust_picture, |s, action| {
        let el = s.element()?;
        let id = el.id;
        let ElementKind::Image {
            mut effects,
            ref bytes,
            format,
            ..
        } = el.kind
        else {
            bail!("select a picture")
        };
        tracing::debug!(?action, "picture adjustment");
        match action {
            PictureAction::Reset => return s.deck.reset_picture(s.index, id),
            PictureAction::Oval => effects.oval = !effects.oval,
            PictureAction::Grayscale => {
                effects.recolor = if effects.recolor == Recolor::Grayscale {
                    Recolor::Original
                } else {
                    Recolor::Grayscale
                }
            }
            PictureAction::Sepia => {
                effects.recolor = if matches!(effects.recolor, Recolor::Duotone(..)) {
                    Recolor::Original
                } else {
                    Recolor::Duotone([52, 31, 12], [255, 240, 196])
                }
            }
            PictureAction::Background => {
                effects.background = if effects.background.is_some() {
                    None
                } else {
                    let img = format.decode(bytes)?.into_rgba8();
                    let [r, g, b, _] = img.get_pixel(0, 0).0;
                    Some([r, g, b])
                }
            }
        }
        s.deck.set_picture_effects(s.index, id, effects)
    });
    bind!(on_crop_to, |s, x, y, w, h| {
        let id = s.element()?.id;
        s.deck.crop_picture(s.index, id, Box2::new(x, y, w, h))
    });
    bind!(on_crop_pan, |s, dx, dy| {
        let id = s.element()?.id;
        s.deck.pan_picture(s.index, id, dx, dy)
    });
    bind!(on_mirror_layout, |s| {
        tracing::debug!(slides = s.deck.slide_count(), "mirror layout");
        s.deck.mirror_layout()
    });
    bind!(on_group_level, |s, enter| {
        s.group_level(enter);
        Ok(())
    });
    bind!(on_nudge, |s, dx, dy| {
        let ids = s.chosen.clone();
        s.deck.move_elements(s.index, &ids, dx, dy)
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
        let Ok(el) = s.element() else {
            return Image::default();
        };
        let ElementKind::Image {
            bytes,
            format,
            effects,
            ..
        } = &el.kind
        else {
            return Image::default();
        };
        let Ok(whole) = format.decode(bytes) else {
            return Image::default();
        };
        let mut whole = if whole.width().max(whole.height()) > 1600 {
            whole.thumbnail(1600, 1600)
        } else {
            whole
        }
        .into_rgba8();
        for pixel in whole.pixels_mut() {
            effects.adjust(&mut pixel.0);
        }
        if el.flip.across {
            image::imageops::flip_horizontal_in_place(&mut whole);
        }
        if el.flip.down {
            image::imageops::flip_vertical_in_place(&mut whole);
        }
        Image::from_rgba8(slint::SharedPixelBuffer::clone_from_slice(
            whole.as_raw(),
            whole.width(),
            whole.height(),
        ))
    });

    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_fill_picture(move |path| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        change(&ui, &shared, |s| {
            let opacity = super::appearance::opacity(ui.get_fill_opacity().as_str())
                .context("invalid opacity")?;
            let bytes = read(Path::new(path.as_str()))?;
            let tiled = ui.get_fill_tiled();
            if Picture::needs_reduction(&bytes) {
                s.reduction = Some(Reduction::Fill {
                    bytes,
                    opacity,
                    tiled,
                });
                ui.set_reducing(true);
                return Ok(());
            }
            apply_fill(s, &bytes, opacity, tiled)
        })
    });
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_use_picture(move |path, replace| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        let path = PathBuf::from(path.as_str());
        use_files(&ui, &shared, &[path], replace)
    });

    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_reduce_answer(move |yes| {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_reducing(false);
        let Some(pending) = shared.borrow_mut().reduction.take() else {
            return;
        };
        tracing::debug!(yes, "picture reduction decision");
        match pending {
            Reduction::File {
                bytes,
                replace,
                remaining,
            } => {
                if yes && change(&ui, &shared, |s| apply_file(s, &bytes, replace)) {
                    ui.set_inspector_open(true);
                }
                if !remaining.is_empty() {
                    insert_files(&ui, &shared, &remaining);
                }
            }
            Reduction::Fill {
                bytes,
                opacity,
                tiled,
            } => {
                if yes {
                    change(&ui, &shared, |s| apply_fill(s, &bytes, opacity, tiled));
                }
            }
            Reduction::Clipboard(w, h, rgba) => {
                if yes && change(&ui, &shared, |s| s.place(Picture::from_rgba(w, h, rgba)?)) {
                    ui.set_inspector_open(true);
                }
            }
        }
    });

    let weak = ui.as_weak();
    let asking = Rc::new(Cell::new(false));
    let answered = asking.clone();
    ui.on_picture_chosen(move |path, replace, typed| {
        answered.set(false);
        let Some(ui) = weak.upgrade() else { return };
        let fill=ui.get_picking()==4;
        if fill {ui.set_picking(0);}
        if ui.get_modal() && (typed || !path.is_empty()) {
            // Nothing changes behind a question.
            ui.set_error(
                if ui.get_ui_rtl() {
                    "لم تُضف الصورة لأن سؤالًا كان مفتوحًا. أجب عنه ثم اخترها مرة أخرى."
                } else {
                    "The picture was not added because a question was open. Answer it, then choose the picture again."
                }
                .into(),
            );
            return;
        }
        if typed {
            ui.set_picking(if fill {4} else if replace { 2 } else { 1 });
            ui.invoke_ask_path();
        } else if !path.is_empty() {
            if fill {ui.invoke_fill_picture(path);}else{ui.invoke_use_picture(path, replace);}
        }
    });
    let weak = ui.as_weak();
    ui.on_pick_picture(move |replace| {
        let Some(ui) = weak.upgrade() else { return };
        // One dialog at a time.
        if asking.get() || !ready(&ui) {
            if ui.get_picking() == 4 {
                ui.set_picking(0);
            }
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

    // Files dragged from a file manager arrive one by one.
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.window().on_winit_window_event(move |_, event| {
        let Some(ui) = weak.upgrade() else {
            return EventResult::Propagate;
        };
        match event {
            WindowEvent::HoveredFile(_) => ui.set_dropping(!ui.get_read_only() && !ui.get_modal()),
            WindowEvent::HoveredFileCancelled => ui.set_dropping(false),
            WindowEvent::DroppedFile(path) => {
                ui.set_dropping(false);
                if !ui.get_modal() {
                    insert_files(&ui, &shared, std::slice::from_ref(path));
                }
            }
            WindowEvent::Focused(active) => ui.set_window_active(*active),
            _ => {}
        }
        EventResult::Propagate
    });
}
