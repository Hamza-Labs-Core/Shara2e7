// SPDX-License-Identifier: MPL-2.0
//! Non-visual properties of one object, including a whole group.
use super::*;
use crate::{
    Element, N,
    keep::{Patch, escape_attr},
};

#[derive(Clone, Default, PartialEq, Eq)]
pub struct ObjectInfo {
    /// None requests a generated name on first save. An explicit empty name is retained.
    pub name: Option<String>,
    pub description: String,
    pub title: String,
    pub decorative: bool,
    pub hidden: bool,
    pub(crate) edited: bool,
}

impl std::fmt::Debug for ObjectInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ObjectInfo")
            .field("decorative", &self.decorative)
            .field("hidden", &self.hidden)
            .finish_non_exhaustive()
    }
}

fn properties(object: N) -> N {
    object
        .children()
        .find(|c| c.tag().starts_with("nv"))
        .unwrap_or(object.document().root())
        .child("cNvPr")
}

fn decorative(n: N) -> N {
    let list = n.child("extLst");
    if !list.is_element() {
        return n.document().root();
    }
    list.descendants()
        .find(|c| c.has_tag_name((ObjectInfo::DECORATIVE, "decorative")))
        .unwrap_or(n.document().root())
}

impl ObjectInfo {
    pub(crate) const DECORATIVE: &'static str =
        "http://schemas.microsoft.com/office/drawing/2017/decorative";

    fn read(object: N) -> Self {
        let n = properties(object);
        Self {
            name: n.attribute("name").map(str::to_owned),
            description: n.a("descr").into(),
            title: n.a("title").into(),
            decorative: decorative(n).yes("val"),
            hidden: n.yes("hidden"),
            edited: false,
        }
    }

    pub(crate) fn for_element(object: N, kind: &ElementKind) -> Self {
        let mut info = Self::read(object);
        if matches!(kind, ElementKind::Image { .. }) {
            info.description = String::new();
        }
        info
    }
    pub(crate) fn parents(
        object: N,
        groups: &[u64],
        previous: Option<&SlideElement>,
    ) -> Vec<Arc<Self>> {
        let mut parents: Vec<_> = object
            .ancestors()
            .skip(1)
            .filter(|p| p.tag() == "grpSp")
            .take(groups.len())
            .collect();
        parents.reverse();
        groups
            .iter()
            .enumerate()
            .map(|(depth, id)| {
                if let Some(el) = previous
                    && el.groups.get(depth) == Some(id)
                {
                    return el.group_info[depth].clone();
                }
                Arc::new(
                    parents
                        .get(depth)
                        .copied()
                        .map(Self::read)
                        .unwrap_or_default(),
                )
            })
            .collect()
    }

    pub(super) fn bytes(&self) -> usize {
        self.name.as_ref().map_or(0, String::len) + self.title.len() + self.description.len()
    }

    fn extension() -> String {
        format!(
            r#"<a:ext uri="{{C183D7F6-B498-43B3-948B-1728B52AA6E4}}"><adec:decorative xmlns:adec="{}" val="1"/></a:ext>"#,
            Self::DECORATIVE
        )
    }

    pub(crate) fn xml(&self, id: u32, kind: &str) -> String {
        let name = self.name.clone().unwrap_or_else(|| format!("{kind} {id}"));
        let mut xml = format!(r#"<p:cNvPr id="{id}" name="{}""#, escape_attr(&name));
        for (key, value) in [("descr", &self.description), ("title", &self.title)] {
            if !value.is_empty() || (kind == "Image" && key == "descr") {
                xml.push_str(&format!(r#" {key}="{}""#, escape_attr(value)));
            }
        }
        if self.hidden {
            xml.push_str(r#" hidden="1""#);
        }
        if self.decorative {
            xml.push_str(&format!(
                "><a:extLst>{}</a:extLst></p:cNvPr>",
                Self::extension()
            ));
        } else {
            xml.push_str("/>");
        }
        xml
    }

    pub(crate) fn patch(&self, patch: &mut Patch, object: N) {
        let n = properties(object);
        if !n.is_element() {
            return;
        }
        for (key, value) in [
            ("name", self.name.as_deref()),
            ("descr", Some(self.description.as_str())),
        ] {
            if let Some(value) = value
                && n.a(key) != value
            {
                patch.attr(n, key, Some(value));
            }
        }
        let flag = decorative(n);
        if self.decorative == flag.yes("val") {
            return;
        }
        if flag.is_element() {
            patch.attr(flag, "val", Some(if self.decorative { "1" } else { "0" }));
        } else {
            let list = n.child("extLst");
            if list.is_element() {
                patch.append(list, &Self::extension());
            } else {
                patch.append(n, &format!("<a:extLst>{}</a:extLst>", Self::extension()));
            }
        }
    }
}

impl SlideElement {
    pub(crate) fn object_info(&self) -> ObjectInfo {
        let mut info = self.info.clone();
        if let ElementKind::Image { alt, .. } = &self.kind {
            info.description.clone_from(alt);
        }
        info
    }
}

impl EditableSlide {
    /// Only a single object or a complete group can be described as one.
    pub fn object_info(&self, ids: &[u64]) -> Option<ObjectInfo> {
        let el = self.element(*ids.first()?)?;
        let depth = self.scope(ids).len();
        if let Some(group) = el.groups.get(depth) {
            if !ids.iter().all(|id| {
                self.element(*id)
                    .is_some_and(|e| e.groups.get(depth) == Some(group))
            }) {
                return None;
            }
            Some((*el.group_info[depth]).clone())
        } else if ids.len() == 1 {
            Some(el.object_info())
        } else {
            None
        }
    }
}

impl DeckSession {
    pub fn set_object_info(
        &mut self,
        index: usize,
        ids: &[u64],
        mut info: ObjectInfo,
    ) -> Result<()> {
        let slide = self.slide(index).context("missing slide")?;
        let old = slide.object_info(ids).context("choose one object")?;
        // These properties are preserved, not edited by the accessibility pane.
        if info.name.is_none() {
            info.name.clone_from(&old.name);
        }
        info.title.clone_from(&old.title);
        info.hidden = old.hidden;
        info.edited = old.edited;
        if info == old {
            return Ok(());
        }
        ensure!(
            info.name.as_ref().is_none_or(|s| s.len() <= 4096)
                && (info.description == old.description
                    || info.description.len() <= MAX_ALT_TEXT_BYTES),
            "object text too long"
        );
        let depth = slide.scope(ids).len();
        let group = slide
            .element(ids[0])
            .and_then(|e| e.groups.get(depth))
            .copied();
        let added = info.bytes().saturating_sub(old.bytes());
        ensure!(
            slide.body_text_bytes() + added <= MAX_SLIDE_BODY_TEXT_BYTES
                && self.total_text_bytes() + added <= MAX_DECK_TEXT_BYTES,
            "object text budget exceeded"
        );
        info.edited = true;
        self.push_undo();
        let slide = &mut self.slides[index];
        if let Some(group) = group {
            let info = Arc::new(info);
            for el in &mut slide.elements {
                if el.groups.get(depth) == Some(&group) {
                    el.group_info[depth] = info.clone();
                }
            }
        } else {
            let el = slide.element_mut(ids[0])?;
            if let ElementKind::Image { alt, .. } = &mut el.kind {
                *alt = std::mem::take(&mut info.description);
            }
            if let ElementKind::Kept { name, .. } = &mut el.kind {
                *name = [
                    info.description.as_str(),
                    info.title.as_str(),
                    info.name.as_deref().unwrap_or_default(),
                ]
                .into_iter()
                .find(|s| !s.trim().is_empty())
                .unwrap_or_default()
                .to_owned();
            }
            el.info = info;
        }
        self.trim_history();
        Ok(())
    }
}
