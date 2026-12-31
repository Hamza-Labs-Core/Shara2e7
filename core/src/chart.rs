// SPDX-License-Identifier: MPL-2.0
//! A bounded rectangular data set shared by the slide painter and the editor.
use super::*;
use paint::Theme;
mod draw;
mod modern;
mod office;
pub(crate) use modern::{CONTENT, FRAME_DATA, RELATION};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Column,
    Bar,
    Line,
    Pie,
    Doughnut,
    Area,
    Scatter,
    /// A running total: every value moves on from the one before it.
    Waterfall,
    Funnel,
    Treemap,
}
impl Kind {
    pub const ALL: [Self; 10] = [
        Self::Column,
        Self::Bar,
        Self::Line,
        Self::Pie,
        Self::Doughnut,
        Self::Area,
        Self::Scatter,
        Self::Waterfall,
        Self::Funnel,
        Self::Treemap,
    ];
    /// The kinds one chart can show side by side.
    pub const COMBINED: [Self; 4] = [Self::Column, Self::Bar, Self::Line, Self::Area];

    /// Whether series of other kinds can stand beside one of this kind.
    pub fn combines(self) -> bool {
        Self::COMBINED.contains(&self)
    }
    /// The families Office keeps in a chart part of their own. They show the
    /// first series only.
    pub fn modern(self) -> bool {
        matches!(self, Self::Waterfall | Self::Funnel | Self::Treemap)
    }
    pub fn id(self) -> &'static str {
        match self {
            Self::Column => "column",
            Self::Bar => "bar",
            Self::Line => "line",
            Self::Pie => "pie",
            Self::Doughnut => "doughnut",
            Self::Area => "area",
            Self::Scatter => "scatter",
            Self::Waterfall => "waterfall",
            Self::Funnel => "funnel",
            Self::Treemap => "treemap",
        }
    }
    pub fn find(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.id() == id)
    }
    pub fn name(self, ar: bool) -> &'static str {
        let (arabic, english) = match self {
            Self::Column => ("أعمدة", "Column"),
            Self::Bar => ("أشرطة", "Bar"),
            Self::Line => ("خطي", "Line"),
            Self::Pie => ("دائري", "Pie"),
            Self::Doughnut => ("حلقي", "Doughnut"),
            Self::Area => ("مساحي", "Area"),
            Self::Scatter => ("مبعثر", "Scatter"),
            Self::Waterfall => ("شلالي", "Waterfall"),
            Self::Funnel => ("قمعي", "Funnel"),
            Self::Treemap => ("خريطة شجرية", "Treemap"),
        };
        if ar { arabic } else { english }
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Series {
    pub name: String,
    pub values: Vec<f64>,
    pub color: Color,
    /// Its own kind in a combination chart, or none for the kind of the chart.
    pub kind: Option<Kind>,
    /// Measured on the second value axis.
    pub secondary: bool,
}
/// The series of a chart drawn the same way on the same axes.
pub(crate) struct Group {
    pub kind: Kind,
    pub second: bool,
    pub series: Vec<usize>,
}
impl Group {
    /// Areas are behind columns and bars, and lines before them.
    fn depth(&self) -> u8 {
        match self.kind {
            Kind::Area => 0,
            Kind::Line => 2,
            _ => 1,
        }
    }
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chart {
    pub kind: Kind,
    pub title: String,
    pub categories: Vec<String>,
    pub series: Vec<Series>,
    pub legend: bool,
    pub rtl: bool,
    pub labels: bool,
    pub stacked: bool,
    pub percent: bool,
    pub slices: Vec<Color>,
    pub axes: [String; 2],
    /// The title of the second value axis.
    pub second_axis: String,
    /// The columns of a waterfall that stand on the axis and show a total.
    pub totals: Vec<usize>,
    /// Lines from one column of a waterfall to the next.
    pub connectors: bool,
}

/// What only our own files say about a chart in an OpenDocument file.
pub(crate) const OWN_CHART: &str = "urn:shara2e7:chart:1.0";

fn accent(i: usize) -> Color {
    [
        [52, 108, 180, 255],
        [237, 125, 49, 255],
        [75, 153, 122, 255],
        [230, 176, 32, 255],
        [132, 93, 175, 255],
        [68, 169, 207, 255],
    ][i % 6]
}
pub(crate) fn arabic(s: &str) -> bool {
    s.chars().any(|c| ('\u{600}'..='\u{8ff}').contains(&c))
}
impl Chart {
    pub fn preview(&self) -> Result<Slide> {
        self.validate()?;
        let mut slide = Slide::new(640., 360., false)?;
        let mut pictures = paint::Pictures::default();
        self.draw(
            &mut slide,
            Box2::new(0., 0., 640., 360.),
            &mut Budget::for_slide(&mut pictures),
        )?;
        Ok(slide)
    }
    pub fn starter(rtl: bool) -> Self {
        let names = if rtl {
            ["المبيعات", "السنة الأولى", "السنة الثانية"]
        } else {
            ["Sales", "Year 1", "Year 2"]
        };
        Self {
            kind: Kind::Column,
            title: names[0].into(),
            categories: (1..=4).map(|i| i.to_string()).collect(),
            series: [[4., 7., 5., 8.], [3., 5., 6., 4.]]
                .into_iter()
                .enumerate()
                .map(|(i, v)| Series {
                    name: names[i + 1].into(),
                    values: v.to_vec(),
                    color: accent(i),
                    ..Default::default()
                })
                .collect(),
            legend: true,
            rtl,
            connectors: true,
            ..Default::default()
        }
    }
    /// Change the table, or leave it as it was when the change can't be made.
    fn change(&mut self, edit: impl FnOnce(&mut Self)) -> Result<()> {
        let before = self.clone();
        edit(self);
        // A value that is still being typed is no reason to refuse.
        let (rows, columns) = (self.categories.len(), self.series.len());
        if !(1..=512).contains(&rows) || !(1..=24).contains(&columns) {
            *self = before;
            anyhow::bail!("chart too large or empty");
        }
        Ok(())
    }
    /// One more column of values at the end, all of them zero.
    pub fn add_series(&mut self, name: impl Into<String>) -> Result<()> {
        let series = Series {
            name: name.into(),
            values: vec![0.; self.categories.len()],
            color: accent(self.series.len()),
            ..Default::default()
        };
        self.change(|chart| chart.series.push(series))
    }
    pub fn remove_series(&mut self, at: usize) -> Result<()> {
        ensure!(at < self.series.len(), "missing series");
        self.change(|chart| {
            chart.series.remove(at);
        })
    }
    /// One more row at the end, with zero in every series.
    pub fn add_category(&mut self, name: impl Into<String>) -> Result<()> {
        let name = name.into();
        self.change(|chart| {
            chart.categories.push(name);
            for series in &mut chart.series {
                series.values.push(0.);
            }
            if !chart.slices.is_empty() {
                chart.slices.push(accent(chart.slices.len()));
            }
        })
    }
    pub fn remove_category(&mut self, at: usize) -> Result<()> {
        ensure!(at < self.categories.len(), "missing category");
        self.change(|chart| {
            chart.categories.remove(at);
            for series in &mut chart.series {
                if at < series.values.len() {
                    series.values.remove(at);
                }
            }
            if at < chart.slices.len() {
                chart.slices.remove(at);
            }
            chart.totals.retain(|i| *i != at);
            for total in &mut chart.totals {
                *total -= usize::from(*total > at);
            }
        })
    }
    /// How a series is drawn: its own kind in a combination, or the chart's.
    pub fn kind_of(&self, series: usize) -> Kind {
        self.series
            .get(series)
            .and_then(|s| s.kind)
            .filter(|_| self.kind.combines())
            .unwrap_or(self.kind)
    }
    /// Whether a series is measured on the second value axis. Bars lie and
    /// everything else stands, so beside each other they need two axes. One
    /// axis always stays the first.
    pub fn on_second(&self, series: usize) -> bool {
        let count = self.series.len();
        if !self.kind.combines() || series >= count {
            return false;
        }
        let bar = |i: usize| self.kind_of(i) == Kind::Bar;
        if (1..count).any(|i| bar(i) != bar(0)) {
            return bar(series) != bar(0);
        }
        self.series[series].secondary && self.series.iter().any(|s| !s.secondary)
    }
    /// Whether the chart has series of several kinds or two value axes.
    pub fn combined(&self) -> bool {
        (0..self.series.len()).any(|i| self.on_second(i) || self.kind_of(i) != self.kind_of(0))
    }
    /// Lines beside something else are never added up.
    fn stacks(&self, kind: Kind) -> bool {
        self.stacked && kind.combines() && (kind != Kind::Line || !self.combined())
    }
    /// What is drawn together, axis by axis, as a file has it: the first group there says
    /// which axis is the first.
    pub(crate) fn groups(&self) -> Vec<Group> {
        let mut groups: Vec<Group> = vec![];
        for i in 0..self.series.len() {
            let (kind, second) = (self.kind_of(i), self.on_second(i));
            match groups
                .iter_mut()
                .find(|g| g.kind == kind && g.second == second)
            {
                Some(group) => group.series.push(i),
                None => groups.push(Group {
                    kind,
                    second,
                    series: vec![i],
                }),
            }
        }
        groups.sort_by_key(|g| (g.second, g.depth()));
        groups
    }
    /// What changed, for the logs: counts and kinds only.
    pub(crate) fn event(&self) -> crate::diagnostics::Event {
        crate::diagnostics::Event::ChartEdit {
            chart_family: self.kind.id(),
            series: self.series.len(),
            secondary_axis_series: (0..self.series.len())
                .filter(|i| self.on_second(*i))
                .count(),
            points: self.categories.len(),
            combined: self.combined(),
        }
    }
    pub fn summary(&self, ar: bool) -> String {
        let combined = self.combined();
        let kind = if combined && ar {
            "مركّب"
        } else if combined {
            "Combination"
        } else {
            self.kind_of(0).name(ar)
        };
        let names = self
            .series
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let n = self.categories.len();
        if ar {
            format!("مخطط {kind} {}، عدد الفئات {n}، السلاسل {names}", self.title)
        } else {
            format!(
                "{kind} chart {}, {n} categories, series {names}",
                self.title
            )
        }
    }
    /// Newly authored labels have no source XML to search. Keep Find in sync
    /// with the data grid while leaving replacements to the chart editor.
    pub(crate) fn search_regions(&self) -> Arc<[crate::find::Region]> {
        let mut labels = vec![];
        let mut add = |text: &str| {
            if !text.trim().is_empty() {
                labels.push(crate::find::Region {
                    source: crate::find::Source::Chart,
                    relative: Box2::new(0., 0., 1., 1.),
                    text: text.to_owned(),
                });
            }
        };
        add(&self.title);
        for category in &self.categories {
            add(category);
        }
        for series in &self.series {
            add(&series.name);
            if self.labels {
                for value in &series.values {
                    add(&value.to_string());
                }
            }
        }
        for title in self.axes.iter().chain([&self.second_axis]) {
            add(title);
        }
        labels.into()
    }

    pub(crate) fn bytes(&self) -> usize {
        self.title.len()
            + self.categories.iter().map(String::len).sum::<usize>()
            + self
                .series
                .iter()
                .map(|s| s.name.len() + 8 * s.values.len())
                .sum::<usize>()
            + self.axes.iter().map(String::len).sum::<usize>()
            + self.second_axis.len()
            + 8 * self.totals.len()
            + 4 * self.slices.len()
    }
    pub fn validate(&self) -> Result<()> {
        let n = self.categories.len();
        ensure!(
            (1..=512).contains(&n)
                && (1..=24).contains(&self.series.len())
                && self.bytes() <= 131072,
            "chart too large or empty"
        );
        ensure!(
            self.series.iter().all(|s| s.values.len() == n
                && s.values.iter().all(|x| x.is_finite() && x.abs() < 1e100)),
            "invalid chart values"
        );
        ensure!(
            self.series
                .iter()
                .all(|s| s.kind.is_none_or(Kind::combines)),
            "this kind of chart cannot be combined"
        );
        ensure!(
            self.totals.len() <= n && self.totals.iter().all(|i| *i < n),
            "missing total column"
        );
        if self.kind == Kind::Scatter {
            ensure!(
                self.categories.iter().all(|x| x
                    .parse::<f64>()
                    .is_ok_and(|x| x.is_finite() && x.abs() < 1e100)),
                "numeric X values required"
            )
        }
        Ok(())
    }
    pub(crate) fn ppt(parts: &Parts, path: &str, theme: &Theme) -> Option<Self> {
        let doc = xml(
            parts,
            path,
            &mut Budget::for_open(&mut paint::Pictures::default()),
        )
        .ok()?;
        if doc.root_element().child("chartData").is_element() {
            return Self::modern(doc.root_element(), theme);
        }
        let chart = doc.root_element().child("chart");
        let plot = chart.child("plotArea");
        let groups = plot
            .children()
            .filter(|n| n.child("ser").is_element())
            .map(|n| {
                let kind = match n.tag() {
                    "barChart" | "bar3DChart" if n.child("barDir").a("val") == "bar" => Kind::Bar,
                    "barChart" | "bar3DChart" => Kind::Column,
                    "lineChart" | "line3DChart" => Kind::Line,
                    "pieChart" | "pie3DChart" => Kind::Pie,
                    "doughnutChart" => Kind::Doughnut,
                    "areaChart" | "area3DChart" => Kind::Area,
                    "scatterChart" => Kind::Scatter,
                    _ => return None,
                };
                Some((n, kind))
            })
            .collect::<Option<Vec<_>>>()?;
        let &(group, first_kind) = groups.first()?;
        let several = groups.len() > 1;
        let axis_ids = |n: N<'_>| {
            n.children()
                .filter(|n| n.tag() == "axId")
                .map(|n| n.a("val").to_owned())
                .collect::<Vec<_>>()
        };
        let first_axes = axis_ids(group);
        let mut second_axes: Option<Vec<String>> = None;
        // What cannot be said with one stacking and two pairs of axes stays
        // the way it is.
        if several {
            let mut lies = [None; 2];
            let mut stacking = None;
            for &(n, kind) in &groups {
                if !kind.combines() {
                    return None;
                }
                let ids = axis_ids(n);
                let second = ids != first_axes;
                if second && *second_axes.get_or_insert_with(|| ids.clone()) != ids {
                    return None;
                }
                let bar = kind == Kind::Bar;
                if *lies[usize::from(second)].get_or_insert(bar) != bar {
                    return None;
                }
                let grouping = match n.child("grouping").a("val") {
                    "clustered" | "standard" | "" => "",
                    other => other,
                };
                if kind == Kind::Line {
                    if !grouping.is_empty() {
                        return None;
                    }
                } else if *stacking.get_or_insert(grouping) != grouping {
                    return None;
                }
            }
        }
        let title = |node: N| {
            let title = node.child("title");
            if !title.is_element() {
                return String::new();
            }
            title
                .descendants()
                .filter(|n| n.tag() == "t" || n.tag() == "v")
                .filter_map(|n| n.text())
                .collect::<String>()
        };
        let mut series = groups
            .iter()
            .flat_map(|&(group, kind)| {
                let second = several && axis_ids(group) != first_axes;
                group
                    .children()
                    .filter(|n| n.tag() == "ser")
                    .map(move |s| (s, kind, second))
            })
            .collect::<Vec<_>>();
        if several {
            series.sort_by_key(|(s, ..)| s.child("order").num("val", 0.) as i64);
        }
        let kind = series.first().map_or(first_kind, |(_, kind, _)| *kind);
        let mut data = Self::starter(false);
        data.kind = kind;
        data.title = title(chart);
        data.categories.clear();
        data.series.clear();
        data.legend = chart.child("legend").is_element();
        for (group, _) in &groups {
            let grouping = group.child("grouping").a("val");
            data.percent |= grouping == "percentStacked";
            data.stacked |= data.percent || grouping == "stacked";
            data.labels |= group.find("showVal").yes("val") || group.find("showPercent").yes("val");
        }
        let axis = |n: &N<'_>| matches!(n.tag(), "catAx" | "valAx" | "dateAx");
        let of = |ids: &[String], n: &N<'_>| ids.iter().any(|id| id == n.child("axId").a("val"));
        if let Some(ids) = &second_axes {
            data.second_axis = plot
                .children()
                .find(|n| n.tag() == "valAx" && of(ids, n))
                .map(title)
                .unwrap_or_default();
        }
        let mut axes = plot
            .children()
            .filter(|n| axis(n) && (!several || of(&first_axes, n)));
        let x = axes.next().unwrap_or(doc.root());
        let y = axes.next().unwrap_or(doc.root());
        data.axes = [title(x), title(y)];
        let palette = |i: usize| {
            theme
                .colors
                .get(&format!("accent{}", i % 6 + 1))
                .copied()
                .unwrap_or_else(|| accent(i))
        };
        for (i, (s, own, second)) in series.into_iter().enumerate() {
            if i >= 24 {
                return None;
            }
            let mut name = s.child("tx").find("v").text().unwrap_or("").to_owned();
            if name.is_empty() {
                name = (i + 1).to_string()
            }
            let color = theme
                .color(s.child("spPr").find("solidFill"))
                .or_else(|| theme.color(s.child("marker").find("solidFill")))
                .unwrap_or_else(|| palette(i));
            let mut values = vec![];
            let scatter = kind == Kind::Scatter;
            let source = s.child(if scatter { "yVal" } else { "val" });
            if !source.is_element() {
                return None;
            }
            for p in source.descendants().filter(|n| n.tag() == "pt") {
                let j = p.a("idx").parse::<usize>().ok()?;
                if j >= 512 {
                    return None;
                }
                values.resize(values.len().max(j + 1), 0.);
                values[j] = p.child("v").text().unwrap_or("").parse().unwrap_or(0.);
            }
            if values.is_empty() {
                return None;
            }
            if i == 0 {
                let categories = s.child(if scatter { "xVal" } else { "cat" });
                for p in Some(categories)
                    .filter(Node::is_element)
                    .into_iter()
                    .flat_map(|node| node.descendants())
                    .filter(|n| n.tag() == "pt")
                {
                    let j = p.a("idx").parse::<usize>().ok()?;
                    if j >= 512 {
                        return None;
                    }
                    data.categories
                        .resize(data.categories.len().max(j + 1), String::new());
                    data.categories[j] = p.child("v").text().unwrap_or("").to_owned();
                }
                if matches!(kind, Kind::Pie | Kind::Doughnut) {
                    data.slices = (0..values.len()).map(palette).collect();
                    for pt in s.children().filter(|n| n.tag() == "dPt") {
                        if let Some(slot) = data
                            .slices
                            .get_mut(pt.child("idx").a("val").parse::<usize>().ok()?)
                            && let Some(c) = theme.color(pt.find("solidFill"))
                        {
                            *slot = c
                        }
                    }
                }
            }
            while data.categories.len() < values.len() {
                data.categories
                    .push((data.categories.len() + 1).to_string())
            }
            data.series.push(Series {
                name,
                values,
                color,
                kind: (own != kind).then_some(own),
                secondary: second,
            });
        }
        for s in &mut data.series {
            s.values.resize(data.categories.len(), 0.)
        }
        data.rtl = match chart.find("pPr").a("rtl") {
            "0" | "false" => false,
            "1" | "true" => true,
            _ => {
                x.find("orientation").a("val") == "maxMin"
                    || arabic(&data.title)
                    || data.categories.iter().any(|c| arabic(c))
                    || data.series.iter().any(|s| arabic(&s.name))
            }
        };
        data.validate().ok()?;
        Some(data)
    }
    /// The chart in the object of a frame, inside it or in a part of its own.
    pub(crate) fn odp(n: N, parts: &Parts) -> Option<Self> {
        let object = n.child("object");
        if !object.is_element() {
            return None;
        }
        let doc;
        let chart_node = |node: N<'_>| node.tag() == "chart" && !node.a("class").is_empty();
        let root = if object.a("href").is_empty() {
            object.descendants().find(|v| chart_node(*v))?
        } else {
            let key = resolve(
                "content.xml",
                &format!("{}/content.xml", object.a("href").trim_end_matches('/')),
            )?;
            doc = xml(
                parts,
                &key,
                &mut Budget::for_open(&mut paint::Pictures::default()),
            )
            .ok()?;
            doc.root_element().descendants().find(|v| chart_node(*v))?
        };
        // Each inline chart has its own automatic styles, often with the same names.
        let document = root
            .ancestors()
            .find(|n| matches!(n.tag(), "document" | "document-content"))
            .unwrap_or(root.document().root());
        let style = root.find("plot-area").a("style-name");
        let props = document
            .descendants()
            .find(|n| n.tag() == "style" && n.a("name") == style)
            .map(|s| s.child("chart-properties"))
            .unwrap_or(root.document().root());
        let class = |node: N<'_>| {
            // Our own name for what the format has no word for.
            let own = node
                .attributes()
                .find(|a| a.namespace() == Some(OWN_CHART) && a.name() == "kind");
            if let Some(kind) = own.and_then(|a| Kind::find(a.value())) {
                return Some(kind);
            }
            Some(match node.a("class").rsplit(':').next()? {
                "bar" if props.yes("vertical") => Kind::Bar,
                "bar" => Kind::Column,
                "line" => Kind::Line,
                "circle" => Kind::Pie,
                "ring" => Kind::Doughnut,
                "area" => Kind::Area,
                "scatter" => Kind::Scatter,
                _ => return None,
            })
        };
        let mut data = Self::starter(false);
        data.kind = class(root)?;
        let own = |name: &str| {
            root.attributes()
                .find(|a| a.namespace() == Some(OWN_CHART) && a.name() == name)
                .map(|a| a.value())
        };
        data.connectors = own("connectors") != Some("false");
        data.totals = own("totals")
            .unwrap_or("")
            .split_whitespace()
            .filter_map(|i| i.parse().ok())
            .take(512)
            .collect();
        let axes: Vec<_> = root
            .descendants()
            .filter(|n| n.tag() == "axis" && !n.a("dimension").is_empty())
            .collect();
        let titled = |dimension: &str, at: usize| {
            axes.iter()
                .filter(|n| n.a("dimension") == dimension)
                .nth(at)
                .map(|n| n.child("title").find("p").text().unwrap_or("").to_owned())
                .unwrap_or_default()
        };
        data.axes = [titled("x", 0), titled("y", 0)];
        data.second_axis = titled("y", 1);
        // The second value axis is the one that is not the first of its kind.
        let second: Vec<_> = axes
            .iter()
            .filter(|n| n.a("dimension") == "y")
            .skip(1)
            .map(|n| n.a("name"))
            .collect();
        // What says how the series and the parts of a pie look.
        let looks: HashMap<&str, N> = document
            .descendants()
            .filter(|n| n.tag() == "style" && n.a("family") == "chart")
            .map(|n| (n.a("name"), n))
            .collect();
        let rows: Vec<N> = root
            .descendants()
            .filter(|n| n.tag() == "series")
            .take(24)
            .collect();
        let labelled = |look: &N<'_>| {
            matches!(
                look.child("chart-properties").a("data-label-number"),
                "value" | "percentage" | "value-and-percentage"
            )
        };
        let named = |name: &str| looks.get(name).is_some_and(labelled);
        data.labels = named(style) || rows.iter().any(|s| named(s.a("style-name")));
        let painted = |n: &N<'_>, line: bool| -> Option<Color> {
            let look = looks.get(n.a("style-name"))?.child("graphic-properties");
            let ink = |kind: &str, color: &str, opacity: &str| {
                let mut ink = paint::hex(look.a(color)).filter(|_| look.a(kind) != "none")?;
                let shown = look.a(opacity).trim_end_matches('%');
                ink[3] = (number(shown, 100.).clamp(0., 100.) * 255. / 100.).round() as u8;
                Some(ink)
            };
            let fill = ink("fill", "fill-color", "opacity");
            if line {
                ink("stroke", "stroke-color", "stroke-opacity").or(fill)
            } else {
                fill
            }
        };
        let mut drawn = vec![];
        if data.kind.combines() {
            for s in rows.iter().copied() {
                let kind = if s.a("class").is_empty() {
                    data.kind
                } else {
                    class(s)?
                };
                if !kind.combines() {
                    return None;
                }
                let axis = s.a("attached-axis");
                drawn.push((kind, !axis.is_empty() && second.contains(&axis)));
            }
            if let Some((kind, _)) = drawn.first() {
                data.kind = *kind;
            }
        }
        data.stacked = props.yes("stacked");
        data.percent = props.yes("percentage");
        data.title = root.child("title").find("p").text().unwrap_or("").into();
        data.legend = root.child("legend").is_element();
        data.categories.clear();
        data.series.clear();
        let table = root.find("table");
        if !table.is_element() {
            return None;
        }
        for (i, row) in table
            .descendants()
            .filter(|n| n.tag() == "table-row")
            .enumerate()
        {
            if i > 512 {
                return None;
            }
            let mut cells = row.children().filter(|n| n.tag() == "table-cell").map(|n| {
                if n.a("value").is_empty() {
                    n.find("p").text().unwrap_or("")
                } else {
                    n.a("value")
                }
            });
            let category = cells.next()?;
            if i > 0 {
                data.categories.push(category.to_owned())
            }
            for (j, v) in cells.enumerate() {
                if j >= 24 {
                    return None;
                }
                if i == 0 {
                    data.series.push(Series {
                        name: v.into(),
                        values: vec![],
                        color: rows
                            .get(j)
                            .and_then(|s| {
                                let kind = drawn.get(j).map_or(data.kind, |(kind, _)| *kind);
                                painted(s, matches!(kind, Kind::Line | Kind::Scatter))
                            })
                            .unwrap_or_else(|| accent(j)),
                        kind: drawn
                            .get(j)
                            .map(|(kind, _)| *kind)
                            .filter(|kind| *kind != data.kind),
                        secondary: drawn.get(j).is_some_and(|(_, second)| *second),
                    })
                } else {
                    data.series.get_mut(j)?.values.push(v.parse().unwrap_or(0.))
                }
            }
        }
        if matches!(data.kind, Kind::Pie | Kind::Doughnut | Kind::Treemap)
            && let Some(first) = rows.first()
        {
            let mut slices: Vec<Option<Color>> = vec![];
            for point in first.children().filter(|n| n.tag() == "data-point") {
                let times = point.a("repeated").parse().unwrap_or(1);
                let left = data.categories.len().saturating_sub(slices.len());
                slices.extend(std::iter::repeat_n(painted(&point, false), left.min(times)));
            }
            if slices.iter().any(Option::is_some) {
                slices.resize(data.categories.len(), None);
                let colors = slices.into_iter().enumerate();
                data.slices = colors
                    .map(|(i, color)| color.unwrap_or_else(|| accent(i)))
                    .collect();
            }
        }
        let title_style = root.child("title").find("p").a("style-name");
        let mode = document
            .descendants()
            .find(|n| {
                n.tag() == "style" && n.a("family") == "paragraph" && n.a("name") == title_style
            })
            .map(|n| n.child("paragraph-properties").a("writing-mode"));
        data.rtl = match mode {
            Some("rl-tb" | "rl") => true,
            Some("lr-tb" | "lr") => false,
            _ => arabic(&data.title) || data.categories.iter().any(|c| arabic(c)),
        };
        data.validate().ok()?;
        Some(data)
    }
}
