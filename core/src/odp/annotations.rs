// SPDX-License-Identifier: MPL-2.0
//! The comments of a page. Any program can have written them: a reply names the comment
//! it answers, and older files of this app say only that it answers the one before.
use super::*;
use crate::edit::{Comment, Message};

/// The words of a paragraph, with the spaces and tabs that ODF has as elements.
fn words(p: N, budget: &mut Budget) -> Result<String> {
    let mut out = String::new();
    for n in p.descendants() {
        let from = out.len();
        match n.tag() {
            "s" => {
                let count = n.num("c", 1.).clamp(1., 1024.) as usize;
                out.extend(std::iter::repeat_n(' ', count));
            }
            "tab" => out.push('\t'),
            "line-break" => out.push('\n'),
            _ if n.is_text() => out.push_str(n.text().unwrap_or("")),
            _ => {}
        }
        budget.spend(out.len() - from)?;
    }
    Ok(out)
}

pub(super) fn read(page: N, budget: &mut Budget) -> Result<Vec<Comment>> {
    let mut out: Vec<Comment> = vec![];
    // The thread that each named comment or reply is in.
    let mut threads = HashMap::new();
    let mut replies = 0;
    for n in page.children().filter(|n| n.tag() == "annotation") {
        let mut lines = vec![];
        for p in n.descendants().filter(|n| matches!(n.tag(), "p" | "h")) {
            // A paragraph is in a list too, but never in another paragraph.
            let mut around = p.ancestors().skip(1).take_while(|a| *a != n);
            if !around.any(|a| matches!(a.tag(), "p" | "h")) {
                lines.push(words(p, budget)?);
            }
        }
        let say = |key: &str| n.child(key).text().unwrap_or_default().trim().to_owned();
        let post = Message {
            author: say("creator"),
            created: say("date"),
            text: lines.join("\n"),
            ..Default::default()
        };
        let parent = if n.a("reply-to") == "previous" {
            out.len().checked_sub(1)
        } else {
            threads.get(n.a("parent-name")).copied()
        };
        let thread = parent.unwrap_or(out.len());
        if !n.a("name").is_empty() {
            threads.entry(n.a("name")).or_insert(thread);
        }
        if let Some(comment) = out.get_mut(thread) {
            comment.replies.push(post);
            replies += 1;
        } else {
            out.push(Comment {
                post,
                x: dim(n.a("x")),
                y: dim(n.a("y")),
                resolved: n.yes("resolved"),
                ..Default::default()
            });
        }
    }
    if !out.is_empty() {
        tracing::debug!(threads = out.len(), replies, "OpenDocument comments");
    }
    Ok(out)
}
