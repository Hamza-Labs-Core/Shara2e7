// SPDX-License-Identifier: MPL-2.0
//! The parts of a presentation while it is put together: those of the file it
//! was opened from, new ones, and those that come with slides and objects of
//! other presentations.
pub(crate) mod design;
use super::{
    Lost,
    patch::{Patch, escape},
};
use crate::{Deck, Element, N, Parts, loss::LossKind, resolve};
use anyhow::{Context, Result, ensure};
use roxmltree::{Document, Node};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet, hash_map::Entry},
    fmt::Write as _,
    rc::Rc,
    sync::Arc,
};

pub(crate) const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub(crate) const NS_P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
pub(crate) const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NS_CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const NS_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(crate) const PRESENTATION: &str = "ppt/presentation.xml";
const TYPES: &str = "[Content_Types].xml";
const MAIN_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
const PPTM_TYPE: &str = "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml";

/// Return a replacement manifest only when the requested main type changes.
pub(crate) fn manifest_for(
    parts: &Parts,
    format: crate::write::PowerPointFormat,
) -> Result<Option<String>> {
    use crate::write::PowerPointFormat::*;
    let kind = match format {
        Presentation => MAIN_TYPE,
        Show => "application/vnd.openxmlformats-officedocument.presentationml.slideshow.main+xml",
        Template => {
            "application/vnd.openxmlformats-officedocument.presentationml.template.main+xml"
        }
        MacroEnabled => PPTM_TYPE,
    };
    let mut types = Types::read(parts)?;
    if types.of(PRESENTATION).is_some_and(|value| value == kind) {
        return Ok(None);
    }
    types.set(PRESENTATION, kind);
    Ok(Some(types.xml()))
}

pub(crate) fn macro_enabled(parts: &Parts) -> bool {
    Types::read(parts).is_ok_and(|types| types.of(PRESENTATION).is_some_and(|t| t == PPTM_TYPE))
}

/// The most a part may lead to other parts, one after another.
const MAX_CHAIN: usize = 24;

pub(crate) fn parse<'a>(parts: &'a Parts, path: &str) -> Result<Document<'a>> {
    let bytes = parts
        .get(path)
        .with_context(|| format!("missing part {path}"))?;
    Ok(Document::parse_with_options(
        std::str::from_utf8(bytes)?,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 100_000,
            ..Default::default()
        },
    )?)
}

/// The end of a relationship type, which says what the part is.
pub(super) fn role(kind: &str) -> &str {
    kind.rsplit('/').next().unwrap_or("")
}

pub(super) fn office(role: &str) -> String {
    format!("{NS_R}/{role}")
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Rel {
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) target: String,
    pub(super) external: bool,
    /// The part of the package this leads to.
    pub(super) part: Option<String>,
}

/// How many there are of each.
fn counted(rels: &[Rel]) -> HashMap<&Rel, usize> {
    let mut counts = HashMap::with_capacity(rels.len());
    for rel in rels {
        *counts.entry(rel).or_default() += 1;
    }
    counts
}

fn rels_path(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{path}.rels"),
    }
}

pub(crate) fn relations(parts: &Parts, path: &str) -> Result<Vec<Rel>> {
    let rels = rels_path(path);
    if !parts.contains_key(&rels) {
        return Ok(vec![]);
    }
    let doc = parse(parts, &rels)?;
    let nodes = doc.root_element().children();
    Ok(nodes
        .filter(|n| n.tag() == "Relationship")
        .map(|n| {
            let target = n.a("Target");
            let external = n.a("TargetMode") == "External";
            let file = target.split('#').next().unwrap_or(target);
            Rel {
                id: n.a("Id").into(),
                kind: n.a("Type").into(),
                target: target.into(),
                external,
                part: (!external && !file.is_empty())
                    .then(|| resolve(path, file))
                    .flatten(),
            }
        })
        .collect())
}

/// The links to the pictures of diagrams that the outlines among `rels` name: only an
/// outline says which one is its own. Also whether an outline does not say it.
pub(super) fn drawn(parts: &Parts, rels: &[Rel]) -> (HashSet<String>, bool) {
    let (mut named, mut silent) = (HashSet::new(), false);
    for rel in rels.iter().filter(|rel| role(&rel.kind) == "diagramData") {
        let doc = rel.part.as_ref().and_then(|part| parse(parts, part).ok());
        let id = doc
            .as_ref()
            .map_or("", |doc| crate::diagram::drawing_id(doc.root_element()));
        if id.is_empty() {
            silent = true;
        } else {
            named.insert(id.to_owned());
        }
    }
    (named, silent)
}

/// Leave out the pictures of the diagrams that are gone. `before` has the pictures that
/// were named when all of them were there.
pub(super) fn keep_drawn(parts: &Parts, before: &HashSet<String>, rels: &mut Vec<Rel>) {
    let (named, silent) = drawn(parts, rels);
    rels.retain(|rel| {
        role(&rel.kind) != "diagramDrawing"
            || named.contains(&rel.id)
            || (silent && !before.contains(&rel.id))
    });
}

/// The target of a relationship, as seen from the part that has it.
fn relative(from: &str, to: &str) -> String {
    let from: Vec<_> = from.split('/').collect();
    let to: Vec<_> = to.split('/').collect();
    let dirs = from.len() - 1;
    let same = (0..dirs.min(to.len() - 1))
        .take_while(|i| from[*i] == to[*i])
        .count();
    let mut out = "../".repeat(dirs - same);
    out.push_str(&to[same..].join("/"));
    out
}

fn rels_xml(from: &str, rels: &[Rel]) -> String {
    let mut s = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="{NS_REL}">"#
    );
    for rel in rels {
        let target = match &rel.part {
            Some(part) => relative(from, part),
            None => rel.target.clone(),
        };
        let _ = write!(
            s,
            r#"<Relationship Id="{}" Type="{}" Target="{}""#,
            escape(&rel.id),
            escape(&rel.kind),
            escape(&target)
        );
        if rel.external {
            s.push_str(r#" TargetMode="External""#);
        }
        s.push_str("/>");
    }
    s.push_str("</Relationships>");
    s
}

#[derive(Default, Clone, PartialEq)]
struct Types {
    defaults: BTreeMap<String, String>,
    parts: BTreeMap<String, String>,
}

impl Types {
    fn read(parts: &Parts) -> Result<Self> {
        let doc = parse(parts, TYPES)?;
        let mut types = Self::default();
        for n in doc.root_element().children() {
            let kind = n.a("ContentType").to_owned();
            match n.tag() {
                "Default" => {
                    types
                        .defaults
                        .insert(n.a("Extension").to_ascii_lowercase(), kind);
                }
                "Override" => {
                    let part = n.a("PartName").trim_start_matches('/');
                    types.parts.insert(part.into(), kind);
                }
                _ => {}
            }
        }
        Ok(types)
    }

    fn default_of(&self, path: &str) -> Option<&String> {
        let (_, extension) = path.rsplit('/').next()?.rsplit_once('.')?;
        self.defaults.get(&extension.to_ascii_lowercase())
    }

    fn of(&self, path: &str) -> Option<&String> {
        self.parts.get(path).or_else(|| self.default_of(path))
    }

    fn set(&mut self, path: &str, kind: &str) {
        if self.of(path).is_some_and(|known| known == kind) {
            return;
        }
        let extension = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
        match extension {
            Some(extension) if extension != "xml" && !self.defaults.contains_key(&extension) => {
                self.defaults.insert(extension, kind.into());
            }
            _ => {
                self.parts.insert(path.into(), kind.into());
            }
        }
    }

    fn xml(&self) -> String {
        let mut s = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="{NS_CT}">"#
        );
        for (extension, kind) in &self.defaults {
            let _ = write!(
                s,
                r#"<Default Extension="{}" ContentType="{}"/>"#,
                escape(extension),
                escape(kind)
            );
        }
        for (path, kind) in &self.parts {
            let _ = write!(
                s,
                r#"<Override PartName="/{}" ContentType="{}"/>"#,
                escape(path),
                escape(kind)
            );
        }
        s.push_str("</Types>");
        s
    }
}

/// Parts several slides may lead to. Others belong to the one that has them,
/// so a copy of a slide gets its own chart, for example.
fn shared(role: &str) -> bool {
    matches!(
        role,
        "slideLayout"
            | "slideMaster"
            | "theme"
            | "themeOverride"
            | "notesMaster"
            | "image"
            | "hdphoto"
            | "media"
            | "audio"
            | "video"
            | "font"
    )
}

/// What was copied for one slide or object.
pub(super) type Copies = HashMap<String, String>;

pub(super) struct Package<'a> {
    base: Option<usize>,
    pub(super) parts: Parts,
    types: Types,
    foreign_types: HashMap<usize, Types>,
    // Shared parts of other presentations, and where they are in this one.
    brought: HashMap<(usize, String), String>,
    docs: HashMap<(usize, String), Rc<Document<'a>>>,
    notes_master: Option<String>,
    /// The slides of the opened file that stay, by their part.
    pub(super) live: HashSet<String>,
    /// Where the slides of opened presentations are in this one.
    pub(super) sites: HashMap<(usize, String), String>,
    pub(super) away: super::Places,
    masters: Vec<String>,
    /// The numbers the table styles of other presentations have in this one, by
    /// the slide whose look they keep. None for those without a description. Also
    /// whether a picture in it stays behind.
    pub(super) styles: HashMap<(usize, String, String), (Option<String>, bool)>,
    /// The parts of the opened file nothing led to.
    loose: HashSet<String>,
    /// The slide that is being written, by its place.
    pub(super) slide: Option<usize>,
    pub(super) lost: Vec<Lost>,
    /// The slides somebody has moved, by their part.
    pub(super) moved: HashSet<String>,
    pub(super) shows: Option<Vec<crate::edit::CustomShow>>,
    pub(super) edited_sections: Option<Vec<crate::edit::Section>>,
    pub(super) remarks: Vec<super::comments::Remarks>,
    /// The number each kind of name was last given, to go on from there.
    numbers: RefCell<HashMap<String, usize>>,
}

fn reach(parts: &Parts) -> HashSet<String> {
    let mut seen = HashSet::new();
    let mut open = vec![String::new()];
    while let Some(path) = open.pop() {
        // A damaged list of relationships leads nowhere.
        for rel in relations(parts, &path).unwrap_or_default() {
            if let Some(part) = rel.part
                && parts.contains_key(&part)
                && seen.insert(part.clone())
            {
                open.push(part);
            }
        }
    }
    seen
}

impl<'a> Package<'a> {
    pub(super) fn new(base: Option<usize>, parts: Parts) -> Result<Self> {
        let types = Types::read(&parts)?;
        let reachable = reach(&parts);
        let loose = parts
            .keys()
            .filter(|path| !reachable.contains(*path))
            .cloned()
            .collect();
        let notes_master = relations(&parts, PRESENTATION)?
            .into_iter()
            .find(|rel| role(&rel.kind) == "notesMaster")
            .and_then(|rel| rel.part)
            .filter(|part| parts.contains_key(part));
        Ok(Self {
            base,
            parts,
            types,
            foreign_types: HashMap::new(),
            brought: HashMap::new(),
            docs: HashMap::new(),
            notes_master,
            live: HashSet::new(),
            sites: HashMap::new(),
            away: super::Places::new(),
            masters: vec![],
            styles: HashMap::new(),
            loose,
            slide: None,
            lost: vec![],
            moved: HashSet::new(),
            shows: None,
            edited_sections: None,
            remarks: vec![],
            numbers: Default::default(),
        })
    }

    /// An edit has taken away something nobody deleted.
    pub(super) fn lose(&mut self, kind: LossKind, what: String) {
        self.lost.push(Lost {
            kind,
            slide: self.slide,
            what,
        });
    }

    /// Whether something leads to a slide that nobody deleted, but that did not
    /// come along.
    pub(super) fn left_behind(&self, deck: &Deck, rel: &Rel) -> bool {
        role(&rel.kind) == "slide"
            && rel.part.as_ref().is_some_and(|part| {
                !self.is_base(deck) || self.away.contains(&(deck.key(), part.clone()))
            })
    }

    pub(super) fn is_base(&self, deck: &Deck) -> bool {
        self.base == Some(deck.key())
    }

    /// The XML of a part of an opened presentation, parsed once.
    pub(super) fn doc(&mut self, deck: &'a Deck, path: &str) -> Result<Rc<Document<'a>>> {
        let key = (deck.key(), path.to_owned());
        if let Some(doc) = self.docs.get(&key) {
            return Ok(doc.clone());
        }
        let parts = deck.parts().context("not a PowerPoint presentation")?;
        let doc = Rc::new(parse(parts, path)?);
        self.docs.insert(key, doc.clone());
        Ok(doc)
    }

    pub(super) fn write(&mut self, path: &str, xml: String, kind: &str) {
        self.parts.insert(path.into(), xml.into_bytes().into());
        self.types.set(path, kind);
    }

    pub(super) fn set_relations(&mut self, path: &str, rels: &[Rel]) -> Result<()> {
        // Their order says nothing, so the file keeps its own.
        let old = relations(&self.parts, path)?;
        if old.len() == rels.len() && counted(&old) == counted(rels) {
            return Ok(());
        }
        let xml = rels_xml(path, rels);
        self.parts.insert(rels_path(path), xml.into_bytes().into());
        Ok(())
    }

    /// A name like that of `path` that is not taken: slide3.xml, slide4.xml.
    pub(super) fn free(&self, path: &str) -> String {
        let (dir, file) = path.rsplit_once('/').map_or(("", path), |(d, f)| (d, f));
        let (stem, extension) = file.rsplit_once('.').unwrap_or((file, "bin"));
        let stem = stem.trim_end_matches(|c: char| c.is_ascii_digit());
        let slash = if dir.is_empty() { "" } else { "/" };
        let name = |n| format!("{dir}{slash}{stem}{n}.{extension}");
        let mut numbers = self.numbers.borrow_mut();
        let last = numbers
            .entry(format!("{dir}{slash}{stem}.{extension}"))
            .or_insert(1);
        while self.parts.contains_key(&name(*last)) || self.live.contains(&name(*last)) {
            *last += 1;
        }
        name(*last)
    }

    /// Each chart owns its editable data, even when two charts start alike.
    pub(super) fn workbook(&mut self, bytes: Vec<u8>) -> String {
        let path = self.free("ppt/embeddings/Microsoft_Excel_Worksheet1.xlsx");
        self.types.set(
            &path,
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        );
        self.parts.insert(path.clone(), bytes.into());
        path
    }
    pub(super) fn recording(&mut self, bytes: &Arc<[u8]>) -> String {
        let index = self.slide.unwrap_or(0) + 1;
        let mut path = format!("ppt/media/narration_slide{index}.wav");
        // A duplicate slide may still use the earlier take.
        if self.parts.contains_key(&path) {
            path = self.free(&path);
        }
        self.types.set(&path, "audio/wav");
        self.parts.insert(path.clone(), bytes.clone());
        path
    }

    pub(super) fn picture(&mut self, bytes: &Arc<[u8]>, extension: &str, kind: &str) -> String {
        if let Some(path) = self.same(bytes) {
            return path;
        }
        // Counted over all formats, as PowerPoint does.
        let taken = self.parts.keys().chain(&self.live).filter_map(|path| {
            let name = path.strip_prefix("ppt/media/image")?;
            name.split_once('.')?.0.parse::<u32>().ok()
        });
        let next = u64::from(taken.max().unwrap_or(0)) + 1;
        let path = format!("ppt/media/image{next}.{extension}");
        self.parts.insert(path.clone(), bytes.clone());
        self.types.set(&path, kind);
        path
    }

    fn same(&self, bytes: &Arc<[u8]>) -> Option<String> {
        self.parts
            .iter()
            .filter(|(path, _)| path.starts_with("ppt/media/"))
            .filter(|(_, known)| {
                Arc::ptr_eq(known, bytes) || known.len() == bytes.len() && known == &bytes
            })
            .map(|(path, _)| path)
            .min()
            .cloned()
    }

    /// Bring a part a slide or object leads to, and all it leads to itself.
    /// None when it has no place in this presentation.
    pub(super) fn place(
        &mut self,
        deck: &'a Deck,
        rel: &Rel,
        copies: &mut Copies,
    ) -> Result<Option<String>> {
        self.place_at(deck, rel, copies, 0)
    }

    fn place_at(
        &mut self,
        deck: &'a Deck,
        rel: &Rel,
        copies: &mut Copies,
        depth: usize,
    ) -> Result<Option<String>> {
        ensure!(depth < MAX_CHAIN, "too many linked parts");
        let Some(part) = &rel.part else {
            return Ok(None);
        };
        let from = deck.parts().context("not a PowerPoint presentation")?;
        let role = role(&rel.kind);
        let Some(bytes) = from.get(part) else {
            // The file has a relationship to nothing. It stays like that. A
            // link to a slide that is not there is like one to a deleted slide.
            let stays = self.is_base(deck) && role != "slide";
            return Ok(stays.then(|| part.clone()));
        };
        match role {
            "notesMaster" => return self.notes_master().map(Some),
            "slide" => {
                let site = || self.sites.get(&(deck.key(), part.clone()));
                return Ok(copies.get(part).or_else(site).cloned());
            }
            _ => {}
        }
        let shared = shared(role);
        if shared {
            if self.is_base(deck) {
                return Ok(Some(part.clone()));
            }
            if let Some(known) = self.brought.get(&(deck.key(), part.clone())) {
                return Ok(Some(known.clone()));
            }
            if role != "slideLayout"
                && role != "slideMaster"
                && role != "theme"
                && let Some(known) = self.same(bytes)
            {
                return Ok(Some(known));
            }
        } else if let Some(known) = copies.get(part) {
            return Ok(Some(known.clone()));
        }
        let path = self.free(part);
        self.parts.insert(path.clone(), bytes.clone());
        if shared {
            self.brought
                .insert((deck.key(), part.clone()), path.clone());
        } else {
            copies.insert(part.clone(), path.clone());
        }
        let kind = self.type_of(deck, part)?;
        if let Some(kind) = kind {
            self.types.set(&path, &kind);
        }
        let mut own = Copies::new();
        let copies = if shared { &mut own } else { copies };
        let mut rels = vec![];
        for mut inner in relations(from, part)? {
            if !inner.external {
                match self.place_at(deck, &inner, copies, depth + 1)? {
                    Some(part) => inner.part = Some(part),
                    None if inner.part.is_some() => continue,
                    None => {}
                }
            }
            rels.push(inner);
        }
        if !rels.is_empty() {
            self.set_relations(&path, &rels)?;
        }
        if !self.is_base(deck)
            && matches!(role, "slideMaster" | "slideLayout")
            && let Ok(xml) = std::str::from_utf8(bytes)
        {
            // They can have tables too.
            let dressed = self.dress_tables(xml.to_owned(), deck, None)?;
            if dressed != xml {
                self.parts.insert(path.clone(), dressed.into_bytes().into());
            }
        }
        if role == "slideMaster" {
            self.masters.push(path.clone());
        }
        Ok(Some(path))
    }

    fn type_of(&mut self, deck: &Deck, path: &str) -> Result<Option<String>> {
        if self.is_base(deck) {
            return Ok(self.types.of(path).cloned());
        }
        if let Entry::Vacant(types) = self.foreign_types.entry(deck.key()) {
            let parts = deck.parts().context("not a PowerPoint presentation")?;
            types.insert(Types::read(parts)?);
        }
        Ok(self.foreign_types[&deck.key()].of(path).cloned())
    }

    /// Notes need a master of their own.
    pub(super) fn notes_master(&mut self) -> Result<String> {
        if let Some(path) = &self.notes_master {
            return Ok(path.clone());
        }
        let path = self.free("ppt/notesMasters/notesMaster1.xml");
        self.write(
            &path,
            notes_master_xml(),
            "application/vnd.openxmlformats-officedocument.presentationml.notesMaster+xml",
        );
        let theme = self.free("ppt/theme/theme1.xml");
        self.write(
            &theme,
            crate::write::build_theme_xml(),
            "application/vnd.openxmlformats-officedocument.theme+xml",
        );
        self.set_relations(
            &path,
            &[Rel {
                id: "rId1".into(),
                kind: office("theme"),
                target: String::new(),
                external: false,
                part: Some(theme),
            }],
        )?;
        self.notes_master = Some(path.clone());
        Ok(path)
    }

    /// Write the list of slides, and take away what no longer belongs to the
    /// presentation. `slides` has the parts in their order.
    pub(super) fn close(
        mut self,
        session: &crate::edit::DeckSession,
        slides: &[String],
        follow: bool,
        first_number: i64,
        pptm: bool,
    ) -> Result<(Parts, Vec<Lost>)> {
        self.slide = None;
        if follow {
            self.show_range(slides)?;
        }
        let masters = self.number_masters()?;
        let mut rels = relations(&self.parts, PRESENTATION)?;
        let xml = {
            let doc = parse(&self.parts, PRESENTATION)?;
            self.presentation(&doc, &mut rels, slides, &masters, first_number)?
        };
        if let Some(xml) = xml {
            self.parts
                .insert(PRESENTATION.into(), xml.into_bytes().into());
        }
        if pptm {
            ensure!(
                self.types.of(PRESENTATION).is_some_and(|t| t == PPTM_TYPE),
                "missing macro-enabled source"
            );
        } else {
            rels.retain(|rel| role(&rel.kind) != "vbaProject");
            self.types.set(PRESENTATION, MAIN_TYPE);
        }
        self.set_relations(PRESENTATION, &rels)?;
        // A signature is for the file as it was.
        let mut root = relations(&self.parts, "")?;
        root.retain(|rel| !rel.kind.contains("/digital-signature/"));
        self.set_relations("", &root)?;
        super::comments::write_changes(&mut self, session, slides)?;
        let remarks = std::mem::take(&mut self.remarks);
        super::comments::fit(&mut self, remarks)?;

        let reachable = reach(&self.parts);
        // Parts nothing led to in the opened file stay as they are. Those copied for
        // an object that was deleted do not.
        let gone: Vec<_> = self
            .parts
            .keys()
            .filter(|part| !reachable.contains(*part) && !self.loose.contains(*part))
            .filter(|part| *part != TYPES && !part.ends_with(".rels"))
            .cloned()
            .collect();
        for part in gone {
            self.parts.remove(&part);
            self.parts.remove(&rels_path(&part));
        }
        let parts = &self.parts;
        self.types.parts.retain(|part, _| parts.contains_key(part));
        if !Types::read(&self.parts).is_ok_and(|types| types == self.types) {
            self.parts
                .insert(TYPES.into(), self.types.xml().into_bytes().into());
        }
        Ok((self.parts, self.lost))
    }

    /// "Show slides 3 to 9" goes on to show the same slides.
    fn show_range(&mut self, now: &[String]) -> Result<()> {
        let rels = relations(&self.parts, PRESENTATION)?;
        let mut slides: HashMap<&str, Option<&str>> = HashMap::with_capacity(rels.len());
        for rel in &rels {
            // The first one counts.
            slides.entry(&rel.id).or_insert(rel.part.as_deref());
        }
        let before: Vec<String> = parse(&self.parts, PRESENTATION)?
            .root_element()
            .child("sldIdLst")
            .children()
            .filter(|n| n.tag() == "sldId")
            .filter_map(|n| {
                let id = rel_ids(n).next()?.1;
                slides.get(id)?.map(str::to_owned)
            })
            .collect();
        let settings = rels
            .into_iter()
            .find(|rel| role(&rel.kind) == "presProps")
            .and_then(|rel| rel.part)
            .filter(|path| self.parts.contains_key(path));
        let Some(path) = settings.filter(|_| before != now) else {
            return Ok(());
        };
        let parts = self.parts.clone();
        // A damaged list of settings stays as it is.
        let Ok(doc) = parse(&parts, &path) else {
            return Ok(());
        };
        let range = doc
            .descendants()
            .find(|n| n.tag() == "sldRg" && n.parent().is_some_and(|p| p.tag() == "showPr"));
        let Some(range) = range else { return Ok(()) };
        let number = |name| plain(range, name).parse::<usize>().ok();
        let (Some(from), Some(to)) = (number("st"), number("end")) else {
            return Ok(());
        };
        let Some(shown) = before.get(from.wrapping_sub(1)..to.min(before.len())) else {
            return Ok(());
        };
        if shown.is_empty() {
            return Ok(());
        }
        let shown: HashSet<&str> = shown.iter().map(String::as_str).collect();
        let places: Vec<usize> = (0..now.len())
            .filter(|i| shown.contains(now[*i].as_str()))
            .collect();
        let mut patch = Patch::new(doc.input_text());
        let mut set = |from: usize, to: usize| {
            for (name, value) in [("st", from), ("end", to)] {
                let value = value.to_string();
                if plain(range, name) != value {
                    patch.attr(range, name, Some(&value));
                }
            }
        };
        match (places.first(), places.last()) {
            (Some(&first), Some(&last)) => {
                let before: HashSet<&str> = before.iter().map(String::as_str).collect();
                let other = |path: &str| before.contains(path) && !shown.contains(path);
                if now[first..=last].iter().any(|path| other(path.as_str())) {
                    // Slides were moved in or out, and one range can't say it.
                    set(from.min(now.len()), to.min(now.len()));
                    self.lose(LossKind::ShowSettings, "range".into());
                } else {
                    set(first + 1, last + 1);
                }
            }
            _ => {
                let name = range
                    .tag_name()
                    .namespace()
                    .and_then(|ns| range.lookup_prefix(ns))
                    .map_or(String::new(), |prefix| format!("{prefix}:"));
                patch.replace(range.range(), format!("<{name}sldAll/>"));
                self.lose(LossKind::ShowSettings, "range".into());
            }
        }
        if !patch.is_empty() {
            let xml = patch.finish(0..doc.input_text().len());
            self.parts.insert(path, xml.into_bytes().into());
        }
        Ok(())
    }

    fn presentation(
        &self,
        doc: &Document,
        rels: &mut Vec<Rel>,
        slides: &[String],
        masters: &[(String, u32)],
        first_number: i64,
    ) -> Result<Option<String>> {
        let text = doc.input_text();
        let root = doc.root_element();
        let mut patch = Patch::new(text);
        if first_number != 1 {
            patch.attr(root, "firstSlideNum", Some(&first_number.to_string()));
        }
        let mut next = next_id(rels);
        // The first one to each part. A presentation can have thousands.
        let mut linked = HashMap::new();
        for rel in rels.iter() {
            if let Some(part) = &rel.part {
                linked
                    .entry((role(&rel.kind).to_owned(), part.clone()))
                    .or_insert_with(|| rel.id.clone());
            }
        }
        let mut link = |rels: &mut Vec<Rel>, what: &str, part: &str| {
            let known = match linked.entry((what.to_owned(), part.to_owned())) {
                Entry::Occupied(known) => return known.get().clone(),
                Entry::Vacant(unknown) => unknown,
            };
            let id = format!("rId{next}");
            next += 1;
            known.insert(id.clone());
            rels.push(Rel {
                id: id.clone(),
                kind: office(what),
                target: String::new(),
                external: false,
                part: Some(part.into()),
            });
            id
        };
        let rid = |n: N| {
            rel_ids(n)
                .next()
                .map(|a| a.1.to_owned())
                .unwrap_or_default()
        };

        // Slides keep their numbers, which sections and links go by.
        let list = root.child("sldIdLst");
        let mut numbers: HashMap<String, String> = HashMap::new();
        let mut last = FIRST_SLIDE - 1;
        let mut taken = HashSet::new();
        let mut parts = HashMap::new();
        for rel in rels.iter() {
            parts.entry(rel.id.as_str()).or_insert(&rel.part);
        }
        for n in list.children().filter(|n| n.tag() == "sldId") {
            let number = plain(n, "id");
            let value = number.parse().unwrap_or(0);
            last = last.max(value);
            taken.insert(value);
            let id = rid(n);
            if let Some(Some(part)) = parts.get(id.as_str()) {
                numbers
                    .entry(part.clone())
                    .or_insert_with(|| number.to_owned());
            }
        }
        let old: Vec<_> = list
            .children()
            .filter(|n| n.tag() == "sldId")
            .map(|n| plain(n, "id").to_owned())
            .collect();
        let mut slide_ids = vec![];
        let mut fresh = String::from("<p:sldIdLst>");
        let mut order = vec![];
        let mut free = FIRST_SLIDE..FIRST_MASTER;
        for part in slides {
            let number = numbers.get(part).cloned().unwrap_or_else(|| {
                // Higher numbers are for masters and layouts.
                if last < FIRST_MASTER - 1 {
                    last += 1;
                    return last.to_string();
                }
                let number = free.find(|n| taken.insert(*n));
                number.unwrap_or(last).to_string()
            });
            let id = link(rels, "slide", part);
            let _ = write!(fresh, r#"<p:sldId id="{number}" r:id="{}"/>"#, escape(&id));
            slide_ids.push(id);
            order.push(number);
        }
        fresh.push_str("</p:sldIdLst>");
        let live: HashSet<&String> = slides.iter().collect();
        let gone: HashSet<String> = rels
            .iter()
            .filter(|rel| role(&rel.kind) == "slide")
            .filter(|rel| rel.part.as_ref().is_none_or(|part| !live.contains(part)))
            .map(|rel| rel.id.clone())
            .collect();
        super::comments::prune_authors(&self.parts, rels, &gone);
        rels.retain(|rel| !gone.contains(&rel.id));
        if let Some(groups) = &self.edited_sections {
            write_sections(&mut patch, root, groups, &order);
        }
        if order != old || !gone.is_empty() {
            if list.is_element() {
                patch.replace(list.range(), fresh);
            } else {
                patch.insert(root, AFTER_SLIDES, &fresh);
            }
            let moved: Vec<bool> = slides
                .iter()
                .map(|path| self.moved.contains(path))
                .collect();
            if self.edited_sections.is_none() {
                sections(&mut patch, root, &old, &order, &moved);
            }
        }
        let list = root.child("custShowLst");
        if let Some(shows) = &self.shows {
            custom_shows(&mut patch, root, shows, &slide_ids);
        } else if !gone.is_empty() {
            for show in list.children() {
                for slide in show.child("sldLst").children().filter(Node::is_element) {
                    if gone.contains(&rid(slide)) {
                        patch.remove(slide);
                    }
                }
            }
        }

        if let Some(master) = &self.notes_master
            && !root.child("notesMasterIdLst").is_element()
        {
            let id = link(rels, "notesMaster", master);
            patch.insert(
                root,
                &[&["handoutMasterIdLst", "sldIdLst"], AFTER_SLIDES].concat(),
                &format!(
                    r#"<p:notesMasterIdLst><p:notesMasterId r:id="{}"/></p:notesMasterIdLst>"#,
                    escape(&id)
                ),
            );
        }
        if !masters.is_empty() {
            Self::add_masters(masters, &mut patch, root, rels, &mut link);
        }
        if patch.is_empty() {
            return Ok(None);
        }
        if root.lookup_namespace_uri(Some("r")).is_none() {
            patch.declare(root, Some("r"), NS_R);
        }
        Ok(Some(patch.finish(0..text.len())))
    }

    fn add_masters(
        numbers: &[(String, u32)],
        patch: &mut Patch,
        root: N,
        rels: &mut Vec<Rel>,
        link: &mut impl FnMut(&mut Vec<Rel>, &str, &str) -> String,
    ) {
        let list = root.child("sldMasterIdLst");
        let mut entries = String::new();
        for (master, number) in numbers {
            let id = link(rels, "slideMaster", master);
            let _ = write!(
                entries,
                r#"<p:sldMasterId id="{number}" r:id="{}"/>"#,
                escape(&id)
            );
        }
        if list.is_element() {
            patch.append(list, &entries);
        } else {
            patch.insert(
                root,
                &[
                    &["notesMasterIdLst", "handoutMasterIdLst", "sldIdLst"],
                    AFTER_SLIDES,
                ]
                .concat(),
                &format!("<p:sldMasterIdLst>{entries}</p:sldMasterIdLst>"),
            );
        }
    }

    /// Masters and layouts share one series of numbers. Those of another
    /// presentation get numbers that are free here.
    fn number_masters(&mut self) -> Result<Vec<(String, u32)>> {
        if self.masters.is_empty() {
            return Ok(vec![]);
        }
        let mut last = FIRST_MASTER;
        let all: Vec<_> = self
            .parts
            .keys()
            .filter(|path| path.starts_with("ppt/slideMasters/") && !path.contains("/_rels/"))
            .chain([&PRESENTATION.to_owned()])
            .cloned()
            .collect();
        for path in all {
            if self.masters.contains(&path) {
                continue;
            }
            let doc = parse(&self.parts, &path)?;
            for n in doc.descendants() {
                if matches!(n.tag(), "sldMasterId" | "sldLayoutId") {
                    last = last.max(plain(n, "id").parse().unwrap_or(0));
                }
            }
        }
        let mut numbers = vec![];
        for master in self.masters.clone() {
            last += 1;
            numbers.push((master.clone(), last));
            let xml = {
                let doc = parse(&self.parts, &master)?;
                let mut patch = Patch::new(doc.input_text());
                for n in doc.descendants().filter(|n| n.tag() == "sldLayoutId") {
                    last += 1;
                    patch.attr(n, "id", Some(&last.to_string()));
                }
                patch.finish(0..doc.input_text().len())
            };
            self.parts.insert(master, xml.into_bytes().into());
        }
        Ok(numbers)
    }
}

/// The lowest number a slide can have, and the lowest one of a master.
const FIRST_SLIDE: u32 = 256;
const FIRST_MASTER: u32 = 0x8000_0000;

const AFTER_SLIDES: &[&str] = &[
    "sldSz",
    "notesSz",
    "smartTags",
    "embeddedFontLst",
    "custShowLst",
    "photoAlbum",
    "custDataLst",
    "kinsoku",
    "defaultTextStyle",
    "modifyVerifier",
    "extLst",
];

// Preserve extension lists and untouched markup from the source presentation.
fn custom_shows(patch: &mut Patch, root: N, shows: &[crate::edit::CustomShow], ids: &[String]) {
    let list = root.child("custShowLst");
    if shows.is_empty() {
        if list.is_element() {
            patch.remove(list);
        }
        return;
    }
    let mut existing: HashMap<u32, _> = list
        .children()
        .filter(|n| n.tag() == "custShow")
        .filter_map(|n| Some((plain(n, "id").parse().ok()?, n)))
        .collect();
    let mut added = String::new();
    for show in shows {
        let original = existing.remove(&show.id);
        if let Some(n) = original {
            if plain(n, "name") != show.name {
                patch.attr(n, "name", Some(&show.name));
            }
            let members = n.child("sldLst");
            if members.is_element()
                && members
                    .children()
                    .filter(|v| v.tag() == "sld")
                    .filter_map(|v| rel_ids(v).next().map(|pair| pair.1))
                    .eq(show.slides.iter().map(|i| ids[*i].as_str()))
            {
                continue;
            }
        }
        let mut members = String::from("<p:sldLst>");
        for i in &show.slides {
            let _ = write!(members, r#"<p:sld r:id="{}"/>"#, escape(&ids[*i]));
        }
        members.push_str("</p:sldLst>");
        if let Some(n) = original {
            let old = n.child("sldLst");
            if old.is_element() {
                patch.replace(old.range(), members);
            } else {
                patch.insert(n, &["extLst"], &members);
            }
        } else {
            let _ = write!(
                added,
                r#"<p:custShow name="{}" id="{}">{members}</p:custShow>"#,
                escape(&show.name),
                show.id
            );
        }
    }
    for old in existing.into_values() {
        patch.remove(old);
    }
    if !added.is_empty() {
        if list.is_element() {
            patch.append(list, &added);
        } else {
            patch.insert(
                root,
                &AFTER_SLIDES[5..],
                &format!("<p:custShowLst>{added}</p:custShowLst>"),
            );
        }
    }
    if root.lookup_namespace_uri(Some("p")).is_none() {
        patch.declare(root, Some("p"), NS_P);
    }
}

/// The attributes that name a relationship.
pub(super) fn rel_ids<'a>(n: N<'a>) -> impl Iterator<Item = (std::ops::Range<usize>, &'a str)> {
    n.attributes()
        .filter(|a| {
            a.namespace()
                .is_some_and(|ns| ns.ends_with("/relationships"))
                && !a.value().is_empty()
        })
        .map(|a| (a.range_value(), a.value()))
}

/// An attribute without a namespace: `id` and not `r:id`.
pub(super) fn plain<'a>(n: N<'a>, name: &str) -> &'a str {
    n.attributes()
        .find(|a| a.name() == name && a.namespace().is_none())
        .map_or("", |a| a.value())
}

/// The first number free for a new relationship.
pub(super) fn next_id(rels: &[Rel]) -> u32 {
    rels.iter()
        .filter_map(|rel| rel.id.strip_prefix("rId")?.parse::<u32>().ok())
        .max()
        .unwrap_or(0)
        .saturating_add(1)
}

/// Write explicit boundary edits even if no slide changed position.
fn write_sections(patch: &mut Patch, root: N, groups: &[crate::edit::Section], order: &[String]) {
    let extensions = root.child("extLst");
    let old = extensions
        .children()
        .filter(|n| n.tag() == "ext")
        .flat_map(|n| n.children())
        .find(|n| n.tag() == "sectionLst");
    if groups.is_empty() {
        if let Some(ext) = old.and_then(|n| n.parent()) {
            patch.remove(ext);
        }
        return;
    }
    let mut xml = String::from(
        r#"<p14:sectionLst xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main">"#,
    );
    let mut slides = order.iter();
    for group in groups {
        let _ = write!(
            xml,
            r#"<p14:section name="{}" id="{}"><p14:sldIdLst>"#,
            escape(&group.name),
            escape(&group.id)
        );
        for id in slides.by_ref().take(group.len) {
            let _ = write!(xml, r#"<p14:sldId id="{}"/>"#, escape(id));
        }
        xml.push_str("</p14:sldIdLst></p14:section>");
    }
    xml.push_str("</p14:sectionLst>");
    if let Some(old) = old {
        patch.replace(old.range(), xml);
    } else {
        let ext = format!(r#"<p:ext uri="{{521415D9-36F7-43E2-AB2F-B90AF26B5E84}}">{xml}</p:ext>"#);
        if extensions.is_element() {
            patch.append(extensions, &ext);
        } else {
            patch.append(root, &format!("<p:extLst>{ext}</p:extLst>"));
        }
    }
}

/// Sections list the numbers of their slides. A new or moved slide belongs to
/// the section of the slide before it, so that sections stay in one piece. One
/// that comes back between slides of its own section belongs to it again.
fn sections(patch: &mut Patch, root: N, old: &[String], order: &[String], moved: &[bool]) {
    // A section without a list has no slides.
    let (full, bare): (Vec<_>, Vec<_>) = root
        .child("extLst")
        .descendants()
        .filter(|n| n.tag() == "section")
        .partition(|n| n.child("sldIdLst").is_element());
    let lists: Vec<_> = full.iter().map(|n| n.child("sldIdLst")).collect();
    if lists.is_empty() || old == order {
        return;
    }
    let mut own = HashMap::new();
    for (i, list) in lists.iter().enumerate() {
        for n in list.children() {
            own.entry(plain(n, "id")).or_insert(i);
        }
    }
    let mut was = HashMap::new();
    for (i, number) in old.iter().enumerate() {
        was.entry(number).or_insert(i);
    }
    let own: Vec<Option<usize>> = order
        .iter()
        .map(|number| own.get(number.as_str()).copied())
        .collect();
    let was: Vec<Option<usize>> = order
        .iter()
        .map(|number| was.get(number).copied())
        .collect();
    let owners = crate::edit::membership(&own, &was, moved);
    let mut members = vec![String::new(); lists.len()];
    let prefix = lists[0]
        .tag_name()
        .namespace()
        .and_then(|ns| lists[0].lookup_prefix(ns))
        .map_or(String::new(), |prefix| format!("{prefix}:"));
    for (section, number) in owners.into_iter().zip(order) {
        let _ = write!(members[section], r#"<{prefix}sldId id="{number}"/>"#);
    }
    // It has to have one, and the list that is written anew is right.
    for section in bare {
        patch.insert(section, &["extLst"], &format!("<{prefix}sldIdLst/>"));
    }
    for (list, members) in lists.into_iter().zip(members) {
        patch.replace(
            list.range(),
            format!("<{prefix}sldIdLst>{members}</{prefix}sldIdLst>"),
        );
    }
}

pub(super) fn notes_master_xml() -> String {
    let shape = |id: u32, name: &str, kind: &str, x: i64, y: i64, w: i64, h: i64, more: &str| {
        format!(
            r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr>{}</p:cNvSpPr><p:nvPr><p:ph type="{kind}" idx="{}"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>{more}</p:sp>"#,
            if kind == "sldImg" {
                r#"<a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/>"#
            } else {
                r#"<a:spLocks noGrp="1"/>"#
            },
            id - 1
        )
    };
    let image = shape(
        2, "Slide", "sldImg", 685_800, 1_143_000, 5_486_400, 3_086_100, "",
    );
    let notes = shape(
        3,
        "Notes",
        "body",
        685_800,
        4_400_550,
        5_486_400,
        3_600_450,
        r#"<p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:pPr lvl="0"/><a:endParaRPr/></a:p></p:txBody>"#,
    );
    format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><p:notesMaster xmlns:a="{NS_A}" xmlns:r="{NS_R}" xmlns:p="{NS_P}"><p:cSld><p:bg><p:bgPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill><a:effectLst/></p:bgPr></p:bg><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{image}{notes}</p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/></p:notesMaster>"#
    )
}
