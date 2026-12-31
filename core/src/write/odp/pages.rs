// SPDX-License-Identifier: MPL-2.0
//! A page of the original file is more than the objects the editor knows. When some of
//! those change, the rest stays as it was, and where it was between them.
use super::*;
use crate::edit::{ImageFormat, PaintSlot};
use std::{
    borrow::Cow,
    cell::RefCell,
    collections::{HashMap, HashSet},
};

/// What a save over an OpenDocument file has to write anew.
#[derive(Debug, Default)]
pub struct OdpRewrites<'a> {
    /// The elements that do not keep their original XML in this format, or have none.
    pub elements: Vec<&'a SlideElement>,
    /// Whether an embedded object or a 3D scene was changed or deleted. The editor has
    /// only a picture of it.
    pub embedded: bool,
    /// Whether any other drawing that the editor shows as a picture was changed or deleted.
    pub rasterized: bool,
    /// Whether a clip in the package is still on a page. A flat file has no place for it.
    pub media: bool,
    /// How many objects of the designs are not whole in the file, as
    /// [`odp_design_losses`](super::odp_design_losses) counts them, if the save writes the
    /// designs again.
    pub designs: usize,
}

/// Compare a presentation with the file it came from. The arguments are those of
/// [`write_odp_format_bytes`](super::write_odp_format_bytes).
pub fn odp_rewrites<'a>(
    deck: &'a DeckSession,
    format: OdpFormat,
    (bytes, baseline): (&[u8], &[EditableSlide]),
) -> Result<OdpRewrites<'a>> {
    let parts = crate::odp::unpack_any(bytes)?;
    let source = source_part(&parts, "content.xml")?;
    let doc = crate::odp::parse_large(source)?;
    let pages: Vec<_> = crate::odp::pages(&doc).collect();
    let objects = crate::odp::page_objects(&parts)?;
    let file = File::new(source, &parts, format);
    let places = by_id(baseline);
    let redesigned = super::designs::wanted(deck, Some((&parts, baseline)));
    let mut found = OdpRewrites {
        designs: if redesigned {
            super::odp_design_losses(deck)
        } else {
            0
        },
        ..Default::default()
    };
    for slide in deck.slides() {
        let original = places
            .get(&slide.id)
            .and_then(|&i| Some((&baseline[i], *pages.get(i)?, objects.get(i)?)))
            .map(|(before, page, objects)| {
                let exact = !redesigned;
                Original::new(&file, before, page, &objects.children, slide, exact)
            });
        let Some(original) = original else {
            found.elements.extend(&slide.elements);
            continue;
        };
        found.embedded |= original.loses_embedded(slide);
        found.rasterized |= original.loses_drawing(slide);
        found.media |= original.has_clips(slide);
        let own_master = original.changes_master(slide) || redesigned;
        let elements = slide.elements.iter().enumerate();
        found.elements.extend(
            elements
                .filter(|(i, el)| {
                    let stays = *i < original.skip
                        || original.verbatim(el).is_some()
                        || (el.odp_node == Some(Object::Master) && !own_master);
                    !stays || !has_object(el)
                })
                .map(|(_, el)| el),
        );
    }
    Ok(found)
}

/// The places of the slides of a file by their IDs.
pub(super) fn by_id(baseline: &[EditableSlide]) -> HashMap<u64, usize> {
    let slides = baseline.iter().enumerate();
    slides.map(|(i, slide)| (slide.id, i)).collect()
}

/// The rest of what PowerPoint has and the editor only keeps is not in an ODP file.
fn has_object(el: &SlideElement) -> bool {
    match el.kind {
        ElementKind::Kept { what, hidden, .. } => {
            what == crate::edit::KeptKind::Connector && !hidden
        }
        _ => true,
    }
}

fn embeds(object: Node) -> bool {
    object.descendants().any(|n| {
        matches!(
            n.tag_name().name(),
            "object" | "object-ole" | "scene" | "applet" | "floating-frame" | "control"
        )
    })
}

/// The object in a link, or the object itself.
fn unlinked<'a>(object: Node<'a, 'a>) -> Node<'a, 'a> {
    if object.tag_name().name() == "a" {
        object.children().find(Node::is_element).unwrap_or(object)
    } else {
        object
    }
}

/// Whether the object is no more than a picture, such as the one the editor saves of a
/// drawing that was changed.
fn is_png<'a>(object: Node<'a, 'a>) -> bool {
    let frame = unlinked(object);
    frame.tag_name().name() == "frame"
        && frame
            .children()
            .filter(|n| n.tag_name().name() == "image")
            .any(|n| attr(n, "href").is_some_and(|href| href.ends_with(".png")))
}

/// The XML of an object without its number in the painting order. All objects of a page
/// that is written again are in this order.
fn unnumbered<'a>(source: &'a str, object: Node<'a, 'a>) -> Cow<'a, str> {
    let number = unlinked(object)
        .attributes()
        .find(|a| a.name() == "z-index");
    let Some(number) = number else {
        return Cow::Borrowed(&source[object.range()]);
    };
    let (range, number) = (object.range(), number.range());
    let before = &source[range.start..number.start];
    Cow::Owned(format!("{before}{}", &source[number.end..range.end]))
}

/// Whether the reader can show this picture.
fn is_readable_image(bytes: &[u8]) -> bool {
    bytes.len() <= crate::edit::MAX_IMAGE_BYTES
        && ImageFormat::of(bytes).is_some_and(|format| format.can_read(bytes))
}

/// The file the pages are from, and the format they are for.
pub(super) struct File<'a> {
    xml: &'a str,
    parts: &'a Parts,
    format: OdpFormat,
    /// Whether the pictures that were looked at so far can be shown, by path. Many clips can
    /// have the same one.
    readable: RefCell<HashMap<String, bool>>,
}

impl<'a> File<'a> {
    pub(super) fn new(xml: &'a str, parts: &'a Parts, format: OdpFormat) -> Self {
        Self {
            xml,
            parts,
            format,
            readable: RefCell::default(),
        }
    }

    /// Whether this is a clip in the package.
    fn has_clip(&self, node: Node) -> bool {
        node.tag_name().name() == "plugin"
            && attr(node, "href")
                .and_then(|href| crate::resolve("content.xml", href))
                .is_some_and(|path| self.parts.contains_key(&path))
    }

    /// Whether a frame has a picture that the reader can show. It shows another one for a
    /// clip without that. A flat file with a malformed picture can't be opened, so each one
    /// that is inside of the frame has to be whole.
    fn has_picture(&self, frame: Node<'a, 'a>) -> bool {
        let limit = crate::edit::MAX_IMAGE_BYTES;
        let mut found = false;
        for image in frame.children().filter(|n| n.tag_name().name() == "image") {
            let mut inline = false;
            for data in image.children() {
                if data.tag_name().name() != "binary-data" {
                    continue;
                }
                inline = true;
                let bytes = crate::odp::decode_bounded_binary_data(data, limit);
                if !bytes.is_ok_and(|bytes| is_readable_image(&bytes)) {
                    return false;
                }
            }
            found |= inline || self.links_picture(image);
        }
        found
    }

    /// Whether the reader can show the picture in the package that this is a link to.
    fn links_picture(&self, image: Node) -> bool {
        let path = attr(image, "href").and_then(|href| crate::resolve("content.xml", href));
        path.is_some_and(|path| {
            let mut readable = self.readable.borrow_mut();
            *readable.entry(path).or_insert_with_key(|path| {
                let bytes = self.parts.get(path);
                bytes.is_some_and(|bytes| is_readable_image(bytes))
            })
        })
    }

    /// Whether the XML of an object still has the clip of its element, or the picture that
    /// a flat file has in place of a clip.
    fn keeps_clip(&self, el: &SlideElement, object: Node<'a, 'a>) -> bool {
        let frame = unlinked(object);
        let clip = frame.children().any(|n| self.has_clip(n));
        if self.format == OdpFormat::FlatXml {
            !clip || self.has_picture(frame)
        } else {
            clip || el.clip().is_none()
        }
    }
}

/// A page of the original file, for the slide it has become.
pub(super) struct Original<'a> {
    before: &'a EditableSlide,
    /// The objects of the elements by ID, each with its place on the page.
    objects: HashMap<u64, (usize, &'a SlideElement, Node<'a, 'a>)>,
    /// The other drawings, with their places.
    foreign: Vec<(usize, Node<'a, 'a>)>,
    /// The comments, if nobody changed them.
    pub(super) annotations: Vec<&'a str>,
    /// What comes before and after all objects.
    pub(super) first: Vec<&'a str>,
    pub(super) last: Vec<&'a str>,
    pub(super) notes: Option<&'a str>,
    /// The elements up to here are on the page in another form, which stays: that of a
    /// slide the editor has only a picture of.
    pub(super) skip: usize,
    /// Whether the design is as it was, so objects can go back as they were.
    exact: bool,
    file: &'a File<'a>,
    /// Objects that nothing in the editor stands for, and that go.
    dropped: Vec<Node<'a, 'a>>,
}

impl<'a> Original<'a> {
    pub(super) fn new(
        file: &'a File<'a>,
        before: &'a EditableSlide,
        page: Node<'a, 'a>,
        places: &[usize],
        slide: &EditableSlide,
        exact: bool,
    ) -> Self {
        // A master object that was changed is on the page itself in the next file.
        let all: Vec<_> = before.elements.iter().filter(|el| has_object(el)).collect();
        let own: Vec<_> = all
            .iter()
            .copied()
            .filter(|el| el.odp_node != Some(Object::Master))
            .collect();
        let known = [own, all]
            .into_iter()
            .find(|elements| elements.len() == places.len());
        let whole = known.is_none() && exact && slide.elements.starts_with(&before.elements);
        let mut out = Self {
            before,
            objects: HashMap::new(),
            foreign: vec![],
            annotations: vec![],
            first: vec![],
            last: vec![],
            notes: None,
            skip: if whole { before.elements.len() } else { 0 },
            exact,
            file,
            dropped: vec![],
        };
        let mut known = known.map(Vec::into_iter);
        for (place, (i, child)) in crate::odp::painted(page).into_iter().enumerate() {
            let xml = &file.xml[child.range()];
            let animates = child
                .tag_name()
                .namespace()
                .is_some_and(|uri| uri.contains("animation"));
            match child.tag_name().name() {
                "notes" => {
                    if exact && before.notes == slide.notes {
                        out.notes = Some(xml);
                    }
                }
                "annotation" => {
                    if exact && before.comments == slide.comments {
                        out.annotations.push(xml);
                    }
                }
                _ if places.binary_search(&i).is_ok() => {
                    if let Some(el) = known.as_mut().and_then(Iterator::next) {
                        out.objects.insert(el.id, (place, el, child));
                    } else if whole {
                        out.foreign.push((place, child));
                    } else {
                        out.dropped.push(child);
                    }
                }
                "title" | "desc" | "layer-set" | "forms" => out.first.push(xml),
                name if animates || name == "animations" => {
                    if exact {
                        out.last.push(xml);
                    }
                }
                _ => out.foreign.push((place, child)),
            }
        }
        out
    }

    /// Whether the page needs objects of its master of its own.
    pub(super) fn changes_master(&self, slide: &EditableSlide) -> bool {
        let is_master = |e: &&SlideElement| e.odp_node == Some(Object::Master);
        self.before
            .elements
            .iter()
            .filter(is_master)
            .ne(slide.elements.iter().filter(is_master))
            || self.passes_master(slide)
    }

    /// Whether an object that is still on the master is in front of something on the page.
    /// All of the master is behind that.
    fn passes_master(&self, slide: &EditableSlide) -> bool {
        if slide.hide_master_graphics {
            return false;
        }
        let on_master: HashSet<u64> = slide
            .elements
            .iter()
            .filter(|el| el.odp_node == Some(Object::Master) && !self.has(el))
            .map(|el| el.id)
            .collect();
        let behind = |el: &SlideElement| on_master.contains(&el.id);
        let painted_behind =
            |slot: &PaintSlot| matches!(slot, PaintSlot::Editable(id) if on_master.contains(id));
        let mut elements = slide.elements.iter().skip_while(|el| behind(el));
        let mut painted = slide
            .paint_order
            .iter()
            .skip_while(|slot| painted_behind(slot));
        elements.any(behind) || painted.any(painted_behind)
    }

    pub(super) fn has(&self, el: &SlideElement) -> bool {
        self.objects.contains_key(&el.id)
    }

    /// The original object of an element that is as it was.
    fn same(&self, el: &SlideElement) -> Option<Node<'a, 'a>> {
        let (_, before, object) = self.objects.get(&el.id)?;
        (self.exact && *before == el).then_some(*object)
    }

    /// The original XML of an element that can go back as it was.
    pub(super) fn verbatim(&self, el: &SlideElement) -> Option<Cow<'a, str>> {
        self.same(el)
            .filter(|object| self.file.keeps_clip(el, *object))
            .map(|object| unnumbered(self.file.xml, object))
    }

    /// Whether all objects of the page can go back as they were.
    pub(super) fn keeps_clips(&self) -> bool {
        let mut objects = self.objects.values();
        objects.all(|(_, el, object)| self.file.keeps_clip(el, *object))
    }

    /// The objects that somebody changed or deleted.
    fn changed(
        &self,
        slide: &EditableSlide,
    ) -> impl Iterator<Item = (&SlideElement, Node<'a, 'a>)> {
        self.objects
            .iter()
            .filter(move |(id, _)| slide.element(**id).is_none_or(|el| self.same(el).is_none()))
            .map(|(_, (_, before, object))| (*before, *object))
    }

    fn loses_embedded(&self, slide: &EditableSlide) -> bool {
        self.dropped.iter().copied().any(embeds)
            || self.changed(slide).any(|(before, object)| {
                matches!(
                    before.kind,
                    ElementKind::Image { .. } | ElementKind::Kept { .. }
                ) && embeds(object)
            })
    }

    fn loses_drawing(&self, slide: &EditableSlide) -> bool {
        self.changed(slide).any(|(before, object)| {
            matches!(before.odp_node, Some(Object::Rasterized(_)))
                && !embeds(object)
                && !is_png(object)
        })
    }

    fn has_clips(&self, slide: &EditableSlide) -> bool {
        let objects = self.objects.iter();
        let here = objects
            .filter(|(id, _)| slide.element(**id).is_some())
            .map(|(_, (_, _, object))| *object);
        self.foreign
            .iter()
            .map(|(_, object)| *object)
            .chain(here)
            .flat_map(|object| object.descendants())
            .any(|n| self.file.has_clip(n))
    }

    /// How much of the page stays that no element stands for.
    pub(super) fn foreign(&self) -> usize {
        self.foreign.len() + self.annotations.len()
    }

    /// What goes before each of these elements, and after the last.
    pub(super) fn between(&self, slide: &EditableSlide, elements: &[&SlideElement]) -> Vec<String> {
        let places = self
            .painted(slide, elements)
            .unwrap_or_else(|| self.nearest(elements));
        let mut out = vec![String::new(); elements.len() + 1];
        for ((_, object), at) in self.foreign.iter().zip(places) {
            out[at].push_str(&unnumbered(self.file.xml, *object));
        }
        out
    }

    /// Before which element each foreign object is on the slide. None if the slide does not
    /// say it for these, as when the editor has only a picture of it.
    fn painted(&self, slide: &EditableSlide, elements: &[&SlideElement]) -> Option<Vec<usize>> {
        let mut places = Vec::with_capacity(self.foreign.len());
        let mut seen = 0;
        for slot in slide.paint_order.iter() {
            match *slot {
                PaintSlot::Foreign(_) => places.push(seen),
                // Not all elements are written, such as those of the master.
                PaintSlot::Editable(id) => {
                    seen += usize::from(elements.get(seen).is_some_and(|el| el.id == id));
                }
            }
        }
        (places.len() == self.foreign.len() && seen == elements.len()).then_some(places)
    }

    /// The same for a slide that does not say it. Each foreign object has as many of the
    /// original objects on the other side of it as it must, and no more.
    fn nearest(&self, elements: &[&SlideElement]) -> Vec<usize> {
        let places: Vec<_> = elements
            .iter()
            .map(|el| self.objects.get(&el.id).map(|(place, ..)| *place))
            .collect();
        let foreign = self.foreign.iter();
        foreign
            .map(|(own, _)| {
                // At the start, all that were below it are above it.
                let mut wrong = places.iter().flatten().filter(|p| *p < own).count();
                let mut best = (wrong, 0);
                for (i, place) in places.iter().enumerate() {
                    match place {
                        Some(place) if place < own => wrong -= 1,
                        Some(_) => wrong += 1,
                        None => {}
                    }
                    if wrong < best.0 {
                        best = (wrong, i + 1);
                    }
                }
                best.1
            })
            .collect()
    }
}

/// The attributes of a page that the editor has no say in, and the names they and the
/// objects on the page need. A new style says whether the master is shown.
/// For a page that shows no footer of its master.
pub(super) const NO_FOOTERS: &str = r#" presentation:display-header="false" presentation:display-footer="false" presentation:display-page-number="false" presentation:display-date-time="false""#;

/// Which footers of its master the page says it shows, for its new style.
pub(super) fn shown(page: Node) -> String {
    let style = page
        .document()
        .root_element()
        .children()
        .filter(|n| n.tag_name().name() == "automatic-styles")
        .flat_map(|n| n.children())
        .find(|n| {
            attr(*n, "name").is_some_and(|name| Some(name) == attr(page, "style-name"))
                && attr(*n, "family") == Some("drawing-page")
        });
    let Some(style) = style else {
        return String::new();
    };
    let mut out = String::new();
    for a in style.children().flat_map(|n| n.attributes()) {
        if matches!(
            a.name(),
            "display-header" | "display-footer" | "display-page-number" | "display-date-time"
        ) {
            write!(out, r#" presentation:{}="{}""#, a.name(), escape(a.value())).unwrap();
        }
    }
    out
}

pub(super) fn attributes(source: &str, page: Node, designed: bool, styled: bool) -> String {
    let root = page.document().root_element();
    let mut out = String::new();
    for ns in page.namespaces() {
        if root.lookup_namespace_uri(ns.name()) != Some(ns.uri()) {
            let name = ns
                .name()
                .map_or_else(String::new, |name| format!(":{name}"));
            write!(out, r#" xmlns{name}="{}""#, escape(ns.uri())).unwrap();
        }
    }
    for a in page.attributes() {
        let ours = match a.name() {
            "name" | "master-page-name" | "style-name" | "visibility" => true,
            "presentation-page-layout-name" => designed,
            "background-objects-visible" => styled,
            _ => false,
        };
        if !ours {
            write!(out, " {}", &source[a.range()]).unwrap();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Box2, edit::SlideAspect};

    /// Elements 1 to 3 of a page that also has the foreign objects a, b and c.
    fn order(now: &[u64]) -> String {
        let xml =
            "<p><a/><rect id='1'/><b/><rect id='2'/><rect id='3'/><c/><animations/><notes/></p>";
        let doc = Document::parse(xml).unwrap();
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9).unwrap();
        let rect = ElementKind::Shape {
            shape: ShapeKind::Rect,
            fill: Some([1, 2, 3, 255]),
            stroke: None,
            paragraphs: vec![],
        };
        deck.add_element(0, Box2::new(0., 0., 10., 10.), rect)
            .unwrap();
        let mut slide = deck.slides()[0].clone();
        let model = slide.elements.pop().unwrap();
        let element = |id| SlideElement {
            id,
            ..model.clone()
        };
        slide.elements = [1, 2, 3].map(&element).into();
        let before = slide.clone();
        slide.elements = now.iter().copied().map(element).collect();
        let page = doc.root_element();
        let parts = Parts::new();
        let file = File::new(xml, &parts, OdpFormat::Presentation);
        let original = Original::new(&file, &before, page, &[1, 3, 4], &slide, true);
        assert_eq!(original.last, ["<animations/>"]);
        assert_eq!(original.notes, Some("<notes/>"));
        let elements: Vec<_> = slide.elements.iter().collect();
        let mut between = original.between(&slide, &elements).into_iter();
        let mut out = String::new();
        for el in &slide.elements {
            out += &between.next().unwrap();
            out += &el.id.to_string();
        }
        out.extend(between);
        out.replace(['<', '/', '>'], "")
    }

    #[test]
    fn foreign_objects_stay_between_their_neighbours() {
        assert_eq!(order(&[1, 2, 3]), "a1b23c");
        // Added at the end, and between.
        assert_eq!(order(&[1, 2, 3, 9]), "a1b23c9");
        assert_eq!(order(&[1, 9, 2, 3]), "a1b923c");
        // Deleted.
        assert_eq!(order(&[2, 3]), "ab23c");
        assert_eq!(order(&[1, 3]), "a1b3c");
        assert_eq!(order(&[]), "abc");
        // Another order.
        assert_eq!(order(&[2, 3, 1]), "ab231c");
        assert_eq!(order(&[1, 3, 2]), "a1b32c");
    }
}
