// SPDX-License-Identifier: MPL-2.0
//! A formatting edit establishes a new XML baseline for subsequent text edits.
//! The original part stays in the deck, shared by untouched slides and undo.
use super::{DeckSession, EditableSlide};
use crate::{
    Element, N,
    keep::{
        self, Patch, escape,
        notes::{self, Lost},
    },
};
use anyhow::{Context, Result, ensure};
use roxmltree::Document;
use std::{fmt::Write as _, ops::Range, sync::Arc};

#[derive(Debug, PartialEq)]
pub(crate) struct Page {
    pub(crate) xml: String,
    pub(crate) words: String,
    lost: Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteFormat {
    Bold,
    Italic,
    Underline,
    Bullets,
    Numbers,
    Left,
    Right,
}

pub struct NoteLine {
    pub rtl: bool,
    pub right: bool,
    pub marker: String,
    pub runs: Vec<NoteRun>,
}

pub struct NoteRun {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

fn parse(xml: &str) -> Result<Document<'_>> {
    crate::write::check_xml_budget(xml, 0)?;
    Ok(Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            nodes_limit: 100_000,
            ..Default::default()
        },
    )?)
}

fn paragraphs<'a>(root: N<'a>) -> impl Iterator<Item = N<'a>> {
    root.descendants()
        .filter(|n| n.tag() == "sp" && matches!(n.find("ph").a("type"), "" | "body"))
        .flat_map(|n| n.child("txBody").children().filter(|n| n.tag() == "p"))
}

impl EditableSlide {
    pub(crate) fn note_xml(&self) -> Result<Option<(String, Lost)>> {
        let mut lost = Lost::default();
        let original;
        let (xml, words) = if let Some(page) = &self.formatted_notes {
            lost = page.lost.clone();
            (page.xml.as_str(), &page.words)
        } else {
            let Some(o) = self.origin.get() else {
                return Ok(None);
            };
            let Some(parts) = o.deck.parts() else {
                return Ok(None);
            };
            let Some(path) =
                keep::lead(parts, &o.path, "notesSlide").filter(|p| parts.contains_key(p))
            else {
                return Ok(None);
            };
            original = keep::parse(parts, &path)?;
            (original.input_text(), &o.notes)
        };
        if words == &self.notes {
            return Ok(Some((xml.to_owned(), lost)));
        }
        let doc = parse(xml)?;
        Ok(
            notes::write(xml, doc.root(), &self.notes).map(|(xml, count)| {
                lost.links += count.links;
                lost.fields += count.fields;
                (xml, lost)
            }),
        )
    }

    pub(crate) fn note_page(&self) -> Result<(String, Lost)> {
        match self.note_xml()? {
            Some(page) => Ok(page),
            None => Ok((crate::write::build_notes_xml(&self.notes)?, Lost::default())),
        }
    }

    pub fn note_lines(&self) -> Result<Vec<NoteLine>> {
        if self.notes.is_empty() {
            return Ok(vec![]);
        }
        if self.formatted_notes.is_none()
            && let Some(o) = self.origin.get()
            && self.notes == o.notes
            && let Some(parts) = o.deck.parts()
            && let Some(path) = keep::lead(parts, &o.path, "notesSlide")
        {
            return Ok(lines(&keep::parse(parts, &path)?));
        }
        let (xml, _) = self.note_page()?;
        Ok(lines(&parse(&xml)?))
    }
}

impl crate::Deck {
    /// Notes for a presentation opened for reading, before an edit session exists.
    pub fn note_lines(&self, index: usize) -> Result<Vec<NoteLine>> {
        if let crate::DeckSource::Pptx(source) = &self.inner.source
            && let Some(Some(path)) = source.slides.get(index)
            && let Some(part) = keep::lead(source.parts(), path, "notesSlide")
        {
            return Ok(lines(&keep::parse(source.parts(), &part)?));
        }
        Ok(vec![])
    }
}

fn lines(doc: &Document) -> Vec<NoteLine> {
    let mut number = 0usize;
    let mut out = Vec::new();
    for line in paragraphs(doc.root()).flat_map(notes::lines_of) {
        let pr = line.paragraph.child("pPr");
        let auto = pr.child("buAutoNum");
        let marker = if line.after.is_some() {
            String::new()
        } else if auto.is_element() {
            number = auto
                .a("startAt")
                .parse()
                .unwrap_or(number.saturating_add(1));
            format!("{number}.")
        } else {
            number = 0;
            pr.child("buChar").a("char").to_owned()
        };
        let runs = line
            .runs
            .into_iter()
            .map(|(n, text)| {
                let style = n.child("rPr");
                NoteRun {
                    text,
                    bold: style.yes("b"),
                    italic: style.yes("i"),
                    underline: !matches!(style.a("u"), "" | "none"),
                }
            })
            .collect();
        out.push(NoteLine {
            rtl: pr.yes("rtl"),
            right: pr.a("algn") == "r" || (pr.a("algn").is_empty() && pr.yes("rtl")),
            marker,
            runs,
        });
    }
    out
}

impl DeckSession {
    /// The selection is in UTF-8 bytes, as in the notes text field.
    pub fn format_notes(
        &mut self,
        index: usize,
        selection: Range<usize>,
        style: NoteFormat,
    ) -> Result<()> {
        let slide = self.slide(index).context("missing slide")?;
        ensure!(
            slide.notes.get(selection.clone()).is_some(),
            "invalid notes selection"
        );
        let (xml, lost) = slide.note_page()?;
        let doc = parse(&xml)?;
        let mut patch = Patch::new(&xml);
        let mut at = 0usize;
        let mut turn_on = None;
        for p in paragraphs(doc.root()) {
            let start = at;
            for line in notes::lines_of(p) {
                for (run, text) in line.runs {
                    let end = at + text.len();
                    let part = selection.start.saturating_sub(at)
                        ..selection.end.min(end).saturating_sub(at);
                    if !part.is_empty() && run.tag() == "r" {
                        let pr = run.child("rPr");
                        let attr = match style {
                            NoteFormat::Bold => Some(("b", pr.yes("b"), "1", "0")),
                            NoteFormat::Italic => Some(("i", pr.yes("i"), "1", "0")),
                            NoteFormat::Underline => {
                                Some(("u", !matches!(pr.a("u"), "" | "none"), "sng", "none"))
                            }
                            _ => None,
                        };
                        if let Some((key, active, on, off)) = attr {
                            let value = if *turn_on.get_or_insert(!active) {
                                on
                            } else {
                                off
                            };
                            ensure!(text.get(part.clone()).is_some(), "invalid run selection");
                            change_run(&mut patch, run, &text, part, key, value);
                        }
                    }
                    at = end;
                }
                at += 1;
            }
            if selection.start < at && (selection.end > start || selection.start == start) {
                change_paragraph(&mut patch, p, style, &mut turn_on);
            }
        }
        if patch.is_empty() {
            return Ok(());
        }
        let changed = patch.finish(0..xml.len());
        parse(&changed)?;
        let page = Page {
            xml: changed,
            words: slide.notes.clone(),
            lost,
        };
        self.push_undo();
        self.slides[index].formatted_notes = Some(Arc::new(page));
        Ok(())
    }
}

fn change_run(patch: &mut Patch, run: N, text: &str, part: Range<usize>, key: &str, value: &str) {
    let xml = run.document().input_text();
    let pr = run.child("rPr");
    let original = if pr.is_element() {
        &xml[pr.range()]
    } else {
        ""
    };
    let changed = if pr.is_element() {
        let mut local = Patch::new(xml);
        local.attr(pr, key, Some(value));
        local.finish(pr.range())
    } else {
        format!(r#"<a:rPr {key}="{value}"/>"#)
    };
    let mut out = String::new();
    for (words, look) in [
        (&text[..part.start], original),
        (&text[part.clone()], changed.as_str()),
        (&text[part.end..], original),
    ] {
        if !words.is_empty() {
            let _ = write!(out, "<a:r>{look}<a:t>{}</a:t></a:r>", escape(words));
        }
    }
    patch.replace(run.range(), out);
}

fn change_paragraph(patch: &mut Patch, p: N, style: NoteFormat, turn_on: &mut Option<bool>) {
    let pr = p.child("pPr");
    let new = match style {
        NoteFormat::Left | NoteFormat::Right => {
            let (rtl, align) = if style == NoteFormat::Right {
                ("1", "r")
            } else {
                ("0", "l")
            };
            if pr.is_element() {
                patch.attr(pr, "rtl", Some(rtl));
                patch.attr(pr, "algn", Some(align));
                return;
            }
            format!(r#"<a:pPr rtl="{rtl}" algn="{align}"/>"#)
        }
        NoteFormat::Bullets | NoteFormat::Numbers => {
            let (tag, mark) = if style == NoteFormat::Numbers {
                ("buAutoNum", r#"<a:buAutoNum type="arabicPeriod"/>"#)
            } else {
                ("buChar", r#"<a:buChar char="•"/>"#)
            };
            let mark = if *turn_on.get_or_insert(!pr.child(tag).is_element()) {
                mark
            } else {
                "<a:buNone/>"
            };
            if pr.is_element() {
                for child in pr.children().filter(|c| c.tag().starts_with("bu")) {
                    patch.remove(child);
                }
                patch.insert(pr, &["tabLst", "defRPr", "extLst"], mark);
                return;
            }
            format!("<a:pPr>{mark}</a:pPr>")
        }
        _ => return,
    };
    patch.insert(p, &["r", "fld", "br", "endParaRPr"], &new);
}
