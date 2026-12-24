// SPDX-License-Identifier: MPL-2.0
//! Lists on the clipboard. Other apps get them as HTML and as text with the
//! numbers in it, and theirs come in from HTML: that of Word, of PowerPoint
//! and of web pages.
use super::{Counts, Mark, Scheme, letters, number_label, roman, toggle};
use crate::edit::{
    MAX_PARAGRAPHS_PER_BOX, MAX_SLIDE_BODY_TEXT_BYTES, TextAlign, TextParagraph, Typed, type_text,
};
use anyhow::Result;
use std::{fmt::Write as _, ops::Range};

// Out.

/// What stands before each line, as it is read. Nothing for a line without
/// text, as on a slide.
pub(crate) fn labels(lines: &[TextParagraph]) -> Vec<String> {
    let numbers = super::numbers(lines);
    let label = |(line, number): (&TextParagraph, Option<u32>)| match (line.list.mark(), number) {
        _ if line.plain_text().trim().is_empty() => String::new(),
        (Mark::Number(scheme, _), Some(number)) => number_label(scheme.name(), number),
        (Mark::Sign(c), _) => format!("{c} "),
        (Mark::Other, _) => "• ".into(),
        _ => String::new(),
    };
    lines.iter().zip(numbers).map(label).collect()
}

/// Lines as text, with their numbers and a tab for each level.
pub(crate) fn text_of(lines: &[TextParagraph]) -> String {
    let lines = lines.iter().zip(labels(lines)).map(|(line, label)| {
        let deep = "\t".repeat(usize::from(line.list.level()));
        format!("{deep}{label}{}", line.plain_text())
    });
    lines.collect::<Vec<_>>().join("\n")
}

fn escape(out: &mut String, text: &str) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' => out.push_str("<br>"),
            c => out.push(c),
        }
    }
}

/// The start tag of a list, and what ends it.
fn list_tag(mark: Mark, count: Option<u32>) -> (String, &'static str) {
    let Mark::Number(scheme, _) = mark else {
        let sign = match mark {
            Mark::Sign('•') | Mark::Other | Mark::None => "disc".into(),
            Mark::Sign('○') => "circle".into(),
            Mark::Sign('▪') => "square".into(),
            Mark::Sign(c) if matches!(c, '"' | '\'' | '\\' | '<' | '>' | '&') => "disc".into(),
            Mark::Sign(c) => format!("'{c} '"),
            Mark::Number(..) => unreachable!("handled above"),
        };
        return (format!(r#"<ul style="list-style-type:{sign}">"#), "</ul>");
    };
    let name = scheme.name();
    let kind = match name {
        n if n.starts_with("alphaLc") => "a",
        n if n.starts_with("alphaUc") => "A",
        n if n.starts_with("romanLc") => "i",
        n if n.starts_with("romanUc") => "I",
        _ => "1",
    };
    let start = count.unwrap_or(1);
    (
        format!(r#"<ol type="{kind}" start="{start}" {SCHEME}{name}">"#),
        "</ol>",
    )
}

/// Which way of counting a list has. HTML knows only a few of them.
const SCHEME: &str = "data-list-scheme=\"";

/// Lines as HTML, with real lists.
pub(crate) fn html_of(lines: &[TextParagraph]) -> String {
    let mut out = String::new();
    // The open lists: their mark, how they end, and whether an item is open.
    let mut open: Vec<(Mark, &'static str, bool)> = vec![];
    let close = |out: &mut String, open: &mut Vec<(Mark, &'static str, bool)>, to: usize| {
        while open.len() > to {
            if let Some((_, end, item)) = open.pop() {
                out.push_str(if item { "</li>" } else { "" });
                out.push_str(end);
            }
        }
    };
    for (line, number) in lines.iter().zip(super::numbers(lines)) {
        let dir = if line.rtl { "rtl" } else { "ltr" };
        let mark = line.list.mark();
        if mark == Mark::None {
            close(&mut out, &mut open, 0);
            let _ = write!(out, r#"<p dir="{dir}">"#);
            escape(&mut out, &line.plain_text());
            out.push_str("</p>");
            continue;
        }
        let depth = usize::from(line.list.level()) + 1;
        close(&mut out, &mut open, depth);
        let restarts = |was: Mark| match (was, mark) {
            (Mark::Number(was, from), Mark::Number(now, start)) => {
                was != now || (start.is_some() && start != from)
            }
            _ => was != mark,
        };
        if open.len() == depth && open.last().is_some_and(|(was, ..)| restarts(*was)) {
            close(&mut out, &mut open, depth - 1);
        }
        while open.len() < depth {
            // A level that is left out has no items.
            let inner = open.len() + 1 == depth;
            let own = if inner { mark } else { Mark::Sign('•') };
            let (tag, end) = list_tag(own, number.filter(|_| inner));
            out.push_str(&tag);
            open.push((own, end, false));
        }
        if let Some((_, _, item)) = open.last_mut() {
            out.push_str(if *item { "</li>" } else { "" });
            *item = true;
        }
        let _ = write!(out, r#"<li dir="{dir}">"#);
        escape(&mut out, &line.plain_text());
    }
    close(&mut out, &mut open, 0);
    out
}

/// Lines for the clipboard, as HTML and as text.
pub fn copied(lines: &[TextParagraph]) -> crate::edit::Copied {
    crate::edit::Copied {
        html: html_of(lines),
        text: text_of(lines),
    }
}

// In.

/// A line of another app.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ForeignLine {
    pub text: String,
    pub mark: Mark,
    pub level: u8,
    /// Whether it goes from right to left, if the other app says that.
    pub rtl: Option<bool>,
    /// Its number, to tell where a list starts.
    count: Option<u32>,
}

/// A list of a page, or the part of an element that is a label.
struct Open {
    mark: Mark,
    count: u32,
    rtl: Option<bool>,
}

#[derive(Default)]
struct Reader {
    out: Vec<ForeignLine>,
    now: Option<ForeignLine>,
    lists: Vec<Open>,
    /// In the number that Word writes as text: how many elements deep, its
    /// text, and its font.
    label: Option<(usize, String, String)>,
    /// White space that counts only when text follows.
    space: bool,
    rtl: Option<bool>,
}

/// The value of an attribute in a start tag.
fn attribute(tag: &str, name: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let mut at = bytes.iter().position(u8::is_ascii_whitespace)?;
    while at < bytes.len() {
        while at < bytes.len() && (bytes[at].is_ascii_whitespace() || bytes[at] == b'/') {
            at += 1;
        }
        let from = at;
        while at < bytes.len() && !bytes[at].is_ascii_whitespace() && bytes[at] != b'=' {
            at += 1;
        }
        let key = &tag[from..at];
        while at < bytes.len() && bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let mut value = "";
        if bytes.get(at) == Some(&b'=') {
            at += 1;
            while at < bytes.len() && bytes[at].is_ascii_whitespace() {
                at += 1;
            }
            let quote = bytes.get(at).copied().filter(|c| matches!(c, b'"' | b'\''));
            let start = at + usize::from(quote.is_some());
            at = start.min(bytes.len());
            while at < bytes.len()
                && match quote {
                    Some(quote) => bytes[at] != quote,
                    None => !bytes[at].is_ascii_whitespace(),
                }
            {
                at += 1;
            }
            value = &tag[start.min(at)..at];
            at += usize::from(quote.is_some());
        } else if at == from {
            // Nothing that can be read.
            return None;
        }
        if key.eq_ignore_ascii_case(name) {
            return Some(decoded(value));
        }
    }
    None
}

/// Text with the signs that HTML writes as names or numbers.
fn decoded(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.bytes().take(12).position(|c| c == b';');
        let sign = end.and_then(|end| {
            let name = &rest[1..end];
            let code = match name.strip_prefix('#') {
                Some(code) => match code.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => code.parse().ok(),
                },
                None => None,
            };
            let sign = match name {
                "amp" => '&',
                "lt" => '<',
                "gt" => '>',
                "quot" => '"',
                "apos" => '\'',
                "nbsp" => '\u{a0}',
                "bull" => '•',
                "middot" => '·',
                "sect" => '§',
                "uuml" => 'ü',
                "Oslash" => 'Ø',
                "ndash" => '–',
                "mdash" => '—',
                "hellip" => '…',
                "lsquo" => '‘',
                "rsquo" => '’',
                "ldquo" => '“',
                "rdquo" => '”',
                "laquo" => '«',
                "raquo" => '»',
                "rlm" => '\u{200f}',
                "lrm" => '\u{200e}',
                "zwnj" => '\u{200c}',
                "zwj" => '\u{200d}',
                _ => char::from_u32(code?)?,
            };
            Some((sign, end + 1))
        });
        let (sign, length) = sign.unwrap_or(('&', 1));
        out.push(sign);
        rest = &rest[length..];
    }
    out.push_str(rest);
    out
}

/// A value of a style, in small letters.
fn style(style: &str, name: &str) -> Option<String> {
    style.split(';').find_map(|part| {
        let (key, value) = part.split_once(':')?;
        let value = value.trim().trim_matches(['"', '\'']);
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.to_ascii_lowercase())
    })
}

/// A length of a style in inches.
fn inches(style_: &str, name: &str) -> Option<f32> {
    let value = style(style_, name)?;
    let units = [
        ("in", 1.),
        ("pt", 72.),
        ("px", 96.),
        ("cm", 2.54),
        ("mm", 25.4),
    ];
    let (length, unit) = units
        .iter()
        .find_map(|(unit, inch)| Some((value.strip_suffix(unit)?, inch)))?;
    let length: f32 = length.trim().parse().ok()?;
    length.is_finite().then_some(length / unit)
}

fn scheme(name: &str) -> Mark {
    Scheme::find(name).map_or(Mark::Other, |scheme| Mark::Number(scheme, None))
}

/// The mark of a list from its tag, which can say it in several ways.
fn list_mark(tag: &str, ordered: bool) -> Mark {
    let own = attribute(tag, SCHEME.trim_end_matches("=\""));
    if let Some(own) = own.and_then(|name| Scheme::find(&name)) {
        return Mark::Number(own, None);
    }
    let kind = attribute(tag, "type").unwrap_or_default();
    let looks = attribute(tag, "style").unwrap_or_default();
    let looks = style(&looks, "list-style-type").or_else(|| style(&looks, "list-style"));
    let named = looks.as_deref().and_then(css_mark);
    named.unwrap_or_else(|| match kind.as_str() {
        "a" => scheme("alphaLcPeriod"),
        "A" => scheme("alphaUcPeriod"),
        "i" => scheme("romanLcPeriod"),
        "I" => scheme("romanUcPeriod"),
        "circle" => Mark::Sign('○'),
        "square" => Mark::Sign('▪'),
        _ if ordered => scheme("arabicPeriod"),
        _ => Mark::Sign('•'),
    })
}

fn css_mark(value: &str) -> Option<Mark> {
    Some(match value.split(' ').next().unwrap_or("") {
        "disc" => Mark::Sign('•'),
        "circle" => Mark::Sign('○'),
        "square" => Mark::Sign('▪'),
        "decimal" | "decimal-leading-zero" | "arabic-indic" => scheme("arabicPeriod"),
        "lower-alpha" | "lower-latin" => scheme("alphaLcPeriod"),
        "upper-alpha" | "upper-latin" => scheme("alphaUcPeriod"),
        "lower-roman" => scheme("romanLcPeriod"),
        "upper-roman" => scheme("romanUcPeriod"),
        "none" => Mark::None,
        sign => {
            let mut letters = sign.trim_matches(['"', '\'']).chars();
            match (letters.next(), letters.next()) {
                (Some(c), None) if !c.is_alphanumeric() => Mark::Sign(c),
                _ => return None,
            }
        }
    })
}

fn of_letters(text: &str) -> Option<u32> {
    let mut count = 0u32;
    for c in text.bytes() {
        let at = u32::from(c.to_ascii_lowercase().checked_sub(b'a')?) + 1;
        count = count.checked_mul(26)?.checked_add(at)?;
    }
    (letters(count, b'A').eq_ignore_ascii_case(text) && count <= 32_767).then_some(count)
}

fn of_roman(text: &str) -> Option<u32> {
    if text.len() > 15 {
        return None;
    }
    (1..=3999).find(|count| roman(*count).eq_ignore_ascii_case(text))
}

/// The mark and the number of a label that is written as text. `roman`: the
/// item before it counts with Roman numbers.
fn label_mark(label: &str, font: &str, roman: bool) -> (Mark, Option<u32>) {
    let label = label.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, '\u{a0}' | '\u{200e}' | '\u{200f}')
    });
    let mut letters = label.chars();
    if let (Some(c), None) = (letters.next(), letters.next())
        && !c.is_ascii_digit()
    {
        let font = font.to_ascii_lowercase();
        let sign = match c {
            '§' | '\u{f0a7}' if font.contains("wingdings") => '▪',
            'ü' | '\u{f0fc}' if font.contains("wingdings") => '✓',
            'Ø' | '\u{f0d8}' if font.contains("wingdings") => '➢',
            'o' if !roman || font.contains("courier") => '○',
            '·' | '\u{f0b7}' => '•',
            '-' => '–',
            '\u{e000}'..='\u{f8ff}' => '•',
            c => c,
        };
        if !sign.is_alphabetic() {
            return (Mark::Sign(sign), None);
        }
    }
    let both = label.starts_with('(') && label.ends_with(')');
    let inside = label.trim_matches(['(', ')', '.', '-', '،', '．']);
    // Of 1.2.3, the last one is the number of the item.
    let inside = inside.rsplit('.').next().unwrap_or(inside);
    let end = if both {
        "ParenBoth"
    } else if label.ends_with(')') {
        "ParenR"
    } else {
        "Period"
    };
    let digits: Option<String> = inside
        .chars()
        .map(|c| match c {
            '٠'..='٩' => char::from_digit(c as u32 - '٠' as u32, 10),
            c => c.is_ascii_digit().then_some(c),
        })
        .collect();
    if let Some(count) = digits.and_then(|digits| digits.parse().ok()) {
        let plain = !both && !label.ends_with([')', '.', '-', '．']);
        let end = if plain { "Plain" } else { end };
        return (scheme(&format!("arabic{end}")), Some(count));
    }
    let mut letters = inside.chars();
    if let (Some(c), None) = (letters.next(), letters.next()) {
        let c = if c == 'ا' { 'أ' } else { c };
        if let Some(at) = super::ALPHABET.chars().position(|known| known == c) {
            // The two ways to count start alike, and part at the third one.
            return (scheme("arabic1Minus"), u32::try_from(at + 1).ok());
        }
    }
    if !inside.is_empty() && inside.bytes().all(|c| c.is_ascii_alphabetic()) {
        let case = if inside.starts_with(|c: char| c.is_ascii_uppercase()) {
            "Uc"
        } else {
            "Lc"
        };
        // A list can start with i, and hardly with the ninth letter.
        let one = inside.eq_ignore_ascii_case("i") || inside.len() > 1;
        if (roman || one)
            && let Some(count) = of_roman(inside)
        {
            return (scheme(&format!("roman{case}{end}")), Some(count));
        }
        if let Some(count) = of_letters(inside) {
            return (scheme(&format!("alpha{case}{end}")), Some(count));
        }
    }
    (Mark::Sign('•'), None)
}

fn direction(tag: &str) -> Option<bool> {
    let looks = attribute(tag, "style").unwrap_or_default();
    let dir = attribute(tag, "dir").or_else(|| style(&looks, "direction"))?;
    match dir.to_ascii_lowercase().as_str() {
        "rtl" => Some(true),
        "ltr" => Some(false),
        _ => None,
    }
}

impl Reader {
    fn end(&mut self) {
        self.space = false;
        self.label = None;
        let Some(mut line) = self.now.take() else {
            return;
        };
        line.text
            .truncate(line.text.trim_end_matches([' ', '\n', '\t']).len());
        if !line.text.is_empty() || line.mark != Mark::None {
            self.out.push(line);
        }
    }

    fn begin(&mut self, item: ForeignLine) {
        self.end();
        self.now = Some(item);
    }

    fn text(&mut self, text: &str) {
        let text = decoded(text);
        if let Some((_, label, _)) = &mut self.label {
            label.push_str(&text);
            return;
        }
        let blank = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}');
        if self.now.is_none() {
            if text.chars().all(blank) {
                return;
            }
            self.now = Some(ForeignLine {
                rtl: self.rtl,
                ..ForeignLine::default()
            });
        }
        let Some(line) = &mut self.now else { return };
        for c in text.chars() {
            if blank(c) {
                self.space = true;
                continue;
            }
            if std::mem::take(&mut self.space)
                && !line.text.is_empty()
                && !line.text.ends_with(['\n', '\t'])
            {
                line.text.push(' ');
            }
            line.text.push(if c == '\u{a0}' { ' ' } else { c });
        }
    }

    /// A paragraph starts. Word and PowerPoint say in its style that it is an
    /// item.
    fn paragraph(&mut self, tag: &str) {
        // The paragraph of an item is the item.
        if !self.lists.is_empty() && self.now.as_ref().is_some_and(|line| line.text.is_empty()) {
            return;
        }
        let looks = attribute(tag, "style").unwrap_or_default();
        let word = style(&looks, "mso-list").and_then(|list| {
            let level = list
                .split(' ')
                .find_map(|part| part.strip_prefix("level"))?;
            level.parse::<u8>().ok()
        });
        let class = attribute(tag, "class").unwrap_or_default();
        let slide = class.strip_prefix('O').and_then(|level| match level {
            "" => Some(0),
            level => level.parse::<u8>().ok(),
        });
        let from_side = || {
            let text = inches(&looks, "margin-left").or_else(|| inches(&looks, "margin-right"))?;
            let first = text + inches(&looks, "text-indent").unwrap_or(0.);
            Some((first / 0.5).round().clamp(0., 8.) as u8)
        };
        let level = word.map(|level| level.saturating_sub(1)).or(slide);
        let inside = (self.lists.len().min(9) as u8).checked_sub(1);
        let level = level.or(inside).or_else(from_side);
        let level = level.unwrap_or(0).min(super::DEEPEST);
        self.begin(ForeignLine {
            level,
            rtl: direction(tag).or(self.rtl),
            ..ForeignLine::default()
        });
    }

    fn item(&mut self, tag: &str) {
        let level = self.lists.len().saturating_sub(1).min(8) as u8;
        let looks = attribute(tag, "style").unwrap_or_default();
        let named = style(&looks, "list-style-type");
        let named = named.as_deref().and_then(css_mark);
        let value = attribute(tag, "value").and_then(|value| value.parse().ok());
        let Some(list) = self.lists.last_mut() else {
            return self.paragraph(tag);
        };
        if let Some(value) = value {
            list.count = value;
        }
        let mark = match (named, list.mark) {
            // A list of this app says more than the style.
            (Some(named), was) if !matches!(was, Mark::Number(..)) => named,
            (Some(named @ Mark::Number(..)), _) => named,
            (_, was) => was,
        };
        let count = matches!(mark, Mark::Number(..)).then_some(list.count);
        list.count = list.count.saturating_add(1);
        let rtl = direction(tag).or(list.rtl).or(self.rtl);
        self.begin(ForeignLine {
            text: String::new(),
            mark,
            level,
            rtl,
            count,
        });
    }

    fn tag(&mut self, tag: &str) {
        let ends = tag.starts_with('/');
        let name = tag.trim_start_matches('/');
        let name = name
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let closed = tag.ends_with('/') || matches!(name.as_str(), "br" | "img" | "hr" | "wbr");
        if let Some((depth, ..)) = &mut self.label
            && !closed
        {
            if ends {
                *depth -= 1;
                if *depth == 0 {
                    self.labelled();
                }
            } else {
                *depth += 1;
            }
            return;
        }
        match (name.as_str(), ends) {
            ("br", _) => {
                self.space = false;
                if let Some(line) = &mut self.now {
                    line.text.push('\n');
                }
            }
            ("ul" | "ol", false) => {
                self.end();
                let start = attribute(tag, "start").and_then(|start| start.parse().ok());
                self.lists.push(Open {
                    mark: list_mark(tag, name == "ol"),
                    count: start.unwrap_or(1),
                    rtl: direction(tag).or_else(|| self.lists.last().and_then(|list| list.rtl)),
                });
            }
            ("ul" | "ol", true) => {
                self.end();
                self.lists.pop();
            }
            ("li", false) => self.item(tag),
            ("html" | "body", false) => self.rtl = direction(tag).or(self.rtl),
            (
                "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "tr" | "blockquote",
                false,
            ) => {
                self.paragraph(tag);
            }
            (
                "li" | "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "tr" | "blockquote",
                true,
            ) => self.end(),
            ("td" | "th", true) => {
                if let Some(line) = &mut self.now {
                    line.text.push('\t');
                }
            }
            ("span", false) => {
                let looks = attribute(tag, "style").unwrap_or_default();
                let word = style(&looks, "mso-list").is_some_and(|list| list == "ignore");
                let slide =
                    style(&looks, "mso-special-format").is_some_and(|kind| kind.contains("bullet"));
                let first = |line: &ForeignLine| line.mark == Mark::None && line.text.is_empty();
                if (word || slide) && self.now.as_ref().is_none_or(first) {
                    let font = style(&looks, "font-family").unwrap_or_default();
                    self.label = Some((1, String::new(), font));
                }
            }
            _ => {}
        }
    }

    /// The label of an item was read.
    fn labelled(&mut self) {
        let Some((_, label, font)) = self.label.take() else {
            return;
        };
        let level = self.now.as_ref().map_or(0, |line| line.level);
        let mut before = self.out.iter().rev().filter(|line| line.level <= level);
        let roman = before.next().is_some_and(|line| {
            line.level == level
                && matches!(line.mark, Mark::Number(scheme, _) if scheme.name().starts_with("roman"))
        });
        let (mark, count) = label_mark(&label, &font, roman);
        let line = self.now.get_or_insert_default();
        (line.mark, line.count) = (mark, count);
    }

    /// Say where the lists start: that is what a file knows, and not the
    /// number of each item.
    fn started(mut self) -> Vec<ForeignLine> {
        self.end();
        let mut counts = Counts::default();
        let mut starts = [None; 9];
        for line in &mut self.out {
            let level = usize::from(line.level);
            counts.line(level);
            starts[level + 1..].fill(None);
            let (Mark::Number(scheme, _), Some(count)) = (line.mark, line.count) else {
                counts.stop(level);
                starts[level] = None;
                continue;
            };
            let mut seen = counts;
            let start = starts[level];
            if seen.next(level, scheme.name(), start) != count {
                starts[level] = Some(count.clamp(1, 32_767));
            }
            counts.next(level, scheme.name(), starts[level]);
            let start = starts[level].and_then(|start| u16::try_from(start).ok());
            line.mark = Mark::Number(scheme, start);
        }
        self.out
    }
}

/// The lines of some HTML when it has a list. None for anything else, which
/// comes in as plain text.
pub fn in_html(html: &str) -> Option<Vec<ForeignLine>> {
    if html.len() > 4 * MAX_SLIDE_BODY_TEXT_BYTES.max(1 << 20) {
        return None;
    }
    let mut reader = Reader::default();
    // Windows puts a few lines about the copy before it.
    let mut rest = &html[html.find('<')?..];
    // Once a quote does not end, none is trusted.
    let mut quotes = true;
    while !rest.is_empty() {
        if reader.out.len() > MAX_PARAGRAPHS_PER_BOX {
            return None;
        }
        let Some(open) = rest.find('<') else {
            reader.text(rest);
            break;
        };
        reader.text(&rest[..open]);
        rest = &rest[open..];
        if let Some(comment) = rest.strip_prefix("<!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let end = tag_end(rest, &mut quotes);
        let tag = &rest[1..end];
        rest = rest.get(end + 1..).unwrap_or("");
        // What is no text of the page.
        let hidden = ["style", "script", "title", "xml"]
            .into_iter()
            .find(|name| {
                tag.get(..name.len())
                    .is_some_and(|start| start.eq_ignore_ascii_case(name))
                    && !tag[name.len()..].starts_with(|c: char| c.is_ascii_alphanumeric())
            });
        if let Some(name) = hidden.filter(|_| !tag.ends_with('/')) {
            rest = after(rest, name);
            continue;
        }
        if !tag.starts_with(['!', '?']) {
            reader.tag(tag);
        }
    }
    let lines = reader.started();
    lines
        .iter()
        .any(|line| line.mark != Mark::None)
        .then_some(lines)
}

/// Where the tag at the start ends. A bracket in quotes does not end it.
fn tag_end(text: &str, quotes: &mut bool) -> usize {
    let mut quote = None;
    for (at, c) in text.bytes().enumerate().take_while(|_| *quotes) {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (None, b'"' | b'\'') => quote = Some(c),
            (None, b'>') => return at,
            _ => {}
        }
    }
    *quotes = false;
    text.find('>').unwrap_or(text.len())
}

/// The text after the end of an element.
fn after<'a>(text: &'a str, name: &str) -> &'a str {
    let mut at = 0;
    while let Some(next) = text[at..].find("</") {
        at += next + 2;
        let found = text.get(at..at + name.len());
        if found.is_some_and(|found| found.eq_ignore_ascii_case(name)) {
            return text[at..].find('>').map_or("", |end| &text[at + end + 1..]);
        }
    }
    ""
}

/// Put lines of another app in place of a part of a text. Gives the text and
/// the place of the caret in it. The letters look like those that are typed
/// there.
pub fn put_in(
    lines: &[TextParagraph],
    gone: Range<usize>,
    items: &[ForeignLine],
) -> Result<(Vec<TextParagraph>, usize)> {
    // A break inside of an item is none between two.
    const INSIDE: char = '\u{b}';
    let text: Vec<_> = items
        .iter()
        .map(|item| item.text.replace('\n', "\u{b}"))
        .collect();
    let text = text.join("\n");
    let mut first = 0;
    let mut start = 0;
    for (i, line) in lines.iter().enumerate() {
        if start > gone.start {
            break;
        }
        first = i;
        start += line.plain_text().len() + 1;
    }
    let begins = lines
        .get(first)
        .is_none_or(|line| start - line.plain_text().len() - 1 == gone.start);
    let caret = gone.start + text.len();
    let typed = Typed { gone, new: &text };
    let mut out = type_text(lines, &typed, None)?;
    for (i, item) in items.iter().enumerate() {
        let Some(line) = out.get_mut(first + i) else {
            break;
        };
        for run in &mut line.runs {
            if run.text.contains(INSIDE) {
                run.text = run.text.replace(INSIDE, "\n");
            }
        }
        // The first one goes on in the line where it comes to.
        if i == 0 && !begins {
            continue;
        }
        if let Some(rtl) = item.rtl.filter(|rtl| *rtl != line.rtl) {
            line.rtl = rtl;
            line.align = match line.align {
                TextAlign::Left => TextAlign::Right,
                TextAlign::Right => TextAlign::Left,
                other => other,
            };
        }
        line.list.set_level(item.level);
        if line.list.mark() != item.mark {
            toggle(std::slice::from_mut(line), Mark::None);
            if item.mark != Mark::None {
                let size = line.runs.first().map_or(18., |run| run.font_size);
                line.list.set(item.mark, size);
            }
        }
    }
    Ok((out, caret))
}
