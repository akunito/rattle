use super::{attrs, months, texts, words};

#[test]
fn bars_start_at_zero_and_go_down_below_it() {
    let chart = months(&[[Some(4.0), Some(-2.0), None, Some(0.0)]]).bar(&words()).unwrap();
    assert_eq!(texts(&chart, "number"), ["-2", "0", "2", "4"]);
    assert_eq!(attrs(&chart, "bar", "y"), ["16", "226.67", "226.67"], "the missing one has no bar");
    assert_eq!(attrs(&chart, "bar", "height"), ["210.67", "105.33", "0"]);
    assert_eq!(attrs(&chart, "bar", "x"), ["78", "218", "498"]);
    assert_eq!(attrs(&chart, "zero", "d"), ["M64 226.67H624"]);
    let high = months(&[[Some(1_001.0), Some(1_009.0), None, None]]).bar(&words()).unwrap();
    assert_eq!(texts(&high, "number")[0], "0", "zero is on the scale, or the lengths would mislead");
}

#[test]
fn bars_stand_side_by_side_and_differ_without_their_colours() {
    let chart = months(&[[Some(1.0); 4]; 6]).bar(&words()).unwrap();
    let x: Vec<f64> = attrs(&chart, "bar", "x").iter().map(|x| x.parse().unwrap()).collect();
    let wide: f64 = attrs(&chart, "bar", "width")[0].parse().unwrap();
    assert!((x[4] - x[0] - wide).abs() < 0.02, "the second series beside the first: {x:?}");
    assert!(x[20] + wide < x[1], "and all six before the next label");
    let fills = attrs(&chart, "bar", "fill");
    let expected = ["currentColor", "url(#sales-hatch-1)", "url(#sales-hatch-2)"];
    assert_eq!([fills[0], fills[4], fills[8]], expected);
    let html = ui::render::render_to_string(&chart);
    let hatches = html.split("<pattern ").skip(1).map(|hatch| hatch.split_once("</pattern>").unwrap().0);
    let looks: Vec<&str> = hatches.map(|hatch| hatch.split_once("width=").unwrap().1).collect();
    assert_eq!(looks.len(), 5);
    for (at, look) in looks.iter().enumerate() {
        assert!(!looks[..at].contains(look), "hatch {at} looks like another");
    }
    assert_eq!(texts(&chart, "legend"), ["TeaMilkRiceSaltCornEggs"]);
}

#[test]
fn the_bars_of_a_label_fill_four_fifths_of_its_room() {
    let one = months(&[[Some(1.0); 4]]).bar(&words()).unwrap();
    assert_eq!(attrs(&one, "bar", "width"), ["112"; 4], "140 for each label");
    let two = months(&[[Some(1.0); 4]; 2]).bar(&words()).unwrap();
    assert_eq!(attrs(&two, "bar", "width"), ["56"; 8]);
}

#[test]
fn a_hatching_has_the_name_its_bars_ask_for() {
    let html = ui::render::render_to_string(&months(&[[Some(1.0); 4]; 6]).bar(&words()).unwrap());
    for (series, gap, turn) in [(1, 6, 45), (2, 6, 135), (3, 6, 0), (4, 6, 90), (5, 11, 45)] {
        let pattern = format!(
            "<pattern id=\"sales-hatch-{series}\" data-series=\"{series}\" width=\"{gap}\" height=\"{gap}\" \
             patternUnits=\"userSpaceOnUse\" patternTransform=\"rotate({turn})\">\
             <rect width=\"{gap}\" height=\"3\" fill=\"currentColor\""
        );
        assert!(html.contains(&pattern), "{pattern} is not in {html}");
    }
}
