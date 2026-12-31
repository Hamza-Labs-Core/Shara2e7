// SPDX-License-Identifier: MPL-2.0
//! Pictures in the editor window: from a file or a drop, and
//! the crop and replace controls of the selected one.
use super::*;

pub(super) struct Nudge {
    time: std::time::Instant,
    slide: usize,
    ids: Vec<u64>,
    revision: u64,
}
use crate::PictureAction;
use crate::picker::{self, Choice};
use shara2e7_core::edit::Recolor;
use shara2e7_core::edit::{Crop, MAX_PICTURE_FILE_BYTES, Mask, Picture, PictureError};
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
        background: i32,
    },
    Clipboard(usize, usize, Vec<u8>),
}

pub(super) fn read(path: &Path) -> Result<Vec<u8>> {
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

pub(super) const STILL: (&str, &str) = (
    "أُدرجت صورة GIF كصورة ثابتة ولن تتحرك لتعذّر حفظ كل إطاراتها بأمان.",
    "The GIF was inserted as a still picture and will not move. Its frames could not all be kept safely.",
);

fn reduced_to_still(bytes: &[u8], picture: &Picture) -> bool {
    bytes.starts_with(b"GIF") && picture.format != shara2e7_core::edit::ImageFormat::Gif
}

#[test]
fn excessive_gif_work_is_reported_as_a_still() -> Result<()> {
    // A 3000x4 logical screen, a two-colour palette and tiny 1x1 subframes.
    let mut bytes = b"GIF89a\xb8\x0b\x04\0\x80\0\0\0\0\0\xff\xff\xff".to_vec();
    for _ in 0..4097 {
        bytes.extend_from_slice(b"\x2c\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0");
    }
    bytes.push(0x3b);
    let picture = Picture::read(&bytes)?;
    assert!(reduced_to_still(&bytes, &picture));
    assert!(STILL.0.contains("ثابتة") && STILL.1.contains("still picture"));
    Ok(())
}

fn apply_fill(
    s: &mut State,
    bytes: &[u8],
    opacity: u8,
    tiled: bool,
    background: i32,
) -> Result<()> {
    use shara2e7_core::edit::{Brush, Decoration};
    let picture = Picture::read(bytes)?;
    let still = reduced_to_still(bytes, &picture);
    if background >= 0 {
        use shara2e7_core::edit::{Background, PictureMode};
        let mode = match background {
            1 => PictureMode::Tile,
            2 => PictureMode::cover(
                (picture.width, picture.height),
                (s.deck.width(), s.deck.height()),
            ),
            _ => PictureMode::Stretch,
        };
        tracing::info!(slide = s.index, ?mode, opacity, "picture background");
        s.deck.set_background(
            s.index,
            Background::Picture {
                format: picture.format,
                bytes: picture.bytes,
                opacity,
                mode,
            },
            false,
        )?;
        s.hint = Some(if still {
            STILL
        } else {
            ("تغيّرت صورة الخلفية", "Picture background changed")
        });
        return Ok(());
    }
    s.decorate(Decoration::Fill(Brush::Picture(
        picture.format,
        picture.bytes,
        opacity,
        tiled,
    )))?;
    if still {
        s.hint = Some(STILL);
    }
    Ok(())
}

fn apply_file(s: &mut State, bytes: &[u8], replace: bool) -> Result<()> {
    let picture = if replace {
        Picture::read(bytes)?
    } else {
        Picture::read_with_budget(bytes, s.deck.remaining_media_bytes())?
    };
    let still = reduced_to_still(bytes, &picture);
    if replace {
        let id = s.element()?.id;
        s.deck.replace_picture(s.index, id, picture)
    } else {
        s.place(picture)
    }?;
    if still {
        s.hint = Some(STILL);
    }
    Ok(())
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

#[test]
fn album_sorts_folders_and_respects_explicit_order() -> Result<()> {
    use shara2e7_core::edit::SlideAspect;
    let folder = tempfile::tempdir()?;
    let photo = Picture::from_rgba(2, 2, vec![255; 16])?;
    let a = folder.path().join("a.png");
    let b = folder.path().join("b.PNG");
    std::fs::write(&b, &photo.bytes)?;
    std::fs::write(&a, &photo.bytes)?;
    std::fs::write(folder.path().join("skip.txt"), "ignored")?;
    let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
    let list = format!("{}|{}", b.display(), a.display());
    for (input, first) in [
        (folder.path().to_string_lossy().into_owned(), "a"),
        (list, "b"),
    ] {
        assert_eq!(album(&mut deck, &input, 9, false)?, (1, false));
        let slide = &deck.slides()[1];
        assert_eq!(slide.elements.len(), 2);
        assert_eq!(
            slide
                .object_info(&[slide.elements[0].id])
                .unwrap()
                .description,
            first
        );
        assert!(deck.undo());
    }
    Ok(())
}

pub(super) fn album(
    deck: &mut DeckSession,
    input: &str,
    mode: i32,
    rtl: bool,
) -> Result<(usize, bool)> {
    let per = [1, 2, 4][(mode as usize - 8) % 3];
    let limit = (shara2e7_core::edit::MAX_EDIT_SLIDES - deck.slide_count()) * per;
    let mut files = Vec::new();
    let folder = Path::new(input.trim().trim_matches('"'));
    if folder.is_dir() {
        for entry in std::fs::read_dir(folder)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_file()
                && matches!(
                    path.extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                        .to_ascii_lowercase()
                        .as_str(),
                    "jpg" | "jpeg" | "png" | "bmp" | "gif" | "webp" | "tif" | "tiff"
                )
            {
                ensure!(files.len() < limit, "album too large");
                files.push(path);
            }
        }
        files.sort();
    } else {
        for path in input.split('|') {
            ensure!(files.len() < limit, "album too large");
            files.push(PathBuf::from(path.trim().trim_matches('"')));
        }
    }
    let mut still = false;
    let count = deck.append_album(
        files.into_iter().map(|path| {
            ensure!(path.is_file(), "expected a photo");
            let name = path
                .file_stem()
                .context("missing photo name")?
                .to_string_lossy()
                .into_owned();
            let bytes = read(&path)?;
            let picture = Picture::read(&bytes)?;
            still |= reduced_to_still(&bytes, &picture);
            Ok((picture, name))
        }),
        per,
        mode >= 11,
        rtl,
    )?;
    Ok((count, still))
}

#[cfg(any(
    test,
    feature = "test-settings",
    target_arch = "wasm32",
    not(any(windows, target_os = "linux", target_os = "macos"))
))]
fn capture() -> Result<Picture> {
    bail!("screen capture unavailable")
}

#[cfg(all(
    not(any(test, feature = "test-settings", target_arch = "wasm32")),
    any(windows, target_os = "linux", target_os = "macos")
))]
fn capture() -> Result<Picture> {
    use std::process::Command;
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("capture.png");
    #[cfg(windows)]
    let status = {
        use std::os::windows::process::CommandExt;
        Command::new("powershell.exe")
            .creation_flags(0x08000000)
            .env("SHARA_CAPTURE", &path)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                r#"
 $ErrorActionPreference='Stop'
 Add-Type -AssemblyName System.Windows.Forms,System.Drawing
 $bounds=[Windows.Forms.SystemInformation]::VirtualScreen
 $bitmap=[Drawing.Bitmap]::new($bounds.Width,$bounds.Height)
 $graphics=[Drawing.Graphics]::FromImage($bitmap)
 $graphics.CopyFromScreen($bounds.Location,[Drawing.Point]::Empty,$bounds.Size)
 $bitmap.Save($env:SHARA_CAPTURE,[Drawing.Imaging.ImageFormat]::Png)
 "#,
            ])
            .status()?
    };
    #[cfg(target_os = "macos")]
    let status = Command::new("/usr/sbin/screencapture")
        .args(["-i", "-t", "png"])
        .arg(&path)
        .status()?;
    #[cfg(target_os = "linux")]
    let status = {
        ensure!(
            std::env::var_os("DISPLAY").is_some() || std::env::var_os("WAYLAND_DISPLAY").is_some(),
            "no display"
        );
        Command::new("gnome-screenshot")
            .args(["-a", "-f"])
            .arg(&path)
            .status()
            .or_else(|_| {
                Command::new("spectacle")
                    .args(["-b", "-r", "-o"])
                    .arg(&path)
                    .status()
            })?
    };
    ensure!(status.success(), "capture cancelled");
    Ok(Picture::read(&read(&path)?)?)
}

pub(super) fn install(ui: &EditorWindow, state: &SharedState) {
    use slint::Model;
    let shared = state.clone();
    let weak = ui.as_weak();
    ui.on_insert_media(move |id| {
        let Some(ui) = weak.upgrade() else {
            return SharedString::default();
        };
        let rtl = ui.get_ui_rtl();
        let Some(item) = ui.get_palette().iter().find(|item| item.id == id) else {
            return SharedString::default();
        };
        let label = if rtl { item.ar } else { item.en };
        let alt = label.split_once(':').map_or(
            if rtl {
                "لقطة شاشة"
            } else {
                "Screenshot"
            },
            |(_, s)| s.trim(),
        );
        let picture = if id == 910 {
            capture()
        } else {
            Picture::icon((id - 900) as usize, rtl, [29, 78, 216])
        };
        let Ok(picture) = picture else {
            let message: SharedString = if rtl {
                "تعذّر التقاط الشاشة أو أُلغي الالتقاط. تحقّق من الأذونات أو الصق صورة."
            } else {
                "Screen capture unavailable or cancelled. Check permissions or paste a picture."
            }
            .into();
            ui.set_error(message.clone());
            return message;
        };
        let ok = change(&ui, &shared, |s| {
            let index = s.index;
            let id = s.deck.together(|deck| {
                let id = deck.insert_picture(index, picture)?;
                deck.set_picture_alt(index, id, alt.to_owned())?;
                Ok(id)
            })?;
            s.choose(vec![id]);
            Ok(())
        });
        if ok {
            if rtl {
                format!("تم إدراج {alt}")
            } else {
                format!("Inserted {alt}")
            }
            .into()
        } else {
            ui.get_error()
        }
    });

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
            PictureAction::Oval => {
                effects.mask = if effects.mask == Mask::Oval {
                    Mask::Rectangle
                } else {
                    Mask::Oval
                }
            }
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
    bind!(on_crop_to_shape, |s, shape| {
        let el = s.element()?;
        let id = el.id;
        let ElementKind::Image { mut effects, .. } = el.kind else {
            bail!("select a picture")
        };
        let at = usize::try_from(shape)?;
        effects.mask = *Mask::ALL.get(at).context("unknown crop shape")?;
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
    let shared = state.clone();
    ui.on_end_nudge(move || shared.borrow_mut().nudge = None);
    bind!(on_nudge, |s, dx, dy| {
        let previous = s
            .nudge
            .take()
            .filter(|last| {
                last.slide == s.index
                    && last.ids == s.chosen
                    && last.time.elapsed() < std::time::Duration::from_millis(750)
            })
            .map(|last| last.revision);
        s.deck
            .nudge_elements(s.index, &s.chosen, dx, dy, previous)?;
        s.nudge = Some(Nudge {
            time: std::time::Instant::now(),
            slide: s.index,
            ids: s.chosen.clone(),
            revision: s.deck.revision(),
        });
        Ok(())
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
            let background = ui.get_background_picture();
            if Picture::needs_reduction(&bytes) {
                s.reduction = Some(Reduction::Fill {
                    bytes,
                    opacity,
                    tiled,
                    background,
                });
                ui.set_reducing(true);
                return Ok(());
            }
            apply_fill(s, &bytes, opacity, tiled, background)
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
                background,
            } => {
                if yes {
                    change(&ui, &shared, |s| {
                        apply_fill(s, &bytes, opacity, tiled, background)
                    });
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
