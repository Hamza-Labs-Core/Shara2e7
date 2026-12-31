// SPDX-License-Identifier: MPL-2.0
//! Instantiate placeholders without copying the layout's artwork or sample text.
use super::*;
use crate::{
    Element,
    keep::{self, NS_A, NS_P, NS_R, escape},
};

impl Starter {
    /// The fallback reader and the loss report must agree on exactly which
    /// placeholders the shape writer can reproduce without the source XML.
    pub(crate) fn read(ph: crate::N) -> Option<Self> {
        let nv = ph.parent()?;
        let props = nv.parent()?;
        let shape = props.parent()?;
        if ph.tag() != "ph"
            || nv.tag() != "nvPr"
            || props.tag() != "nvSpPr"
            || shape.tag() != "sp"
            || shape.parent()?.tag() != "spTree"
            || shape.child("nvSpPr").child("nvPr").child("ph") != ph
            || ph.first_element_child().is_some()
            || ph
                .attributes()
                .any(|a| a.namespace().is_some() || !matches!(a.name(), "type" | "idx"))
        {
            return None;
        }
        match (ph.a("type"), ph.attribute("idx")) {
            ("title", None) => Some(Self::Title),
            ("ctrTitle", None) => Some(Self::CenteredTitle),
            ("subTitle", Some("1")) => Some(Self::Subtitle),
            ("body", Some("1")) => Some(Self::Body(1)),
            ("body", Some("2")) => Some(Self::Body(2)),
            ("body", Some("3")) => Some(Self::Body(3)),
            ("body", Some("4")) => Some(Self::Body(4)),
            _ => None,
        }
    }
}

impl DeckSession {
    /// Names in presentation order. An index identifies even repeated names.
    pub fn layout_names(&self) -> Result<Vec<String>> {
        let Some(deck) = &self.origin else {
            return Ok(vec![]);
        };
        keep::layout_paths(deck)?
            .iter()
            .map(|path| keep::layout_label(deck, path))
            .collect()
    }

    /// Insert a slide using one of the opened file's layouts.
    pub fn add_from_layout(&mut self, after: usize, index: usize, rtl: bool) -> Result<usize> {
        ensure!(after < self.slides.len(), "slide index out of range");
        ensure!(self.slides.len() < MAX_EDIT_SLIDES, "slide limit exceeded");
        let deck = self.origin.as_ref().context("missing presentation")?;
        let paths = keep::layout_paths(deck)?;
        let path = paths.get(index).context("layout index out of range")?;
        let design = crate::ppt::layout(deck, path)?;
        let slide = self.slide_from_design(design, rtl, None)?;
        self.insert_new_slide(after + 1, slide)
    }

    pub(super) fn slide_from_design(
        &mut self,
        design: Layout,
        rtl: bool,
        fallback: Option<SlideLayoutKind>,
    ) -> Result<EditableSlide> {
        let shapes = placeholders(&design, rtl)?;
        if shapes.is_empty() {
            return Ok(self.build_layout_slide(
                Some(design),
                fallback.unwrap_or(SlideLayoutKind::Blank),
                rtl,
            ));
        }
        // Give the normal reader an immutable source for edits. Only the three
        // design parts are shared (Arc), never the original slides or media.
        let blank = Self::new_blank(SlideAspect::Custom {
            width: self.width,
            height: self.height,
        })?;
        let mut parts = keep::assemble(&blank)?;
        let source = design.deck.parts().context("missing presentation")?;
        let master = keep::lead(source, &design.path, "slideMaster").context("missing master")?;
        let theme = keep::lead(source, &master, "theme").unwrap_or_default();
        for (target, path) in [
            ("ppt/slideLayouts/slideLayout1.xml", &design.path),
            ("ppt/slideMasters/slideMaster1.xml", &master),
            ("ppt/theme/theme1.xml", &theme),
        ] {
            if let Some(data) = source.get(path) {
                parts.insert(target.into(), data.clone());
            }
        }
        let xml = format!(
            r#"<p:sld xmlns:p="{NS_P}" xmlns:a="{NS_A}" xmlns:r="{NS_R}"><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>"#
        );
        parts.insert("ppt/slides/slide1.xml".into(), xml.into_bytes().into());
        let deck = crate::from_parts(parts)?;
        let crate::DeckSource::Pptx(src) = &deck.inner.source else {
            bail!("missing slide")
        };
        let mut remaining = MAX_DECK_TEXT_BYTES;
        let mut slide = src
            .kept(
                &deck,
                0,
                &mut crate::ppt::Media::new(0),
                &mut remaining,
                &mut 0,
            )?
            .context("invalid layout")?
            .slide;
        // Outline import fills the first two text boxes of this preset.
        // A title-only layout can be its nearest match in the file.
        if fallback == Some(SlideLayoutKind::TitleAndContent)
            && !slide.elements.get(..2).is_some_and(|pair| {
                pair.iter().all(|el| {
                    matches!(&el.kind, ElementKind::Shape { paragraphs, .. }
                    if paragraphs.first().is_some_and(|p| !p.runs.is_empty()))
                })
            })
        {
            return Ok(self.build_layout_slide(
                Some(design),
                SlideLayoutKind::TitleAndContent,
                rtl,
            ));
        }
        // The writer resolves this relationship against the real package.
        slide.layout_rtl = Some(rtl);
        slide.layout = Origin::of(design);
        slide.id = self.alloc_id();
        for el in &mut slide.elements {
            el.id = self.alloc_id();
        }
        Ok(slide)
    }
}

fn placeholders(design: &Layout, rtl: bool) -> Result<String> {
    use std::fmt::Write as _;
    let parts = design.deck.parts().context("missing presentation")?;
    let doc = keep::parse(parts, &design.path)?;
    let tree = doc.root_element().child("cSld").child("spTree");
    let mut out = String::new();
    let mut id = 1;
    for shape in tree.children().filter(|n| n.tag() == "sp") {
        let nv = shape.child("nvSpPr");
        let ph = nv.child("nvPr").child("ph");
        let kind = ph.a("type");
        if !ph.is_element() || matches!(kind, "dt" | "ftr" | "hdr" | "sldNum") {
            continue;
        }
        ensure!(id <= MAX_ELEMENTS_PER_SLIDE, "too many layout placeholders");
        id += 1;
        let attrs = attributes(ph);
        let name = escape(nv.child("cNvPr").a("name"));
        let prompt = match (kind, rtl) {
            ("title" | "ctrTitle", true) => "عنوان الشريحة",
            ("title" | "ctrTitle", false) => "Slide Title",
            ("subTitle", true) => "العنوان الفرعي",
            ("subTitle", false) => "Subtitle",
            ("body" | "obj" | "", true) => "نقطة رئيسية",
            ("body" | "obj" | "", false) => "Key point",
            _ => "",
        };
        let direction = if rtl { r#"<a:pPr rtl="1"/>"# } else { "" };
        write!(
            out,
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph{attrs}/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p>{direction}<a:r><a:t>{prompt}</a:t></a:r></a:p></p:txBody></p:sp>"#
        )?;
    }
    Ok(out)
}

fn attributes(ph: crate::N) -> String {
    use std::fmt::Write as _;
    let mut attrs = String::new();
    for key in ["type", "idx", "orient", "sz", "hasCustomPrompt"] {
        if let Some(value) = ph.attribute(key) {
            write!(attrs, r#" {key}="{}""#, escape(value)).unwrap();
        }
    }
    attrs
}

/// Retain the role even after detaching so a second layout change can
/// recover a column without guessing from the contents of free text boxes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Binding {
    kind: Arc<str>,
    attrs: Arc<str>,
    pub(crate) changed: bool,
    pub(crate) detached: bool,
    inherited: Option<Box2>,
}

impl Binding {
    pub(crate) fn read<'a>(ph: crate::N<'a>, layout: crate::N<'a>) -> Option<Self> {
        if !ph.is_element() || matches!(ph.a("type"), "dt" | "ftr" | "hdr" | "sldNum") {
            return None;
        }
        let kind = ph.attribute("type").unwrap_or_else(|| layout.a("type"));
        let heading = kind == "body" && layout.document().root_element().a("type") == "twoTxTwoObj";
        Some(Self {
            kind: if heading { "heading" } else { kind }.into(),
            attrs: attributes(ph).into(),
            changed: false,
            detached: false,
            inherited: None,
        })
    }

    fn starter(role: Starter) -> Self {
        let (kind, index) = match role {
            Starter::Title => ("title", None),
            Starter::CenteredTitle => ("ctrTitle", None),
            Starter::Subtitle => ("subTitle", Some(1)),
            Starter::Body(i) | Starter::Heading(i) => ("body", Some(i)),
        };
        let mut attrs = format!(r#" type="{kind}""#);
        if let Some(i) = index {
            attrs.push_str(&format!(r#" idx="{i}""#));
        }
        Self {
            kind: if matches!(role, Starter::Heading(_)) {
                "heading"
            } else {
                kind
            }
            .into(),
            attrs: attrs.into(),
            changed: true,
            detached: false,
            inherited: None,
        }
    }

    pub(crate) fn xml(&self) -> String {
        format!("<p:ph{}/>", self.attrs)
    }

    pub(super) fn clear_inheritance(&mut self) {
        self.inherited = None;
    }

    pub(crate) fn inherits(&self, el: &SlideElement) -> bool {
        !self.detached
            && self.inherited == Some(el.bounds)
            && el.rotation_deg == 0.
            && el.flip == Flip::default()
    }

    fn role(&self) -> &str {
        match self.kind.as_ref() {
            "ctrTitle" => "title",
            "" | "obj" => "body",
            other => other,
        }
    }
}

impl SlideElement {
    pub(crate) fn slot(&self) -> Option<Binding> {
        if !self.groups.is_empty()
            || self.footer.is_some()
            || matches!(self.kind, ElementKind::Kept { hidden: true, .. })
        {
            return None;
        }
        self.binding.clone().or_else(|| {
            self.starter
                .or(self.title.then_some(Starter::Title))
                .map(Binding::starter)
        })
    }

    pub(crate) fn odp_class(&self) -> Option<&'static str> {
        if let Some(slot) = self.footer {
            return Some(match slot {
                crate::edit::footer::Slot::Number => "page-number",
                crate::edit::footer::Slot::Date => "date-time",
                crate::edit::footer::Slot::Footer => "footer",
            });
        }
        let slot = self.slot()?;
        if slot.detached {
            return None;
        }
        Some(match slot.role() {
            "title" => "title",
            "subTitle" => "subtitle",
            _ => match self.kind {
                ElementKind::Image { .. } => "graphic",
                ElementKind::Table { .. } => "table",
                ElementKind::Chart(_) => "chart",
                _ => "outline",
            },
        })
    }
}

impl DeckSession {
    /// Apply a built-in layout to the selection as one undoable edit.
    pub fn apply_layout(
        &mut self,
        slides: &[usize],
        kind: SlideLayoutKind,
        rtl: bool,
    ) -> Result<()> {
        self.relayout(slides, rtl, |deck, index, direction| {
            if kind != SlideLayoutKind::Blank
                && let Some(design) = deck.layout_beside(&deck.slides[index], kind)
            {
                let parts = design.deck.parts().context("missing presentation")?;
                let doc = keep::parse(parts, &design.path)?;
                let exact = matches!(
                    (kind, doc.root_element().a("type")),
                    (SlideLayoutKind::Title, "title")
                        | (SlideLayoutKind::TitleAndContent, "obj" | "tx")
                        | (SlideLayoutKind::SectionHeader, "secHead")
                        | (SlideLayoutKind::TwoContent, "twoObj" | "twoColTx")
                        | (SlideLayoutKind::Comparison, "twoTxTwoObj")
                        | (SlideLayoutKind::TitleOnly, "titleOnly")
                );
                if exact {
                    return deck.slide_from_design(design, direction, Some(kind));
                }
            }
            let blank = deck.layout_beside(&deck.slides[index], SlideLayoutKind::Blank);
            Ok(deck.build_layout_slide(blank, kind, direction))
        })
    }

    /// Apply one of the presentation layouts in layout_names order.
    pub fn apply_from_layout(&mut self, slides: &[usize], index: usize, rtl: bool) -> Result<()> {
        let source = self.origin.clone().context("missing presentation")?;
        let paths = keep::layout_paths(&source)?;
        let path = paths.get(index).context("layout index out of range")?;
        self.relayout(slides, rtl, |deck, _, direction| {
            deck.slide_from_design(crate::ppt::layout(&source, path)?, direction, None)
        })
    }

    fn relayout(
        &mut self,
        slides: &[usize],
        rtl: bool,
        mut target: impl FnMut(&mut Self, usize, bool) -> Result<EditableSlide>,
    ) -> Result<()> {
        ensure!(!slides.is_empty(), "nothing chosen");
        let mut seen = HashSet::new();
        let mut replacements = Vec::new();
        let mut bytes = self.total_text_bytes();
        let mut history = self.estimate_snapshot_bytes();
        ensure!(
            history <= MAX_UNDO_BYTES,
            "layout change exceeds undo budget"
        );
        for &index in slides {
            ensure!(seen.insert(index), "repeated slide");
            let old = self.slides.get(index).context("slide index out of range")?;
            let direction = old
                .elements
                .iter()
                .find_map(|el| match &el.kind {
                    ElementKind::Shape { paragraphs, .. } if el.slot().is_some() => {
                        paragraphs.first().map(|p| p.rtl)
                    }
                    _ => None,
                })
                .unwrap_or(rtl);
            let template = target(self, index, direction)?;
            let old = &self.slides[index];
            let mut next = old.clone();
            next.apply_template(template)?;
            ensure!(
                next.body_text_bytes() <= MAX_SLIDE_BODY_TEXT_BYTES
                    && next.body_glyph_count() <= MAX_SLIDE_GLYPHS,
                "slide text budget exceeded"
            );
            bytes = bytes - old.text_bytes() + next.text_bytes();
            history = history - old.approx_snapshot_bytes() + next.approx_snapshot_bytes();
            ensure!(bytes <= MAX_DECK_TEXT_BYTES, "deck text budget exceeded");
            ensure!(
                history <= MAX_UNDO_BYTES,
                "layout change exceeds redo budget"
            );
            replacements.push((index, next));
        }
        self.push_undo();
        for (i, slide) in replacements {
            self.slides[i] = slide;
        }
        self.trim_history();
        Ok(())
    }
}

impl EditableSlide {
    fn apply_template(&mut self, template: Self) -> Result<()> {
        if self.inherits_background {
            self.background_fill = template.background_fill;
            self.background = template.background;
        }
        self.layout = template.layout;
        self.title_layout = template.title_layout;
        let mut sources: Vec<_> = self.elements.iter().map(SlideElement::slot).collect();
        let mut added = vec![];
        let mut moved = vec![];
        for mut slot in template.elements {
            let Some(mut binding) = slot.slot() else {
                continue;
            };
            binding.changed = true;
            if slot.origin.get().is_some() {
                binding.inherited = Some(slot.bounds);
            }
            let candidate = sources
                .iter()
                .enumerate()
                .filter_map(|(i, source)| {
                    let source = source.as_ref()?;
                    let kind = &self.elements[i].kind;
                    let score = match (source.role(), binding.role()) {
                        (a, b) if a == b => 0,
                        (_, "pic") if matches!(kind, ElementKind::Image { .. }) => 1,
                        (_, "tbl") if matches!(kind, ElementKind::Table { .. }) => 1,
                        ("pic" | "tbl" | "chart" | "dgm" | "media", "body") => 1,
                        ("body", "subTitle") if matches!(kind, ElementKind::Shape { .. }) => 2,
                        ("subTitle", "body") => 2,
                        ("subTitle", "heading") | ("heading", "subTitle") => 1,
                        _ => return None,
                    };
                    Some((
                        (
                            score,
                            source.detached,
                            binding.inherited.is_some() && source.attrs != binding.attrs,
                        ),
                        i,
                    ))
                })
                .min();
            if let Some((_, i)) = candidate {
                sources[i] = None;
                let el = &mut self.elements[i];
                if let Some(table) = el.fitted_table(slot.bounds)? {
                    *el = table;
                } else {
                    el.bounds = slot.bounds;
                }
                moved.push(el.id);
                el.title = slot.title;
                el.starter = slot.starter;
                el.binding = Some(binding);
            } else {
                slot.binding = Some(binding);
                added.push(slot);
            }
        }
        for (el, source) in self.elements.iter_mut().zip(sources) {
            if let Some(mut binding) = source {
                binding.detached = true;
                binding.changed = true;
                el.binding = Some(binding);
                el.starter = None;
                el.title = false;
            }
        }
        ensure!(
            self.elements.len() + added.len() <= MAX_ELEMENTS_PER_SLIDE,
            "too many slide elements"
        );
        // Keep the title first in reading order, and new prompts behind
        // unmatched objects so the user's existing content stays selectable.
        let first = usize::from(self.elements.first().is_some_and(|el| el.title));
        self.elements.splice(first..first, added);
        self.fit_paint_order();
        self.follow(&moved);
        Ok(())
    }
}

/// Say in the logs what changed in a design: a kind and a count, and no names.
fn report_design(path: &str, before: &[MasterDesign], after: &[MasterDesign]) {
    let objects = |all: &[MasterDesign]| {
        all.iter()
            .find(|d| d.path == path)
            .map(|d| {
                d.objects
                    .iter()
                    .map(|o| (o.id, o.kind.clone(), o.bounds))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let (old, new) = (objects(before), objects(after));
    let known = |all: &[(u32, String, [f32; 4])], id: u32| all.iter().any(|(i, ..)| *i == id);
    let added = new.iter().find(|(id, ..)| !known(&old, *id));
    let removed = old.iter().find(|(id, ..)| !known(&new, *id));
    let moved = new.iter().find(|now| {
        old.iter()
            .any(|was| was.0 == now.0 && (&was.1, was.2) != (&now.1, now.2))
    });
    let (change, object) = match (added, removed, moved) {
        (Some(object), Some(_), _) => ("regroup", Some(object)),
        (Some(object), None, _) => ("add", Some(object)),
        (None, Some(object), _) => ("remove", Some(object)),
        (None, None, Some(object)) => ("move", Some(object)),
        _ => ("edit", None),
    };
    let kind = match object.map_or("", |(_, kind, _)| kind.as_str()) {
        "group" => "group",
        "table" => "table",
        "chart" => "chart",
        "frame" => "frame",
        "logo" => "picture",
        "rect" | "ellipse" | "roundRect" | "triangle" => "shape",
        "title" | "body" | "obj" | "subTitle" | "ftr" | "dt" | "sldNum" => "placeholder",
        "" => "design",
        _ => "object",
    };
    crate::diagnostics::Event::MasterObject {
        master_object_kind: kind,
        change,
        objects: new.len(),
    }
    .record();
}

impl DeckSession {
    /// The same graph that would be saved, including imported and unused designs.
    pub fn designs(&self) -> Result<Vec<MasterDesign>> {
        keep::design::list(&keep::assemble(self)?)
    }

    /// Re-resolve inherited geometry, theme and artwork through the ordinary reader.
    /// Nothing becomes visible until the whole transaction can be opened and saved.
    pub fn edit_design(&mut self, path: &str, edit: DesignEdit) -> Result<String> {
        let mut parts = self.design_parts()?;
        let before = keep::design::list(&parts)?;
        let paper = match &edit {
            DesignEdit::Background(text) => Background::of_design(text),
            _ => None,
        };
        let selected = keep::design::apply(&mut parts, path, edit, self.width)?;
        let after = keep::design::list(&parts)?;
        self.install_design(parts)?;
        if let Some((gradient_kind, stops)) = paper.as_ref().and_then(Background::gradient) {
            crate::diagnostics::Event::GradientFill {
                gradient_kind,
                stops,
                background: true,
            }
            .record();
        }
        self.designs_edited = true;
        report_design(path, &before, &after);
        Ok(selected)
    }

    /// The presentation as a file, with the designs that slides follow.
    fn design_parts(&self) -> Result<crate::Parts> {
        let macro_enabled = self
            .origin
            .as_ref()
            .and_then(crate::Deck::parts)
            .is_some_and(keep::macro_enabled);
        let mut parts = keep::build_for(self, &keep::Places::new(), macro_enabled)?.0;
        // A new deck's writer emits a white background even when the user has
        // never set one. Let those slides inherit before installing the graph.
        for (slide, page) in self.slides.iter().zip(keep::design::slides(&parts)?) {
            if slide.origin.get().is_none()
                && slide.layout.get().is_none()
                && slide.background_fill.is_none()
                && slide.background == [255; 4]
            {
                keep::design::inherit_background(&mut parts, &page)?;
            }
        }
        Ok(parts)
    }

    /// The objects of a master or a layout as the only slide of a presentation, where they
    /// can be moved, grouped and edited like any others.
    /// [`Self::set_design_sheet`] puts them back.
    pub fn design_sheet(&self, path: &str) -> Result<Self> {
        let sheet = keep::design::sheet(&self.design_parts()?, path)?;
        let deck = crate::from_parts(sheet)?;
        let (page, _) = Self::read(
            &deck,
            &|_| bail!("a design that cannot be edited"),
            keep::Import::Package,
        )?;
        ensure!(
            page.origin.is_some() && page.slides.len() == 1,
            "incomplete design"
        );
        Ok(page)
    }

    /// Give a master or a layout the objects of a page that [`Self::design_sheet`] made of
    /// it. All slides that follow it show them, as one undoable edit.
    pub fn set_design_sheet(&mut self, path: &str, sheet: &Self) -> Result<()> {
        ensure!(sheet.slides.len() == 1, "not a design");
        let mut parts = self.design_parts()?;
        let before = keep::design::list(&parts)?;
        let page = keep::assemble(sheet)?;
        if !keep::design::from_sheet(&mut parts, path, &page)? {
            return Ok(());
        }
        let after = keep::design::list(&parts)?;
        self.install_design(parts)?;
        self.designs_edited = true;
        report_design(path, &before, &after);
        Ok(())
    }

    // Both master edits and theme changes rebuild the package. Preserve the
    // IDs used by the selection, sections and custom shows across either edit.
    pub(super) fn install_design(&mut self, parts: crate::Parts) -> Result<()> {
        let deck = crate::from_parts(parts)?;
        let (mut fresh, _) = Self::read(
            &deck,
            &|_| bail!("cannot flatten design edit"),
            keep::Import::Package,
        )?;
        ensure!(
            fresh.origin.is_some() && fresh.slides.len() == self.slides.len(),
            "incomplete design"
        );
        keep::assemble(&fresh)?;
        ensure!(
            self.estimate_snapshot_bytes() <= MAX_UNDO_BYTES
                && fresh.estimate_snapshot_bytes() <= MAX_UNDO_BYTES,
            "design exceeds undo limit"
        );
        let pages: HashMap<u64, u64> = fresh
            .slides
            .iter()
            .zip(&self.slides)
            .map(|(slide, old)| (slide.id, old.id))
            .collect();
        let mut next_id = self.next_id.max(fresh.next_id);
        for (slide, old) in fresh.slides.iter_mut().zip(&self.slides) {
            slide.id = old.id;
            slide.opened = old.opened;
            let mut ids = HashMap::with_capacity(slide.elements.len());
            for (i, el) in slide.elements.iter_mut().enumerate() {
                let id = old.elements.get(i).map_or(next_id, |prev| prev.id);
                next_id = next_id.max(id.saturating_add(1));
                ids.insert(std::mem::replace(&mut el.id, id), id);
            }
            // Effects, their triggers and zooms go on to name the same objects,
            // and zooms the same slides.
            slide.motion.remap(&ids);
            for zoom in &mut slide.motion.zooms {
                if let Some(id) = pages.get(&zoom.destination) {
                    zoom.destination = *id;
                }
            }
            slide.paint_order.clone_from(&old.paint_order);
            slide.fit_paint_order();
            slide.resolve_connections();
        }
        if let Some(parts) = fresh.origin.as_ref().and_then(crate::Deck::parts) {
            // Links between slides, too.
            keep::read_links(parts, &mut fresh.slides)?;
        }
        self.push_undo();
        self.next_id = next_id;
        self.slides = fresh.slides;
        self.origin = fresh.origin;
        self.group_origins = fresh.group_origins;
        Ok(())
    }
}

impl DeckSession {
    /// The presentation with the designs that an OpenDocument file has whole, for one
    /// where [`keep::design::saved`] found some.
    pub(super) fn restore_designs(&self, odp: &crate::Parts) -> Result<Self> {
        let mut plain = self.clone();
        for slide in &mut plain.slides {
            slide
                .elements
                .retain(|el| el.odp_node != Some(crate::odp::Object::Master));
        }
        let mut parts = keep::assemble(&plain)?;
        keep::design::restore(&mut parts, odp)?;
        let deck = crate::from_parts(parts)?;
        let (mut fresh, _) = Self::read(
            &deck,
            &|_| bail!("incomplete designs"),
            keep::Import::Package,
        )?;
        for (slide, old) in fresh.slides.iter_mut().zip(&plain.slides) {
            let old_ids = old.elements.iter().map(|el| el.id);
            let ids: HashMap<_, _> = old_ids.zip(slide.elements.iter().map(|el| el.id)).collect();
            slide.paint_order = arrange::renamed(&old.paint_order, |id| ids.get(&id).copied());
            slide.fit_paint_order();
        }
        // The file has these designs already, so a save over it leaves them as they are.
        fresh.source_format = self.source_format;
        fresh.theme = self.theme.clone().or(fresh.theme);
        Ok(fresh)
    }
}
