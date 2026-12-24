// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! What every chart has: its title, its axis, its legend and its table.

use super::{attr, attrs, months, parts, texts, words};
use crate::Chart;
use ui::element::Element;

fn tags(children: &[Element]) -> Vec<&str> {
    children.iter().map(|child| if let Element::Node(node) = child { node.tag() } else { "text" }).collect()
}

fn fill(child: &Element) -> Option<&str> {
    if let Element::Node(node) = child { attr(node, "fill") } else { None }
}

#[test]
fn the_axis_has_a_line_and_a_number_for_each_step() {
    let chart = months(&[[Some(0.0), Some(4.0), Some(-2.0), None]]).bar(&words()).unwrap();
    assert_eq!(attrs(&chart, "grid", "d"), ["M64 332H624", "M64 121.33H624", "M64 16H624"]);
    assert_eq!(attrs(&chart, "grid", "stroke-opacity"), ["0.2"; 3]);
    assert_eq!(attrs(&chart, "zero", "stroke-opacity"), ["1"], "the line of zero is the strong one");
    assert_eq!(attrs(&chart, "number", "x"), ["56"; 4]);
    assert_eq!(attrs(&chart, "number", "y"), ["336", "230.67", "125.33", "20"]);
    assert_eq!(attrs(&chart, "number", "text-anchor"), ["end"; 4]);
    assert_eq!(attrs(&chart, "label", "x"), ["134", "274", "414", "554"], "each under the middle of its place");
    assert_eq!(attrs(&chart, "label", "y"), ["352"; 4]);
    assert_eq!(attrs(&chart, "label", "text-anchor"), ["middle"; 4]);
}

#[test]
fn a_figure_has_its_title_its_parts_and_its_size() {
    let drawn = months(&[[Some(1.0); 4]]).line(&words()).unwrap();
    let Element::Node(root) = &drawn else { panic!("no figure") };
    assert_eq!((root.tag(), attr(root, "data-chart")), ("figure", Some("line")));
    assert_eq!(tags(root.children()), ["figcaption", "svg", "div"], "one series needs no legend");
    assert_eq!(texts(&drawn, "title"), ["Sales"]);
    assert_eq!(attrs(&drawn, "drawing", "viewBox"), ["0 0 640 360"]);
    let style = attrs(&drawn, "numbers", "style")[0];
    assert!(style.contains("position:absolute") && style.contains("clip-path:inset(50%)"), "the table is not seen");
    let Element::Node(table) = &parts(&drawn, "numbers")[0].children()[0] else { panic!("no table") };
    assert_eq!(tags(table.children()), ["caption", "thead", "tbody"]);
    let html = ui::render::render_to_string(&drawn);
    assert!(html.contains("<caption>Sales</caption>"), "{html}");
    assert!(html.contains("<th scope=\"col\">Tea</th>") && html.contains("<th scope=\"row\">Jan</th>"), "{html}");

    let two = months(&[[Some(1.0); 4]; 2]).size(10, 500);
    for (chart, kind) in [(two.bar(&words()), "bar"), (two.pie(&words()), "pie")] {
        let chart = chart.unwrap();
        assert_eq!(attrs(&chart, "root", "data-chart"), [kind]);
        assert_eq!(attrs(&chart, "legend", "aria-hidden"), ["true"], "the table says it already");
        assert_eq!(attrs(&chart, "drawing", "viewBox"), ["0 0 160 500"]);
    }
}

#[test]
fn a_legend_shows_what_the_chart_is_drawn_with() {
    let chart = months(&[[Some(1.0); 4]; 2]);
    let (line, bar) = (chart.line(&words()).unwrap(), chart.bar(&words()).unwrap());
    let of_line = attrs(&line, "mark", "transform");
    assert_eq!(of_line[of_line.len() - 2..], ["translate(16 8)"; 2], "in the middle of the swatch");
    assert_eq!(attrs(&line, "line", "d")[2..], ["M0 8H32"; 2]);
    assert_eq!(attrs(&line, "line", "fill"), ["none"; 4]);
    assert!(parts(&bar, "line").is_empty() && parts(&bar, "mark").is_empty());
    let swatches: Vec<_> = parts(&bar, "swatch").into_iter().map(|swatch| swatch.children()).collect();
    let fills: Vec<_> = swatches.iter().map(|drawn| drawn.first().and_then(fill)).collect();
    assert_eq!(fills, [Some("currentColor"), Some("url(#sales-hatch-1)")]);
    assert_eq!(attrs(&bar, "legend-item", "data-series"), ["0", "1"]);
    assert_eq!(attrs(&bar, "series", "data-series"), ["0", "1"]);
}

#[test]
fn a_chart_without_series_or_labels_is_drawn() {
    for chart in [months(&[]), Chart::new("none", "None", &[]).series("Tea", &[Some(1.0)])] {
        for drawn in [chart.line(&words()).unwrap(), chart.bar(&words()).unwrap(), chart.pie(&words()).unwrap()] {
            assert_eq!(texts(&drawn, "missing"), ["No data"]);
            assert_eq!((attrs(&drawn, "missing", "x"), attrs(&drawn, "missing", "y")), (vec!["320"], vec!["180"]));
            assert!(parts(&drawn, "bar").is_empty() && parts(&drawn, "mark").is_empty());
        }
    }
}
