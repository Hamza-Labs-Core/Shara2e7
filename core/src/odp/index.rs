// SPDX-License-Identifier: MPL-2.0
//! One XML part holds every page of a presentation. This is where each page
//! and each style is in it, so reading one slide does not read all the others.
use super::*;
use std::{collections::BTreeSet, ops::Range};

#[derive(Default)]
pub(super) struct Index {
    /// The document without its pages and its named automatic styles, and where in it
    /// they go.
    around: Vec<u8>,
    styles_at: usize,
    pages_at: usize,
    /// Where each page and each of those styles is in the whole document.
    page_ranges: Vec<Range<usize>>,
    style_ranges: Vec<Range<usize>>,
    /// The style names in use, as indices of `named`: in the rest of the
    /// document, in each page, and in each style.
    rest: Vec<usize>,
    pages: Vec<Vec<usize>>,
    styles: Vec<Vec<usize>>,
    /// The styles with each name. Two families can use the same one.
    named: Vec<Vec<usize>>,
}

pub(crate) fn pages<'a>(doc: &'a Xml<'a>) -> impl Iterator<Item = N<'a>> {
    doc.root_element()
        .find("presentation")
        .children()
        .filter(|n| n.tag() == "page")
}

/// Every attribute counts, because any of them can name a style.
fn used(n: N, names: &HashMap<&str, usize>, found: &mut Vec<usize>) {
    found.extend(n.attributes().filter_map(|a| names.get(a.value())));
}

fn used_within(n: N, names: &HashMap<&str, usize>) -> Vec<usize> {
    let mut found = vec![];
    for n in n.descendants() {
        used(n, names, &mut found);
    }
    found.sort_unstable();
    found.dedup();
    found
}

impl Index {
    pub(super) fn new<'a>(doc: &'a Xml<'a>) -> Self {
        let mut index = Self::default();
        let mut names = HashMap::new();
        let mut styles = vec![];
        let nested = |n: &N| n.descendants().any(|n| n.tag() == "presentation");
        for style in doc
            .root_element()
            .children()
            .filter(|n| n.tag() == "automatic-styles" && !nested(n))
            .flat_map(|n| n.children())
            .filter(|n| n.is_element() && !n.a("name").is_empty())
        {
            let name = *names.entry(style.a("name")).or_insert_with(|| {
                index.named.push(vec![]);
                index.named.len() - 1
            });
            index.named[name].push(styles.len());
            index.style_ranges.push(style.range());
            styles.push(style);
        }
        let mut apart: HashSet<_> = styles.iter().map(|n| n.id()).collect();
        for page in pages(doc) {
            apart.insert(page.id());
            index.page_ranges.push(page.range());
            index.pages.push(used_within(page, &names));
        }
        index.styles = styles.iter().map(|n| used_within(*n, &names)).collect();
        let mut waiting = vec![doc.root_element()];
        while let Some(n) = waiting.pop() {
            if !apart.contains(&n.id()) {
                used(n, &names, &mut index.rest);
                waiting.extend(n.children());
            }
        }
        index.rest.sort_unstable();
        index.rest.dedup();
        index.cut(doc.input_text().as_bytes());
        index
    }

    fn cut(&mut self, text: &[u8]) {
        let pages = self.page_ranges.iter().map(|range| (range, 0));
        let styles = self.style_ranges.iter().map(|range| (range, 1));
        let mut cuts: Vec<_> = pages.chain(styles).collect();
        cuts.sort_unstable_by_key(|(range, _)| range.start);
        let mut around = vec![];
        let mut places = [None; 2];
        let mut at = 0;
        for (range, kind) in cuts {
            let between = &text[at..range.start];
            // A file can have a new line after each of them.
            if !between.iter().all(u8::is_ascii_whitespace) {
                around.extend_from_slice(between);
            }
            places[kind].get_or_insert(around.len());
            at = range.end;
        }
        around.extend_from_slice(&text[at..]);
        [self.pages_at, self.styles_at] = places.map(|at| at.unwrap_or(around.len()));
        self.around = around;
    }

    /// The document with this page alone and the styles it needs.
    pub(super) fn page(&self, parts: &Parts, page: usize) -> Result<String> {
        let own = self.pages.get(page).context("missing ODP slide")?;
        let text = parts.get("content.xml").context("missing ODP content")?;
        let mut waiting: Vec<_> = self.rest.iter().chain(own).copied().collect();
        let mut seen = HashSet::new();
        let mut needed = BTreeSet::new();
        while let Some(name) = waiting.pop() {
            if !seen.insert(name) {
                continue;
            }
            for &style in &self.named[name] {
                needed.insert(style);
                waiting.extend(&self.styles[style]);
            }
        }
        let styles: Vec<_> = needed.iter().map(|i| &self.style_ranges[*i]).collect();
        let mut places = [
            (self.styles_at, styles),
            (self.pages_at, vec![&self.page_ranges[page]]),
        ];
        places.sort_by_key(|(at, _)| *at);
        let mut out = vec![];
        let mut last = 0;
        for (at, ranges) in places {
            out.extend_from_slice(&self.around[last..at]);
            for range in ranges {
                out.extend_from_slice(&text[range.clone()]);
            }
            last = at;
        }
        out.extend_from_slice(&self.around[last..]);
        Ok(String::from_utf8(out)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_comes_with_the_styles_it_needs_and_no_other_page() {
        let style = |name: &str, rest: &str| format!(r#"<style name="{name}"{rest}/>"#);
        let styles = [
            style("one", r#" list-style-name="dots""#),
            style("two", ""),
            style("dots", r#" parent-style-name="base""#),
            style("base", ""),
            style("shown", ""),
            "<default-style/>".into(),
        ];
        let [one, two, dots, base, shown, plain] = &styles;
        let pages = [
            r#"<page name="A"><p style-name="one"/></page>"#,
            r#"<page name="B"><p style-name="two"/></page>"#,
        ];
        let [a, b] = pages;
        let whole = |styles: &[&String], page: &str| {
            let styles: String = styles.iter().map(|s| s.as_str()).collect();
            format!(
                r#"<d><automatic-styles>{styles}</automatic-styles><body><presentation><decl style-name="shown"/>{page}<settings/></presentation></body></d>"#
            )
        };
        let all = whole(&styles.each_ref(), &pages.concat());
        let index = Index::new(&Xml::parse(&all).unwrap());
        let parts: Parts = [("content.xml".to_owned(), all.into_bytes().into())]
            .into_iter()
            .collect();
        assert_eq!(
            index.page(&parts, 0).unwrap(),
            whole(&[one, dots, base, shown, plain], a)
        );
        assert_eq!(
            index.page(&parts, 1).unwrap(),
            whole(&[two, shown, plain], b)
        );
        assert!(index.page(&parts, 2).is_err());
    }
}
