// SPDX-License-Identifier: MPL-2.0
//! Read both generations of comments. Patch existing messages in place so
//! object anchors, mentions, tasks and unrelated extensions survive edits.
use super::*;
use crate::{
    edit::{Comment, DeckSession, Message},
    keep::{NS_A, NS_R, Rel, SlideOrigin, escape, escape_attr, package::next_id},
};
use anyhow::Context;
use std::fmt::Write as _;

const MODERN: &str = "http://schemas.microsoft.com/office/powerpoint/2018/8/main";
const REL: &str = "http://schemas.microsoft.com/office/2018/10/relationships";
const EMU: f32 = 9525.;

fn key(n: N) -> String {
    if plain(n, "id").is_empty() {
        format!("{}:{}", plain(n, "authorId"), plain(n, "idx"))
    } else {
        plain(n, "id").into()
    }
}

fn body(n: N) -> String {
    if n.child("text").is_element() {
        return n.child("text").text().unwrap_or_default().into();
    }
    n.child("txBody")
        .children()
        .filter(|p| p.tag() == "p")
        .map(|p| {
            let mut line = String::new();
            for run in p.children() {
                match run.tag() {
                    "r" | "fld" => line.push_str(run.child("t").text().unwrap_or_default()),
                    "br" => line.push('\n'),
                    _ => {}
                }
            }
            line
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn read(origin: &SlideOrigin) -> Vec<Comment> {
    let mut out = vec![];
    let Some(parts) = origin.deck.parts() else {
        return out;
    };
    let mut objects = HashMap::new();
    let authors = relations(parts, PRESENTATION).unwrap_or_default();
    for rel in relations(parts, &origin.path)
        .unwrap_or_default()
        .into_iter()
        .filter(|r| role(&r.kind) == "comments")
    {
        let Some(Ok(doc)) = rel.part.map(|p| parse(parts, &p)) else {
            continue;
        };
        let root = doc.root_element();
        let classic = root.tag_name().namespace() == Some(NS_P);
        if !classic && root.tag_name().namespace() != Some(MODERN) {
            continue;
        }
        let kind = if classic { "commentAuthors" } else { "authors" };
        let mut names = HashMap::new();
        if let Some(Ok(list)) = authors
            .iter()
            .find(|r| role(&r.kind) == kind)
            .and_then(|r| r.part.as_ref())
            .map(|p| parse(parts, p))
        {
            for a in list.root_element().children().filter(Node::is_element) {
                names.insert(plain(a, "id").to_owned(), plain(a, "name").to_owned());
            }
        }
        let message = |n: N| Message {
            key: key(n),
            author: names
                .get(plain(n, "authorId"))
                .cloned()
                .unwrap_or_else(|| plain(n, "authorId").into()),
            text: body(n),
            created: plain(n, if classic { "dt" } else { "created" }).into(),
        };
        // Object comments need not have an explicit position. Show their
        // pin on the object without changing the original PowerPoint anchor.
        if !classic && let Ok(slide) = parse(parts, &origin.path) {
            for object in slide
                .descendants()
                .filter(|n| matches!(n.tag(), "sp" | "pic" | "graphicFrame" | "cxnSp" | "grpSp"))
            {
                let id = plain(object.find("cNvPr"), "id");
                let transform = object.find("xfrm");
                let value = |tag: &str, axis: &str| {
                    plain(transform.child(tag), axis)
                        .parse::<i64>()
                        .unwrap_or(0) as f32
                        / EMU
                };
                objects.insert(
                    id.to_owned(),
                    (value("off", "x") + value("ext", "cx"), value("off", "y")),
                );
            }
        }
        let mut threads = HashMap::new();
        let mut answers = vec![];
        for n in root.children().filter(|n| n.tag() == "cm") {
            let pos = n.child("pos");
            let coord = |axis: &str| {
                plain(pos, axis).parse::<i64>().unwrap_or(0) as f32 / if classic { 6. } else { EMU }
            };
            let (x, y) = if pos.is_element() {
                (coord("x"), coord("y"))
            } else {
                let mark = n.descendants().find(|n| {
                    matches!(
                        n.tag(),
                        "spMk" | "picMk" | "graphicFrameMk" | "cxnSpMk" | "grpSpMk"
                    )
                });
                mark.and_then(|n| objects.get(plain(n, "id")))
                    .copied()
                    .unwrap_or((32. + out.len() as f32 * 32., 32.))
            };
            let c = Comment {
                post: message(n),
                classic,
                x,
                y,
                resolved: matches!(plain(n, "status"), "resolved" | "closed"),
                replies: n
                    .child("replyLst")
                    .children()
                    .filter(|n| n.tag() == "reply")
                    .map(message)
                    .collect(),
            };
            if classic && let Some(parent) = n.descendants().find(|n| n.tag() == "parentCm") {
                answers.push((key(parent), c));
            } else {
                threads.insert(c.post.key.clone(), out.len());
                out.push(c);
            }
        }
        for (parent, c) in answers {
            if let Some(&i) = threads.get(&parent) {
                out[i].replies.push(c.post);
            } else {
                out.push(c);
            }
        }
    }
    out
}

fn text_body(text: &str) -> String {
    let mut xml =
        format!(r#"<p188:txBody xmlns:p188="{MODERN}" xmlns:a="{NS_A}"><a:bodyPr/><a:lstStyle/>"#);
    for line in text.split('\n') {
        let rtl = line
            .chars()
            .find(|c| c.is_alphabetic())
            .is_some_and(|c| matches!(c, '\u{590}'..='\u{8ff}'));
        let _ = write!(
            xml,
            r#"<a:p><a:pPr rtl="{}"/><a:r><a:t>{}</a:t></a:r></a:p>"#,
            u8::from(rtl),
            escape(line)
        );
    }
    xml + "</p188:txBody>"
}

fn replace_text(patch: &mut Patch, n: N, m: &Message) {
    if body(n) == m.text {
        return;
    }
    let old = n.child("text");
    if old.is_element() {
        patch.replace(
            old.range(),
            format!(r#"<p:text xmlns:p="{NS_P}">{}</p:text>"#, escape(&m.text)),
        );
    } else if n.child("txBody").is_element() {
        patch.replace(n.child("txBody").range(), text_body(&m.text));
    } else {
        patch.insert(n, &["extLst"], &text_body(&m.text));
    }
}

fn link(rels: &mut Vec<Rel>, kind: &str, path: &str) -> String {
    let id = format!("rId{}", next_id(rels));
    rels.push(Rel {
        id: id.clone(),
        kind: format!("{REL}/{kind}"),
        target: String::new(),
        external: false,
        part: Some(path.into()),
    });
    id
}

#[derive(Default)]
struct Authors {
    ids: HashMap<String, String>,
    added: String,
}

impl Authors {
    fn attributes(&mut self, m: &Message, path: &str, ordinal: usize) -> String {
        let author = self.ids.entry(m.author.clone()).or_insert_with(|| {
            let id = guid(&["author", &m.author]);
            let name = escape_attr(&m.author);
            let initials = escape_attr(
                &m.author.split_whitespace()
                    .filter_map(|s| s.chars().next())
                    .take(3)
                    .collect::<String>(),
            );
            let _ = write!(
                self.added,
                r#"<p188:author xmlns:p188="{MODERN}" id="{id}" name="{name}" initials="{initials}" userId="{id}" providerId="None"/>"#
            );
            id
        });
        let id = guid(&[path, &ordinal.to_string(), &m.created, &m.text]);
        let date = if m.created.is_empty() {
            chrono::Utc::now().to_rfc3339()
        } else {
            escape_attr(&m.created)
        };
        format!(
            r#"id="{id}" authorId="{}" created="{date}""#,
            escape_attr(author)
        )
    }
}

fn update_slide(package: &mut Package, path: &str, id: &str, add: bool) -> Result<()> {
    let doc = parse(&package.parts, path)?;
    let root = doc.root_element();
    let mut patch = Patch::new(doc.input_text());
    let list = root.child("extLst");
    if add {
        let content = root.child("cSld");
        if creation_id(root).is_none() && content.is_element() {
            let id = (number(&[path]) as u32).max(1);
            let creation = format!(
                r#"<p:ext xmlns:p="{NS_P}" uri="{{BB962C8B-B14F-4D97-AF65-F5344CB8AC3E}}"><p14:creationId xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" val="{id}"/></p:ext>"#
            );
            let extensions = content.child("extLst");
            if extensions.is_element() {
                patch.append(extensions, &creation);
            } else {
                patch.append(
                    content,
                    &format!(r#"<p:extLst xmlns:p="{NS_P}">{creation}</p:extLst>"#),
                );
            }
        }
        let ext = format!(
            r#"<p:ext xmlns:p="{NS_P}" uri="{{6950BFC3-D8DA-4A85-94F7-54DA5524770B}}"><p188:commentRel xmlns:p188="{MODERN}" xmlns:r="{NS_R}" r:id="{}"/></p:ext>"#,
            escape_attr(id)
        );
        if list.is_element() {
            patch.append(list, &ext);
        } else {
            patch.append(
                root,
                &format!(r#"<p:extLst xmlns:p="{NS_P}">{ext}</p:extLst>"#),
            );
        }
    } else {
        for ext in list.children().filter(|e| e.tag() == "ext") {
            if rel_ids(ext.child("commentRel")).any(|(_, value)| value == id) {
                patch.remove(ext);
            }
        }
    }
    let xml = patch.finish(0..doc.input_text().len());
    package.parts.insert(path.into(), xml.into_bytes().into());
    Ok(())
}

fn modern(
    package: &mut Package,
    path: &str,
    comments: &[&Comment],
    authors: &mut Authors,
    anchor: &str,
) -> Result<()> {
    let empty = format!(r#"<p188:cmLst xmlns:p188="{MODERN}"/>"#);
    let doc = if package.parts.contains_key(path) {
        parse(&package.parts, path)?
    } else {
        roxmltree::Document::parse(&empty)?
    };
    let root = doc.root_element();
    let mut patch = Patch::new(doc.input_text());
    let mut existing = HashMap::new();
    for n in root.children().filter(|n| n.tag() == "cm") {
        existing.insert(key(n), n);
    }
    let mut ordinal = 0;
    for c in comments {
        let old = existing.remove(&c.post.key);
        let list = old.map(|n| n.child("replyLst")).filter(Node::is_element);
        let mut replies = HashMap::new();
        if let Some(list) = list {
            for n in list.children().filter(|n| n.tag() == "reply") {
                replies.insert(key(n), n);
            }
        }
        let mut added = String::new();
        for m in &c.replies {
            if let Some(n) = replies.remove(&m.key) {
                replace_text(&mut patch, n, m);
            } else {
                ordinal += 1;
                let _ = write!(
                    added,
                    r#"<p188:reply xmlns:p188="{MODERN}" {}>{}</p188:reply>"#,
                    authors.attributes(m, path, ordinal),
                    text_body(&m.text)
                );
            }
        }
        for n in replies.values() {
            patch.remove(*n);
        }
        if !added.is_empty() && list.is_none() {
            added = format!(r#"<p188:replyLst xmlns:p188="{MODERN}">{added}</p188:replyLst>"#);
        }
        let status = if c.resolved { "resolved" } else { "active" };
        if let Some(n) = old {
            replace_text(&mut patch, n, &c.post);
            if c.resolved != matches!(plain(n, "status"), "resolved" | "closed") {
                patch.attr(n, "status", Some(status));
            }
            if !added.is_empty() {
                if let Some(list) = list {
                    patch.append(list, &added);
                } else {
                    patch.insert(n, &["txBody", "extLst"], &added);
                }
            }
        } else {
            ordinal += 1;
            let attrs = authors.attributes(&c.post, path, ordinal);
            let (x, y) = ((c.x * EMU).round() as i64, (c.y * EMU).round() as i64);
            patch.append(root,&format!(r#"<p188:cm xmlns:p188="{MODERN}" {attrs} status="{status}">{anchor}<p188:pos x="{x}" y="{y}"/>{added}{}</p188:cm>"#,text_body(&c.post.text)));
        }
    }
    for n in existing.values() {
        patch.remove(*n);
    }
    let xml = patch.finish(0..doc.input_text().len());
    package.write(path, xml, "application/vnd.ms-powerpoint.comments+xml");
    Ok(())
}

pub(in crate::keep) fn write_changes(
    package: &mut Package,
    session: &DeckSession,
    slides: &[String],
) -> Result<()> {
    if session.slides().iter().all(|s| s.comments.is_none()) {
        return Ok(());
    }
    let numbers = slide_numbers(&package.parts)?;
    let mut presentation = relations(&package.parts, PRESENTATION)?;
    let authors_path = presentation
        .iter()
        .find(|r| role(&r.kind) == "authors")
        .and_then(|r| r.part.clone());
    let mut authors = Authors::default();
    if let Some(path) = &authors_path {
        for a in parse(&package.parts, path)?
            .root_element()
            .children()
            .filter(|n| n.tag() == "author")
        {
            authors
                .ids
                .insert(plain(a, "name").into(), plain(a, "id").into());
        }
    }
    let mut removed_kinds = HashSet::new();
    for (slide, path) in session.slides().iter().zip(slides) {
        let Some(comments) = &slide.comments else {
            continue;
        };
        let new: Vec<_> = comments.iter().filter(|c| !c.classic).collect();
        let old: HashMap<_, _> = comments
            .iter()
            .filter(|c| c.classic)
            .flat_map(Comment::messages)
            .map(|m| (m.key.as_str(), m))
            .collect();
        let mut rels = relations(&package.parts, path)?;
        let mut target = None;
        let mut removed = HashSet::new();
        for rel in rels.iter().filter(|r| role(&r.kind) == "comments") {
            let Some(part) = &rel.part else { continue };
            let doc = parse(&package.parts, part)?;
            let root = doc.root_element();
            if root.tag_name().namespace() == Some(NS_P) {
                if old.is_empty() {
                    removed_kinds.insert(rel.kind.clone());
                    removed.insert(rel.id.clone());
                    continue;
                }
                let mut patch = Patch::new(doc.input_text());
                for n in root.children().filter(|n| n.tag() == "cm") {
                    if let Some(m) = old.get(key(n).as_str()) {
                        replace_text(&mut patch, n, m);
                    } else {
                        patch.remove(n);
                    }
                }
                let xml = patch.finish(0..doc.input_text().len());
                package.parts.insert(part.clone(), xml.into_bytes().into());
            } else if root.tag_name().namespace() == Some(MODERN) {
                if new.is_empty() {
                    removed_kinds.insert(rel.kind.clone());
                    removed.insert(rel.id.clone());
                    update_slide(package, path, &rel.id, false)?;
                } else {
                    target = Some(part.clone());
                }
            }
        }
        rels.retain(|r| !removed.contains(&r.id));
        if !new.is_empty() {
            let part = if let Some(part) = target {
                part
            } else {
                let part = package.free("ppt/comments/modernComment_1.xml");
                let id = link(&mut rels, "comments", &part);
                update_slide(package, path, &id, true)?;
                part
            };
            let doc = parse(&package.parts, path)?;
            let own = creation_id(doc.root_element()).map_or("0", |n| plain(n, "val"));
            let number = numbers.get(path).context("missing slide number")?;
            let anchor = format!(
                r#"<pc:sldMkLst xmlns:pc="{NS_COMMAND}"><pc:docMk/><pc:sldMk cId="{}" sldId="{}"/></pc:sldMkLst>"#,
                escape_attr(own),
                escape_attr(number)
            );
            modern(package, &part, &new, &mut authors, &anchor)?;
        }
        package.set_relations(path, &rels)?;
    }
    if !authors.added.is_empty() {
        let (path, xml) = if let Some(path) = authors_path {
            let doc = parse(&package.parts, &path)?;
            let mut patch = Patch::new(doc.input_text());
            patch.append(doc.root_element(), &authors.added);
            (path, patch.finish(0..doc.input_text().len()))
        } else {
            let path = "ppt/authors.xml".to_string();
            link(&mut presentation, "authors", &path);
            (
                path,
                format!(
                    r#"<p188:authorLst xmlns:p188="{MODERN}">{}</p188:authorLst>"#,
                    authors.added
                ),
            )
        };
        package.write(&path, xml, "application/vnd.ms-powerpoint.authors+xml");
    }
    if !removed_kinds.is_empty() {
        for path in slides {
            for r in relations(&package.parts, path)? {
                removed_kinds.remove(&r.kind);
            }
        }
        presentation.retain(|r| {
            let Some((ns, "authors" | "commentAuthors")) = r.kind.rsplit_once('/') else {
                return true;
            };
            !removed_kinds.contains(&format!("{ns}/comments"))
        });
    }
    package.set_relations(PRESENTATION, &presentation)
}
