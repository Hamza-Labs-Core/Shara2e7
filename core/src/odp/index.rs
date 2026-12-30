// SPDX-License-Identifier: MPL-2.0
//! One XML part holds every page of a presentation. This is where each page
//! and each style is in it, so reading one slide does not read all the others.
use super::*;
use std::ops::Range;

#[derive(Clone, Copy)]
enum Cut {
    Page(usize),
    Style(usize),
}

#[derive(Default)]
pub(super) struct Index {
    /// The pages and the named automatic styles, in the order of the document.
    cuts: Vec<(Range<usize>, Cut)>,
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
            index.cuts.push((style.range(), Cut::Style(styles.len())));
            styles.push(style);
        }
        let mut apart: HashSet<_> = styles.iter().map(|n| n.id()).collect();
        for page in pages(doc) {
            apart.insert(page.id());
            index
                .cuts
                .push((page.range(), Cut::Page(index.pages.len())));
            index.pages.push(used_within(page, &names));
        }
        index.cuts.sort_unstable_by_key(|(range, _)| range.start);
        index.styles = styles.iter().map(|n| used_within(*n, &names)).collect();
        let mut waiting = vec![doc.root_element()];
        while let Some(n) = waiting.pop() {
            if !apart.contains(&n.id()) {
                used(n, &names, &mut index.rest);
                waiting.extend(n.children());
            }
        }
        index
    }

    /// The document with this page alone and the styles it needs.
    pub(super) fn page(&self, parts: &Parts, page: usize) -> Result<String> {
        let own = self.pages.get(page).context("missing ODP slide")?;
        let text = std::str::from_utf8(parts.get("content.xml").context("missing ODP content")?)?;
        let mut waiting: Vec<_> = self.rest.iter().chain(own).copied().collect();
        let mut seen = vec![false; self.named.len()];
        let mut needed = vec![false; self.styles.len()];
        while let Some(name) = waiting.pop() {
            if std::mem::replace(&mut seen[name], true) {
                continue;
            }
            for &style in &self.named[name] {
                needed[style] = true;
                waiting.extend(&self.styles[style]);
            }
        }
        let mut out = String::new();
        let mut at = 0;
        for (range, cut) in &self.cuts {
            let keep = match *cut {
                Cut::Page(i) => i == page,
                Cut::Style(i) => needed[i],
            };
            if !keep {
                out.push_str(&text[at..range.start]);
                at = range.end;
            }
        }
        out.push_str(&text[at..]);
        Ok(out)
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
