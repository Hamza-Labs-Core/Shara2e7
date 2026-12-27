// SPDX-License-Identifier: MPL-2.0
//! Read an internal package only on request. OLE relationships never enter
//! the renderer's list of links. Never use paths supplied by the package.
use super::*;
use crate::edit::{KeptKind, SlideElement};
use std::io::{Cursor, Read};

impl SlideElement {
    /// Suggested leaf name and bytes for the host's explicit Save a Copy dialog.
    pub fn embedded_file(&self) -> Option<(String, Arc<[u8]>)> {
        if !matches!(
            self.kind,
            ElementKind::Kept {
                what: KeptKind::Ole,
                ..
            }
        ) {
            return None;
        }
        let source = self.origin.get()?;
        let parts = source.deck.parts()?;
        let doc = parse(parts, &source.path).ok()?;
        let object = content::at(doc.root(), &source.range).ok()?;
        let rels = relations(parts, &source.path).ok()?;
        for ole in object.descendants().filter(|n| n.tag() == "oleObj") {
            let Some(id) = ole.attribute((NS_R, "id")) else {
                continue;
            };
            let Some(file) = rels
                .iter()
                .find(|r| {
                    r.id == id
                        && !r.external
                        && matches!(package::role(&r.kind), "oleObject" | "package")
                })
                .and_then(|r| r.part.as_deref())
                .filter(|p| p.starts_with("ppt/embeddings/"))
            else {
                continue;
            };
            if let Some(bytes) = parts.get(file) {
                return Some(extract(bytes, file, ole.a("progId")));
            }
        }
        None
    }
}

fn suggested(name: &str) -> String {
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext)
        .filter(|ext| {
            !ext.is_empty() && ext.len() <= 12 && ext.bytes().all(|c| c.is_ascii_alphanumeric())
        })
        .unwrap_or("bin");
    format!("attachment.{ext}")
}

fn extract(bytes: &Arc<[u8]>, name: &str, program: &str) -> (String, Arc<[u8]>) {
    let Ok(mut compound) = cfb::CompoundFile::open(Cursor::new(bytes.as_ref())) else {
        return (suggested(name), bytes.clone());
    };
    for path in ["/Package", "/\u{1}Ole10Native"] {
        let Ok(stream) = compound.open_stream(path) else {
            continue;
        };
        let mut data = Vec::new();
        if stream
            .take(bytes.len() as u64 + 1)
            .read_to_end(&mut data)
            .is_err()
            || data.is_empty()
            || data.len() > bytes.len()
        {
            continue;
        }
        if path == "/Package" {
            let filename = package_name(&data).unwrap_or("attachment.bin");
            return (filename.into(), data.into());
        }
        if let Some((file, contents)) = native(&data) {
            return (suggested(&String::from_utf8_lossy(file)), contents.into());
        }
    }
    // A legacy workbook needs the complete compound file, including its
    // workbook stream, accompanying storages and directory.
    let name = if compound.is_stream("/Workbook") || compound.is_stream("/Book") {
        "attachment.xls"
    } else if compound.is_stream("/WordDocument") {
        "attachment.doc"
    } else if compound.is_stream("/PowerPoint Document") {
        "attachment.ppt"
    } else if program == "Package" {
        "attachment.bin"
    } else {
        name
    };
    (suggested(name), bytes.clone())
}

fn package_name(data: &[u8]) -> Option<&'static str> {
    let mut zip = zip::ZipArchive::new(Cursor::new(data)).ok()?;
    let mut types = String::new();
    zip.by_name("[Content_Types].xml")
        .ok()?
        .take(256 * 1024)
        .read_to_string(&mut types)
        .ok()?;
    let macros = types.contains("macroEnabled");
    Some(if types.contains("/xl/workbook.bin") {
        "attachment.xlsb"
    } else if types.contains("/xl/workbook.xml") {
        if macros {
            "attachment.xlsm"
        } else {
            "attachment.xlsx"
        }
    } else if types.contains("/word/document.xml") {
        if macros {
            "attachment.docm"
        } else {
            "attachment.docx"
        }
    } else if types.contains("/ppt/presentation.xml") {
        if macros {
            "attachment.pptm"
        } else {
            "attachment.pptx"
        }
    } else {
        "attachment.zip"
    })
}

fn native(data: &[u8]) -> Option<(&[u8], &[u8])> {
    fn word(data: &mut &[u8]) -> Option<usize> {
        let (a, tail) = data.split_first_chunk::<4>()?;
        *data = tail;
        Some(u32::from_le_bytes(*a) as usize)
    }
    fn string<'a>(data: &mut &'a [u8]) -> Option<&'a [u8]> {
        let n = data.iter().position(|&c| c == 0)?;
        let s = &data[..n];
        *data = &data[n + 1..];
        Some(s)
    }
    let mut rest = data;
    let total = word(&mut rest)?;
    let mut rest = rest.get(..total)?;
    if !rest.starts_with(&[2, 0]) {
        return Some((b"file.bin", rest));
    }
    rest = &rest[2..];
    let label = string(&mut rest)?;
    string(&mut rest)?;
    word(&mut rest)?;
    let command = word(&mut rest)?;
    rest = rest.get(command..)?;
    let size = word(&mut rest)?;
    Some((label, rest.get(..size)?))
}

#[test]
fn package_paths_and_truncated_native_payloads() {
    let mut data = vec![0; 4];
    data.extend_from_slice(b"\x02\0../danger.exe\0C:\\temp\0\0\0\0\0\x01\0\0\0\0\x03\0\0\0abc");
    let len = data.len() as u32 - 4;
    data[..4].copy_from_slice(&len.to_le_bytes());
    let (name, bytes) = native(&data).unwrap();
    assert_eq!(suggested(&String::from_utf8_lossy(name)), "attachment.exe");
    assert_eq!(bytes, b"abc");
    assert!(native(&data[..data.len() - 1]).is_none());
    assert_eq!(suggested("a.exe:stream"), "attachment.bin");
}

#[test]
fn compound_package_extracts_the_inner_macro_workbook() {
    use std::io::Write;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "[Content_Types].xml",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(br#"<Types><Override PartName="/xl/workbook.xml" ContentType="application/vnd.ms-excel.sheet.macroEnabled.main+xml"/></Types>"#).unwrap();
    let package = zip.finish().unwrap().into_inner();
    let mut compound = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    compound
        .create_stream("/Package")
        .unwrap()
        .write_all(&package)
        .unwrap();
    let bytes = compound.into_inner().into_inner();
    let (name, payload) = extract(
        &bytes.into(),
        "oleObject1.bin",
        "Excel.SheetMacroEnabled.12",
    );
    assert_eq!(name, "attachment.xlsm");
    assert_eq!(payload.as_ref(), package.as_slice());
}
