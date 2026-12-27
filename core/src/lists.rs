// SPDX-License-Identifier: MPL-2.0
//! Lists: the sign or the number before a line, how deep it stands, and how a
//! file says that.
use crate::{Element, N, keep::Patch, number};
use std::{borrow::Cow, fmt::Write as _};

mod clip;
mod edit;
pub use clip::{ForeignLine, copied, in_html, put_in, same_words};
pub(crate) use clip::{html_of, labels, text_of};
pub use edit::{begin_at, bullets, deeper, end_item, numbers, toggle};

/// One level deeper, as PowerPoint has it: half an inch.
const STEP: i32 = 457_200;
const DEEPEST: u8 = 8;
/// Four times as far as a slide can be wide.
const FURTHEST: i32 = 51_206_400;
const KINDS: [&str; 4] = ["buNone", "buAutoNum", "buChar", "buBlip"];

/// All the ways of counting that the format has.
const SCHEMES: [&str; 41] = [
    "alphaLcParenBoth",
    "alphaUcParenBoth",
    "alphaLcParenR",
    "alphaUcParenR",
    "alphaLcPeriod",
    "alphaUcPeriod",
    "arabicParenBoth",
    "arabicParenR",
    "arabicPeriod",
    "arabicPlain",
    "romanLcParenBoth",
    "romanUcParenBoth",
    "romanLcParenR",
    "romanUcParenR",
    "romanLcPeriod",
    "romanUcPeriod",
    "circleNumDbPlain",
    "circleNumWdBlackPlain",
    "circleNumWdWhitePlain",
    "arabicDbPeriod",
    "arabicDbPlain",
    "ea1ChsPeriod",
    "ea1ChsPlain",
    "ea1ChtPeriod",
    "ea1ChtPlain",
    "ea1JpnChsDbPeriod",
    "ea1JpnKorPlain",
    "ea1JpnKorPeriod",
    "arabic1Minus",
    "arabic2Minus",
    "hebrew2Minus",
    "thaiAlphaPeriod",
    "thaiAlphaParenR",
    "thaiAlphaParenBoth",
    "thaiNumPeriod",
    "thaiNumParenR",
    "thaiNumParenBoth",
    "hindiAlphaPeriod",
    "hindiNumPeriod",
    "hindiNumParenR",
    "hindiAlpha1Period",
];

/// A way of counting that the format has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Scheme(u8);

impl Scheme {
    pub fn find(name: &str) -> Option<Self> {
        let at = SCHEMES.iter().position(|known| *known == name)?;
        u8::try_from(at).ok().map(Self)
    }

    pub fn name(self) -> &'static str {
        SCHEMES[usize::from(self.0)]
    }
}

/// What stands before a line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    None,
    Sign(char),
    /// A number, and the one the list starts with if the file says it.
    Number(Scheme, Option<u16>),
    /// Something this editor does not offer, like a picture. It stays.
    Other,
}

/// What a level looks like when a line says nothing about it: its mark, and
/// how far the text and its first line are from the side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Style {
    mark: Mark,
    place: (i32, i32),
}

/// The place of a line in a list, or outside of one.
#[derive(Debug, Clone, Copy)]
pub struct ListItem {
    mark: Mark,
    level: u8,
    /// The line says its mark itself, and does not have that of its level.
    own: bool,
    /// How far the text and its first line are from the side, if the line
    /// says that itself.
    place: Option<(i32, i32)>,
    /// Distance from the trailing edge of the paragraph, in EMU.
    pub after: i32,
    styles: [Style; 9],
}

/// Two are the same when people see the same, also in how far they are from
/// the side. Where that is said in the file makes no difference.
impl PartialEq for ListItem {
    fn eq(&self, other: &Self) -> bool {
        self.after == other.after
            && (self.mark, self.level, self.place()) == (other.mark, other.level, other.place())
    }
}

impl Default for ListItem {
    fn default() -> Self {
        let mut styles = [Style {
            mark: Mark::None,
            place: (0, 0),
        }; 9];
        for (style, level) in styles.iter_mut().zip(0..) {
            style.place.0 = level * STEP;
        }
        Self {
            mark: Mark::None,
            level: 0,
            own: false,
            place: None,
            after: 0,
            styles,
        }
    }
}

/// How far a mark is from its text. PowerPoint has more for larger letters.
fn gap(mark: Mark, size: f32) -> i32 {
    let step = [20., 24., 32.].iter().filter(|most| size > **most).count();
    match mark {
        Mark::Number(..) => [342_900, 457_200, 514_350, 742_950][step],
        _ => [285_750, 342_900, 457_200, 571_500][step],
    }
}

impl ListItem {
    /// The usual bullet.
    pub fn bullet(size: f32) -> Self {
        let mut item = Self::default();
        item.set(Mark::Sign('•'), size);
        item
    }

    pub fn mark(&self) -> Mark {
        self.mark
    }

    /// How deep the line is, from 0 to 8.
    pub fn level(&self) -> u8 {
        self.level
    }

    /// Whether the line has the mark of its level.
    pub(crate) fn inherits(&self) -> bool {
        !self.own
    }

    /// Whether something stands before the line.
    pub fn shows(&self) -> bool {
        self.mark != Mark::None
    }

    /// How far the text is from the side, and its first line from the rest,
    /// in EMU: 360000 to a centimeter. A first line that hangs out is negative.
    pub fn place(&self) -> (i32, i32) {
        self.place
            .unwrap_or(self.styles[usize::from(self.level)].place)
    }

    /// Put the text this far from the side. Its first line stays in the box.
    pub fn indent(&mut self, text: i32) {
        let text = text.clamp(0, FURTHEST);
        self.place = Some((text, self.place().1.max(-text)));
    }

    /// Put the first line this far from the rest. When it hangs out, the rest
    /// makes room for it.
    pub fn indent_first(&mut self, first: i32) {
        let first = first.clamp(-FURTHEST, FURTHEST);
        self.place = Some((self.place().0.max(-first), first));
    }

    /// Give the line another mark. What is written in letters of this size
    /// gets room for it, unless it has some.
    pub fn set(&mut self, mark: Mark, size: f32) {
        if mark == self.mark {
            return;
        }
        let (text, first) = self.place();
        let numbered = |mark| matches!(mark, Mark::Number(..));
        let inherits = self.place.is_none() && !(numbered(mark) && !numbered(self.mark));
        self.mark = mark;
        self.own = true;
        if mark == Mark::None {
            if first < 0 {
                self.place = Some(((text + first).max(0), 0));
            }
            return;
        }
        let gap = gap(mark, size);
        if first >= 0 {
            self.place = Some((text + gap, -gap));
        } else if !inherits && -first < gap {
            self.place = Some((text + first + gap, -gap));
        }
    }

    /// Give the line the mark of its level again. False when that has none.
    pub fn as_level(&mut self) -> bool {
        let mark = self.styles[usize::from(self.level)].mark;
        if !matches!(mark, Mark::Sign(_) | Mark::Other) {
            return false;
        }
        self.mark = mark;
        self.own = false;
        self.place = None;
        true
    }

    /// Put the line on another level. A mark of its own stays.
    pub fn set_level(&mut self, level: u8) {
        let level = level.min(DEEPEST);
        let by = i32::from(level) - i32::from(self.level);
        if let Some((text, first)) = &mut self.place {
            *text = (*text + by * STEP).max(-*first).max(0);
        }
        self.level = level;
        if !self.own {
            self.mark = self.styles[usize::from(level)].mark;
        }
    }
}

// Reading.

/// What a list looks like where a text gets its looks from: for each level the
/// places that are asked, the closest first.
pub(crate) fn styles<'a>(props: impl Fn(usize) -> Vec<N<'a>>, rtl: bool) -> [Style; 9] {
    let mut styles = ListItem::default().styles;
    for (level, style) in styles.iter_mut().enumerate() {
        let props = props(level);
        style.mark = mark_of(&props);
        style.place = (
            length(&props, sides(rtl).0).unwrap_or(style.place.0),
            length(&props, "indent").unwrap_or(0),
        );
    }
    styles
}

fn length(props: &[N], name: &str) -> Option<i32> {
    let value = props.iter().map(|n| n.a(name)).find(|v| !v.is_empty())?;
    let most = FURTHEST as f32;
    Some(number(value, 0.).clamp(-most, most) as i32)
}

fn kind_of<'a>(n: &N<'a>) -> Option<N<'a>> {
    n.children().find(|c| KINDS.contains(&c.tag()))
}

fn font_of<'a>(props: &[N<'a>]) -> &'a str {
    let font = props.iter().map(|n| n.child("buFont"));
    font.map(|n| n.a("typeface"))
        .find(|name| !name.is_empty())
        .unwrap_or("")
}

pub(crate) fn bullet_font(props: &[N], theme: &crate::paint::Theme) -> Option<std::sync::Arc<str>> {
    let kind = props.iter().find_map(kind_of)?;
    let face = font_of(props);
    // mark_xml writes the major Latin theme face for automatic numbering
    // when a copied paragraph can no longer inherit its list style.
    // It is the default, not a separate font requested by the author.
    if kind.tag() == "buAutoNum" && face == "+mj-lt" {
        return None;
    }
    let name = theme.typeface(face);
    if name.is_empty() || name.len() > 128 || name.chars().any(char::is_control) {
        return None;
    }
    match kind.tag() {
        "buChar" if !crate::fonts::symbols::covered(name, kind.a("char")) => Some(name.into()),
        "buAutoNum" => Some(name.into()),
        _ => None,
    }
}

fn mark_of(props: &[N]) -> Mark {
    let Some(kind) = props.iter().find_map(kind_of) else {
        return Mark::None;
    };
    match kind.tag() {
        "buNone" => Mark::None,
        "buAutoNum" => {
            let start = kind.a("startAt").parse().ok();
            let start = start.filter(|at| (1..=32_767).contains(at));
            match Scheme::find(kind.a("type")) {
                Some(scheme) => Mark::Number(scheme, start),
                None => Mark::Other,
            }
        }
        "buChar" => sign_of(kind.a("char"), font_of(props)),
        _ => Mark::Other,
    }
}

/// Whether something stands before a line with this look.
pub(crate) fn has_mark(props: &[N]) -> bool {
    mark_of(props) != Mark::None
}

/// The signs that are offered, and how PowerPoint writes them.
const SIGNS: [(char, &str, char); 6] = [
    ('•', "Arial", '•'),
    ('○', "Courier New", 'o'),
    ('▪', "Wingdings", '§'),
    ('✓', "Wingdings", 'ü'),
    ('➢', "Wingdings", 'Ø'),
    ('–', "Arial", '–'),
];

fn symbols(font: &str) -> bool {
    font == "Symbol" || font.starts_with("Wingdings") || font == "Webdings"
}

fn sign_of(text: &str, font: &str) -> Mark {
    let mut letters = text.chars();
    let (Some(c), None) = (letters.next(), letters.next()) else {
        return Mark::Other;
    };
    // Fonts of symbols are also asked in a place of their own.
    let code = match c {
        '\u{f020}'..='\u{f0ff}' if symbols(font) => char::from_u32(c as u32 - 0xf000).unwrap_or(c),
        c => c,
    };
    let known = SIGNS
        .iter()
        .find(|(_, of, sign)| *of == font && *sign == code);
    match known {
        Some((sign, ..)) => Mark::Sign(*sign),
        None if symbols(font) || c.is_control() => Mark::Other,
        None => Mark::Sign(c),
    }
}

/// The place of a paragraph in a list. `props` are the places its look comes
/// from, its own first.
pub(crate) fn read(props: &[N], styles: &[Style; 9], rtl: bool) -> ListItem {
    let own = &props[..1];
    let level = own[0].num("lvl", 0.).clamp(0., f32::from(DEEPEST)) as u8;
    let (start, end) = sides(rtl);
    let text = length(own, start);
    let first = length(own, "indent");
    let there = styles[usize::from(level)].place;
    let place = if text.is_none() && first.is_none() {
        None
    } else {
        Some((text.unwrap_or(there.0), first.unwrap_or(there.1)))
    };
    ListItem {
        mark: mark_of(props),
        level,
        own: kind_of(&own[0]).is_some(),
        place,
        after: length(props, end).unwrap_or(0),
        styles: *styles,
    }
}

// Drawing.

/// A sign of a file as it is drawn.
pub(crate) fn sign_label<'a>(text: &'a str, font: &str) -> Cow<'a, str> {
    if let Mark::Sign(sign) = sign_of(text, font)
        && symbols(font)
    {
        return Cow::Owned(sign.to_string());
    }
    if (text, font) == ("o", "Courier New") {
        return Cow::Borrowed("○");
    }
    crate::fonts::symbols::display(font, text)
}

/// The clipboard supports only the signs offered by the list menu.
fn clipboard_sign(text: &str) -> char {
    let code = text.chars().next().map_or(0, |c| (c as u32) & 255);
    match code {
        252 | 254 => '✓',
        216 | 232 => '➢',
        167 => '▪',
        111 | 161 => '○',
        224 => '→',
        _ => '•',
    }
}

fn letters(mut count: u32, first: u8) -> String {
    let mut out = String::new();
    while count > 0 {
        count -= 1;
        out.insert(0, char::from(first + (count % 26) as u8));
        count /= 26;
    }
    out
}

fn roman(mut count: u32) -> String {
    const PARTS: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for (value, sign) in PARTS {
        while count >= value {
            out.push_str(sign);
            count -= value;
        }
    }
    out
}

const ALPHABET: &str = "أبتثجحخدذرزسشصضطظعغفقكلمنهوي";
const ABJAD: &str = "أبجدهوزحطيكلمنسعفصقرشتثخذضظغ";

/// A number as it is drawn, for a scheme of a file.
pub(crate) fn number_label(scheme: &str, count: u32) -> String {
    let digits = |zero: u32| {
        let digits = count.to_string();
        let digits = digits.chars().filter_map(|c| c.to_digit(10));
        digits.filter_map(|d| char::from_u32(zero + d)).collect()
    };
    let letter = |of: &str| {
        let at = count.saturating_sub(1) as usize % 28;
        of.chars().nth(at).map_or(String::new(), String::from)
    };
    let text: String = if scheme.starts_with("alphaUc") {
        letters(count, b'A')
    } else if scheme.starts_with("alpha") {
        letters(count, b'a')
    } else if scheme.starts_with("romanUc") && count <= 3999 {
        roman(count)
    } else if scheme.starts_with("roman") && count <= 3999 {
        roman(count).to_ascii_lowercase()
    } else if scheme.starts_with("arabicDb") {
        digits(0xff10)
    } else if scheme.starts_with("hindiNum") {
        digits(0x966)
    } else if scheme.starts_with("thaiNum") {
        digits(0xe50)
    } else if scheme == "arabic1Minus" {
        letter(ALPHABET)
    } else if scheme == "arabic2Minus" {
        letter(ABJAD)
    } else {
        count.to_string()
    };
    match scheme {
        "arabicDbPeriod" => format!("{text}． "),
        "arabicPlain" | "arabicDbPlain" => format!("{text} "),
        s if s.ends_with("ParenBoth") => format!("({text}) "),
        s if s.ends_with("ParenR") => format!("{text}) "),
        s if s.ends_with("Minus") => format!("{text}- "),
        _ => format!("{text}. "),
    }
}

/// The numbers of a list, level by level.
#[derive(Default, Clone, Copy)]
pub(crate) struct Counts<'a>([Count<'a>; 9]);

#[derive(Default, Clone, Copy)]
struct Count<'a> {
    count: u32,
    scheme: &'a str,
    start: Option<u32>,
}

impl<'a> Counts<'a> {
    /// A line on this level: what is deeper starts again after it.
    pub(crate) fn line(&mut self, level: usize) {
        self.0[level + 1..].fill(Count::default());
    }

    /// The line has no number, so that the next one starts again.
    pub(crate) fn stop(&mut self, level: usize) {
        self.0[level] = Count::default();
    }

    pub(crate) fn next(&mut self, level: usize, scheme: &'a str, start: Option<u32>) -> u32 {
        let now = &mut self.0[level];
        if now.count == 0 || now.scheme != scheme || (start.is_some() && start != now.start) {
            *now = Count {
                count: start.unwrap_or(1),
                scheme,
                start,
            };
        } else {
            now.count = now.count.saturating_add(1);
        }
        now.count
    }
}

// Writing.

fn mark_xml(mark: Mark) -> String {
    let sign = |c: char| match SIGNS.iter().find(|(sign, ..)| *sign == c) {
        Some(('•', font, _)) => {
            format!(r#"<a:buFont typeface="{font}"/><a:buChar char="&#x2022;"/>"#)
        }
        Some((_, font @ "Wingdings", c)) => format!(
            r#"<a:buFont typeface="{font}" pitchFamily="2" charset="2"/><a:buChar char="{c}"/>"#
        ),
        Some((_, font, c)) => format!(r#"<a:buFont typeface="{font}"/><a:buChar char="{c}"/>"#),
        None => {
            let c = crate::keep::escape(&c.to_string());
            format!(r#"<a:buFontTx/><a:buChar char="{c}"/>"#)
        }
    };
    match mark {
        Mark::None => "<a:buNone/>".into(),
        Mark::Sign(c) => sign(c),
        Mark::Other => sign('•'),
        Mark::Number(scheme, start) => {
            let start = start.map_or(String::new(), |at| format!(r#" startAt="{at}""#));
            format!(
                r#"<a:buFont typeface="+mj-lt"/><a:buAutoNum type="{}"{start}/>"#,
                scheme.name()
            )
        }
    }
}

/// The level and the place of a line that gets nothing from a layout, for the
/// start tag of its properties.
pub(crate) fn whole_attributes(item: &ListItem, rtl: bool) -> String {
    let mut out = String::new();
    let (start, end) = sides(rtl);
    let (text, first) = item.place();
    if (text, first) != (0, 0) {
        let _ = write!(out, r#" {start}="{text}" indent="{first}""#);
    }
    if item.after != 0 {
        let _ = write!(out, r#" {end}="{}""#, item.after);
    }
    if item.level > 0 {
        let _ = write!(out, r#" lvl="{}""#, item.level);
    }
    out
}

/// The mark of a line that gets nothing from a layout.
pub(crate) fn whole_mark(item: &ListItem) -> String {
    mark_xml(item.mark)
}

/// Whether a file that is made again says the same with this element of a
/// paragraph's properties.
pub(crate) fn is_written(n: N) -> bool {
    let Some(pr) = n.parent().filter(|p| p.tag() == "pPr") else {
        return false;
    };
    let mark = mark_of(&[pr]);
    match n.tag() {
        "buNone" => true,
        "buChar" | "buAutoNum" => mark != Mark::Other,
        "buFont" => match mark {
            Mark::Sign(c) => {
                SIGNS.iter().any(|(sign, ..)| *sign == c)
                    || matches!(n.a("typeface"), "+mj-lt" | "+mn-lt")
            }
            Mark::Number(..) => matches!(n.a("typeface"), "+mj-lt" | "+mn-lt" | "Arial"),
            Mark::None => true,
            Mark::Other => false,
        },
        "buFontTx" => true,
        _ => false,
    }
}

fn sides(rtl: bool) -> (&'static str, &'static str) {
    if rtl {
        ("marR", "marL")
    } else {
        ("marL", "marR")
    }
}

/// What changes in the properties of a line that was in the file: attributes
/// to set or to take away, and a new mark.
struct Changes {
    attributes: Vec<(&'static str, Option<String>)>,
    /// What to write in place of the mark that is there. None leaves it.
    mark: Option<String>,
}

impl Changes {
    /// `spell`: the line says all of its look, as it loses its layout. `said`:
    /// it has a mark in the file. The direction gives RTL and whether it changed.
    fn new(
        now: &ListItem,
        was: &ListItem,
        spell: bool,
        direction: (bool, bool),
        said: bool,
    ) -> Self {
        let mut attributes = vec![];
        if now.level != was.level {
            let level = (now.level > 0).then(|| now.level.to_string());
            attributes.push(("lvl", level));
        }
        let (rtl, turned) = direction;
        let (start, end) = sides(rtl);
        let (text, first) = now.place();
        let (old_text, old_first) = was.place();
        let reset = now.place != was.place && (now.place.is_none() || now.level != was.level);
        if turned || (spell && text != 0) || reset || text != old_text {
            let keep = turned || spell || now.place.is_some();
            attributes.push((start, keep.then(|| text.to_string())));
        }
        if turned || now.after != was.after || (spell && now.after != 0) {
            attributes.push((end, Some(now.after.to_string())));
        }
        if reset || first != old_first || (spell && first != 0) {
            attributes.push((
                "indent",
                (spell || now.place.is_some()).then(|| first.to_string()),
            ));
        }
        let mark = if (now.mark, now.own) != (was.mark, was.own) {
            let own = now.own || (spell && now.mark != Mark::Other);
            Some(if own {
                mark_xml(now.mark)
            } else {
                String::new()
            })
        } else {
            // Spelled out, its own mark stays. One the editor does not know is
            // in the styles that go along with the text.
            (spell && !said && now.mark != Mark::Other).then(|| mark_xml(now.mark))
        };
        Self { attributes, mark }
    }
}

/// Change the list of a line that has properties in the file. Everything the
/// editor does not know in them stays.
pub(crate) fn patch(
    patch: &mut Patch,
    pr: N,
    now: &ListItem,
    was: &ListItem,
    spell: bool,
    direction: (bool, bool),
) {
    let changes = Changes::new(now, was, spell, direction, kind_of(&pr).is_some());
    for (name, value) in &changes.attributes {
        patch.attr(pr, name, value.as_deref());
    }
    // Only the number to start at: its font stays.
    if let (Mark::Number(one, start), Mark::Number(other, _)) = (now.mark, was.mark)
        && one == other
        && now.own
        && let Some(kind) = kind_of(&pr)
        && changes.mark.is_some()
    {
        let start = start.map(|start| start.to_string());
        patch.attr(kind, "startAt", start.as_deref());
        return;
    }
    if let Some(mark) = changes.mark {
        let old = |n: &N| KINDS.contains(&n.tag()) || matches!(n.tag(), "buFont" | "buFontTx");
        for n in pr.children().filter(old) {
            patch.remove(n);
        }
        if !mark.is_empty() {
            patch.insert(pr, &["tabLst", "defRPr", "extLst"], &mark);
        }
    }
}

/// The same for a line without properties: what goes into the start tag, and
/// what goes into the element.
pub(crate) fn fresh(
    now: &ListItem,
    was: &ListItem,
    spell: bool,
    direction: (bool, bool),
) -> (String, String) {
    let changes = Changes::new(now, was, spell, direction, false);
    let mut attributes = String::new();
    for (name, value) in changes.attributes {
        if let Some(value) = value {
            let _ = write!(attributes, r#" {name}="{value}""#);
        }
    }
    (attributes, changes.mark.unwrap_or_default())
}
