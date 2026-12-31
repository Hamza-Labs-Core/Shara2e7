// SPDX-License-Identifier: MPL-2.0
//! The header, footer, date and slide number are on the master page. The slide has their
//! words, and says which of them it shows.
use super::*;
use crate::edit::footer::Field;

const CLASSES: [&str; 4] = ["header", "footer", "date-time", "page-number"];
const DATE: usize = 2;
const NUMBER: usize = 3;

#[derive(Debug, Default)]
pub(super) struct Fields {
    /// Whether a slide is being read. Without one there is nothing to fill in.
    slide: bool,
    texts: [Option<String>; 4],
    hidden: [bool; 4],
    /// Whether the date is always that of today.
    today: bool,
}

fn on_master(n: N) -> bool {
    n.ancestors().any(|a| a.tag() == "master-page")
}

fn class(tag: &str) -> Option<usize> {
    CLASSES.iter().position(|class| *class == tag)
}

impl Fields {
    pub(super) fn of<'a>(lookup: &Styles<'a>, page: N<'a>, index: usize) -> Self {
        let mut out = Self {
            slide: true,
            hidden: CLASSES.map(|class| {
                matches!(lookup.get(page, &format!("display-{class}")), "false" | "0")
            }),
            ..Default::default()
        };
        for (i, class) in CLASSES.iter().enumerate().take(NUMBER) {
            let name = page.a(&format!("use-{class}-name"));
            let tag = format!("{class}-decl");
            let decl = page
                .parent()
                .filter(|_| !name.is_empty())
                .and_then(|p| p.children().find(|n| n.tag() == tag && n.a("name") == name));
            let Some(decl) = decl else {
                continue;
            };
            out.today |= i == DATE && decl.a("source") == "current-date";
            let text = if i == DATE && out.today {
                Field::Date(1).value(0, false)
            } else {
                content(decl)
            };
            out.texts[i] = Some(text).filter(|text| !text.trim().is_empty());
        }
        out.texts[NUMBER] = Some((index + 1).to_string());
        out
    }

    /// Which field this is, if its words are not in the file or are those of no slide.
    fn field(&self, n: N) -> Option<usize> {
        let i = class(n.tag()).filter(|_| self.slide)?;
        (i != NUMBER || on_master(n)).then_some(i)
    }

    /// Whether this node in a paragraph has words of the slide: text, white space, or a
    /// field that is filled in.
    pub(super) fn says(&self, n: N) -> bool {
        if n.is_text() {
            return n.parent().is_none_or(|p| self.field(p).is_none());
        }
        matches!(n.tag(), "s" | "tab" | "line-break") || self.field(n).is_some()
    }

    /// The words of a field. None for any other node.
    pub(super) fn text(&self, n: N) -> Option<&str> {
        Some(self.texts[self.field(n)?].as_deref().unwrap_or(""))
    }

    /// The words of a paragraph, each field once: enough to tell its direction.
    pub(super) fn content(&self, p: N) -> String {
        let mut seen = [false; CLASSES.len()];
        p.descendants()
            .filter(|n| self.says(*n))
            .filter_map(|n| match self.field(n) {
                Some(i) if std::mem::replace(&mut seen[i], true) => None,
                Some(_) => self.text(n),
                None => n.text(),
            })
            .collect()
    }

    /// The field that the editor keeps up to date.
    pub(super) fn live(&self, n: N) -> Option<&'static str> {
        match self.field(n)? {
            NUMBER => Some("slidenum"),
            DATE if self.today => Some("datetime1"),
            _ => None,
        }
    }

    /// Whether the slide does not show this object of its master.
    pub(super) fn hides(&self, n: N) -> bool {
        let Some(i) = class(n.a("class")).filter(|_| self.slide) else {
            return false;
        };
        if n.parent().is_none_or(|p| p.tag() != "master-page") {
            return false;
        }
        if self.hidden[i] {
            return true;
        }
        let mut fields = n.descendants().filter_map(|n| self.text(n)).peekable();
        fields.peek().is_some()
            && fields.all(str::is_empty)
            && n.descendants()
                .filter(|n| n.is_text() && self.says(*n))
                .all(|n| n.text().is_none_or(|text| text.trim().is_empty()))
    }

    /// What the picture of a master depends on beside the master itself.
    pub(super) fn key(&self, master: N) -> String {
        let depends = master.children().any(|n| class(n.a("class")).is_some())
            || master.descendants().any(|n| self.field(n).is_some());
        if depends {
            format!("{self:?}")
        } else {
            String::new()
        }
    }
}
