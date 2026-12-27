// SPDX-License-Identifier: MPL-2.0
//! Outline levels are zero for titles and one through nine for body text.
use super::*;
use std::io::Read;

struct Line {
    text: String,
    level: usize,
    rtl: Option<bool>,
}

fn plain(text: &str) -> impl Iterator<Item = Line> + '_ {
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|raw| {
            let text = raw.trim();
            if text.is_empty() {
                return None;
            }
            let indent = raw[..raw.len() - raw.trim_start().len()]
                .chars()
                .map(|c| if c == '\t' { 4 } else { 1 })
                .sum::<usize>();
            let rest = text.trim_start_matches('#');
            let (level, text) = if rest.len() < text.len() && rest.starts_with(' ') {
                (text.len() - rest.len() - 1, rest.trim_start())
            } else if let Some(item) = text
                .strip_prefix(['-', '*', '•'])
                .and_then(|s| s.strip_prefix(' '))
            {
                (1 + indent.div_ceil(4), item.trim())
            } else {
                (indent.div_ceil(4), text)
            };
            Some(Line {
                text: text.into(),
                level,
                rtl: None,
            })
        })
}

fn part(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> Result<String> {
    let mut xml = String::new();
    let limit = 8 * 1024 * 1024;
    zip.by_name(name)?
        .take(limit + 1)
        .read_to_string(&mut xml)?;
    ensure!(xml.len() as u64 <= limit, "outline too large");
    Ok(xml)
}

type Node<'a> = roxmltree::Node<'a, 'a>;
fn child<'a>(n: Node<'a>, name: &str) -> Option<Node<'a>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}
fn attr<'a>(n: Node<'a>, name: &str) -> Option<&'a str> {
    n.attributes().find(|a| a.name() == name).map(|a| a.value())
}
fn value<'a>(n: Node<'a>, name: &str) -> Option<&'a str> {
    attr(child(n, name)?, "val")
}
fn heading(name: &str) -> Option<usize> {
    let name = name.to_ascii_lowercase();
    let level: usize = name.strip_prefix("heading")?.trim().parse().ok()?;
    level.checked_sub(1).filter(|n| *n < 9)
}
fn properties(p: Node) -> (Option<usize>, Option<bool>) {
    let level = value(p, "outlineLvl")
        .and_then(|s| s.parse().ok())
        .filter(|n| *n < 9);
    let rtl = child(p, "bidi").map(|b| !matches!(attr(b, "val"), Some("0" | "false" | "off")));
    (level, rtl)
}

fn word(bytes: &[u8]) -> Result<Vec<Line>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() <= 4096, "too many document parts");
    let mut styles = HashMap::new();
    if zip.by_name("word/styles.xml").is_ok() {
        let xml = part(&mut zip, "word/styles.xml")?;
        let doc = roxmltree::Document::parse(&xml)?;
        for style in doc.root_element().children().filter(|n| n.is_element()) {
            if let Some(id) = attr(style, "styleId") {
                let (level, rtl) = child(style, "pPr").map(properties).unwrap_or_default();
                styles.insert(
                    id.to_owned(),
                    (
                        level.or_else(|| value(style, "name").and_then(heading)),
                        rtl,
                    ),
                );
            }
        }
    }
    let xml = part(&mut zip, "word/document.xml")?;
    let doc = roxmltree::Document::parse(&xml)?;
    let body = child(doc.root_element(), "body").context("missing body")?;
    let mut lines = Vec::new();
    for p in body
        .children()
        .filter(|p| p.is_element() && p.tag_name().name() == "p")
    {
        let mut text = String::new();
        for n in p.descendants().filter(|n| n.is_element()) {
            match n.tag_name().name() {
                "t" => text.push_str(n.text().unwrap_or_default()),
                "tab" | "br" => text.push(' '),
                _ => {}
            }
        }
        if text.trim().is_empty() {
            continue;
        }
        let props = child(p, "pPr");
        let style = props.and_then(|n| value(n, "pStyle")).unwrap_or_default();
        let (depth, bidi) = styles.get(style).copied().unwrap_or_default();
        let (level, rtl) = props.map(properties).unwrap_or_default();
        let list = props
            .and_then(|n| child(n, "numPr"))
            .and_then(|n| value(n, "ilvl"))
            .and_then(|s| s.parse::<u8>().ok())
            .map(|n| usize::from(n) + 1);
        lines.push(Line {
            text,
            level: level
                .or(depth)
                .or_else(|| heading(style))
                .or(list)
                .unwrap_or(1),
            rtl: rtl.or(bidi),
        });
    }
    Ok(lines)
}

impl DeckSession {
    /// Insert a UTF-8 or DOCX outline after a slide in one undo step.
    pub fn insert_outline(&mut self, after: usize, bytes: &[u8], docx: bool) -> Result<usize> {
        ensure!(
            bytes.len() <= 32 * 1024 * 1024 && after < self.slide_count(),
            "invalid outline"
        );
        let mut pages: Vec<Vec<TextParagraph>> = Vec::new();
        let mut total = 0;
        let lines: Box<dyn Iterator<Item = Line> + '_> = if docx {
            Box::new(word(bytes)?.into_iter())
        } else {
            ensure!(bytes.len() <= MAX_DECK_TEXT_BYTES, "outline too large");
            Box::new(plain(std::str::from_utf8(bytes)?))
        };
        for line in lines {
            total += line.text.len();
            ensure!(
                total <= MAX_DECK_TEXT_BYTES && !line.text.contains('\0'),
                "invalid outline text"
            );
            let title = line.level == 0 || pages.is_empty();
            if title {
                ensure!(
                    pages.len() + self.slide_count() < MAX_EDIT_SLIDES,
                    "slide limit"
                );
                pages.push(Vec::new());
            }
            let page = pages.last_mut().context("missing title")?;
            ensure!(page.len() <= MAX_PARAGRAPHS_PER_BOX, "too many paragraphs");
            let rtl = line.rtl.or_else(||line.text.chars().find(|c|c.is_alphabetic())
                .map(|c|matches!(c,'\u{590}'..='\u{8ff}'|'\u{fb1d}'..='\u{fdff}'|'\u{fe70}'..='\u{fefc}')))
                .unwrap_or_else(||page.first().is_some_and(|p|p.rtl));
            let mut p = TextParagraph::plain(line.text, if title { 32. } else { 20. }, rtl);
            if title {
                p.runs[0].bold = true;
            } else {
                p.list = ListItem::bullet(20.);
                p.list.set_level((line.level - 1).min(8) as u8);
            }
            page.push(p);
        }
        let count = pages.len();
        ensure!(count > 0, "empty outline");
        self.together(|deck| {
            for (i, mut page) in pages.into_iter().enumerate() {
                let title = page.remove(0);
                let at =
                    deck.add_slide(Some(after + i), SlideLayoutKind::TitleAndContent, title.rtl)?;
                if page.is_empty() {
                    page.push(TextParagraph::plain("", 20., title.rtl));
                }
                for (el, mut paragraphs) in [vec![title], page].into_iter().enumerate() {
                    let shape = &deck.slides[at].elements[el];
                    let ElementKind::Shape {
                        paragraphs: template,
                        ..
                    } = &shape.kind
                    else {
                        bail!("missing layout")
                    };
                    for p in &mut paragraphs {
                        p.runs[0].color = template[0].runs[0].color;
                    }
                    deck.set_shape_paragraphs(at, shape.id, paragraphs)?;
                }
            }
            Ok(count)
        })
    }
}

/// Edits address a line within a slide. The title always occupies row zero.
#[derive(Clone, Copy, Debug)]
pub enum OutlineEdit<'a> {
    Text(&'a str),
    Insert,
    Promote,
    Demote,
    Earlier,
    Later,
    Remove,
}

impl EditableSlide {
    fn outline_shapes(&self) -> impl Iterator<Item = (&SlideElement, &[TextParagraph])> {
        self.elements.iter().filter_map(|el| {
            let ElementKind::Shape {
                paragraphs, shape, ..
            } = &el.kind
            else {
                return None;
            };
            (el.footer.is_none()
                && !el.kind.is_hidden()
                && (el.title
                    || *shape == ShapeKind::TextBox
                    || paragraphs.iter().any(|p| p.list.shows())))
            .then_some((el, paragraphs.as_slice()))
        })
    }

    fn body_lines(&self) -> impl Iterator<Item = (u64, usize, &TextParagraph)> {
        self.outline_shapes()
            .filter(|(el, _)| !el.title)
            .flat_map(|(el, ps)| {
                ps.iter()
                    .enumerate()
                    .filter(move |(_, p)| {
                        ps.len() > 1 || p.list.shows() || p.runs.iter().any(|r| !r.text.is_empty())
                    })
                    .map(move |(i, p)| (el.id, i, p))
            })
    }

    /// Levels 1 through 9 correspond to DrawingML levels 0 through 8.
    pub fn outline_lines(&self) -> impl Iterator<Item = (u8, String)> {
        let title = self
            .outline_shapes()
            .find(|(el, _)| el.title)
            .map(|(_, ps)| {
                ps.iter()
                    .map(TextParagraph::plain_text)
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default();
        std::iter::once((0, title)).chain(
            self.body_lines()
                .map(|(_, _, p)| (1 + p.list.level(), p.plain_text())),
        )
    }
}

impl DeckSession {
    /// Return the slide and line to focus after this undoable edit.
    pub fn edit_outline(
        &mut self,
        index: usize,
        row: usize,
        edit: OutlineEdit<'_>,
        rtl: bool,
    ) -> Result<(usize, usize)> {
        use OutlineEdit::*;
        let slide = self.slide(index).context("missing slide")?;
        if row == 0 && matches!(edit, Earlier | Later) {
            let to = if matches!(edit, Earlier) {
                index.saturating_sub(1)
            } else {
                (index + 1).min(self.slide_count() - 1)
            };
            self.move_slide(index, to)?;
            return Ok((to, 0));
        }
        let title = row == 0 && !matches!(edit, Insert);
        let target = if title {
            slide
                .outline_shapes()
                .find(|(el, _)| el.title)
                .map(|(el, _)| (el.id, 0))
        } else if row == 0 {
            slide
                .outline_shapes()
                .find(|(el, _)| !el.title)
                .map(|(el, _)| (el.id, 0))
        } else {
            let (id, at, _) = slide.body_lines().nth(row - 1).context("missing line")?;
            Some((id, at))
        };
        let size = if title { 32. } else { 20. };
        let Some((id, at)) = target else {
            let mut p = match edit {
                Text(t) => TextParagraph::plain(t, size, rtl),
                Insert => TextParagraph::plain("", size, rtl),
                _ => bail!("missing outline line"),
            };
            if title {
                p.runs[0].bold = true;
            } else {
                p.list = ListItem::bullet(size);
            }
            let mut layout = self.build_layout_slide(None, SlideLayoutKind::TitleAndContent, rtl);
            let mut el = layout.elements.remove(usize::from(!title));
            let ElementKind::Shape { paragraphs, .. } = &mut el.kind else {
                bail!("missing text box")
            };
            *paragraphs = vec![p];
            self.add(index, el)?;
            return Ok((index, usize::from(!title)));
        };
        let ElementKind::Shape { paragraphs, .. } =
            &slide.element(id).context("missing shape")?.kind
        else {
            bail!("missing text")
        };
        let mut ps = paragraphs.clone();
        let mut next = row;
        match edit {
            Text(text) => {
                let range = if title { 0..ps.len() } else { at..at + 1 };
                let mut replacement =
                    TextParagraph::reconcile(&ps[range.clone()], text, size, rtl)?;
                if ps[range.clone()]
                    .iter()
                    .all(|p| p.runs.iter().all(|r| r.text.is_empty()))
                {
                    for p in &mut replacement {
                        p.rtl = rtl;
                        p.align = if rtl {
                            TextAlign::Right
                        } else {
                            TextAlign::Left
                        };
                    }
                }
                ps.splice(range, replacement);
            }
            Insert => {
                let mut p = TextParagraph::plain("", size, rtl);
                p.list = ListItem::bullet(size);
                if row > 0 {
                    p.list.set_level(ps[at].list.level());
                }
                if row == 0 && ps.len() == 1 && !ps[0].list.shows() && ps[0].plain_text().is_empty()
                {
                    ps[0] = p;
                } else {
                    ps.insert(if row == 0 { 0 } else { at + 1 }, p);
                }
                next += 1;
            }
            Promote | Demote if !title => {
                let level = ps[at].list.level();
                if !ps[at].list.shows() {
                    ps[at].list = ListItem::bullet(size);
                }
                ps[at].list.set_level(if matches!(edit, Promote) {
                    level.saturating_sub(1)
                } else {
                    (level + 1).min(8)
                });
            }
            Earlier if at > 0 => {
                ps.swap(at, at - 1);
                next -= 1;
            }
            Later if at + 1 < ps.len() => {
                ps.swap(at, at + 1);
                next += 1;
            }
            Remove if !title => {
                ps.remove(at);
                if ps.is_empty() {
                    ps.push(TextParagraph::plain("", size, rtl));
                }
                next -= 1;
            }
            _ => return Ok((index, row)),
        }
        self.set_shape_paragraphs(index, id, ps)?;
        Ok((index, next))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn paragraphs(deck: &DeckSession, element: usize) -> &[TextParagraph] {
        let ElementKind::Shape { paragraphs, .. } = &deck.slides()[1].elements[element].kind else {
            panic!("expected text")
        };
        paragraphs
    }

    #[test]
    fn text_levels_direction_and_history() -> Result<()> {
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
        let text = "\u{feff}المقدمة\r\n\tأولاً\r\n\t\tDetail\r\n# Next\n## Point\n";
        assert_eq!(deck.insert_outline(0, text.as_bytes(), false)?, 2);
        assert!(paragraphs(&deck, 0)[0].rtl);
        let body = paragraphs(&deck, 1);
        assert!(body[0].rtl && !body[1].rtl);
        assert_eq!((body[0].list.level(), body[1].list.level()), (0, 1));
        assert!(deck.undo());
        assert_eq!(deck.slide_count(), 1);
        assert!(deck.redo());
        assert_eq!(deck.slide_count(), 3);
        assert!(deck.insert_outline(0, b"\n", false).is_err());
        assert!(deck.insert_outline(0, b"broken", true).is_err());
        assert_eq!(deck.slide_count(), 3);
        Ok(())
    }

    #[test]
    fn word_styles_and_explicit_direction() -> Result<()> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default();
        zip.start_file("word/styles.xml", opts)?;
        zip.write_all(br#"<w:styles xmlns:w="urn:word"><w:style w:styleId="custom"><w:pPr><w:outlineLvl w:val="0"/><w:bidi/></w:pPr></w:style></w:styles>"#)?;
        zip.start_file("word/document.xml", opts)?;
        zip.write_all(r#"<w:document xmlns:w="urn:word"><w:body>
        <w:p><w:pPr><w:pStyle w:val="custom"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>نقطة</w:t></w:r></w:p>
        <w:p><w:pPr><w:outlineLvl w:val="2"/><w:bidi w:val="0"/></w:pPr><w:r><w:t>تفصيل</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>End</w:t></w:r></w:p>
        </w:body></w:document>"#.as_bytes())?;
        let bytes = zip.finish()?.into_inner();
        let mut deck = DeckSession::new_blank(SlideAspect::Widescreen16x9)?;
        assert_eq!(deck.insert_outline(0, &bytes, true)?, 2);
        assert!(paragraphs(&deck, 0)[0].rtl);
        let body = paragraphs(&deck, 1);
        assert_eq!(body[0].plain_text(), "نقطة");
        assert!(body[0].rtl && !body[1].rtl);
        assert_eq!(body[1].list.level(), 1);
        Ok(())
    }
}
