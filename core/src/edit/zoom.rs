// SPDX-License-Identifier: MPL-2.0
use super::{DeckSession, Hyperlink, Picture};
use crate::Box2;
use anyhow::{Context, Result, ensure};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomKind {
    Slide,
    Section,
    Summary,
}

/// Object and destination are stable IDs during editing. In the show they
/// are a package shape number and a zero-based slide index respectively.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Zoom {
    pub object: u64,
    pub destination: u64,
    pub kind: ZoomKind,
    pub return_to_parent: bool,
    pub section: Option<String>,
    pub span: usize,
    pub ms: u32,
    pub(crate) region: Option<[i64; 4]>,
    pub(crate) changed: bool,
    pub member: Option<usize>,
}
impl Zoom {
    pub fn bounds(&self, fallback: Box2) -> Box2 {
        if let Some([x, y, w, h]) = self.region {
            return Box2::new(
                x as f32 / 9525.,
                y as f32 / 9525.,
                w as f32 / 9525.,
                h as f32 / 9525.,
            );
        }
        fallback
    }
}

impl DeckSession {
    /// Resolve section boundaries at the time of use, including after reorder.
    pub fn zoom_sections(&self) -> Vec<(usize, super::Section)> {
        let mut start = 0;
        self.sections()
            .into_iter()
            .map(|s| {
                let i = start;
                start += s.len;
                (i, s)
            })
            .filter(|(_, s)| s.len > 0)
            .collect()
    }

    /// A native summary may have many targets inside one fallback group.
    /// Retarget only the requested member and leave its siblings in place.
    pub fn edit_summary_tile(
        &mut self,
        index: usize,
        object: u64,
        member: usize,
        to: usize,
        returns: bool,
    ) -> Result<()> {
        let slide = self.slide(index).context("missing slide")?;
        ensure!(
            index != to && slide.element(object).is_some(),
            "invalid summary"
        );
        let pos = slide
            .motion
            .zooms
            .iter()
            .position(|z| z.object == object && z.member == Some(member))
            .context("missing tile")?;
        let (_, section) = self
            .zoom_sections()
            .into_iter()
            .find(|(i, _)| *i == to)
            .context("select a section")?;
        let destination = self.slides[to].id;
        self.push_undo();
        let tile = &mut self.slides[index].motion.zooms[pos];
        tile.destination = destination;
        tile.section = Some(section.id);
        tile.span = section.len;
        tile.changed = true;
        tile.return_to_parent = returns;
        Ok(())
    }

    /// Insert a picture-backed tile or retarget the selected zoom. Generating
    /// the thumbnail belongs to the host so core doesn't depend on render.
    pub fn set_zoom(
        &mut self,
        index: usize,
        object: Option<u64>,
        kind: ZoomKind,
        to: usize,
        returns: bool,
        picture: Picture,
    ) -> Result<u64> {
        let slide = self.slide(index).context("missing slide")?;
        let destination = self.slide(to).context("missing destination")?.id;
        ensure!(to != index, "zoom to current slide");
        let (section, span) = if kind == ZoomKind::Slide {
            (None, 1)
        } else {
            let (_, section) = self
                .zoom_sections()
                .into_iter()
                .find(|(i, _)| *i == to)
                .context("select the start of a section")?;
            (Some(section.id), section.len)
        };
        let previous = object.and_then(|id| slide.motion.zooms.iter().find(|z| z.object == id));
        ensure!(object.is_none() || previous.is_some(), "select a zoom");
        ensure!(
            previous.is_none_or(|z| z.member.is_none()),
            "choose a summary tile"
        );
        let ms = previous.map_or(500, |z| z.ms);
        let place = object.and_then(|id| slide.element(id)).map(|e| e.bounds);
        let n = slide.motion.zooms.len();
        let (w, h) = (self.width(), self.height());
        let bounds = place.unwrap_or_else(|| {
            Box2::new(
                w * (0.05 + 0.31 * (n % 3) as f32),
                h * (0.08 + 0.3 * ((n / 3) % 3) as f32),
                w * 0.28,
                h * 0.28,
            )
        });
        self.together(|s| {
            let inserted = s.insert_picture(index, picture)?;
            let slide = &mut s.slides[index];
            let mut tile = slide.pop_element().context("missing thumbnail")?;
            tile.bounds = bounds;
            tile.hyperlink = Some(Hyperlink::Slide(destination));
            if let Some(old) = object {
                let current = slide.element_mut(old)?;
                tile.id = old;
                tile.rotation_deg = current.rotation_deg;
                tile.groups.clone_from(&current.groups);
                tile.group_info.clone_from(&current.group_info);
                *current = tile;
                slide.motion.zooms.retain(|z| z.object != old);
            } else {
                slide.elements.push(tile);
                slide.fit_paint_order();
            }
            let object = object.unwrap_or(inserted);
            slide.motion.zooms.push(Zoom {
                object,
                kind,
                destination,
                section,
                span,
                ms,
                return_to_parent: returns,
                region: None,
                changed: true,
                member: None,
            });
            Ok(object)
        })
    }
}
