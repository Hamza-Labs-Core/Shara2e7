// SPDX-License-Identifier: MPL-2.0
//! The `Slides` component of viewer.slint, which other apps embed: it works
//! in a window of a host, apart from the app's own.
mod host {
    #![allow(clippy::all, dead_code, unused_imports)]
    include!(concat!(env!("OUT_DIR"), "/embed.rs"));
}
use host::Host;
use i_slint_backend_testing::ElementHandle;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, SharedString};
use std::{cell::Cell, rc::Rc};

fn shown(ui: &Host, label: &str) -> Option<ElementHandle> {
    ElementHandle::find_by_accessible_label(ui, label).find(|e| e.size().width > 0.)
}

fn press(ui: &Host, text: impl Into<SharedString>) {
    let text = text.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

#[test]
fn a_host_can_embed_the_viewer() {
    i_slint_backend_testing::init_no_event_loop();
    let ui = Host::new().unwrap();
    ui.set_dark(false);
    ui.show().unwrap();
    let presents = Rc::new(Cell::new(0));
    let count = presents.clone();
    ui.on_present(move || count.set(count.get() + 1));

    for label in [
        "حول شرائح",
        "المظهر الداكن",
        "ملاءمة الشريحة للنافذة",
        "تصغير العرض",
        "تكبير العرض",
        "الشريحة السابقة (PageUp)",
    ] {
        assert!(shown(&ui, label).is_some(), "a button named {label:?}");
    }
    shown(&ui, "الشريحة التالية (PageDown)")
        .unwrap()
        .invoke_accessible_default_action();
    assert_eq!(ui.get_current(), 1);
    press(&ui, Key::End);
    assert_eq!(ui.get_current(), 2);
    press(&ui, Key::Home);
    assert_eq!(ui.get_current(), 0);
    press(&ui, Key::F5);
    assert_eq!(presents.get(), 1);

    let warning = "تعذّر عرض بعض المحتوى";
    assert!(shown(&ui, warning).is_none());
    ui.set_slide_truncated(true);
    assert!(shown(&ui, warning).is_some());

    // A host freezes it while it installs an update.
    ui.set_frozen(true);
    press(&ui, Key::RightArrow);
    press(&ui, Key::F5);
    assert_eq!((ui.get_current(), presents.get()), (0, 1));
}
