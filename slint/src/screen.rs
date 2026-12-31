// SPDX-License-Identifier: MPL-2.0
//! A colour from anywhere on the screen, for the colour dialog. macOS and the
//! desktops of Linux have a tool for it, which asks nobody for the right to
//! see the screen: the app only gets the colour that was clicked. Windows has
//! none, so there the dialog follows the pointer and reads the pixel below it.
pub(crate) mod displays;

use crate::{EditorWindow, ScreenPoint, TextFormat};
use slint::{Color, ComponentHandle, Global};

/// What the tool of the system gives.
#[cfg_attr(windows, allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq)]
enum Picked {
    Colour(Color),
    Cancelled,
    /// There is no such tool, or it is not allowed.
    Refused,
}

/// What `ScreenPoint` has as its state.
#[cfg_attr(not(windows), allow(dead_code))]
mod state {
    pub const REFUSED: i32 = 0;
    pub const SEEN: i32 = 1;
    /// Another app is in front, and gets the keys.
    pub const LEFT: i32 = 2;
}

pub(crate) fn install(ui: &EditorWindow) {
    let format = TextFormat::get(ui);
    format.set_screen_follows(cfg!(windows));
    format.on_screen_point(system::point);
    let weak = ui.as_weak();
    format.on_screen_pick(move |request| {
        let weak = weak.clone();
        system::pick(move |picked| {
            // The window can be closed by now.
            let _ = weak.upgrade_in_event_loop(move |ui| {
                let format = TextFormat::get(&ui);
                format.set_screen_taken(matches!(picked, Picked::Colour(_)));
                if let Picked::Colour(colour) = picked {
                    format.set_screen_colour(colour);
                }
                format.set_screen_refused(picked == Picked::Refused);
                format.set_screen_answer(request);
                format.set_screen_answers(format.get_screen_answers().wrapping_add(1));
            });
        });
    });
}

#[cfg_attr(windows, allow(dead_code))]
fn colour(parts: [f64; 3]) -> Color {
    let [r, g, b] = parts.map(|part| (part.clamp(0., 1.) * 255.).round() as u8);
    Color::from_rgb_u8(r, g, b)
}

#[cfg(windows)]
mod system {
    use super::{Color, Picked, ScreenPoint, state};
    use std::{ffi::c_void, ptr::null_mut};

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(point: *mut Point) -> i32;
        fn GetDC(window: *mut c_void) -> *mut c_void;
        fn ReleaseDC(window: *mut c_void, dc: *mut c_void) -> i32;
        fn GetForegroundWindow() -> *mut c_void;
        fn GetWindowThreadProcessId(window: *mut c_void, process: *mut u32) -> u32;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn GetPixel(dc: *mut c_void, x: i32, y: i32) -> u32;
    }
    /// What `GetPixel` gives outside of the screen.
    const NONE: u32 = 0xffff_ffff;

    /// Reads this one pixel and keeps nothing else of the screen. The two calls
    /// count in the same pixels on every screen, as the window is aware of the
    /// scale of each, and to the left of the main one these are below 0. The
    /// pointer is never held.
    pub fn point() -> ScreenPoint {
        let mut process = 0;
        // SAFETY: the window can be null or gone, and then the call leaves
        // `process`, which outlives it, at 0.
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut process) };
        if process != std::process::id() {
            return ScreenPoint {
                state: state::LEFT,
                ..Default::default()
            };
        }
        let mut at = Point { x: 0, y: 0 };
        // SAFETY: `at` has the layout of POINT and outlives the call. The
        // drawing context is the one of the whole screen, is not used when it
        // is null, and is given back once.
        let pixel = unsafe {
            if GetCursorPos(&mut at) == 0 {
                NONE
            } else {
                let screen = GetDC(null_mut());
                if screen.is_null() {
                    NONE
                } else {
                    let pixel = GetPixel(screen, at.x, at.y);
                    ReleaseDC(null_mut(), screen);
                    pixel
                }
            }
        };
        if pixel == NONE {
            return ScreenPoint {
                state: state::REFUSED,
                ..Default::default()
            };
        }
        let [r, g, b, _] = pixel.to_le_bytes();
        ScreenPoint {
            state: state::SEEN,
            colour: Color::from_rgb_u8(r, g, b),
        }
    }

    pub fn pick(done: impl Fn(Picked) + Send + 'static) {
        done(Picked::Refused);
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::{Picked, ScreenPoint, colour};
    use block2::RcBlock;
    use objc2_app_kit::{NSColor, NSColorSampler, NSColorSpace};

    pub fn point() -> ScreenPoint {
        ScreenPoint::default()
    }

    /// The magnifying glass of macOS. It needs no right to record the screen.
    pub fn pick(done: impl Fn(Picked) + Send + 'static) {
        let handler = RcBlock::new(move |picked: *mut NSColor| {
            // SAFETY: AppKit gives a colour that lives during the call, or
            // null when the user cancels.
            let picked = unsafe { picked.as_ref() };
            done(match picked {
                None => Picked::Cancelled,
                Some(picked) => picked
                    .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
                    .map_or(Picked::Refused, |c| {
                        Picked::Colour(colour([
                            c.redComponent(),
                            c.greenComponent(),
                            c.blueComponent(),
                        ]))
                    }),
            });
        });
        // SAFETY: called on the main thread, where the window runs. AppKit
        // copies the block and keeps the sampler until it is done.
        unsafe { NSColorSampler::new().showSamplerWithSelectionHandler(&handler) };
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod system {
    use super::{Picked, ScreenPoint, colour};
    use std::{
        collections::HashMap,
        sync::atomic::{AtomicU32, Ordering},
    };
    use zbus::{
        blocking::{Connection, Proxy},
        zvariant::{OwnedObjectPath, OwnedValue, Value},
    };

    const PORTAL: &str = "org.freedesktop.portal.Desktop";

    pub fn point() -> ScreenPoint {
        ScreenPoint::default()
    }

    /// The desktop portal shows the tool of the desktop.
    pub fn pick(done: impl Fn(Picked) + Send + 'static) {
        std::thread::spawn(move || {
            done(ask().unwrap_or_else(|error| {
                tracing::warn!(%error, "no colour from the desktop portal");
                Picked::Refused
            }));
        });
    }

    fn ask() -> zbus::Result<Picked> {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let bus = Connection::session()?;
        let Some(own) = bus.unique_name() else {
            return Ok(Picked::Refused);
        };
        let own = own.trim_start_matches(':').replace('.', "_");
        let token = format!("shara2e7_{}", COUNT.fetch_add(1, Ordering::Relaxed));
        // Listen first, so that a quick answer is not missed.
        let path = format!("/org/freedesktop/portal/desktop/request/{own}/{token}");
        let request = Proxy::new(&bus, PORTAL, path, "org.freedesktop.portal.Request")?;
        let mut answers = request.receive_signal("Response")?;
        let screen = Proxy::new(
            &bus,
            PORTAL,
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Screenshot",
        )?;
        let options = HashMap::from([("handle_token", Value::from(token.as_str()))]);
        let _: OwnedObjectPath = screen.call("PickColor", &("", options))?;
        let Some(answer) = answers.next() else {
            return Ok(Picked::Refused);
        };
        let body = answer.body();
        let (code, results): (u32, HashMap<String, OwnedValue>) = body.deserialize()?;
        Ok(match (code, results.get("color")) {
            (0, Some(value)) => {
                let (r, g, b) = <(f64, f64, f64)>::try_from(&**value)?;
                Picked::Colour(colour([r, g, b]))
            }
            (1, _) => Picked::Cancelled,
            _ => Picked::Refused,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_a_colour() {
        assert_eq!(colour([0., 0.5, 1.]), Color::from_rgb_u8(0, 128, 255));
        assert_eq!(colour([-1., 2., f64::NAN]), Color::from_rgb_u8(0, 255, 0));
    }

    /// It answers on every system, also without a screen.
    #[test]
    fn the_point_below_the_pointer() {
        let seen = system::point();
        assert!((state::REFUSED..=state::LEFT).contains(&seen.state));
        assert!(cfg!(windows) || seen.state == state::REFUSED);
    }
}
