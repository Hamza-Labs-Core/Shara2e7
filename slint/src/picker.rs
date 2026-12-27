// SPDX-License-Identifier: MPL-2.0
//! The system's own dialog for choosing a picture file.
use std::path::PathBuf;

pub(crate) enum Choice {
    File(PathBuf),
    Cancelled,
    /// This system has no dialog to show; the user types the path instead.
    #[cfg_attr(windows, allow(dead_code))]
    Unavailable,
}

/// The window the dialog belongs to. Ask for it on the window's own thread.
#[derive(Clone, Copy)]
pub(crate) struct Owner(#[cfg_attr(not(windows), allow(dead_code))] isize);

impl Owner {
    pub fn current() -> Self {
        #[cfg(windows)]
        return Self(windows::active_window());
        #[cfg(not(windows))]
        Self(0)
    }
}

/// Ask for a picture, in Arabic or English. Returns when the dialog closes,
/// so call it from a thread of its own.
pub(crate) fn pick_picture(owner: Owner, arabic: bool) -> Choice {
    let title = if arabic {
        "اختيار صورة"
    } else {
        "Choose a picture"
    };
    #[cfg(windows)]
    return windows::pick(owner.0, title, arabic, false);
    #[cfg(target_os = "macos")]
    {
        let _ = (owner, arabic);
        // `title` is one of the two texts above, so it needs no quoting.
        let script = format!(
            "POSIX path of (choose file with prompt \"{title}\" of type {{\"public.image\", \"svg\", \"emf\", \"wmf\", \"webp\"}})"
        );
        ask("osascript", &["-e", &script]).unwrap_or(Choice::Unavailable)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = owner;
        let kinds = "*.png *.jpg *.jpeg *.gif *.bmp *.webp *.svg *.emf *.wmf *.tif *.tiff *.PNG *.JPG *.JPEG *.GIF *.BMP *.WEBP *.SVG *.EMF *.WMF *.TIF *.TIFF";
        let name = if arabic { "الصور" } else { "Pictures" };
        ask(
            "zenity",
            &[
                "--file-selection",
                &format!("--title={title}"),
                &format!("--file-filter={name} | {kinds}"),
            ],
        )
        .or_else(|| {
            ask(
                "kdialog",
                &[
                    "--title",
                    title,
                    "--getopenfilename",
                    ".",
                    &format!("{name} ({kinds})"),
                ],
            )
        })
        .unwrap_or(Choice::Unavailable)
    }
}

pub(crate) fn pick_media(owner: Owner, arabic: bool) -> Choice {
    let title = if arabic {
        "اختيار ملف من الجهاز"
    } else {
        "Choose a local file"
    };
    #[cfg(windows)]
    return windows::pick(owner.0, title, arabic, true);
    #[cfg(not(windows))]
    let _ = owner;
    #[cfg(target_os = "macos")]
    return ask(
        "osascript",
        &[
            "-e",
            &format!("POSIX path of (choose file with prompt \"{title}\")"),
        ],
    )
    .unwrap_or(Choice::Unavailable);
    #[cfg(not(any(windows, target_os = "macos")))]
    ask("zenity", &["--file-selection", &format!("--title={title}")])
        .or_else(|| ask("kdialog", &["--title", title, "--getopenfilename", "."]))
        .unwrap_or(Choice::Unavailable)
}

/// Run a dialog program that prints the chosen path. `None` when the system
/// does not have it.
#[cfg(not(windows))]
fn ask(program: &str, args: &[&str]) -> Option<Choice> {
    let out = std::process::Command::new(program)
        .args(args)
        .output()
        .ok()?;
    let path = answer(&out.stdout);
    Some(match path {
        Some(path) if out.status.success() => Choice::File(path),
        _ => Choice::Cancelled,
    })
}

/// The path a dialog program printed, without the line end after it.
#[cfg(not(windows))]
fn answer(out: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let out = out.strip_suffix(b"\n").unwrap_or(out);
    (!out.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(out)))
}

#[cfg(not(windows))]
#[test]
fn a_dialog_program_answers_with_one_path() {
    assert_eq!(
        answer("/tmp/صورة 1.png\n".as_bytes()),
        Some("/tmp/صورة 1.png".into())
    );
    assert_eq!(answer(b"\n"), None);
    assert_eq!(answer(b""), None);
    assert!(ask("shara2e7-no-such-program", &[]).is_none());
}

#[cfg(windows)]
mod windows {
    use super::Choice;
    use std::{
        ffi::{OsString, c_void},
        os::windows::ffi::OsStringExt,
        ptr::{null, null_mut},
    };

    /// `OPENFILENAMEW` of `commdlg.h`.
    #[repr(C)]
    #[allow(dead_code)]
    struct OpenFileName {
        size: u32,
        owner: *mut c_void,
        instance: *mut c_void,
        filter: *const u16,
        custom_filter: *mut u16,
        custom_filter_len: u32,
        filter_index: u32,
        file: *mut u16,
        file_len: u32,
        file_title: *mut u16,
        file_title_len: u32,
        initial_dir: *const u16,
        title: *const u16,
        flags: u32,
        file_offset: u16,
        file_extension: u16,
        default_extension: *const u16,
        custom_data: isize,
        hook: *const c_void,
        template_name: *const u16,
        reserved: *mut c_void,
        reserved_flags: u32,
        flags_ex: u32,
    }

    /// OFN_HIDEREADONLY | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST |
    /// OFN_FILEMUSTEXIST | OFN_EXPLORER.
    const FLAGS: u32 = 0x4 | 0x8 | 0x800 | 0x1000 | 0x8_0000;
    /// COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE.
    const APARTMENT: u32 = 0x2 | 0x4;

    #[link(name = "comdlg32")]
    unsafe extern "system" {
        fn GetOpenFileNameW(dialog: *mut OpenFileName) -> i32;
    }
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetActiveWindow() -> *mut c_void;
    }
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, model: u32) -> i32;
        fn CoUninitialize();
    }

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain([0]).collect()
    }

    pub fn active_window() -> isize {
        // SAFETY: takes nothing; the window of this thread, or null.
        unsafe { GetActiveWindow() as isize }
    }

    pub fn pick(owner: isize, title: &str, arabic: bool, media: bool) -> Choice {
        const KINDS: &str = "*.png;*.jpg;*.jpeg;*.gif;*.bmp;*.webp;*.svg;*.emf;*.wmf;*.tif;*.tiff";
        // Pairs of a name and its pattern, each ended by a NUL.
        let (pictures, all) = if arabic {
            ("الصور", "كل الملفات")
        } else {
            ("Pictures", "All files")
        };
        let filter = if media {
            wide(&format!(
                "{title}\0*.mp4;*.webm;*.gif;*.mp3;*.wav;*.ogg;*.m4a;*.flac;*.vtt;*.srt;*.png;*.jpg;*.jpeg\0{all}\0*.*\0"
            ))
        } else {
            wide(&format!("{pictures}\0{KINDS}\0{all}\0*.*\0"))
        };
        let title = wide(title);
        let mut file = vec![0u16; 32_768];
        let mut dialog = OpenFileName {
            size: size_of::<OpenFileName>() as u32,
            owner: owner as *mut c_void,
            instance: null_mut(),
            filter: filter.as_ptr(),
            custom_filter: null_mut(),
            custom_filter_len: 0,
            filter_index: 1,
            file: file.as_mut_ptr(),
            file_len: file.len() as u32,
            file_title: null_mut(),
            file_title_len: 0,
            initial_dir: null(),
            title: title.as_ptr(),
            flags: FLAGS,
            file_offset: 0,
            file_extension: 0,
            default_extension: null(),
            custom_data: 0,
            hook: null(),
            template_name: null(),
            reserved: null_mut(),
            reserved_flags: 0,
            flags_ex: 0,
        };
        // SAFETY: the shell parts of the dialog need COM on this thread; a
        // successful start is ended below. The structure has the layout and
        // the size of OPENFILENAMEW, and every string it points to ends in a
        // NUL and outlives the call. The path is written into `file`, within
        // `file_len`.
        let chosen = unsafe {
            let started = CoInitializeEx(null_mut(), APARTMENT) >= 0;
            let chosen = GetOpenFileNameW(&mut dialog) != 0;
            if started {
                CoUninitialize();
            }
            chosen
        };
        let end = file.iter().position(|&unit| unit == 0).unwrap_or(0);
        if !chosen || end == 0 {
            return Choice::Cancelled;
        }
        Choice::File(OsString::from_wide(&file[..end]).into())
    }

    /// The system reads the structure by its size.
    #[cfg(target_pointer_width = "64")]
    #[test]
    fn the_structure_has_the_size_the_system_expects() {
        assert_eq!(size_of::<OpenFileName>(), 152);
    }
}
