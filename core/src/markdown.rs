// SPDX-License-Identifier: MPL-2.0
//! Deterministic Markdown Slide Deck (`.md` / `.markdown`) parser and serializer.
//! Compatible with open-source `---` horizontal-rule slide separators (Marp, Reveal.js, Pandoc).

use crate::{
    Box2, Deck, DeckFormat, DeckSource,
    diagnostics::{Event as DiagnosticEvent, Format as DiagnosticFormat},
    edit::{
        DeckSession, ElementKind, Hyperlink, ListItem, MAX_DECK_TEXT_BYTES, MAX_EDIT_SLIDES,
        MAX_ELEMENTS_PER_SLIDE, MAX_PARAGRAPHS_PER_BOX, MAX_RUNS_PER_PARAGRAPH,
        MAX_SLIDE_NOTES_BYTES, Mark, Merged, Scheme, ShapeKind, SlideAspect, SlideLayoutKind,
        Starter, TableCell, TableRow, TextAlign, TextParagraph, TextRun,
    },
};
use anyhow::{Context, Result, ensure};
use std::{collections::HashSet, fmt::Write as _, sync::Arc};

const CODE_FONT: &str = "DejaVu Sans Mono";
const CODE_BG: [u8; 4] = [241, 245, 249, 255];

pub(crate) struct MarkdownSource {
    pub(crate) session: Box<DeckSession>,
    pub(crate) rendered: Deck,
}

#[derive(Debug, Clone)]
enum Block {
    H1(String),
    H2(String),
    H3(String),
    Paragraph(String),
    ListItem {
        ordered: Option<(u16, char)>,
        level: u8,
        text: String,
    },
    Code(Vec<String>),
    Table {
        alignments: Vec<Option<TextAlign>>,
        rows: Vec<Vec<String>>,
    },
}

fn is_rtl_char(c: char) -> bool {
    ('\u{0590}'..='\u{08ff}').contains(&c)
        || ('\u{fb1d}'..='\u{fdff}').contains(&c)
        || ('\u{fe70}'..='\u{fefc}').contains(&c)
}

fn is_ltr_char(c: char) -> bool {
    c.is_ascii_alphabetic() || ('\u{00c0}'..='\u{02af}').contains(&c)
}

fn text_is_rtl(s: &str) -> bool {
    s.chars().any(is_rtl_char)
}

fn blocks_have_rtl(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| match b {
        Block::H1(t) | Block::H2(t) | Block::H3(t) | Block::Paragraph(t) => text_is_rtl(t),
        Block::ListItem { text, .. } => text_is_rtl(text),
        Block::Code(_) => false,
        Block::Table { rows, .. } => rows.iter().flat_map(|r| r.iter()).any(|c| text_is_rtl(c)),
    })
}

fn blocks_have_ltr(blocks: &[Block]) -> bool {
    blocks.iter().any(|b| match b {
        Block::H1(t) | Block::H2(t) | Block::H3(t) | Block::Paragraph(t) => {
            t.chars().any(is_ltr_char)
        }
        Block::ListItem { text, .. } => text.chars().any(is_ltr_char),
        Block::Code(lines) => lines.iter().any(|l| l.chars().any(is_ltr_char)),
        Block::Table { rows, .. } => rows
            .iter()
            .flat_map(|r| r.iter())
            .any(|c| c.chars().any(is_ltr_char)),
    })
}

/// Heuristic check used by [`crate::open`] so Markdown Slide Decks auto-detect
/// cleanly without misclassifying arbitrary plain-text or XML payloads.
pub(crate) fn looks_like_markdown_deck(bytes: &[u8]) -> bool {
    if bytes.is_empty()
        || bytes.len() > crate::MAX_INPUT
        || bytes.len() > MAX_DECK_TEXT_BYTES
        || bytes.contains(&0)
    {
        return false;
    }
    let Ok(raw) = std::str::from_utf8(bytes) else {
        return false;
    };
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower_head: String = trimmed
        .chars()
        .take(32)
        .collect::<String>()
        .to_ascii_lowercase();
    if lower_head.starts_with("<?xml")
        || lower_head.starts_with("<!doctype")
        || lower_head.starts_with("<office:")
        || lower_head.starts_with("<html")
        || lower_head.starts_with("<svg")
    {
        return false;
    }
    if text.contains("<!-- slide")
        || text.to_ascii_lowercase().contains("<!-- notes:")
        || text.to_ascii_lowercase().contains("<!-- note:")
    {
        return true;
    }
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    if parse_frontmatter(&lines).is_some() {
        return true;
    }
    for line in &lines {
        let t = line.trim();
        if t.is_empty() {
            continue;
        }
        if t.starts_with("# ") || t.starts_with("## ") || t.starts_with("### ") {
            return true;
        }
        break;
    }
    split_slides(&lines).len() >= 2
}

struct Frontmatter {
    aspect: SlideAspect,
    default_rtl: Option<bool>,
    end_line: usize,
}

fn parse_frontmatter(lines: &[&str]) -> Option<Frontmatter> {
    if lines.first()?.trim() != "---" {
        return None;
    }
    let mut end_line = None;
    let mut has_kv = false;
    for (idx, line) in lines.iter().enumerate().skip(1) {
        let t = line.trim();
        if t == "---" || t == "..." {
            if has_kv {
                end_line = Some(idx + 1);
            }
            break;
        }
        if t.is_empty() || t.starts_with("# ") {
            return None;
        }
        if t.starts_with('#') || line.starts_with([' ', '\t']) {
            continue;
        }
        let (key, _) = t.split_once(':')?;
        let key = key.trim();
        if key.is_empty()
            || !key
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
        {
            return None;
        }
        has_kv = true;
    }
    let end_line = end_line?;
    let mut aspect = SlideAspect::Widescreen16x9;
    let mut default_rtl = None;
    for line in &lines[1..end_line - 1] {
        let Some((k, v)) = line.trim().split_once(':') else {
            continue;
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim().trim_matches(['"', '\'']).to_ascii_lowercase();
        match key.as_str() {
            "size" | "aspect" => {
                if val == "4:3" {
                    aspect = SlideAspect::Standard4x3;
                } else if val == "16:9" {
                    aspect = SlideAspect::Widescreen16x9;
                } else if let Some((ws, hs)) = val.split_once('x')
                    && let (Ok(width), Ok(height)) =
                        (ws.trim().parse::<f32>(), hs.trim().parse::<f32>())
                    && (96.0..=5376.0).contains(&width)
                    && (96.0..=5376.0).contains(&height)
                {
                    aspect = SlideAspect::Custom { width, height };
                }
            }
            "dir" | "direction" => match val.as_str() {
                "rtl" => default_rtl = Some(true),
                "ltr" => default_rtl = Some(false),
                _ => {}
            },
            "rtl" => match val.as_str() {
                "true" | "yes" | "1" => default_rtl = Some(true),
                "false" | "no" | "0" => default_rtl = Some(false),
                _ => {}
            },
            _ => {}
        }
    }
    Some(Frontmatter {
        aspect,
        default_rtl,
        end_line,
    })
}

fn fence_marker(trimmed: &str) -> Option<(char, usize)> {
    let first = trimmed.chars().next()?;
    if !matches!(first, '`' | '~') {
        return None;
    }
    let count = trimmed.chars().take_while(|&c| c == first).count();
    (count >= 3).then_some((first, count))
}

fn split_slides<'a>(lines: &[&'a str]) -> Vec<Vec<&'a str>> {
    let mut slides: Vec<Vec<&'a str>> = Vec::new();
    let mut current: Vec<&'a str> = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut in_comment = false;

    for &line in lines {
        let trimmed = line.trim();
        if in_comment {
            current.push(line);
            if trimmed.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if let Some((fc, flen)) = fence {
            current.push(line);
            let close_count = trimmed.chars().take_while(|&c| c == fc).count();
            if close_count >= flen && trimmed[close_count..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if let Some(open_fence) = fence_marker(trimmed) {
            fence = Some(open_fence);
            current.push(line);
            continue;
        }
        if trimmed.contains("<!--") && !trimmed.contains("-->") {
            in_comment = true;
            current.push(line);
            continue;
        }
        if trimmed == "---" {
            slides.push(std::mem::take(&mut current));
            continue;
        }
        current.push(line);
    }
    slides.push(current);

    while slides
        .first()
        .is_some_and(|s| s.iter().all(|l| l.trim().is_empty()))
    {
        slides.remove(0);
    }
    while slides
        .last()
        .is_some_and(|s| s.iter().all(|l| l.trim().is_empty()))
    {
        slides.pop();
    }
    slides
}

fn extract_html_comments(raw: &str, notes_out: &mut Vec<String>, hidden: &mut bool) -> String {
    let mut cleaned = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("<!--") {
        cleaned.push_str(&rest[..start]);
        let after_open = &rest[start + 4..];
        let Some(end) = after_open.find("-->") else {
            cleaned.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let comment = after_open[..end].trim();
        let lower = comment.to_ascii_lowercase();
        if let Some(idx) = lower
            .strip_prefix("notes:")
            .map(|_| 6)
            .or_else(|| lower.strip_prefix("note:").map(|_| 5))
        {
            let body = comment[idx..].trim();
            if !body.is_empty() {
                notes_out.push(body.to_owned());
            }
        } else if lower == "hidden" {
            *hidden = true;
        }
        rest = &after_open[end + 3..];
    }
    cleaned.push_str(rest);
    cleaned
}

fn count_indent_spaces(line: &str) -> usize {
    let mut spaces = 0usize;
    for b in line.bytes() {
        match b {
            b' ' => spaces += 1,
            b'\t' => spaces += 2,
            _ => break,
        }
    }
    spaces
}

struct ListLine<'a> {
    ordered: Option<(u16, char)>,
    level: u8,
    text: &'a str,
}

fn parse_list_line(line: &str) -> Option<ListLine<'_>> {
    let indent = count_indent_spaces(line);
    let level = ((indent / 2) as u8).min(8);
    let trimmed = line.trim_start_matches([' ', '\t']);
    for prefix in ["- ", "* ", "+ "] {
        if let Some(rest) = trimmed.strip_prefix(prefix) {
            return Some(ListLine {
                ordered: None,
                level,
                text: rest,
            });
        }
    }
    let digits_len = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
    if (1..=5).contains(&digits_len) {
        let after = &trimmed[digits_len..];
        for delim in ['.', ')'] {
            if let Some(rest) = after.strip_prefix(delim).and_then(|s| s.strip_prefix(' ')) {
                let num = trimmed[..digits_len].parse::<u16>().unwrap_or(1).max(1);
                return Some(ListLine {
                    ordered: Some((num, delim)),
                    level,
                    text: rest,
                });
            }
        }
    }
    None
}

fn is_pipe_row(line: &str) -> bool {
    let t = line.trim();
    t.contains('|') && !t.starts_with('>')
}

fn split_pipe_cells(line: &str) -> Vec<String> {
    let mut t = line.trim();
    if let Some(stripped) = t.strip_prefix('|') {
        t = stripped;
    }
    if t.ends_with('|') && !t.ends_with("\\|") {
        t = &t[..t.len() - 1];
    }
    let mut cells = Vec::new();
    let mut cur = String::new();
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && chars.peek() == Some(&'|') {
            cur.push('|');
            chars.next();
        } else if c == '|' {
            cells.push(cur.trim().to_owned());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    cells.push(cur.trim().to_owned());
    cells
}

fn parse_gfm_delimiter_row(line: &str) -> Option<Vec<Option<TextAlign>>> {
    if !is_pipe_row(line) {
        return None;
    }
    let cells = split_pipe_cells(line);
    if cells.is_empty() || cells.len() > 64 {
        return None;
    }
    let mut out = Vec::with_capacity(cells.len());
    for cell in cells {
        let c = cell.trim();
        if c.is_empty() {
            return None;
        }
        let left = c.starts_with(':');
        let right = c.ends_with(':');
        let core = c.trim_start_matches(':').trim_end_matches(':');
        if core.len() < 3 || !core.bytes().all(|b| b == b'-') {
            return None;
        }
        let align = match (left, right) {
            (true, true) => Some(TextAlign::Center),
            (false, true) => Some(TextAlign::Right),
            (true, false) => Some(TextAlign::Left),
            (false, false) => None,
        };
        out.push(align);
    }
    Some(out)
}

#[derive(Clone, Default)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
    hyperlink: Option<Hyperlink>,
}

fn push_styled_run(
    runs: &mut Vec<TextRun>,
    text: String,
    font_size: f32,
    style: &InlineStyle,
) -> Result<()> {
    if text.is_empty() {
        return Ok(());
    }
    let mut run = TextRun::plain(text, font_size);
    run.bold = style.bold;
    run.italic = style.italic;
    run.strike = style.strike;
    run.hyperlink = style.hyperlink.clone();
    if style.code {
        run.font.latin = Some(Arc::from(CODE_FONT));
        run.highlight = Some(CODE_BG);
    }
    if let Some(last) = runs.last_mut()
        && last.bold == run.bold
        && last.italic == run.italic
        && last.strike == run.strike
        && last.hyperlink == run.hyperlink
        && last.font == run.font
        && last.highlight == run.highlight
    {
        last.text.push_str(&run.text);
        return Ok(());
    }
    ensure!(runs.len() < MAX_RUNS_PER_PARAGRAPH, "run limit");
    runs.push(run);
    Ok(())
}

const MAX_INLINE_DEPTH: usize = 16;

fn parse_inline_into(
    s: &str,
    font_size: f32,
    style: &InlineStyle,
    depth: usize,
    runs: &mut Vec<TextRun>,
) -> Result<()> {
    if depth >= MAX_INLINE_DEPTH {
        push_styled_run(runs, s.to_owned(), font_size, style)?;
        return Ok(());
    }
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut plain = String::new();

    while i < s.len() {
        let ch = s[i..].chars().next().unwrap();
        // Backslash escape
        if ch == '\\'
            && let Some(next) = s[i + 1..].chars().next()
            && matches!(
                next,
                '\\' | '`'
                    | '*'
                    | '_'
                    | '['
                    | ']'
                    | '('
                    | ')'
                    | '#'
                    | '+'
                    | '-'
                    | '.'
                    | '!'
                    | '|'
                    | '~'
                    | '>'
            )
        {
            plain.push(next);
            i += 1 + next.len_utf8();
            continue;
        }

        // Backtick code span
        if ch == '`' {
            let ticks = bytes[i..].iter().take_while(|&&b| b == b'`').count();
            if ticks <= 32 {
                let after = i + ticks;
                let needle = "`".repeat(ticks);
                if let Some(rel_end) = s[after..].find(&needle) {
                    let code_end = after + rel_end;
                    let extra_after = bytes[code_end + ticks..]
                        .iter()
                        .take_while(|&&b| b == b'`')
                        .count();
                    if extra_after == 0 {
                        push_styled_run(runs, std::mem::take(&mut plain), font_size, style)?;
                        let mut inner = s[after..code_end].to_owned();
                        if inner.len() >= 2 && inner.starts_with(' ') && inner.ends_with(' ') {
                            inner = inner[1..inner.len() - 1].to_owned();
                        }
                        let mut code_style = style.clone();
                        code_style.code = true;
                        push_styled_run(runs, inner, font_size, &code_style)?;
                        i = code_end + ticks;
                        continue;
                    }
                }
            }
        }

        // Markdown link [label](url)
        if ch == '['
            && style.hyperlink.is_none()
            && let Some((label, url, consumed)) = match_markdown_link(&s[i..])
        {
            push_styled_run(runs, std::mem::take(&mut plain), font_size, style)?;
            let mut link_style = style.clone();
            link_style.hyperlink = parse_markdown_link(url);
            parse_inline_into(label, font_size, &link_style, depth + 1, runs)?;
            i += consumed;
            continue;
        }

        // Bold + Italic ***...***
        if s[i..].starts_with("***")
            && let Some(rel_end) = s[i + 3..].find("***")
            && rel_end > 0
        {
            push_styled_run(runs, std::mem::take(&mut plain), font_size, style)?;
            let mut next_style = style.clone();
            next_style.bold = true;
            next_style.italic = true;
            parse_inline_into(
                &s[i + 3..i + 3 + rel_end],
                font_size,
                &next_style,
                depth + 1,
                runs,
            )?;
            i += 6 + rel_end;
            continue;
        }

        // Bold **...** or __...__
        let bold_marker = if s[i..].starts_with("**") {
            Some("**")
        } else if s[i..].starts_with("__") {
            Some("__")
        } else {
            None
        };
        if let Some(marker) = bold_marker
            && let Some(rel_end) = s[i + 2..].find(marker)
            && rel_end > 0
        {
            let intraword_underscore = marker == "__"
                && i > 0
                && s[..i]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric);
            if !intraword_underscore {
                push_styled_run(runs, std::mem::take(&mut plain), font_size, style)?;
                let mut next_style = style.clone();
                next_style.bold = true;
                parse_inline_into(
                    &s[i + 2..i + 2 + rel_end],
                    font_size,
                    &next_style,
                    depth + 1,
                    runs,
                )?;
                i += 4 + rel_end;
                continue;
            }
        }

        // Strikethrough ~~...~~
        if s[i..].starts_with("~~")
            && let Some(rel_end) = s[i + 2..].find("~~")
            && rel_end > 0
        {
            push_styled_run(runs, std::mem::take(&mut plain), font_size, style)?;
            let mut next_style = style.clone();
            next_style.strike = true;
            parse_inline_into(
                &s[i + 2..i + 2 + rel_end],
                font_size,
                &next_style,
                depth + 1,
                runs,
            )?;
            i += 4 + rel_end;
            continue;
        }

        // Italic *...* or _..._
        if matches!(ch, '*' | '_')
            && !s[i + 1..].starts_with(ch)
            && !s[i + 1..].starts_with(char::is_whitespace)
            && let Some(rel_end) = find_single_delimiter(&s[i + 1..], ch)
            && rel_end > 0
        {
            let before_alnum = i > 0
                && s[..i]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric);
            let after_idx = i + 2 + rel_end;
            let after_alnum = after_idx < s.len()
                && s[after_idx..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric);
            if !(ch == '_' && (before_alnum || after_alnum)) {
                push_styled_run(runs, std::mem::take(&mut plain), font_size, style)?;
                let mut next_style = style.clone();
                next_style.italic = true;
                parse_inline_into(
                    &s[i + 1..i + 1 + rel_end],
                    font_size,
                    &next_style,
                    depth + 1,
                    runs,
                )?;
                i = after_idx;
                continue;
            }
        }

        plain.push(ch);
        i += ch.len_utf8();
    }

    push_styled_run(runs, plain, font_size, style)?;
    Ok(())
}

fn find_single_delimiter(s: &str, delim: char) -> Option<usize> {
    let mut i = 0usize;
    let max_scan = s.len().min(8192);
    while i < max_scan {
        let ch = s[i..].chars().next()?;
        if ch == '\\' {
            i += 1 + s[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if ch == delim {
            let next_same = s[i + 1..].starts_with(delim);
            let prev_ws = i > 0 && s[..i].chars().next_back().is_some_and(char::is_whitespace);
            if !next_same && !prev_ws {
                return Some(i);
            }
        }
        i += ch.len_utf8();
    }
    None
}

fn match_markdown_link(s: &str) -> Option<(&str, &str, usize)> {
    let bytes = s.as_bytes();
    if bytes.first().copied() != Some(b'[') {
        return None;
    }
    let max_scan = s.len().min(4096);
    let mut depth = 0usize;
    let mut i = 0usize;
    let mut close_bracket = None;
    while i < max_scan {
        let ch = s[i..].chars().next()?;
        if ch == '\\' {
            i += 1 + s[i + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if ch == '[' {
            depth += 1;
            if depth > 8 {
                return None;
            }
        } else if ch == ']' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                close_bracket = Some(i);
                break;
            }
        }
        i += ch.len_utf8();
    }
    let close_bracket = close_bracket?;
    if s.as_bytes().get(close_bracket + 1).copied() != Some(b'(') {
        return None;
    }
    let url_start = close_bracket + 2;
    let mut paren_depth = 1usize;
    let mut j = url_start;
    let url_max = s.len().min(url_start.saturating_add(4096));
    while j < url_max {
        let ch = s[j..].chars().next()?;
        if ch == '\\' {
            j += 1 + s[j + 1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if ch == '(' {
            paren_depth += 1;
            if paren_depth > 8 {
                return None;
            }
        } else if ch == ')' {
            paren_depth -= 1;
            if paren_depth == 0 {
                let label = &s[1..close_bracket];
                let url = s[url_start..j].trim();
                return Some((label, url, j + 1));
            }
        }
        j += ch.len_utf8();
    }
    None
}

fn parse_markdown_link(url: &str) -> Option<Hyperlink> {
    let url = url.split_whitespace().next().unwrap_or(url);
    if let Some(rest) = url.strip_prefix("#slide-")
        && let Ok(num) = rest.parse::<u64>()
        && num >= 1
    {
        return Some(Hyperlink::Slide(num - 1));
    }
    Hyperlink::external(url).ok()
}

fn build_paragraph(
    text: &str,
    font_size: f32,
    base_bold: bool,
    fallback_rtl: bool,
) -> Result<TextParagraph> {
    let rtl = if text_is_rtl(text) {
        true
    } else if text.chars().any(is_ltr_char) {
        false
    } else {
        fallback_rtl
    };
    let mut runs = Vec::new();
    let style = InlineStyle {
        bold: base_bold,
        ..Default::default()
    };
    parse_inline_into(text, font_size, &style, 0, &mut runs)?;
    if runs.is_empty() {
        let mut empty = TextRun::plain("", font_size);
        empty.bold = base_bold;
        runs.push(empty);
    }
    let mut para = TextParagraph::plain("", font_size, rtl);
    para.runs = runs;
    Ok(para)
}

fn parse_slide_blocks(raw_lines: &[&str]) -> (Vec<Block>, String, bool) {
    let joined = raw_lines.join("\n");
    let mut comment_notes = Vec::new();
    let mut hidden = false;
    let cleaned = extract_html_comments(&joined, &mut comment_notes, &mut hidden);
    let lines: Vec<&str> = cleaned.split('\n').collect();

    let mut blocks = Vec::new();
    let mut quote_notes = Vec::new();
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block
        if let Some((fc, flen)) = fence_marker(trimmed) {
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() {
                let cl = lines[i];
                let ct = cl.trim();
                let close_count = ct.chars().take_while(|&c| c == fc).count();
                if close_count >= flen && ct[close_count..].trim().is_empty() {
                    i += 1;
                    break;
                }
                code_lines.push(cl.to_owned());
                i += 1;
            }
            blocks.push(Block::Code(code_lines));
            continue;
        }

        // Speaker notes blockquote (>Speaker notes or > Speaker notes)
        let start_trimmed = line.trim_start_matches([' ', '\t']);
        if let Some(after_gt) = start_trimmed.strip_prefix('>') {
            let note_line = after_gt.strip_prefix(' ').unwrap_or(after_gt);
            quote_notes.push(note_line.to_owned());
            i += 1;
            continue;
        }

        // ATX Headings
        let hashes = start_trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes)
            && let Some(rest) = start_trimmed[hashes..].strip_prefix(' ')
        {
            let heading = rest.trim().trim_end_matches('#').trim().to_owned();
            match hashes {
                1 => blocks.push(Block::H1(heading)),
                2 => blocks.push(Block::H2(heading)),
                _ => blocks.push(Block::H3(heading)),
            }
            i += 1;
            continue;
        }

        // GFM pipe table
        if is_pipe_row(line)
            && i + 1 < lines.len()
            && let Some(alignments) = parse_gfm_delimiter_row(lines[i + 1])
        {
            let header = split_pipe_cells(line);
            if header.len() == alignments.len() {
                let cols = alignments.len();
                let mut rows = vec![header];
                i += 2;
                while i < lines.len() && is_pipe_row(lines[i]) && rows.len() < 256 {
                    let mut cells = split_pipe_cells(lines[i]);
                    cells.truncate(cols);
                    while cells.len() < cols {
                        cells.push(String::new());
                    }
                    rows.push(cells);
                    i += 1;
                }
                blocks.push(Block::Table { alignments, rows });
                continue;
            }
        }

        // Bullet or numbered list item
        if let Some(item) = parse_list_line(line) {
            blocks.push(Block::ListItem {
                ordered: item.ordered,
                level: item.level,
                text: item.text.trim_end().to_owned(),
            });
            i += 1;
            continue;
        }

        // Plain paragraph (collect contiguous plain lines)
        let mut para = trimmed.to_owned();
        i += 1;
        while i < lines.len() {
            let next = lines[i];
            let nt = next.trim();
            let ns = next.trim_start_matches([' ', '\t']);
            if nt.is_empty()
                || fence_marker(nt).is_some()
                || ns.starts_with('>')
                || ns.starts_with('#')
                || parse_list_line(next).is_some()
                || (is_pipe_row(next)
                    && i + 1 < lines.len()
                    && parse_gfm_delimiter_row(lines[i + 1]).is_some())
            {
                break;
            }
            para.push(' ');
            para.push_str(nt);
            i += 1;
        }
        blocks.push(Block::Paragraph(para));
    }

    let mut all_notes = Vec::new();
    if !comment_notes.is_empty() {
        all_notes.push(comment_notes.join("\n"));
    }
    if !quote_notes.is_empty() {
        all_notes.push(quote_notes.join("\n"));
    }
    (blocks, all_notes.join("\n"), hidden)
}

enum BodyChunk {
    Text(Vec<TextParagraph>),
    Table {
        rtl: bool,
        col_widths: Vec<f32>,
        rows: Vec<TableRow>,
    },
}

/// Parse a UTF-8 Markdown Slide Deck into an inspectable and editable [`Deck`].
pub fn open_markdown_deck(bytes: &[u8]) -> Result<Deck> {
    ensure!(
        bytes.len() <= crate::MAX_INPUT && bytes.len() <= MAX_DECK_TEXT_BYTES,
        "markdown deck exceeds size limit"
    );
    ensure!(!bytes.contains(&0), "binary NUL byte in markdown deck");
    let raw = std::str::from_utf8(bytes).context("markdown deck is not valid UTF-8")?;
    let text = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    ensure!(!text.trim().is_empty(), "empty presentation");

    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let all_lines: Vec<&str> = normalized.split('\n').collect();
    let (aspect, default_rtl, content_start) = match parse_frontmatter(&all_lines) {
        Some(fm) => (fm.aspect, fm.default_rtl, fm.end_line),
        None => (SlideAspect::Widescreen16x9, None, 0),
    };
    let raw_slides = split_slides(&all_lines[content_start..]);
    ensure!(!raw_slides.is_empty(), "empty presentation");
    ensure!(raw_slides.len() <= MAX_EDIT_SLIDES, "slide limit");

    let mut session = DeckSession::new_blank(aspect)?;
    let w = session.width();
    let h = session.height();
    let pad_x = (w * 0.06).round();
    let content_w = (w - 2.0 * pad_x).max(64.0);

    let mut has_internal_slide_links = false;

    for (slide_idx, slide_lines) in raw_slides.iter().enumerate() {
        if slide_idx > 0 {
            session.add_slide(None, SlideLayoutKind::Blank, false)?;
        }
        let (blocks, notes, hidden) = parse_slide_blocks(slide_lines);
        ensure!(
            notes.len() <= MAX_SLIDE_NOTES_BYTES,
            "speaker notes size limit"
        );
        if !notes.is_empty() {
            session.set_slide_notes(slide_idx, notes)?;
        }
        if hidden {
            session.set_slide_hidden(slide_idx, true)?;
        }

        let slide_rtl = if blocks_have_rtl(&blocks) {
            true
        } else if blocks_have_ltr(&blocks) {
            false
        } else {
            default_rtl.unwrap_or(false)
        };
        session.set_slide_layout_rtl(slide_idx, Some(slide_rtl));

        let mut cursor = 0usize;
        let title_text = match blocks.first() {
            Some(Block::H1(t)) => {
                cursor = 1;
                Some(t.as_str())
            }
            _ => None,
        };
        let subtitle_text = match blocks.get(cursor) {
            Some(Block::H2(t)) if title_text.is_some() => {
                cursor += 1;
                Some(t.as_str())
            }
            _ => None,
        };
        let body_blocks = &blocks[cursor..];

        if let Some(title) = title_text
            && body_blocks.is_empty()
        {
            if let Some(sub) = subtitle_text {
                session.set_slide_title_layout(slide_idx, true);
                let p_title = build_paragraph(title, 40.0, true, slide_rtl)?;
                let title_id = session.add_element(
                    slide_idx,
                    Box2::new(pad_x, h * 0.28, content_w, h * 0.20),
                    ElementKind::Shape {
                        shape: ShapeKind::TextBox,
                        fill: None,
                        stroke: None,
                        paragraphs: vec![p_title],
                    },
                )?;
                session.mark_element_starter(slide_idx, title_id, true, Starter::CenteredTitle);

                let p_sub = build_paragraph(sub, 22.0, false, slide_rtl)?;
                let sub_id = session.add_element(
                    slide_idx,
                    Box2::new(pad_x, h * 0.52, content_w, h * 0.14),
                    ElementKind::Shape {
                        shape: ShapeKind::TextBox,
                        fill: None,
                        stroke: None,
                        paragraphs: vec![p_sub],
                    },
                )?;
                session.mark_element_starter(slide_idx, sub_id, false, Starter::Subtitle);
            } else {
                let p_title = build_paragraph(title, 36.0, true, slide_rtl)?;
                let title_id = session.add_element(
                    slide_idx,
                    Box2::new(pad_x, h * 0.36, content_w, h * 0.20),
                    ElementKind::Shape {
                        shape: ShapeKind::TextBox,
                        fill: None,
                        stroke: None,
                        paragraphs: vec![p_title],
                    },
                )?;
                session.mark_element_starter(slide_idx, title_id, true, Starter::Title);
            }
            continue;
        }

        let mut top_y = h * 0.08;
        if let Some(title) = title_text {
            let p_title = build_paragraph(title, 32.0, true, slide_rtl)?;
            let title_id = session.add_element(
                slide_idx,
                Box2::new(pad_x, top_y, content_w, h * 0.14),
                ElementKind::Shape {
                    shape: ShapeKind::TextBox,
                    fill: None,
                    stroke: None,
                    paragraphs: vec![p_title],
                },
            )?;
            session.mark_element_starter(slide_idx, title_id, true, Starter::Title);
            top_y = h * 0.25;
        }
        if let Some(sub) = subtitle_text {
            let p_sub = build_paragraph(sub, 22.0, false, slide_rtl)?;
            let sub_id = session.add_element(
                slide_idx,
                Box2::new(pad_x, top_y, content_w, h * 0.10),
                ElementKind::Shape {
                    shape: ShapeKind::TextBox,
                    fill: None,
                    stroke: None,
                    paragraphs: vec![p_sub],
                },
            )?;
            session.mark_element_starter(slide_idx, sub_id, false, Starter::Subtitle);
            top_y += h * 0.12;
        }

        // Convert remaining body blocks into text boxes and GFM tables
        let mut chunks: Vec<BodyChunk> = Vec::new();
        let mut current_paras: Vec<TextParagraph> = Vec::new();
        let mut expected_number: [Option<u16>; 9] = [None; 9];

        for block in body_blocks {
            match block {
                Block::H1(t) => {
                    expected_number = [None; 9];
                    ensure!(
                        current_paras.len() < MAX_PARAGRAPHS_PER_BOX,
                        "paragraph limit"
                    );
                    current_paras.push(build_paragraph(t, 28.0, true, slide_rtl)?);
                }
                Block::H2(t) => {
                    expected_number = [None; 9];
                    ensure!(
                        current_paras.len() < MAX_PARAGRAPHS_PER_BOX,
                        "paragraph limit"
                    );
                    current_paras.push(build_paragraph(t, 24.0, true, slide_rtl)?);
                }
                Block::H3(t) => {
                    expected_number = [None; 9];
                    ensure!(
                        current_paras.len() < MAX_PARAGRAPHS_PER_BOX,
                        "paragraph limit"
                    );
                    current_paras.push(build_paragraph(t, 20.0, true, slide_rtl)?);
                }
                Block::Paragraph(t) => {
                    expected_number = [None; 9];
                    ensure!(
                        current_paras.len() < MAX_PARAGRAPHS_PER_BOX,
                        "paragraph limit"
                    );
                    current_paras.push(build_paragraph(t, 20.0, false, slide_rtl)?);
                }
                Block::ListItem {
                    ordered,
                    level,
                    text,
                } => {
                    ensure!(
                        current_paras.len() < MAX_PARAGRAPHS_PER_BOX,
                        "paragraph limit"
                    );
                    let size = if *level == 0 { 20.0 } else { 18.0 };
                    let mut p = build_paragraph(text, size, false, slide_rtl)?;
                    p.list.set_level(*level);
                    let lvl_idx = usize::from(*level);
                    for higher in &mut expected_number[lvl_idx + 1..] {
                        *higher = None;
                    }
                    match *ordered {
                        None => {
                            expected_number[lvl_idx] = None;
                            p.list = ListItem::bullet(size);
                            p.list.set_level(*level);
                        }
                        Some((num, delim)) => {
                            let scheme_name = if delim == ')' {
                                "arabicParenR"
                            } else {
                                "arabicPeriod"
                            };
                            let scheme =
                                Scheme::find(scheme_name).context("missing list scheme")?;
                            let start = match expected_number[lvl_idx] {
                                Some(exp) if exp == num => None,
                                _ => Some(num),
                            };
                            expected_number[lvl_idx] = Some(num.saturating_add(1));
                            p.list.set(Mark::Number(scheme, start), size);
                        }
                    }
                    current_paras.push(p);
                }
                Block::Code(lines) => {
                    expected_number = [None; 9];
                    for cl in lines {
                        ensure!(
                            current_paras.len() < MAX_PARAGRAPHS_PER_BOX,
                            "paragraph limit"
                        );
                        let mut para = TextParagraph::plain("", 16.0, false);
                        let mut run = TextRun::plain(cl.clone(), 16.0);
                        run.font.latin = Some(Arc::from(CODE_FONT));
                        run.highlight = Some(CODE_BG);
                        para.runs = vec![run];
                        current_paras.push(para);
                    }
                }
                Block::Table { alignments, rows } => {
                    expected_number = [None; 9];
                    if !current_paras.is_empty() {
                        chunks.push(BodyChunk::Text(std::mem::take(&mut current_paras)));
                    }
                    let cols = alignments.len();
                    let table_rtl = rows
                        .iter()
                        .flat_map(|r| r.iter())
                        .any(|cell| text_is_rtl(cell))
                        || (slide_rtl
                            && !rows
                                .iter()
                                .flat_map(|r| r.iter())
                                .any(|cell| cell.chars().any(is_ltr_char)));
                    let col_w = (content_w / cols as f32).max(24.0);
                    let col_widths = vec![col_w; cols];
                    let row_h = 40.0;
                    let mut table_rows = Vec::with_capacity(rows.len());
                    for row_cells in rows {
                        let mut built_cells = Vec::with_capacity(cols);
                        for (col_idx, cell_text) in row_cells.iter().enumerate() {
                            let mut para = build_paragraph(cell_text, 16.0, false, table_rtl)?;
                            if let Some(explicit_align) = alignments[col_idx] {
                                para.align = explicit_align;
                            }
                            let mut cell = TableCell::text("", para.rtl);
                            cell.paragraphs = vec![para];
                            built_cells.push(cell);
                        }
                        table_rows.push(TableRow {
                            origin: Default::default(),
                            height: row_h,
                            cells: built_cells,
                        });
                    }
                    chunks.push(BodyChunk::Table {
                        rtl: table_rtl,
                        col_widths,
                        rows: table_rows,
                    });
                }
            }
        }
        if !current_paras.is_empty() {
            chunks.push(BodyChunk::Text(current_paras));
        }

        ensure!(
            chunks.len() + 2 <= MAX_ELEMENTS_PER_SLIDE,
            "slide element limit exceeded"
        );
        if !chunks.is_empty() {
            let avail_h = (h * 0.90 - top_y).max(80.0);
            let gap = 14.0;
            let total_gaps = gap * (chunks.len().saturating_sub(1) as f32);
            let slot_h = ((avail_h - total_gaps) / chunks.len() as f32).max(40.0);
            let mut cur_y = top_y;
            let mut marked_body = false;

            for chunk in chunks {
                match chunk {
                    BodyChunk::Text(paragraphs) => {
                        let el_id = session.add_element(
                            slide_idx,
                            Box2::new(pad_x, cur_y, content_w, slot_h),
                            ElementKind::Shape {
                                shape: ShapeKind::TextBox,
                                fill: None,
                                stroke: None,
                                paragraphs,
                            },
                        )?;
                        if !marked_body {
                            session.mark_element_starter(slide_idx, el_id, false, Starter::Body(1));
                            marked_body = true;
                        }
                        cur_y += slot_h + gap;
                    }
                    BodyChunk::Table {
                        rtl,
                        col_widths,
                        mut rows,
                    } => {
                        let natural_h: f32 = rows.iter().map(|r| r.height).sum();
                        let actual_h = natural_h.min(slot_h.max(rows.len() as f32 * 24.0));
                        if natural_h > 0.0 && (actual_h - natural_h).abs() > 0.5 {
                            let scale = actual_h / natural_h;
                            for r in &mut rows {
                                r.height = (r.height * scale).max(16.0);
                            }
                        }
                        let table_h: f32 = rows.iter().map(|r| r.height).sum();
                        let table_w: f32 = col_widths.iter().sum();
                        session.add_element(
                            slide_idx,
                            Box2::new(pad_x, cur_y, table_w, table_h),
                            ElementKind::Table {
                                style: Default::default(),
                                rtl,
                                col_widths,
                                rows,
                            },
                        )?;
                        cur_y += table_h + gap;
                    }
                }
            }
        }

        // Record any internal #slide-N hyperlinks to remap from 0-based index to target slide ID
        if !has_internal_slide_links {
            has_internal_slide_links = session.slides()[slide_idx].elements.iter().any(|el| {
                matches!(&el.kind, ElementKind::Shape { paragraphs, .. }
                    if paragraphs.iter().flat_map(|p| &p.runs).any(|r| matches!(r.hyperlink, Some(Hyperlink::Slide(_)))))
            });
        }
    }

    if has_internal_slide_links {
        let slide_ids: Vec<u64> = session.slides().iter().map(|s| s.id).collect();
        session.remap_internal_markdown_links(&slide_ids);
    }

    session.set_source_format(Some(DeckFormat::Markdown));
    session.clear_history_and_mark_clean();

    let rendered = crate::from_parts(crate::keep::assemble(&session)?)?;
    let external = rendered.external.clone();
    let hidden: Vec<bool> = (0..rendered.len()).map(|i| rendered.is_hidden(i)).collect();
    let any_truncated = rendered.any_truncated();
    let deck = Deck::from_source(
        external,
        hidden,
        any_truncated,
        HashSet::new(),
        DeckSource::Markdown(MarkdownSource {
            session: Box::new(session),
            rendered,
        }),
        Some(DeckFormat::Markdown),
    );
    DiagnosticEvent::OpenFormat {
        format: DiagnosticFormat::Markdown,
        slides: deck.len(),
    }
    .record();
    Ok(deck)
}

fn is_code_run(run: &TextRun) -> bool {
    run.font
        .latin
        .as_deref()
        .is_some_and(|name| name.to_ascii_lowercase().contains("mono"))
}

fn escape_markdown_text(text: &str, in_table: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\\' | '*' | '_' | '`' | '[' | ']' | '~' => {
                out.push('\\');
                out.push(c);
            }
            '|' if in_table => out.push_str("\\|"),
            '\n' | '\u{b}' if in_table => out.push(' '),
            '\u{b}' => out.push('\n'),
            _ => out.push(c),
        }
    }
    out
}

fn format_code_span(text: &str, in_table: bool) -> String {
    let clean = if in_table {
        text.replace('|', "\\|").replace(['\n', '\u{b}'], " ")
    } else {
        text.replace(['\n', '\u{b}'], " ")
    };
    let mut max_ticks = 0usize;
    let mut cur = 0usize;
    for b in clean.bytes() {
        if b == b'`' {
            cur += 1;
            max_ticks = max_ticks.max(cur);
        } else {
            cur = 0;
        }
    }
    let fence = "`".repeat(max_ticks + 1);
    if clean.starts_with('`') || clean.ends_with('`') {
        format!("{fence} {clean} {fence}")
    } else {
        format!("{fence}{clean}{fence}")
    }
}

fn serialize_runs(
    runs: &[TextRun],
    session: &DeckSession,
    slide_idx: usize,
    strip_bold: bool,
    in_table: bool,
) -> String {
    let mut out = String::new();
    for run in runs {
        if run.text.is_empty() {
            continue;
        }
        let mut piece = if is_code_run(run) {
            format_code_span(&run.text, in_table)
        } else {
            let escaped = escape_markdown_text(&run.text, in_table);
            let bold = run.bold && !strip_bold;
            match (bold, run.italic) {
                (true, true) => format!("***{escaped}***"),
                (true, false) => format!("**{escaped}**"),
                (false, true) => format!("*{escaped}*"),
                (false, false) => escaped,
            }
        };
        if run.strike && !is_code_run(run) {
            piece = format!("~~{piece}~~");
        }
        if let Some(link) = &run.hyperlink {
            let target = match link {
                Hyperlink::External(url) => Some(url.to_string()),
                other => other
                    .destination(session, slide_idx)
                    .map(|idx| format!("#slide-{}", idx + 1)),
            };
            if let Some(url) = target {
                piece = format!("[{piece}]({url})");
            }
        }
        out.push_str(&piece);
    }
    out
}

fn serialize_table(
    rtl: bool,
    rows: &[TableRow],
    session: &DeckSession,
    slide_idx: usize,
) -> Option<String> {
    let first = rows.first()?;
    let cols = first.cells.len();
    if cols == 0 {
        return None;
    }
    let mut out = String::new();
    let format_row = |row: &TableRow, buf: &mut String| {
        buf.push('|');
        for cell in &row.cells {
            buf.push(' ');
            if cell.merged == Merged::No {
                let text = cell
                    .paragraphs
                    .iter()
                    .map(|p| serialize_runs(&p.runs, session, slide_idx, false, true))
                    .collect::<Vec<_>>()
                    .join(" ");
                buf.push_str(text.trim());
            }
            buf.push_str(" |");
        }
    };

    format_row(first, &mut out);
    out.push('\n');
    out.push('|');
    for col in 0..cols {
        let sample_row = rows.get(1).unwrap_or(first);
        let para = sample_row.cells.get(col).and_then(|c| c.paragraphs.first());
        let marker = match para {
            Some(p) => match p.align {
                TextAlign::Center => ":---:",
                TextAlign::Right if !p.rtl => "---:",
                TextAlign::Left if p.rtl || rtl => ":---",
                _ => "---",
            },
            None => "---",
        };
        let _ = write!(out, " {marker} |");
    }

    for row in rows.iter().skip(1) {
        out.push('\n');
        format_row(row, &mut out);
    }
    Some(out)
}

/// Serialize a [`DeckSession`] into a deterministic UTF-8 Markdown Slide Deck.
pub fn write_markdown_deck(session: &DeckSession) -> Result<Vec<u8>> {
    ensure!(!session.slides().is_empty(), "cannot export empty deck");

    let mut out = String::new();
    let (w, h) = (session.width(), session.height());
    if (w - 720.0).abs() < 0.5 && (h - 540.0).abs() < 0.5 {
        out.push_str("---\nsize: 4:3\n---\n\n");
    } else if (w - 960.0).abs() >= 0.5 || (h - 540.0).abs() >= 0.5 {
        let _ = writeln!(
            out,
            "---\nsize: {}x{}\n---\n",
            w.round() as u32,
            h.round() as u32
        );
    }

    for (slide_idx, slide) in session.slides().iter().enumerate() {
        if slide_idx > 0 {
            out.push_str("\n\n---\n\n");
        }
        let mut sections: Vec<String> = Vec::new();
        if slide.hidden {
            sections.push("<!-- hidden -->".into());
        }

        let title_pos = slide.elements.iter().position(|el| {
            el.title || matches!(el.starter, Some(Starter::Title | Starter::CenteredTitle))
        });
        let subtitle_pos =
            slide.elements.iter().enumerate().position(|(idx, el)| {
                Some(idx) != title_pos && el.starter == Some(Starter::Subtitle)
            });

        if let Some(ti) = title_pos
            && let ElementKind::Shape { paragraphs, .. } = &slide.elements[ti].kind
        {
            let text = paragraphs
                .iter()
                .map(|p| serialize_runs(&p.runs, session, slide_idx, true, false))
                .collect::<Vec<_>>()
                .join(" ");
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                sections.push(format!("# {trimmed}"));
            }
        }

        if let Some(si) = subtitle_pos
            && let ElementKind::Shape { paragraphs, .. } = &slide.elements[si].kind
        {
            let text = paragraphs
                .iter()
                .map(|p| serialize_runs(&p.runs, session, slide_idx, false, false))
                .collect::<Vec<_>>()
                .join(" ");
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                sections.push(format!("## {trimmed}"));
            }
        }

        for (el_idx, el) in slide.elements.iter().enumerate() {
            if Some(el_idx) == title_pos || Some(el_idx) == subtitle_pos {
                continue;
            }
            match &el.kind {
                ElementKind::Shape { paragraphs, .. } => {
                    let mut lines: Vec<String> = Vec::new();
                    let mut prev_was_list = false;
                    let mut counters = [1u16; 9];
                    for p in paragraphs {
                        let rendered = serialize_runs(&p.runs, session, slide_idx, false, false);
                        if p.list.shows() {
                            if !lines.is_empty() && !prev_was_list {
                                lines.push(String::new());
                            }
                            let lvl = usize::from(p.list.level()).min(8);
                            for higher in &mut counters[lvl + 1..] {
                                *higher = 1;
                            }
                            let indent = "  ".repeat(lvl);
                            let line = match p.list.mark() {
                                Mark::Number(scheme, start) => {
                                    if let Some(s) = start {
                                        counters[lvl] = s;
                                    }
                                    let n = counters[lvl];
                                    counters[lvl] = counters[lvl].saturating_add(1);
                                    let delim = if scheme.name() == "arabicParenR" {
                                        ')'
                                    } else {
                                        '.'
                                    };
                                    format!("{indent}{n}{delim} {rendered}")
                                }
                                _ => {
                                    counters[lvl] = 1;
                                    format!("{indent}- {rendered}")
                                }
                            };
                            lines.push(line);
                            prev_was_list = true;
                        } else {
                            counters = [1u16; 9];
                            if rendered.trim().is_empty() {
                                continue;
                            }
                            if !lines.is_empty() {
                                lines.push(String::new());
                            }
                            lines.push(rendered);
                            prev_was_list = false;
                        }
                    }
                    if !lines.is_empty() {
                        sections.push(lines.join("\n"));
                    }
                }
                ElementKind::Table { rtl, rows, .. } => {
                    if let Some(tbl) = serialize_table(*rtl, rows, session, slide_idx) {
                        sections.push(tbl);
                    }
                }
                ElementKind::Chart(chart) => {
                    let mut tbl = String::new();
                    if !chart.title.trim().is_empty() {
                        let _ =
                            writeln!(tbl, "### {}\n", escape_markdown_text(&chart.title, false));
                    }
                    tbl.push_str("| Category |");
                    for s in &chart.series {
                        let _ = write!(tbl, " {} |", escape_markdown_text(&s.name, true));
                    }
                    tbl.push_str("\n| --- |");
                    for _ in &chart.series {
                        tbl.push_str(" ---: |");
                    }
                    for (ci, cat) in chart.categories.iter().enumerate() {
                        let _ = write!(tbl, "\n| {} |", escape_markdown_text(cat, true));
                        for s in &chart.series {
                            let val = s.values.get(ci).copied().unwrap_or(0.0);
                            let _ = write!(tbl, " {val} |");
                        }
                    }
                    sections.push(tbl);
                }
                ElementKind::SmartArt(art) => {
                    let lines: Vec<_> = art
                        .nodes()
                        .iter()
                        .filter(|node| !node.text.trim().is_empty())
                        .map(|node| {
                            let text = escape_markdown_text(&node.text.replace('\n', " "), false);
                            format!("{}- {text}", "  ".repeat(node.level))
                        })
                        .collect();
                    if !lines.is_empty() {
                        sections.push(lines.join("\n"));
                    }
                }
                ElementKind::Image { .. } | ElementKind::Kept { .. } => {}
            }
        }

        if !slide.notes.is_empty() {
            let note_block = slide
                .notes
                .split('\n')
                .map(|line| {
                    if line.is_empty() {
                        ">".to_owned()
                    } else {
                        format!("> {line}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n");
            sections.push(note_block);
        }

        if sections.is_empty() {
            sections.push("<!-- slide -->".into());
        }
        out.push_str(&sections.join("\n\n"));
    }

    if session.slide_count() == 1
        && !out.starts_with("---")
        && !out.trim_start().starts_with("# ")
        && !out.contains("<!-- slide -->")
    {
        out = format!("<!-- slide -->\n\n{out}");
    }
    out.push('\n');

    ensure!(
        out.len() <= crate::MAX_INPUT && out.len() <= MAX_DECK_TEXT_BYTES,
        "serialized markdown deck exceeds size limit"
    );
    let reopened = open_markdown_deck(out.as_bytes())
        .context("serialized markdown failed reader validation")?;
    ensure!(
        reopened.len() == session.slide_count(),
        "serialized markdown slide count mismatch"
    );
    DiagnosticEvent::SaveFormat {
        format: DiagnosticFormat::Markdown,
        slides: session.slide_count(),
    }
    .record();
    Ok(out.into_bytes())
}
