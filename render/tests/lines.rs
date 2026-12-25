// SPDX-License-Identifier: MPL-2.0
//! Dashes and line ends of PowerPoint files, as they come out in pixels.
#![cfg(all(feature = "bundled-fonts", not(target_arch = "wasm32")))]
#[allow(dead_code)]
mod line_samples;
use line_samples::{BLACK, connector, deck, ends, everything, outline, shape};
use rosoom_render::sk;
use shara2e7_core::{Box2, Color, Item, Path, Slide, TextRun, Transform};
use shara2e7_render::{Ink, Pen, Pixmap, Surface, draw_slide, render, thumbnail};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

fn slide(objects: &str) -> Arc<Slide> {
    let deck = shara2e7_core::open(&deck(objects)).unwrap();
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
    let mut area = [i32::MAX, i32::MAX, -1, -1];
    for y in 0..720 {
        for x in 0..1280 {
            if dark(picture, x, y) {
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
    let glass = r#"<solidFill><srgbClr val="000000"><alpha val="50000"/></srgbClr></solidFill>"#;
    for (kind, _) in KINDS {
        let line = outline("", 12., &format!("{glass}{}", ends(kind, "med")));
        let picture = draw(&connector("line", "", [200., 200., 400., 0.], &line));
        let darkest = picture.pixels().iter().map(|p| p.green()).min().unwrap();
        let twice = picture.pixels().iter().filter(|p| p.green() < 110).count();
        assert!(twice == 0, "{kind}: {darkest}, {twice} pixels");
        assert!(darkest < 135, "{kind}: {darkest}");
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

#[test]
fn many_long_dashed_lines_are_fast_and_stay_dashed() {
    let line = outline(
        "",
        2.,
        &format!(r#"{}<tailEnd type="triangle"/>"#, dashed("sysDash")),
    );
    let objects: String = (0..60)
        .map(|i| {
            let y = 10. + i as f32 * 11.;
            connector("line", "", [20., y, 1240., 0.], &line)
                + &connector("line", "", [20., y, 1240., 10.], &line)
        })
        .collect();
    let slide = slide(&objects);
    assert_eq!(dashes(&slide), (120, 120));
    let start = Instant::now();
    render(&slide, 2048).unwrap();
    let time = start.elapsed();
    eprintln!("120 long dashed lines: {time:?}");
    assert!(time < Duration::from_secs(2), "{time:?}");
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
            let start = Instant::now();
            let slide = slide(&objects);
            let read = start.elapsed();
            let drawn = render(&slide, 2048);
            let time = start.elapsed();
            let (with, all) = dashes(&slide);
            eprintln!("{name} {width}: read {read:?}, all {time:?}, {with} of {all} dashed");
            // Wide enough, the lines alone are too much for the renderer, as
            // they were before they had dashes.
            if width < 100. {
                drawn.unwrap();
            }
            assert!(with <= 35, "{name} {width}: {with} of {all} dashed");
            assert!(time < Duration::from_secs(5), "{name} {width}: {time:?}");
        }
    }
}
