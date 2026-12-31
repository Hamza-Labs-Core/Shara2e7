// SPDX-License-Identifier: MPL-2.0
//! Read only package-local text. Never write labels back into a chart cache
//! or either of the two representations of a diagram.
use super::*;
use crate::find::{Region, Regions, Source};

fn bounds(n: N) -> Box2 {
    let xf = crate::keep::frame(n).1;
    let o = xf.child("off");
    let e = xf.child("ext");
    Box2::new(o.px("x"), o.px("y"), e.px("cx"), e.px("cy"))
}

struct Scan<'a, 'b> {
    parts: &'a Parts,
    rels: &'a Relations,
    budget: &'a mut Budget<'b>,
    room: &'a mut usize,
    frame: Box2,
    out: Regions,
}

impl Scan<'_, '_> {
    fn text(&mut self, n: N, source: Source, area: Box2) {
        // A series can override the chart type's shared data-label setting.
        let mut labeled = HashSet::new();
        let mut shared = HashMap::new();
        if source == Source::Chart {
            for series in n.descendants().filter(|v| v.tag() == "ser") {
                let own = series.child("dLbls").child("showVal");
                let visible = if own.is_element() {
                    own.yes("val")
                } else {
                    series.parent().is_some_and(|chart| {
                        *shared
                            .entry(chart.id())
                            .or_insert_with(|| chart.child("dLbls").child("showVal").yes("val"))
                    })
                };
                if visible {
                    labeled.insert(series.id());
                }
            }
        }
        for p in n.descendants() {
            match p.tag() {
                "p" => {
                    let text: String = p
                        .descendants()
                        .filter(|v| v.tag() == "t")
                        .filter_map(|v| v.text())
                        .collect();
                    let mut b = area;
                    if let Some(sp) = p.ancestors().find(|v| v.tag() == "sp") {
                        let local = bounds(sp);
                        if local.w > 0. && local.h > 0. {
                            if let Some(tree) = sp.ancestors().find(|v| {
                                v.tag() == "spTree"
                                    && v.parent().is_some_and(|p| p.tag() == "drawing")
                            }) {
                                let tr = group_transform(
                                    Transform::identity(),
                                    area,
                                    tree.child("grpSpPr").child("xfrm"),
                                );
                                b = Box2::new(
                                    tr.tx + tr.sx * local.x,
                                    tr.ty + tr.sy * local.y,
                                    tr.sx * local.w,
                                    tr.sy * local.h,
                                );
                            } else if sp != n {
                                b = local;
                            }
                        }
                    }
                    self.out.add(source, &text, self.frame, b, self.room);
                }
                "v" if source == Source::Chart
                    && p.ancestors().any(|a| {
                        matches!(
                            a.tag(),
                            "tx" | "cat" | "dLbl" | "dLbls" | "title" | "datalabelsRange" | "xVal"
                        ) || labeled.contains(&a.id())
                    }) =>
                {
                    self.out
                        .add(source, p.text().unwrap_or(""), self.frame, area, self.room);
                }
                "t" if !p.ancestors().any(|a| a.tag() == "p")
                    && !p.children().any(|c| c.is_element()) =>
                {
                    self.out
                        .add(source, p.text().unwrap_or(""), self.frame, area, self.room);
                }
                "cNvPr" => {
                    for key in ["descr", "title"] {
                        self.out.add(source, p.a(key), self.frame, area, self.room);
                    }
                }
                _ => {}
            }
        }
    }

    fn linked(&mut self, link: N, area: Box2) -> Result<()> {
        let diagram = link.tag() == "relIds";
        let id = link.a(if diagram { "dm" } else { "id" });
        let Some(path) = self
            .rels
            .ids
            .get(id)
            .filter(|_| !self.rels.external.contains(id))
        else {
            return Ok(());
        };
        let doc = xml(self.parts, path, self.budget)?;
        if !diagram {
            self.text(doc.root_element(), Source::Chart, area);
            return Ok(());
        }
        let start = self.out.0.len();
        if let Ok(rels) = Relations::load(self.parts, path, self.budget, &mut vec![], &doc) {
            let id = crate::diagram::drawing_id(doc.root_element());
            let drawing = [&rels, self.rels]
                .into_iter()
                .filter(|rels| !rels.external.contains(id))
                .find_map(|rels| rels.ids.get(id).filter(|path| path.contains("drawing")))
                .map_or_else(|| rels.path("diagramDrawing"), String::as_str);
            if let Ok(tree) = xml(self.parts, drawing, self.budget) {
                self.text(tree.root_element(), Source::SmartArt, area);
            }
        }
        self.alternative(start, doc.root_element(), Source::SmartArt, area);
        Ok(())
    }

    // Match copies one for one. Repeated labels in a single version are real.
    fn alternative(&mut self, start: usize, n: N, source: Source, area: Box2) {
        let end = self.out.0.len();
        self.text(n, source, area);
        if end == start || self.out.0.len() == end {
            return;
        }
        let mut counts = HashMap::new();
        for r in &self.out.0[start..end] {
            *counts.entry(r.text.clone()).or_insert(0usize) += 1;
        }
        let mut additional = self.out.0.split_off(end);
        additional.retain(|r| {
            if let Some(left) = counts.get_mut(&r.text)
                && *left > 0
            {
                *left -= 1;
                return false;
            }
            true
        });
        self.out.0.extend(additional);
    }

    fn scan(&mut self, n: N, b: Box2) {
        if *self.room == 0 {
            return;
        }
        let start = self.out.0.len();
        let mut source = if n
            .descendants()
            .any(|v| matches!(v.tag(), "dataModel" | "drawing"))
        {
            Source::SmartArt
        } else {
            Source::Picture
        };
        for link in n
            .descendants()
            .filter(|v| matches!(v.tag(), "chart" | "relIds"))
        {
            source = if link.tag() == "chart" {
                Source::Chart
            } else {
                Source::SmartArt
            };
            let _ = self.linked(link, b);
        }
        if n.tag() == "AlternateContent" {
            for version in n.children().filter(Node::is_element) {
                self.alternative(start, version, source, b);
            }
        } else {
            self.alternative(start, n, source, b);
        }
    }
}

pub(super) fn object(
    parts: &Parts,
    rels: &Relations,
    n: N,
    frame: Box2,
    budget: &mut Budget,
    room: &mut usize,
) -> Arc<[Region]> {
    let mut scan = Scan {
        parts,
        rels,
        budget,
        room,
        frame,
        out: Regions::default(),
    };
    scan.scan(n, frame);
    scan.out.0.into()
}

impl PptxSource {
    pub(crate) fn picture_regions(
        &self,
        index: usize,
        frame: Box2,
        room: &mut usize,
    ) -> Arc<[Region]> {
        let mut pictures = paint::Pictures::default();
        let mut budget = Budget::for_slide(&mut pictures);
        let Some(path) = self.slides[index].as_deref() else {
            return Default::default();
        };
        let Ok(doc) = xml(&self.parts, path, &mut budget) else {
            return Default::default();
        };
        let rels =
            Relations::load(&self.parts, path, &mut budget, &mut vec![], &doc).unwrap_or_default();
        let mut scan = Scan {
            parts: &self.parts,
            rels: &rels,
            budget: &mut budget,
            room,
            frame,
            out: Regions::default(),
        };
        for n in doc
            .root_element()
            .find("spTree")
            .children()
            .filter(Node::is_element)
        {
            let b = bounds(n);
            scan.scan(n, if b.w > 0. && b.h > 0. { b } else { frame });
        }
        scan.out.0.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases_do_not_multiply_matches_or_hide_repeated_nodes() {
        let parts = Parts::default();
        let rels = Relations::default();
        let mut pictures = paint::Pictures::default();
        let frame = Box2::new(0., 0., 300., 200.);
        let mut scan = Scan {
            parts: &parts,
            rels: &rels,
            budget: &mut Budget::for_slide(&mut pictures),
            room: &mut 4096,
            frame,
            out: Regions::default(),
        };
        let doc = Xml::parse(
            "<dataModel><p><t>one</t></p><p><t>one</t></p><p><t>two</t></p></dataModel>",
        )
        .unwrap();
        scan.text(doc.root_element().child("p"), Source::SmartArt, frame);
        scan.alternative(0, doc.root_element(), Source::SmartArt, frame);
        assert_eq!(
            scan.out
                .0
                .iter()
                .map(|r| r.text.as_str())
                .collect::<Vec<_>>(),
            ["one", "one", "two"]
        );
    }
}
