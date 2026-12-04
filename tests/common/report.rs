//! Numbers for the report (`report/`): the tables, curves and single values a test measures,
//! written as text files the report's LaTeX reads.
//!
//! They go where `VIBE_RATIONS_REPORT_DATA` points, which the report's generator sets for each
//! experiment it runs (`report/report.py`, `report/README.md`), and to `out/report/<study>/`
//! otherwise, so that the committed data change only through the generator. A table is a CSV
//! file of its rows in the order they were added; a file holds the rows of one process, so run
//! a whole experiment at a time, one test thread, as the generator does. Nothing here depends
//! on the clock or the machine: the same commit gives the same files, and a difference after a
//! change is the change's.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// The environment variable naming the directory the files go to.
pub const DATA_VARIABLE: &str = "VIBE_RATIONS_REPORT_DATA";

/// A cell of a table.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Text(String),
    Number(f64),
    Count(i64),
}

impl From<&str> for Cell {
    fn from(s: &str) -> Self {
        Cell::Text(s.to_string())
    }
}

impl From<String> for Cell {
    fn from(s: String) -> Self {
        Cell::Text(s)
    }
}

impl From<&String> for Cell {
    fn from(s: &String) -> Self {
        Cell::Text(s.clone())
    }
}

impl From<f64> for Cell {
    fn from(x: f64) -> Self {
        Cell::Number(x)
    }
}

impl From<usize> for Cell {
    fn from(n: usize) -> Self {
        Cell::Count(n as i64)
    }
}

impl From<i32> for Cell {
    fn from(n: i32) -> Self {
        Cell::Count(n as i64)
    }
}

impl From<bool> for Cell {
    fn from(b: bool) -> Self {
        Cell::Text(if b { "yes" } else { "no" }.to_string())
    }
}

impl Cell {
    /// As the CSV holds it: numbers to six significant digits, as the report's other data
    /// files (single precision carries seven), text without the separators.
    fn text(&self) -> String {
        match self {
            Cell::Text(s) => {
                assert!(
                    !s.contains([',', '\n', '"']),
                    "a cell can't hold a comma, a quote or a line break: {s:?}"
                );
                s.clone()
            }
            Cell::Number(x) if x.is_finite() => format!("{x:.5e}"),
            Cell::Number(x) if x.is_nan() => "nan".to_string(),
            Cell::Number(x) => if *x > 0.0 { "inf" } else { "-inf" }.to_string(),
            Cell::Count(n) => n.to_string(),
        }
    }
}

/// Where a study's files go: `Report::new("lamb")` in a test of the report.
#[derive(Clone, Copy, Debug)]
pub struct Report {
    /// The study's name: its directory under `out/report/` when the generator isn't running.
    study: &'static str,
}

type Rows = Vec<Vec<String>>;

/// The tables this process has added rows to, by file: each one's columns and rows.
static TABLES: Mutex<BTreeMap<PathBuf, (Vec<String>, Rows)>> = Mutex::new(BTreeMap::new());

/// Serialises [`Report::value`]'s read, change and write of `values.json`.
static VALUES: Mutex<()> = Mutex::new(());

/// The extreme value this process has given [`Report::worst`] and [`Report::range`] for each
/// file and key.
static EXTREMES: Mutex<BTreeMap<(PathBuf, String), f64>> = Mutex::new(BTreeMap::new());

impl Report {
    pub fn new(study: &'static str) -> Self {
        Self { study }
    }

    /// The directory the files go to, made if need be.
    pub fn dir(&self) -> PathBuf {
        let dir = std::env::var_os(DATA_VARIABLE)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("out/report").join(self.study));
        std::fs::create_dir_all(&dir).expect("a directory for the report's data");
        dir
    }

    /// Adds a row to the table `name`, written whole to `name`.csv each time, so that the
    /// file holds this run's rows and no others. Every row of a table names the same columns.
    pub fn row(&self, name: &str, cells: &[(&str, Cell)]) {
        let path = self.dir().join(format!("{name}.csv"));
        let mut tables = TABLES.lock().unwrap_or_else(|e| e.into_inner());
        let columns: Vec<String> = cells.iter().map(|(c, _)| c.to_string()).collect();
        let (header, rows) = tables
            .entry(path.clone())
            .or_insert_with(|| (columns.clone(), Vec::new()));
        assert_eq!(
            *header, columns,
            "table {name}: every row has the same columns"
        );
        rows.push(cells.iter().map(|(_, c)| c.text()).collect());
        let mut text = header.join(",");
        text.push('\n');
        for row in rows.iter() {
            text.push_str(&row.join(","));
            text.push('\n');
        }
        std::fs::write(path, text).expect("a table written");
    }

    /// Writes curves to `name`.csv, a column each, all of one length.
    pub fn curves(&self, name: &str, columns: &[(&str, &[f64])]) {
        let len = columns.first().map_or(0, |(_, v)| v.len());
        assert!(
            columns.iter().all(|(_, v)| v.len() == len),
            "curves {name}: columns of one length"
        );
        let mut text: String = columns
            .iter()
            .map(|(c, _)| c.to_string())
            .collect::<Vec<_>>()
            .join(",");
        text.push('\n');
        for m in 0..len {
            let cells: Vec<String> = columns
                .iter()
                .map(|(_, v)| Cell::Number(v[m]).text())
                .collect();
            text.push_str(&cells.join(","));
            text.push('\n');
        }
        std::fs::write(self.dir().join(format!("{name}.csv")), text).expect("curves written");
    }

    /// [`Report::curves`] of columns thinned to about `points` samples each ([`thinned`]).
    pub fn thin_curves(&self, name: &str, columns: &[(&str, &[f64])], points: usize) {
        let thin = thinned(columns, points);
        let borrowed: Vec<(&str, &[f64])> = thin
            .iter()
            .map(|(c, v)| (c.as_str(), v.as_slice()))
            .collect();
        self.curves(name, &borrowed);
    }

    /// Sets `key` in `values.json`, the single numbers the report's prose quotes
    /// (`\val{section/experiment/key}`), keeping the file's other keys, sorted. A key that ends
    /// in `_percent` holds per cent, as the prose shows it; the tables hold fractions.
    pub fn value(&self, key: &str, value: impl Into<Cell>) {
        let _guard = VALUES.lock().unwrap_or_else(|e| e.into_inner());
        let path = self.dir().join("values.json");
        let mut values: BTreeMap<String, serde_json::Value> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let entry = match value.into() {
            Cell::Text(s) => serde_json::Value::from(s),
            Cell::Count(n) => serde_json::Value::from(n),
            // Through the same six digits as the tables, so that both quote one number.
            Cell::Number(x) => serde_json::Value::from(
                format!("{x:.5e}")
                    .parse::<f64>()
                    .expect("a finite value for the report"),
            ),
        };
        values.insert(key.to_string(), entry);
        let mut text = serde_json::to_string_pretty(&values).expect("values as JSON");
        text.push('\n');
        std::fs::write(path, text).expect("values written");
    }

    /// Raises `key` in `values.json` to `value`, or sets it: the worst of the cases a check
    /// runs, for the prose to quote one number. Like a table, it counts this run's cases only.
    pub fn worst(&self, key: &str, value: f64) {
        self.extreme(key, value, f64::max);
    }

    /// Widens the range from `key`_least to `key`_most in `values.json` to hold `value`: what
    /// a group of cases spans, for the prose to quote both ends.
    pub fn range(&self, key: &str, value: f64) {
        self.extreme(&format!("{key}_least"), value, f64::min);
        self.extreme(&format!("{key}_most"), value, f64::max);
    }

    /// Sets `key` to `pick` of `value` and what this run has given the key before.
    fn extreme(&self, key: &str, value: f64, pick: fn(f64, f64) -> f64) {
        let path = self.dir().join("values.json");
        let mut extremes = EXTREMES.lock().unwrap_or_else(|e| e.into_inner());
        let entry = extremes.entry((path, key.to_string())).or_insert(value);
        *entry = pick(*entry, value);
        let value = *entry;
        drop(extremes);
        self.value(key, value);
    }
}

/// Every `stride`-th sample of each column, with the last one: curves thinned for plotting. A
/// smooth trace needs a few hundred points, not every time step.
pub fn thinned(columns: &[(&str, &[f64])], points: usize) -> Vec<(String, Vec<f64>)> {
    let len = columns.first().map_or(0, |(_, v)| v.len());
    let stride = len.div_ceil(points.max(1)).max(1);
    columns
        .iter()
        .map(|(c, v)| {
            let mut out: Vec<f64> = v.iter().step_by(stride).copied().collect();
            if !(len - 1).is_multiple_of(stride) {
                out.push(v[len - 1]);
            }
            (c.to_string(), out)
        })
        .collect()
}

/// The least-squares slope of ln y against ln x: the order p of y ∝ xᵖ.
pub fn order_of(x: &[f64], y: &[f64]) -> f64 {
    assert!(x.len() == y.len() && x.len() >= 2, "two points or more");
    let n = x.len() as f64;
    let (lx, ly): (Vec<f64>, Vec<f64>) = x.iter().zip(y).map(|(a, b)| (a.ln(), b.ln())).unzip();
    let (mx, my) = (lx.iter().sum::<f64>() / n, ly.iter().sum::<f64>() / n);
    let sxy: f64 = lx.iter().zip(&ly).map(|(a, b)| (a - mx) * (b - my)).sum();
    let sxx: f64 = lx.iter().map(|a| (a - mx).powi(2)).sum();
    sxy / sxx
}
