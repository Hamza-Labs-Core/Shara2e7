// SPDX-License-Identifier: MPL-2.0
//! Change one shape into another, and pull its handles.
use super::*;

type Point = (f32, f32);

impl SlideElement {
    /// From a place in the box of the object to the slide, or back.
    fn turned(&self, (x, y): Point, back: bool) -> Point {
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
    }

    /// Where the handles that change its form are on the slide.
    pub fn handles(&self) -> Vec<Point> {
        let size = (self.bounds.w, self.bounds.h);
        let handles = self.ready().map(|shape| shape.handles(size));
        let handles = handles.into_iter().flatten();
        handles.map(|at| self.turned(at, false)).collect()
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
        }
        Ok(())
    }
}
