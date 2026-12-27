// SPDX-License-Identifier: MPL-2.0
//! What a save would leave out of the opened presentation.
//!
//! Most files are saved into the opened package and keep what is in it. Only
//! macros and signatures can't stay, and what an edit takes away is told by
//! [`crate::keep::lost`]. A slide that is put together in a way the editor does
//! not know, as in a Strict Open XML file, is written anew from the editing
//! model, which holds less. While such a file is imported, this module walks
//! everything in it against the list of what the writer puts back. The rest is
//! recorded with its slide, so the app can name it before anything is written.
//! An element, attribute or part no rule knows is recorded as
//! [`LossKind::Other`]: a gap in the rules is never silent.
use super::*;
use std::collections::BTreeSet;

/// One kind of content a save does not keep.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LossKind {
    /// The slide is written as one picture.
    Picture,
    Animations,
    /// Those of text that was edited so that they can't be matched to it.
    TextAnimations,
    Transitions,
    Timings,
    Comments,
    Charts,
    SmartArt,
    Video,
    Sound,
    Embedded,
    Links,
    Placeholders,
    Fields,
    TableStyles,
    Lists,
    Spacing,
    TextEffects,
    LineBreaks,
    BoxSettings,
    Fonts,
    ThemeColours,
    ShapeDetails,
    Names,
    Language,
    NotesFormat,
    Design,
    NotesPages,
    Sections,
    CustomShows,
    ShowSettings,
    PrintSettings,
    Direction,
    Guides,
    EmbeddedFonts,
    Macros,
    Signature,
    Protection,
    CustomXml,
    Properties,
    Other,
}

impl LossKind {
    pub(crate) const ALL: [Self; 41] = {
        use LossKind::*;
        [
            Picture,
            Animations,
            TextAnimations,
            Transitions,
            Timings,
            Comments,
            Charts,
            SmartArt,
            Video,
            Sound,
            Embedded,
            Links,
            Placeholders,
            Fields,
            TableStyles,
            Lists,
            Spacing,
            TextEffects,
            LineBreaks,
            BoxSettings,
            Fonts,
            ThemeColours,
            ShapeDetails,
            Names,
            Language,
            NotesFormat,
            Design,
            NotesPages,
            Sections,
            CustomShows,
            ShowSettings,
            PrintSettings,
            Direction,
            Guides,
            EmbeddedFonts,
            Macros,
            Signature,
            Protection,
            CustomXml,
            Properties,
            Other,
        ]
    };

    /// The number a copied slide carries for this kind.
    pub(crate) fn code(self) -> usize {
        self as usize
    }

    /// The kind with this number. One this version does not know is still a
    /// loss.
    pub(crate) fn from_code(code: usize) -> Self {
        Self::ALL.get(code).copied().unwrap_or(Self::Other)
    }

    pub(crate) fn name(self, rtl: bool) -> &'static str {
        use LossKind::*;
        let (en, ar) = match self {
            Picture => ("Slides as pictures", "شرائح محوّلة إلى صور"),
            Animations => ("Animations", "الحركات"),
            TextAnimations => (
                "Animations of some edited paragraphs",
                "حركات بعض الفقرات المعدَّلة",
            ),
            Transitions => ("Slide transitions", "الانتقالات بين الشرائح"),
            Timings => ("Automatic slide timings", "التوقيت التلقائي للشرائح"),
            Comments => ("Comments", "التعليقات"),
            Charts => ("Charts", "المخططات البيانية"),
            SmartArt => ("SmartArt diagrams", "رسومات SmartArt"),
            Video => ("Videos", "مقاطع الفيديو"),
            Sound => ("Sounds", "الأصوات"),
            Embedded => ("Embedded files", "الملفات المضمّنة"),
            Links => ("Links", "الروابط"),
            Placeholders => (
                "Title and content placeholders",
                "العناصر النائبة للعناوين والمحتوى",
            ),
            Fields => (
                "Slide numbers, dates and footers that update",
                "أرقام الشرائح والتواريخ والتذييلات التي تتحدّث تلقائيًا",
            ),
            TableStyles => (
                "Table styles and cell margins",
                "أنماط الجداول وهوامش الخلايا",
            ),
            Lists => (
                "Numbered lists, bullet signs and levels",
                "القوائم المرقّمة وعلامات التعداد ومستوياتها",
            ),
            Spacing => (
                "Line and paragraph spacing, and tabs",
                "تباعد الأسطر والفقرات وعلامات الجدولة",
            ),
            TextEffects => (
                "Small capitals, double lines and other text effects",
                "الأحرف الكبيرة المصغّرة والخطوط المزدوجة وتأثيرات النص الأخرى",
            ),
            LineBreaks => ("Line breaks inside paragraphs", "فواصل الأسطر داخل الفقرات"),
            BoxSettings => (
                "Margins, position and fit of text in its box",
                "هوامش النص وموضعه وملاءمته داخل مربعه",
            ),
            Fonts => ("Font names", "أسماء الخطوط"),
            ThemeColours => ("Colors that follow the theme", "الألوان المرتبطة بنسق العرض"),
            ShapeDetails => ("Details of lines and shapes", "تفاصيل الخطوط والأشكال"),
            Names => (
                "Names and descriptions of objects",
                "أسماء العناصر وأوصافها",
            ),
            Language => ("Proofing language", "لغة التدقيق الإملائي"),
            NotesFormat => ("Formatting of speaker notes", "تنسيق ملاحظات المتحدث"),
            Design => (
                "Theme, slide masters and layouts",
                "النسق والشرائح الرئيسية والتخطيطات",
            ),
            NotesPages => (
                "Design of notes and handout pages",
                "تصميم صفحات الملاحظات والنشرات",
            ),
            Sections => ("Sections", "الأقسام"),
            CustomShows => ("Custom shows", "العروض المخصّصة"),
            ShowSettings => ("Slide show settings", "إعدادات عرض الشرائح"),
            PrintSettings => ("Print settings", "إعدادات الطباعة"),
            Direction => (
                "Right-to-left direction of the presentation",
                "اتجاه العرض من اليمين إلى اليسار",
            ),
            Guides => ("Drawing guides", "خطوط الإرشاد"),
            EmbeddedFonts => ("Fonts stored in the file", "الخطوط المخزّنة في الملف"),
            Macros => ("Macros", "وحدات الماكرو"),
            Signature => ("Digital signature", "التوقيع الرقمي"),
            Protection => ("Password against changes", "كلمة المرور المانعة للتعديل"),
            CustomXml => ("Data added by other programs", "بيانات أضافتها برامج أخرى"),
            Properties => (
                "File properties and view settings",
                "خصائص الملف وإعدادات طريقة العرض",
            ),
            Other => (
                "Other content Shara2e7 does not know",
                "محتوى آخر لا يعرفه تطبيق شرائح",
            ),
        };
        if rtl { ar } else { en }
    }
}

/// One kind of content a save leaves out, and where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loss {
    pub kind: LossKind,
    /// Slide numbers as the user sees them, from 1. Empty when it belongs to
    /// the whole presentation.
    pub slides: Vec<usize>,
}

/// A loss as found: its kind and the opened slide it is on.
pub(crate) type Found = (LossKind, Option<usize>);

/// Name every loss, one a line. `total` is the number of slides now.
pub fn message(losses: &[Loss], total: usize, rtl: bool) -> String {
    losses
        .iter()
        .map(|loss| {
            let slides = &loss.slides;
            if slides.is_empty() {
                return format!("• {}", loss.kind.name(rtl));
            }
            let place = slide_list(slides, total, rtl);
            if loss.kind != LossKind::Picture {
                return format!("• {}: {}", loss.kind.name(rtl), place.to_lowercase());
            }
            match (slides.len(), rtl) {
                (1, false) => {
                    format!("• {place} becomes a picture, so its text and objects can no longer be edited")
                }
                (_, false) => {
                    format!("• {place} become pictures, so their text and objects can no longer be edited")
                }
                (1, true) => format!("• تصبح {place} صورة، فلا يمكن بعدها تعديل نصها وعناصرها"),
                (2, true) if total != 2 => {
                    format!("• تصبح {place} صورتين، فلا يمكن بعدها تعديل نصوصهما وعناصرهما")
                }
                (_, true) => {
                    format!("• تصبح {place} صورًا، فلا يمكن بعدها تعديل نصوصها وعناصرها")
                }
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// "Slides 1, 4 to 7 and 9", in the grammar of each language.
fn slide_list(slides: &[usize], total: usize, rtl: bool) -> String {
    if slides.len() == total && total > 1 {
        return if rtl {
            "كل الشرائح"
        } else {
            "All slides"
        }
        .into();
    }
    let mut runs: Vec<(usize, usize)> = vec![];
    for &n in slides {
        match runs.last_mut() {
            Some((_, end)) if *end + 1 == n => *end = n,
            _ => runs.push((n, n)),
        }
    }
    let mut items = vec![];
    for (from, to) in runs {
        if to >= from + 2 {
            items.push(if rtl {
                format!("من {from} إلى {to}")
            } else {
                format!("{from} to {to}")
            });
        } else {
            items.extend((from..=to).map(|n| n.to_string()));
        }
    }
    let noun = match (slides.len(), rtl) {
        (1, false) => "Slide",
        (_, false) => "Slides",
        (1, true) => "الشريحة",
        (2, true) => "الشريحتان",
        (_, true) => "الشرائح",
    };
    let last = items.pop().unwrap_or_default();
    let list = if items.is_empty() {
        last
    } else if rtl {
        format!("{} و{last}", items.join(" و"))
    } else {
        format!("{} and {last}", items.join(", "))
    };
    format!("{noun} {list}")
}

/// The slides of an OpenDocument file are written as pictures with notes.
pub(crate) fn opendocument(slides: usize) -> Vec<Found> {
    (0..slides)
        .map(|i| (LossKind::Picture, Some(i)))
        .chain([(LossKind::Other, None)])
        .collect()
}

const MAIN: &str = "ppt/presentation.xml";

fn parse(bytes: &[u8]) -> Option<Xml<'_>> {
    Xml::parse_with_options(
        std::str::from_utf8(bytes).ok()?,
        roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: 100_000,
            ..Default::default()
        },
    )
    .ok()
}

fn elements<'a>(n: N<'a>) -> impl Iterator<Item = N<'a>> {
    n.children().filter(Node::is_element)
}

/// The only transition a save keeps. It holds no timing, sound or reference.
pub(crate) fn plain_fade(transition: N) -> bool {
    let fade = transition.child("fade");
    transition.is_element()
        && transition.attributes().len() == 0
        && elements(transition).count() == 1
        && fade.is_element()
        && fade.attributes().len() == 0
        && elements(fade).next().is_none()
}

struct Rel {
    kind: String,
    target: Option<String>,
}

/// How the editor holds a slide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Held {
    /// With everything the file has on it.
    Whole,
    /// As the objects the editor knows.
    Objects,
    Picture,
}

struct Scan<'p> {
    parts: &'p Parts,
    found: BTreeSet<Found>,
    seen: HashSet<String>,
    slide: Option<usize>,
}

/// Compare an opened file with what the writer keeps. `slides` holds the part
/// of each slide, `held` says how the editor holds it.
pub(crate) fn scan(parts: &Parts, slides: &[Option<String>], held: &[Held]) -> Vec<Found> {
    let mut scan = Scan {
        parts,
        found: BTreeSet::new(),
        seen: HashSet::new(),
        slide: None,
    };
    scan.seen.insert(MAIN.into());
    for (i, path) in slides.iter().enumerate() {
        let Some(path) = path else { continue };
        scan.slide = Some(i);
        match held.get(i) {
            Some(Held::Whole) => scan.beside(slides, held, path),
            held => scan.slide_part(path, held == Some(&Held::Picture)),
        }
    }
    scan.slide = None;
    if held.contains(&Held::Whole) {
        scan.kept_package(held);
    } else {
        scan.package();
    }
    scan.found.into_iter().collect()
}

impl Scan<'_> {
    fn lost(&mut self, kind: LossKind) {
        self.found.insert((kind, self.slide));
    }

    fn rels(&self, path: &str) -> Vec<Rel> {
        let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
        let key = if dir.is_empty() {
            format!("_rels/{file}.rels")
        } else {
            format!("{dir}/_rels/{file}.rels")
        };
        let Some(doc) = self.parts.get(&key).and_then(|b| parse(b)) else {
            return vec![];
        };
        elements(doc.root_element())
            .map(|r| Rel {
                kind: r.a("Type").rsplit('/').next().unwrap_or("").into(),
                target: (r.a("TargetMode") != "External")
                    .then(|| resolve(path, r.a("Target")))
                    .flatten(),
            })
            .collect()
    }

    /// Everything only reachable through a part already named goes with it.
    fn claim(&mut self, path: Option<&str>) {
        let mut pending: Vec<String> = path.map(Into::into).into_iter().collect();
        while let Some(path) = pending.pop() {
            if self.seen.insert(path.clone()) {
                pending.extend(self.rels(&path).into_iter().filter_map(|r| r.target));
            }
        }
    }

    /// A slide that is kept loses its links to those that are written anew.
    fn beside(&mut self, slides: &[Option<String>], held: &[Held], path: &str) {
        for rel in self.rels(path) {
            let anew = |(i, slide): (usize, &Option<String>)| {
                *slide == rel.target && held.get(i) != Some(&Held::Whole)
            };
            if rel.kind == "slide" && slides.iter().enumerate().any(anew) {
                self.lost(LossKind::Links);
            }
        }
    }

    /// The opened package stays, but for what can't be in an edited `.pptx`.
    fn kept_package(&mut self, held: &[Held]) {
        use LossKind::*;
        self.taken_out();
        for (i, how) in held.iter().enumerate() {
            if *how != Held::Whole {
                // It gets an empty layout of the file.
                self.slide = Some(i);
                self.lost(Design);
            }
        }
        self.slide = None;
        let parts = self.parts;
        let shows = parts
            .get(MAIN)
            .and_then(|b| parse(b))
            .is_some_and(|doc| doc.root_element().child("custShowLst").is_element());
        if shows && held.iter().any(|how| *how != Held::Whole) {
            self.lost(CustomShows);
        }
    }

    fn slide_part(&mut self, path: &str, picture: bool) {
        self.seen.insert(path.into());
        let parts = self.parts;
        let Some(doc) = parts.get(path).and_then(|b| parse(b)) else {
            return self.lost(LossKind::Other);
        };
        let root = doc.root_element();
        if picture {
            self.lost(LossKind::Picture);
            self.picture(root);
        } else {
            self.element(root);
        }
        for rel in self.rels(path) {
            let target = rel.target.as_deref();
            match rel.kind.as_str() {
                // Compared once for the whole file.
                "slideLayout" => continue,
                "slide" => {
                    self.lost(LossKind::Links);
                    continue;
                }
                "image" | "vmlDrawing" => {}
                "notesSlide" => self.notes(target),
                "comments" => self.lost(LossKind::Comments),
                "chart" | "chartEx" => self.lost(LossKind::Charts),
                "video" => self.lost(LossKind::Video),
                "audio" => self.lost(LossKind::Sound),
                // Stands beside the video or audio relationship of the clip.
                "media" => {}
                "hyperlink" => self.lost(LossKind::Links),
                "oleObject" | "package" => self.lost(LossKind::Embedded),
                "themeOverride" => self.lost(LossKind::Design),
                kind if kind.starts_with("diagram") => self.lost(LossKind::SmartArt),
                _ => self.lost(LossKind::Other),
            }
            if rel.kind == "notesSlide" {
                // Its slide and master are parts of their own.
                self.seen.extend(rel.target);
            } else {
                self.claim(target);
            }
        }
    }

    /// The content of a slide written as a picture that is more than artwork.
    fn picture(&mut self, root: N) {
        for n in root.descendants().filter(Node::is_element) {
            match n.tag() {
                "transition" => self.transition(n),
                "timing" => self.timing(n),
                "hlinkClick" | "hlinkMouseOver" => self.lost(LossKind::Links),
                "videoFile" | "quickTimeFile" => self.lost(LossKind::Video),
                "audioFile" | "wavAudioFile" | "audioCd" => self.lost(LossKind::Sound),
                "oleObj" => self.lost(LossKind::Embedded),
                "fld" => self.lost(LossKind::Fields),
                "controls" | "custDataLst" | "contentPart" => self.lost(LossKind::Other),
                _ => {}
            }
        }
    }

    fn transition(&mut self, n: N) {
        self.lost(LossKind::Transitions);
        if !n.a("advTm").is_empty() || matches!(n.a("advClick"), "0" | "false") {
            self.lost(LossKind::Timings);
        }
        if n.descendants().any(|c| c.tag() == "sndAc") {
            self.lost(LossKind::Sound);
        }
    }

    fn timing(&mut self, n: N) {
        // PowerPoint leaves an empty root step on slides without animations.
        if n.descendants()
            .any(|c| matches!(c.tag(), "childTnLst" | "bldLst"))
        {
            self.lost(LossKind::Animations);
        }
    }

    fn notes(&mut self, path: Option<&str>) {
        let parts = self.parts;
        let Some(doc) = path.and_then(|p| parts.get(p)).and_then(|b| parse(b)) else {
            return self.lost(LossKind::Other);
        };
        let tree = doc.root_element().child("cSld").child("spTree");
        for n in elements(tree) {
            let kind = n.find("ph").a("type");
            match n.tag() {
                "nvGrpSpPr" | "grpSpPr" | "extLst" => continue,
                "sp" if matches!(kind, "sldImg" | "hdr" | "dt" | "ftr" | "sldNum") => continue,
                "sp" if matches!(kind, "" | "body") => {}
                _ => {
                    self.lost(LossKind::NotesFormat);
                    continue;
                }
            }
            // The writer gives a line in Arabic its direction again.
            let own = |n: N| {
                n.tag() == "pPr"
                    && n.parent().is_some_and(|line| {
                        let direction = crate::keep::direction(&crate::keep::spoken(line));
                        n.document().input_text()[n.range()] == *direction
                    })
            };
            let formatted = n
                .child("txBody")
                .descendants()
                .filter(|n| !own(*n))
                .any(|n| {
                    matches!(n.tag(), "fld" | "br")
                        || (matches!(n.tag(), "pPr" | "rPr")
                            && (elements(n).next().is_some()
                                || n.attributes().any(|a| {
                                    !matches!(a.name(), "lang" | "altLang" | "dirty" | "err")
                                })))
                });
            if formatted {
                self.lost(LossKind::NotesFormat);
            }
        }
    }

    /// Walk an editable slide. An element stays silent only when the writer
    /// puts it back, or when it means nothing by itself.
    fn element(&mut self, n: N) {
        use LossKind::*;
        let ours = n.tag_name().namespace().is_none_or(|ns| {
            matches!(
                ns,
                "http://schemas.openxmlformats.org/drawingml/2006/main"
                    | "http://schemas.openxmlformats.org/presentationml/2006/main"
                    | "http://schemas.openxmlformats.org/markup-compatibility/2006"
                    | "http://purl.oclc.org/ooxml/drawingml/main"
                    | "http://purl.oclc.org/ooxml/presentationml/main"
            )
        });
        if !ours {
            return self.lost(if n.tag() == "transition" {
                Transitions
            } else {
                Other
            });
        }
        let parent = n.parent().map_or("", |p| p.tag());
        if matches!(
            (parent, n.tag()),
            ("spPr", "effectLst" | "scene3d" | "sp3d")
                | ("bodyPr", "prstTxWarp" | "scene3d" | "sp3d")
        ) && n
            .ancestors()
            .nth(2)
            .is_some_and(|p| matches!(p.tag(), "sp" | "pic" | "txBody"))
            && crate::ppt::effects::portable(n)
        {
            return;
        }
        match n.tag() {
            "sld" | "cSld" | "bg" | "bgPr" | "spTree" | "nvGrpSpPr" | "cNvGrpSpPr" | "sp"
            | "pic" | "graphicFrame" | "nvSpPr" | "nvPicPr" | "nvGraphicFramePr" | "cNvPr"
            | "cNvSpPr" | "cNvPicPr" | "cNvGraphicFramePr" | "nvPr" | "spPr" | "xfrm" | "off"
            | "ext" | "prstGeom" | "avLst" | "solidFill" | "ln" | "txBody" | "bodyPr" | "p"
            | "pPr" | "r" | "t" | "graphic" | "graphicData" | "tbl" | "tblPr" | "tblGrid"
            | "gridCol" | "tr" | "tc" | "tcPr" | "blipFill" | "blip" | "srcRect" | "stretch"
            | "fillRect" | "effectLst" | "noAutofit" | "AlternateContent" | "Choice"
            | "Fallback" => {}
            "lum" | "hsl" | "alphaModFix" | "duotone" | "grayscl" | "clrChange"
                if parent == "blip" => {}
            "clrFrom" | "clrTo" if parent == "clrChange" => {}
            "noFill" if matches!(parent, "spPr" | "ln") => {}
            // The whole slide's own frame, always the same.
            "grpSpPr" if parent == "spTree" => return,
            "grpSp" | "grpSpPr" | "chOff" | "chExt" => {}
            "rPr" => return self.run(n),
            // Written with the colour it stands for.
            "srgbClr" | "sysClr" | "prstClr" | "hslClr" | "scrgbClr" => return,
            "schemeClr" => return self.lost(ThemeColours),
            "clrMapOvr" => {
                if n.child("overrideClrMapping").is_element() {
                    self.lost(ThemeColours);
                }
                return;
            }
            "ph" if crate::edit::footer::Slot::read(n.a("type")).is_some() => return,
            "ph" => {
                self.lost(Placeholders);
                if n.a("type") == "hdr" {
                    self.lost(Fields);
                }
                return;
            }
            "fld" => {
                if crate::edit::footer::Field::read(n.a("type")).is_none() {
                    self.lost(Fields);
                }
                return self.run(n.child("rPr"));
            }
            "br" => {
                // A paragraph has room for so many pieces of text.
                let pieces = n.parent().map_or(0, |p| {
                    p.children()
                        .map(|c| match c.tag() {
                            "br" => 3,
                            "r" | "fld" => 1,
                            _ => 0,
                        })
                        .sum()
                });
                if pieces > crate::edit::MAX_RUNS_PER_PARAGRAPH {
                    self.lost(LineBreaks);
                }
                return self.run(n.child("rPr"));
            }
            // An empty line keeps its look, and in others it changes nothing.
            "endParaRPr" => return,
            "lstStyle" => {
                if elements(n).next().is_some() {
                    self.lost(Spacing);
                }
                return;
            }
            "lnSpc" | "spcBef" | "spcAft" | "tabLst" if crate::paragraph::is_written(n) => return,
            "lnSpc" | "spcBef" | "spcAft" | "tabLst" | "defRPr" => return self.lost(Spacing),
            "normAutofit" | "spAutoFit" => return,
            "flatTx" => return self.lost(BoxSettings),
            "prstTxWarp" => {
                if n.a("prst") != "textNoShape" {
                    self.lost(TextEffects);
                }
                return;
            }
            tag if tag.starts_with("bu") => {
                if !crate::lists::is_written(n) {
                    self.lost(Lists);
                }
                return;
            }
            "gd" if parent == "avLst" => {
                // Pictures and connectors get the usual outline.
                let own = |shape: &N| shape.ancestors().nth(2).is_some_and(|n| n.tag() == "sp");
                let shape = n.ancestors().nth(2).filter(|n| n.tag() == "prstGeom");
                let shape = shape.filter(own);
                if !shape.is_some_and(crate::edit::Ready::reads_all) {
                    self.lost(ShapeDetails);
                }
                return;
            }
            "miter" | "round" | "bevel" => return self.lost(ShapeDetails),
            "tableStyleId" | "tableStyle" => return self.lost(TableStyles),
            "noFill" => return self.lost(TableStyles),
            // The writer puts it back.
            "transition" if parent == "sld" && plain_fade(n) => return,
            "transition" => return self.transition(n),
            "timing" => return self.timing(n),
            "spLocks" | "picLocks" | "graphicFrameLocks" | "grpSpLocks" => {
                if n.attributes()
                    .any(|a| !matches!(a.name(), "noGrp" | "noChangeAspect"))
                {
                    self.lost(Other);
                }
                return;
            }
            "extLst" => return self.extensions(n),
            _ => return self.lost(Other),
        }
        for a in n.attributes() {
            if let Some(kind) = attribute(n, a.name(), a.value()) {
                self.lost(kind);
            }
        }
        for child in elements(n) {
            self.element(child);
        }
    }

    fn run(&mut self, pr: N) {
        use LossKind::*;
        if !pr.is_element() {
            return;
        }
        for a in pr.attributes() {
            let (name, value) = (a.name(), a.value());
            match name {
                "sz" | "b" | "i" | "dirty" | "err" | "smtClean" | "smtId" | "bmk" | "kumimoji" => {}
                "u" if crate::edit::UNDERLINES.contains(&value) => {}
                "strike" if matches!(value, "noStrike" | "sngStrike" | "dblStrike") => {}
                "cap" if matches!(value, "none" | "all" | "small") => {}
                "baseline" if number(value.trim_end_matches('%'), f32::INFINITY).is_finite() => {}
                "spc" if spacing::read(value).is_some() || value == "0%" => {}
                "normalizeH" if matches!(value, "0" | "false") => {}
                // Pairs of letters stand closer from this size on.
                "kern" => {}
                "u" | "strike" | "cap" | "baseline" | "spc" | "normalizeH" => {
                    self.lost(TextEffects)
                }
                "lang" if crate::proofing::sane(value) => {}
                "noProof" if matches!(value, "0" | "1" | "true" | "false") => {}
                "lang" | "altLang" | "noProof" => {
                    if !value.is_empty() {
                        self.lost(Language);
                    }
                }
                _ => self.lost(Other),
            }
        }
        for c in elements(pr) {
            match c.tag() {
                "latin" | "cs" | "ea" => {}
                "sym" => self.lost(Fonts),
                "solidFill" => self.element(c),
                "highlight" => {
                    for colour in elements(c) {
                        self.element(colour);
                    }
                }
                "ln" | "effectLst" | "gradFill" | "noFill"
                    if pr.ancestors().any(|p| p.tag() == "sp")
                        && crate::ppt::effects::portable(c) => {}
                "effectLst" if elements(c).next().is_none() => {}
                "uLnTx" | "uFillTx" => {}
                "uLn" | "uFill" if elements(c).all(|n| n.tag() == "solidFill") => {}
                "ln" | "effectLst" | "effectDag" | "uLn" | "uFill" | "rtl" => {
                    self.lost(TextEffects)
                }
                "hlinkClick" | "hlinkMouseOver" => self.lost(Links),
                "extLst" => self.extensions(c),
                _ => self.lost(Other),
            }
        }
    }

    fn extensions(&mut self, list: N) {
        for ext in elements(list) {
            for n in elements(ext) {
                match n.tag() {
                    // Numbers PowerPoint gives by itself, and hints for drawing.
                    "creationId" | "modId" | "rowId" | "colId" | "useLocalDpi" | "hiddenFill"
                    | "hiddenLine" | "hiddenEffects" => {}
                    "decorative" => self.lost(LossKind::Names),
                    "sectionLst" => self.lost(LossKind::Sections),
                    "sldGuideLst" | "notesGuideLst" => self.lost(LossKind::Guides),
                    "commentRel" => self.lost(LossKind::Comments),
                    _ => self.lost(LossKind::Other),
                }
            }
        }
    }

    /// What never goes into a saved file.
    fn taken_out(&mut self) {
        if self.rels(MAIN).iter().any(|rel| rel.kind == "vbaProject") {
            self.lost(LossKind::Macros);
        }
        let signed = |path: &String| path.starts_with("_xmlsignatures/");
        if self.rels("").iter().any(|rel| rel.kind == "origin") || self.parts.keys().any(signed) {
            self.lost(LossKind::Signature);
        }
    }

    /// What belongs to the whole presentation.
    fn package(&mut self) {
        use LossKind::*;
        for rel in self.rels("") {
            match rel.kind.as_str() {
                "officeDocument" => continue,
                "thumbnail" => {}
                "core-properties" | "extended-properties" | "custom-properties" => {
                    self.lost(Properties)
                }
                "origin" => self.lost(Signature),
                "customXml" => self.lost(CustomXml),
                _ => self.lost(Other),
            }
            self.claim(rel.target.as_deref());
        }
        self.presentation();
        let commented = self.found.iter().any(|(kind, _)| *kind == Comments);
        for rel in self.rels(MAIN) {
            let target = rel.target.as_deref().unwrap_or("");
            match rel.kind.as_str() {
                "slide" => continue,
                "slideMaster" => {
                    self.design(target);
                    continue;
                }
                // The theme of the first master.
                "theme" => {}
                "notesMaster" => {
                    self.notes_master(target);
                    continue;
                }
                "handoutMaster" => self.lost(NotesPages),
                "tableStyles" => self.table_styles(target),
                "presProps" => self.show_settings(target),
                "viewProps" => self.lost(Properties),
                "commentAuthors" | "authors" => {
                    if !commented {
                        self.lost(Comments);
                    }
                }
                "font" => self.lost(EmbeddedFonts),
                "vbaProject" => self.lost(Macros),
                "customXml" => self.lost(CustomXml),
                "printerSettings" => self.lost(PrintSettings),
                // A log PowerPoint starts again by itself.
                "changesInfo" | "revisionInfo" => {}
                _ => self.lost(Other),
            }
            self.claim(rel.target.as_deref());
        }
        // Nothing leads to these parts, so nothing above has named them.
        let mut paths: Vec<&String> = self.parts.keys().collect();
        paths.sort();
        for path in paths {
            if path == "[Content_Types].xml" || path.ends_with(".rels") || self.seen.contains(path)
            {
                continue;
            }
            let kind = if path.starts_with("_xmlsignatures/") {
                Signature
            } else if path.starts_with("customXml/") {
                CustomXml
            } else if path.starts_with("docProps/") {
                Properties
            } else if path.ends_with("vbaProject.bin") {
                Macros
            } else {
                Other
            };
            self.lost(kind);
        }
    }

    fn presentation(&mut self) {
        use LossKind::*;
        let parts = self.parts;
        let Some(doc) = parts.get(MAIN).and_then(|b| parse(b)) else {
            return self.lost(Other);
        };
        let root = doc.root_element();
        for a in root.attributes() {
            let on = matches!(a.value(), "1" | "true");
            match a.name() {
                "firstSlideNum" if a.value() != "1" => self.lost(Fields),
                "showSpecialPlsOnTitleSld" if !on => self.lost(Fields),
                "rtl" if on => self.lost(Direction),
                "removePersonalInfoOnSave" if on => self.lost(Properties),
                "firstSlideNum"
                | "showSpecialPlsOnTitleSld"
                | "rtl"
                | "removePersonalInfoOnSave"
                | "serverZoom"
                | "saveSubsetFonts"
                | "autoCompressPictures"
                | "bookmarkIdSeed"
                | "strictFirstAndLastChars"
                | "compatMode"
                | "conformance"
                | "embedTrueTypeFonts"
                | "Ignorable" => {}
                _ => self.lost(Other),
            }
        }
        for n in elements(root) {
            match n.tag() {
                "sldMasterIdLst" | "sldIdLst" | "sldSz" | "notesSz" => {}
                // Named with the masters they lead to.
                "notesMasterIdLst" | "handoutMasterIdLst" => {}
                "defaultTextStyle" => self.lost(Design),
                "embeddedFontLst" => self.lost(EmbeddedFonts),
                "custShowLst" => self.lost(CustomShows),
                "modifyVerifier" => self.lost(Protection),
                "extLst" => self.extensions(n),
                _ => self.lost(Other),
            }
        }
    }

    /// A master with its layouts and theme. The writer's own are no loss.
    fn design(&mut self, path: &str) {
        if !self.seen.insert(path.into()) {
            return;
        }
        let mut lost = !self.generated(path);
        for rel in self.rels(path) {
            match rel.kind.as_str() {
                "slideLayout" | "theme" => {
                    lost |= !rel.target.as_deref().is_some_and(|p| self.generated(p));
                }
                _ => lost = true,
            }
            self.claim(rel.target.as_deref());
        }
        if lost {
            self.lost(LossKind::Design);
        }
    }

    fn notes_master(&mut self, path: &str) {
        let themes = self.rels(path);
        let own = self.generated(path)
            && themes.iter().all(|rel| {
                rel.kind == "theme" && rel.target.as_deref().is_some_and(|p| self.generated(p))
            });
        if !own {
            self.lost(LossKind::NotesPages);
        }
        self.claim(Some(path));
    }

    fn generated(&self, path: &str) -> bool {
        self.parts
            .get(path)
            .is_some_and(|bytes| crate::write::is_own_design(bytes))
    }

    fn table_styles(&mut self, path: &str) {
        let parts = self.parts;
        match parts.get(path).and_then(|b| parse(b)) {
            Some(doc) if elements(doc.root_element()).next().is_none() => {}
            _ => self.lost(LossKind::TableStyles),
        }
    }

    fn show_settings(&mut self, path: &str) {
        let parts = self.parts;
        let Some(doc) = parts.get(path).and_then(|b| parse(b)) else {
            return self.lost(LossKind::Other);
        };
        for n in elements(doc.root_element()) {
            match n.tag() {
                "showPr" => {
                    // PowerPoint writes its defaults out: all slides, a red pen.
                    let set = n
                        .attributes()
                        .any(|a| matches!(a.value(), "1" | "true") == (a.name() == "loop"))
                        || elements(n).any(|c| match c.tag() {
                            "present" | "sldAll" | "extLst" => false,
                            "penClr" => {
                                !elements(c).any(|v| matches!(v.a("val"), "red" | "FF0000"))
                            }
                            _ => true,
                        });
                    if set {
                        self.lost(LossKind::ShowSettings);
                    }
                }
                "prnPr" => self.lost(LossKind::PrintSettings),
                // Recently used colours, and defaults of the PowerPoint window.
                "clrMru" | "extLst" => {}
                _ => self.lost(LossKind::Other),
            }
        }
    }
}

/// The kind an attribute of a kept element belongs to when it is not kept.
fn attribute(n: N, name: &str, value: &str) -> Option<LossKind> {
    use LossKind::*;
    let off = matches!(value, "" | "0" | "false");
    let kept = match (n.tag(), name) {
        // Bookkeeping of the file format.
        (_, "Ignorable" | "Requires" | "space" | "bwMode") => true,
        ("sld", "show" | "showMasterSp" | "showMasterPhAnim") => true,
        ("cSld", "name") => return (!value.is_empty()).then_some(Names),
        ("bgPr", "shadeToTitle") => true,
        ("cNvPr", "id" | "hidden") => true,
        ("cNvPr", "name") => {
            let given = n.a("id").parse::<usize>().ok().filter(|id| *id > 1);
            let own = ["Shape", "Image", "Table", "Group"]
                .iter()
                .any(|kind| given.is_some_and(|id| value == format!("{kind} {id}")));
            let frame = n
                .parent()
                .filter(|p| p.tag() == "nvGrpSpPr")
                .and_then(|p| p.parent())
                .is_some_and(|p| p.tag() == "spTree");
            return (!own && !frame && !value.is_empty()).then_some(Names);
        }
        ("cNvPr", "descr") => {
            let picture = n.parent().is_some_and(|p| p.tag() == "nvPicPr");
            return (!picture && !value.is_empty()).then_some(Names);
        }
        ("cNvPr", "title") => return (!value.is_empty()).then_some(Names),
        ("cNvSpPr", "txBox") | ("cNvPicPr", "preferRelativeResize") => true,
        ("nvPr", "isPhoto" | "userDrawn") => true,
        ("xfrm", "rot" | "flipH" | "flipV") => true,
        ("off" | "chOff", "x" | "y") | ("ext" | "chExt", "cx" | "cy") | ("prstGeom", "prst") => {
            true
        }
        ("ln", "w" | "cap" | "cmpd") => true,
        ("ln", "algn") => return (value != "ctr").then_some(ShapeDetails),
        ("bodyPr", name) => {
            let plain = match name {
                "anchor" => matches!(value, "t" | "ctr" | "b"),
                "vert" => matches!(value, "horz" | "vert" | "vert270"),
                "vertOverflow" | "horzOverflow" => value == "overflow",
                "wrap" | "lIns" | "rIns" | "tIns" | "bIns" | "numCol" | "rtlCol" => true,
                "compatLnSpc" | "spcCol" => true,
                _ => off,
            };
            return (!plain).then_some(BoxSettings);
        }
        ("pPr", "algn") => {
            return (!matches!(value, "l" | "ctr" | "r" | "just" | "dist")).then_some(Spacing);
        }
        ("pPr", "rtl" | "eaLnBrk" | "latinLnBrk" | "hangingPunct" | "defTabSz") => true,
        ("pPr", "fontAlgn") => {
            return (!matches!(value, "auto" | "base")).then_some(Spacing);
        }
        ("pPr", "marL" | "marR" | "indent" | "lvl") => true,
        ("graphicData", "uri") | ("gridCol", "w") | ("tr", "h") => true,
        ("tblPr", "rtl") => true,
        // Written as switched on.
        ("tblPr", "firstRow" | "bandRow") => return off.then_some(TableStyles),
        ("tblPr", _) => return (!off).then_some(TableStyles),
        ("tc", "rowSpan" | "gridSpan" | "hMerge" | "vMerge" | "id") => true,
        ("tcPr", "horzOverflow") => true,
        ("tcPr", "anchor") => return (value != "t").then_some(TableStyles),
        ("tcPr", _) => return Some(TableStyles),
        ("lum", "bright" | "contrast")
        | ("hsl", "sat")
        | ("alphaModFix", "amt")
        | ("clrChange", "useA") => true,
        ("blip", "embed" | "cstate" | "link") => true,
        ("srcRect", "l" | "t" | "r" | "b") => true,
        ("blipFill", "dpi" | "rotWithShape") => true,
        _ => false,
    };
    (!kept).then_some(Other)
}
