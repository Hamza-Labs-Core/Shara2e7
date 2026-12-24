// SPDX-License-Identifier: MPL-2.0
//! Lists on the clipboard. Other apps get them as HTML and as text with the
//! numbers in it, and theirs come in from HTML: that of Word, of PowerPoint
//! and of web pages.
use super::{
    ABJAD, ALPHABET, Counts, DEEPEST, Mark, Scheme, letters, number_label, roman, sign_label,
    toggle,
};
use crate::edit::{
    MAX_PARAGRAPHS_PER_BOX, MAX_SLIDE_BODY_TEXT_BYTES, TextAlign, TextParagraph, Typed, type_text,
};
use anyhow::Result;
use std::{fmt::Write as _, ops::Range};

mod names;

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

/// Spaces, tabs and blank lines count.
const EXACT: &str = "white-space:pre-wrap";

/// The text of a line. The last break of one shows only with another after it.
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
    if text.ends_with('\n') {
        out.push_str("<br>");
    }
}

/// The start tag of a list, and what ends it.
fn list_tag(mark: Mark, count: Option<u32>) -> (String, &'static str) {
    let Mark::Number(scheme, _) = mark else {
        let sign = match mark {
            Mark::Sign('•') | Mark::Other | Mark::None => "disc".into(),
            Mark::Sign('○') => "circle".into(),
            Mark::Sign('▪') => "square".into(),
            Mark::Sign('"' | '\'' | '\\' | '<' | '>' | '&') => "disc".into(),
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
            let side = if line.rtl { "right" } else { "left" };
            let deep = match line.list.level() {
                0 => String::new(),
                level => format!(";margin-{side}:{}in", f32::from(level) / 2.),
            };
            let _ = write!(out, r#"<p dir="{dir}" style="{EXACT}{deep}">"#);
            // One without text would have no height.
            out.push_str(if line.plain_text().is_empty() {
                "<br>"
            } else {
                ""
            });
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
        let _ = write!(out, r#"<li dir="{dir}" style="{EXACT}">"#);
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
    /// The number is an Arabic letter, whose place in the list is not known
    /// before the others are.
    letter: bool,
    /// It counts without text too.
    blank: bool,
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
    /// The font around a label: Word has it there.
    font: String,
    /// White space that counts only when text follows.
    space: bool,
    rtl: Option<bool>,
    /// The elements that say what white space is: their name, how many of
    /// that name are open, and whether it counts as it is.
    spaces: Vec<(String, usize, bool)>,
    /// Such an element starts here.
    started: bool,
    /// The row of a table has a cell.
    cell: bool,
    /// Something was not understood, and text could get lost.
    lost: bool,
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
            return Some(decoded(value).unwrap_or_else(|| value.to_owned()));
        }
    }
    None
}

/// Text with the letters that HTML writes as names or numbers. None when it
/// has one that nobody knows.
fn decoded(text: &str) -> Option<String> {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if !rest.starts_with(|c: char| c == '#' || c.is_ascii_alphabetic()) {
            out.push('&');
            continue;
        }
        let end = rest.bytes().take(12).position(|c| c == b';')?;
        let name = &rest[..end];
        let letter = match name.strip_prefix('#') {
            Some(code) => {
                let code = match code.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => code.parse().ok()?,
                };
                char::from_u32(code).filter(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
            }
            None => names::letter(name),
        };
        out.push(letter?);
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    Some(out)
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
/// item before it counts with Roman numbers. None for one that says more than
/// a sign or a number.
fn label_mark(label: &str, font: &str, roman: bool) -> Option<(Mark, Option<u32>)> {
    let label = label.trim_matches(|c: char| {
        c.is_whitespace() || matches!(c, '\u{a0}' | '\u{200e}' | '\u{200f}')
    });
    let font = font.to_ascii_lowercase();
    // In these fonts, a letter is a sign too.
    let symbols = ["wingdings", "webdings", "symbol"]
        .iter()
        .any(|name| font.contains(name));
    if symbols && label.chars().count() == 1 {
        let sign = sign_label(label, "Wingdings").chars().next()?;
        return Some((Mark::Sign(sign), None));
    }
    // A picture has none.
    if label.is_empty() {
        return Some((Mark::Sign('•'), None));
    }
    let mut letters = label.chars();
    if let (Some(c), None) = (letters.next(), letters.next())
        && !c.is_numeric()
    {
        let sign = match c {
            'o' if !roman || font.contains("courier") => '○',
            '·' | '\u{f0b7}' => '•',
            '-' => '–',
            '\u{e000}'..='\u{f8ff}' => '•',
            c => c,
        };
        if !sign.is_alphabetic() {
            return Some((Mark::Sign(sign), None));
        }
    }
    let both = label.starts_with('(') && label.ends_with(')');
    let inside = label.trim_matches(['(', ')', '.', '-', '،', '．', 'ـ']);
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
        return Some((scheme(&format!("arabic{end}")), Some(count)));
    }
    let mut letters = inside.chars();
    if let (Some(c), None) = (letters.next(), letters.next()) {
        let c = if c == 'ا' { 'أ' } else { c };
        if let Some(at) = ALPHABET.chars().position(|known| known == c) {
            return Some((scheme("arabic1Minus"), u32::try_from(at + 1).ok()));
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
            return Some((scheme(&format!("roman{case}{end}")), Some(count)));
        }
        if let Some(count) = of_letters(inside) {
            return Some((scheme(&format!("alpha{case}{end}")), Some(count)));
        }
    }
    None
}

/// Tell the two ways to count with Arabic letters apart, which start alike: the
/// one that goes on without a gap is it.
fn arabic_orders(lines: &mut [ForeignLine]) {
    let place = |line: &ForeignLine| {
        let letter = ALPHABET.chars().nth(line.count? as usize - 1)?;
        let at = ABJAD.chars().position(|known| known == letter)?;
        u32::try_from(at + 1).ok()
    };
    let gaps = |counts: &[u32]| counts.windows(2).filter(|w| w[1] != w[0] + 1).count();
    for level in 0..=DEEPEST {
        let mut run: Vec<usize> = vec![];
        for i in 0..=lines.len() {
            match lines.get(i) {
                Some(line) if line.level > level => continue,
                Some(line) if line.level == level && line.letter => {
                    run.push(i);
                    continue;
                }
                _ => {}
            }
            let usual: Vec<u32> = run.iter().filter_map(|i| lines[*i].count).collect();
            let other: Vec<u32> = run.iter().filter_map(|i| place(&lines[*i])).collect();
            if gaps(&other) < gaps(&usual) {
                for (i, count) in run.iter().zip(other) {
                    lines[*i].mark = scheme("arabic2Minus");
                    lines[*i].count = Some(count);
                }
            }
            run.clear();
        }
    }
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

/// What stands on lines of its own.
const BLOCKS: [&str; 41] = [
    "address",
    "article",
    "aside",
    "blockquote",
    "caption",
    "center",
    "dd",
    "details",
    "dialog",
    "div",
    "dl",
    "dt",
    "fieldset",
    "figcaption",
    "figure",
    "footer",
    "form",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "legend",
    "listing",
    "main",
    "nav",
    "optgroup",
    "option",
    "p",
    "pre",
    "search",
    "section",
    "summary",
    "table",
    "tbody",
    "tfoot",
    "thead",
    "tr",
];

/// What has no end tag.
const EMPTY: [&str; 13] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "source", "track",
    "wbr",
];

/// Whether the first letter of a text is one that is read from right to left.
fn starts_rtl(text: &str) -> bool {
    let first = text.chars().find(|c| c.is_alphabetic());
    first.is_some_and(
        |c| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'),
    )
}

impl Reader {
    fn end(&mut self) {
        self.space = false;
        self.font.clear();
        // Without its end nobody knows where the label ends and the text is.
        self.lost |= self.label.take().is_some();
        let Some(mut line) = self.now.take() else {
            return;
        };
        // The last break of a line makes room for nothing.
        if line.text.ends_with('\n') {
            line.text.pop();
        }
        // A blank line of Word.
        if line.blank && line.text == " " {
            line.text.clear();
        }
        if line.blank || !line.text.is_empty() || line.mark != Mark::None {
            self.out.push(line);
        }
    }

    fn begin(&mut self, item: ForeignLine) {
        self.end();
        self.now = Some(item);
    }

    /// The line that text comes to.
    fn line(&mut self) -> &mut ForeignLine {
        let rtl = self.rtl;
        self.now.get_or_insert_with(|| ForeignLine {
            rtl,
            ..ForeignLine::default()
        })
    }

    /// Whether white space counts here as it is.
    fn exact(&self) -> bool {
        self.spaces.last().is_some_and(|(_, _, exact)| *exact)
    }

    /// Follow what an element says about white space, until it ends.
    fn white_space(&mut self, name: &str, ends: bool, looks: &str) {
        let same = self.spaces.last_mut().filter(|(of, ..)| of == name);
        if ends {
            if let Some((_, depth, _)) = same {
                *depth -= 1;
                if *depth == 0 {
                    self.spaces.pop();
                }
            }
            return;
        }
        let exact = match style(looks, "white-space").as_deref() {
            Some("pre" | "pre-wrap" | "pre-line" | "break-spaces") => Some(true),
            Some("normal" | "nowrap") => Some(false),
            _ => matches!(name, "pre" | "listing" | "textarea").then_some(true),
        };
        match (exact, same) {
            // One paragraph ends where the next one starts.
            (exact, Some(now)) if name == "p" => match exact {
                Some(exact) => now.2 = exact,
                None => drop(self.spaces.pop()),
            },
            (Some(exact), _) => self.spaces.push((name.to_owned(), 1, exact)),
            (None, Some((_, depth, _))) => *depth += 1,
            (None, None) => {}
        }
    }

    fn text(&mut self, text: &str) {
        let Some(text) = decoded(text) else {
            self.lost = true;
            return;
        };
        if let Some((_, label, _)) = &mut self.label {
            label.push_str(&text);
            return;
        }
        let blank = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}');
        let exact = self.exact();
        // The first break of such an element only starts it.
        let text = match std::mem::take(&mut self.started) {
            true => text
                .trim_start_matches('\r')
                .strip_prefix('\n')
                .unwrap_or(&text),
            false => &text,
        };
        if self.now.is_none() && text.chars().all(blank) {
            return;
        }
        for c in text.chars() {
            if !exact && blank(c) {
                self.space = true;
                continue;
            }
            let space = std::mem::take(&mut self.space);
            let alone = self.lists.is_empty();
            let line = self.line();
            if space && !line.text.is_empty() && !line.text.ends_with(['\n', '\t']) {
                line.text.push(' ');
            }
            match c {
                '\r' if exact => {}
                '\n' if alone && line.mark == Mark::None => {
                    // Lines of a text that is laid out by hand.
                    let next = ForeignLine {
                        text: String::new(),
                        blank: false,
                        ..line.clone()
                    };
                    let mut line = std::mem::replace(line, next);
                    line.blank = true;
                    self.out.push(line);
                }
                '\u{a0}' if !exact => {
                    line.blank = true;
                    line.text.push(' ');
                }
                c => line.text.push(c),
            }
        }
    }

    /// A paragraph starts. Word and PowerPoint say in its style that it is an
    /// item.
    fn paragraph(&mut self, tag: &str) {
        // The paragraph of an item is the item.
        if !self.lists.is_empty()
            && let Some(line) = &mut self.now
            && line.text.is_empty()
        {
            line.rtl = direction(tag).or(line.rtl);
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
        let level = level.unwrap_or(0).min(DEEPEST);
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
            ..ForeignLine::default()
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
        let closed = tag.ends_with('/') || EMPTY.contains(&name.as_str());
        let block = BLOCKS.contains(&name.as_str());
        let looks = match ends {
            true => String::new(),
            false => attribute(tag, "style").unwrap_or_default(),
        };
        // People do not see it, and the plain text does not have it.
        self.lost |= style(&looks, "display").is_some_and(|how| how == "none");
        // An element that is no block for HTML, and looks like one.
        let known = block
            || matches!(
                name.as_str(),
                "li" | "ul" | "ol" | "menu" | "dir" | "td" | "th"
            );
        self.lost |= !known
            && style(&looks, "display").is_some_and(|how| {
                let blocks = ["block", "flex", "grid", "table", "list-item"];
                blocks.iter().any(|kind| how.starts_with(kind))
            });
        self.lost |= self.label.is_some() && block;
        self.started = false;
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
        if !closed {
            self.white_space(&name, ends, &looks);
        }
        match (name.as_str(), ends) {
            // Browsers put one after a part of a page.
            ("br", _) if attribute(tag, "class").is_some_and(|c| c.starts_with("Apple-")) => {}
            ("br", _) => {
                self.space = false;
                let line = self.line();
                line.text.push('\n');
                line.blank = true;
            }
            ("hr", _) => self.end(),
            ("ul" | "ol" | "menu" | "dir", false) => {
                self.end();
                let start = attribute(tag, "start").and_then(|start| start.parse().ok());
                self.lists.push(Open {
                    mark: list_mark(tag, name == "ol"),
                    count: start.unwrap_or(1),
                    rtl: direction(tag).or_else(|| self.lists.last().and_then(|list| list.rtl)),
                });
            }
            ("ul" | "ol" | "menu" | "dir", true) => {
                self.end();
                self.lists.pop();
            }
            ("li", false) => self.item(tag),
            ("html" | "body", false) => self.rtl = direction(tag).or(self.rtl),
            ("li", true) => self.end(),
            (_, false) if block => {
                self.paragraph(tag);
                self.cell = false;
                self.started = matches!(name.as_str(), "pre" | "listing");
            }
            (_, true) if block => {
                // The text of an item can come after an element without any.
                let waits = |line: &ForeignLine| line.mark != Mark::None && line.text.is_empty();
                if self.lists.is_empty() || !self.now.as_ref().is_some_and(waits) {
                    self.end();
                }
            }
            ("td" | "th", false) => {
                if std::mem::replace(&mut self.cell, true)
                    && let Some(line) = &mut self.now
                {
                    self.space = false;
                    line.text.push('\t');
                }
            }
            ("span", false) => {
                let word = style(&looks, "mso-list").is_some_and(|list| list == "ignore");
                let slide =
                    style(&looks, "mso-special-format").is_some_and(|kind| kind.contains("bullet"));
                let first = |line: &ForeignLine| line.mark == Mark::None && line.text.is_empty();
                if (word || slide) && self.now.as_ref().is_none_or(first) {
                    let font = std::mem::take(&mut self.font);
                    let font = style(&looks, "font-family").unwrap_or(font);
                    self.label = Some((1, String::new(), font));
                } else if let Some(font) = style(&looks, "font-family") {
                    self.font = font;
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
        let Some((mark, count)) = label_mark(&label, &font, roman) else {
            self.lost = true;
            return;
        };
        let line = self.line();
        (line.mark, line.count) = (mark, count);
        line.letter = mark == scheme("arabic1Minus");
    }

    /// Say where the lists start: that is what a file knows, and not the
    /// number of each item.
    fn finish(mut self) -> Option<Vec<ForeignLine>> {
        self.end();
        if self.lost {
            return None;
        }
        arabic_orders(&mut self.out);
        let mut counts = Counts::default();
        let mut starts = [None; 9];
        for line in &mut self.out {
            // An Arabic line stands on the right, also where the app does not
            // say so.
            if line.rtl.is_none() && starts_rtl(&line.text) {
                line.rtl = Some(true);
            }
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
        Some(self.out)
    }
}

/// The lines of some HTML when it has a list. None for anything else, which
/// comes in as plain text, and for a list of which some text could get lost.
pub fn in_html(html: &str) -> Option<Vec<ForeignLine>> {
    if html.len() > 4 * MAX_SLIDE_BODY_TEXT_BYTES.max(1 << 20) {
        return None;
    }
    let mut reader = Reader::default();
    // Windows puts a few lines about the copy before it.
    let mut rest = &html[html.find('<')?..];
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
            rest = &comment[comment.find("-->")? + 3..];
            continue;
        }
        let end = tag_end(rest)?;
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
            rest = after(rest, name)?;
            continue;
        }
        if !tag.starts_with(['!', '?']) {
            reader.tag(tag);
        }
    }
    let lines = reader.finish()?;
    lines
        .iter()
        .any(|line| line.mark != Mark::None)
        .then_some(lines)
}

/// A word without the signs that only say which way it is read.
fn word(text: &str) -> String {
    let hidden = |c: &char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
    text.chars().filter(|c| !hidden(c)).collect()
}

/// Whether a word at the start of a line can be the sign or the number of an
/// item.
fn is_label(word: &str) -> bool {
    let inside: String = word.chars().filter(|c| c.is_alphanumeric()).collect();
    inside.chars().count() < 2
        || inside.chars().all(char::is_numeric)
        || (inside != word
            && (of_roman(&inside).is_some() || (inside.len() < 5 && of_letters(&inside).is_some())))
}

/// Whether these lines have the words of the plain text that came with them,
/// and no others. Only the labels of the items can be missing.
pub fn same_words(items: &[ForeignLine], text: &str) -> bool {
    let words = |text: &str| -> Vec<String> {
        let words = text.split_whitespace().map(word);
        words.filter(|word| !word.is_empty()).collect()
    };
    let have: Vec<String> = items.iter().flat_map(|item| words(&item.text)).collect();
    let mut have = &have[..];
    for line in text.lines() {
        let line = words(line);
        let rest = match line.split_first() {
            Some((label, rest)) if is_label(label) => rest,
            _ => &line,
        };
        let Some(next) = have
            .strip_prefix(&line[..])
            .or_else(|| have.strip_prefix(rest))
        else {
            return false;
        };
        have = next;
    }
    have.is_empty()
}

/// Where the tag at the start ends. A bracket in a quoted value does not end
/// it.
fn tag_end(text: &str) -> Option<usize> {
    if !text[1..].starts_with(|c: char| matches!(c, '/' | '!' | '?') || c.is_ascii_alphabetic()) {
        return None;
    }
    let (mut quote, mut value) = (None, false);
    for (at, c) in text.bytes().enumerate() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, b'"' | b'\'') if value => quote = Some(c),
            (None, b'>') => return Some(at),
            _ => {}
        }
        value = quote.is_none() && (c == b'=' || (value && c.is_ascii_whitespace()));
    }
    None
}

/// The text after the end of an element.
fn after<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut at = 0;
    while let Some(next) = text[at..].find("</") {
        at += next + 2;
        let found = text.get(at..at + name.len());
        if found.is_some_and(|found| found.eq_ignore_ascii_case(name)) {
            return text[at..].find('>').map(|end| &text[at + end + 1..]);
        }
    }
    None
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
