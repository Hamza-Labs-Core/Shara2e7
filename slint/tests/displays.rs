// SPDX-License-Identifier: MPL-2.0
//! Which display shows the slides to the audience: what the list says, where
//! the slides go, and what is remembered of a choice.
use shara2e7_slint::{
    Display, KeptDisplay, Placement, audience_display, audience_names, keep_audience_display_in,
    place_audience, set_audience_display,
};

fn display(index: usize, x: i32, size: (u32, u32), scale: f64) -> Display {
    Display {
        index,
        position: (x, 0),
        size,
        scale,
        primary: index == 0,
    }
}

/// A laptop, a projector and a television.
fn three() -> [Display; 3] {
    [
        display(0, 0, (2880, 1800), 2.),
        display(1, 2880, (1920, 1080), 1.),
        display(2, -3840, (3840, 2160), 1.5),
    ]
}

fn kept(display: &Display) -> KeptDisplay {
    KeptDisplay {
        index: display.index,
        position: display.position,
        size: display.size,
    }
}

fn on(display: usize) -> Placement {
    Placement {
        display: Some(display),
        fallback: false,
    }
}

#[test]
fn the_list_has_the_number_and_size_of_every_display() {
    let all = three();
    assert_eq!(
        audience_names(&all, false),
        [
            "Automatic",
            "Display 1 (2880×1800) — Primary",
            "Display 2 (1920×1080)",
            "Display 3 (3840×2160)",
        ]
    );
    assert_eq!(
        audience_names(&all, true),
        [
            "تلقائي",
            "الشاشة 1 (\u{200e}2880×1800) — الرئيسية",
            "الشاشة 2 (\u{200e}1920×1080)",
            "الشاشة 3 (\u{200e}3840×2160)",
        ]
    );
    assert_eq!(audience_names(&[], false), ["Automatic"]);
    assert_eq!(all[0].logical(), (1440, 900));
    assert_eq!(all[2].logical(), (2560, 1440));
    // A system that says nothing of use about the scale.
    for scale in [0., -1., f64::NAN, f64::INFINITY] {
        assert_eq!(display(0, 0, (800, 600), scale).logical(), (800, 600));
    }
}

#[test]
fn without_a_choice_the_slides_go_beside_the_presenter() {
    let all = three();
    assert_eq!(place_audience(&all, Some(0), None), on(1));
    assert_eq!(place_audience(&all, Some(1), None), on(0));
    // One display, or none that is known: the slides stay in a window.
    assert_eq!(
        place_audience(&all[..1], Some(0), None),
        Placement::default()
    );
    assert_eq!(place_audience(&all, None, None), Placement::default());
    assert_eq!(place_audience(&[], None, None), Placement::default());
}

#[test]
fn a_chosen_display_is_used_and_a_missing_one_replaced() {
    let all = three();
    let television = kept(&all[2]);
    for host in [None, Some(0), Some(1), Some(2)] {
        assert_eq!(place_audience(&all, host, Some(&television)), on(2));
    }
    // The system counts them another way after a restart.
    let mut turned = [all[2], all[0], all[1]];
    for (index, display) in turned.iter_mut().enumerate() {
        display.index = index;
    }
    assert_eq!(place_audience(&turned, Some(1), Some(&television)), on(0));
    // It is gone, so the slides go where they would without a choice.
    let gone = place_audience(&all[..2], Some(0), Some(&television));
    let instead = Placement {
        display: Some(1),
        fallback: true,
    };
    assert_eq!(gone, instead);
    // One of the same size and number somewhere else can be another one, so the presenter
    // hears of it.
    let mut other = all;
    other[2].position = (4800, 0);
    let placed = place_audience(&other, Some(0), Some(&television));
    assert_eq!(placed, instead);
    let projector = kept(&all[1]);
    let mut swapped = [all[0], all[1]];
    swapped[1].position = (0, 1800);
    let placed = place_audience(&swapped, Some(0), Some(&projector));
    assert_eq!(placed, instead);
    let window = Placement {
        display: None,
        fallback: true,
    };
    assert_eq!(
        place_audience(&all[..1], Some(0), Some(&television)),
        window
    );
}

#[test]
fn the_choice_is_there_after_a_restart_and_has_no_name() {
    let folder = tempfile::tempdir().unwrap();
    let place = || Some(folder.path().join("settings"));
    let file = folder.path().join("settings").join("audience-display");
    let all = three();

    keep_audience_display_in(place());
    assert_eq!(audience_display(), None);
    set_audience_display(Some(&all[2]));
    assert_eq!(audience_display(), Some(kept(&all[2])));
    // As a new start of the app reads it.
    keep_audience_display_in(place());
    assert_eq!(audience_display(), Some(kept(&all[2])));
    // Numbers only: nothing says whose display it is.
    let text = std::fs::read_to_string(&file).unwrap();
    let number = |c: char| c.is_ascii_digit() || c == '-' || c.is_ascii_whitespace();
    assert!(text.chars().all(number), "{text}");

    set_audience_display(None);
    assert!(!file.exists());
    keep_audience_display_in(place());
    assert_eq!(audience_display(), None);
    // A damaged file is no choice.
    for text in ["", "2", "a b c d e", "0 0 0 1 1 1"] {
        std::fs::write(&file, text).unwrap();
        keep_audience_display_in(place());
        assert_eq!(audience_display(), None, "{text}");
    }
    // Without a folder it lasts as long as the app.
    keep_audience_display_in(None);
    set_audience_display(Some(&all[1]));
    assert_eq!(audience_display(), Some(kept(&all[1])));
    keep_audience_display_in(None);
    assert_eq!(audience_display(), None);
}
