// SPDX-License-Identifier: MPL-2.0
//! Presentation designs. Resolve the changed package with the normal reader so
//! inherited paints, colour maps and DrawingML transforms keep their meaning.
use super::*;
use crate::{
    Element, Parts,
    keep::{NS_A, NS_P, Patch, escape_attr, parse},
};

pub const TEMPLATES: [&str; 6] = ["pitch", "report", "roadmap", "lesson", "product", "quarter"];
const NAMES: [&str; 6] = ["Harbour", "Slate", "Grove", "Saffron", "Iris", "Lagoon"];
const KEYS: [&str; 12] = [
    "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5", "accent6",
    "hlink", "folHlink",
];
const PALETTES: [&str; 6] = [
    "122540 F3F8FF 344D70 DDEBFC 154BA3 008780 D48A13 C64449 8243B0 1682B7 1046AA 743C92",
    "17212C F5F6F8 35485C E1E6EB 334B67 167775 BB612B 964160 5579A2 86662A 184B93 683780",
    "102E24 F3FAF4 355646 D9EBDF 116344 477B2D C47C21 B04634 256B91 875387 105395 704477",
    "361F16 FFF8EA 63402C F5E6C8 983B13 B97400 29745E 9B3658 406193 74602F 164CA2 782B71",
    "271838 F9F6FF 503B68 EBE1FA 6530A2 A43170 147C85 D07022 4553A3 9A4242 244DB2 80257E",
    "0D2F38 EFFBFB 265565 D0ECEF 006378 1B7560 4671B2 A74F32 824D92 A18728 104D9C 743386",
];
const NS: &str = "urn:shara2e7:theme:1";
const FACES: [&str; 4] = ["heading", "heading-ar", "body", "body-ar"];

#[derive(Clone, Debug)]
pub(crate) struct Scheme {
    index: Option<usize>,
    fonts: [String; 4],
}
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Change {
    Design,
    Font(usize),
    Restore,
}
impl Scheme {
    fn preset(i: usize) -> Self {
        let serif = if i.is_multiple_of(2) {
            "Alexandria"
        } else {
            "Noto Naskh Arabic"
        };
        Self {
            index: Some(i),
            fonts: [
                "Alexandria",
                serif,
                "Alexandria",
                if i < 3 {
                    "Noto Naskh Arabic"
                } else {
                    "Alexandria"
                },
            ]
            .map(String::from),
        }
    }
    pub(crate) fn odp(&self) -> String {
        let mut out = format!(
            r#" xmlns:shrtheme="{NS}" shrtheme:name="{}""#,
            self.index.map_or("Custom", |i| NAMES[i])
        );
        for (key, name) in FACES.iter().zip(&self.fonts) {
            out.push_str(&format!(r#" shrtheme:{key}="{}""#, escape_attr(name)));
        }
        out
    }
    pub(super) fn from_odp(parts: &Parts) -> Option<Self> {
        let doc = parse(parts, "content.xml").ok()?;
        let root = doc.root_element();
        let name = root.attribute((NS, "name"))?;
        let fonts = FACES.map(|key| root.attribute((NS, key)).unwrap_or_default().to_owned());
        if fonts.iter().any(|v| v.len() > 400) {
            return None;
        }
        Some(Self {
            index: NAMES.iter().position(|n| *n == name),
            fonts,
        })
    }
    pub(super) fn colors(&self) -> Option<[[u8; 4]; 10]> {
        let mut colors = PALETTES[self.index?].split_whitespace();
        let mut result: [[u8; 4]; 10] =
            std::array::from_fn(|_| crate::paint::hex(colors.next().unwrap()).unwrap());
        result.swap(0, 1);
        result.swap(2, 3);
        Some(result)
    }
    pub(super) fn from_pptx(session: &DeckSession) -> Option<Self> {
        let theme = session.slides.first().and_then(fragment::theme_behind)?;
        let index = (0..NAMES.len()).find(|i| {
            KEYS.iter()
                .zip(PALETTES[*i].split_whitespace())
                .all(|(key, value)| Some(theme.scheme(key)) == crate::paint::hex(value))
        })?;
        Some(Self {
            index: Some(index),
            fonts: session.theme_fonts(),
        })
    }
    fn theme_xml(&self, xml: &str, change: Change) -> Result<String> {
        let doc = roxmltree::Document::parse(xml)?;
        let root = doc.root_element();
        if root.tag() != "theme" {
            return Ok(xml.into());
        }
        let mut patch = Patch::new(xml);
        if !matches!(change, Change::Font(_))
            && let Some(i) = self.index
        {
            patch.attr(root, "name", Some(NAMES[i]));
            let colors = KEYS
                .iter()
                .zip(PALETTES[i].split_whitespace())
                .map(|(k, c)| format!(r#"<a:{k}><a:srgbClr val="{c}"/></a:{k}>"#))
                .collect::<String>();
            let scheme = root.find("clrScheme");
            ensure!(scheme.tag() == "clrScheme", "missing colour scheme");
            patch.replace(
                scheme.range(),
                format!(
                    r#"<a:clrScheme xmlns:a="{NS_A}" name="{}">{colors}</a:clrScheme>"#,
                    NAMES[i]
                ),
            );
        }
        for (i, key) in ["majorFont", "minorFont"].iter().enumerate() {
            let set = root.find(key);
            ensure!(set.tag() == *key, "missing font scheme");
            for (j, tag) in ["latin", "cs"].iter().enumerate() {
                if matches!(change,Change::Font(slot) if slot != 2*i+j) {
                    continue;
                }
                let face = &self.fonts[2 * i + j];
                let n = set.child(tag);
                if n.tag() == *tag {
                    patch.attr(n, "typeface", Some(face));
                } else {
                    patch.insert(
                        set,
                        if j == 0 {
                            &["ea", "cs", "font", "extLst"]
                        } else {
                            &["font", "extLst"]
                        },
                        &format!(
                            r#"<a:{tag} xmlns:a="{NS_A}" typeface="{}"/>"#,
                            escape_attr(face)
                        ),
                    );
                }
            }
            if matches!(change,Change::Font(slot) if slot != 2*i+1) {
                continue;
            }
            for n in set
                .children()
                .filter(|n| n.tag() == "font" && n.a("script") == "Arab")
            {
                patch.attr(n, "typeface", Some(&self.fonts[2 * i + 1]));
            }
        }
        Ok(patch.finish(0..xml.len()))
    }
    // ODF stores resolved styles. Restore references for our own matching
    // palette and font values when converting them back to DrawingML.
    fn bind_styles(&self, root: crate::N<'_>, patch: &mut Patch<'_>) {
        let palette = self.index.map(|i| PALETTES[i]);
        for n in root.descendants().filter(|n| n.tag() == "srgbClr") {
            if let Some(index) = palette.and_then(|p| {
                p.split_whitespace()
                    .position(|c| c.eq_ignore_ascii_case(n.a("val")))
            }) {
                let key = KEYS[index];
                patch.replace(
                    n.range(),
                    format!(r#"<a:schemeClr xmlns:a="{NS_A}" val="{key}"/>"#),
                );
            }
        }
        for pr in root.descendants().filter(|n| n.tag() == "rPr") {
            let title = pr.child("solidFill").child("srgbClr").a("val")
                == palette
                    .and_then(|p| p.split_whitespace().nth(4))
                    .unwrap_or("-")
                || pr
                    .ancestors()
                    .find(|n| n.tag() == "sp")
                    .is_some_and(|sp| matches!(sp.find("ph").a("type"), "title" | "ctrTitle"));
            for (j, tag) in ["latin", "cs"].iter().enumerate() {
                let face = pr.child(tag);
                let slot = if title { j } else { j + 2 };
                if face.tag() == *tag
                    && !self.fonts[slot].is_empty()
                    && face.a("typeface") == self.fonts[slot]
                {
                    let token = ["+mj-lt", "+mj-cs", "+mn-lt", "+mn-cs"][slot];
                    patch.attr(face, "typeface", Some(token));
                }
            }
        }
    }
    pub(crate) fn apply(&self, parts: &mut Parts, change: Change) -> Result<()> {
        for (path, data) in parts.iter_mut() {
            if !path.ends_with(".xml") {
                continue;
            }
            if path.starts_with("ppt/theme/") {
                *data = self
                    .theme_xml(std::str::from_utf8(data)?, change)?
                    .into_bytes()
                    .into();
            } else if path.starts_with("ppt/slides/") {
                let xml = std::str::from_utf8(data)?;
                let doc = roxmltree::Document::parse(xml)?;
                let root = doc.root_element();
                if root.tag() != "sld" {
                    continue;
                }
                let mut patch = Patch::new(xml);
                if change == Change::Restore {
                    self.bind_styles(root, &mut patch);
                }
                let page = root.child("cSld");
                if change == Change::Design && page.tag() == "cSld" {
                    let bg = format!(
                        r#"<p:bg xmlns:p="{NS_P}" xmlns:a="{NS_A}"><p:bgPr><a:solidFill><a:schemeClr val="lt1"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>"#
                    );
                    let old = page.child("bg");
                    if old.tag() == "bg" {
                        patch.replace(old.range(), bg);
                    } else {
                        patch.insert(page, &["spTree"], &bg);
                    }
                }
                for sp in root.descendants().filter(|n| n.tag() == "sp") {
                    let placeholder = sp.find("ph");
                    let title = matches!(placeholder.a("type"), "title" | "ctrTitle");
                    let role = if title { "mj" } else { "mn" };
                    for pr in sp.descendants().filter(|n| n.tag() == "rPr") {
                        if change != Change::Design && self.index.is_some() {
                            continue;
                        }
                        let color = pr.child("solidFill").child("srgbClr");
                        if self.index.is_some()
                            && color.tag() == "srgbClr"
                            && matches!(color.a("val"), "1C2026" | "000000")
                        {
                            let key = if title { "accent1" } else { "dk1" };
                            patch.replace(
                                color.range(),
                                format!(r#"<a:schemeClr xmlns:a="{NS_A}" val="{key}"/>"#),
                            );
                        }
                        for (tag, suffix) in [("latin", "lt"), ("cs", "cs")] {
                            if pr.child(tag).tag() != tag && placeholder.tag() == "ph" {
                                let later: &[&str] = if tag == "latin" {
                                    &[
                                        "ea",
                                        "cs",
                                        "sym",
                                        "hlinkClick",
                                        "hlinkMouseOver",
                                        "rtl",
                                        "extLst",
                                    ]
                                } else {
                                    &["sym", "hlinkClick", "hlinkMouseOver", "rtl", "extLst"]
                                };
                                patch.insert(
                                    pr,
                                    later,
                                    &format!(
                                        r#"<a:{tag} xmlns:a="{NS_A}" typeface="+{role}-{suffix}"/>"#
                                    ),
                                );
                            }
                        }
                    }
                }
                *data = patch.finish(0..xml.len()).into_bytes().into();
            }
        }
        Ok(())
    }
}
impl DeckSession {
    pub fn theme_fonts(&self) -> [String; 4] {
        if let Some(theme) = &self.theme {
            return theme.fonts.clone();
        }
        let theme = self.slides.first().and_then(fragment::theme_behind);
        ["+mj-lt", "+mj-cs", "+mn-lt", "+mn-cs"]
            .map(|key| theme.as_ref().map_or("", |t| t.typeface(key)).to_owned())
    }
    pub fn set_theme_font(&mut self, slot: usize, name: &str) -> Result<()> {
        ensure!(
            slot < 4
                && !name.trim().is_empty()
                && name.len() <= 128
                && name.chars().count() <= 100
                && !name.chars().any(char::is_control),
            "invalid font"
        );
        let mut fonts = self.theme_fonts();
        fonts[slot] = name.trim().into();
        let index = self.theme.as_ref().and_then(|t| t.index);
        self.restyle(Scheme { index, fonts }, Change::Font(slot))
    }
    pub fn apply_theme(&mut self, index: usize) -> Result<()> {
        ensure!(index < NAMES.len(), "unknown theme");
        self.restyle(Scheme::preset(index), Change::Design)
    }
    fn restyle(&mut self, theme: Scheme, change: Change) -> Result<()> {
        let macros = self
            .origin
            .as_ref()
            .and_then(crate::Deck::parts)
            .is_some_and(crate::keep::macro_enabled);
        let (mut parts, _) = crate::keep::build_for(self, &Default::default(), macros)?;
        theme.apply(&mut parts, change)?;
        let source = crate::ppt::open_deck(parts)?;
        let (new, flat) = Self::import(&source, |_| bail!("theme would flatten slide"))?;
        ensure!(
            !flat && new.origin.is_some() && new.slide_count() == self.slide_count(),
            "cannot preserve presentation"
        );
        self.push_undo();
        self.theme = Some(theme);
        self.slides = new.slides;
        self.origin = new.origin;
        self.sections = new.sections;
        self.shows = new.shows;
        self.next_id = self.next_id.max(new.next_id);
        self.group_origins = new.group_origins;
        Ok(())
    }
    pub fn from_template(aspect: SlideAspect, index: usize, rtl: bool) -> Result<Self> {
        let copy = if rtl {
            [
                [
                    "عرض الفكرة",
                    "ما الذي سنغيّره؟",
                    "فرصة السوق",
                    "المشكلة",
                    "الحل المقترح",
                    "الخطوة التالية",
                    "حدّد الدعم المطلوب",
                ],
                [
                    "التقرير التنفيذي",
                    "أبرز النتائج والقرارات",
                    "مؤشرات الأداء",
                    "ما تحقق",
                    "ما يحتاج إلى متابعة",
                    "التوصيات",
                    "حدّد القرار والمسؤول عنه",
                ],
                [
                    "خارطة المشروع",
                    "المراحل والمواعيد",
                    "خطة التنفيذ",
                    "الآن: البحث والتصميم",
                    "لاحقًا: الاختبار والإطلاق",
                    "المحطة التالية",
                    "حدّد الموعد والفريق",
                ],
                [
                    "ورشة عمل",
                    "ماذا سنتعلم اليوم؟",
                    "نشاط جماعي",
                    "جرّب الفكرة",
                    "ناقش النتائج",
                    "خلاصة الدرس",
                    "طبّق ما تعلمته",
                ],
                [
                    "تقديم المنتج",
                    "تجربة أفضل للمستخدم",
                    "جولة في المنتج",
                    "الميزة الرئيسية",
                    "الفائدة للمستخدم",
                    "جرّبه الآن",
                    "أضف رابط التجربة",
                ],
                [
                    "المراجعة الفصلية",
                    "الأداء المالي",
                    "نتائج الربع",
                    "الإيرادات",
                    "المصروفات",
                    "توقعات الربع القادم",
                    "اذكر الافتراضات الرئيسية",
                ],
            ]
        } else {
            [
                [
                    "Classic pitch",
                    "What will we change?",
                    "Market opportunity",
                    "The problem",
                    "Our solution",
                    "Next step",
                    "Describe the support you need",
                ],
                [
                    "Executive report",
                    "Results and decisions",
                    "Performance indicators",
                    "Achievements",
                    "Areas to watch",
                    "Recommendations",
                    "Name the decision and its owner",
                ],
                [
                    "Project roadmap",
                    "Phases and dates",
                    "Delivery plan",
                    "Now: research and design",
                    "Next: test and launch",
                    "Next milestone",
                    "Set a date and assign a team",
                ],
                [
                    "Workshop",
                    "What will we learn today?",
                    "Group activity",
                    "Try the idea",
                    "Discuss your findings",
                    "Takeaways",
                    "Put the lesson into practice",
                ],
                [
                    "Product showcase",
                    "A better user experience",
                    "Product tour",
                    "Key feature",
                    "Customer benefit",
                    "Try it now",
                    "Add a link to the demo",
                ],
                [
                    "Quarterly review",
                    "Financial performance",
                    "Quarterly results",
                    "Revenue",
                    "Expenses",
                    "Next quarter outlook",
                    "List your key assumptions",
                ],
            ]
        };
        let words = copy.get(index).context("unknown template")?;
        let mut deck = Self::new_with_layout(aspect, SlideLayoutKind::Title, rtl)?;
        for layout in [
            SlideLayoutKind::TwoContent,
            SlideLayoutKind::TitleAndContent,
        ] {
            let page = deck.build_layout_slide(None, layout, rtl);
            deck.slides.push(page);
        }
        for (el, text) in deck
            .slides
            .iter_mut()
            .flat_map(|s| &mut s.elements)
            .zip(words)
        {
            if let ElementKind::Shape { paragraphs, .. } = &mut el.kind {
                paragraphs[0].runs[0].text = (*text).into();
            }
        }
        deck.importing = true;
        deck.apply_theme(index)?;
        deck.importing = false;
        Ok(deck)
    }
}
