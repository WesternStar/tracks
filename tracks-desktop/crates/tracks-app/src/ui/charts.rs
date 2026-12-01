//! Charts drawn as SVG, with a hover readout and a table view.

use dioxus::prelude::*;

use crate::view::Chart;

const WIDTH: f64 = 640.0;
const HEIGHT: f64 = 220.0;
const LEFT: f64 = 40.0;
const RIGHT: f64 = 8.0;
const TOP: f64 = 10.0;
const BOTTOM: f64 = 36.0;

/// A line series: which series it is, its points as an SVG list, and the
/// same points as numbers.
type Trace = (usize, String, Vec<(f64, f64)>);

/// The top of the vertical axis and the gap between its grid lines: round
/// numbers that fit the largest value in at most five steps.
pub fn axis(max: f64) -> (f64, f64) {
    if max <= 0.0 {
        return (1.0, 1.0);
    }
    let rough = max / 4.0;
    let magnitude = 10f64.powf(rough.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|unit| unit * magnitude)
        .find(|step| *step >= rough)
        .unwrap_or(10.0 * magnitude)
        .max(1.0);
    ((max / step).ceil() * step, step)
}

fn number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

/// A bar from the baseline up to `y`, with the top corners rounded.
fn bar_path(x: f64, y: f64, width: f64, baseline: f64) -> String {
    let r = 4f64.min(width / 2.0).min(baseline - y).max(0.0);
    format!(
        "M{x:.1},{baseline:.1} V{:.1} Q{x:.1},{y:.1} {:.1},{y:.1} H{:.1} Q{:.1},{y:.1} {:.1},{:.1} V{baseline:.1} Z",
        y + r,
        x + r,
        x + width - r,
        x + width,
        x + width,
        y + r,
    )
}

/// One chart. `onpick` makes the bars selectable and reports the chosen
/// position along the horizontal axis.
#[component]
pub fn ChartView(
    chart: Chart,
    onpick: Option<EventHandler<usize>>,
    picked: Option<usize>,
) -> Element {
    let mut hover = use_signal(|| None::<usize>);
    let count = chart.labels.len();
    if count == 0
        || chart
            .series
            .iter()
            .all(|s| s.values.iter().all(|v| *v == 0.0))
    {
        return rsx! {
            figure { class: "chart card", "data-chart": "{chart.id}",
                figcaption { "{chart.title}" }
                p { class: "empty", "Nothing to chart yet." }
            }
        };
    }

    let max = chart
        .series
        .iter()
        .flat_map(|s| s.values.iter().copied())
        .fold(0.0, f64::max);
    let (top, step) = axis(max);
    let plot_width = WIDTH - LEFT - RIGHT;
    let baseline = HEIGHT - BOTTOM;
    let plot_height = baseline - TOP;
    let y_of = |value: f64| baseline - value / top * plot_height;
    let slot = plot_width / count as f64;
    let centre = |index: usize| LEFT + slot * (index as f64 + 0.5);

    let ticks: Vec<(f64, String)> = (0..=(top / step).round() as usize)
        .map(|i| i as f64 * step)
        .map(|value| (y_of(value), number(value)))
        .collect();
    // Label every nth position so labels do not collide.
    let label_every = (count as f64 * 44.0 / plot_width).ceil().max(1.0) as usize;
    let x_labels: Vec<(f64, String)> = chart
        .labels
        .iter()
        .enumerate()
        .filter(|(index, _)| (count - 1 - index) % label_every == 0)
        .map(|(index, label)| (centre(index), label.clone()))
        .collect();

    let kinds = chart.series.len() as f64;
    let bar_width = ((slot * 0.72 - 2.0 * (kinds - 1.0)) / kinds).clamp(1.0, 24.0);
    let group_width = bar_width * kinds + 2.0 * (kinds - 1.0);
    let mut bars: Vec<(usize, String)> = Vec::new();
    let mut lines: Vec<Trace> = Vec::new();
    for (which, series) in chart.series.iter().enumerate() {
        if chart.line {
            let points: Vec<(f64, f64)> = series
                .values
                .iter()
                .enumerate()
                .map(|(i, v)| (centre(i), y_of(*v)))
                .collect();
            let path = points
                .iter()
                .map(|(x, y)| format!("{x:.1},{y:.1}"))
                .collect::<Vec<_>>();
            lines.push((which, path.join(" "), points));
        } else {
            for (index, value) in series.values.iter().enumerate().filter(|(_, v)| **v > 0.0) {
                let x = centre(index) - group_width / 2.0 + which as f64 * (bar_width + 2.0);
                bars.push((which, bar_path(x, y_of(*value), bar_width, baseline)));
            }
        }
    }

    let describe = |index: usize| {
        let mut parts: Vec<String> = chart
            .series
            .iter()
            .map(|series| format!("{} {}", series.name, number(series.values[index])))
            .collect();
        if let Some((name, values)) = &chart.extra {
            parts.push(format!("{name} {}", values[index]));
        }
        format!(
            "{} {}: {}",
            chart.x_title,
            chart.labels[index],
            parts.join(", ")
        )
    };
    let readout = match hover().or(picked).filter(|index| *index < count) {
        Some(index) => describe(index),
        None => "Point at the chart to read a value.".to_owned(),
    };
    let marked = hover().or(picked);
    let selectable = onpick.is_some();

    rsx! {
        figure { class: "chart card", "data-chart": "{chart.id}",
            figcaption { "{chart.title}" }
            if !chart.note.is_empty() {
                p { class: "footnote", "{chart.note}" }
            }
            if chart.series.len() > 1 {
                div { class: "legend",
                    for (which , series) in chart.series.iter().enumerate() {
                        span { key: "{series.name}",
                            span { class: "swatch series-{which}" }
                            "{series.name}"
                        }
                    }
                }
            }
            p { class: "readout", "aria-live": "polite", "{readout}" }
            svg {
                view_box: "0 0 {WIDTH} {HEIGHT}",
                role: "img",
                "aria-label": "{chart.title}",
                for (y , label) in ticks {
                    line { class: "grid", x1: "{LEFT}", x2: "{WIDTH - RIGHT}", y1: "{y}", y2: "{y}" }
                    text { class: "tick", x: "{LEFT - 6.0}", y: "{y + 3.5}", text_anchor: "end", "{label}" }
                }
                if let Some(index) = marked.filter(|index| *index < count) {
                    rect {
                        class: "band",
                        x: "{LEFT + slot * index as f64}",
                        y: "{TOP}",
                        width: "{slot}",
                        height: "{plot_height}",
                    }
                }
                for (which , d) in bars {
                    path { class: "series-{which}", d: "{d}" }
                }
                for (which , points , dots) in lines {
                    polyline { class: "trace series-{which}", points: "{points}" }
                    if let Some((x , y)) = marked.and_then(|index| dots.get(index).copied()) {
                        circle { class: "dot series-{which}", cx: "{x}", cy: "{y}", r: "4" }
                    }
                }
                for (x , label) in x_labels {
                    text { class: "tick", x: "{x}", y: "{baseline + 14.0}", text_anchor: "middle", "{label}" }
                }
                text { class: "axis-title", x: "{LEFT + plot_width / 2.0}", y: "{HEIGHT - 4.0}", text_anchor: "middle",
                    "{chart.x_title}"
                }
                // One full-height target per position: easier to hit than the mark.
                for index in 0..count {
                    rect {
                        key: "{index}",
                        class: if selectable { "hit pick" } else { "hit" },
                        "data-index": "{index}",
                        x: "{LEFT + slot * index as f64}",
                        y: "{TOP}",
                        width: "{slot}",
                        height: "{plot_height}",
                        onmouseenter: move |_| hover.set(Some(index)),
                        onmouseleave: move |_| hover.set(None),
                        onclick: move |_| {
                            if let Some(onpick) = onpick {
                                onpick.call(index);
                            }
                        },
                    }
                }
            }
            details {
                summary { "Show as a table" }
                table {
                    thead {
                        tr {
                            th { "{chart.x_title}" }
                            for series in chart.series.iter() {
                                th { key: "{series.name}", "{series.name}" }
                            }
                            if let Some((name , _)) = &chart.extra {
                                th { "{name}" }
                            }
                        }
                    }
                    tbody {
                        for (index , label) in chart.labels.iter().enumerate() {
                            tr { key: "{index}",
                                td { "{label}" }
                                for series in chart.series.iter() {
                                    td { key: "{series.name}", {number(series.values[index])} }
                                }
                                if let Some((_ , values)) = &chart.extra {
                                    td { "{values[index]}" }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::axis;

    #[test]
    fn axis_tops_are_round_and_cover_the_data() {
        assert_eq!(axis(0.0), (1.0, 1.0));
        assert_eq!(axis(1.0), (1.0, 1.0));
        assert_eq!(axis(3.0), (3.0, 1.0));
        assert_eq!(axis(7.0), (8.0, 2.0));
        assert_eq!(axis(37.0), (40.0, 10.0));
        assert_eq!(axis(180.0), (200.0, 50.0));
        for max in 1..500 {
            let (top, step) = axis(f64::from(max));
            assert!(
                top >= f64::from(max) && top / step <= 5.0,
                "{max}: {top} by {step}"
            );
        }
    }
}
