// SPDX-License-Identifier: MPL-2.0
//! Export the same page the canvas draws, including unsaved edits.
mod svg;
pub use svg::export_bytes as export_slide_svg_bytes;

use super::{EditorWindow, SharedState, State, print, reuse};
use crate::clipboard::Clipboard;
use anyhow::Result;
use image::{ExtendedColorType, codecs::jpeg::JpegEncoder};
use shara2e7_core::Slide;
use slint::ComponentHandle;
use std::{
    cell::RefCell,
    io::Write,
    path::{Path, PathBuf},
    rc::Rc,
};

fn filename(index: usize, title: &str, extension: &str) -> String {
    // A number also disambiguates equal titles, dot files and device names.
    let clean: String = title.chars().filter(|&c| !c.is_control() &&
        !matches!(c, '/'|'\\'|':'|'*'|'?'|'"'|'<'|'>'|'|'|'\u{061c}'|'\u{200e}'|'\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(50).collect();
    let clean = clean.trim_matches(|c: char| c.is_whitespace() || c == '.');
    let gap = if clean.is_empty() { "" } else { " - " };
    format!("{:03}{gap}{clean}.{extension}", index + 1)
}

fn edge(input: &str) -> Option<u32> {
    if input.len() > 32 {
        return None;
    }
    let value = u32::try_from(reuse::parse_number(input)?).ok()?;
    (1..=4096).contains(&value).then_some(value)
}

fn encode(slide: &Slide, edge: u32, format: &str, file: &mut std::fs::File) -> Result<()> {
    let pixels = shara2e7_render::render(slide, edge)?;
    let (w, h) = (pixels.width(), pixels.height());
    match format {
        "png" => file.write_all(&pixels.encode_png()?)?,
        "jpg" => {
            // Composite premultiplied pixels onto white paper for JPEG.
            let rgb: Vec<u8> = pixels
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|&[r, g, b, a]| [r, g, b].map(|v| v.saturating_add(255 - a)))
                .collect();
            JpegEncoder::new_with_quality(file, 94).encode(&rgb, w, h, ExtendedColorType::Rgb8)?;
        }
        "svg" => svg::save(slide, &pixels, file)?,
        _ => anyhow::bail!("unknown picture format"),
    }
    Ok(())
}

fn save(
    state: &State,
    indices: &[usize],
    directory: &Path,
    titles: bool,
    format: &str,
    edge: u32,
) -> Result<()> {
    // Check the whole batch before writing the first slide. Recheck atomically
    // at publication, in case another program creates a file in between.
    let mut paths = Vec::new();
    for &index in indices {
        let title = if titles {
            print::slide_title(state.page(index)?.slide()?.as_ref()).0
        } else {
            String::new()
        };
        let path = directory.join(filename(index, &title, format));
        if path.try_exists()? {
            return Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists).into());
        }
        paths.push(path);
    }
    for (&index, path) in indices.iter().zip(paths) {
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        let slide = state.page(index)?.slide()?;
        encode(&slide, edge, format, temp.as_file_mut())?;
        temp.persist_noclobber(path)?;
    }
    Ok(())
}

fn copy(state: &State, clipboard: &mut dyn Clipboard) -> Result<()> {
    let slide = state.page(state.index)?.slide()?;
    let pixels = shara2e7_render::render(&slide, 1920)?;
    let bytes: Vec<u8> = pixels
        .pixels()
        .iter()
        .flat_map(|p| {
            let c = p.demultiply();
            [c.red(), c.green(), c.blue(), c.alpha()]
        })
        .collect();
    clipboard.write_picture(arboard::ImageData {
        width: pixels.width() as usize,
        height: pixels.height() as usize,
        bytes: bytes.into(),
    })
}

pub(super) fn install(
    ui: &EditorWindow,
    state: &SharedState,
    clipboard: Rc<RefCell<Box<dyn Clipboard>>>,
    install: Option<PathBuf>,
) {
    let weak = ui.as_weak();
    let shared = state.clone();
    let default_dir = crate::update::default_documents_dir(install.as_deref());
    ui.on_prepare_pictures(move || {
        let Some(ui) = weak.upgrade() else { return };
        let state = shared.borrow();
        let chosen = if state.reading() {
            vec![state.index]
        } else {
            state.marked()
        };
        ui.set_picture_pages(
            chosen
                .iter()
                .map(|i| (i + 1).to_string())
                .collect::<Vec<_>>()
                .join(", ")
                .into(),
        );
        if ui.get_picture_folder().is_empty() {
            ui.set_picture_folder(default_dir.to_string_lossy().as_ref().into());
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_copy_picture(move || {
        let Some(ui) = weak.upgrade() else { return };
        let ar = ui.get_ui_rtl();
        match copy(&shared.borrow(), clipboard.borrow_mut().as_mut()) {
            Ok(()) => ui.set_told(
                if ar {
                    "نُسخت الشريحة كصورة"
                } else {
                    "Slide copied as a picture"
                }
                .into(),
            ),
            Err(error) => {
                tracing::warn!(%error, "copy slide picture");
                ui.set_error(
                    if ar {
                        "تعذّر نسخ الشريحة كصورة."
                    } else {
                        "Could not copy the slide as a picture."
                    }
                    .into(),
                );
            }
        }
    });
    let weak = ui.as_weak();
    let shared = state.clone();
    ui.on_save_pictures(move |scope, kind, size, titles| {
        let Some(ui) = weak.upgrade() else {
            return false;
        };
        let ar = ui.get_ui_rtl();
        let fail = |en: &str, arabic: &str| {
            ui.set_picture_error(if ar { arabic } else { en }.into());
            false
        };
        let state = shared.borrow();
        let indices = match scope {
            0 => vec![state.index],
            1 => match reuse::selection(ui.get_picture_pages().as_str(), state.count()) {
                Ok(chosen) if !chosen.is_empty() => chosen,
                _ => {
                    return fail(
                        "Enter slide numbers such as 1, 3-5.",
                        "أدخل أرقام الشرائح مثل ١، ٣-٥.",
                    );
                }
            },
            _ => (0..state.count()).collect(),
        };
        let Some(edge) = edge(size.as_str()) else {
            return fail("Enter 1 to 4096 pixels.", "أدخل عددًا من ١ إلى ٤٠٩٦ بكسل.");
        };
        let folder = PathBuf::from(ui.get_picture_folder().as_str().trim().trim_matches('"'));
        let protected = install
            .as_ref()
            .is_some_and(|dir| crate::update::is_inside_install_dir(&folder.join("001.png"), dir));
        if !folder.is_absolute() || !folder.is_dir() || protected {
            return fail(
                "Enter an existing folder outside the program folder.",
                "أدخل مسار مجلد موجود خارج مجلد البرنامج.",
            );
        }
        let format = match kind {
            1 => "jpg",
            2 => "svg",
            _ => "png",
        };
        if let Err(error) = save(&state, &indices, &folder, titles, format, edge) {
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|e| e.kind() == std::io::ErrorKind::AlreadyExists)
            {
                return fail(
                    "A filename is already taken. Choose another folder.",
                    "اسم الملف مستخدم بالفعل. اختر مجلدًا آخر.",
                );
            }
            tracing::warn!(%error, "save slide pictures");
            return fail(
                "Could not save all pictures. Check permissions and existing filenames.",
                "تعذّر حفظ كل الصور. تحقق من الأذونات وأسماء الملفات الموجودة.",
            );
        }
        let n = indices.len();
        ui.set_told(
            if ar {
                format!("عدد الصور المحفوظة: {n}")
            } else {
                format!("Pictures saved: {n}")
            }
            .into(),
        );
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn portable_titles_and_bounded_dimensions() {
        assert_eq!(
            filename(2, "../خطة\\:*?\"<>|\u{2066} الموسم\u{2069}. ", "png"),
            "003 - خطة الموسم.png"
        );
        assert_eq!(filename(0, "CON", "jpg"), "001 - CON.jpg");
        assert_eq!(filename(1, "...", "svg"), "002.svg");
        assert!(filename(3, &"🎉".repeat(300), "png").len() < 255);
        assert_eq!(edge("٤٠٩٦"), Some(4096));
        for input in ["0", "-1", "4097", "9999999999999", ""] {
            assert_eq!(edge(input), None);
        }
    }
}
