// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::keep::escape;
use std::fmt::Write;

const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const SHEET: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
pub(super) fn column(i: usize) -> char {
    (b'A' + i as u8) as char
}

fn reference(
    out: &mut String,
    tag: &str,
    numeric: bool,
    col: usize,
    start: usize,
    values: &[String],
) {
    let ty = if numeric { "num" } else { "str" };
    let c = column(col);
    let end = start + values.len() - 1;
    write!(out, "<c:{tag}><c:{ty}Ref><c:f>Sheet1!${c}${start}").unwrap();
    if end != start {
        write!(out, ":${c}${end}").unwrap()
    }
    write!(out, "</c:f><c:{ty}Cache>").unwrap();
    if numeric {
        out.push_str("<c:formatCode>General</c:formatCode>")
    }
    write!(out, r#"<c:ptCount val="{}"/>"#, values.len()).unwrap();
    for (i, v) in values.iter().enumerate() {
        write!(out, r#"<c:pt idx="{i}"><c:v>{}</c:v></c:pt>"#, escape(v)).unwrap()
    }
    write!(out, "</c:{ty}Cache></c:{ty}Ref></c:{tag}>").unwrap();
}
fn title(text: &str, rtl: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    format!(
        r#"<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr rtl="{}"/><a:r><a:t>{}</a:t></a:r></a:p></c:rich></c:tx></c:title>"#,
        u8::from(rtl),
        escape(text)
    )
}
pub(super) fn fill([r, g, b, _]: Color) -> String {
    format!(r#"<a:solidFill><a:srgbClr val="{r:02X}{g:02X}{b:02X}"/></a:solidFill>"#)
}
impl Chart {
    pub(crate) fn office_xml(&self) -> String {
        let mut s = format!(
            r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="{REL}"><c:chart>{}<c:autoTitleDeleted val="{}"/><c:plotArea><c:layout/>"#,
            title(&self.title, self.rtl),
            u8::from(self.title.is_empty())
        );
        let groups = self.groups();
        for group in &groups {
            self.plot_xml(&mut s, group);
        }
        // Every pair of axes takes its direction from what is drawn on it.
        for second in [false, true] {
            if let Some(group) = groups.iter().find(|g| g.second == second) {
                self.axes_xml(&mut s, group);
            }
        }
        s.push_str("</c:plotArea>");
        if self.legend {
            s.push_str(r#"<c:legend><c:legendPos val="b"/><c:layout/></c:legend>"#)
        }
        s.push_str(r#"<c:plotVisOnly val="1"/></c:chart><c:externalData r:id="rId1"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>"#);
        s
    }

    fn plot_xml(&self, s: &mut String, group: &Group) {
        use Kind::*;
        let kind = group.kind;
        let pie = matches!(kind, Pie | Doughnut);
        let tag = match kind {
            Column | Bar | Waterfall | Funnel => "barChart",
            Line => "lineChart",
            Area => "areaChart",
            Scatter => "scatterChart",
            Pie | Treemap => "pieChart",
            Doughnut => "doughnutChart",
        };
        let bars = matches!(kind, Column | Bar);
        let stacked = self.stacks(kind);
        write!(s, "<c:{tag}>").unwrap();
        if bars {
            write!(
                s,
                r#"<c:barDir val="{}"/>"#,
                if kind == Bar { "bar" } else { "col" }
            )
            .unwrap()
        }
        if kind == Scatter {
            s.push_str(r#"<c:scatterStyle val="marker"/>"#)
        } else if pie {
            s.push_str(r#"<c:varyColors val="1"/>"#)
        } else {
            let grouping = if stacked {
                if self.percent {
                    "percentStacked"
                } else {
                    "stacked"
                }
            } else if bars {
                "clustered"
            } else {
                "standard"
            };
            write!(s, r#"<c:grouping val="{grouping}"/>"#).unwrap()
        }
        for &i in &group.series {
            let series = &self.series[i];
            write!(s, r#"<c:ser><c:idx val="{i}"/><c:order val="{i}"/>"#).unwrap();
            reference(s, "tx", false, i + 1, 1, std::slice::from_ref(&series.name));
            let color = fill(series.color);
            if kind == Line {
                write!(s, "<c:spPr><a:ln>{color}</a:ln></c:spPr>").unwrap()
            } else if kind == Scatter {
                write!(s,r#"<c:spPr><a:ln><a:noFill/></a:ln></c:spPr><c:marker><c:symbol val="circle"/><c:spPr>{color}</c:spPr></c:marker>"#).unwrap()
            } else if !pie {
                write!(s, "<c:spPr>{color}</c:spPr>").unwrap()
            }
            if pie {
                for (j, c) in self.slices.iter().take(self.categories.len()).enumerate() {
                    write!(
                        s,
                        r#"<c:dPt><c:idx val="{j}"/><c:spPr>{}</c:spPr></c:dPt>"#,
                        fill(*c)
                    )
                    .unwrap()
                }
            }
            let scatter = kind == Scatter;
            reference(
                s,
                if scatter { "xVal" } else { "cat" },
                scatter,
                0,
                2,
                &self.categories,
            );
            reference(
                s,
                if scatter { "yVal" } else { "val" },
                true,
                i + 1,
                2,
                &series
                    .values
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
            );
            s.push_str("</c:ser>");
        }
        if self.labels {
            s.push_str(r#"<c:dLbls><c:showVal val="1"/></c:dLbls>"#)
        }
        if bars && stacked {
            s.push_str(r#"<c:overlap val="100"/>"#)
        }
        if kind == Doughnut {
            s.push_str(r#"<c:holeSize val="55"/>"#)
        }
        if !pie {
            let first = if group.second { 3 } else { 1 };
            write!(s, r#"<c:axId val="{first}"/><c:axId val="{}"/>"#, first + 1).unwrap()
        }
        write!(s, "</c:{tag}>").unwrap();
    }

    fn axes_xml(&self, s: &mut String, group: &Group) {
        let kind = group.kind;
        if matches!(kind, Kind::Pie | Kind::Doughnut) {
            return;
        }
        let bar = kind == Kind::Bar;
        let second = group.second;
        // The second categories are the first ones again. They are only worth
        // showing when they run the other way.
        let across = self
            .groups()
            .iter()
            .any(|g| !g.second && (g.kind == Kind::Bar) != bar);
        let hidden = second && !across;
        let first = if second { 3 } else { 1 };
        for i in 0..2 {
            let ax = if i == 0 && kind != Kind::Scatter {
                "catAx"
            } else {
                "valAx"
            };
            let level = (i == 0) ^ bar;
            let pos = match (level, self.rtl != second) {
                (true, _) if second => "t",
                (true, _) => "b",
                (false, true) => "r",
                (false, false) => "l",
            };
            let dir = if i == 0 && self.rtl {
                "maxMin"
            } else {
                "minMax"
            };
            let name = match (second, i) {
                (false, _) => self.axes[i].as_str(),
                (true, 1) => self.second_axis.as_str(),
                _ => "",
            };
            write!(s,r#"<c:{ax}><c:axId val="{}"/><c:scaling><c:orientation val="{dir}"/></c:scaling><c:delete val="{}"/><c:axPos val="{pos}"/>{}<c:crossAx val="{}"/><c:crosses val="{}"/></c:{ax}>"#,first+i,u8::from(hidden && i==0),title(name,self.rtl),first+1-i,if second {"max"} else {"autoZero"}).unwrap()
        }
    }
    pub(crate) fn workbook(&self) -> Result<Vec<u8>> {
        let mut parts = Parts::new();
        let mut put = |key: &str, xml: String| {
            parts.insert(key.into(), xml.into_bytes().into());
        };
        put("[Content_Types].xml",r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#.into());
        for (key, role, target) in [
            ("_rels/.rels", "officeDocument", "xl/workbook.xml"),
            (
                "xl/_rels/workbook.xml.rels",
                "worksheet",
                "worksheets/sheet1.xml",
            ),
        ] {
            put(
                key,
                format!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{REL}/{role}" Target="{target}"/></Relationships>"#
                ),
            )
        }
        put(
            "xl/workbook.xml",
            format!(
                r#"<workbook xmlns="{SHEET}" xmlns:r="{REL}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#
            ),
        );
        let mut xml = format!(r#"<worksheet xmlns="{SHEET}"><sheetData>"#);
        for i in 0..=self.categories.len() {
            let row = i + 1;
            write!(xml, r#"<row r="{row}">"#).unwrap();
            for j in 0..=self.series.len() {
                let col = column(j);
                if i == 0 || j == 0 && self.kind != Kind::Scatter {
                    let text = if i > 0 {
                        &self.categories[i - 1]
                    } else if j > 0 {
                        &self.series[j - 1].name
                    } else {
                        ""
                    };
                    write!(xml,r#"<c r="{col}{row}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c>"#,escape(text)).unwrap()
                } else {
                    let value = if j == 0 {
                        self.categories[i - 1].parse::<f64>()?
                    } else {
                        self.series[j - 1].values[i - 1]
                    };
                    write!(xml, r#"<c r="{col}{row}"><v>{value}</v></c>"#).unwrap()
                }
            }
            xml.push_str("</row>");
        }
        xml.push_str("</sheetData></worksheet>");
        put("xl/worksheets/sheet1.xml", xml);
        crate::write::zip_parts(&parts, zip::CompressionMethod::Stored)
    }
}
