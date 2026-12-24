# ui-charts

Line, bar and pie charts, drawn as SVG from plain data. A chart is an element tree of [`ui`](../ui/README.md): a page made on a server has it without any script, and every renderer shows it.

## Use

```rust
use ui_charts::{Chart, Words};

let words = Words {
    number: &|number| format!("{number}"),
    percent: &|share| format!("{:.0}%", share * 100.0),
    label: "Month",
    share: "Share",
    missing: "No data",
};
let chart = Chart::new("sales", "Sales", &["Jan", "Feb", "Mar"])
    .series("Tea", &[Some(3.0), None, Some(5.0)])
    .series("Milk", &[Some(1.0), Some(-2.0), Some(4.0)]);
let lines = chart.line(&words)?;
let bars = chart.bar(&words)?;
```

## What it does

| File | What it holds |
|---|---|
| [`src/lib.rs`](src/lib.rs) | `Chart`: the labels and series, the title, the legend and the table |
| [`src/scale.rs`](src/scale.rs) | `Scale`: round numbers around the data, also for no number, one number, and very large or nearly equal ones |
| [`src/line.rs`](src/line.rs) | Lines with a mark at each number; a missing value leaves a gap |
| [`src/bar.rs`](src/bar.rs) | Bars side by side, always from zero, down for negative numbers |
| [`src/pie.rs`](src/pie.rs) | The first series as shares of a whole; what is missing, zero or negative gets no slice |
| [`src/draw.rs`](src/draw.rs) | Marks, dashes, hatching and the axis |
| `src/tests.rs` and [`src/tests/`](src/tests/) | The tests |

- **Without colours.** Lines differ by their marks and dashes, bars and slices by their hatching. Everything is drawn in `currentColor`; to add colours, set `color` on `[data-series="0"]`, `[data-series="1"]` and so on.
- **For a screen reader.** The drawing and the legend are hidden from it. It gets a table with the same numbers, which the eye does not see.
- **Words.** Numbers, percentages and headings are written by the app, in the user's language.
- **Room.** A chart takes the width it gets and keeps its proportions (`size`). Labels are left out evenly when there is less than 72 units for each. The width of text is not measured, so a longer label can still touch the next one.

## Tests

`stack/test.sh ui-charts` runs them. `stack/controls.py ui-charts` breaks each behaviour on purpose and checks that exactly its test fails.
