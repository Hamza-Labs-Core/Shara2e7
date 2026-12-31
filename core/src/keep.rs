// SPDX-License-Identifier: MPL-2.0
//! Saving into the presentation a session was opened from. What was not
//! edited is written back as it was, and an edit changes only its own part of
//! an object, so that the rest of the file survives.
pub(crate) mod comments;
mod content;
mod embedded;
mod guides;
pub(crate) mod media;
pub(crate) mod notes;
mod package;
pub(crate) use package::design;
mod patch;
pub(crate) mod show;
mod slide;
mod styles;
mod timing;
mod worn;
mod zoom;

use crate::{
    Box2, Deck, Element, Parts,
    edit::{DeckSession, ElementKind},
    loss::LossKind,
    paint::Theme,
};
use anyhow::{Context, Result};
use package::{Copies, Package, Rel, office};
use std::{
    collections::HashSet,
    fmt,
    ops::Range,
    sync::{Arc, OnceLock},
};

pub(crate) use content::{frame, placed};

pub(crate) const DIRECTION_NS: &str = "urn:shara2e7:slide-direction";

pub(crate) fn layout_direction(root: crate::N) -> Option<bool> {
    root.child("extLst")
        .children()
        .flat_map(|ext| ext.children())
        .find(|n| n.has_tag_name((DIRECTION_NS, "layoutDirection")))
        .map(|n| n.yes("rtl"))
}
pub(crate) use guides::guides;
pub(crate) use notes::{
    direction,
    languages::{self, Languages},
    spoken,
};
pub(crate) use package::{
    NS_A, NS_P, NS_R, PRESENTATION, macro_enabled, manifest_for, parse, relations,
};
pub(crate) use patch::{Patch, escape, escape_attr};
pub(crate) use slide::{read_links, same_texts};
pub(crate) use worn::{Worn, line_of_theme, worn};

/// Where something of a session comes from. It is no part of what a person
/// sees, so two objects that look the same are equal.
pub(crate) struct Origin<T>(Option<Arc<T>>);

impl<T> Origin<T> {
    pub(crate) fn of(value: T) -> Self {
        Self(Some(Arc::new(value)))
    }

    pub(crate) fn get(&self) -> Option<&T> {
        self.0.as_deref()
    }
}

impl<T> Default for Origin<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T> Clone for Origin<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> PartialEq for Origin<T> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl<T> fmt::Debug for Origin<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_some() { "kept" } else { "new" })
    }
}

/// The theme a part goes by, read once.
#[derive(Default)]
pub(crate) struct ThemeCell(OnceLock<Option<Theme>>);

impl ThemeCell {
    pub(crate) fn get(&self, read: impl FnOnce() -> Option<Theme>) -> Option<Theme> {
        self.0.get_or_init(read).clone()
    }
}

/// A slide as it was opened.
pub(crate) struct SlideOrigin {
    pub(crate) effects: show::Effects,
    pub(crate) comments: OnceLock<Vec<crate::edit::Comment>>,
    pub(crate) theme: ThemeCell,
    pub(crate) deck: Deck,
    pub(crate) path: String,
    pub(crate) hidden: bool,
    pub(crate) background: [u8; 4],
    pub(crate) background_fill: Option<crate::edit::Background>,
    pub(crate) hide_master_graphics: bool,
    pub(crate) notes: String,
    /// The languages of the notes.
    pub(crate) languages: Languages,
    /// The language of new text in this presentation.
    pub(crate) language: Option<Arc<str>>,
}

/// The layout a slide goes by.
pub(crate) struct Layout {
    pub(crate) theme: ThemeCell,
    pub(crate) deck: Deck,
    pub(crate) path: String,
    pub(crate) background: [u8; 4],
    /// The colour of text on it.
    pub(crate) ink: [u8; 4],
}

/// An object as it was opened: its XML, and what the session read from it.
pub(crate) struct ElementOrigin {
    pub(crate) clip: Option<std::sync::Arc<crate::edit::media::Clip>>,
    pub(crate) has_3d: bool,
    pub(crate) preserved_effect: bool,
    pub(crate) linear_fill: bool,
    pub(crate) picture_fill: bool,
    pub(crate) deck: Deck,
    pub(crate) path: String,
    pub(crate) range: Range<usize>,
    pub(crate) bounds: Box2,
    pub(crate) rotation_deg: f32,
    pub(crate) flip: crate::edit::Flip,
    pub(crate) text_frame: crate::edit::TextFrame,
    pub(crate) kind: ElementKind,
    /// Its numbers are those of a group around it, not of the slide.
    pub(crate) inside: bool,
    pub(crate) placeholder: bool,
    pub(crate) number_slot: bool,
    /// Its number on the slide.
    pub(crate) number: String,
    /// What the start and the end of a connector hold on to: the number of the
    /// object, and which of its joints.
    pub(crate) holds: [Option<(String, usize)>; 2],
    /// The file does not want its form changed, or its handles used.
    pub(crate) one_form: bool,
    pub(crate) no_handles: bool,
}

/// A group as it was opened.
#[derive(Debug)]
pub(crate) struct GroupOrigin {
    pub(crate) deck: Deck,
    pub(crate) path: String,
    pub(crate) range: Range<usize>,
    /// Where its objects start, and how many groups inside of it they are in.
    pub(crate) members: Vec<(usize, usize)>,
}

/// Something an edit has taken away without anybody asking for it.
pub(crate) struct Lost {
    pub(crate) kind: LossKind,
    /// The slide it was on, by its place.
    pub(crate) slide: Option<usize>,
    /// Which one it is, among others of its kind.
    pub(crate) what: String,
}

fn mentions(part: &[u8], what: &[u8]) -> bool {
    part.windows(what.len()).any(|bytes| bytes == what)
}

/// What a save would lose because of the edits. It is only known once the
/// file is put together, which is done when there is something to lose.
pub(crate) fn lost(session: &DeckSession) -> Vec<Lost> {
    let base = session.origin.as_ref();
    let sources = || {
        session.slides().iter().flat_map(|slide| {
            let own = slide.origin.get().map(|o| (&o.deck, o.path.as_str()));
            let objects = slide.elements.iter().filter_map(|el| el.origin.get());
            own.into_iter()
                .chain(objects.map(|o| (&o.deck, o.path.as_str())))
        })
    };
    // What comes from another presentation leaves things behind there.
    let foreign = || sources().any(|(deck, _)| base.map(Deck::key) != Some(deck.key()));
    let at_risk = || {
        // A rewrite may discard timing extensions even without a shape target.
        if session
            .slides()
            .iter()
            .any(|s| s.motion.changed_effects && s.origin.get().is_some())
        {
            return true;
        }
        let paths: HashSet<&str> = sources().map(|(_, path)| path).collect();
        base.and_then(Deck::parts).is_some_and(|parts| {
            let mut slides = paths.into_iter().filter_map(|path| parts.get(path));
            // Animations are for certain objects, fields and links for text.
            let marks: [&[u8]; 4] = [b"spTgt", b"inkTgt", b":fld", b"hlinkClick"];
            slides.any(|part| marks.iter().any(|mark| mentions(part, mark)))
        })
    };
    let range = || {
        let parts = base.and_then(Deck::parts);
        let settings =
            parts.and_then(|parts| parts.get(&lead(parts, package::PRESENTATION, "presProps")?));
        settings.is_some_and(|part| mentions(part, b"sldRg"))
    };
    // Notes can have fields too, and edited ones can lose them.
    let noted = || {
        let mut slides = session.slides().iter();
        slides.any(|slide| slide.origin.get().is_some_and(|o| o.notes != slide.notes))
    };
    // A title that is an ordinary text box now takes along what its layout says.
    let loose = || {
        session.slides().iter().any(|slide| {
            let own = slide.origin.get().map(|o| o.path.as_str());
            let mut seen = HashSet::new();
            let mut objects = slide
                .elements
                .iter()
                .filter_map(|el| Some((el, el.origin.get()?)))
                .filter(|(_, o)| o.placeholder);
            objects.any(|(el, o)| {
                !el.groups.is_empty() || own != Some(&o.path) || !seen.insert(o.range.start)
            })
        })
    };
    // A table that keeps its look in another design needs its style.
    let dressed = || {
        let mut objects = session.slides().iter().flat_map(|slide| &slide.elements);
        objects.any(|el| el.keep_look && el.origin.get().is_some())
    };
    if !foreign() && !at_risk() && !range() && !dressed() && !loose() && !noted() {
        return vec![];
    }
    // What can't be put together can't be saved either, and the save says so.
    build(session, &Places::new()).map_or(vec![], |(_, lost)| lost)
}

/// The parts of the presentation as it would be saved now.
pub(crate) fn assemble(session: &DeckSession) -> Result<Parts> {
    Ok(build(session, &Places::new())?.0)
}

/// Slides of opened presentations: which one, and the part.
pub(crate) type Places = HashSet<(usize, String)>;

/// Where the slides of a session come from.
pub(crate) fn places(session: &DeckSession) -> Places {
    let origins = session.slides().iter().filter_map(|s| s.origin.get());
    origins.map(|o| (o.deck.key(), o.path.clone())).collect()
}

/// What leads to a slide of the opened file, and no longer does when another
/// slide is there instead.
pub(crate) fn leading_to(session: &DeckSession, path: &str) -> Vec<LossKind> {
    let Some(deck) = &session.origin else {
        return vec![];
    };
    let Some(parts) = deck.parts() else {
        return vec![];
    };
    let to = |from: &str| -> Vec<String> {
        let rels = relations(parts, from).unwrap_or_default();
        rels.into_iter()
            .filter(|rel| package::role(&rel.kind) == "slide" && rel.part.as_deref() == Some(path))
            .map(|rel| rel.id)
            .collect()
    };
    let mut out = vec![];
    let ids = to(package::PRESENTATION);
    let shown = parse(parts, package::PRESENTATION).is_ok_and(|doc| {
        doc.descendants()
            .filter(|n| n.tag() == "custShowLst")
            .flat_map(|n| n.descendants())
            .any(|n| package::rel_ids(n).any(|(_, id)| ids.iter().any(|known| known == id)))
    });
    if shown {
        out.push(LossKind::CustomShows);
    }
    let linked = session
        .slides()
        .iter()
        .filter_map(|slide| slide.origin.get())
        .any(|o| o.deck.key() == deck.key() && o.path != path && !to(&o.path).is_empty());
    if linked {
        out.push(LossKind::Links);
    }
    out
}

/// The parts of a presentation, and what its edits have taken away. `away` has
/// the slides that were left behind when these were copied.
pub(crate) fn build(session: &DeckSession, away: &Places) -> Result<(Parts, Vec<Lost>)> {
    build_for(session, away, false)
}

pub(crate) fn build_for(
    session: &DeckSession,
    away: &Places,
    pptm: bool,
) -> Result<(Parts, Vec<Lost>)> {
    let opened = session.origin.as_ref();
    let parts = match opened.and_then(Deck::parts) {
        Some(parts) => parts.clone(),
        None => crate::write::blank_parts(session.width(), session.height()),
    };
    let mut parts = parts;
    let doc = parse(&parts, PRESENTATION)?;
    let root = doc.root_element();
    let size = root.child("sldSz");
    let xml = doc.input_text();
    let mut patch = Patch::new(xml);
    let (cx, cy) = (
        crate::write::px_to_emu(session.width()),
        crate::write::px_to_emu(session.height()),
    );
    if size.is_element()
        && ((size.px("cx") - session.width()).abs() > 0.001
            || (size.px("cy") - session.height()).abs() > 0.001)
    {
        patch.attr(size, "cx", Some(&cx.to_string()));
        patch.attr(size, "cy", Some(&cy.to_string()));
        patch.attr(size, "type", None);
    }
    if session.slides().iter().all(|s| s.skip_title) {
        patch.attr(root, "showSpecialPlsOnTitleSld", Some("0"));
    } else if matches!(root.a("showSpecialPlsOnTitleSld"), "false" | "0") {
        patch.attr(root, "showSpecialPlsOnTitleSld", None);
    }
    if !patch.is_empty() {
        let updated = patch.finish(0..xml.len());
        parts.insert(PRESENTATION.into(), updated.into_bytes().into());
    }
    let default = relations(&parts, package::PRESENTATION)?;
    let mut package = Package::new(opened.map(Deck::key), parts)?;
    let layout = slide::blank_layout(&package.parts, &default)?;

    package.away = away.clone();
    package.shows = session.changed_shows();

    // The oldest of equal slides is the one of the file, wherever it is now.
    // The others are copies.
    let slides = session.slides();
    let mut by_age: Vec<usize> = (0..slides.len()).collect();
    by_age.sort_by_key(|i| slides[*i].id);
    let mut paths = vec![None; slides.len()];
    for i in &by_age {
        if let Some(o) = slides[*i].origin.get()
            && package.is_base(&o.deck)
            && package.live.insert(o.path.clone())
        {
            paths[*i] = Some(o.path.clone());
        }
    }
    let mut names = vec![];
    for path in paths {
        let name = path.clone().unwrap_or_else(|| {
            let name = package.free("ppt/slides/slide1.xml");
            package.live.insert(name.clone());
            name
        });
        names.push((name, path.is_some()));
    }
    for i in by_age {
        if let Some(o) = slides[i].origin.get() {
            let from = (o.deck.key(), o.path.clone());
            let here = names[i].0.clone();
            package.sites.entry(from).or_insert(here);
        }
    }
    let mut zoom_maps = Vec::new();
    for (i, (slide, (name, own))) in session.slides().iter().zip(&names).enumerate() {
        package.slide = Some(i);
        zoom_maps.push(slide::write(
            session,
            slide,
            name,
            *own,
            &layout,
            &mut package,
            &names,
        )?);
    }
    let names: Vec<_> = names.into_iter().map(|(name, _)| name).collect();
    let moved = slides.iter().zip(&names).filter(|(slide, _)| slide.moved);
    package.moved = moved.map(|(_, name)| name.clone()).collect();
    if session.sections.edited {
        package.edited_sections = Some(session.sections());
    }
    guides::write(&mut package, &session.guides)?;
    let follow = show::write(&mut package, &session.show)?;
    let (mut parts, lost) = package.close(session, &names, follow, session.first_number, pptm)?;
    if session.origin.is_none()
        && let Some(theme) = &session.theme
    {
        theme.apply(&mut parts, crate::edit::themes::Change::Restore)?;
    }
    zoom::write(&mut parts, session, &names, &zoom_maps)?;
    Ok((parts, lost))
}

/// The layout of `deck` that is most like the one at `path` of another
/// presentation: by its kind, its name, or a blank one.
pub(crate) fn similar_layout(deck: &Deck, other: &Deck, path: &str) -> Result<Option<Layout>> {
    let (Some(parts), Some(theirs)) = (deck.parts(), other.parts()) else {
        return Ok(None);
    };
    let (kind, name) = slide::layout_name(theirs, path)?;
    let rels = relations(parts, package::PRESENTATION)?;
    let mut best: Option<(u8, String)> = None;
    for path in slide::layouts(parts, &rels)? {
        let (k, n) = slide::layout_name(parts, &path)?;
        let score = if !name.is_empty() && n == name && k == kind {
            4
        } else if !kind.is_empty() && k == kind {
            3
        } else if !name.is_empty() && n == name {
            2
        } else {
            u8::from(k == "blank")
        };
        if best.as_ref().is_none_or(|(known, _)| score > *known) {
            best = Some((score, path));
        }
    }
    best.map(|(_, path)| crate::ppt::layout(deck, &path))
        .transpose()
}

/// A presentation with no master can still supply complete slide XML
/// and relationships to the writer's blank presentation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Import {
    Package,
    Slides,
    Objects,
    /// The objects of an OpenDocument file whose designs are put back after that.
    Designs,
}

pub(crate) fn source(deck: &Deck) -> Result<Import> {
    let parts = deck.parts().context("not a PowerPoint presentation")?;
    let rels = relations(parts, package::PRESENTATION)?;
    Package::new(Some(deck.key()), parts.clone())?;
    if rels
        .iter()
        .all(|rel| package::role(&rel.kind) != "slideMaster")
    {
        return Ok(Import::Slides);
    }
    slide::blank_layout(parts, &rels)?;
    Ok(Import::Package)
}

/// Keep the order of the file, including layouts no slide uses yet.
pub(crate) fn layout_paths(deck: &Deck) -> Result<Vec<String>> {
    let parts = deck.parts().context("missing presentation")?;
    slide::layouts(parts, &relations(parts, PRESENTATION)?)
}

pub(crate) fn layout_label(deck: &Deck, path: &str) -> Result<String> {
    let (kind, name) = slide::layout_name(deck.parts().context("missing presentation")?, path)?;
    Ok(if name.trim().is_empty() { kind } else { name })
}

/// The layout of one of these kinds, best first, that belongs with `near`.
pub(crate) fn layout_beside(near: &Layout, kinds: &[&str]) -> Result<Option<Layout>> {
    let Some(parts) = near.deck.parts() else {
        return Ok(None);
    };
    let mut own = vec![];
    if let Some(master) = lead(parts, &near.path, "slideMaster") {
        for rel in relations(parts, &master)? {
            if let Some(path) = rel.part.filter(|path| parts.contains_key(path))
                && package::role(&rel.kind) == "slideLayout"
            {
                own.push((slide::layout_name(parts, &path)?.0, path));
            }
        }
    }
    let best = kinds
        .iter()
        .chain(&["blank"])
        .find_map(|kind| own.iter().find(|(known, _)| known == kind));
    let path = best.map_or(&near.path, |(_, path)| path);
    crate::ppt::layout(&near.deck, path).map(Some)
}

/// A layout of the presentations in use that is the same as this one.
pub(crate) fn known_layout(decks: &[Deck], layout: &Layout) -> Result<Option<Layout>> {
    for deck in decks {
        let Some(parts) = deck.parts() else { continue };
        let rels = relations(parts, package::PRESENTATION)?;
        for path in slide::layouts(parts, &rels)? {
            if same_design((deck, &path), (&layout.deck, &layout.path)) {
                return crate::ppt::layout(deck, &path).map(Some);
            }
        }
    }
    Ok(None)
}

/// Whether a layout is the one this app makes for new presentations. Its
/// colours are written out with every object.
pub(crate) fn generated(layout: &Layout) -> bool {
    let theme = || {
        let parts = layout.deck.parts()?;
        let master = lead(parts, &layout.path, "slideMaster")?;
        parts.get(&lead(parts, &master, "theme")?)
    };
    theme().is_some_and(|theme| **theme == *crate::write::build_theme_xml().as_bytes())
}

/// Whether a part is a master for notes that this app has made.
pub(crate) fn is_own_notes_master(part: &[u8]) -> bool {
    package::notes_master_xml().as_bytes() == part
}

/// Whether two slides have the same layout, master and theme.
pub(crate) fn same_design(a: (&Deck, &str), b: (&Deck, &str)) -> bool {
    if a.0.key() == b.0.key() && a.1 == b.1 {
        return true;
    }
    let chain = |(deck, path): (&Deck, &str)| -> Option<Vec<Arc<[u8]>>> {
        let parts = deck.parts()?;
        let master = lead(parts, path, "slideMaster")?;
        let theme = lead(parts, &master, "theme")?;
        [path, &master, &theme]
            .into_iter()
            .map(|path| parts.get(path).cloned())
            .collect()
    };
    match (chain(a), chain(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// Whether two layouts belong to one master.
pub(crate) fn same_master(a: &Layout, b: &Layout) -> bool {
    let master = |layout: &Layout| lead(layout.deck.parts()?, &layout.path, "slideMaster");
    a.deck.key() == b.deck.key() && master(a).is_some() && master(a) == master(b)
}

/// The part of this role that `path` leads to.
pub(crate) fn lead(parts: &Parts, path: &str, role: &str) -> Option<String> {
    relations(parts, path)
        .ok()?
        .into_iter()
        .find(|rel| package::role(&rel.kind) == role)?
        .part
}

fn link(id: String, role: &str, part: String) -> Rel {
    Rel {
        id,
        kind: match role {
            "chartEx" => crate::chart::RELATION.to_owned(),
            "diagramDrawing" => crate::diagram::DRAWING_RELATION.to_owned(),
            _ => office(role),
        },
        target: String::new(),
        external: false,
        part: Some(part),
    }
}
