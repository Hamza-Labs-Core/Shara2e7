// SPDX-License-Identifier: MPL-2.0
//! A bounded rectangular data set shared by the slide painter and the editor.
use super::*;
use paint::Theme;
mod draw;
mod office;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Column,
    Bar,
    Line,
    Pie,
    Doughnut,
    Area,
    Scatter,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub name: String,
    pub values: Vec<f64>,
    pub color: Color,
}
#[derive(Clone, Debug, PartialEq)]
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
}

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
fn arabic(s: &str) -> bool {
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
                })
                .collect(),
            legend: true,
            rtl,
            labels: false,
            stacked: false,
            percent: false,
            slices: vec![],
            axes: Default::default(),
        }
    }
    pub fn summary(&self, ar: bool) -> String {
        let kind = match self.kind {
            Kind::Column => ("أعمدة", "Column"),
            Kind::Bar => ("أشرطة", "Bar"),
            Kind::Line => ("خطي", "Line"),
            Kind::Pie => ("دائري", "Pie"),
            Kind::Doughnut => ("حلقي", "Doughnut"),
            Kind::Area => ("مساحي", "Area"),
            Kind::Scatter => ("مبعثر", "Scatter"),
        };
        let names = self
            .series
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let n = self.categories.len();
        if ar {
            format!(
                "مخطط {} {}، عدد الفئات {n}، السلاسل {names}",
                kind.0, self.title
            )
        } else {
            format!(
                "{} chart {}, {n} categories, series {names}",
                kind.1, self.title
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
        for title in &self.axes {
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
        let chart = doc.root_element().child("chart");
        let plot = chart.child("plotArea");
        let mut groups = plot.children().filter(|n| n.child("ser").is_element());
        let group = groups.next()?;
        // Keep combination charts intact until we can edit all their plot groups.
        if groups.next().is_some() {
            return None;
        }
        let kind = match group.tag() {
            "barChart" | "bar3DChart" if group.child("barDir").a("val") == "bar" => Kind::Bar,
            "barChart" | "bar3DChart" => Kind::Column,
            "lineChart" | "line3DChart" => Kind::Line,
            "pieChart" | "pie3DChart" => Kind::Pie,
            "doughnutChart" => Kind::Doughnut,
            "areaChart" | "area3DChart" => Kind::Area,
            "scatterChart" => Kind::Scatter,
            _ => return None,
        };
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
        let mut data = Self::starter(false);
        data.kind = kind;
        data.title = title(chart);
        data.categories.clear();
        data.series.clear();
        data.legend = chart.child("legend").is_element();
        let grouping = group.child("grouping").a("val");
        data.percent = grouping == "percentStacked";
        data.stacked = data.percent || grouping == "stacked";
        data.labels = group.find("showVal").yes("val") || group.find("showPercent").yes("val");
        let mut axes = plot
            .children()
            .filter(|n| matches!(n.tag(), "catAx" | "valAx" | "dateAx"));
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
        for (i, s) in group.children().filter(|n| n.tag() == "ser").enumerate() {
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
        let mut data = Self::starter(false);
        data.kind = match root.a("class").rsplit(':').next()? {
            "bar" if props.yes("vertical") => Kind::Bar,
            "bar" => Kind::Column,
            "line" => Kind::Line,
            "circle" => Kind::Pie,
            "ring" => Kind::Doughnut,
            "area" => Kind::Area,
            "scatter" => Kind::Scatter,
            _ => return None,
        };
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
                        color: accent(j),
                    })
                } else {
                    data.series.get_mut(j)?.values.push(v.parse().unwrap_or(0.))
                }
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
