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
        let mut attrs = String::new();
        for key in ["type", "idx", "orient", "sz", "hasCustomPrompt"] {
            if let Some(value) = ph.attribute(key) {
                write!(attrs, r#" {key}="{}""#, escape(value))?;
            }
        }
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

impl DeckSession {
    /// The same graph that would be saved, including imported and unused designs.
    pub fn designs(&self) -> Result<Vec<MasterDesign>> {
        keep::design::list(&keep::assemble(self)?)
    }

    /// Re-resolve inherited geometry, theme and artwork through the ordinary reader.
    /// Nothing becomes visible until the whole transaction can be opened and saved.
    pub fn edit_design(&mut self, path: &str, edit: DesignEdit) -> Result<String> {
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
        let selected = keep::design::apply(&mut parts, path, edit, self.width)?;
        self.install_design(parts)?;
        self.designs_edited = true;
        Ok(selected)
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
        for (slide, old) in fresh.slides.iter_mut().zip(&self.slides) {
            slide.id = old.id;
            slide.opened = old.opened;
            for (el, prev) in slide.elements.iter_mut().zip(&old.elements) {
                el.id = prev.id;
            }
            slide.resolve_connections();
        }
        self.push_undo();
        self.next_id = self.next_id.max(fresh.next_id);
        self.slides = fresh.slides;
        self.origin = fresh.origin;
        self.group_origins = fresh.group_origins;
        Ok(())
    }
}

impl DeckSession {
    pub(super) fn restore_designs(&self, odp: &crate::Parts) -> Result<Option<Self>> {
        let Some(styles) = odp.get("styles.xml") else {
            return Ok(None);
        };
        if !std::str::from_utf8(styles)?.contains("urn:shara2e7:design:1") {
            return Ok(None);
        }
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
        fresh.designs_edited = true;
        Ok(Some(fresh))
    }
}
