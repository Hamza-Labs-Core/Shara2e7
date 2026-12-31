// SPDX-License-Identifier: MPL-2.0
//! Comments as ODF has them. Which one a reply answers, and which are resolved, is not in
//! the standard yet: that is written the way LibreOffice does, and the way older versions
//! of this app read it.
use super::*;
use crate::edit::Comment;

const COMMENT_NS: &str = r#"xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:loext="urn:org:documentfoundation:names:experimental:office:xmlns:loext:1.0" xmlns:shr="urn:shara2e7:comments:1.0""#;

/// A line of text. XML programs may join spaces, so all but single ones between words
/// are elements.
fn line(out: &mut String, text: &str) {
    let mut rest = text;
    while !rest.is_empty() {
        let end = rest.find([' ', '\t']).unwrap_or(rest.len());
        out.push_str(&escape(&rest[..end]));
        let first = end == 0 && rest.len() == text.len();
        rest = &rest[end..];
        if let Some(after) = rest.strip_prefix('\t') {
            out.push_str("<text:tab/>");
            rest = after;
            continue;
        }
        let after = rest.trim_start_matches(' ');
        match rest.len() - after.len() {
            0 => {}
            1 if !first && !after.is_empty() && !after.starts_with('\t') => out.push(' '),
            count => {
                // A reader takes no more than this from one element.
                for from in (0..count).step_by(1024) {
                    write!(out, r#"<text:s text:c="{}"/>"#, (count - from).min(1024)).unwrap();
                }
            }
        }
        rest = after;
    }
}

/// Each name starts with `names`, so no two on the page are the same.
pub(super) fn write(out: &mut String, names: &str, threads: &[Comment]) {
    for (t, thread) in threads.iter().enumerate() {
        let resolved = thread.resolved;
        for (i, m) in thread.messages().enumerate() {
            write!(
                out,
                r#"<office:annotation {COMMENT_NS} office:name="{names}-{t}-{i}" svg:x="{}" svg:y="{}" loext:resolved="{resolved}" shr:resolved="{resolved}""#,
                length(thread.x),
                length(thread.y)
            )
            .unwrap();
            if i > 0 {
                write!(
                    out,
                    r#" loext:parent-name="{names}-{t}-0" shr:reply-to="previous""#
                )
                .unwrap();
            }
            write!(out, "><dc:creator>{}</dc:creator>", escape(&m.author)).unwrap();
            if !m.created.is_empty() {
                write!(out, "<dc:date>{}</dc:date>", escape(&m.created)).unwrap();
            }
            for text in m.text.split('\n') {
                out.push_str("<text:p>");
                line(out, text);
                out.push_str("</text:p>");
            }
            out.push_str("</office:annotation>");
        }
    }
}
