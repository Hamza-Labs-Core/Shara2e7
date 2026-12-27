// SPDX-License-Identifier: MPL-2.0
//! Editable, bounded linear notation for Office Math runs. Unedited runs
//! retain their original OMML, including properties unknown to the editor.
mod layout;
use crate::{Element, N, edit::TextRun, keep::escape};
pub(crate) use layout::Equation;

pub(crate) fn math(n: N) -> Option<N> {
    match n.tag() {
        "oMath" | "oMathPara" => Some(n),
        "m" | "r" | "AlternateContent" => n
            .descendants()
            .find(|x| matches!(x.tag(), "oMathPara" | "oMath")),
        _ => None,
    }
}

pub(crate) fn rtl(n: N, paragraph: bool) -> bool {
    paragraph
        || n.descendants()
            .any(|x| x.tag() == "rtl" && !matches!(x.a("val"), "0" | "false" | "off"))
}

pub(crate) fn linear(n: N) -> String {
    fn read(n: N, out: &mut String) {
        if !n.is_element() {
            return;
        }
        let group = |out: &mut String, tag: &str| {
            out.push('{');
            read(n.child(tag), out);
            out.push('}');
        };
        match n.tag() {
            "t" => out.push_str(n.text().unwrap_or_default()),
            "f" => {
                out.push_str("\\frac");
                group(out, "num");
                group(out, "den");
            }
            "rad" => {
                out.push_str("\\sqrt");
                if n.child("deg").find("t").is_element() {
                    out.push('[');
                    read(n.child("deg"), out);
                    out.push(']');
                }
                group(out, "e");
            }
            "sSup" | "sSub" | "sSubSup" | "nary" => {
                if n.tag() == "nary" {
                    let c = n.find("chr").a("val");
                    out.push_str(if c.is_empty() { "∫" } else { c });
                } else {
                    read(n.child("e"), out);
                }
                for (tag, sign) in [("sub", '_'), ("sup", '^')] {
                    if n.child(tag).find("t").is_element() {
                        out.push(sign);
                        group(out, tag);
                    }
                }
                if n.tag() == "nary" {
                    read(n.child("e"), out);
                }
            }
            "d" => {
                out.push('(');
                read(n.child("e"), out);
                out.push(')');
            }
            _ => {
                for child in n
                    .children()
                    .filter(|c| c.is_element() && !c.tag().ends_with("Pr"))
                {
                    read(child, out);
                }
            }
        }
    }
    let mut text = String::new();
    if n.range().len() <= 32768
        && n.descendants().take(4097).count() <= 4096
        && n.descendants().all(|c| c.ancestors().take(64).count() < 64)
    {
        read(n, &mut text);
    }
    text
}

struct Parser<'a> {
    rest: &'a str,
    style: &'a str,
    nodes: usize,
}
impl Parser<'_> {
    fn take(&mut self, c: char) -> bool {
        if let Some(rest) = self.rest.strip_prefix(c) {
            self.rest = rest;
            true
        } else {
            false
        }
    }
    fn text(&self, t: &str) -> String {
        format!("<m:r>{}<m:t>{}</m:t></m:r>", self.style, escape(t))
    }
    fn atom(&mut self, depth: u32) -> Option<String> {
        self.nodes += 1;
        if depth > 28 || self.nodes > 384 {
            return None;
        }
        if self.take('{') {
            return self.sequence(depth + 1, Some('}'));
        }
        if self.take('(') {
            let inside = self.sequence(depth + 1, Some(')'))?;
            return Some(format!("<m:d><m:e>{inside}</m:e></m:d>"));
        }
        let cmd = if self.take('\\') {
            let end = self
                .rest
                .find(|c: char| !c.is_ascii_alphabetic())
                .unwrap_or(self.rest.len());
            let (name, rest) = self.rest.split_at(end);
            self.rest = rest.trim_start();
            name
        } else {
            ""
        };
        match cmd {
            "frac" | "dfrac" | "tfrac" => {
                let top = self.atom(depth + 1)?;
                let bottom = self.atom(depth + 1)?;
                Some(fraction(&top, &bottom))
            }
            "sqrt" => {
                let deg = if self.take('[') {
                    self.sequence(depth + 1, Some(']'))?
                } else {
                    String::new()
                };
                let hide = u8::from(deg.is_empty());
                let body = self.atom(depth + 1)?;
                Some(format!(
                    r#"<m:rad><m:radPr><m:degHide m:val="{hide}"/></m:radPr><m:deg>{deg}</m:deg><m:e>{body}</m:e></m:rad>"#
                ))
            }
            "" => {
                let c = self.rest.chars().next()?;
                if matches!(c, '}' | ')' | '^' | '_') {
                    return None;
                }
                let mut end = c.len_utf8();
                // Keep Arabic joining and digit order within a single math run.
                if c.is_alphanumeric() {
                    end = self
                        .rest
                        .find(|a: char| !a.is_alphanumeric())
                        .unwrap_or(self.rest.len());
                }
                let (s, rest) = self.rest.split_at(end);
                self.rest = rest;
                Some(self.text(s))
            }
            name => Some(self.text(match name {
                "alpha" => "α",
                "beta" => "β",
                "gamma" => "γ",
                "delta" => "δ",
                "epsilon" => "ε",
                "theta" => "θ",
                "lambda" => "λ",
                "mu" => "μ",
                "sigma" => "σ",
                "pi" => "π",
                "phi" => "φ",
                "omega" => "ω",
                "Delta" => "Δ",
                "sum" => "∑",
                "prod" => "∏",
                "int" => "∫",
                "infty" => "∞",
                "partial" => "∂",
                "approx" => "≈",
                "pm" => "±",
                "times" => "×",
                "div" => "÷",
                "cdot" => "·",
                "le" | "leq" => "≤",
                "ge" | "geq" => "≥",
                "neq" => "≠",
                "in" => "∈",
                "to" => "→",
                "sin" | "cos" | "tan" | "log" | "lim" | "ln" => name,
                _ => return None,
            })),
        }
    }
    fn term(&mut self, depth: u32) -> Option<String> {
        let base = self.atom(depth)?;
        let (mut sub, mut sup) = (String::new(), String::new());
        for _ in 0..2 {
            if sub.is_empty() && self.take('_') {
                sub = format!("<m:sub>{}</m:sub>", self.atom(depth + 1)?);
            } else if sup.is_empty() && self.take('^') {
                sup = format!("<m:sup>{}</m:sup>", self.atom(depth + 1)?);
            } else {
                break;
            }
        }
        let tag = match (sub.is_empty(), sup.is_empty()) {
            (true, true) => return Some(base),
            (true, false) => "sSup",
            (false, true) => "sSub",
            (false, false) => "sSubSup",
        };
        Some(format!("<m:{tag}><m:e>{base}</m:e>{sub}{sup}</m:{tag}>"))
    }
    fn sequence(&mut self, depth: u32, end: Option<char>) -> Option<String> {
        let mut xml = String::new();
        while !self.rest.is_empty() {
            if end.is_some_and(|c| self.take(c)) {
                return Some(xml);
            }
            let mut term = self.term(depth)?;
            if self.take('/') {
                term = fraction(&term, &self.term(depth)?);
            }
            xml.push_str(&term);
        }
        end.is_none().then_some(xml)
    }
}

fn fraction(num: &str, den: &str) -> String {
    format!("<m:f><m:num>{num}</m:num><m:den>{den}</m:den></m:f>")
}

fn parse(text: &str, style: &str) -> Option<String> {
    if text.trim().is_empty() || text.len() > 4096 || text.chars().any(char::is_control) {
        return None;
    }
    Parser {
        rest: text.trim(),
        style,
        nodes: 0,
    }
    .sequence(0, None)
    .filter(|s| !s.is_empty() && s.len() <= 32768)
}

impl TextRun {
    pub fn equation(text: &str, size: f32, rtl: bool) -> Option<Self> {
        parse(text, "")?;
        let mut run = Self::plain(text, size);
        run.origin.math = Some(rtl);
        Some(run)
    }
    pub fn equation_rtl(&self) -> Option<bool> {
        self.origin.math
    }
}

pub(crate) fn write(run: &TextRun, rtl: bool) -> String {
    let [r, g, b, _] = run.color;
    let size = (run.font_size * 100.).round() as u32;
    let dir = if rtl { r#"<a:rtl val="1"/>"# } else { "" };
    let style = format!(
        r#"<a:rPr sz="{size}"><a:solidFill><a:srgbClr val="{r:02X}{g:02X}{b:02X}"/></a:solidFill>{dir}</a:rPr>"#
    );
    let xml = parse(&run.text, &style)
        .unwrap_or_else(|| format!("<m:r>{style}<m:t>{}</m:t></m:r>", escape(&run.text)));
    format!(
        r#"<a14:m xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:oMathPara><m:oMath>{xml}</m:oMath></m:oMathPara></a14:m>"#
    )
}
