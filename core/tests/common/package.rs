// SPDX-License-Identifier: MPL-2.0
//! Small presentations built in code, changed part by part.
use shara2e7_core::{
    Box2, Deck,
    edit::{
        Crop, DeckSession, ElementKind, ImageFormat, ShapeKind, SlideAspect, SlideLayoutKind,
        TableCell, TableRow,
    },
    write::write_pptx_bytes,
};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
};

#[cfg(not(feature = "bundled-fonts"))]
#[path = "mod.rs"]
mod common;

pub const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

pub fn fonts() {
    #[cfg(not(feature = "bundled-fonts"))]
    common::register_test_font();
}

pub fn png() -> Vec<u8> {
    let mut bytes = Cursor::new(vec![]);
    image::write_buffer_with_format(
        &mut bytes,
        &[200u8; 12],
        2,
        2,
        image::ColorType::Rgb8,
        image::ImageFormat::Png,
    )
    .unwrap();
    bytes.into_inner()
}

/// The parts of a presentation by path.
#[derive(Clone)]
pub struct Package(pub BTreeMap<String, Vec<u8>>);

impl Package {
    /// Slide 1 is Arabic and has a table, slide 2 a picture and notes, slide 3
    /// is hidden. Nothing in it is more than the editor keeps.
    pub fn plain() -> Self {
        fonts();
        let mut deck =
            DeckSession::new_with_layout(SlideAspect::Widescreen16x9, SlideLayoutKind::Title, true)
                .unwrap();
        deck.add_element(
            0,
            Box2::new(60., 400., 400., 80.),
            ElementKind::Table {
                rtl: true,
                col_widths: vec![200., 200.],
                rows: vec![TableRow {
                    origin: Default::default(),
                    height: 80.,
                    cells: vec![
                        TableCell::text("المدينة", true),
                        TableCell::text("العدد", true),
                    ],
                }],
            },
        )
        .unwrap();
        deck.add_slide(None, SlideLayoutKind::TitleAndContent, false)
            .unwrap();
        deck.add_element(
            1,
            Box2::new(600., 300., 100., 100.),
            ElementKind::Image {
                format: ImageFormat::Png,
                bytes: png().into(),
                alt: "Harbour".into(),
                crop: Crop::default(),
                lock_ratio: true,
            },
        )
        .unwrap();
        deck.set_slide_notes(1, "Say hello\nمرحبا".into()).unwrap();
        deck.add_slide(None, SlideLayoutKind::Blank, false).unwrap();
        deck.add_element(
            2,
            Box2::new(100., 100., 200., 100.),
            ElementKind::Shape {
                shape: ShapeKind::Rect,
                fill: Some([20, 90, 160, 255]),
                stroke: None,
                paragraphs: vec![],
            },
        )
        .unwrap();
        deck.set_slide_hidden(2, true).unwrap();
        Self::read(&write_pptx_bytes(&deck).unwrap())
    }

    pub fn read(bytes: &[u8]) -> Self {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        let mut parts = BTreeMap::new();
        for i in 0..zip.len() {
            let mut file = zip.by_index(i).unwrap();
            let name = file.name().unwrap().into_owned();
            let mut data = vec![];
            file.read_to_end(&mut data).unwrap();
            parts.insert(name, data);
        }
        Self(parts)
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(vec![]));
        for (name, data) in &self.0 {
            zip.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    pub fn text(&self, path: &str) -> &str {
        std::str::from_utf8(self.0.get(path).unwrap_or_else(|| panic!("no {path}"))).unwrap()
    }

    /// Replace the first `from` in a part.
    pub fn swap(mut self, path: &str, from: &str, to: &str) -> Self {
        let text = self.text(path);
        assert!(text.contains(from), "{path} has no {from}");
        let text = text.replacen(from, to, 1);
        self.0.insert(path.into(), text.into());
        self
    }

    /// Add a part that `owner` leads to through `rId` + `id`.
    pub fn part(mut self, owner: &str, id: &str, kind: &str, path: &str, data: &str) -> Self {
        self.0.insert(path.into(), data.into());
        let kind = if kind.contains(':') {
            kind.to_owned()
        } else {
            format!("{REL}/{kind}")
        };
        self.rel(owner, id, &kind, &format!("/{path}"), "")
    }

    pub fn rel(self, owner: &str, id: &str, kind: &str, target: &str, more: &str) -> Self {
        let rels = match owner.rsplit_once('/') {
            Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
            None => format!("_rels/{owner}.rels"),
        };
        self.swap(
            &rels,
            "</Relationships>",
            &format!(
                r#"<Relationship Id="{id}" Type="{kind}" Target="{target}"{more}/></Relationships>"#
            ),
        )
    }

    /// The same presentation with other names for its elements than PowerPoint
    /// gives them, so that it is written anew when it is saved.
    pub fn unusual(mut self) -> Self {
        let path = "ppt/presentation.xml";
        let text = self
            .text(path)
            .replace("<p:", "<q:")
            .replace("</p:", "</q:")
            .replace("xmlns:p=", "xmlns:q=");
        self.0.insert(path.into(), text.into());
        self
    }

    pub fn open(&self) -> Deck {
        shara2e7_core::open(&self.bytes()).unwrap()
    }

    pub fn import(&self) -> DeckSession {
        DeckSession::import(&self.open(), |_| Ok(png())).unwrap().0
    }
}
