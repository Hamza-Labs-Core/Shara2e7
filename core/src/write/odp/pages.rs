// SPDX-License-Identifier: MPL-2.0
//! A page of the original file is more than the objects the editor knows. When some of
//! those change, the rest stays as it was, and where it was between them.
use super::*;
use crate::edit::Side;
use std::{borrow::Cow, collections::HashMap};

/// What a save over an OpenDocument file has to write anew.
#[derive(Debug, Default)]
pub struct OdpRewrites<'a> {
    /// The elements that do not keep their original XML, or have none.
    pub elements: Vec<&'a SlideElement>,
    /// Whether an embedded object or a 3D scene was changed or deleted. The editor has
    /// only a picture of it.
    pub embedded: bool,
    /// Whether any other drawing that the editor shows as a picture was changed or deleted.
    pub rasterized: bool,
    /// Whether a clip in the package is still on a page. A flat file has no place for it.
    pub media: bool,
}

/// Compare a presentation with the file it came from. The arguments are those of
/// [`write_odp_format_bytes`](super::write_odp_format_bytes).
pub fn odp_rewrites<'a>(
    deck: &'a DeckSession,
    (bytes, baseline): (&[u8], &[EditableSlide]),
) -> Result<OdpRewrites<'a>> {
    let parts = crate::odp::unpack_any(bytes)?;
    let source = source_part(&parts, "content.xml")?;
    let doc = Document::parse(source)?;
    let pages: Vec<_> = crate::odp::pages(&doc).collect();
    let objects = crate::odp::object_children(&parts)?;
    let mut found = OdpRewrites::default();
    for slide in deck.slides() {
        let original = baseline
            .iter()
            .position(|old| old.id == slide.id)
            .and_then(|i| Some((&baseline[i], *pages.get(i)?, objects.get(i)?)))
            .map(|(before, page, objects)| {
                let exact = !deck.designs_edited;
                Original::new(source, before, page, objects, slide, exact)
            });
        let Some(original) = original else {
            found.elements.extend(&slide.elements);
            continue;
        };
        found.embedded |= original.loses_embedded(slide);
        found.rasterized |= original.loses_drawing(slide);
        found.media |= original.has_clips(slide, &parts);
        let own_master = original.changes_master(slide) || deck.designs_edited;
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

/// A page of the original file, for the slide it has become.
pub(super) struct Original<'a> {
    before: &'a EditableSlide,
    /// The objects of the elements by ID, each with its place on the page.
    objects: HashMap<u64, (usize, &'a SlideElement, Node<'a, 'a>)>,
    /// The other objects, with their places.
    foreign: Vec<(usize, Node<'a, 'a>)>,
    /// What comes before and after all objects.
    pub(super) first: Vec<&'a str>,
    pub(super) last: Vec<&'a str>,
    pub(super) notes: Option<&'a str>,
    /// The elements up to here are on the page in another form, which stays: that of a
    /// slide the editor has only a picture of.
    pub(super) skip: usize,
    /// Whether the design is as it was, so objects can go back as they were.
    exact: bool,
    source: &'a str,
    /// Objects that nothing in the editor stands for, and that go.
    dropped: Vec<Node<'a, 'a>>,
}

impl<'a> Original<'a> {
    pub(super) fn new(
        source: &'a str,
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
            first: vec![],
            last: vec![],
            notes: None,
            skip: if whole { before.elements.len() } else { 0 },
            exact,
            source,
            dropped: vec![],
        };
        let mut known = known.map(Vec::into_iter);
        for (place, (i, child)) in crate::odp::painted(page).into_iter().enumerate() {
            let xml = &source[child.range()];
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
                        out.foreign.push((place, child));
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

    pub(super) fn changes_master(&self, slide: &EditableSlide) -> bool {
        let is_master = |e: &&SlideElement| e.odp_node == Some(Object::Master);
        self.before
            .elements
            .iter()
            .filter(is_master)
            .ne(slide.elements.iter().filter(is_master))
    }

    pub(super) fn has(&self, el: &SlideElement) -> bool {
        self.objects.contains_key(&el.id)
    }

    /// The original XML of an element that is as it was.
    pub(super) fn verbatim(&self, el: &SlideElement) -> Option<Cow<'a, str>> {
        let (_, before, object) = self.objects.get(&el.id)?;
        (self.exact && *before == el).then(|| unnumbered(self.source, *object))
    }

    /// The objects that the next file does not have as they were.
    fn changed(
        &self,
        slide: &EditableSlide,
    ) -> impl Iterator<Item = (&SlideElement, Node<'a, 'a>)> {
        self.objects
            .iter()
            .filter(move |(id, _)| {
                slide
                    .element(**id)
                    .is_none_or(|el| self.verbatim(el).is_none())
            })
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

    fn has_clips(&self, slide: &EditableSlide, parts: &Parts) -> bool {
        let objects = self.objects.iter();
        let here = objects
            .filter(|(id, _)| slide.element(**id).is_some())
            .map(|(_, (_, _, object))| *object);
        self.foreign
            .iter()
            .map(|(_, object)| *object)
            .chain(here)
            .flat_map(|object| object.descendants())
            .filter(|n| n.tag_name().name() == "plugin")
            .filter_map(|n| crate::resolve("content.xml", attr(n, "href")?))
            .any(|path| parts.contains_key(&path))
    }

    pub(super) fn foreign(&self) -> usize {
        self.foreign.len()
    }

    /// What goes before each of these elements, and after the last. Every foreign object
    /// has as many of the original objects on the other side of it as it must, and no more.
    /// Those that somebody brought to the front or the back don't count: they go to that
    /// side of it.
    pub(super) fn between(&self, slide: &EditableSlide, elements: &[&SlideElement]) -> Vec<String> {
        let mut places: Vec<_> = elements
            .iter()
            .map(|el| self.objects.get(&el.id).map(|(place, ..)| *place))
            .collect();
        // Back in their old order, nobody has moved.
        let same_order = places.iter().flatten().is_sorted();
        let mut behind = vec![false; places.len()];
        for ((el, place), behind) in elements.iter().zip(&mut places).zip(&mut behind) {
            if let Some(side) = slide.stacked.get(el.id)
                && (place.is_none() || !same_order)
            {
                *place = None;
                *behind = side == Side::Back;
            }
        }
        let mut out = vec![String::new(); places.len() + 1];
        for (own, object) in &self.foreign {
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
            let mut at = best.1;
            for (i, (&place, &is_behind)) in places.iter().zip(&behind).enumerate().skip(best.1) {
                if place.is_some() {
                    break;
                }
                if is_behind {
                    at = i + 1;
                }
            }
            out[at].push_str(&unnumbered(self.source, *object));
        }
        out
    }
}

/// The attributes of a page that the editor has no say in, and the names they and the
/// objects on the page need.
pub(super) fn attributes(source: &str, page: Node, designed: bool) -> String {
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
        let original = Original::new(xml, &before, page, &[1, 3, 4], &slide, true);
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
