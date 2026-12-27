// SPDX-License-Identifier: MPL-2.0
//! Office password-to-open and PowerPoint's separate editing policy.
use crate::{Budget, Deck, MAX_INPUT, Parts, USUAL, unpack, xml};
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::Digest;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub fn encrypted(input: &[u8]) -> bool {
    crate::edit::legacy::check_container(input).is_ok()
        && matches!(
            msoffice_crypto::classify(input).family,
            msoffice_crypto::Family::Agile | msoffice_crypto::Family::Standard
        )
}

pub fn unlock(input: &[u8], password: &str) -> Result<Deck> {
    crate::edit::legacy::check_container(input)?;
    ensure!(password.encode_utf16().count() <= 255, "password too long");
    // Default policy requires a valid dataIntegrity MAC for Agile. The
    // Office 2007 Standard format only defines a password verifier.
    let zip = Zeroizing::new(msoffice_crypto::decrypt_ooxml(input, password)?);
    let parts = unpack(&zip, None, &USUAL)?;
    ensure!(parts.contains_key(PRESENTATION), "not a PowerPoint package");
    crate::from_parts(parts)
}

const PRESENTATION: &str = "ppt/presentation.xml";
const CUSTOM: &str = "docProps/custom.xml";
const NS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/custom-properties";
const VT: &str = "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes";
const REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/custom-properties";

#[derive(Default)]
pub struct Protection {
    password: Option<Zeroizing<String>>,
    verifier: Option<Verifier>,
    pub marked: bool,
    pub recommended: bool,
    // Apply a deliberate removal even when the original is used as the
    // patch base again during a later Save As.
    change_mark: bool,
}
struct Verifier {
    algorithm: String,
    iterations: u32,
    salt: Vec<u8>,
    expected: Vec<u8>,
}
fn digest<D: Digest>(salt: &[u8], password: &str, count: u32) -> Vec<u8> {
    let mut initial = D::new();
    initial.update(salt);
    for unit in password.encode_utf16() {
        initial.update(unit.to_le_bytes());
    }
    let mut value = initial.finalize();
    for i in 0..count {
        value = D::new()
            .chain_update(value)
            .chain_update(i.to_le_bytes())
            .finalize();
    }
    value.to_vec()
}
impl Verifier {
    fn matches(&self, password: &str) -> bool {
        if self.iterations > 1_000_000
            || self.salt.is_empty()
            || password.encode_utf16().count() > 255
        {
            return false;
        }
        let hash = match self.algorithm.as_str() {
            "4" | "SHA-1" => digest::<sha1::Sha1>(&self.salt, password, self.iterations),
            "12" | "SHA-256" => digest::<sha2::Sha256>(&self.salt, password, self.iterations),
            "13" | "SHA-384" => digest::<sha2::Sha384>(&self.salt, password, self.iterations),
            "14" | "SHA-512" => digest::<sha2::Sha512>(&self.salt, password, self.iterations),
            _ => return false,
        };
        hash.ct_eq(&self.expected).into()
    }
}
fn truth(value: &str) -> bool {
    matches!(value.trim(), "1" | "true" | "True" | "on")
}
fn part<'a>(parts: &'a Parts, key: &str) -> Result<roxmltree::Document<'a>> {
    xml(parts, key, &mut Budget::for_open(&mut Default::default()))
}
impl Protection {
    pub fn read(deck: &Deck) -> Result<Self> {
        let mut policy = Self::default();
        let Some(parts) = deck
            .parts()
            .filter(|parts| parts.contains_key(PRESENTATION))
        else {
            return Ok(policy);
        };
        let doc = part(parts, PRESENTATION)?;
        let root = doc.root_element();
        policy.recommended = root.attribute("readOnlyRecommended").is_some_and(truth);
        if let Some(node) = root.children().find(|n| n.has_tag_name("modifyVerifier")) {
            let attr = |a: &str, b: &str| {
                node.attribute(a)
                    .or_else(|| node.attribute(b))
                    .unwrap_or_default()
            };
            if node.attributes().next().is_none() {
                policy.recommended = true;
            } else {
                policy.verifier = Some(Verifier {
                    algorithm: attr("cryptAlgorithmSid", "algorithmName").into(),
                    iterations: attr("spinCount", "cryptSpinCount")
                        .parse()
                        .unwrap_or(u32::MAX),
                    salt: STANDARD
                        .decode(attr("saltData", "saltValue"))
                        .unwrap_or_default(),
                    expected: STANDARD
                        .decode(attr("hashData", "hashValue"))
                        .unwrap_or_default(),
                });
            }
        }
        if let Ok(custom) = part(parts, CUSTOM) {
            for property in custom.root_element().children().filter(|n| n.is_element()) {
                if property.children().filter_map(|n| n.text()).any(truth) {
                    match property.attribute("name") {
                        Some("_MarkAsFinal") => policy.marked = true,
                        Some("_ReadOnlyRecommended") => policy.recommended = true,
                        _ => (),
                    }
                }
            }
        }
        Ok(policy)
    }
    pub fn set_password(&mut self, password: String) -> Result<()> {
        let secret = Zeroizing::new(password);
        ensure!(secret.encode_utf16().count() <= 255, "password too long");
        self.password = Some(secret);
        Ok(())
    }
    pub fn remove_password(&mut self) {
        self.password = None;
    }
    pub fn protected(&self) -> bool {
        self.password.is_some()
    }
    pub fn requires_verifier(&self) -> bool {
        self.verifier.is_some()
    }
    pub fn can_edit(&self, password: &str) -> bool {
        self.verifier.as_ref().is_none_or(|v| v.matches(password))
    }
    pub fn mark(&mut self, value: bool) {
        self.change_mark |= self.marked != value;
        self.marked = value;
    }
    pub fn read_back(&self, bytes: &[u8], count: usize) -> bool {
        match &self.password {
            Some(password) => unlock(bytes, password),
            None => crate::open(bytes),
        }
        .is_ok_and(|d| d.len() == count)
    }
    pub fn wrap(&self, mut package: Vec<u8>) -> Result<Vec<u8>> {
        if self.change_mark || self.marked || self.requires_verifier() {
            let mut parts = unpack(&package, None, &USUAL)?;
            if self.requires_verifier() {
                ensure!(
                    part(&parts, PRESENTATION)?
                        .root_element()
                        .children()
                        .any(|n| n.has_tag_name("modifyVerifier")),
                    "missing modification verifier"
                );
            }
            if self.change_mark || self.marked {
                mark_final(&mut parts, self.marked)?;
                package = crate::write::zip_parts(&parts, zip::CompressionMethod::Deflated)?;
                if unpack(&package, None, &USUAL).is_err() {
                    package = crate::write::zip_parts(&parts, zip::CompressionMethod::Stored)?;
                }
            }
        }
        if let Some(password) = &self.password {
            let clear = Zeroizing::new(package);
            package = msoffice_crypto::encrypt_ooxml(&clear, password)?;
        }
        ensure!(package.len() <= MAX_INPUT, "protected package too large");
        Ok(package)
    }
}

fn append(parts: &mut Parts, key: &str, markup: &str) -> Result<()> {
    let doc = part(parts, key)?;
    let xml = doc.input_text();
    let root = doc.root_element();
    let mut value = xml.to_owned();
    let span = root.range();
    if xml[span.clone()].ends_with("/>") {
        let tag = xml[span.start + 1..]
            .split([' ', '/', '\n', '\t', '\r'])
            .next()
            .context("missing tag")?;
        value.replace_range(span.end - 2..span.end, &format!(">{markup}</{tag}>"));
    } else {
        let end = xml[span.clone()]
            .rfind("</")
            .context("missing closing tag")?;
        value.insert_str(span.start + end, markup);
    }
    parts.insert(key.into(), value.into_bytes().into());
    Ok(())
}
fn mark_final(parts: &mut Parts, on: bool) -> Result<()> {
    if !parts.contains_key(CUSTOM) {
        if !on {
            return Ok(());
        }
        parts.insert(
            CUSTOM.into(),
            format!(r#"<Properties xmlns="{NS}"/>"#).into_bytes().into(),
        );
        let rels = part(parts, "_rels/.rels")?;
        let mut id = String::from("rIdCustom");
        while rels
            .descendants()
            .any(|n| n.attribute("Id") == Some(id.as_str()))
        {
            id.push('x');
        }
        append(
            parts,
            "_rels/.rels",
            &format!(
                r#"<Relationship xmlns="http://schemas.openxmlformats.org/package/2006/relationships" Id="{id}" Type="{REL}" Target="{CUSTOM}"/>"#
            ),
        )?;
        append(
            parts,
            "[Content_Types].xml",
            r#"<Override xmlns="http://schemas.openxmlformats.org/package/2006/content-types" PartName="/docProps/custom.xml" ContentType="application/vnd.openxmlformats-officedocument.custom-properties+xml"/>"#,
        )?;
    }
    let doc = part(parts, CUSTOM)?;
    let mut xml = doc.input_text().to_owned();
    let mut pid = 1;
    for node in doc
        .root_element()
        .children()
        .rev()
        .filter(|n| n.is_element())
    {
        if node.attribute("name") == Some("_MarkAsFinal") {
            xml.replace_range(node.range(), "");
        } else if let Some(id) = node.attribute("pid").and_then(|s| s.parse::<u32>().ok()) {
            pid = pid.max(id);
        }
    }
    parts.insert(CUSTOM.into(), xml.into_bytes().into());
    if on {
        let id = pid.checked_add(1).context("property id limit")?;
        append(
            parts,
            CUSTOM,
            &format!(
                r#"<property xmlns="{NS}" xmlns:vt="{VT}" fmtid="{{D5CDD505-2E9C-101B-9397-08002B2CF9AE}}" pid="{id}" name="_MarkAsFinal"><vt:bool>true</vt:bool></property>"#
            ),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        edit::{DeckSession, SlideAspect},
        write::write_pptx_bytes,
    };
    use std::io::{Cursor, Read, Seek, Write};
    fn presentation() -> Result<Vec<u8>> {
        write_pptx_bytes(&DeckSession::new_blank(SlideAspect::Standard4x3)?)
    }
    fn phrase() -> String {
        format!("تجربة-{}", std::process::id())
    }
    #[test]
    fn agile_round_trip_authenticates_the_package_and_standard_opens() -> Result<()> {
        let password = phrase();
        let mut policy = Protection::default();
        policy.set_password(password.clone())?;
        let bytes = presentation()?;
        let wrapped = policy.wrap(bytes.clone())?;
        assert!(encrypted(&wrapped));
        assert!(policy.read_back(&wrapped, 1));
        assert!(unlock(&wrapped, &password.repeat(2)).is_err());
        let mut ole = cfb::CompoundFile::open(Cursor::new(wrapped))?;
        let mut info = vec![];
        ole.open_stream("EncryptionInfo")?.read_to_end(&mut info)?;
        let xml = std::str::from_utf8(&info[8..])?;
        for attr in ["SHA512", "ChainingModeCBC", "AES", "256"] {
            assert!(xml.contains(attr));
        }
        {
            let mut stream = ole.open_stream("EncryptedPackage")?;
            stream.seek(std::io::SeekFrom::Start(100))?;
            let mut byte = [0];
            stream.read_exact(&mut byte)?;
            stream.seek(std::io::SeekFrom::Start(100))?;
            stream.write_all(&[byte[0] ^ 1])?;
            stream.flush()?;
        }
        assert!(unlock(ole.into_inner().get_ref(), &password).is_err());
        let standard = msoffice_crypto::encrypt_ooxml_standard(&bytes, &password)?;
        assert!(policy.read_back(&standard, 1));
        Ok(())
    }
    #[test]
    fn write_verifier_survives_marking_and_unmarking() -> Result<()> {
        let password = phrase();
        let mut parts = unpack(&presentation()?, None, &USUAL)?;
        let slide = parts["ppt/slides/slide1.xml"].clone();
        let salt = std::process::id().to_le_bytes().repeat(4);
        let hash = digest::<sha2::Sha512>(&salt, &password, 8);
        append(
            &mut parts,
            PRESENTATION,
            &format!(
                r#"<p:modifyVerifier cryptAlgorithmSid="14" spinCount="8" saltData="{}" hashData="{}"/>"#,
                STANDARD.encode(salt),
                STANDARD.encode(hash)
            ),
        )?;
        let mut bytes = crate::write::zip_parts(&parts, zip::CompressionMethod::Stored)?;
        for on in [true, false] {
            let mut policy = Protection::read(&crate::open(&bytes)?)?;
            assert!(policy.requires_verifier());
            assert!(policy.can_edit(&password));
            assert!(!policy.can_edit(&password[..0]));
            policy.mark(on);
            bytes = policy.wrap(bytes)?;
            let reopened = crate::open(&bytes)?;
            assert_eq!(Protection::read(&reopened)?.marked, on);
            assert_eq!(reopened.parts().unwrap()["ppt/slides/slide1.xml"], slide);
        }
        Ok(())
    }
}
