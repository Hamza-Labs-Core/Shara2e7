// SPDX-License-Identifier: MPL-2.0
//! Small changes to XML that keep every other byte of it.
use crate::{Element, N};
use std::ops::Range;

pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || matches!(c, '\u{FFFE}' | '\u{FFFF}') => {}
            c => out.push(c),
        }
    }
    out
}

/// XML processors normalize whitespace in attributes unless it is referenced.
pub(crate) fn escape_attr(text: &str) -> String {
    escape(text)
        .replace('\n', "&#10;")
        .replace('\r', "&#13;")
        .replace('\t', "&#9;")
}

/// The start tag of an element: the end of its name, its closing bracket, and
/// whether the element ends there.
struct Tag {
    name: Range<usize>,
    close: usize,
    empty: bool,
}

pub(crate) struct Patch<'a> {
    text: &'a str,
    edits: Vec<(Range<usize>, String)>,
    // What goes into elements without content, by the start of the element.
    filled: Vec<(usize, Tag, String)>,
}

impl<'a> Patch<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        Self {
            text,
            edits: vec![],
            filled: vec![],
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.edits.is_empty() && self.filled.is_empty()
    }

    fn tag(&self, n: N) -> Tag {
        let range = n.range();
        let bytes = self.text.as_bytes();
        let start = range.start + 1;
        let mut at = start;
        while at < range.end && !matches!(bytes[at], b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'>') {
            at += 1;
        }
        let name = start..at;
        let mut quote = None;
        while at < range.end {
            match (quote, bytes[at]) {
                (Some(open), c) if c == open => quote = None,
                (None, c @ (b'"' | b'\'')) => quote = Some(c),
                (None, b'>') => break,
                _ => {}
            }
            at += 1;
        }
        Tag {
            name,
            close: at,
            empty: at > 0 && bytes[at - 1] == b'/',
        }
    }

    pub(crate) fn replace(&mut self, range: Range<usize>, xml: impl Into<String>) {
        self.edits.push((range, xml.into()));
    }

    pub(crate) fn remove(&mut self, n: N) {
        self.replace(n.range(), "");
    }

    /// Set an attribute without a namespace, or take it away.
    pub(crate) fn attr(&mut self, n: N, name: &str, value: Option<&str>) {
        let old = n
            .attributes()
            .find(|a| a.name() == name && a.namespace().is_none());
        match (old, value) {
            (Some(old), Some(value)) => self.replace(old.range_value(), escape_attr(value)),
            (Some(old), None) => self.replace(old.range(), ""),
            (None, Some(value)) => {
                let at = self.tag(n).name.end;
                self.replace(at..at, format!(r#" {name}="{}""#, escape_attr(value)));
            }
            (None, None) => {}
        }
    }

    /// Declare a namespace on an element.
    pub(crate) fn declare(&mut self, n: N, prefix: Option<&str>, uri: &str) {
        let at = self.tag(n).name.end;
        let colon = if prefix.is_some() { ":" } else { "" };
        let prefix = prefix.unwrap_or("");
        self.replace(
            at..at,
            format!(r#" xmlns{colon}{prefix}="{}""#, escape(uri)),
        );
    }

    /// Give an element another name; `name` has its prefix.
    pub(crate) fn rename(&mut self, n: N, name: &str) {
        let tag = self.tag(n);
        if !tag.empty
            && let Some(end) = self.end_tag(n)
        {
            let len = tag.name.len();
            self.replace(end + 2..end + 2 + len, name);
        }
        self.replace(tag.name, name);
    }

    fn end_tag(&self, n: N) -> Option<usize> {
        let range = n.range();
        self.text[range.clone()]
            .rfind("</")
            .map(|at| range.start + at)
    }

    /// Put XML at the end of an element.
    pub(crate) fn append(&mut self, n: N, xml: &str) {
        let tag = self.tag(n);
        if !tag.empty {
            let at = self.end_tag(n).unwrap_or(tag.close + 1);
            self.replace(at..at, xml);
            return;
        }
        let start = n.range().start;
        match self.filled.iter_mut().find(|(at, ..)| *at == start) {
            Some((.., content)) => content.push_str(xml),
            None => self.filled.push((start, tag, xml.to_owned())),
        }
    }

    pub(crate) fn before(&mut self, n: N, xml: &str) {
        let at = n.range().start;
        self.replace(at..at, xml);
    }

    pub(crate) fn after(&mut self, n: N, xml: &str) {
        let at = n.range().end;
        self.replace(at..at, xml);
    }

    /// Put XML into an element, before the first child that has to come
    /// after it.
    pub(crate) fn insert(&mut self, parent: N, later: &[&str], xml: &str) {
        let next = parent
            .children()
            .find(|c| c.is_element() && later.contains(&c.tag()));
        match next {
            Some(next) => self.before(next, xml),
            None => self.append(parent, xml),
        }
    }

    /// This part of the text, with the changes made to it.
    pub(crate) fn finish(mut self, range: Range<usize>) -> String {
        for (_, tag, content) in std::mem::take(&mut self.filled) {
            // It may have got another name.
            let renamed = self.edits.iter().find(|(range, _)| *range == tag.name);
            let name = renamed.map_or(&self.text[tag.name], |(_, name)| name);
            let closed = format!(">{content}</{name}>");
            self.edits.push((tag.close - 1..tag.close + 1, closed));
        }
        // At one place, new text comes before what is replaced there. Changes
        // inside of a part that is replaced as a whole are dropped.
        self.edits.sort_by_key(|(r, _)| {
            (
                r.start,
                if r.is_empty() {
                    0
                } else {
                    usize::MAX - r.len()
                },
            )
        });
        let mut out = String::with_capacity(range.len() + 256);
        let mut at = range.start;
        for (r, xml) in self.edits {
            if r.start < at || r.end > range.end {
                continue;
            }
            out.push_str(&self.text[at..r.start]);
            out.push_str(&xml);
            at = r.end;
        }
        out.push_str(&self.text[at..range.end]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roxmltree::Document;

    fn change(xml: &str, with: impl FnOnce(&mut Patch, N)) -> String {
        let doc = Document::parse(xml).unwrap();
        let mut patch = Patch::new(xml);
        with(&mut patch, doc.root_element());
        patch.finish(0..xml.len())
    }

    #[test]
    fn everything_else_stays() {
        let xml = "<a  x='1'\n y=\"a>b\"><!-- c --><b/><c>ت</c ></a>";
        assert_eq!(change(xml, |_, _| {}), xml);
        assert_eq!(
            change(xml, |p, n| p.attr(n, "x", Some("\"2'"))),
            "<a  x='&quot;2&apos;'\n y=\"a>b\"><!-- c --><b/><c>ت</c ></a>"
        );
        assert_eq!(
            change(xml, |p, n| {
                p.append(n, "<z/>");
                p.append(n.child("b"), "<d/>");
                p.append(n.child("b"), "<e/>");
                p.attr(n.child("b"), "k", Some("v"));
                p.rename(n.child("c"), "q");
            }),
            "<a  x='1'\n y=\"a>b\"><!-- c --><b k=\"v\"><d/><e/></b><q>ت</q ><z/></a>"
        );
        assert_eq!(
            change("<a><b/></a>", |p, n| {
                p.append(n.child("b"), "<d/>");
                p.rename(n.child("b"), "q");
            }),
            "<a><q><d/></q></a>"
        );
        assert_eq!(
            change(xml, |p, n| {
                p.attr(n.child("b"), "k", Some("v"));
                p.before(n.child("b"), "<n/>");
                p.remove(n.child("b"));
                p.insert(n, &["c"], "<m/>");
            }),
            "<a  x='1'\n y=\"a>b\"><!-- c --><n/><m/><c>ت</c ></a>"
        );
    }
}
