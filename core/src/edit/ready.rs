// SPDX-License-Identifier: MPL-2.0
//! Change one shape into another, and pull its handles.
use super::*;

type Point = (f32, f32);

/// Lines have no height, and still have to be found by the pointer.
const THIN: f32 = 0.01;

fn far(a: Point, b: Point) -> f32 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

impl SlideElement {
    /// From a place in the box of the object to the slide, or back.
    pub(super) fn turned(&self, (x, y): Point, back: bool) -> Point {
        let (cx, cy) = self.bounds.center();
        let mirror = |x: f32, y: f32| {
            (
                if self.flip.across { -x } else { x },
                if self.flip.down { -y } else { y },
            )
        };
        let (sin, cos) = self.rotation_deg.to_radians().sin_cos();
        if back {
            let (x, y) = (x - cx, y - cy);
            let (x, y) = mirror(x * cos + y * sin, y * cos - x * sin);
            (x + self.bounds.w / 2., y + self.bounds.h / 2.)
        } else {
            let (x, y) = mirror(x - self.bounds.w / 2., y - self.bounds.h / 2.);
            (cx + x * cos - y * sin, cy + x * sin + y * cos)
        }
    }

    fn ready(&self) -> Option<Ready> {
        match &self.kind {
            ElementKind::Shape { shape, .. } => shape.ready().filter(|shape| !shape.is_line()),
            _ => None,
        }
    }

    /// Whether it can become another ready shape.
    pub fn can_change_shape(&self) -> bool {
        matches!(&self.kind, ElementKind::Shape { shape, .. }
            if shape.ready().is_none_or(|shape| !shape.is_line()))
            && !self.origin.get().is_some_and(|was| was.one_form)
    }

    /// Where the handles that change its form are on the slide.
    pub fn handles(&self) -> Vec<Point> {
        if self.origin.get().is_some_and(|was| was.no_handles) {
            return vec![];
        }
        let size = (self.bounds.w, self.bounds.h);
        let handles = self.ready().map(|shape| shape.handles(size));
        let handles = handles.into_iter().flatten();
        handles.map(|at| self.turned(at, false)).collect()
    }

    /// Where a handle is shown: beside the corners and the middles of the
    /// sides, where the size is changed, and inside of the shape.
    pub fn handle_beside(&self, at: Point, least: f32) -> Point {
        let (x, y) = self.turned(at, true);
        let mut near = (least, (0., 0.), (0., 0.));
        for i in 0..3 {
            for j in 0..3 {
                // To the middle of the shape, which has no such place.
                let (dx, dy) = (1. - i as f32, 1. - j as f32);
                let long = dx.hypot(dy);
                let (px, py) = (self.bounds.w * i as f32 / 2., self.bounds.h * j as f32 / 2.);
                let off = far((x, y), (px, py));
                if long > 0. && off < near.0 {
                    near = (off, (x - px, y - py), (dx / long, dy / long));
                }
            }
        }
        let (off, (vx, vy), (dx, dy)) = near;
        if off >= least {
            return at;
        }
        // As far inwards as it takes to be this far away.
        let along = vx * dx + vy * dy;
        let more = (along * along - off * off + least * least).sqrt() - along;
        self.turned((x + dx * more, y + dy * more), false)
    }

    /// The joint that took the place of one the shape had in the file.
    pub(crate) fn joint(&self, joint: usize) -> Option<usize> {
        let ElementKind::Shape { shape, .. } = &self.kind else {
            return None;
        };
        let now = shape.ready()?;
        let Some(origin) = self.origin.get() else {
            return Some(joint);
        };
        match &origin.kind {
            ElementKind::Shape { shape, .. } => match shape.ready() {
                Some(was) => was.joint_in(joint, &now),
                None => {
                    let count = now.joints(self.bounds).len();
                    Some(joint.min(count.checked_sub(1)?))
                }
            },
            _ => None,
        }
    }

    /// Where that joint is on the slide.
    fn joint_place(&self, joint: usize) -> Option<Point> {
        let ElementKind::Shape { shape, .. } = &self.kind else {
            return None;
        };
        let b = Box2::new(0., 0., self.bounds.w, self.bounds.h);
        let at = shape.ready()?.joints(b).get(self.joint(joint)?).copied()?;
        Some(self.turned(at, false))
    }

    /// Where a connector starts, or ends.
    pub(crate) fn end(&self, end: usize) -> Point {
        let at = [(0., 0.), (self.bounds.w, self.bounds.h)][end];
        self.turned(at, false)
    }

    /// The object that an end of a connector holds on to, and which joint it
    /// was in the file. Of several copies, it is the closest one.
    fn held<'a>(&self, slide: &'a EditableSlide, end: usize) -> Option<(&'a Self, usize)> {
        if let Some(link) = &self.connector {
            let (id, joint) = link.ends[end]?;
            return Some((slide.element(id)?, joint));
        }
        let own = self.origin.get()?;
        let (number, joint) = own.holds[end].as_ref()?;
        let away = |el: &&Self| {
            let place = el.joint_place(*joint);
            place.map_or(f32::INFINITY, |at| far(at, self.end(end)))
        };
        let same = |el: &&Self| {
            el.origin.get().is_some_and(|was| {
                (&was.number, &was.path) == (number, &own.path) && was.deck.key() == own.deck.key()
            })
        };
        let copies = slide.elements.iter().filter(same);
        let closest = copies.min_by(|a, b| away(a).total_cmp(&away(b)))?;
        Some((closest, *joint))
    }

    /// The joints that the ends of a connector hold on to now, where they are
    /// not those of the file.
    pub(crate) fn new_joints(&self, slide: &EditableSlide) -> [Option<usize>; 2] {
        [0, 1].map(|end| {
            let (shape, joint) = self.held(slide, end)?;
            shape.joint(joint).filter(|now| *now != joint)
        })
    }

    /// Put an end of a connector somewhere else. The other one stays.
    fn move_end(&mut self, end: usize, to: Point) {
        let mut ends = [self.end(0), self.end(1)];
        ends[end] = to;
        self.set_ends(ends);
    }
    fn set_ends(&mut self, ends: [Point; 2]) -> bool {
        let [(x0, y0), (x1, y1)] = ends;
        let (dx, dy) = (x1 - x0, y1 - y0);
        let (sin, cos) = self.rotation_deg.to_radians().sin_cos();
        let (x, y) = (dx * cos + dy * sin, dy * cos - dx * sin);
        let (w, h) = (x.abs().max(THIN), y.abs().max(THIN));
        let b = Box2::new((x0 + x1 - w) / 2., (y0 + y1 - h) / 2., w, h);
        if validate_bounds(b).is_err() {
            return false;
        }
        self.bounds = b;
        if w > THIN {
            self.flip.across = x < 0.;
        }
        if h > THIN {
            self.flip.down = y < 0.;
        }
        true
    }

    /// Its shape after one of the handles was pulled to a place on the slide.
    pub fn pulled(&self, which: usize, to: Point) -> Option<Ready> {
        let size = (self.bounds.w, self.bounds.h);
        Some(self.ready()?.pulled(which, size, self.turned(to, true)))
    }

    /// The lines of a shape in its place on the slide.
    pub fn outline_of(&self, shape: Ready) -> Vec<crate::Path> {
        let b = self.bounds;
        let (cx, cy) = b.center();
        let turn = crate::Transform::from_rotate_at(self.rotation_deg, cx, cy)
            .pre_translate(cx, cy)
            .pre_scale(
                if self.flip.across { -1. } else { 1. },
                if self.flip.down { -1. } else { 1. },
            )
            .pre_translate(-cx, -cy);
        let layers = shape.outline(b).unwrap_or_default();
        layers
            .into_iter()
            .filter(|layer| layer.stroke.is_some())
            .filter_map(|layer| layer.path.transform(turn))
            .collect()
    }
}

impl DeckSession {
    /// Give the chosen objects another shape. Their text, colors and place
    /// stay. Lines, pictures and tables among them stay as they are.
    pub fn change_shapes(&mut self, index: usize, ids: &[u64], to: Ready) -> Result<()> {
        ensure!(!to.is_line(), "a line is no shape to change to");
        let slide = self.slide(index).context("slide index out of range")?;
        let chosen = |el: &&SlideElement| ids.contains(&el.id) && el.can_change_shape();
        let chosen: Vec<_> = slide.elements.iter().filter(chosen).collect();
        ensure!(!chosen.is_empty(), "expected shape");
        let next = chosen
            .into_iter()
            .filter(|el| el.ready().is_none_or(|now| now.id() != to.id()))
            .map(|el| (el.id, to))
            .collect();
        self.set_shapes(index, next)
    }

    /// Pull a handle of a shape to a place on the slide.
    pub fn pull_handle(&mut self, index: usize, id: u64, which: usize, to: Point) -> Result<()> {
        let el = self.slide(index).and_then(|slide| slide.element(id));
        let el = el.context("element not found")?;
        ensure!(which < el.handles().len(), "no such handle");
        let next = el.pulled(which, to).context("expected shape")?;
        let same = el.ready() == Some(next);
        self.set_shapes(index, if same { vec![] } else { vec![(id, next)] })
    }

    fn set_shapes(&mut self, index: usize, next: Vec<(u64, Ready)>) -> Result<()> {
        if next.is_empty() {
            return Ok(());
        }
        self.push_undo();
        let slide = &mut self.slides[index];
        for (id, to) in next {
            let was = slide.element(id).context("element not found")?.clone();

            // The connectors that end at one of its joints.
            let mut held = vec![];
            for el in &slide.elements {
                for end in [0, 1] {
                    if let Some((shape, joint)) = el.held(slide, end)
                        && shape.id == id
                        && let Some(at) = shape.joint_place(joint)
                        && far(at, el.end(end)) < 2.
                    {
                        held.push((el.id, end, joint));
                    }
                }
            }
            if let ElementKind::Shape {
                shape,
                fill,
                stroke,
                ..
            } = &mut slide.element_mut(id)?.kind
            {
                *shape = ShapeKind::of(to, fill.is_none() && stroke.is_none());
            }
            slide.refit(&was);
            for (connector, end, joint) in held {
                let place = slide.element(id).and_then(|el| el.joint_place(joint));
                if let Some(place) = place {
                    slide.element_mut(connector)?.move_end(end, place);
                }
            }
        }
        Ok(())
    }
}

/// PowerPoint routing presets offered by the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Straight,
    Elbow,
    Curve,
}
impl Route {
    fn preset(self) -> Result<Ready> {
        let name = match self {
            Self::Straight => "straightConnector1",
            Self::Elbow => "bentConnector3",
            Self::Curve => "curvedConnector3",
        };
        let preset = Ready::find(name).context("unknown route")?;
        // Keep the bend nearer the start, including for a right-to-left arrow.
        Ok(if self == Self::Elbow {
            preset.pulled(0, (300., 100.), (100., 0.))
        } else {
            preset
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Connector {
    pub preset: Ready,
    pub original: Option<Ready>,
    pub ends: [Option<(u64, usize)>; 2],
}

pub(super) fn remap(elements: &mut [SlideElement], ids: &std::collections::HashMap<u64, u64>) {
    for link in elements.iter_mut().filter_map(|el| el.connector.as_mut()) {
        for end in &mut link.ends {
            *end = end.and_then(|(id, site)| Some((*ids.get(&id)?, site)));
        }
    }
}

impl SlideElement {
    pub(crate) fn rerouted(&self) -> bool {
        self.connector
            .as_ref()
            .is_some_and(|link| Some(link.preset) != link.original)
    }

    fn nearest_site(&self, to: Point) -> Option<(usize, Point)> {
        let b = Box2::new(0., 0., self.bounds.w, self.bounds.h);
        self.ready()?
            .joints(b)
            .into_iter()
            .enumerate()
            .map(|(i, p)| (i, self.turned(p, false)))
            .min_by(|a, b| far(a.1, to).total_cmp(&far(b.1, to)))
    }
}

impl DeckSession {
    /// Join two shapes at the sites facing each other. Elbows start at the
    /// reading edge, so the first horizontal segment mirrors with direction.
    pub fn connect(
        &mut self,
        index: usize,
        from: u64,
        to: u64,
        route: Route,
        rtl: bool,
    ) -> Result<u64> {
        ensure!(from != to, "choose two shapes");
        let slide = self.slide(index).context("missing slide")?;
        let mut a = slide.element(from).context("missing start")?;
        let mut b = slide.element(to).context("missing end")?;
        if route == Route::Elbow && (a.bounds.center().0 > b.bounds.center().0) != rtl {
            std::mem::swap(&mut a, &mut b);
        }
        let (i, start) = a.nearest_site(b.bounds.center()).context("no start site")?;
        let (j, end) = b.nearest_site(a.bounds.center()).context("no end site")?;
        let connector = Connector {
            preset: route.preset()?,
            original: None,
            ends: [Some((a.id, i)), Some((b.id, j))],
        };
        let mut el = SlideElement {
            hyperlink: None,
            title: false,
            footer: None,
            id: 0,
            bounds: Box2::new(start.0, start.1, THIN, THIN),
            rotation_deg: 0.,
            flip: Flip::default(),
            groups: vec![],
            info: Default::default(),
            group_info: vec![],
            text_frame: TextFrame::default(),
            origin: Origin::default(),
            regions: Default::default(),
            ink: None,
            clip: None,
            odp_node: None,
            keep_look: false,
            binding: None,
            starter: None,
            appearance: Default::default(),
            connector: Some(connector),
            kind: ElementKind::Kept {
                what: KeptKind::Connector,
                name: String::new(),
                hidden: false,
                stroke: Some(([38, 134, 235, 255], 2.)),
            },
        };
        ensure!(el.set_ends([start, end]), "connector exceeds slide limits");
        self.add(index, el)
    }

    /// Replace only the route, preserving the shape references and line style.
    pub fn reroute(&mut self, index: usize, id: u64, route: Route) -> Result<()> {
        let el = self
            .slide(index)
            .and_then(|s| s.element(id))
            .context("missing connector")?;
        ensure!(
            matches!(
                el.kind,
                ElementKind::Kept {
                    what: KeptKind::Connector,
                    hidden: false,
                    ..
                }
            ),
            "choose a connector"
        );
        let preset = route.preset()?;
        if el.connector.as_ref().is_some_and(|c| c.preset == preset) {
            return Ok(());
        }
        self.push_undo();
        let el = self.slides[index].element_mut(id)?;
        el.connector
            .get_or_insert(Connector {
                preset,
                original: None,
                ends: [None; 2],
            })
            .preset = preset;
        Ok(())
    }

    pub(super) fn follow_shape(&mut self, index: usize, id: u64) {
        if !self.importing {
            self.slides[index].follow(&[id]);
        }
    }
}

impl EditableSlide {
    /// Resolve the file numbers once. Moving a shape past a duplicate must
    /// never cause a connector to jump to that duplicate.
    pub(super) fn resolve_connections(&mut self) {
        let ids: HashMap<_, _> = self
            .elements
            .iter()
            .filter_map(|el| Some((el.origin.get()?.number.clone(), el.id)))
            .collect();
        for el in &mut self.elements {
            if let Some(link) = &mut el.connector
                && let Some(origin) = el.origin.get()
            {
                link.ends = origin.holds.each_ref().map(|end| {
                    let (number, idx) = end.as_ref()?;
                    Some((*ids.get(number)?, *idx))
                });
            }
        }
    }

    pub(super) fn follow(&mut self, changed: &[u64]) {
        if changed.is_empty() {
            return;
        }
        let mut updates = vec![];
        for (i, el) in self.elements.iter().enumerate() {
            if !matches!(
                el.kind,
                ElementKind::Kept {
                    what: KeptKind::Connector,
                    ..
                }
            ) {
                continue;
            }
            let mut ends = [el.end(0), el.end(1)];
            let mut moved = false;
            for (end, at) in ends.iter_mut().enumerate() {
                if let Some((shape, joint)) = el.held(self, end)
                    && (changed.contains(&shape.id) || changed.contains(&el.id))
                    && let Some(site) = shape.joint_place(joint)
                {
                    *at = site;
                    moved = true;
                }
            }
            if moved {
                updates.push((i, ends));
            }
        }
        for (i, ends) in updates {
            self.elements[i].set_ends(ends);
        }
    }
}
