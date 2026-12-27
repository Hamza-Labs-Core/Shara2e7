// SPDX-License-Identifier: MPL-2.0
use super::{DeckSession, EditableSlide};
use crate::{
    Element, Parts,
    keep::{PRESENTATION, parse},
};
use anyhow::{Result, ensure};
use std::{
    collections::HashMap,
    hash::{BuildHasher, RandomState},
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub id: String,
    pub name: String,
    pub len: usize,
}

/// The last explicit boundaries. Slide edits are projected onto these by
/// stable slide id, so moving a slide back restores its original section.
#[derive(Debug, Default)]
pub(crate) struct Sections {
    groups: Vec<Section>,
    positions: HashMap<u64, (usize, usize)>,
    pub(crate) edited: bool,
}

impl Sections {
    pub(super) fn bytes(&self) -> usize {
        self.positions.len() * 32
            + self
                .groups
                .iter()
                .map(|g| size_of::<Section>() + g.name.len() + g.id.len())
                .sum::<usize>()
    }

    pub(super) fn read(parts: &Parts, slides: &[EditableSlide]) -> Self {
        let Ok(doc) = parse(parts, PRESENTATION) else {
            return Self::default();
        };
        let root = doc.root_element();
        let Some(list) = root
            .child("extLst")
            .children()
            .filter(|n| n.tag() == "ext")
            .flat_map(|n| n.children())
            .find(|n| n.tag() == "sectionLst")
        else {
            return Self::default();
        };
        let mut groups = vec![];
        let mut owners = HashMap::new();
        for n in list.children().filter(|n| n.tag() == "section") {
            for id in n
                .child("sldIdLst")
                .children()
                .filter_map(|n| n.attribute("id"))
            {
                owners.entry(id).or_insert(groups.len());
            }
            groups.push(Section {
                id: n.attribute("id").unwrap_or_default().into(),
                name: n.attribute("name").unwrap_or_default().into(),
                len: 0,
            });
        }
        let mut positions = HashMap::new();
        for (i, (slide, n)) in slides
            .iter()
            .zip(
                root.child("sldIdLst")
                    .children()
                    .filter(|n| n.tag() == "sldId"),
            )
            .enumerate()
        {
            if let Some(owner) = n.attribute("id").and_then(|id| owners.get(id)) {
                positions.insert(slide.id, (i, *owner));
            }
        }
        Self {
            groups,
            positions,
            edited: false,
        }
    }
}

pub(crate) fn membership(
    own: &[Option<usize>],
    was: &[Option<usize>],
    moved: &[bool],
) -> Vec<usize> {
    if own.iter().flatten().is_sorted() {
        let mut current = own.iter().flatten().next().copied().unwrap_or(0);
        return own
            .iter()
            .map(|item| {
                current = item.unwrap_or(current);
                current
            })
            .collect();
    }
    // Slides nobody moved keep their section, and so do as many others as fit
    // between them: of several ways, the one with the most slides that still
    // follow each other as before.
    let mut best: Vec<((usize, usize, usize), Option<usize>)> = vec![];
    for (i, section) in own.iter().enumerate() {
        let after = |j: usize| {
            let (still, length, kept) = best[j].0;
            let kept = kept + usize::from(was[j] < was[i]);
            (still + usize::from(!moved[i]), length + 1, kept)
        };
        let before = (0..i)
            .filter(|j| section.is_some() && own[*j].is_some() && own[*j] <= *section)
            .max_by_key(|j| after(*j));
        let alone = match section {
            Some(_) => (usize::from(!moved[i]), 1, 0),
            None => (0, 0, 0),
        };
        let score = before.map_or(alone, after);
        best.push((score, before));
    }
    let mut stays = vec![false; own.len()];
    let mut at = (0..own.len())
        .filter(|i| own[*i].is_some())
        .max_by_key(|i| best[*i].0);
    while let Some(i) = at {
        stays[i] = true;
        at = best[i].1;
    }
    let mut section = (0..own.len())
        .find(|i| stays[*i])
        .and_then(|i| own[i])
        .unwrap_or(0);

    own.iter()
        .zip(stays)
        .map(|(owner, stay)| {
            if stay {
                section = owner.unwrap_or(section);
            }
            section
        })
        .collect()
}

impl DeckSession {
    pub fn sections(&self) -> Vec<Section> {
        let mut groups = self.sections.groups.clone();
        if groups.is_empty() {
            return groups;
        }
        for group in &mut groups {
            group.len = 0;
        }
        let (was, own): (Vec<_>, Vec<_>) = self
            .slides
            .iter()
            .map(|slide| {
                self.sections
                    .positions
                    .get(&slide.id)
                    .map_or((None, None), |(index, owner)| (Some(*index), Some(*owner)))
            })
            .unzip();
        let moved: Vec<_> = self.slides.iter().map(|s| s.moved).collect();
        for owner in membership(&own, &was, &moved) {
            groups[owner].len += 1;
        }
        groups
    }

    fn set_sections(&mut self, groups: Vec<Section>) {
        let mut positions = HashMap::new();
        let mut slides = self.slides.iter_mut().enumerate();
        for (owner, g) in groups.iter().enumerate() {
            for (i, s) in slides.by_ref().take(g.len) {
                positions.insert(s.id, (i, owner));
                s.moved = false;
            }
        }
        self.sections = Arc::new(Sections {
            groups,
            positions,
            edited: true,
        });
    }

    /// Split before a slide. On the first split, name the preceding slides too.
    pub fn add_section(&mut self, at: usize, name: &str, first: &str) -> Result<()> {
        ensure!(at < self.slide_count(), "invalid slide");
        let mut groups = self.sections();
        let new = |name: &str, len| -> Result<Section> {
            check_name(name)?;
            let random = RandomState::new();
            let a = random.hash_one(0);
            let b = random.hash_one(1);
            let id = format!(
                "{{{:08X}-{:04X}-4{:03X}-8{:03X}-{:012X}}}",
                a >> 32,
                (a >> 16) & 65535,
                a & 4095,
                b >> 52,
                b & 0xffffffffffff
            );
            Ok(Section {
                id,
                name: name.into(),
                len,
            })
        };
        if groups.is_empty() {
            if at > 0 {
                groups.push(new(first, at)?);
            }
            groups.push(new(name, self.slide_count() - at)?);
        } else {
            let mut offset = at;
            for (i, group) in groups.iter_mut().enumerate() {
                if offset < group.len {
                    let next = new(name, group.len - offset)?;
                    group.len = offset;
                    groups.insert(i + 1, next);
                    break;
                }
                offset -= group.len;
            }
        }
        self.push_undo();
        self.set_sections(groups);
        Ok(())
    }

    pub fn rename_section(&mut self, index: usize, name: &str) -> Result<()> {
        check_name(name)?;
        let mut groups = self.sections();
        ensure!(index < groups.len(), "invalid section");
        if groups[index].name != name {
            groups[index].name = name.into();
            self.push_undo();
            self.set_sections(groups);
        }
        Ok(())
    }

    pub fn remove_section(&mut self, index: usize) -> Result<()> {
        let mut groups = self.sections();
        ensure!(index < groups.len(), "invalid section");
        let removed = groups.remove(index);
        if !groups.is_empty() {
            groups[index.saturating_sub(1)].len += removed.len;
        }
        self.push_undo();
        self.set_sections(groups);
        Ok(())
    }

    pub fn move_section(&mut self, from: usize, to: usize) -> Result<()> {
        let mut groups = self.sections();
        ensure!(from < groups.len() && to < groups.len(), "invalid section");
        if from == to {
            return Ok(());
        }
        let start = groups[..from].iter().map(|g| g.len).sum::<usize>();
        let group = groups.remove(from);
        let dest = groups[..to].iter().map(|g| g.len).sum::<usize>();
        self.push_undo();
        let block: Vec<_> = self.slides.drain(start..start + group.len).collect();
        self.slides.splice(dest..dest, block);
        groups.insert(to, group);
        self.set_sections(groups);
        Ok(())
    }
}

fn check_name(name: &str) -> Result<()> {
    ensure!(
        !name.trim().is_empty() && name.len() <= 4096 && !name.chars().any(char::is_control),
        "invalid section name"
    );
    Ok(())
}
