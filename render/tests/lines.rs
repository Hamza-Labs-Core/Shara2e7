// SPDX-License-Identifier: MPL-2.0
//! Dashes and line ends of PowerPoint files, as they come out in pixels.
#![cfg(all(feature = "bundled-fonts", not(target_arch = "wasm32")))]
#[allow(dead_code)]
mod line_samples;
use line_samples::{
    BLACK, adjusted, connector, deck, deck_of, ends, everything, outline, shape, table,
};
use rosoom_render::sk;
use shara2e7_core::{
    Box2, Color, Item, Path, PresetPathFill, Slide, TextRun, Transform, is_line_end,
};
use shara2e7_render::{Ink, Pen, Pixmap, Surface, draw_slide, render, thumbnail};
use std::sync::Arc;

const GLASS: &str =
    r#"<solidFill><srgbClr val="000000"><alpha val="50000"/></srgbClr></solidFill>"#;

fn slide(objects: &str) -> Arc<Slide> {
    first_slide(&deck(objects))
}

fn first_slide(file: &[u8]) -> Arc<Slide> {
    let deck = shara2e7_core::open(file).unwrap();
    let slide = deck.slide(0).unwrap();
    assert!(!slide.truncated);
    slide
}

/// A pixel of the picture for each one of the slide.
fn draw(objects: &str) -> Pixmap {
    render(&slide(objects), 1280).unwrap()
}

fn dark(picture: &Pixmap, x: i32, y: i32) -> bool {
    x >= 0
        && y >= 0
        && picture
            .pixel(x as u32, y as u32)
            .is_some_and(|p| p.green() < 128)
}

/// How long the dark and bright parts of a row are, from its first dark pixel
/// to its last.
fn runs(picture: &Pixmap, y: i32) -> Vec<i32> {
    let row: Vec<_> = (0..1280).map(|x| dark(picture, x, y)).collect();
    let first = row.iter().position(|on| *on).expect("a line");
    let last = row.iter().rposition(|on| *on).unwrap();
    row[first..=last]
        .chunk_by(|a, b| a == b)
        .map(|run| run.len() as i32)
        .collect()
}

/// Left, top, right and bottom of what is dark.
fn area(picture: &Pixmap) -> [i32; 4] {
    area_below(picture, 128)
}

fn area_below(picture: &Pixmap, most: u8) -> [i32; 4] {
    let mut area = [i32::MAX, i32::MAX, -1, -1];
    for y in 0..720 {
        for x in 0..1280 {
            let pixel = picture.pixel(x as u32, y as u32).unwrap();
            if pixel.green() < most {
                area = [
                    area[0].min(x),
                    area[1].min(y),
                    area[2].max(x + 1),
                    area[3].max(y + 1),
                ];
            }
        }
    }
    area
}

fn near(is: i32, wanted: f32, room: f32) -> bool {
    (is as f32 - wanted).abs() <= room
}

fn dashed(name: &str) -> String {
    format!(r#"{BLACK}<prstDash val="{name}"/>"#)
}

#[test]
fn dashes_have_the_lengths_of_the_standard() {
    // The dashes and gaps in widths of the line.
    let presets: [(&str, &[i32]); 10] = [
        ("dot", &[1, 3]),
        ("dash", &[4, 3]),
        ("lgDash", &[8, 3]),
        ("dashDot", &[4, 3, 1, 3]),
        ("lgDashDot", &[8, 3, 1, 3]),
        ("lgDashDotDot", &[8, 3, 1, 3, 1, 3]),
        ("sysDash", &[3, 1]),
        ("sysDot", &[1, 1]),
        ("sysDashDot", &[3, 1, 1, 1]),
        ("sysDashDotDot", &[3, 1, 1, 1, 1, 1]),
    ];
    let own = r#"<custDash><ds d="250000" sp="150000"/><ds d="100%" sp="200%"/></custDash>"#;
    let mut all: Vec<_> = presets
        .iter()
        .map(|(name, parts)| {
            let parts: Vec<_> = parts.iter().map(|part| *part as f32 * 4.).collect();
            (dashed(name), parts)
        })
        .collect();
    all.push((format!("{BLACK}{own}"), vec![10., 6., 4., 8.]));
    for (inside, parts) in all {
        let line = outline("", 4., &inside);
        // A connector, and the upper side of a rectangle.
        for objects in [
            connector("line", "", [100., 100., 600., 0.], &line),
            shape("rect", [100., 100., 600., 300.], &line),
        ] {
            let picture = draw(&objects);
            let runs = runs(&picture, 100);
            assert!(runs.len() > 20, "{inside}: {runs:?}");
            for (i, run) in runs[..runs.len() - 3].iter().enumerate().skip(1) {
                let wanted = parts[i % parts.len()];
                assert!(near(*run, wanted, 1.), "{inside} {i}: {runs:?}");
            }
        }
    }
}

#[test]
fn a_whole_line_stays_whole_and_a_cap_is_part_of_its_dash() {
    let line = |attributes: &str, inside: &str| {
        let line = outline(attributes, 8., &format!("{BLACK}{inside}"));
        draw(&connector("line", "", [100., 100., 600., 0.], &line))
    };
    for inside in [
        "",
        r#"<prstDash val="solid"/>"#,
        "<custDash/>",
        r#"<custDash><ds d="300000" sp="0"/></custDash>"#,
    ] {
        assert_eq!(runs(&line("", inside), 100), [600], "{inside}");
    }
    // Round dots stay dots, with gaps as wide as they are.
    for cap in ["rnd", "sq"] {
        let picture = line(&format!(r#"cap="{cap}""#), r#"<prstDash val="sysDot"/>"#);
        let runs = runs(&picture, 100);
        assert!(runs.len() > 70, "{cap}: {runs:?}");
        assert!(
            runs[1..runs.len() - 1].iter().all(|run| near(*run, 8., 1.)),
            "{cap}: {runs:?}"
        );
    }
}

/// The dashes of a hairline are those of a line of one point, or nobody could
/// see them.
#[test]
fn a_thin_line_is_seen_in_dashes() {
    let line = outline("", 0.5, &dashed("lgDash"));
    let slide = slide(&connector("line", "", [100., 100.5, 600., 0.], &line));
    let picture = render(&slide, 2560).unwrap();
    let on: Vec<_> = (0..1200)
        .map(|x| (199..203).any(|y| picture.pixel(200 + x, y).unwrap().green() < 230))
        .collect();
    let runs: Vec<_> = on.chunk_by(|a, b| a == b).map(<[bool]>::len).collect();
    // Eight and three points at twice the size.
    assert!((36..=46).contains(&(runs.len() / 2)), "{runs:?}");
}

/// What an end looks like: its name, how wide it is behind its tip, and
/// whether it is around the end of the line.
const KINDS: [(&str, bool); 5] = [
    ("triangle", false),
    ("stealth", false),
    ("arrow", false),
    ("diamond", true),
    ("oval", true),
];

#[test]
fn ends_have_their_size_and_nothing_sticks_out_at_the_tip() {
    for (kind, around) in KINDS {
        let more = if kind == "arrow" { 0.5 } else { 0. };
        for width in [1., 4., 12.] {
            // Those of a thin line are as large as those of two points.
            let base = f32::max(width, 8. / 3.);
            for (w, wide) in [("sm", 2.), ("med", 3.), ("lg", 5.)] {
                for (len, long) in [("sm", 2.), ("med", 3.), ("lg", 5.)] {
                    let (wide, long) = ((wide + more) * base, (long + more) * base);
                    for cap in ["flat", "rnd", "sq"] {
                        let what = format!("{kind} {width} {w} {len} {cap}");
                        let line = outline(
                            &format!(r#"cap="{cap}""#),
                            width,
                            &format!(r#"{BLACK}<tailEnd type="{kind}" w="{w}" len="{len}"/>"#),
                        );
                        let picture = draw(&connector("line", "", [200., 200., 300., 0.], &line));
                        let [_, top, right, bottom] = area(&picture);
                        let high = (bottom - top) as f32;
                        // Its corners fade out, the more the sharper they are.
                        let least = wide - 3. - 1.5 * wide / long;
                        assert!(high >= least && high <= wide + 1., "{what}: {high}");
                        let past = if around { long / 2. } else { 0. };
                        // A sharp tip fades out before its end.
                        let sharp = long / wide;
                        assert!(
                            right as f32 <= 500. + past + 1.
                                && right as f32 >= 500. + past - sharp - 1.5,
                            "{what}: {right}"
                        );
                        if around {
                            continue;
                        }
                        // Close to the tip it is as narrow as the arrow.
                        for back in 1..=(long / 4.) as i32 {
                            let x = 500 - back;
                            let high = (150..250).filter(|y| dark(&picture, x, *y)).count();
                            let most = wide * back as f32 / long + 1.5;
                            assert!(high as f32 <= most, "{what} {back}: {high} {most}");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn each_end_is_where_the_file_has_it() {
    let line = |inside: &str| outline("", 4., &format!("{BLACK}{inside}"));
    let at = [200., 200., 300., 0.];
    let high = |picture: &Pixmap, x: i32| (100..300).filter(|y| dark(picture, x, *y)).count();
    // The start of the line, and its end. A mirrored line starts at the right.
    let head = line(r#"<headEnd type="triangle"/>"#);
    let tail = line(r#"<headEnd type="none"/><tailEnd type="triangle"/>"#);
    let back = r#"flipH="1""#;
    for (turn, line, left) in [
        ("", &head, true),
        ("", &tail, false),
        (back, &head, false),
        (back, &tail, true),
    ] {
        let picture = draw(&connector("line", turn, at, line));
        let sides = (high(&picture, 211), high(&picture, 488));
        let plain = |high: usize| high <= 5;
        assert_eq!((plain(sides.0), plain(sides.1)), (!left, left), "{sides:?}");
    }
    // A quarter turn around the middle, and a line that falls.
    let picture = draw(&connector("line", r#"rot="5400000""#, at, &tail));
    let [left, top, right, bottom] = area(&picture);
    assert!(near(left, 344., 1.5) && near(right, 356., 1.5));
    assert!(near(top, 50., 1.) && near(bottom, 350., 2.));
    assert!(!dark(&picture, 345, 60) && dark(&picture, 346, 339));
    let picture = draw(&connector("line", "", [200., 200., 300., 300.], &tail));
    let [.., right, bottom] = area(&picture);
    assert!(near(right, 500., 2.) && near(bottom, 500., 2.));
}

/// Where a line is seen through, it is as dark in its ends as elsewhere.
#[test]
fn nothing_is_drawn_twice() {
    for (kind, _) in KINDS {
        let line = outline("", 12., &format!("{GLASS}{}", ends(kind, "med")));
        let picture = draw(&connector("line", "", [200., 200., 400., 0.], &line));
        let darkest = picture.pixels().iter().map(|p| p.green()).min().unwrap();
        let twice = picture.pixels().iter().filter(|p| p.green() < 110).count();
        assert!(twice == 0, "{kind}: {darkest}, {twice} pixels");
        assert!(darkest < 135, "{kind}: {darkest}");
        // And there is no bright seam between them.
        for x in 206..594 {
            let on = picture.pixel(x, 200).unwrap().green();
            assert!(on < 135, "{kind} {x}: {on}");
        }
    }
    // Ends that lie on each other, and on a line that turns between them.
    for (kind, _) in KINDS {
        for length in [3., 10., 30., 60.] {
            let line = outline("", 12., &format!("{GLASS}{}", ends(kind, "med")));
            let at = [200., 200., length, length];
            for form in ["line", "bentConnector3", "curvedConnector3"] {
                let picture = draw(&connector(form, "", at, &line));
                let twice = picture.pixels().iter().filter(|p| p.green() < 110).count();
                assert_eq!(twice, 0, "{kind} {form} {length}");
            }
        }
    }
}

/// In a curve that is tighter than the line is thick, the inside of the line
/// goes around the other way. It must not take anything off the end there.
#[test]
fn a_thick_line_in_a_tight_curve_has_no_holes() {
    for (kind, _) in KINDS {
        for width in [12., 40., 80.] {
            for (w, h) in [(6., 6.), (10., 40.), (40., 10.), (60., 60.)] {
                for form in ["curvedConnector2", "curvedConnector3", "curvedConnector4"] {
                    let picture = |paint: &str| {
                        let inside = format!("{paint}{}", ends(kind, "med"));
                        let line = outline("", width, &inside);
                        draw(&connector(form, "", [600., 340., w, h], &line))
                    };
                    let (whole, glass) = (picture(BLACK), picture(GLASS));
                    let pixels = whole.pixels().iter().zip(glass.pixels());
                    // Half black is 127, and at an edge it can be brighter.
                    let holes = pixels.filter(|(a, b)| a.green() < 5 && b.green() > 200);
                    let what = format!("{kind} {form} {width} {w} {h}");
                    assert_eq!(holes.count(), 0, "{what}");
                    let twice = glass.pixels().iter().filter(|p| p.green() < 110);
                    assert_eq!(twice.count(), 0, "{what}");
                }
            }
        }
    }
}

/// The last piece of this line is shorter than its arrow, and the line goes on
/// up to the corner.
#[test]
fn an_arrow_right_after_a_corner_leaves_no_gap() {
    let guide = r#"<gd name="adj1" fmla="val 97000"/>"#;
    for (paint, most) in [(BLACK, 40), (GLASS, 135)] {
        for cap in ["flat", "rnd", "sq"] {
            for kind in ["triangle", "stealth", "arrow"] {
                let line = outline(
                    &format!(r#"cap="{cap}""#),
                    12.,
                    &format!(r#"{paint}<tailEnd type="{kind}"/>"#),
                );
                let at = [200., 200., 400., 200.];
                let picture = draw(&adjusted("bentConnector3", guide, at, &line));
                // Down the middle of the long piece to the corner at 588, 400.
                for y in 200..399 {
                    let on = picture.pixel(588, y).unwrap().green();
                    assert!(on < most, "{kind} {cap} {y}: {on}");
                }
                // The arrow points to the right.
                let right = area_below(&picture, 160)[2];
                assert!(near(right, 600., 2.5), "{kind} {cap}: {right}");
            }
        }
    }
}

/// Square caps of custom dashes come on top of them, unlike round ones and
/// those of the preset dashes.
#[test]
fn custom_dashes_with_square_caps_are_longer() {
    let own = r#"<custDash><ds d="200000" sp="300000"/></custDash>"#;
    for (cap, dash, gap) in [("flat", 16., 24.), ("rnd", 16., 24.), ("sq", 24., 16.)] {
        let attributes = format!(r#"cap="{cap}""#);
        let line = outline(&attributes, 8., &format!("{BLACK}{own}"));
        let picture = draw(&connector("line", "", [100., 100., 600., 0.], &line));
        let runs = runs(&picture, 100);
        assert!(runs.len() > 25, "{cap}: {runs:?}");
        for (i, run) in runs[..runs.len() - 1].iter().enumerate().skip(1) {
            let wanted = if i % 2 == 0 { dash } else { gap };
            assert!(near(*run, wanted, 1.), "{cap} {i}: {runs:?}");
        }
    }
}

#[test]
fn borders_of_a_table_have_dashes_and_no_ends() {
    let inside = format!("{}{}", dashed("dash"), ends("triangle", "lg"));
    let border = |name: &str| {
        let line = outline("", 4., &inside);
        line.replace("<ln ", &format!("<{name} "))
            .replace("</ln>", &format!("</{name}>"))
    };
    let picture = draw(&table([100., 100., 600., 300.], &border("lnT")));
    let runs = runs(&picture, 100);
    assert!(runs.len() > 40, "{runs:?}");
    for (i, run) in runs[..runs.len() - 1].iter().enumerate().skip(1) {
        let wanted = if i % 2 == 0 { 16. } else { 12. };
        assert!(near(*run, wanted, 1.), "{i}: {runs:?}");
    }
    let [left, top, right, bottom] = area(&picture);
    assert_eq!((left, top, bottom), (100, 98, 102));
    assert!(right <= 700);
    // Down the side as well.
    let picture = draw(&table([100., 100., 600., 300.], &border("lnL")));
    let on = (100..400).filter(|y| dark(&picture, 100, *y)).count() as i32;
    assert!(near(on, 300. * 4. / 7., 8.), "{on}");
}

/// Corners and curves are where the values of the file put them, and a file
/// with values that make no sense still has a line.
#[test]
fn connectors_use_the_values_of_the_file() {
    let line = outline("", 4., &format!(r#"{BLACK}<tailEnd type="triangle"/>"#));
    let at = [200., 200., 400., 200.];
    let guides = |values: &[i32]| -> String {
        let guide = |(i, v): (usize, &i32)| format!(r#"<gd name="adj{}" fmla="val {v}"/>"#, i + 1);
        values.iter().enumerate().map(guide).collect()
    };
    let through = |form: &str, values: &[i32], on: &[(i32, i32)], off: &[(i32, i32)]| {
        let picture = draw(&adjusted(form, &guides(values), at, &line));
        for (x, y) in on {
            assert!(dark(&picture, *x, *y), "{form} {values:?} {x} {y}");
        }
        for (x, y) in off {
            assert!(!dark(&picture, *x, *y), "{form} {values:?} {x} {y}");
        }
        let [_, _, right, bottom] = area(&picture);
        (right, bottom)
    };
    let end = through(
        "bentConnector3",
        &[25_000],
        &[(250, 200), (300, 300), (500, 400)],
        &[(400, 300), (350, 200)],
    );
    assert!(near(end.0, 600., 2.) && near(end.1, 406., 1.5), "{end:?}");
    // One value is left of the line.
    through(
        "bentConnector3",
        &[-25_000],
        &[(150, 200), (100, 300), (150, 400), (500, 400)],
        &[(400, 300), (300, 200)],
    );
    let end = through(
        "bentConnector5",
        &[25_000, 75_000, 80_000],
        &[(250, 200), (300, 280), (400, 350), (520, 375), (560, 400)],
        &[(400, 200), (400, 300), (400, 400), (600, 300)],
    );
    assert!(near(end.0, 600., 2.) && near(end.1, 406., 1.5), "{end:?}");
    // It goes through the middle of each side, and arrives from above.
    let end = through(
        "curvedConnector4",
        &[50_000, 50_000],
        &[(400, 250), (500, 300)],
        &[(300, 300), (500, 250), (400, 350)],
    );
    assert!(near(end.0, 606., 2.) && near(end.1, 400., 2.), "{end:?}");
    // And this one from the left.
    let end = through(
        "curvedConnector5",
        &[25_000, 50_000, 75_000],
        &[(300, 250), (400, 300), (500, 350)],
        &[(400, 200), (400, 400), (300, 350)],
    );
    assert!(near(end.0, 600., 2.) && near(end.1, 406., 1.5), "{end:?}");

    let usual = draw(&connector("bentConnector3", "", at, &line));
    for guide in [
        "<gd/>",
        r#"<gd name="adj1"/>"#,
        r#"<gd name="adj1" fmla="val"/>"#,
        r#"<gd name="adj1" fmla="val many"/>"#,
        r#"<gd name="other" fmla="val 10000"/>"#,
        r#"<gd name="adj1" fmla="*/ w 1 3"/>"#,
    ] {
        let picture = draw(&adjusted("bentConnector3", guide, at, &line));
        assert!(picture.data() == usual.data(), "{guide}");
    }
    // Too far away for a corner.
    let straight = draw(&connector("line", "", at, &line));
    for value in ["99999999999", "-99999999999", "inf", "NaN"] {
        for form in ["bentConnector3", "curvedConnector5"] {
            let guide = format!(r#"<gd name="adj1" fmla="val {value}"/>"#);
            let picture = draw(&adjusted(form, &guide, at, &line));
            assert!(picture.data() == straight.data(), "{form} {value}");
        }
    }
}

#[test]
fn bent_and_curved_connectors_follow_their_way() {
    let line = outline(
        "",
        4.,
        &format!(r#"{BLACK}<headEnd type="oval"/><tailEnd type="triangle"/>"#),
    );
    let at = [200., 200., 400., 200.];
    let straight = [(300, 250), (500, 350)];
    let bent = [(300, 200), (400, 230), (400, 370), (500, 400)];
    let picture = draw(&connector("bentConnector3", "", at, &line));
    assert!(bent.iter().all(|(x, y)| dark(&picture, *x, *y)));
    assert!(straight.iter().all(|(x, y)| !dark(&picture, *x, *y)));
    // It comes in from the left, so its arrow points to the right.
    let [_, _, right, bottom] = area(&picture);
    assert!(near(right, 600., 2.) && near(bottom, 406., 1.5));
    let picture = draw(&connector("bentConnector3", r#"flipV="1""#, at, &line));
    assert!(
        bent.iter()
            .all(|(x, y)| dark(&picture, *x, 600 - *y) && !dark(&picture, *x + 50, *y + 60))
    );

    // Both curves leave flat and pass through the middle.
    let picture = draw(&connector("curvedConnector3", "", at, &line));
    assert!(dark(&picture, 400, 300) && dark(&picture, 230, 201) && dark(&picture, 570, 398));
    assert!(straight.iter().all(|(x, y)| !dark(&picture, *x, *y)));
    // This one arrives from above.
    let picture = draw(&connector("curvedConnector2", "", at, &line));
    let [_, _, right, bottom] = area(&picture);
    assert!(near(bottom, 400., 2.) && near(right, 606., 2.));

    // A flat one is still a line.
    let picture = draw(&connector(
        "bentConnector3",
        "",
        [200., 200., 400., 0.],
        &line,
    ));
    assert!(near(area(&picture)[2], 600., 2.) && dark(&picture, 400, 200));
}

#[test]
fn only_open_shapes_have_ends() {
    let inside = format!("{BLACK}{}", ends("triangle", "lg"));
    let with = outline("", 4., &inside);
    let without = outline("", 4., BLACK);
    let at = [200., 200., 300., 200.];
    for form in ["rect", "ellipse", "roundRect", "rightArrow"] {
        let (a, b) = (
            draw(&shape(form, at, &with)),
            draw(&shape(form, at, &without)),
        );
        assert!(a.data() == b.data(), "{form}");
    }
    for form in ["arc", "leftBracket", "lineInv"] {
        let (a, b) = (
            draw(&shape(form, at, &with)),
            draw(&shape(form, at, &without)),
        );
        let ink = |p: &Pixmap| p.pixels().iter().filter(|p| p.green() < 128).count();
        assert!(ink(&a) > ink(&b) + 150, "{form}");
    }
}

#[test]
fn a_short_line_is_only_its_ends() {
    for length in [0., 0.5, 3., 10.] {
        let inside = format!("{}{}", dashed("dash"), ends("triangle", "lg"));
        let line = outline(r#"cap="rnd""#, 8., &inside);
        let picture = draw(&connector("line", "", [200., 200., length, 0.], &line));
        let [left, _, right, _] = area(&picture);
        // Each goes back past the other one, and none past its own tip.
        assert!(
            length == 0. || left >= 199 - 40 && right <= 201 + 50,
            "{length}: {left} {right}"
        );
    }
}

/// Paper, in pixels: what a PDF viewer makes of the same slide.
struct Sheet {
    picture: Pixmap,
    now: Vec<Transform>,
}

impl Sheet {
    fn paint(ink: &Ink) -> sk::Paint<'static> {
        let Ink::Solid([r, g, b, a]) = ink else {
            panic!("a gradient")
        };
        let mut paint = sk::Paint::default();
        paint.set_color_rgba8(*r, *g, *b, *a);
        paint
    }

    fn transform(&self) -> Transform {
        *self.now.last().unwrap()
    }
}

impl Surface for Sheet {
    fn push_transform(&mut self, transform: Transform) {
        self.now.push(self.transform().pre_concat(transform));
    }
    fn push_clip(&mut self, _: &Path, _: bool) {
        self.now.push(self.transform());
    }
    fn push_opacity(&mut self, _: f32) {
        self.now.push(self.transform());
    }
    fn pop(&mut self) {
        self.now.pop();
    }
    fn fill(&mut self, path: &Path, ink: &Ink, even_odd: bool) {
        let rule = if even_odd {
            sk::FillRule::EvenOdd
        } else {
            sk::FillRule::Winding
        };
        let at = self.transform();
        self.picture
            .fill_path(path, &Self::paint(ink), rule, at, None);
    }
    fn stroke(&mut self, path: &Path, ink: &Ink, pen: &Pen) {
        let stroke = sk::Stroke {
            width: pen.width,
            miter_limit: pen.miter,
            line_cap: pen.cap,
            line_join: pen.join,
            dash: sk::StrokeDash::new(pen.dash.clone(), pen.dash_offset),
        };
        let at = self.transform();
        self.picture
            .stroke_path(path, &Self::paint(ink), &stroke, at, None);
    }
    fn text(&mut self, _: &TextRun, _: Color) {
        panic!("there are no words");
    }
    fn pixels(&mut self, _: &Arc<[u8]>, _: (u32, u32), _: Box2) {
        panic!("there are no pictures");
    }
}

/// The screen, the show, thumbnails and pictures come from one drawing, and
/// printing and PDF files from the other.
#[test]
fn paper_shows_the_lines_of_the_screen() {
    let deck = shara2e7_core::open(&everything(false)).unwrap();
    let slide = deck.slide(0).unwrap();
    let screen = render(&slide, 1280).unwrap();
    let mut sheet = Sheet {
        picture: Pixmap::new(1280, 720).unwrap(),
        now: vec![Transform::identity()],
    };
    sheet.picture.fill(sk::Color::WHITE);
    let partial = draw_slide(&slide, &mut sheet, &|| false).unwrap();
    assert!(!partial);
    // Lines along the pixels are moved onto them on the screen, by less than
    // one.
    let far = |a: &Pixmap, b: &Pixmap| {
        let mut far = 0;
        for y in 0..720 {
            for x in 0..1280 {
                let close = |(dx, dy): (i32, i32)| {
                    let (x, y) = (x + dx, y + dy);
                    let there = x >= 0 && y >= 0;
                    there && b.pixel(x as u32, y as u32).is_some_and(|p| p.red() < 190)
                };
                let on = a.pixel(x as u32, y as u32).unwrap().red() < 90;
                let mut around = (-1..=1).flat_map(|x| (-1..=1).map(move |y| (x, y)));
                if on && !around.any(close) {
                    far += 1;
                }
            }
        }
        far
    };
    let missing = (far(&screen, &sheet.picture), far(&sheet.picture, &screen));
    // The start of a dash can be next to where the other one has it.
    assert!(missing.0 < 60 && missing.1 < 60, "{missing:?}");
}

#[test]
fn a_thumbnail_has_the_ends_as_well() {
    let at = [200., 200., 800., 0.];
    let line = |inside: &str| outline("", 12., &format!("{BLACK}{inside}"));
    let small = |inside: &str| {
        let slide = slide(&connector("line", "", at, &line(inside)));
        let picture = thumbnail(&slide).unwrap();
        assert_eq!(picture.width(), 192);
        let on = |p: &&sk::PremultipliedColorU8| p.green() < 128;
        picture.pixels().iter().filter(on).count()
    };
    assert!(small(r#"<tailEnd type="triangle" w="lg" len="lg"/>"#) > small("") + 10);
}

fn dashes(slide: &Slide) -> (usize, usize) {
    fn walk(items: &[Item], count: &mut (usize, usize)) {
        for item in items {
            let stroke = match item {
                Item::Shape(shape) => shape.stroke.as_ref(),
                Item::Connector { stroke, .. } => Some(stroke),
                Item::Group { items, .. } => {
                    walk(items, count);
                    None
                }
                _ => None,
            };
            if let Some(stroke) = stroke {
                assert!(stroke.dash.len() <= 64);
                count.0 += usize::from(!stroke.dash.is_empty());
                count.1 += 1;
            }
        }
    }
    let mut count = (0, 0);
    walk(&slide.page.items, &mut count);
    count
}

/// What the renderer counts for the edges of a shape in the rows of the slide,
/// and how many outlines the shape has.
fn outlines(path: &Path) -> (f32, f32) {
    use shara2e7_core::usvg::tiny_skia_path::PathSegment;
    let mut rows = vec![0f32; 720];
    let mut side = |a: f32, b: f32| {
        let (top, bottom) = (a.min(b).floor().max(0.), a.max(b).ceil().min(720.));
        let height = (bottom - top).max(0.) as usize;
        for row in rows.iter_mut().skip(top as usize).take(height) {
            *row += 1.;
        }
    };
    let (mut start, mut from, mut count) = (0., 0., 0.);
    for segment in path.segments() {
        from = match segment {
            PathSegment::MoveTo(p) => {
                count += 1.;
                start = p.y;
                p.y
            }
            PathSegment::LineTo(p) | PathSegment::QuadTo(_, p) | PathSegment::CubicTo(_, _, p) => {
                side(from, p.y);
                p.y
            }
            PathSegment::Close => {
                side(from, start);
                start
            }
        };
    }
    let work = rows.iter().map(|edges| 60. * edges + 0.17 * edges * edges);
    (count, work.sum())
}

/// How many dashes there are, and what they cost the renderer in edges of rows
/// of pixels at the size of the slide. Strokes count as if their dashes were
/// all beside each other. The dashes of a line that is seen through are a
/// filled shape and are counted there.
fn cost(slide: &Slide) -> (f32, f32) {
    fn walk(items: &[Item], sum: &mut (f32, f32)) {
        for item in items {
            if let Item::Shape(shape) = item
                && shape.role == PresetPathFill::None
                && shape.fill.is_some()
                && !is_line_end(shape)
            {
                let (count, work) = outlines(&shape.path);
                sum.0 += count;
                sum.1 += work;
                continue;
            }
            let (points, stroke): (Vec<_>, _) = match item {
                Item::Shape(shape) => {
                    let points = shape.path.points().iter().map(|p| (p.x, p.y));
                    (points.collect(), shape.stroke.as_ref())
                }
                Item::Connector { points, stroke } => (points.clone(), Some(stroke)),
                Item::Group { items, .. } => {
                    walk(items, sum);
                    continue;
                }
                _ => continue,
            };
            let Some(stroke) = stroke.filter(|stroke| !stroke.dash.is_empty()) else {
                continue;
            };
            let length: f32 = points
                .windows(2)
                .map(|p| (p[0].0 - p[1].0).hypot(p[0].1 - p[1].1))
                .sum();
            let pairs = stroke.dash.len() as f32 / 2.;
            let count = length / stroke.dash.iter().sum::<f32>() * pairs;
            assert!(count <= 4096., "{count} dashes in a line");
            let size = |at: fn(&(f32, f32)) -> f32| {
                let least = points.iter().map(at).fold(f32::MAX, f32::min);
                points.iter().map(at).fold(f32::MIN, f32::max) - least
            };
            let rows = size(|p| p.0).min(size(|p| p.1)) + stroke.width;
            let edges = 2. * count * stroke.width / rows;
            sum.0 += count;
            sum.1 += rows * (60. * edges + 0.17 * edges * edges);
        }
    }
    let mut sum = (0., 0.);
    walk(&slide.page.items, &mut sum);
    sum
}

/// The renderer counts its work and gives up at 800 million. All the dashes of
/// a slide have an eighth of that, however slow the machine is.
fn check_cost(slide: &Slide, what: &str) {
    let (count, work) = cost(slide);
    eprintln!("{what}: {count} dashes, {work} work");
    assert!(count * 1000. + work <= 1e8, "{what}: {count} {work}");
}

#[test]
fn many_long_dashed_lines_are_little_work_and_stay_dashed() {
    for (paint, strokes) in [(BLACK, 120), (GLASS, 0)] {
        let inside = format!(r#"{paint}<prstDash val="sysDash"/><tailEnd type="triangle"/>"#);
        let line = outline("", 2., &inside);
        let objects: String = (0..60)
            .map(|i| {
                let y = 10. + i as f32 * 11.;
                connector("line", "", [20., y, 1240., 0.], &line)
                    + &connector("line", "", [20., y, 1240., 10.], &line)
            })
            .collect();
        let slide = slide(&objects);
        // A line that is seen through is one shape with its dashes.
        assert_eq!(dashes(&slide), (strokes, strokes));
        assert!(cost(&slide).0 > 120. * 150.);
        check_cost(&slide, "120 long dashed lines");
        render(&slide, 2048).unwrap();
    }
}

/// Dashes that nobody could tell apart become a line. Without a limit, such a
/// slide is too much work and is not drawn at all.
#[test]
fn a_file_with_endless_dashes_is_still_drawn() {
    let tiny = r#"<custDash><ds d="1" sp="1"/></custDash>"#.to_owned();
    let long = format!(
        "<custDash>{}</custDash>",
        r#"<ds d="1000" sp="1000"/>"#.repeat(5_000)
    );
    let odd = r#"<custDash><ds d="-5" sp="NaN"/><ds d="1e30" sp="99999999999"/><ds/></custDash>"#;
    for (name, inside) in [
        ("tiny", tiny.as_str()),
        ("long", long.as_str()),
        ("odd", odd),
    ] {
        let count = if name == "long" { 4 } else { 200 };
        for width in [0.5, 30., 256.] {
            let slide_with = |inside: &str| {
                let line = outline(
                    r#"cap="sq""#,
                    width,
                    &format!("{BLACK}{inside}{}", ends("oval", "lg")),
                );
                let objects: String = (0..count)
                    .map(|i| {
                        let y = 100. + i as f32;
                        let at = [-20_000., y, 60_000., (i % 3) as f32 * 200.];
                        match i % 4 {
                            0 => shape("ellipse", [10., 10., 1200., 600.], &line),
                            1 => connector("curvedConnector3", "", at, &line),
                            _ => connector("line", "", at, &line),
                        }
                    })
                    .collect();
                slide(&objects)
            };
            let what = format!("{name} {width}");
            let slide = slide_with(inside);
            check_cost(&slide, &what);
            let (with, all) = dashes(&slide);
            assert!(with <= 35, "{what}: {with} of {all} dashed");
            // What is drawn without dashes is also drawn with them.
            let whole = render(&slide_with(""), 2048);
            assert!(whole.is_ok() || width > 100., "{what}");
            assert_eq!(render(&slide, 2048).is_ok(), whole.is_ok(), "{what}");
        }
    }
}

/// Sizes of slides and the longer side of the largest picture of each, of 8
/// million pixels. One inch is the least that PowerPoint has.
const SLIDES: [([f32; 2], u32); 3] = [
    ([1280., 720.], 3840),
    ([400., 300.], 3344),
    ([96., 96.], 2896),
];

/// The renderer counts the whole box around a line that is filled, so only
/// some of these are one shape with their ends.
#[test]
fn many_lines_that_are_seen_through_are_still_drawn() {
    for (size, edge) in SLIDES {
        let line = outline("", 1., &format!("{GLASS}{}", ends("triangle", "med")));
        let at = [4., 4., size[0] - 8., size[1] - 8.];
        let objects = connector("line", "", at, &line).repeat(24);
        let slide = first_slide(&deck_of(size, &objects));
        assert_eq!(dashes(&slide), (0, 21), "{size:?}");
        for edge in [192, 2048, edge] {
            let drawn = render(&slide, edge).map(|_| ());
            assert!(drawn.is_ok(), "{size:?} {edge}: {drawn:?}");
        }
    }
}

/// A pixel of a small slide is many rows of a large picture, and each of them
/// has the edges of all the dashes.
#[test]
fn many_dashes_on_a_small_slide_are_still_drawn() {
    let inside = format!(r#"{BLACK}<custDash><ds d="12500" sp="12500"/></custDash>"#);
    let line = outline("", 4., &inside);
    for (size, edge) in SLIDES {
        let objects = connector("line", "", [3., 40., 90., 0.], &line).repeat(500);
        let slide = first_slide(&deck_of(size, &objects));
        let (with, all) = dashes(&slide);
        assert!(with >= 30 && all == 500, "{size:?}: {with} of {all}");
        for edge in [2048, edge] {
            let drawn = render(&slide, edge).map(|_| ());
            assert!(drawn.is_ok(), "{size:?} {edge}: {drawn:?}");
        }
    }
}
