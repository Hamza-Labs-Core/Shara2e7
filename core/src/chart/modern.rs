// SPDX-License-Identifier: MPL-2.0
//! Waterfall, funnel and treemap charts, which Office keeps in a chart part of
//! a newer form beside the older one every other program can show.
use super::office::{column, fill};
use super::*;
use crate::keep::escape;
use std::fmt::Write;

const NS: &str = "http://schemas.microsoft.com/office/drawing/2014/chartex";
/// The relationship from a slide to such a part, which is Microsoft's own.
pub(crate) const RELATION: &str = "http://schemas.microsoft.com/office/2014/relationships/chartEx";
pub(crate) const CONTENT: &str = "application/vnd.ms-office.chartex+xml";
/// What a program must know to show the choice instead of the fallback.
const FEATURES: [(&str, &str); 2] = [
    (
        "cx1",
        "http://schemas.microsoft.com/office/drawing/2015/9/8/chartex",
    ),
    (
        "cx2",
        "http://schemas.microsoft.com/office/drawing/2015/10/21/chartex",
    ),
];
pub(super) const FALL: Color = [205, 92, 72, 255];
pub(super) const TOTAL: Color = [104, 116, 134, 255];

/// The numbers of the columns of a waterfall: where each begins and ends.
pub(super) fn steps(values: &[f64], totals: &[usize]) -> Vec<(f64, f64)> {
    let mut at = 0.;
    values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let from = if totals.contains(&i) { 0. } else { at };
            at = from + v;
            (from, at)
        })
        .collect()
}

fn text(tag: &str, value: &str, rtl: bool) -> String {
    if value.is_empty() {
        return String::new();
    }
    format!(
        r#"<cx:{tag}><cx:tx><cx:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr rtl="{}"/><a:r><a:t>{}</a:t></a:r></a:p></cx:rich></cx:tx></cx:{tag}>"#,
        u8::from(rtl),
        escape(value)
    )
}

impl Chart {
    /// The first series only: the others stay in the part but are not shown.
    pub(crate) fn modern_xml(&self) -> String {
        let last = self.categories.len() + 1;
        let mut s = format!(
            r#"<cx:chartSpace xmlns:cx="{NS}" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><cx:chartData><cx:externalData r:id="rId1"/>"#
        );
        let size = if self.kind == Kind::Treemap {
            "size"
        } else {
            "val"
        };
        for (i, series) in self.series.iter().enumerate() {
            let col = column(i + 1);
            let count = self.categories.len();
            write!(
                s,
                r#"<cx:data id="{i}"><cx:strDim type="cat"><cx:f>Sheet1!$A$2:$A${last}</cx:f><cx:lvl ptCount="{count}">"#
            )
            .unwrap();
            for (j, category) in self.categories.iter().enumerate() {
                write!(s, r#"<cx:pt idx="{j}">{}</cx:pt>"#, escape(category)).unwrap();
            }
            write!(
                s,
                r#"</cx:lvl></cx:strDim><cx:numDim type="{size}"><cx:f>Sheet1!${col}$2:${col}${last}</cx:f><cx:lvl ptCount="{count}" formatCode="General">"#
            )
            .unwrap();
            for (j, value) in series.values.iter().enumerate() {
                write!(s, r#"<cx:pt idx="{j}">{value}</cx:pt>"#).unwrap();
            }
            s.push_str("</cx:lvl></cx:numDim></cx:data>");
        }
        write!(
            s,
            "</cx:chartData><cx:chart>{}<cx:plotArea><cx:plotAreaRegion>",
            text("title", &self.title, self.rtl)
        )
        .unwrap();
        // The direction of the reader has no place of its own in this form,
        // so the text of the category names carries it.
        let way = format!(
            r#"<cx:txPr><a:bodyPr/><a:lstStyle/><a:p><a:pPr rtl="{}"/><a:endParaRPr lang="{}"/></a:p></cx:txPr>"#,
            u8::from(self.rtl),
            if self.rtl { "ar-SA" } else { "en-US" }
        );
        let layout = self.kind.id();
        for (i, series) in self.series.iter().enumerate() {
            let hidden = if i > 0 { r#" hidden="1""# } else { "" };
            let col = column(i + 1);
            write!(
                s,
                r#"<cx:series layoutId="{layout}"{hidden}><cx:tx><cx:txData><cx:f>Sheet1!${col}$1</cx:f><cx:v>{}</cx:v></cx:txData></cx:tx><cx:spPr>{}</cx:spPr>"#,
                escape(&series.name),
                fill(series.color)
            )
            .unwrap();
            for (j, color) in self.points(i) {
                write!(
                    s,
                    r#"<cx:dataPt idx="{j}"><cx:spPr>{}</cx:spPr></cx:dataPt>"#,
                    fill(color)
                )
                .unwrap();
            }
            if self.labels || self.kind == Kind::Treemap {
                let place = match self.kind {
                    Kind::Treemap => r#" pos="inEnd""#,
                    Kind::Funnel => "",
                    _ => r#" pos="outEnd""#,
                };
                write!(
                    s,
                    r#"<cx:dataLabels{place}>{}<cx:visibility seriesName="0" categoryName="{}" value="{}"/></cx:dataLabels>"#,
                    if self.kind == Kind::Treemap { &way } else { "" },
                    u8::from(self.kind == Kind::Treemap),
                    u8::from(self.labels)
                )
                .unwrap();
            }
            write!(s, r#"<cx:dataId val="{i}"/>"#).unwrap();
            match self.kind {
                Kind::Waterfall => {
                    write!(
                        s,
                        r#"<cx:layoutPr><cx:visibility connectorLines="{}"/><cx:subtotals>"#,
                        u8::from(self.connectors)
                    )
                    .unwrap();
                    for total in &self.totals {
                        write!(s, r#"<cx:idx val="{total}"/>"#).unwrap();
                    }
                    s.push_str("</cx:subtotals></cx:layoutPr>");
                }
                Kind::Treemap => {
                    s.push_str(r#"<cx:layoutPr><cx:parentLabelLayout val="none"/></cx:layoutPr>"#)
                }
                _ => {}
            }
            s.push_str("</cx:series>");
        }
        s.push_str("</cx:plotAreaRegion>");
        let titles = self
            .axes
            .each_ref()
            .map(|title| text("title", title, self.rtl));
        match self.kind {
            Kind::Waterfall => write!(
                s,
                r#"<cx:axis id="0"><cx:catScaling gapWidth="0.5"/>{}<cx:tickLabels/>{way}</cx:axis><cx:axis id="1"><cx:valScaling/>{}<cx:majorGridlines/><cx:tickLabels/></cx:axis>"#,
                titles[0], titles[1]
            )
            .unwrap(),
            Kind::Funnel => write!(
                s,
                r#"<cx:axis id="0"><cx:catScaling gapWidth="0.06"/>{}<cx:tickLabels/>{way}</cx:axis>"#,
                titles[0]
            )
            .unwrap(),
            _ => {}
        }
        s.push_str("</cx:plotArea>");
        if self.legend {
            write!(
                s,
                r#"<cx:legend pos="b" align="ctr" overlay="0">{way}</cx:legend>"#
            )
            .unwrap();
        }
        s.push_str("</cx:chart></cx:chartSpace>");
        s
    }

    /// The colours of single points of a series, where they are not its own.
    fn points(&self, series: usize) -> Vec<(usize, Color)> {
        let values = &self.series[series].values;
        match self.kind {
            Kind::Treemap => (0..values.len()).map(|i| (i, self.slice(i))).collect(),
            Kind::Waterfall => values
                .iter()
                .enumerate()
                .filter_map(|(i, v)| {
                    if self.totals.contains(&i) {
                        Some((i, TOTAL))
                    } else {
                        (*v < 0.).then_some((i, FALL))
                    }
                })
                .collect(),
            _ => vec![],
        }
    }

    /// The colour of one slice of a pie or one tile of a treemap.
    pub(super) fn slice(&self, i: usize) -> Color {
        self.slices.get(i).copied().unwrap_or_else(|| accent(i))
    }

    /// The same numbers for a program that does not know the newer form.
    pub(crate) fn older(&self) -> Self {
        let mut older = self.clone();
        older.kind = match self.kind {
            Kind::Funnel => Kind::Bar,
            Kind::Treemap => Kind::Pie,
            _ => Kind::Column,
        };
        older.series.truncate(1);
        // What is left can have a kind from a time when the chart was a combined one.
        for series in &mut older.series {
            series.kind = None;
        }
        older.stacked = false;
        older.percent = false;
        older
    }

    /// What a slide says to lead to the part of a chart.
    pub(crate) fn reference(id: &str, modern: bool) -> String {
        let (name, uri) = if modern { ("cx", NS) } else { ("c", OLDER_NS) };
        format!(
            r#"<{name}:chart xmlns:{name}="{uri}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" r:id="{id}"/>"#
        )
    }
    /// What stands in the frame of a chart.
    pub(crate) fn graphic(reference: &str, modern: bool) -> String {
        let uri = if modern { NS } else { OLDER_NS };
        format!(r#"<a:graphicData uri="{uri}">{reference}</a:graphicData>"#)
    }
    /// The frame with the newer part, and the same frame with the older one
    /// for a program that does not know it.
    pub(crate) fn choice(kind: Kind, frame: &str, newer: &str, older: &str) -> String {
        let (name, uri) = FEATURES[usize::from(kind == Kind::Funnel)];
        let filled = |reference: &str, modern: bool| {
            frame.replacen(FRAME_DATA, &Self::graphic(reference, modern), 1)
        };
        format!(
            r#"<mc:AlternateContent xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><mc:Choice xmlns:{name}="{uri}" Requires="{name}">{}</mc:Choice><mc:Fallback>{}</mc:Fallback></mc:AlternateContent>"#,
            filled(newer, true),
            filled(older, false)
        )
    }

    /// Whether a program that can draw charts of this form knows the features
    /// a choice asks for.
    pub(crate) fn knows(feature: &str) -> bool {
        FEATURES.iter().any(|(name, _)| *name == feature)
    }

    pub(super) fn modern(root: N, theme: &Theme) -> Option<Self> {
        let chart = root.child("chart");
        let plot = chart.child("plotArea");
        let all: Vec<N> = plot
            .child("plotAreaRegion")
            .children()
            .filter(|n| n.tag() == "series")
            .collect();
        let shown = all.iter().find(|n| !n.yes("hidden"))?;
        let kind = Kind::find(shown.a("layoutId")).filter(|kind| kind.modern())?;
        // A line over a waterfall, or several charts in one, stay as they are.
        if all.len() > 24
            || all
                .iter()
                .any(|n| n.a("layoutId") != shown.a("layoutId") || (n != shown && !n.yes("hidden")))
        {
            return None;
        }
        let title = |n: N| {
            n.child("title")
                .descendants()
                .filter(|n| matches!(n.tag(), "t" | "v"))
                .filter_map(|n| n.text())
                .collect::<String>()
        };
        let palette = |i: usize| {
            theme
                .colors
                .get(&format!("accent{}", i % 6 + 1))
                .copied()
                .unwrap_or_else(|| accent(i))
        };
        let points = |dim: N| -> Option<Vec<String>> {
            let mut levels = dim.children().filter(|n| n.tag() == "lvl");
            let level = levels.next()?;
            // The branches of a deeper treemap cannot be shown in our table.
            if levels.next().is_some() {
                return None;
            }
            let count = level.a("ptCount").parse::<usize>().ok()?;
            if count > 512 {
                return None;
            }
            let mut points = vec![String::new(); count];
            for p in level.children().filter(|n| n.tag() == "pt") {
                *points.get_mut(p.a("idx").parse::<usize>().ok()?)? =
                    p.text().unwrap_or("").to_owned();
            }
            Some(points)
        };
        let mut data = Self {
            kind,
            title: title(chart),
            legend: chart.child("legend").is_element(),
            labels: shown.child("dataLabels").child("visibility").yes("value"),
            connectors: shown
                .child("layoutPr")
                .child("visibility")
                .a("connectorLines")
                != "0",
            ..Default::default()
        };
        // The one that is shown comes first in our table.
        for s in [shown]
            .into_iter()
            .chain(all.iter().filter(|n| *n != shown))
        {
            let id = s.child("dataId").a("val");
            let source = root
                .child("chartData")
                .children()
                .find(|n| n.tag() == "data" && n.a("id") == id)?;
            let dimension = |tag: &str| source.children().find(|n| n.tag() == tag);
            let values: Vec<f64> = points(dimension("numDim")?)?
                .iter()
                .map(|v| v.trim().parse().unwrap_or(0.))
                .collect();
            let i = data.series.len();
            if i == 0 {
                data.categories = match dimension("strDim") {
                    Some(names) => points(names)?,
                    None => vec![],
                };
                for n in data.categories.len()..values.len() {
                    data.categories.push((n + 1).to_string());
                }
                if kind == Kind::Treemap {
                    data.slices = (0..values.len()).map(palette).collect();
                    for point in s.children().filter(|n| n.tag() == "dataPt") {
                        // One that says no number that can be is left out.
                        if let Ok(at) = point.a("idx").parse::<usize>()
                            && let Some(slot) = data.slices.get_mut(at)
                            && let Some(color) = theme.color(point.find("solidFill"))
                        {
                            *slot = color;
                        }
                    }
                }
            }
            let mut name = title_of(s.child("tx"));
            if name.is_empty() {
                name = (i + 1).to_string();
            }
            data.series.push(Series {
                name,
                values,
                color: theme
                    .color(s.child("spPr").child("solidFill"))
                    .unwrap_or_else(|| palette(i)),
                ..Default::default()
            });
        }
        let count = data.categories.len();
        for s in &mut data.series {
            s.values.resize(count, 0.);
        }
        data.totals = shown
            .child("layoutPr")
            .child("subtotals")
            .children()
            .filter(|n| n.tag() == "idx")
            .filter_map(|n| n.a("val").parse().ok())
            .filter(|i| *i < count)
            .collect();
        data.totals.sort_unstable();
        data.totals.dedup();
        let mut axes = plot.children().filter(|n| n.tag() == "axis");
        data.axes = [(); 2].map(|_| axes.next().map(title).unwrap_or_default());
        data.rtl = match chart.find("pPr").a("rtl") {
            "0" | "false" => false,
            "1" | "true" => true,
            _ => arabic(&data.title) || data.categories.iter().any(|c| arabic(c)),
        };
        data.validate().ok()?;
        Some(data)
    }
}

/// Where a frame waits for the chart or diagram it shows.
pub(crate) const FRAME_DATA: &str = "<newFrameData/>";
const OLDER_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";

fn title_of(n: N) -> String {
    n.descendants()
        .filter(|n| matches!(n.tag(), "t" | "v"))
        .filter_map(|n| n.text())
        .collect()
}
