// SPDX-License-Identifier: MPL-2.0
#![cfg(not(target_arch = "wasm32"))]
//! The logs of the studio dialogs have counts, kinds, directions and yes or no.
//! Nothing that somebody has written is ever in them.
use shara2e7_core::{
    Box2,
    chart::{Chart, Kind},
    diagnostics::Event,
    diagram::{Family, Node, SmartArt},
    edit::{
        Background, Brush, DeckSession, Decoration, DesignEdit, Effect, ElementKind, Focus, Ink,
        Mask, Picture, PictureEffects, Radial, Rings, ShapeKind, SlideAspect, Transition,
    },
    write::{write_odp_bytes, write_pptx_bytes},
};
use std::{
    fmt::{Debug, Write},
    sync::{Arc, Mutex, MutexGuard},
};
use tracing::{
    Metadata, Subscriber,
    field::{Field, Visit},
    span,
};

#[cfg(not(feature = "bundled-fonts"))]
mod common;

/// The subscriber of a thread changes what all of them have cached.
static ONE: Mutex<()> = Mutex::new(());

fn alone() -> MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(|held| held.into_inner())
}

/// All that is logged, as lines of text.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<String>>);

struct Line<'a>(&'a mut String);
impl Visit for Line<'_> {
    fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
        write!(self.0, " {}={value:?}", field.name()).unwrap();
    }
}

impl Subscriber for Log {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, attributes: &span::Attributes<'_>) -> span::Id {
        let mut log = self.0.lock().unwrap();
        attributes.record(&mut Line(&mut log));
        log.push('\n');
        span::Id::from_u64(1)
    }
    fn record(&self, _: &span::Id, values: &span::Record<'_>) {
        let mut log = self.0.lock().unwrap();
        values.record(&mut Line(&mut log));
        log.push('\n');
    }
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut log = self.0.lock().unwrap();
        event.record(&mut Line(&mut log));
        log.push('\n');
    }
    fn enter(&self, _: &span::Id) {}
    fn exit(&self, _: &span::Id) {}
}

fn logged(work: impl FnOnce()) -> String {
    let log = Log::default();
    tracing::subscriber::with_default(log.clone(), || {
        tracing::callsite::rebuild_interest_cache();
        work();
    });
    tracing::callsite::rebuild_interest_cache();
    let text = log.0.lock().unwrap().clone();
    text
}

/// Words that are in the presentation and nowhere in the app.
const SECRETS: [&str; 9] = [
    "Zephyrine",
    "Quillfeather",
    "زمردة سرية",
    "Marrowstone",
    "Vantablume",
    "Oxbowline",
    "Thistlewick",
    "Umberglass",
    "Nettlecombe",
];

#[test]
fn the_logs_have_no_word_of_the_presentation() {
    let _alone = alone();
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
    let [
        person,
        unit,
        arabic,
        title,
        column,
        line,
        share,
        layout,
        note,
    ] = SECRETS;
    let log = logged(|| {
        let mut s = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        s.set_slide_notes(0, note.into()).unwrap();

        // SmartArt.
        let nodes = vec![Node::new(person, 0), Node::new(unit, 1)];
        let art = SmartArt::new(Family::Hierarchy, nodes, false).unwrap();
        let place = Box2::new(40., 40., 400., 240.);
        let id = s
            .add_element(0, place, ElementKind::SmartArt(art.clone()))
            .unwrap();
        let mut next = art;
        next.add(1, arabic).unwrap();
        next.set_family(Family::Cycle);
        s.set_smart_art(0, id, next).unwrap();

        // Transitions and animations.
        let push = Transition {
            kind: 9,
            direction: 5,
            ms: 1000,
        };
        s.set_transition(0, push, false).unwrap();
        let spin = Effect {
            target: id,
            kind: Effect::SPIN,
            phase: 1,
            ms: 500,
            ..Default::default()
        };
        s.set_effects(0, vec![spin]).unwrap();

        // Charts.
        let mut chart = Chart::starter(false);
        chart.title = title.into();
        chart.categories[0] = column.into();
        chart.series[0].name = line.into();
        chart.series[1].kind = Some(Kind::Line);
        chart.series[1].secondary = true;
        chart.second_axis = share.into();
        let id = s
            .add_element(0, place, ElementKind::Chart(chart.clone()))
            .unwrap();
        chart.labels = true;
        s.set_chart(0, id, chart.clone()).unwrap();

        // Gradients and pictures.
        let shape = ElementKind::Shape {
            shape: ShapeKind::Rect,
            fill: Some([200, 0, 0, 255]),
            stroke: None,
            paragraphs: vec![],
        };
        let id = s.add_element(0, place, shape).unwrap();
        let radial = Radial {
            focus: Focus::TopRight,
            rings: Rings::Circle,
        };
        let stops = vec![
            (0, Ink::Rgb([255; 4])),
            (100000, Ink::Rgb([10, 20, 30, 255])),
        ];
        s.decorate(0, id, Decoration::Fill(Brush::Radial(radial, stops)))
            .unwrap();
        let paper = Background::Radial {
            radial,
            stops: vec![(0, [255; 4]), (100000, [10, 20, 30, 255])],
        };
        s.set_background(0, paper.clone(), false).unwrap();
        let picture = Picture::from_rgba(2, 2, [9, 90, 200, 255].repeat(4)).unwrap();
        let id = s.insert_picture(0, picture).unwrap();
        let effects = PictureEffects {
            mask: Mask::Heart,
            ..Default::default()
        };
        s.set_picture_effects(0, id, effects).unwrap();

        // Masters.
        let path = s.designs().unwrap()[0].path.clone();
        s.edit_design(&path, DesignEdit::Rename(layout.into()))
            .unwrap();
        let mut sheet = s.design_sheet(&path).unwrap();
        sheet
            .add_element(0, place, ElementKind::Chart(chart))
            .unwrap();
        s.set_design_sheet(&path, &sheet).unwrap();
        s.edit_design(&path, DesignEdit::Background(paper.design().unwrap()))
            .unwrap();

        // The display of the audience, without its name.
        Event::AudienceMonitor {
            monitor_count: 3,
            selected_monitor_index: Some(2),
            fallback: false,
        }
        .record();
        write_pptx_bytes(&s).unwrap();
        write_odp_bytes(&s, None).unwrap();
    });

    for word in SECRETS {
        assert!(!log.contains(word), "{word} in\n{log}");
        for part in word.split(' ') {
            assert!(!log.contains(part), "{part} in\n{log}");
        }
    }
    // The place of a part in the file is as private as its name.
    for word in ["ppt/", "slideMaster", ".xml"] {
        assert!(!log.contains(word), "{word} in\n{log}");
    }
    let says = |all: &[&str]| {
        let found = log.lines().any(|line| all.iter().all(|w| line.contains(w)));
        assert!(found, "no {all:?} in\n{log}");
    };
    says(&["diagram_layout=\"cycle\"", "node_count=3"]);
    says(&["transition_kind=\"cover\"", "direction=5", "all=false"]);
    says(&["effect_preset=\"spin\"", "effects=1"]);
    says(&["chart_family=\"column\"", "secondary_axis_series=1"]);
    says(&["master_object_kind=\"chart\"", "change=\"add\""]);
    says(&["gradient_kind=\"radial\"", "stops=2", "background=false"]);
    says(&["gradient_kind=\"radial\"", "stops=2", "background=true"]);
    says(&["crop_mask=\"heart\""]);
    says(&["monitor_count=3", "fallback=false"]);
}
