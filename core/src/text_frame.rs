// SPDX-License-Identifier: MPL-2.0
//! How text stands in its box: the margins, the position, the fit, the columns
//! and the direction (`a:bodyPr`).
use crate::{Box2, Element, N, keep::Patch, number, ppt::attr};

/// Where the text stands between the top and the bottom of its box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Anchor {
    #[default]
    Top,
    Middle,
    Bottom,
    /// From the top to the bottom. It is drawn from the top.
    Spread,
}

/// What happens when the text does not fit in its box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fit {
    /// It goes on outside.
    #[default]
    Overflow,
    /// It gets smaller. How much smaller its letters and the space between its
    /// lines are now, in thousandths of a percent.
    Shrink { scale: i32, less: i32 },
    /// The box is as high as its text.
    Grow,
}

impl Fit {
    /// Smaller text that still has its full size.
    pub const SHRINK: Self = Self::Shrink {
        scale: 100_000,
        less: 0,
    };

    pub fn shrinks(self) -> bool {
        matches!(self, Self::Shrink { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Turn {
    #[default]
    None,
    Clockwise,
    Counter,
    /// Another way to stand upright, which the file keeps.
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextFrame {
    /// The left, the top, the right and the bottom one, in EMU.
    pub margins: [i32; 4],
    pub anchor: Anchor,
    pub fit: Fit,
    /// Lines end at the side of the box.
    pub wrap: bool,
    pub columns: u8,
    /// Between the columns, in EMU.
    pub gap: i32,
    /// The first column is on the right.
    pub columns_rtl: bool,
    pub turn: Turn,
}

impl Default for TextFrame {
    fn default() -> Self {
        Self {
            margins: [91_440, 45_720, 91_440, 45_720],
            anchor: Anchor::Top,
            fit: Fit::Overflow,
            wrap: true,
            columns: 1,
            gap: 0,
            columns_rtl: false,
            turn: Turn::None,
        }
    }
}

const FITS: [&str; 3] = ["noAutofit", "normAutofit", "spAutoFit"];
/// What comes after them.
const AFTER_FIT: &[&str] = &["scene3d", "sp3d", "flatTx", "extLst"];
/// The most that is kept: 22 inches, as far as PowerPoint puts a text.
pub const FURTHEST: i32 = 20_116_800;

/// The names of the attributes that say what is in a frame.
type Attributes = [(&'static str, String); 10];

impl TextFrame {
    /// From the `bodyPr` of an object, its layout and its master.
    pub(crate) fn read(frames: &[N]) -> Self {
        let emu = |name, usual: i32| {
            let value = number(attr(frames, name), usual as f32);
            (value as i32).clamp(-FURTHEST, FURTHEST)
        };
        let usual = Self::default();
        let fit = frames
            .iter()
            .find_map(|n| n.children().find(|n| FITS.contains(&n.tag())));
        Self {
            margins: [
                emu("lIns", usual.margins[0]),
                emu("tIns", usual.margins[1]),
                emu("rIns", usual.margins[2]),
                emu("bIns", usual.margins[3]),
            ],
            anchor: match attr(frames, "anchor") {
                "ctr" => Anchor::Middle,
                "b" => Anchor::Bottom,
                "just" | "dist" => Anchor::Spread,
                _ => Anchor::Top,
            },
            fit: match fit {
                Some(n) if n.tag() == "normAutofit" => Fit::Shrink {
                    scale: n.num("fontScale", 100_000.) as i32,
                    less: n.num("lnSpcReduction", 0.) as i32,
                },
                Some(n) if n.tag() == "spAutoFit" => Fit::Grow,
                _ => Fit::Overflow,
            },
            wrap: attr(frames, "wrap") != "none",
            columns: number(attr(frames, "numCol"), 1.).clamp(1., 16.) as u8,
            gap: emu("spcCol", 0).max(0),
            columns_rtl: matches!(attr(frames, "rtlCol"), "1" | "true"),
            turn: match attr(frames, "vert") {
                "" | "horz" => Turn::None,
                "vert" => Turn::Clockwise,
                "vert270" => Turn::Counter,
                _ => Turn::Other,
            },
        }
    }

    fn attributes(&self) -> Attributes {
        let [left, top, right, bottom] = self.margins.map(|emu| emu.to_string());
        let anchor = match self.anchor {
            // Office has no word for text from the top to the bottom, and would
            // repair a file with one. It looks like this one here.
            Anchor::Top | Anchor::Spread => "t",
            Anchor::Middle => "ctr",
            Anchor::Bottom => "b",
        };
        let turn = match self.turn {
            Turn::None | Turn::Other => "horz",
            Turn::Clockwise => "vert",
            Turn::Counter => "vert270",
        };
        [
            ("vert", turn.into()),
            ("wrap", if self.wrap { "square" } else { "none" }.into()),
            ("lIns", left),
            ("tIns", top),
            ("rIns", right),
            ("bIns", bottom),
            ("numCol", self.columns.to_string()),
            ("spcCol", self.gap.to_string()),
            ("rtlCol", if self.columns_rtl { "1" } else { "0" }.into()),
            ("anchor", anchor.into()),
        ]
    }

    fn fit_xml(&self) -> String {
        match self.fit {
            Fit::Overflow => "<a:noAutofit/>".into(),
            Fit::Grow => "<a:spAutoFit/>".into(),
            Fit::Shrink { scale, less } => {
                let mut out = String::from("<a:normAutofit");
                if scale != 100_000 {
                    out.push_str(&format!(r#" fontScale="{scale}""#));
                }
                if less != 0 {
                    out.push_str(&format!(r#" lnSpcReduction="{less}""#));
                }
                out + "/>"
            }
        }
    }

    /// What is another one than in `was`.
    pub(crate) fn changes(&self, was: &Self) -> (Vec<(&'static str, String)>, Option<String>) {
        let pairs = self.attributes().into_iter().zip(was.attributes());
        // Some ways to stand have no name here, but they are others.
        let differs = |name| match name {
            "vert" => self.turn != was.turn,
            "anchor" => self.anchor != was.anchor,
            _ => false,
        };
        let changed = pairs.filter(|(now, was)| now != was || differs(now.0));
        (
            changed.map(|(now, _)| now).collect(),
            (self.fit != was.fit).then(|| self.fit_xml()),
        )
    }

    /// As the `bodyPr` of new text.
    pub(crate) fn xml(&self) -> String {
        let mut out = String::from("<a:bodyPr");
        if self.wrap {
            out.push_str(r#" wrap="square""#);
        }
        self.write(&Self::default(), out)
    }

    /// As the first `bodyPr` of a title or list, which has the rest from its
    /// layout.
    pub(crate) fn xml_over(&self, layout: &Self) -> String {
        self.write(layout, "<a:bodyPr".into())
    }

    fn write(&self, was: &Self, mut out: String) -> String {
        let (changed, fit) = self.changes(was);
        for (name, value) in changed {
            out.push_str(&format!(r#" {name}="{value}""#));
        }
        match fit {
            Some(fit) => out + ">" + &fit + "</a:bodyPr>",
            None => out + "/>",
        }
    }

    /// Write what is changed into the `bodyPr` of a file.
    pub(crate) fn patch(&self, was: &Self, patch: &mut Patch, n: N) {
        let (changed, fit) = self.changes(was);
        for (name, value) in changed {
            patch.attr(n, name, Some(&value));
        }
        if let Some(fit) = fit {
            match n.children().find(|n| FITS.contains(&n.tag())) {
                Some(old) => patch.replace(old.range(), fit),
                None => patch.insert(n, AFTER_FIT, &fit),
            }
        }
    }

    /// Where the text is in a box, in pixels. Text that goes up or down is
    /// laid out before it is turned about the middle of this.
    pub(crate) fn area(&self, b: Box2) -> Box2 {
        let [left, top, right, bottom] = self.margins.map(|emu| emu as f32 / 9525.);
        let area = Box2::new(
            b.x + left,
            b.y + top,
            b.w - left - right,
            b.h - top - bottom,
        );
        if !self.lies() {
            return area;
        }
        let (cx, cy) = area.center();
        Box2::new(cx - area.h / 2., cy - area.w / 2., area.h, area.w)
    }

    /// The lines go up or down.
    pub(crate) fn lies(&self) -> bool {
        matches!(self.turn, Turn::Clockwise | Turn::Counter)
    }

    /// Whether PowerPoint takes it.
    pub(crate) fn valid(&self) -> bool {
        self.margins
            .iter()
            .all(|emu| (-FURTHEST..=FURTHEST).contains(emu))
            && (0..=FURTHEST).contains(&self.gap)
            && (1..=16).contains(&self.columns)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roxmltree::Document;

    const NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

    fn read(xml: &str) -> TextFrame {
        let xml = xml.replacen("<a:bodyPr", &format!(r#"<a:bodyPr xmlns:a="{NS}""#), 1);
        let doc = Document::parse(&xml).unwrap();
        TextFrame::read(&[doc.root_element()])
    }

    #[test]
    fn what_is_written_is_read_again() {
        assert_eq!(
            TextFrame::default().xml(),
            r#"<a:bodyPr wrap="square"/>"#,
            "as it always was"
        );
        assert_eq!(read("<a:bodyPr/>"), TextFrame::default());
        let all = TextFrame {
            margins: [0, 1, 2, 3],
            anchor: Anchor::Bottom,
            fit: Fit::Shrink {
                scale: 92_500,
                less: 10_000,
            },
            wrap: false,
            columns: 3,
            gap: 360_000,
            columns_rtl: true,
            turn: Turn::Counter,
        };
        assert_eq!(read(&all.xml()), all);
        // Office would repair a file that says it another way.
        let spread = TextFrame {
            anchor: Anchor::Spread,
            ..Default::default()
        };
        assert_eq!(spread.xml(), r#"<a:bodyPr wrap="square" anchor="t"/>"#);
        let top = TextFrame::default();
        assert_eq!(top.xml_over(&spread), r#"<a:bodyPr anchor="t"/>"#);
        for fit in [Fit::Grow, Fit::SHRINK] {
            let frame = TextFrame { fit, ..all };
            assert_eq!(read(&frame.xml()), frame);
        }
    }

    #[test]
    fn only_what_changed_is_written_into_a_file() {
        let old = format!(
            r#"<a:bodyPr xmlns:a="{NS}" rot="0" lIns="5" anchor="dist" anchorCtr="1"><a:prstTxWarp prst="textNoShape"/><a:flatTx/></a:bodyPr>"#
        );
        let doc = Document::parse(&old).unwrap();
        let was = TextFrame::read(&[doc.root_element()]);
        let now = TextFrame {
            columns: 2,
            fit: Fit::Grow,
            ..was
        };
        assert_eq!(
            now.xml_over(&was),
            r#"<a:bodyPr numCol="2"><a:spAutoFit/></a:bodyPr>"#
        );
        let mut patch = Patch::new(&old);
        now.patch(&was, &mut patch, doc.root_element());
        let new = patch.finish(doc.root_element().range());
        assert!(new.contains(r#"numCol="2""#), "{new}");
        assert!(
            new.contains(r#"<a:prstTxWarp prst="textNoShape"/><a:spAutoFit/><a:flatTx/>"#),
            "{new}"
        );
        for kept in [
            r#"rot="0""#,
            r#"lIns="5""#,
            r#"anchor="dist""#,
            r#"anchorCtr="1""#,
        ] {
            assert!(new.contains(kept), "{kept} {new}");
        }
        assert!(!new.contains("wrap=") && !new.contains("tIns="), "{new}");
    }
}
