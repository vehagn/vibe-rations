//! The page's settings form and its commands. The configuration's text stays the source of
//! truth: [`settings`] reads what it sets, defaults filled in, for the form to show, and
//! [`edit`] writes the form's changes back into the text, keeping its comments and layout.
//! [`commands`] are the command lines that run the configuration without the page, on
//! this machine or another, [`estimate_time`] how long it takes on each kind of machine
//! ([`profiles`]), and [`synthetic`] makes the pair of configurations a synthetic inversion
//! needs.

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::path::Path;
use toml_edit::{
    Array, ArrayOfTables, DocumentMut, InlineTable, Item, Key, Table, TableLike, Value,
};
use vibe_rations::config::{
    Coefficients, Config, Format, InversionConfig, SourceConfig, Spacing, WaveletConfig,
    default_courant,
};
use vibe_rations::inversion::shared_operator;
use vibe_rations::machine::Ran;
use vibe_rations::memory::{Preview, counted};
use vibe_rations::misfit::Measure;
use vibe_rations::simd::Subnormals;
use vibe_rations::source::Mechanism;
use vibe_rations::speed::{GPU_GRADIENT_RUNS, GRADIENT_RUNS, INSIDE_A_SURFACE, REBUILT};

/// What a configuration sets, with every default filled in, as JSON for the form.
pub fn settings(text: &str) -> Result<Json> {
    let c = Config::from_toml(text)?;
    let spacing = match c.grid.spacing {
        Spacing::Uniform(h) => [h; 3],
        Spacing::PerAxis(h) => h,
    };
    let sources: Vec<Json> = c
        .sources
        .iter()
        .map(|s| {
            let (kind, frequency, delay) = match s.wavelet {
                WaveletConfig::Ricker { frequency, delay } => ("ricker", frequency, delay),
                WaveletConfig::Gaussian { frequency, delay } => ("gaussian", frequency, delay),
            };
            let given = mechanisms_given(s);
            json!({
                "position": s.position,
                "wavelet": kind,
                "frequency": frequency,
                "delay": delay,
                "mechanism": given.first().copied().unwrap_or("none"),
                "mechanisms": given.len(),
                "explosion": s.explosion,
                "force": s.force,
                "double_couple": s.double_couple,
                "moment": s.moment,
            })
        })
        .collect();
    let receivers = c.receivers.positions()?.len();
    let snapshots = snapshots_json(&c);
    let inversion = match &c.inversion {
        Some(i) => inversion_json(i),
        None => Json::Null,
    };
    Ok(json!({
        "grid": { "points": c.grid.points, "spacing": spacing },
        "time": {
            "duration": c.time.duration,
            "dt": c.time.dt,
            "courant": c.time.courant,
            "default_courant": default_courant(c.scheme.order, c.scheme.remove_time_dispersion),
        },
        "scheme": {
            "order": c.scheme.order,
            "coefficients": match c.scheme.coefficients {
                Coefficients::Taylor => "taylor",
                Coefficients::Optimised => "optimised",
            },
            "remove_time_dispersion": c.scheme.remove_time_dispersion,
            "optimised_for": c.scheme.optimised_for,
        },
        "boundary": {
            "pml_width": c.boundary.pml_width,
            "free_surface": c.boundary.free_surface,
            "pml_sponge": c.boundary.pml_sponge,
            "surface_slope": c.boundary.surface_slope,
            "pml_vp_max": c.boundary.pml_vp_max,
        },
        "output": { "record_every": c.output.record_every, "dir": c.output.dir },
        "snapshots": snapshots,
        "sources": sources,
        "receivers": {
            "components": c.receivers.components.iter().map(|c| c.name()).collect::<Vec<_>>(),
            "count": receivers,
            "lines": c.receivers.lines,
            "points": c.receivers.points,
        },
        // A quality factor left out is null, and so is inf (JSON has no infinity): either
        // way nothing is lost through it.
        "model": {
            "files": c.model.files.is_some(),
            "attenuates": c.model.attenuates(),
            "interfaces": c.model.interfaces,
            "layers": c.model.layers.iter().map(|l| json!({
                "top": l.top, "vp": l.vp, "vs": l.vs, "rho": l.rho, "qp": l.qp, "qs": l.qs,
            })).collect::<Vec<_>>(),
            "spheres": c.model.spheres.iter().map(|s| json!({
                "center": s.center, "radius": s.radius, "vp": s.vp, "vs": s.vs, "rho": s.rho,
                "qp": s.qp, "qs": s.qs,
            })).collect::<Vec<_>>(),
        },
        "attenuation": attenuation_json(&c),
        "inversion": inversion,
        "inversion_defaults": inversion_json(&default_inversion()),
        // The highest of the sources' dominant frequencies (null without a source): the
        // corner a first [[inversion.stage]] the form adds halves.
        "source_frequency": Measure::source_frequency(&c).ok().filter(|f| *f > 0.0),
    }))
}

/// Why [`settings`] can't read `text`, and where, for the page's editor to say under it
/// and select; None if it reads. `message` is the reason in one line, and an error with a
/// place has `line` and `column` (from 1, in characters) and `from` and `to` (offsets in
/// UTF-16 code units, the unit of a textarea's selection), as [`place`] finds them. toml
/// gives a place, a span of bytes, for its own parse errors and for what `Config` refuses
/// as it is read: an unknown key (`deny_unknown_fields`) at the key, a value of the wrong
/// type at the value, a missing key at its table's header. What is found wrong after the
/// reading (a receivers' line of no receivers) has no place, and the message alone; nor has
/// a table missing from the root, whose span is empty at the start of the text.
pub fn config_error(text: &str) -> Option<Json> {
    let e = settings(text).err()?;
    let place_of = e
        .downcast_ref::<toml::de::Error>()
        .and_then(|toml| Some((toml, toml.span()?)));
    let Some((toml, span)) = place_of else {
        // Without a span, toml's own words name the key instead ("in `grid.points`").
        return Some(json!({ "message": one_line(&format!("{e:#}")) }));
    };
    // The root's span, empty at the start, is no place to show: the first line is a comment
    // in every example, and nothing there is wrong.
    if span == (0..0) {
        return Some(json!({ "message": one_line(toml.message()) }));
    }
    // With one, the place says where, so the message is toml's alone, without its Display's
    // line, column and quoted source.
    let (line, column, from) = place(text, span.start);
    let to = place(text, span.end.max(span.start)).2;
    Some(json!({
        "message": one_line(toml.message()),
        "line": line,
        "column": column,
        "from": from,
        "to": to,
    }))
}

/// An error's lines as one, for the line under the editor.
fn one_line(message: &str) -> String {
    let lines: Vec<&str> = message
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    lines.join(": ")
}

/// Where byte `at` of `text` is, as a textarea holding the text shows it: its line and
/// column, from 1 and counted in characters (Unicode scalar values), and its offset in
/// UTF-16 code units, the unit of a textarea's selection (HTML's selection APIs count in
/// the code units of its value). That value has its newlines normalised (CRLF, then a lone
/// CR, become LF), so each break is one unit, and a place on the LF of a CRLF is the
/// break's. A place inside a character is that character's, and one past the end is the end.
fn place(text: &str, at: usize) -> (usize, usize, usize) {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let bytes = text.as_bytes();
    if at > 0 && bytes[at - 1] == b'\r' && bytes.get(at) == Some(&b'\n') {
        at -= 1;
    }
    let (mut line, mut column, mut units) = (1, 1, 0);
    let mut chars = text[..at].chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' || c == '\n' {
            if c == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            (line, column) = (line + 1, 1);
            units += 1;
        } else {
            column += 1;
            units += c.len_utf16();
        }
    }
    (line, column, units)
}

/// `[attenuation]`, with what a `band` and a `reference_frequency` left out take
/// (`default_band`, `default_reference`: [`attenuation_defaults`]; null without them).
fn attenuation_json(c: &Config) -> Json {
    let a = &c.attenuation;
    let defaults = attenuation_defaults(c);
    json!({
        "mechanisms": a.mechanisms,
        "band": a.band,
        "reference_frequency": a.reference_frequency,
        "default_band": defaults.map(|(band, _)| band),
        "default_reference": defaults.map(|(_, reference)| reference),
    })
}

/// The band and the reference frequency of an `[attenuation]` that gives neither, as a run
/// takes them (`simulation::mechanisms`, the crate's own): Q held over the two decades up to
/// the sources' highest frequency, the model's speeds those at their dominant frequency.
/// None without a source, or with a wavelet a run refuses.
fn attenuation_defaults(c: &Config) -> Option<([f64; 2], f64)> {
    let wavelets = c
        .sources
        .iter()
        .map(|s| s.wavelet.wavelet())
        .collect::<Result<Vec<_>>>()
        .ok()
        .filter(|w| !w.is_empty())?;
    let highest = wavelets
        .iter()
        .map(|w| w.max_frequency())
        .fold(0.0, f64::max);
    let dominant = wavelets
        .iter()
        .map(|w| w.dominant_frequency())
        .fold(0.0, f64::max);
    Some(([highest / 100.0, highest], dominant))
}

/// The `[[snapshot]]`s, as the form and the page's first picture take them: `field`, `plane`
/// (xy, xz, yz or volume), `at` (metres along the plane's normal), `index` (the node there,
/// as a run rounds it; null for a volume, or a plane off the grid), `interval` (seconds),
/// `formats` (png, npy) and `clip` (null: the run's own).
fn snapshots_json(c: &Config) -> Vec<Json> {
    let grid = c.grid.grid().ok();
    c.snapshots
        .iter()
        .map(|s| {
            let index = s.plane.normal().zip(grid).and_then(|(a, g)| {
                let r = (s.at / g.h[a]).round();
                (0.0..g.n[a] as f64).contains(&r).then_some(r as usize)
            });
            let formats: Vec<&str> = s
                .formats
                .iter()
                .map(|f| match f {
                    Format::Png => "png",
                    Format::Npy => "npy",
                })
                .collect();
            json!({
                "field": s.field.name(),
                "plane": s.plane.name(),
                "at": s.at,
                "index": index,
                "interval": s.interval,
                "formats": formats,
                "clip": s.clip,
            })
        })
        .collect()
}

/// The keys a source's mechanism is given by, in the order a source's table has them in the
/// examples; `Config` takes exactly one (`SourceConfig::mechanism`).
const MECHANISMS: [&str; 4] = ["explosion", "force", "double_couple", "moment"];

/// The mechanisms `s` gives, in [`MECHANISMS`]' order: one, or none or several, which a run
/// refuses.
fn mechanisms_given(s: &SourceConfig) -> Vec<&'static str> {
    let given = [
        s.explosion.is_some(),
        s.force.is_some(),
        s.double_couple.is_some(),
        s.moment.is_some(),
    ];
    MECHANISMS
        .into_iter()
        .zip(given)
        .filter_map(|(m, g)| g.then_some(m))
        .collect()
}

/// `s`'s mechanism as `to` (a key of [`MECHANISMS`]), as JSON for [`edit`] to write: its own
/// value if `s` gives it, else the same source where `to` can say it (an explosion as a
/// moment tensor, an isotropic moment tensor as an explosion, a double couple as its moment
/// tensor), else the same size, the largest of the values it gives, as a force down or a
/// vertical strike-slip fault along x (Aki and Richards' strike 0, dip 90, rake 0: Mxy alone).
fn mechanism_as(s: &SourceConfig, to: &str) -> Result<Json> {
    let moment = s.mechanism().ok().and_then(|m| match m {
        Mechanism::Moment(m) => Some(m),
        Mechanism::Force(_) => None,
    });
    let largest = |values: &[f64]| values.iter().fold(0.0_f64, |a, v| a.max(v.abs()));
    let size = match (s.explosion, s.force, &s.double_couple, moment) {
        (Some(a), ..) => a.abs(),
        (_, Some(f), ..) => largest(&f),
        (_, _, Some(dc), _) => dc.m0.abs(),
        (.., Some(m)) => largest(&m),
        _ => 1.0,
    };
    Ok(match to {
        "explosion" => match (s.explosion, moment) {
            (Some(a), _) => json!(a),
            (_, Some(m)) if m[0] == m[1] && m[1] == m[2] && m[3..] == [0.0; 3] => json!(m[0]),
            _ => json!(size),
        },
        "force" => json!(s.force.unwrap_or([0.0, 0.0, size])),
        "double_couple" => match &s.double_couple {
            Some(dc) => json!(dc),
            None => json!({ "strike": 0.0, "dip": 90.0, "rake": 0.0, "m0": size }),
        },
        "moment" => match (&s.moment, moment) {
            (Some(m), _) => json!(m),
            (_, Some(mut m)) => {
                // A fault's tensor rounded to the largest component's seven figures: the sines
                // and cosines leave round-off (cos 90° is 6e-17, so 0.005 beside 8.7e13) that
                // reads as a value someone set, and the solver steps in single precision, which
                // keeps about seven. Seven also fit the field (-8.660254e13).
                if s.double_couple.is_some() && largest(&m) > 0.0 {
                    let e = largest(&m).log10().floor() as i32 - 6;
                    // k × 10^e, dividing for e < 0 so 0.001 reads as 0.001.
                    let scale = 10_f64.powi(e.abs());
                    m = m.map(|v| match e >= 0 {
                        true => (v / scale).round() * scale + 0.0,
                        false => (v * scale).round() / scale + 0.0,
                    });
                }
                let [xx, yy, zz, xy, xz, yz] = m;
                json!({ "xx": xx, "yy": yy, "zz": zz, "xy": xy, "xz": xz, "yz": yz })
            }
            _ => json!({ "xx": 0.0, "yy": 0.0, "zz": 0.0, "xy": size, "xz": 0.0, "yz": 0.0 }),
        },
        _ => bail!("no mechanism is called {to}; a source takes one of {MECHANISMS:?}"),
    })
}

/// Gives source `index` the mechanism `to` ([`mechanism_as`]) and no other, as `Config` needs:
/// written where the mechanism it had was (else before its wavelet), which goes with the
/// comments on its line and above it, since they describe it; blank lines above it stay.
/// Nothing changes if the source has `to` alone.
fn set_mechanism(doc: &mut DocumentMut, index: usize, to: &str) -> Result<()> {
    let config = Config::from_toml(&doc.to_string())?;
    let source = config.sources.get(index).with_context(|| {
        format!(
            "there is no source {}; there are {}",
            index + 1,
            config.sources.len()
        )
    })?;
    if mechanisms_given(source) == [to] {
        return Ok(());
    }
    let value = to_value(to, &mechanism_as(source, to)?)?;
    let table = doc
        .get_mut("source")
        .and_then(Item::as_array_of_tables_mut)
        .and_then(|a| a.get_mut(index))
        .context("sources are written as [[source]] tables")?;
    let keys: Vec<String> = table.iter().map(|(k, _)| k.to_string()).collect();
    let old = keys.iter().position(|k| MECHANISMS.contains(&k.as_str()));
    let at = old
        .or_else(|| keys.iter().position(|k| k == "wavelet"))
        .unwrap_or(keys.len());
    // The blank lines above the old mechanism, up to its first comment.
    let blank = old
        .and_then(|i| table.key(&keys[i]))
        .and_then(|k| k.leaf_decor().prefix())
        .and_then(|p| p.as_str())
        .map(|p| p[..p.find('#').unwrap_or(p.len())].to_string())
        .unwrap_or_default();
    for m in MECHANISMS {
        table.remove(m);
    }
    table.insert(to, Item::Value(value));
    if let Some(mut key) = table.key_mut(to) {
        key.leaf_decor_mut().set_prefix(blank);
    }
    let mut order: Vec<&str> = keys
        .iter()
        .map(String::as_str)
        .filter(|k| !MECHANISMS.contains(k))
        .collect();
    order.insert(at.min(order.len()), to);
    let rank = |k: &Key| order.iter().position(|o| *o == k.get());
    table.sort_values_by(|a, _, b, _| rank(a).cmp(&rank(b)));
    Ok(())
}

/// `[inversion]` as `invert` reads it when it says nothing but where the data are.
fn default_inversion() -> InversionConfig {
    toml::from_str("observed = \"observed\"").expect("the defaults parse")
}

/// `[inversion]` as the form shows it: the iterations it runs when it gives none and has no
/// stages (`InversionConfig::stages`), so the form shows the number, not a blank.
fn inversion_json(i: &InversionConfig) -> Json {
    let mut v = serde_json::to_value(i).expect("InversionConfig serialises");
    if let Ok([only]) = i.stages().as_deref()
        && i.stages.is_empty()
    {
        v["iterations"] = only.iterations.into();
    }
    v
}

/// Keys whose values are whole numbers, every one the configuration has (config.rs's `usize`
/// fields); every other number is written as a float, so that `frequency = 12` from the form
/// comes out as `12.0`. A whole number written as a float doesn't read: `mechanisms = 3.0`.
const INTEGER_KEYS: [&str; 12] = [
    "points",
    "order",
    "pml_width",
    "record_every",
    "count",
    "iterations",
    "memory",
    "mechanisms",
    "shot",
    "filter_order",
    "receiver_runs",
    "hessian_probes",
];

/// The configuration `text` with `edits` applied in turn: a JSON array of `{path, value}`.
///
/// A path is dotted keys, with numbers indexing arrays of tables: `scheme.order`,
/// `source.0.wavelet.frequency`, `model.layer.2.vp`. A `null` value removes the key (or that
/// table of the array, and the array with its last table); a path one past the end of an
/// array of tables appends the table its value describes. Tables and keys that don't exist yet
/// are added, a new section where the examples have theirs ([`section_position`]); everything
/// else in the text is left as it was, comments included.
/// `{path: "source.N", copy: M}` appends a copy of source M; `{path: "source.N", mechanism}`
/// gives source N that mechanism (explosion, force, double_couple or moment) in place of the
/// one it had ([`set_mechanism`]); `{path: "inversion.stage.N", insert: {...}}` puts the
/// table described before entry N of an array of tables (or after the last, for N its
/// length), the entries from N on, their own tables and comments with them, moving up one.
pub fn edit(text: &str, edits: &Json) -> Result<String> {
    let mut doc: DocumentMut = text.parse().context("the configuration isn't valid TOML")?;
    let edits = edits.as_array().context("edits must be a list")?;
    for e in edits {
        let path = e["path"].as_str().context("an edit needs a path")?;
        match (e["copy"].as_u64(), e["mechanism"].as_str(), e.get("insert")) {
            (Some(from), ..) => copy(doc.as_table_mut(), path, from as usize),
            (_, Some(to), _) => match path.strip_prefix("source.").map(str::parse::<usize>) {
                Some(Ok(index)) => set_mechanism(&mut doc, index, to),
                _ => Err(anyhow::anyhow!("a mechanism is a source's: source.N")),
            },
            (.., Some(entry)) => set_or_insert(doc.as_table_mut(), path, entry, true),
            _ => set(doc.as_table_mut(), path, &e["value"]),
        }
        .with_context(|| format!("setting {path}"))?;
    }
    Ok(doc.to_string())
}

/// Appends a copy of entry `from` of the array of tables at `path` (a key of the root), its
/// comments and formatting included.
fn copy(root: &mut dyn TableLike, path: &str, from: usize) -> Result<()> {
    let array = root
        .get_mut(path)
        .and_then(Item::as_array_of_tables_mut)
        .with_context(|| format!("{path} isn't an array of tables"))?;
    let mut table = array
        .get(from)
        .with_context(|| format!("{path} has no entry {}", from + 1))?
        .clone();
    table.set_position(None);
    array.push(table);
    Ok(())
}

/// Sets `path` under `table` to `v` (or removes it, for null).
fn set(table: &mut dyn TableLike, path: &str, v: &Json) -> Result<()> {
    set_or_insert(table, path, v, false)
}

/// [`set`], or with `insert` the table `v` describes put in at `path`, which must end in an
/// index of an array of tables ([`set_element`]).
fn set_or_insert(table: &mut dyn TableLike, path: &str, v: &Json, insert: bool) -> Result<()> {
    let segments: Vec<&str> = path.split('.').collect();
    ensure!(segments.iter().all(|s| !s.is_empty()), "an empty key");
    ensure!(
        !insert || (segments.len() > 1 && segments[segments.len() - 1].parse::<usize>().is_ok()),
        "an entry is inserted at an index of an array of tables, not at {path}"
    );
    let create = !v.is_null();
    let mut t: &mut dyn TableLike = table;
    // Whether `t` is an inline table, whose children must be values too.
    let mut inline = false;
    let mut i = 0;
    // Down to the table holding the last key (or the array holding the last index).
    while i + 1 < segments.len() {
        let key = segments[i];
        ensure!(
            key.parse::<usize>().is_err(),
            "{key} is an index, not a key"
        );
        if let Some(index) = segments.get(i + 1).and_then(|s| s.parse::<usize>().ok()) {
            if i + 2 == segments.len() {
                return set_element(t, key, index, v, i == 0, insert);
            }
            let Some(item) = t.get_mut(key) else {
                bail!("there is no {key}");
            };
            let array = item
                .as_array_of_tables_mut()
                .with_context(|| format!("{key} isn't an array of tables"))?;
            let len = array.len();
            t = array
                .get_mut(index)
                .with_context(|| format!("{key} has {len} entries, not {}", index + 1))?;
            inline = false;
            i += 2;
        } else {
            if t.get(key).is_none() {
                if !create {
                    return Ok(());
                }
                // Inside an inline table, an inline table; else a table with a header once it
                // has values of its own.
                let new = if inline {
                    Item::Value(Value::InlineTable(InlineTable::new()))
                } else {
                    let mut table = Table::new();
                    table.set_implicit(true);
                    if i == 0 {
                        table.set_position(section_position(&*t, key));
                    }
                    Item::Table(table)
                };
                t.insert(key, new);
            }
            let item = t.get_mut(key).expect("just made");
            inline = item.is_inline_table();
            t = item
                .as_table_like_mut()
                .with_context(|| format!("{key} isn't a table"))?;
            i += 1;
        }
    }
    let key = segments[i];
    if v.is_null() {
        t.remove(key);
        return Ok(());
    }
    let mut new = to_value(key, v)?;
    match t.get_mut(key) {
        // The value replaced where it stands, its key untouched: the key's decor holds the
        // comment lines above it, which `insert` would format away. The comment after the old
        // value, and its spacing, go to the new one.
        Some(old) => {
            if let Some(value) = old.as_value() {
                *new.decor_mut() = value.decor().clone();
            }
            *old = Item::Value(new);
        }
        None => {
            t.insert(key, Item::Value(new));
        }
    }
    Ok(())
}

/// Sets entry `index` of the array of tables `key` in `t`: removes it for null, appends it if
/// it is one past the end, or with `insert` puts it in before the entry there. The first of
/// an array of the document's own (`root`), such as `[[snapshot]]`, goes where its section
/// does ([`section_position`]).
fn set_element(
    t: &mut dyn TableLike,
    key: &str,
    index: usize,
    v: &Json,
    root: bool,
    insert: bool,
) -> Result<()> {
    if v.is_null() && !insert {
        if let Some(array) = t.get_mut(key).and_then(Item::as_array_of_tables_mut) {
            ensure!(index < array.len(), "{key} has no entry {}", index + 1);
            array.remove(index);
            if array.is_empty() {
                t.remove(key);
            }
        }
        return Ok(());
    }
    let object = v
        .as_object()
        .with_context(|| format!("an entry of {key} must be a table"))?;
    let mut table = Table::new();
    for (k, x) in ordered(object) {
        table.insert(k, Item::Value(to_value(k, x)?));
    }
    if t.get(key).is_none() {
        if root {
            table.set_position(section_position(&*t, key));
        }
        t.insert(key, Item::ArrayOfTables(ArrayOfTables::new()));
    }
    let array = t
        .get_mut(key)
        .and_then(Item::as_array_of_tables_mut)
        .with_context(|| format!("{key} isn't an array of tables"))?;
    if insert {
        // Without a position of its own the table is written after the one toml_edit meets
        // before it, the entry before (with its own tables) or the parent: where it belongs.
        ensure!(
            index <= array.len(),
            "{key} has {} entries; an entry goes in at 1 to {} of them",
            array.len(),
            array.len() + 1
        );
        array.insert(index, table);
        return Ok(());
    }
    ensure!(
        index == array.len(),
        "{key} has {} entries; only entry {} can be added",
        array.len(),
        array.len() + 1
    );
    array.push(table);
    Ok(())
}

/// The configuration's sections in the order the examples have them.
const SECTION_ORDER: [&str; 11] = [
    "grid",
    "time",
    "scheme",
    "boundary",
    "attenuation",
    "model",
    "source",
    "receivers",
    "snapshot",
    "output",
    "inversion",
];

/// Where a new section `key` of the document `root` goes: after the last table of the
/// sections before it ([`SECTION_ORDER`]), so a first `[[snapshot]]` comes before `[output]`
/// and `[inversion]`, as in the examples. toml_edit writes the tables by their positions, a
/// tie in the order it meets them, and meets a new key last; one without a position takes
/// the one before it, which puts it at the end.
fn section_position(root: &dyn TableLike, key: &str) -> Option<isize> {
    fn last(item: &Item, at: &mut Option<isize>) {
        let mut table = |t: &Table| {
            *at = (*at).max(t.position());
            for (_, item) in t.iter() {
                last(item, at);
            }
        };
        match item {
            Item::Table(t) => table(t),
            Item::ArrayOfTables(a) => a.iter().for_each(table),
            _ => {}
        }
    }
    let rank = SECTION_ORDER.iter().position(|s| *s == key)?;
    let mut at = None;
    for (k, item) in root.iter() {
        if SECTION_ORDER[..rank].contains(&k) {
            last(item, &mut at);
        }
    }
    at
}

/// The order keys are written in, as the examples have them; others follow, alphabetically.
const KEY_ORDER: [&str; 40] = [
    "top",
    "center",
    "radius",
    "from",
    "to",
    "count",
    "position",
    "vp",
    "vs",
    "rho",
    "qp",
    "qs",
    "explosion",
    "moment",
    "double_couple",
    "force",
    "strike",
    "dip",
    "rake",
    "m0",
    "xx",
    "yy",
    "zz",
    "xy",
    "xz",
    "yz",
    "wavelet",
    "kind",
    "frequency",
    "delay",
    "observed",
    "field",
    "plane",
    "at",
    "interval",
    "formats",
    "clip",
    // An [[inversion.stage]], as the README writes one.
    "max_frequency",
    "misfit",
    "iterations",
];

/// An object's entries in [`KEY_ORDER`] (serde_json's own order is alphabetical).
fn ordered(map: &serde_json::Map<String, Json>) -> Vec<(&String, &Json)> {
    let mut entries: Vec<_> = map.iter().collect();
    let rank = |k: &str| {
        KEY_ORDER
            .iter()
            .position(|o| *o == k)
            .unwrap_or(KEY_ORDER.len())
    };
    entries.sort_by(|a, b| rank(a.0).cmp(&rank(b.0)).then(a.0.cmp(b.0)));
    entries
}

/// A JSON value as a TOML one, numbers typed by the key they are for.
fn to_value(key: &str, v: &Json) -> Result<Value> {
    let integer = INTEGER_KEYS.contains(&key);
    Ok(match v {
        Json::Bool(b) => Value::from(*b),
        Json::String(s) => Value::from(s.as_str()),
        Json::Number(n) => {
            let x = n.as_f64().context("a number out of range")?;
            if integer {
                ensure!(
                    x >= 0.0 && x.fract() == 0.0,
                    "{key} must be a whole number, not {x}"
                );
                Value::from(x as i64)
            } else {
                float(x)
            }
        }
        Json::Array(items) => {
            let mut a = Array::new();
            for x in items {
                a.push(to_value(key, x)?);
            }
            a.fmt();
            Value::Array(a)
        }
        Json::Object(map) => {
            let mut t = InlineTable::new();
            for (k, x) in ordered(map) {
                t.insert(k, to_value(k, x)?);
            }
            t.fmt();
            Value::InlineTable(t)
        }
        Json::Null => bail!("null can't be written"),
    })
}

/// A float as the examples write one: a size of 10¹⁸ N·m as `1e18`, not
/// `1000000000000000000.0`, and a small one as `2e-6`; Rust's exponent form is the shortest
/// that reads back as the same number, and TOML's too.
fn float(x: f64) -> Value {
    if x != 0.0 && x.is_finite() && !(1e-4..1e6).contains(&x.abs()) {
        format!("{x:e}")
            .parse()
            .expect("Rust's exponent form is a TOML float")
    } else {
        Value::from(x)
    }
}

/// Where a configuration's commands run: this machine, an Apple-silicon Mac natively (the
/// binary `just mac` builds), the repository's dev container, a machine running the run
/// server (`vibe-rations serve`), or a machine reached over SSH that runs the command line
/// itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    #[default]
    Here,
    Mac,
    Devcontainer,
    Server,
    Ssh,
}

/// How a target's runs reach its GPU (`--gpu`, as `run`, `gradient` and `invert` take it),
/// or none. Read from `"auto"`, `"cuda"`, `"opencl"` or `"none"`, or `true` (`auto`) and
/// `false`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Gpu {
    /// No GPU: the CPU steps it.
    #[default]
    None,
    /// `--gpu`: CUDA where it is, else OpenCL.
    Auto,
    /// `--gpu=cuda`: an NVIDIA GPU, its driver and CUDA's run-time compiler.
    Cuda,
    /// `--gpu=opencl`: any GPU whose driver brings OpenCL.
    Opencl,
}

impl<'de> Deserialize<'de> for Gpu {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Given {
            Yes(bool),
            Name(String),
        }
        Ok(match Option::<Given>::deserialize(d)? {
            None | Some(Given::Yes(false)) => Gpu::None,
            Some(Given::Yes(true)) => Gpu::Auto,
            Some(Given::Name(n)) => match n.as_str() {
                "none" => Gpu::None,
                "auto" => Gpu::Auto,
                "cuda" => Gpu::Cuda,
                "opencl" => Gpu::Opencl,
                _ => {
                    return Err(serde::de::Error::custom(format!(
                        "a GPU is auto, cuda, opencl or none, not {n:?}"
                    )));
                }
            },
        })
    }
}

impl Gpu {
    /// The flag that asks for it, none for the CPU.
    pub fn flag(self) -> Option<&'static str> {
        match self {
            Gpu::None => None,
            Gpu::Auto => Some("--gpu"),
            Gpu::Cuda => Some("--gpu=cuda"),
            Gpu::Opencl => Some("--gpu=opencl"),
        }
    }
}

/// The machine a configuration's commands are for ([`commands`]' `target`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Target {
    #[serde(default)]
    pub kind: Place,
    /// For `server`: an SSH destination (`user@host`, or a Host from ~/.ssh/config) or the
    /// server's URL; for `ssh`, an SSH destination.
    #[serde(default)]
    pub host: Option<String>,
    /// For `server` over SSH: the port `vibe-rations serve` listens on there (8088).
    #[serde(default)]
    pub port: Option<u16>,
    /// Step its runs on its GPU, as `--gpu` reaches it: forward runs, gradients replaying
    /// checkpoints, and inversions.
    #[serde(default)]
    pub gpu: Gpu,
    /// Its GPU's memory, in bytes (8 GiB when not given).
    #[serde(default)]
    pub gpu_memory: Option<u64>,
    /// The memory a run may take there, in bytes: more is warned of.
    #[serde(default)]
    pub ram: Option<u64>,
    #[serde(default)]
    pub cores: Option<usize>,
    /// For `ssh`: the directory there the run goes in, relative to the home directory
    /// (`vibe-rations/<name>` by default).
    #[serde(default)]
    pub dir: Option<String>,
}

impl Target {
    /// Reads `"here"` (any kind's name) or `{kind, host, port, gpu, gpu_memory, ram, cores,
    /// dir}`; none is here.
    pub fn from_json(v: &Json) -> Result<Self> {
        Ok(match v {
            Json::Null => Target::default(),
            Json::String(_) => Target {
                kind: serde_json::from_value(v.clone()).with_context(|| {
                    format!("a target is here, mac, devcontainer, server or ssh, not {v}")
                })?,
                ..Target::default()
            },
            _ => serde_json::from_value(v.clone()).context("a target is {kind, host, …}")?,
        })
    }
}

/// One step of running a configuration without the page ([`commands`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Step {
    /// `prepare`, `plan`, `run`, `follow` or `fetch`, in that order.
    pub group: String,
    /// What it does, for people.
    pub what: String,
    /// A command line for a POSIX shell (bash, zsh).
    pub command: String,
    /// What may go wrong: more memory than the machine has, a flag it can't take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// Whether it belongs in a script of the steps (run.sh): not the ones to watch a run by
    /// hand, or that block until Ctrl-C.
    pub script: bool,
}

/// The run server's image, as `just remote-up` starts it.
const IMAGE: &str = "ghcr.io/vehagn/vibe-rations:main";
/// A run's id on the run server, as the run step keeps it in the shell: one copied into
/// another shell, where `id` isn't set, says so rather than sending an empty id.
const ID: &str = "\"${id:?the id of the run, as remote list shows it}\"";

/// The command lines that run a configuration saved as `file` without the page, in groups:
/// `prepare` (build, start a server, copy files), `plan` (allocating nothing), `run`,
/// `follow` and `fetch`, each with what it does, whether it belongs in a script, and a
/// warning where there is one. `input` is JSON:
///
/// - `file`: the configuration, as the commands name it (`run.toml` by default);
/// - `example`: whether it is one of the repository's examples, as the checkout has it: on a
///   Mac or in the dev container, which run from the checkout's root, it is `examples/<file>`
///   there. Without it, their plan step says where the configuration and its model files go;
/// - `mode`: what to run ([`Mode::from_json`]), with for a gradient `observed` (its traces'
///   directory as the commands name it, `observed` by default) and `balance`, and for an
///   inversion `observed` as its `[inversion]` names it, to copy over SSH;
/// - `target`: where ([`Target::from_json`]);
/// - `threads`, `out` (where results go here), `quiet`, `keep_awake` (`caffeinate -i`, on by
///   default on a Mac), `flush_subnormals` (`--flush-subnormals` where the run steps on the
///   CPU, [`flushing`]);
/// - `run`: the id of a run already on the target's server (the page's), to follow and fetch
///   instead of starting one;
/// - `files`: the model files the configuration names (`modelFiles`), to copy;
/// - `truth`: for a synthetic inversion, the true model's configuration, whose traces are the
///   observed ones ([`synthetic`]);
/// - `plan`: its plan (`plan`'s JSON), to warn of more memory than the target has.
///
/// A target with a GPU steps every run there that can ([`on_the_gpu`]): forward runs, gradients
/// that replay checkpoints, and inversions, with `--cpu` for the CPU taking shots too where the
/// mode asks. `--gpu`, `--shots`, gradients and inversions can't go through the run server
/// (`run --remote` takes forward runs of every source at once), so for a server they go over
/// SSH, in tmux. For the server `--threads` goes on the line that starts it, where the work is
/// done.
pub fn commands(input: &Json) -> Result<Json> {
    let file = input["file"]
        .as_str()
        .filter(|f| !f.is_empty())
        .unwrap_or("run.toml");
    let mode = Mode::from_json(&input["mode"])?;
    let target = Target::from_json(&input["target"])?;
    let from_checkout = matches!(target.kind, Place::Mac | Place::Devcontainer);
    let example = input["example"].as_bool().unwrap_or(false);
    let in_examples = format!("examples/{file}");
    let file = if from_checkout && example {
        in_examples.as_str()
    } else {
        file
    };
    let plan: Option<Preview> = match &input["plan"] {
        Json::Null => None,
        p => Some(serde_json::from_value(p.clone()).context("the plan must be plan's JSON")?),
    };
    let threads = match &input["threads"] {
        Json::Null => None,
        t => Some(
            t.as_u64()
                .filter(|&n| n > 0)
                .with_context(|| format!("threads is a whole number above 0, not {t}"))?,
        ),
    };
    let text = |key: &str| input[key].as_str().filter(|s| !s.is_empty());
    let files: Vec<&str> = input["files"]
        .as_array()
        .map(|a| a.iter().filter_map(Json::as_str).collect())
        .unwrap_or_default();
    let (gpu, gpu_note) = on_the_gpu(mode, &target);
    let (flush, flush_note) = flushing(
        input["flush_subnormals"].as_bool().unwrap_or(false),
        gpu,
        &target,
    );
    let options = Options {
        file,
        example,
        name: run_name(file),
        mode,
        gpu,
        gpu_note,
        observed: input["mode"]["observed"].as_str().unwrap_or("observed"),
        observed_given: input["mode"]["observed"].is_string(),
        balance: input["mode"]["balance"].as_bool().unwrap_or(false),
        threads,
        flush,
        flush_note,
        out: text("out"),
        quiet: input["quiet"].as_bool().unwrap_or(false),
        keep_awake: input["keep_awake"]
            .as_bool()
            .unwrap_or(target.kind == Place::Mac),
        run: text("run"),
        truth: text("truth"),
        files,
    };
    let mut steps = match target.kind {
        Place::Here | Place::Mac | Place::Devcontainer => local(&options, &target),
        Place::Server => server(&options, &target),
        Place::Ssh => over_ssh(&options, &target, None),
    };
    warn(&mut steps, &options, &target, plan.as_ref());
    Ok(serde_json::to_value(steps)?)
}

/// What [`commands`] read, for each place.
#[derive(Clone)]
struct Options<'a> {
    file: &'a str,
    /// One of the repository's examples, as the checkout has it.
    example: bool,
    /// The run's name: its tmux session and results' directory.
    name: String,
    mode: Mode,
    /// The GPU the run steps on, and why not the one the target has, where it doesn't.
    gpu: Gpu,
    gpu_note: Option<String>,
    /// A gradient's traces as the commands name them, or an inversion's as `[inversion]`
    /// names them (relative to the configuration), and whether they were given.
    observed: &'a str,
    observed_given: bool,
    balance: bool,
    threads: Option<u64>,
    /// `--flush-subnormals` on the lines that step on the CPU, and why it was asked for and
    /// left out, or where it may be refused.
    flush: bool,
    flush_note: Option<String>,
    out: Option<&'a str>,
    quiet: bool,
    keep_awake: bool,
    run: Option<&'a str>,
    truth: Option<&'a str>,
    files: Vec<&'a str>,
}

/// Whether the commands flush subnormal numbers, when `asked`, and what the run step says of
/// it. Only a CPU stepping in the process that was given the option flushes (the program's
/// `flushing_fits`): a GPU keeps them at no cost, so a run on one, and an inversion's shots
/// beside one, leave it out, as a Mac does, whose CPU hasn't the flags. A run server takes it
/// on the line that starts it ([`server`]). Elsewhere the steps can't know the CPU, which the
/// program refuses in words where it isn't an x86-64 one under Linux; the dev container on an
/// Apple-silicon Mac is such a place.
fn flushing(asked: bool, gpu: Gpu, target: &Target) -> (bool, Option<String>) {
    if !asked {
        return (false, None);
    }
    if gpu != Gpu::None {
        return (
            false,
            Some(
                "--flush-subnormals is left out: a GPU keeps subnormal numbers, and loses no \
                 time by them."
                    .into(),
            ),
        );
    }
    match target.kind {
        Place::Mac => (
            false,
            Some(
                "--flush-subnormals is left out: it sets flags of an x86-64 CPU under Linux, \
                 which a Mac hasn't."
                    .into(),
            ),
        ),
        Place::Devcontainer => (
            true,
            Some(
                "--flush-subnormals needs an x86-64 CPU under Linux: in the dev container on an \
                 Apple-silicon Mac it is refused."
                    .into(),
            ),
        ),
        _ => (true, None),
    }
}

/// A name for a run of `file`: its stem in letters, digits, `-` and `_` (tmux takes no dots).
fn run_name(file: &str) -> String {
    let stem = Path::new(file)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if name.trim_matches('-').is_empty() {
        "run".into()
    } else {
        name
    }
}

fn step(group: &str, what: impl Into<String>, command: String, script: bool) -> Step {
    Step {
        group: group.into(),
        what: what.into(),
        command,
        warning: None,
        script,
    }
}

/// Words for a POSIX shell, each quoted where it must be; [`ID`] as it is.
fn shell(words: &[String]) -> String {
    words
        .iter()
        .map(|w| if w == ID { w.clone() } else { quote(w) })
        .collect::<Vec<_>>()
        .join(" ")
}

fn words(w: &[&str]) -> Vec<String> {
    w.iter().map(|s| s.to_string()).collect()
}

impl Options<'_> {
    /// The command line's arguments for the run itself, after the program's name: `run`
    /// (with `--shots`), `gradient` or `invert`, the flags (`--gpu` as [`Options::gpu`]
    /// says, with an inversion's `--cpu`), the file last.
    fn arguments(&self, threads: Option<u64>, out: Option<&str>) -> Vec<String> {
        let mut a: Vec<String> = Vec::new();
        let gpu = self.gpu.flag().map(String::from);
        match self.mode {
            Mode::Run | Mode::Shots => {
                a.push("run".into());
                if self.mode == Mode::Shots {
                    a.push("--shots".into());
                }
                a.extend(gpu);
            }
            Mode::Gradient(r) => {
                a.push("gradient".into());
                match r {
                    Rebuild::Checkpoints => {}
                    Rebuild::Reconstruct => a.push("--reconstruct".into()),
                    Rebuild::Surface => a.push("--surface".into()),
                }
                a.extend(["--observed".into(), self.observed.into()]);
                if self.balance {
                    a.push("--balance".into());
                }
                a.extend(gpu);
            }
            Mode::Invert { cpu, .. } => {
                a.push("invert".into());
                let beside = gpu.is_some() && cpu;
                a.extend(gpu);
                if beside {
                    a.push("--cpu".into());
                }
            }
        }
        if let Some(n) = threads {
            a.extend(["--threads".into(), n.to_string()]);
        }
        if self.flush {
            a.push("--flush-subnormals".into());
        }
        if let Some(o) = out {
            a.extend(["--out".into(), o.into()]);
        }
        // Only `run` reports progress it can be told to keep quiet.
        if self.quiet && matches!(self.mode, Mode::Run | Mode::Shots) {
            a.push("--quiet".into());
        }
        a.push(self.file.into());
        a
    }

    /// What the run step does, for people.
    fn doing(&self) -> String {
        match self.mode {
            Mode::Run => "Run it".into(),
            Mode::Shots => "Run each source as a shot of its own, in shot-NNN directories".into(),
            Mode::Gradient(_) => format!(
                "The misfit's gradient against the observed traces in {}",
                self.observed
            ),
            Mode::Invert { .. } => "Invert the observed traces, as [inversion] says".into(),
        }
    }

    /// What the run step says of the observed traces a gradient or an inversion reads, which
    /// no step makes but from a true model, and whether it belongs in a script: not a
    /// gradient's whose traces weren't named.
    fn observed_note(&self) -> Option<(String, bool)> {
        if self.truth.is_some() {
            return None;
        }
        Some(match self.mode {
            Mode::Gradient(_) if !self.observed_given => (
                format!(
                    "Name the observed traces' directory (File and flags, Observed traces), a \
                     .npy per component recorded as `run` writes them, in place of {}: until \
                     then this is left out of a script.",
                    self.observed
                ),
                false,
            ),
            Mode::Gradient(_) => (
                format!(
                    "It reads the observed traces in {}, a .npy per component recorded as `run` \
                     writes them, which these steps don't make: put them there first.",
                    self.observed
                ),
                true,
            ),
            Mode::Invert { .. } => (
                format!(
                    "It reads the observed traces its [inversion] names{}, \
                     shot-NNN/<component>.npy as `run --shots` writes them, which these steps \
                     don't make: put them there first, or make them from a true model (the FWI \
                     tab's two files).",
                    if self.observed_given {
                        format!(" ({})", self.observed)
                    } else {
                        String::new()
                    }
                ),
                true,
            ),
            _ => return None,
        })
    }

    /// The true model's traces, which a synthetic inversion's observed ones are: the
    /// arguments, after the program's name, and what it does.
    fn observed_from_truth(&self) -> Option<(Vec<String>, &'static str)> {
        let truth = self.truth?;
        Some(match self.mode {
            Mode::Invert { .. } => (
                words(&["run", "--shots", truth]),
                "The observed traces, a shot per source, from the true model",
            ),
            Mode::Gradient(_) => (
                words(&["run", truth]),
                "The observed traces, every source at once, from the true model",
            ),
            _ => return None,
        })
    }
}

/// Here, on a Mac natively, or in the dev container: plan, then run.
fn local(o: &Options, target: &Target) -> Vec<Step> {
    let place = target.kind;
    // The program, or the dev container's recipe, with the words it takes.
    let program = |args: Vec<String>| -> Vec<String> {
        match place {
            Place::Devcontainer => {
                let mut w = words(&["just", "in"]);
                // The recipes: run, plan and invert take the file first, gradient the
                // observed traces' directory after it.
                let (sub, rest) = args.split_first().expect("a subcommand");
                let mut rest = rest.to_vec();
                let file = rest.pop().expect("a file");
                w.push(sub.clone());
                w.push(file);
                if sub == "gradient" {
                    let at = rest
                        .iter()
                        .position(|a| a == "--observed")
                        .expect("observed");
                    rest.remove(at);
                    w.push(rest.remove(at));
                }
                w.extend(rest);
                w
            }
            Place::Mac => [vec!["out/mac/vibe-rations".to_string()], args].concat(),
            _ => [vec!["vibe-rations".to_string()], args].concat(),
        }
    };
    let awake = |w: Vec<String>| -> Vec<String> {
        if o.keep_awake {
            [words(&["caffeinate", "-i"]), w].concat()
        } else {
            w
        }
    };
    let mut steps = Vec::new();
    if place == Place::Mac {
        steps.push(step(
            "prepare",
            "Build the command line for macOS into out/mac/vibe-rations, in the dev container \
             (from the repository's checkout on the Mac, where what follows runs too)",
            "just in mac".into(),
            true,
        ));
    }
    if let Some((args, what)) = o.observed_from_truth() {
        steps.push(step("prepare", what, shell(&awake(program(args))), true));
    }
    let mut what = "Plan it, allocating nothing: time step, accuracy, memory and disk".to_string();
    if matches!(place, Place::Mac | Place::Devcontainer) && !o.example {
        what += &format!(
            ", from the checkout's root: put {} there, and the model files it names where it \
             names them from its directory",
            o.file
        );
    }
    steps.push(step(
        "plan",
        what,
        shell(&program(words(&["plan", o.file]))),
        true,
    ));
    let mut what = o.doing();
    match place {
        Place::Mac => what += ", natively on the Mac",
        Place::Devcontainer => {
            what += ", in the dev container, from the repository's checkout on the host (inside \
                     the container, leave out `in`)"
        }
        _ => {}
    }
    if o.keep_awake {
        what += "; caffeinate keeps the Mac awake until it finishes";
    }
    let mut run = step(
        "run",
        what,
        shell(&awake(program(o.arguments(o.threads, o.out)))),
        true,
    );
    let mut warnings = Vec::new();
    // Every word it hands `just in`: the file, where results go, the traces.
    let odd: Vec<&str> = [
        Some(o.file),
        o.out,
        matches!(o.mode, Mode::Gradient(_)).then_some(o.observed),
        o.truth,
    ]
    .into_iter()
    .flatten()
    .filter(|w| *w != quote(w))
    .collect();
    if place == Place::Devcontainer && !odd.is_empty() {
        warnings.push(format!(
            "`just in` passes words on unquoted: rename {} without spaces or quotes.",
            odd.join(", ")
        ));
    }
    warnings.extend(o.gpu_note.clone());
    if let Some((note, script)) = o.observed_note() {
        warnings.push(note);
        run.script = script;
    }
    if !warnings.is_empty() {
        run.warning = Some(warnings.join(" "));
    }
    steps.push(run);
    steps
}

/// The GPU `mode` steps on at `target`, and why not the one the target has, where it doesn't:
/// the dev container sees none; a Mac's (Apple's) is reached through OpenCL only, and has no
/// double precision, in which a gradient's correlations are summed, so it takes forward runs
/// only, and not bit for bit; a gradient rebuilding the forward wavefield (`--reconstruct`,
/// `--surface`) takes the CPU, since a GPU replays checkpoints. Everything else steps there:
/// forward runs, gradients with checkpoints and inversions (whatever `reconstruct` says).
fn on_the_gpu(mode: Mode, target: &Target) -> (Gpu, Option<String>) {
    let wanted = target.gpu;
    if wanted == Gpu::None {
        return (Gpu::None, None);
    }
    let cpu = |why: &str| (Gpu::None, Some(why.to_string()));
    match (target.kind, mode) {
        (Place::Devcontainer, _) => cpu("The dev container sees no GPU: this runs on its CPU."),
        (Place::Mac, _) if wanted == Gpu::Cuda => cpu(
            "A Mac has no NVIDIA GPU for CUDA: this runs on its CPU (its own GPU takes forward \
             runs through OpenCL).",
        ),
        (Place::Mac, Mode::Gradient(_) | Mode::Invert { .. }) => cpu(
            "A Mac's GPU has no double precision, in which a gradient's correlations are \
             summed, so it takes forward runs only: this runs on its CPU.",
        ),
        (Place::Mac, _) => (
            wanted,
            Some(
                "Through Apple's OpenCL the results are within about 2 × 10⁻⁵ of their peak of \
                 the CPU's, not the same bit for bit."
                    .into(),
            ),
        ),
        (_, mode) if !mode.on_gpu() => cpu(
            "On a GPU a gradient replays checkpoints (gradient --gpu takes neither \
             --reconstruct nor --surface): this rebuilds on the CPU. Choose checkpoints to \
             step it on the GPU.",
        ),
        _ => (wanted, None),
    }
}

/// Through the run server: started there, then the run sent to it, followed and fetched.
/// What it can't take goes over SSH instead.
fn server(o: &Options, target: &Target) -> Vec<Step> {
    let host = target.host.as_deref().filter(|h| !h.is_empty());
    let url = host.filter(|h| h.starts_with("http://") || h.starts_with("https://"));
    let why = match o.mode {
        Mode::Shots => Some("--shots"),
        Mode::Gradient(_) => Some("a gradient"),
        Mode::Invert { .. } => Some("an inversion"),
        Mode::Run if o.gpu != Gpu::None => Some("--gpu"),
        Mode::Run => None,
    };
    if let Some(why) = why {
        let reason = format!(
            "The run server takes forward runs of every source at once (`run --remote`), not \
             {why}: this goes over SSH and runs the command line there, in tmux"
        );
        let ssh = Target {
            kind: Place::Ssh,
            host: if url.is_some() {
                None
            } else {
                host.map(String::from)
            },
            ..target.clone()
        };
        return over_ssh(o, &ssh, Some(reason));
    }
    let t = url.or(host).unwrap_or("user@host").to_string();
    let ssh_host = if url.is_some() { None } else { Some(t.clone()) };
    // The server's port there, for a tunnel this opens.
    let port: Vec<String> = match (ssh_host.is_some(), target.port) {
        (true, Some(p)) if p != 8088 => words(&["--port", &p.to_string()]),
        _ => Vec::new(),
    };
    let id = o.run.map_or(ID.to_string(), String::from);
    let remote = |action: &[&str]| -> Vec<String> {
        let mut w = words(&["vibe-rations", "remote", &t]);
        w.extend(port.iter().cloned());
        w.extend(words(action));
        w
    };
    let mut steps = Vec::new();
    // The port the server listens on there, which its container publishes.
    let there = target.port.unwrap_or(8088);
    if let Some(h) = &ssh_host {
        // As `just remote-up` starts it, written out: the steps run without the checkout.
        let config = "data=vibe-rations; [ -r /etc/vibe-rations.conf ] && . \
                      /etc/vibe-rations.conf;";
        let container = format!(
            "docker run -d --name vibe-rations --restart unless-stopped -p \
             127.0.0.1:{there}:8088 -v \"$data\":/data {IMAGE}"
        );
        let mut start = match (o.threads, o.flush) {
            (None, false) => {
                let mut s = step(
                    "prepare",
                    "Start the run server there if it isn't running, as `just remote-up` does \
                     (Docker there)",
                    shell(&words(&[
                        "ssh",
                        h,
                        &format!("{config} docker start vibe-rations 2>/dev/null || {container}"),
                    ])),
                    true,
                );
                if there != 8088 {
                    s.warning = Some(format!(
                        "A vibe-rations container there already keeps the port it was started \
                         with: remove it (docker rm -f vibe-rations) to serve on {there}."
                    ));
                }
                s
            }
            (threads, flush) => {
                let mut options = String::new();
                let mut with = Vec::new();
                if let Some(n) = threads {
                    options += &format!(" --threads {n}");
                    with.push(format!("{n} threads"));
                }
                if flush {
                    options += " --flush-subnormals";
                    with.push("subnormal numbers flushed".into());
                }
                let serve = format!(
                    "{config} docker rm -f vibe-rations; {container}{options} serve \
                     --listen 0.0.0.0:8088 --data /data --page /srv/page"
                );
                let mut s = step(
                    "prepare",
                    format!(
                        "Start the run server there with {} (as `just remote-up` does)",
                        with.join(" and ")
                    ),
                    shell(&words(&["ssh", h, &serve])),
                    true,
                );
                s.warning = Some(
                    "This replaces the server running there: runs in progress on it stop.".into(),
                );
                s
            }
        };
        if url.is_none() && host.is_none() {
            start.warning = Some("Put the machine's SSH name in place of user@host.".into());
        }
        steps.push(start);
    }
    steps.push(step(
        "plan",
        "Plan it here, allocating nothing: time step, accuracy, memory (against this machine's; \
         the server sets it up against its own) and disk",
        shell(&words(&["vibe-rations", "plan", o.file])),
        true,
    ));
    let mut started_with = Vec::new();
    if let Some(u) = url {
        if o.threads.is_some() {
            started_with.push(format!(
                "The server at {u} steps with the threads it was started with (`vibe-rations \
                 --threads N serve` there)."
            ));
        }
        if o.flush {
            started_with.push(format!(
                "The server at {u} flushes subnormal numbers only if it was started with \
                 `vibe-rations --flush-subnormals serve`."
            ));
        }
    }
    let threads = (!started_with.is_empty()).then(|| started_with.join(" "));
    // A run already there is followed and fetched; else one is started.
    if o.run.is_none() {
        let mut send = words(&["vibe-rations", "run", "--remote", &t]);
        send.extend(port.iter().cloned());
        send.extend(words(&["--detach", o.file]));
        steps.push(step(
            "run",
            "Start it on the server, headless: it prints the run's id, kept here as $id, and \
             carries on there if this machine sleeps or goes offline",
            format!("id=$({})", shell(&send)),
            true,
        ));
        steps.last_mut().expect("the run").warning = threads;
    }
    let (this, its) = if o.run.is_some() {
        ("this run", "this run's")
    } else {
        ("it", "its")
    };
    steps.push(step(
        "follow",
        "Every run on the server, with its progress",
        shell(&remote(&["list"])),
        false,
    ));
    // Into out/NAME, as over SSH, not out/<the run's id>.
    let out = o.out.map_or(format!("out/{}", o.name), String::from);
    let mut attach = remote(&["attach", &id, "--out", &out]);
    if o.quiet {
        attach.push("--quiet".into());
    }
    steps.push(step(
        "follow",
        format!("Follow {this} until it finishes, then fetch {its} results into {out}"),
        shell(&attach),
        true,
    ));
    if let Some(h) = &ssh_host {
        let forward = format!("8089:127.0.0.1:{there}");
        steps.push(step(
            "follow",
            "Watch it in the web page: open http://localhost:8089 while this runs (Ctrl-C \
             closes it; `just tunnel` does the same)",
            shell(&words(&[
                "ssh",
                "-N",
                "-o",
                "ExitOnForwardFailure=yes",
                "-L",
                &forward,
                h,
            ])),
            false,
        ));
    }
    steps.push(step(
        "fetch",
        format!("Fetch {its} results into {out} once it has finished, without following it"),
        shell(&remote(&["fetch", &id, "--out", &out])),
        false,
    ));
    steps.push(step(
        "fetch",
        format!("Stop {this} and delete it with its files"),
        shell(&remote(&["cancel", &id])),
        false,
    ));
    steps
}

/// Over SSH: the files copied there, planned there, the run started in tmux, waited for, and
/// its results copied back. `reason`: why a server's run goes this way.
///
/// The configuration and its model files are copied relative to its own directory, so it is
/// at the top of the run's directory there whatever it is called here (`rsync -R` starts each
/// path at its `/./`). In tmux the run's output goes to `out/NAME/output.log` and its exit
/// status to `out/NAME/exit-status`, so that the wait fails with them, and the steps run
/// again start no second run while one has started there.
fn over_ssh(o: &Options, target: &Target, reason: Option<String>) -> Vec<Step> {
    let host = target
        .host
        .as_deref()
        .filter(|h| !h.is_empty())
        .unwrap_or("user@host");
    let dir = target
        .dir
        .clone()
        .filter(|d| !d.is_empty())
        .unwrap_or(format!("vibe-rations/{}", o.name));
    let name = &o.name;
    let remote_out = format!("out/{name}");
    let local_out = o.out.map_or(remote_out.clone(), String::from);
    let (log, status) = (
        format!("{remote_out}/output.log"),
        format!("{remote_out}/exit-status"),
    );

    // The configuration there, at the top of the run's directory.
    let file = Path::new(o.file);
    let base = normal(file.parent().unwrap_or(Path::new("")));
    let there = file
        .file_name()
        .map_or(o.file.to_string(), |f| f.to_string_lossy().into_owned());
    let from_base = |rel: &Path| -> String {
        let rel = normal(rel).to_string_lossy().into_owned();
        if base.as_os_str().is_empty() {
            rel
        } else {
            format!("{}/./{rel}", base.display())
        }
    };
    // What the run reads: the model files (and an inversion's observed traces) relative to the
    // configuration; the true model's configuration and a gradient's traces as the commands
    // name them, relative to where they run, which is where they run there too.
    let mut copy = vec![from_base(Path::new(&there))];
    let mut outside = Vec::new();
    let mut take = |path: &str, relative_to_it: bool| {
        if inside(path) {
            copy.push(if relative_to_it {
                from_base(Path::new(path))
            } else {
                normal(Path::new(path)).to_string_lossy().into_owned()
            });
        } else {
            outside.push(path.to_string());
        }
    };
    for f in &o.files {
        take(f, true);
    }
    let mut warnings = Vec::new();
    match (o.truth, o.mode) {
        (Some(t), _) => take(t, false),
        (None, Mode::Gradient(_)) if o.observed_given => take(o.observed, false),
        (None, Mode::Invert { .. }) if o.observed_given => take(o.observed, true),
        (None, Mode::Invert { .. }) => warnings.push(
            "Copy the observed traces its [inversion] names there too, at the same path \
             relative to it."
                .to_string(),
        ),
        _ => {}
    }
    let mut steps = Vec::new();
    let mut mkdir = step(
        "prepare",
        format!("A directory for it on {host}"),
        shell(&words(&[
            "ssh",
            host,
            &shell(&words(&["mkdir", "-p", &dir])),
        ])),
        true,
    );
    let mut first = Vec::new();
    if let Some(r) = reason {
        first.push(format!("{r}."));
    }
    if host == "user@host" {
        first.push("Put the machine's SSH name in place of user@host.".into());
    }
    if !first.is_empty() {
        mkdir.warning = Some(first.join(" "));
    }
    steps.push(mkdir);
    let mut rsync = words(&["rsync", "-aR"]);
    rsync.extend(copy);
    rsync.push(format!("{host}:{dir}/"));
    let mut sync = step(
        "prepare",
        "Copy the configuration there, with its model files at their paths relative to it",
        shell(&rsync),
        true,
    );
    if !outside.is_empty() {
        warnings.push(format!(
            "{} {} outside this directory: copy {} there by hand, where the run looks for {}.",
            outside.join(", "),
            if outside.len() == 1 { "lies" } else { "lie" },
            if outside.len() == 1 { "it" } else { "them" },
            if outside.len() == 1 { "it" } else { "them" },
        ));
    }
    if !warnings.is_empty() {
        sync.warning = Some(warnings.join(" "));
    }
    steps.push(sync);
    let program = |args: Vec<String>| shell(&[vec!["vibe-rations".to_string()], args].concat());
    steps.push(step(
        "plan",
        "Plan it there, allocating nothing: time step, accuracy, memory (against that \
         machine's) and disk; a vibe-rations missing from that machine's PATH shows here",
        shell(&words(&[
            "ssh",
            host,
            &format!(
                "cd {} && {}",
                quote(&dir),
                program(words(&["plan", &there]))
            ),
        ])),
        true,
    ));
    let mut job = Vec::new();
    if let Some((args, _)) = o.observed_from_truth() {
        job.push(program(args));
    }
    let run_there = Options {
        file: &there,
        ..o.clone()
    };
    job.push(program(run_there.arguments(o.threads, Some(&remote_out))));
    // Its output and exit status kept, for the wait and for anyone who looks there later.
    let job = format!(
        "{{ {}; echo $? > {}; }} 2>&1 | tee {}",
        job.join(" && "),
        quote(&status),
        quote(&log)
    );
    // tmux takes a session's name as the start of another's unless it begins with `=`.
    let session = format!("={name}");
    let tmux = format!(
        "cd {dir} && mkdir -p {out} && if [ -e {status} ] || tmux has-session -t {session} \
         2>/dev/null; then echo {started}; else tmux new -d -s {name} {job}; fi",
        dir = quote(&dir),
        out = quote(&remote_out),
        status = quote(&status),
        session = quote(&session),
        name = quote(name),
        started = quote(&format!(
            "{name} has started there already: waiting for it (to run it again, delete {status} \
             there first)"
        )),
        job = quote(&job),
    );
    let mut what = format!(
        "{} there, in tmux, which keeps it going when you disconnect, its output in {log}",
        o.doing()
    );
    if o.truth.is_some() {
        what += ", after the observed traces from the true model";
    }
    let mut run = step("run", what, shell(&words(&["ssh", host, &tmux])), true);
    let mut warnings: Vec<String> = o.gpu_note.iter().cloned().collect();
    // Nothing waited for or fetched, in a script, of a run left out of it.
    let mut scripted = true;
    if let Some((note, script)) = o.observed_note() {
        warnings.push(note);
        scripted = script;
    }
    run.script = scripted;
    if !warnings.is_empty() {
        run.warning = Some(warnings.join(" "));
    }
    steps.push(run);
    steps.push(step(
        "follow",
        "Watch it (Ctrl-b d leaves it running)",
        shell(&words(&[
            "ssh", "-t", host, "tmux", "attach", "-t", &session,
        ])),
        false,
    ));
    let wait = format!(
        "cd {dir} && while tmux has-session -t {session} 2>/dev/null; do sleep 10; done; s=$(cat \
         {status} 2>/dev/null || echo 1); [ \"$s\" = 0 ] || {{ tail -n 20 {log}; echo \"{name} \
         failed there (exit $s): its output is in {dir}/{log}\" >&2; exit 1; }}",
        dir = quote(&dir),
        session = quote(&session),
        name = quote(name),
        status = quote(&status),
        log = quote(&log),
    );
    steps.push(step(
        "follow",
        "Wait until it finishes, and fail with the end of its output if it failed (run again, \
         this and what follows pick it up where they left off)",
        shell(&words(&["ssh", host, &wait])),
        scripted,
    ));
    steps.push(step(
        "fetch",
        format!("Copy its results back into {local_out}, with its output"),
        format!(
            "{} && {}",
            shell(&words(&["mkdir", "-p", &local_out])),
            shell(&words(&[
                "rsync",
                "-a",
                &format!("{host}:{dir}/{remote_out}/"),
                &format!("{local_out}/"),
            ]))
        ),
        scripted,
    ));
    steps
}

/// `path` without its `.` components: `./m/vp.npy` is `m/vp.npy`, as the run reads it.
fn normal(path: &Path) -> std::path::PathBuf {
    path.components()
        .filter(|c| *c != std::path::Component::CurDir)
        .collect()
}

/// Warnings on the run step: more memory than the target has, on its CPU (with `--cpu` the
/// CPU's gradients beside the inversion's, as `invert` checks) or its GPU (the plan's for the
/// mode), more threads than cores, an inversion without `[inversion]` or rebuilding otherwise
/// than it says, or on a GPU, which replays checkpoints whatever it says.
fn warn(steps: &mut [Step], o: &Options, target: &Target, plan: Option<&Preview>) {
    let mut found = Vec::new();
    if o.file.starts_with('~') {
        found.push(format!(
            "Name {} relative to where these run, or in full: a quoted ~ isn't expanded.",
            o.file
        ));
    }
    if let (Mode::Gradient(Rebuild::Surface), Some(why)) = (
        o.mode,
        plan.and_then(|p| p.memory.gradient.surface_refused.as_ref()),
    ) {
        found.push(format!(
            "--surface is refused on this grid ({why}): leave it out, or take --reconstruct."
        ));
    }
    if let (Some(n), Some(cores)) = (o.threads, target.cores)
        && n > cores as u64
    {
        found.push(format!(
            "{n} threads on {cores} cores: more than one a core gains nothing."
        ));
    }
    found.extend(o.flush_note.clone());
    let on_gpu = o.gpu != Gpu::None;
    if let Some(p) = plan {
        match (o.mode, &p.memory.invert) {
            (Mode::Invert { .. }, None) => found.push(match &p.memory.invert_refused {
                Some(why) => format!("invert refuses its [inversion]: {why}."),
                None => "The configuration has no [inversion] section to invert by.".into(),
            }),
            (Mode::Invert { reconstruct, .. }, Some(i))
                if on_gpu && reconstruct.unwrap_or(i.reconstructs) =>
            {
                found.push(
                    "On the GPU the gradients replay checkpoints, whatever reconstruct says."
                        .into(),
                )
            }
            (
                Mode::Invert {
                    reconstruct: Some(r),
                    ..
                },
                Some(i),
            ) if r != i.reconstructs => found.push(format!(
                "The configuration says reconstruct = {}: set [inversion] reconstruct = {r} \
                     in it for this.",
                i.reconstructs
            )),
            _ => {}
        }
        // With the CPU beside the GPU its gradient runs are held beside the inversion's.
        let beside = match o.mode {
            Mode::Invert { cpu: true, .. } if on_gpu => p.memory.gradient.checkpoints.peak,
            _ => 0,
        };
        if let (Some(need), Some(ram)) = (o.mode.peak(p), target.ram)
            && need + beside > ram
        {
            let [need, ram] = vibe_rations::memory::human_pair(need + beside, ram);
            let with = if beside > 0 {
                ", with the CPU's gradients beside the GPU's"
            } else {
                ""
            };
            found.push(format!(
                "It needs {need} of memory{with}, more than the {ram} there."
            ));
        }
        let gpu_memory = target.gpu_memory.unwrap_or(8 * GIB);
        let on_card = match o.mode {
            Mode::Run | Mode::Shots => Some(p.memory.gpu_device),
            Mode::Gradient(_) => Some(p.memory.gradient.gpu_device),
            Mode::Invert { .. } => p.memory.invert.as_ref().map(|i| i.gpu_device),
        };
        if let Some(need) = on_card.filter(|&n| on_gpu && n > gpu_memory) {
            let [need, has] = vibe_rations::memory::human_pair(need, gpu_memory);
            found.push(format!("It needs {need} on the GPU, more than its {has}."));
        }
    }
    if found.is_empty() {
        return;
    }
    if let Some(run) = steps.iter_mut().find(|s| s.group == "run") {
        let mut all: Vec<String> = run.warning.take().into_iter().collect();
        all.extend(found);
        run.warning = Some(all.join(" "));
    }
}

/// A word for a POSIX shell: as it is if it is safe, else in single quotes.
fn quote(word: &str) -> String {
    let safe = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-/@:+=,%".contains(c));
    if safe {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', r"'\''"))
    }
}

/// A true model for a synthetic inversion of `text`: its own `[model]`, as TOML, with a sphere
/// added in the part the inversion may change, below the deepest source if there is room
/// (else in the middle), a tenth faster than what is there, a layer or one of the start's
/// spheres, and with its quality factors. On a 2D grid it is centred on y = 0 and sized by x
/// and z alone.
pub fn default_truth(text: &str) -> Result<String> {
    let c = Config::from_toml(text)?;
    ensure!(
        c.model.files.is_none(),
        "a true model is written as layers and spheres, not files"
    );
    let mut truth: DocumentMut = model_of(text)?.parse()?;
    let g = c.grid.grid()?;
    let w = c.boundary.pml_width as f64;
    let e = g.extent();
    let fixed = c
        .inversion
        .as_ref()
        .and_then(|i| i.fixed_above)
        .unwrap_or(0.0);
    let top = if c.boundary.free_surface {
        0.0
    } else {
        w * g.h[2]
    };
    let top = top.max(fixed);
    let bottom = e[2] - w * g.h[2];
    let x = [w * g.h[0], e[0] - w * g.h[0]];
    // A 2D grid's y is one node, at 0, with no layers and a nominal spacing: the sphere is
    // centred on it, and only x and z size it.
    let y = g.spans(1).then(|| [w * g.h[1], e[1] - w * g.h[1]]);
    // Below the deepest source, if there is room there, so it doesn't sit on one.
    let h = (0..3)
        .filter(|&a| g.spans(a))
        .map(|a| g.h[a])
        .fold(0.0, f64::max);
    let deepest = c
        .sources
        .iter()
        .map(|s| s.position[2])
        .fold(f64::NEG_INFINITY, f64::max);
    let below = top.max(deepest + 3.0 * h);
    let top = if bottom - below >= 6.0 * h {
        below
    } else {
        top
    };
    let center = [
        round((x[0] + x[1]) / 2.0),
        y.map_or(0.0, |y| round((y[0] + y[1]) / 2.0)),
        round((top.max(0.0) + bottom) / 2.0),
    ];
    let radius = round(
        [
            Some((x[1] - x[0]) / 6.0),
            y.map(|y| (y[1] - y[0]) / 6.0),
            Some((bottom - top) / 4.0),
        ]
        .into_iter()
        .flatten()
        .fold(f64::INFINITY, f64::min)
        .max(2.0 * h),
    );
    let layer = c
        .model
        .layers
        .iter()
        .rev()
        .find(|l| l.top <= center[2])
        .or(c.model.layers.first())
        .context("the model has no layers")?;
    // What is there may be one of the start's spheres, the last that holds the centre, as
    // later ones are filled over earlier ones (Add a sphere puts one in the middle).
    let inside = c.model.spheres.iter().rev().find(|s| {
        (0..3)
            .map(|a| (s.center[a] - center[a]).powi(2))
            .sum::<f64>()
            <= s.radius * s.radius
    });
    let (vp, vs, rho, qp, qs) = match inside {
        Some(s) => (s.vp, s.vs, s.rho, s.qp, s.qs),
        None => (layer.vp, layer.vs, layer.rho, layer.qp, layer.qs),
    };
    let mut sphere = json!({
        "center": center,
        "radius": radius,
        "vp": round(1.1 * vp),
        "vs": round(1.1 * vs),
        "rho": rho,
    });
    // It loses as the rock does: an inversion holds the start's quality factors, which a
    // sphere without them would differ from. An infinite one is what none says.
    for (key, q) in [("qp", qp), ("qs", qs)] {
        if let Some(q) = q.filter(|q| q.is_finite()) {
            sphere[key] = json!(q);
        }
    }
    let n = c.model.spheres.len();
    set(truth.as_table_mut(), &format!("model.sphere.{n}"), &sphere)?;
    let text = truth.to_string();
    Ok(format!(
        "# The true model: the observed traces come from it. The configuration's own model is\n\
         # where the inversion starts.\n{}",
        text.trim_start()
    ))
}

/// Lets tables follow whatever they are put after, instead of where they were in the text
/// they came from.
fn forget_positions(item: &mut Item) {
    match item {
        Item::Table(t) => {
            t.set_position(None);
            for (_, child) in t.iter_mut() {
                forget_positions(child);
            }
        }
        Item::ArrayOfTables(a) => {
            for t in a.iter_mut() {
                t.set_position(None);
                for (_, child) in t.iter_mut() {
                    forget_positions(child);
                }
            }
        }
        _ => {}
    }
}

/// The `[model]` of the configuration `text` alone, as TOML, comments kept: how the page
/// shows a true model.
pub fn model_of(text: &str) -> Result<String> {
    let doc: DocumentMut = text.parse().context("the configuration isn't valid TOML")?;
    let mut model = DocumentMut::new();
    model.insert(
        "model",
        doc.get("model")
            .context("the configuration has no model")?
            .clone(),
    );
    Ok(model.to_string())
}

/// What a configuration says about itself in the comment block it starts with, as JSON
/// `{about, look_for}`: its first paragraph, and the paragraph that starts `Look for:` (without
/// those words; null without one), each on one line, as the page shows an example. Paragraphs
/// end at an empty comment line; indented lines (commands to type) are no paragraph's, and the
/// block ends at the first line that isn't a comment. Empty and null for a text without one.
pub fn describe(text: &str) -> Json {
    let mut paragraphs: Vec<Vec<&str>> = vec![vec![]];
    for line in text.lines() {
        let Some(comment) = line.strip_prefix('#') else {
            break;
        };
        let comment = comment.strip_prefix(' ').unwrap_or(comment);
        if comment.trim().is_empty() || comment.starts_with(char::is_whitespace) {
            if !paragraphs.last().unwrap().is_empty() {
                paragraphs.push(vec![]);
            }
        } else {
            paragraphs.last_mut().unwrap().push(comment.trim());
        }
    }
    let about = paragraphs[0].join(" ");
    let look_for = paragraphs.iter().find_map(|p| {
        let first = p.first()?.strip_prefix("Look for:")?;
        Some(
            std::iter::once(first.trim())
                .chain(p[1..].iter().copied())
                .collect::<Vec<_>>()
                .join(" "),
        )
    });
    json!({ "about": about, "look_for": look_for })
}

/// The configuration `text` without its `[inversion]` (stages and mutes included), as TOML,
/// everything else as it was: what its forward run does. Two configurations whose forward
/// parts are equal differ in their inversion alone, so the page can tell an edit to the run
/// from one to the inversion.
pub fn forward_part(text: &str) -> Result<String> {
    let mut doc: DocumentMut = text.parse().context("the configuration isn't valid TOML")?;
    doc.remove("inversion");
    Ok(doc.to_string())
}

/// The configuration `text` with the `[inversion]` of `from` in place of its own (none if
/// `from` has none), stages and mutes included, everything else as it was: how the page's
/// Revert takes back edits to the run alone, keeping the FWI tab's edits, which it never
/// showed as waiting to be applied. The inversion goes where `text` had its own, or at the end.
pub fn with_inversion_of(text: &str, from: &str) -> Result<String> {
    let mut doc: DocumentMut = text.parse().context("the configuration isn't valid TOML")?;
    let from: DocumentMut = from.parse().context("the configuration isn't valid TOML")?;
    let mut places = Vec::new();
    if let Some(old) = doc.get("inversion") {
        positions(old, &mut places);
    }
    let place = match places.iter().min() {
        Some(&first) => first,
        None => {
            let mut all = Vec::new();
            for (_, item) in doc.iter() {
                positions(item, &mut all);
            }
            all.iter().max().map_or(0, |last| last + 1)
        }
    };
    doc.remove("inversion");
    if let Some(inversion) = from.get("inversion") {
        let mut inversion = inversion.clone();
        // Tables are written in the order of their positions, which here are `from`'s: one
        // place for all of the inversion's keeps it together, a table before its subtables.
        place_at(&mut inversion, place);
        doc.insert("inversion", inversion);
    }
    Ok(doc.to_string())
}

/// The positions of the tables in `item` (it and those below it).
fn positions(item: &Item, out: &mut Vec<isize>) {
    match item {
        Item::Table(table) => {
            out.extend(table.position());
            for (_, item) in table.iter() {
                positions(item, out);
            }
        }
        Item::ArrayOfTables(tables) => {
            for table in tables.iter() {
                out.extend(table.position());
                for (_, item) in table.iter() {
                    positions(item, out);
                }
            }
        }
        _ => {}
    }
}

/// Gives the tables in `item` (it and those below it) the position `place`.
fn place_at(item: &mut Item, place: isize) {
    let place_table = |table: &mut Table| {
        table.set_position(Some(place));
        for (_, item) in table.iter_mut() {
            place_at(item, place);
        }
    };
    match item {
        Item::Table(table) => place_table(table),
        Item::ArrayOfTables(tables) => tables.iter_mut().for_each(place_table),
        _ => {}
    }
}

/// The comment [`to_2d`] puts after the `remove_time_dispersion = false` it writes, by which
/// [`to_3d`] knows to take it out again.
const NO_TRANSFORM_IN_2D: &str =
    "  # 2D: a trace's tail never ends, so no time-dispersion transform (README, \"2D runs\")";

/// The configuration `text` as a 2D run in the x–z plane, as TOML, comments and layout kept:
/// one node along y (`grid.points`), every y position at 0 (sources, receiver lines and
/// points, sphere centres), and every snapshot of a plane on the x–z plane through y = 0 (a
/// volume stays a volume: in 2D it is that plane). The time-dispersion transform goes off
/// (`[scheme] remove_time_dispersion = false`, saying why): a 2D trace's tail never ends, and
/// un-warping a record cut short spreads its cut end across the trace (AGENTS.md, "2D runs"),
/// which spoilt the end of `layered.toml`'s by percents of its peak. Spacing and everything
/// else stay as they were. A receiver line along y collapses onto a point, and an xy or yz
/// snapshot becomes the x–z plane, so [`to_3d`] can't bring those back. A configuration that
/// is 2D already comes back as it is.
pub fn to_2d(text: &str) -> Result<String> {
    let c = Config::from_toml(text)?;
    if c.grid.points[1] == 1 {
        return Ok(text.to_string());
    }
    let mut doc: DocumentMut = text.parse().context("the configuration isn't valid TOML")?;
    set_y(&mut doc, 1, 0.0)?;
    each_table(doc.get_mut("snapshot"), &mut |snapshot| {
        if snapshot.get("plane").and_then(Item::as_str) != Some("volume") {
            set_value(snapshot, "plane", Value::from("xz"), true);
            set_value(snapshot, "at", Value::from(0.0), false);
        }
    });
    if c.scheme.remove_time_dispersion {
        set(
            doc.as_table_mut(),
            "scheme.remove_time_dispersion",
            &json!(false),
        )?;
        if let Some(value) = transform_off_in_2d(&mut doc) {
            value.decor_mut().set_suffix(NO_TRANSFORM_IN_2D);
        }
    }
    Ok(doc.to_string())
}

/// `[scheme] remove_time_dispersion`'s value, if there is one.
fn transform_off_in_2d(doc: &mut DocumentMut) -> Option<&mut Value> {
    doc.get_mut("scheme")
        .and_then(Item::as_table_like_mut)
        .and_then(|t| t.get_mut("remove_time_dispersion"))
        .and_then(Item::as_value_mut)
}

/// The 2D configuration `text` as a 3D run about `ny` nodes across y, as TOML, comments and
/// layout kept: every y position in the middle of the new grid (sources, receiver lines and
/// points, sphere centres, and the snapshots of x–z planes), at (ny - 1)/2 nodes of the
/// spacing along y. Fewer nodes than [`min_ny`] are raised to it, so the grid has room
/// between its absorbing layers across y for what sits in the middle. A sphere, a cylinder
/// along y in 2D, becomes a sphere. The `remove_time_dispersion = false` that [`to_2d`] wrote
/// (its comment says so) goes, so the default transform is back; one the configuration had of
/// its own stays. A configuration that is 3D already comes back as it is.
pub fn to_3d(text: &str, ny: usize) -> Result<String> {
    let c = Config::from_toml(text)?;
    if c.grid.points[1] != 1 {
        return Ok(text.to_string());
    }
    let ny = ny.max(min_ny(&c));
    let middle = (ny - 1) as f64 * spacing_y(&c) / 2.0;
    let mut doc: DocumentMut = text.parse().context("the configuration isn't valid TOML")?;
    set_y(&mut doc, ny, middle)?;
    each_table(doc.get_mut("snapshot"), &mut |snapshot| {
        if snapshot.get("plane").and_then(Item::as_str) == Some("xz") {
            set_value(snapshot, "at", Value::from(middle), true);
        }
    });
    let ours = transform_off_in_2d(&mut doc)
        .is_some_and(|v| v.decor().suffix().and_then(|s| s.as_str()) == Some(NO_TRANSFORM_IN_2D));
    if ours {
        set(
            doc.as_table_mut(),
            "scheme.remove_time_dispersion",
            &Json::Null,
        )?;
        // A [scheme] to_2d made for it goes with it.
        if doc
            .get("scheme")
            .and_then(Item::as_table_like)
            .is_some_and(|t| t.is_empty())
        {
            doc.remove("scheme");
        }
    }
    Ok(doc.to_string())
}

/// The true model `truth` (a `[model]`, as TOML) on the grid of the configuration `text`,
/// moved across y as [`to_2d`] and [`to_3d`] move a configuration, as TOML, comments and
/// layout kept: every sphere's centre at y = 0 on a 2D grid, and in the middle of the grid
/// across y on a 3D one, where those put the sources and receivers. The rest stays as it was.
/// This is how the FWI tab's true model follows the 2D switch: left behind, a sphere 155 m
/// off a 2D grid's one plane made the true model the start, and the gradient nothing.
pub fn truth_across(truth: &str, text: &str) -> Result<String> {
    let c = Config::from_toml(text)?;
    let ny = c.grid.points[1];
    let y = if ny == 1 {
        0.0
    } else {
        (ny - 1) as f64 * spacing_y(&c) / 2.0
    };
    let mut doc: DocumentMut = truth.parse().context("the true model isn't valid TOML")?;
    let model = doc
        .get_mut("model")
        .and_then(Item::as_table_like_mut)
        .context("the true model has no [model]")?;
    each_table(model.get_mut("sphere"), &mut |sphere| {
        // A centre that isn't three numbers is left for the inversion to refuse.
        if let Some(center) = sphere.get_mut("center").and_then(Item::as_array_mut)
            && center.len() == 3
        {
            center.replace(1, y);
        }
    });
    Ok(doc.to_string())
}

/// The grid's spacing along y.
fn spacing_y(c: &Config) -> f64 {
    match c.grid.spacing {
        Spacing::Uniform(h) => h,
        Spacing::PerAxis(h) => h[1],
    }
}

/// The fewest nodes across y [`to_3d`] gives a grid: 8, or the absorbing layers on both sides
/// with as many nodes between them as keep the middle node (where the sources and receivers
/// go) further from the layers than the stencil reaches, so none of it reads their damped
/// values (`Simulation::receivers_next_to_layers`).
fn min_ny(c: &Config) -> usize {
    let half = c.scheme.order / 2;
    (2 * c.boundary.pml_width + 2 * half + 1).max(8)
}

/// Sets the grid's nodes along y to `ny`, and every y position the configuration gives
/// (sources, receiver lines and points, sphere centres) to `y`, each value's formatting kept.
fn set_y(doc: &mut DocumentMut, ny: usize, y: f64) -> Result<()> {
    let root = doc.as_table_mut();
    root.get_mut("grid")
        .and_then(Item::as_table_like_mut)
        .and_then(|g| g.get_mut("points"))
        .and_then(Item::as_array_mut)
        .context("the configuration has no grid.points")?
        .replace(1, ny as i64);
    let set = |table: &mut dyn TableLike, key: &str| {
        if let Some(position) = table.get_mut(key).and_then(Item::as_array_mut) {
            position.replace(1, y);
        }
    };
    each_table(root.get_mut("source"), &mut |s| set(s, "position"));
    let mut under = |parent: &str, child: &str, keys: &[&str]| {
        let tables = root
            .get_mut(parent)
            .and_then(Item::as_table_like_mut)
            .and_then(|t| t.get_mut(child));
        each_table(tables, &mut |t| keys.iter().for_each(|k| set(t, k)));
    };
    under("receivers", "line", &["from", "to"]);
    under("receivers", "point", &["position"]);
    under("model", "sphere", &["center"]);
    Ok(())
}

/// Calls `f` on each table of an array of tables, written either way: `[[name]]` headers or
/// an array of inline tables.
fn each_table(item: Option<&mut Item>, f: &mut dyn FnMut(&mut dyn TableLike)) {
    match item {
        Some(Item::ArrayOfTables(tables)) => tables.iter_mut().for_each(|t| f(t)),
        Some(Item::Value(Value::Array(values))) => {
            for v in values.iter_mut() {
                if let Some(t) = v.as_inline_table_mut() {
                    f(t);
                }
            }
        }
        _ => {}
    }
}

/// Sets `key` in `table` to `value`, keeping the old value's formatting and comment; a key
/// that isn't there is added only if `add`.
fn set_value(table: &mut dyn TableLike, key: &str, mut value: Value, add: bool) {
    match table.get_mut(key).and_then(Item::as_value_mut) {
        Some(old) => {
            *value.decor_mut() = old.decor().clone();
            *old = value;
        }
        None if add => {
            table.insert(key, Item::Value(value));
        }
        None => {}
    }
}

fn round(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// The two configurations of a synthetic inversion, as TOML: the start (`text`, with an
/// `[inversion]` that reads its data from `observed`) and the truth (`text` with its model
/// replaced by the `[model]` in `truth`, writing its traces to `observed`, without snapshots).
/// Both get the same time step, absorbing layers and optimised coefficients, set for both
/// models (`shared_operator`), so the observed and the synthetic traces share their sampling.
pub fn synthetic(text: &str, truth: &str, observed: &str) -> Result<(String, String)> {
    let mut start: DocumentMut = text.parse().context("the configuration isn't valid TOML")?;
    let fragment: DocumentMut = truth.parse().context("the true model isn't valid TOML")?;
    let model = fragment
        .get("model")
        .context("the true model needs [[model.layer]]s (and [[model.sphere]]s)")?;
    let extra: Vec<&str> = fragment
        .iter()
        .map(|(k, _)| k)
        .filter(|k| *k != "model")
        .collect();
    ensure!(
        extra.is_empty(),
        "the true model is only [model]; it also has {}",
        extra.join(", ")
    );
    set(start.as_table_mut(), "inversion.observed", &json!(observed))?;
    let mut truth_doc = start.clone();
    let mut model = model.clone();
    // Where [model] is in the start, not where it was in the fragment.
    forget_positions(&mut model);
    truth_doc.insert("model", model);
    truth_doc.remove("inversion");
    truth_doc.remove("snapshot");
    set(truth_doc.as_table_mut(), "output.dir", &json!(observed))?;

    let start_cfg = Config::from_toml(&start.to_string())?;
    let truth_cfg = Config::from_toml(&truth_doc.to_string()).context("in the true model")?;
    let op = shared_operator(&start_cfg, &truth_cfg, Path::new("."))?;
    for doc in [&mut start, &mut truth_doc] {
        let t = doc.as_table_mut();
        set(t, "time.dt", &json!(op.dt))?;
        set(t, "time.courant", &Json::Null)?;
        set(t, "boundary.pml_vp_max", &json!(op.pml_vp_max))?;
        if let Some(p) = op.optimised_for {
            set(t, "scheme.optimised_for", &json!(p))?;
        }
    }
    Ok((start.to_string(), truth_doc.to_string()))
}

// The time a run takes, from the speeds measured on the machines the project runs on.

/// A kind of machine to plan a run for: how fast it steps, as measured, and what it holds.
/// [`profiles`] lists the measured ones; the page may pass its own, such as the speed it
/// measured in this browser.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    /// For programs: `browser-1`, `browser`, `devcontainer`, `apple-laptop`, `workstation`,
    /// `gpu`, `apple-gpu`, or the page's own.
    pub id: String,
    /// For people: the kind of machine, never a host's name.
    pub name: String,
    /// `browser`, `cpu` or `gpu`.
    pub kind: String,
    /// The slowest and fastest forward-run speeds measured, in Mcell/s (grid nodes × steps a
    /// second, as the progress line counts them), at stencil order `order`, on 3D grids.
    pub speed: [f64; 2],
    /// The stencil order `speed` was measured at.
    pub order: usize,
    #[serde(default)]
    pub cores: Option<usize>,
    /// The memory a run may take, in bytes.
    #[serde(default)]
    pub ram: Option<u64>,
    /// A GPU's memory, in bytes.
    #[serde(default)]
    pub gpu_memory: Option<u64>,
    /// For a GPU: the speeds of the CPU beside it, at `order`, which steps what the GPU
    /// doesn't: a gradient that rebuilds the forward wavefield, an inversion's receivers' runs,
    /// and every gradient where the GPU has no double precision.
    #[serde(default)]
    pub host_speed: Option<[f64; 2]>,
    /// For a GPU: whether it computes in double precision, in which a gradient's correlations
    /// are summed; one without (Apple's) steps forward runs only. True unless said.
    #[serde(default = "yes")]
    pub doubles: bool,
    /// Where the figures come from.
    #[serde(default)]
    pub source: String,
    /// Whether `speed` was measured over inversions' runs whole, each one's set-up with its
    /// stepping, as an inversion times its runs (vibe_rations::speed): an inversion timed by
    /// it is then set up in its speed, not again besides ([`estimate_time`]). Left out of
    /// what the page is sent where false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub set_up_in_speed: bool,
}

const GIB: u64 = 1 << 30;

fn yes() -> bool {
    true
}

/// The machines runs have been timed on, by kind (decision D8: generic names). Speeds are each
/// run's own Mcell/s, from its last progress line.
pub fn profiles() -> Vec<Profile> {
    let profile =
        |id: &str, name: &str, kind: &str, speed, order, cores, ram, source: &str| Profile {
            id: id.into(),
            name: name.into(),
            kind: kind.into(),
            speed,
            order,
            cores,
            ram,
            gpu_memory: None,
            host_speed: None,
            doubles: true,
            source: source.into(),
            set_up_in_speed: false,
        };
    let gpu = Profile {
        gpu_memory: Some(8 * GIB),
        // The workstation's CPU, beside the card.
        host_speed: Some([106.0, 117.0]),
        ..profile(
            "gpu",
            "Consumer GPU (GTX 1080, 8 GiB)",
            "gpu",
            [446.0, 664.0],
            8,
            None,
            Some(62 * GIB),
            "README, \"On an NVIDIA GPU\": a GeForce GTX 1080 at 446 (layered.toml), 504 \
             (Marmousi2's central part) and 664 Mcell/s (the whole section's grid) through \
             CUDA, 475, 497 and 651 through OpenCL; its gradients take 5.0–6.1 of its forward \
             runs' time (the research log's \"Inversions on a GPU\" and \"Shots spread over \
             workers and machines\"); the workstation CPU beside it",
        )
    };
    // Its memory is the laptop's, shared with the CPU.
    let apple_gpu = Profile {
        gpu_memory: Some(32 * GIB),
        host_speed: Some([198.0, 318.0]),
        doubles: false,
        ..profile(
            "apple-gpu",
            "Apple-silicon laptop's GPU (OpenCL)",
            "gpu",
            [682.0, 700.0],
            8,
            Some(10),
            // Not measured: the size such laptops commonly have.
            Some(32 * GIB),
            "the research log's \"The GPU's kernels through OpenCL\": an M1 Max's GPU at 682 \
             and 700 Mcell/s (layered.toml), within 2 × 10⁻⁵ of the CPU's results; it has no \
             double precision, so gradients and inversions step on the CPU beside it (README, \
             \"Speed\": 198–318 Mcell/s)",
        )
    };
    vec![
        profile(
            "browser-1",
            "Browser, one thread",
            "browser",
            [51.0, 51.0],
            4,
            Some(1),
            Some(crate::LIMIT),
            "README, \"Web app\", and AGENTS.md, \"Browser speeds (order 4)\": the explosion \
             example on one thread with SIMD128, 51 Mcell/s",
        ),
        profile(
            "browser",
            "Browser, ten threads (Apple-silicon laptop)",
            "browser",
            [234.0, 234.0],
            4,
            Some(10),
            Some(crate::LIMIT),
            "README, \"Web app\", and AGENTS.md, \"Browser speeds (order 4)\": the explosion \
             example on ten threads, 234 Mcell/s",
        ),
        profile(
            "devcontainer",
            "Dev container (Apple silicon, 8 cores)",
            "cpu",
            [156.0, 181.0],
            8,
            Some(8),
            Some(24 * GIB),
            "README, \"Marmousi2\" (`just marmousi2-bench`): the whole section at 178–181 \
             Mcell/s; the research log's Marmousi2 entry: its central part at 160–165; \
             AGENTS.md, \"Performance\": layered.toml at 156 on 4 cores, 176 on 8 (memory \
             bandwidth limits it); 8 CPUs and 24 GiB since 2026-11-23 (AGENTS.md, \"Run \
             natively on the host\")",
        ),
        profile(
            "apple-laptop",
            "Apple-silicon laptop (10 cores, native)",
            "cpu",
            [198.0, 318.0],
            8,
            Some(10),
            // Not measured: the size such laptops commonly have.
            Some(32 * GIB),
            "README, \"Speed\", the M1 Max natively: 198 (Marmousi2's central part), 229 \
             (layered.toml) and 318 Mcell/s (the whole section's grid)",
        ),
        profile(
            "workstation",
            "Workstation CPU (AVX2, 6 cores)",
            "cpu",
            [106.0, 117.0],
            8,
            Some(6),
            Some(62 * GIB),
            "README, \"Speed\", a 6-core Xeon with AVX2: 106 (layered.toml on 6 threads), 111 \
             (on 12), 114 (the whole section's grid) and 117 Mcell/s (Marmousi2's central \
             part)",
        ),
        gpu,
        apple_gpu,
    ]
}

/// The profile called `id` in [`profiles`].
pub fn profile(id: &str) -> Result<Profile> {
    profiles()
        .into_iter()
        .find(|p| p.id == id)
        .with_context(|| format!("there is no machine profile called {id:?}"))
}

// Machines measured by the runs they finished: a run server's own, from what it says of itself
// (`GET /api/info`), and the one a run's file imported on the page stands for.

/// The speeds, in Mcell/s, a measured run can be believed to have reached: a slow phone's one
/// thread to a large GPU, with room both ways. The page keeps the speeds it measures and is
/// given to the same (plan.js's `SPEED_RANGE`).
pub const SPEED_RANGE: [f64; 2] = [0.1, 1e5];

/// A finished run's speed, as a run server lists it (`GET /api/info`'s `speeds`:
/// vibe_rations::machine::Ran) or as the page reads it from a run's file it is given: its
/// forward runs' Mcell/s at its stencil order, on a device (vibe_rations::speed's terms).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Timed {
    /// The work it was: `run`, `gradient` or `inversion`.
    pub kind: String,
    /// `cpu`, or a GPU as its driver's kind and its name: `cuda: NAME`, `opencl: NAME`.
    pub device: String,
    pub mcells_per_second: f64,
    pub order: usize,
    /// The grid's nodes as configured: one across y is a 2D run's ([`Timed::is_3d`]).
    #[serde(default)]
    pub points: Option<[usize; 3]>,
    /// When it finished, in seconds since 1970.
    #[serde(default)]
    pub finished: Option<u64>,
}

impl Timed {
    /// Whether it could be a run's speed: within [`SPEED_RANGE`], at a stencil's order (2 to
    /// 16, even).
    pub fn believable(&self) -> bool {
        (SPEED_RANGE[0]..=SPEED_RANGE[1]).contains(&self.mcells_per_second)
            && (2..=16).contains(&self.order)
            && self.order.is_multiple_of(2)
    }

    /// Whether it is a 3D run's, as a profile's speed is ([`Profile::speed`]); not a 2D
    /// run's, nor one whose grid isn't known. 2D grids run slower, their rows too short to
    /// keep threads busy, so a 2D run's speed would time 3D runs several times too long: 13.2
    /// Mcell/s from explosion-2d.toml timed explosion.toml at 28 s on a run server where it
    /// stepped in 5.2 s, at 70.7. A 2D plan is timed by 3D speeds as [`estimate_time`] caps
    /// them, as this browser's own is (app.js keeps 3D runs' speeds only).
    pub fn is_3d(&self) -> bool {
        self.points.is_some_and(|p| p[1] > 1)
    }
}

/// A profile made from what was measured on a machine, with what the page says of it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Measured {
    #[serde(flatten)]
    pub profile: Profile,
    /// The machine in a few words, which its name holds and the page may cut short to fit: a
    /// CPU's or GPU's model, short (`Xeon E5-2620 v4`, `GTX 1080`), or the file imported;
    /// none where its server didn't say.
    pub machine: Option<String>,
    /// How many finished runs its speed rests on: none for a guess.
    pub runs: usize,
    /// For a guess, the built-in profile whose speed it takes (its name).
    pub guess: Option<String>,
    /// For a run server's GPU, the drivers that list it, as `--gpu=` names them: `cuda`,
    /// `opencl`.
    pub drivers: Vec<String>,
    /// For a speed imported from a run's file, what was taken from what, in words: "35.5
    /// Mcell/s at order 8, 4 threads, AVX2 loops; from run.json".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taken: Option<String>,
}

/// The slowest and fastest of the newest 3D runs' speeds `timed` ([`Timed::is_3d`]) on a
/// device that `on` takes, at the newest one's order: of the work `work` where any finished,
/// else of any work, since each counts its work in forward runs (a gradient's speed is that
/// of a forward run of its time). With how many there are, and whether they are of `work`.
fn measured_speed(
    timed: &[Timed],
    on: impl Fn(&str) -> bool,
    work: &str,
) -> Option<([f64; 2], usize, usize, bool)> {
    let on: Vec<&Timed> = timed
        .iter()
        .filter(|t| t.believable() && t.is_3d() && on(&t.device))
        .collect();
    let of_work: Vec<&Timed> = on.iter().copied().filter(|t| t.kind == work).collect();
    let is_work = !of_work.is_empty();
    let pool = if is_work { of_work } else { on };
    // Newest first, as a server lists them; of two in the same second, the first listed.
    let newest = pool
        .iter()
        .enumerate()
        .max_by_key(|(i, t)| (t.finished.unwrap_or(0), std::cmp::Reverse(*i)))?
        .1;
    let speeds: Vec<f64> = pool
        .iter()
        .filter(|t| t.order == newest.order)
        .map(|t| t.mcells_per_second)
        .collect();
    let slowest = speeds.iter().copied().fold(f64::INFINITY, f64::min);
    let fastest = speeds.iter().copied().fold(0.0, f64::max);
    Some(([slowest, fastest], newest.order, speeds.len(), is_work))
}

/// Speeds measured at stencil order `from` as they would be at `to` ([`order_speed`]).
fn at_order(speed: [f64; 2], from: usize, to: usize) -> [f64; 2] {
    speed.map(|s| s * order_speed(to) / order_speed(from))
}

/// A speed for people: three figures, whole above 100 Mcell/s.
fn mcells(s: f64) -> String {
    if s >= 100.0 {
        format!("{s:.0}")
    } else if s >= 10.0 {
        format!("{s:.1}")
    } else {
        format!("{s:.2}")
    }
}

/// A range of speeds for people: "62.7–80.5", or one figure for one speed.
fn speeds(s: [f64; 2]) -> String {
    let (a, b) = (mcells(s[0]), mcells(s[1]));
    if a == b { a } else { format!("{a}–{b}") }
}

/// `count` runs of the work `kind` in words: "3 forward runs", "a gradient".
fn works(kind: &str, count: usize) -> String {
    let (one, many) = match kind {
        "gradient" => ("gradient", "gradients"),
        "inversion" => ("inversion", "inversions"),
        _ => ("forward run", "forward runs"),
    };
    counted(count, one, many)
}

/// A CPU's model as the system names it, short: without the marks, the vendor, the
/// generation, the core count and the clock (`Intel(R) Xeon(R) CPU E5-2620 v4 @ 2.10GHz` is
/// `Xeon E5-2620 v4`, `AMD Ryzen 9 5950X 16-Core Processor` is `Ryzen 9 5950X`); Apple's
/// keeps its maker, without which `M1 Max` says little.
pub fn short_cpu(name: &str) -> String {
    // ARM's numbers, where the kernel names no model (vibe_rations::machine), say nothing
    // shorter.
    if name.starts_with("CPU implementer") {
        return name.to_string();
    }
    // "13th", as in "13th Gen".
    let ordinal = |w: &str| {
        let digits = w.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        !digits.is_empty()
            && digits.chars().all(|c| c.is_ascii_digit())
            && ["st", "nd", "rd", "th"].contains(&&w[digits.len()..])
    };
    let name = name.split(" @ ").next().unwrap_or(name);
    let words: Vec<&str> = name
        .split_whitespace()
        .map(|w| {
            w.trim_end_matches("(R)")
                .trim_end_matches("(TM)")
                .trim_end_matches("(tm)")
        })
        .take_while(|w| !w.eq_ignore_ascii_case("with") && *w != "w/")
        .filter(|w| {
            !matches!(*w, "" | "Intel" | "AMD" | "CPU" | "Processor" | "Gen")
                && !w.to_ascii_lowercase().ends_with("-core")
                && !w.to_ascii_lowercase().ends_with("-cores")
                && !ordinal(w)
        })
        .collect();
    if words.is_empty() {
        name.trim().to_string()
    } else {
        words.join(" ")
    }
}

/// A GPU's name as its driver gives it, short: without the marks and the maker's brands
/// (`NVIDIA GeForce RTX 4090` is `RTX 4090`).
pub fn short_gpu(name: &str) -> String {
    let words: Vec<&str> = name
        .split_whitespace()
        .map(|w| w.trim_end_matches("(R)").trim_end_matches("(TM)"))
        .filter(|w| !matches!(*w, "" | "NVIDIA" | "GeForce" | "AMD"))
        .collect();
    if words.is_empty() {
        name.trim().to_string()
    } else {
        words.join(" ")
    }
}

/// `p` timed by the speeds `timed` on a device that `on` takes ([`measured_speed`]), or, where
/// none finished there, at `nearest`'s speeds, said to be a guess, and why where runs that
/// flushed subnormal numbers (`flushed`) did; named for people after the run server and
/// `machine` (a CPU's or GPU's model, short), or `part` ("CPU", "GPU") where it said none.
#[allow(clippy::too_many_arguments)]
fn on_server(
    mut p: Profile,
    nearest: &Profile,
    timed: &[Timed],
    flushed: &[Timed],
    on: impl Fn(&str) -> bool,
    work: &str,
    machine: Option<String>,
    part: &str,
    drivers: Vec<String>,
) -> Measured {
    let named = machine
        .as_deref()
        .map_or(format!("Run server's {part}"), |m| {
            format!("Run server, {m}")
        });
    let only_flushed = measured_speed(flushed, &on, work).is_some();
    let (runs, guess) = match measured_speed(timed, &on, work) {
        Some((speed, order, n, is_work)) => {
            p.speed = speed;
            p.order = order;
            // An inversion's speed has its runs' set-up in it.
            p.set_up_in_speed = is_work && work == "inversion";
            let what = if is_work {
                format!("{} at order {order}", works(work, n))
            } else {
                let one = works(work, 1).replacen("1 ", "", 1);
                let a = if one.starts_with(['a', 'e', 'i', 'o', 'u']) {
                    "an"
                } else {
                    "a"
                };
                format!(
                    "{} at order {order} (none {a} {one} yet)",
                    counted(n, "finished run", "finished runs"),
                )
            };
            p.name = named;
            p.source = format!(
                "measured on the run server: {what}, {} Mcell/s",
                speeds(speed)
            );
            (n, None)
        }
        None => {
            p.speed = nearest.speed;
            p.order = nearest.order;
            p.name = format!("{named} (not timed)");
            let why = if only_flushed {
                format!(
                    "the 3D runs finished on the run server's {part} flushed subnormal \
                     numbers (it was started with --flush-subnormals), which takes up to a \
                     third less time on an Intel CPU than the runs these steps make"
                )
            } else {
                format!("no 3D run has finished on the run server's {part} yet")
            };
            p.source = format!(
                "a guess: {why}, so it is timed as the {} is ({} Mcell/s at order {})",
                nearest.name,
                speeds(nearest.speed),
                nearest.order
            );
            (0, Some(nearest.name.clone()))
        }
    };
    Measured {
        profile: p,
        machine,
        runs,
        guess,
        drivers,
        taken: None,
    }
}

/// The machine a run server describes (`info`: what `GET /api/info` answers) as profiles to
/// plan for: its CPU (`this-server`), then its GPUs (`this-server-gpu-N`; a card that CUDA and
/// OpenCL both list, once), with its cores (unknown where it says none, not its threads),
/// the memory a run may have now (`available`, else all of it), each GPU's memory and
/// precision, and the speeds of the runs
/// it finished on that device ([`measured_speed`], of the work `work`: `run`, `gradient` or
/// `inversion`; 3D runs' only). Where none finished there, the speed is the nearest
/// built-in profile's,
/// said to be a guess: an Apple-silicon laptop's on a Mac with one, the dev container's on
/// other ARM, the workstation's on x86; a consumer GPU's, or Apple's for one without double
/// precision. A GPU's CPU beside it is the server's. None for a server that says nothing of
/// its machine.
pub fn server_profiles(info: &Json, work: &str) -> Vec<Measured> {
    let m = &info["machine"];
    if !m.is_object() {
        return Vec::new();
    }
    // The runs these steps make keep subnormal numbers, and so did every run the built-in
    // profiles were read off: a run that flushed them is timed apart.
    #[derive(Deserialize)]
    struct Listed {
        #[serde(flatten)]
        timed: Timed,
        #[serde(default)]
        subnormals: Subnormals,
    }
    let (timed, flushed): (Vec<Listed>, Vec<Listed>) = info["speeds"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| Listed::deserialize(t).ok())
        .partition(|l| l.subnormals.kept());
    let timed: Vec<Timed> = timed.into_iter().map(|l| l.timed).collect();
    let flushed: Vec<Timed> = flushed.into_iter().map(|l| l.timed).collect();
    let builtin = |id: &str| profile(id).expect("a built-in profile");
    let count = |v: &Json| v.as_u64().filter(|&n| n > 0).map(|n| n as usize);
    // Its cores where it knows them: its threads are not (twice as many with SMT), and taken
    // for them they let the steps run twice as many threads as cores without a word.
    let cores = count(&m["cores"]);
    let ram = info["available"].as_u64().or_else(|| m["memory"].as_u64());
    let nearest = builtin(match (m["os"].as_str(), m["arch"].as_str()) {
        (Some("macos"), Some("aarch64")) => "apple-laptop",
        (_, Some("aarch64")) => "devcontainer",
        _ => "workstation",
    });
    let cpu = on_server(
        Profile {
            id: "this-server".into(),
            kind: "cpu".into(),
            cores,
            ram,
            gpu_memory: None,
            host_speed: None,
            doubles: true,
            ..nearest.clone()
        },
        &nearest,
        &timed,
        &flushed,
        |d| d == "cpu",
        work,
        m["cpu"].as_str().map(short_cpu),
        "CPU",
        Vec::new(),
    );
    // Each card once, under every driver that lists it.
    let mut cards: Vec<(String, Vec<String>, u64, bool)> = Vec::new();
    for g in info["gpus"].as_array().into_iter().flatten() {
        let (Some(driver), Some(name)) = (g["kind"].as_str(), g["name"].as_str()) else {
            continue;
        };
        let memory = g["memory"].as_u64().unwrap_or(0);
        let doubles = g["doubles"].as_bool().unwrap_or(true);
        match cards.iter_mut().find(|c| c.0 == name) {
            Some(card) => {
                if !card.1.iter().any(|d| d == driver) {
                    card.1.push(driver.into());
                }
                card.2 = card.2.max(memory);
                card.3 |= doubles;
            }
            None => cards.push((name.into(), vec![driver.into()], memory, doubles)),
        }
    }
    let mut all = vec![cpu];
    for (i, (name, drivers, memory, doubles)) in cards.into_iter().enumerate() {
        let nearest = builtin(if doubles { "gpu" } else { "apple-gpu" });
        let devices: Vec<String> = drivers.iter().map(|d| format!("{d}: {name}")).collect();
        let mut gpu = on_server(
            Profile {
                id: format!("this-server-gpu-{i}"),
                kind: "gpu".into(),
                cores,
                ram,
                gpu_memory: (memory > 0).then_some(memory),
                doubles,
                ..nearest.clone()
            },
            &nearest,
            &timed,
            &flushed,
            |d| devices.iter().any(|x| x == d),
            work,
            Some(short_gpu(&name)),
            "GPU",
            drivers,
        );
        // The CPU beside it is the server's, as measured or guessed, at the card's order.
        let host = &all[0].profile;
        gpu.profile.host_speed = Some(at_order(host.speed, host.order, gpu.profile.order));
        all.push(gpu);
    }
    all
}

/// A run's speed as the page imports it from the file the run wrote, and keeps it: what a run
/// server lists of its runs ([`Timed`]), with the CPU's threads and loops and the file's name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Imported {
    #[serde(flatten)]
    pub timed: Timed,
    pub threads: usize,
    /// The CPU's update loops: `plain`, `avx2` or `fma` (vibe_rations::simd::Kernels).
    pub kernels: String,
    /// The file's name, as the visitor's computer gave it.
    pub from: String,
}

/// What a run's file (`text`, named `name`) records of the run's speed, for the page to time
/// runs by: `run.json`, `gradient.json` or `inversion.json`, told apart by their fields, not
/// their names (a download may be renamed), and read as a run server reads its own runs'
/// (vibe_rations::machine::Ran::parse), so the page takes from it what a server would.
/// Refused, saying why in words, where it isn't such a file, records no speed (written by a
/// version from before runs recorded theirs, or by an inversion stopped before it timed
/// anything), records one timed while other work shared the CPU (a run server's run beside
/// an inversion), records one no run could reach (0 or less, or out of [`SPEED_RANGE`], or at
/// an order no stencil has), or is a 2D run's, which would time 3D runs several times too
/// long ([`Timed::is_3d`]).
pub fn imported_speed(name: &str, text: &str) -> Result<Imported> {
    const FILES: &str = "a run's run.json, gradient.json or inversion.json";
    let json: Json =
        serde_json::from_str(text).with_context(|| format!("{name} isn't JSON, as {FILES} is"))?;
    let fields = json
        .as_object()
        .filter(|f| !f.is_empty())
        .with_context(|| format!("{name} holds no fields: it isn't {FILES}"))?;
    let has = |key: &str| fields.contains_key(key);
    // Each file's own fields: an inversion's stages, a gradient's checkpoints, a run's steps.
    let kind = if has("stages") && has("unknowns") {
        "inversion"
    } else if has("checkpoint_every") && has("strategy") {
        "gradient"
    } else if has("steps") && has("dt") {
        "run"
    } else {
        bail!("{name} isn't {FILES}: it has none of their fields");
    };
    let Some(speed) = fields.get("mcells_per_second") else {
        bail!(
            "{name} records no speed: a version of vibe-rations from before runs recorded \
             theirs wrote it, or its run stopped before any of it was timed; run it again with \
             this version"
        );
    };
    let speed = speed
        .as_f64()
        .with_context(|| format!("{name} records a speed of {speed}, which isn't a number"))?;
    ensure!(
        speed != 0.0,
        "{name} records 0 Mcell/s: its run was over too soon to be timed; import a longer one's"
    );
    ensure!(
        speed > 0.0,
        "{name} records {speed} Mcell/s, and a speed is more than 0"
    );
    ensure!(
        fields.get("subnormals").and_then(Json::as_str) != Some("flushed"),
        "{name}'s run flushed subnormal numbers (--flush-subnormals), which takes up to a third \
         less time on an Intel CPU than the runs the page times: import the file of a run that \
         kept them"
    );
    ensure!(
        fields.get("shared") != Some(&Json::Bool(true)),
        "{name}'s run shared its machine's CPU with other work (an inversion beside it on a \
         run server), so its {speed} Mcell/s is not the machine's: import the file of a run \
         that had it to itself"
    );
    let ran = Ran::parse(kind, text).with_context(|| {
        format!(
            "{name} records a speed without all it is of (the work, order, threads and loops): \
             an older version of vibe-rations wrote it; run it again with this one"
        )
    })?;
    let imported = Imported {
        timed: Timed {
            kind: ran.kind,
            device: ran.device,
            mcells_per_second: ran.mcells_per_second,
            order: ran.order,
            points: Some(ran.points),
            finished: Some(ran.finished),
        },
        threads: ran.threads,
        kernels: ran.kernels,
        from: name.to_string(),
    };
    ensure!(
        imported.timed.believable(),
        "{name} records {speed} Mcell/s at order {}, which no run reaches",
        imported.timed.order
    );
    ensure!(imported.threads > 0, "{name} records a run on no threads");
    let [nx, ny, nz] = ran.points;
    ensure!(
        imported.timed.is_3d(),
        "{name} is a 2D run's ({nx} × {ny} × {nz} nodes), and 2D grids run slower than 3D \
         ones, their rows too short to keep threads busy: its speed would time 3D runs \
         several times too long. Import a 3D run's file"
    );
    Ok(imported)
}

/// The machine a run's imported speed (`record`: an [`Imported`], as the page keeps it) stands
/// for, as a profile of its own, `measured`: a CPU on its threads, or a GPU with the nearest
/// built-in GPU's CPU beside it (Apple's for one of Apple's, else the consumer GPU's), at the
/// one speed measured, at its order; its memory unknown. Not the chosen machine's speed
/// changed: a built-in profile's name and source cite the runs its figures came from, and a
/// file names no machine, so the page can't tell which profile it was. Refuses what
/// [`imported_speed`] would not have taken (a key edited by hand, another version's, a 2D
/// run's or one whose grid it doesn't say).
pub fn imported_profile(record: &Json) -> Result<Measured> {
    let r = Imported::deserialize(record)
        .context("an imported speed is {kind, device, mcells_per_second, order, threads, …}")?;
    let t = &r.timed;
    ensure!(
        t.believable() && r.threads > 0,
        "{} Mcell/s at order {} on {} threads is no run's speed",
        t.mcells_per_second,
        t.order,
        r.threads
    );
    ensure!(
        ["run", "gradient", "inversion"].contains(&t.kind.as_str()),
        "{:?} is no work a run's file records",
        t.kind
    );
    ensure!(
        t.is_3d(),
        "an imported speed is a 3D run's, with its grid's points"
    );
    let at = format!(
        "{} Mcell/s at order {}",
        mcells(t.mcells_per_second),
        t.order
    );
    // A file renamed says what it was.
    let what = match t.kind.as_str() {
        "gradient" => "a gradient's",
        "inversion" => "an inversion's",
        _ => "a run's",
    };
    let from = if r.from.starts_with(&t.kind) {
        r.from.clone()
    } else {
        format!("{} ({what})", r.from)
    };
    let speed = [t.mcells_per_second; 2];
    let gpu = t.device.split_once(": ");
    let (profile, taken) = match gpu {
        None => {
            let loops = match r.kernels.as_str() {
                "plain" => "plain loops",
                "avx2" => "AVX2 loops",
                "fma" => "fused loops (FMA)",
                other => other,
            };
            let taken = format!("{at}, {}, {loops}", counted(r.threads, "thread", "threads"));
            let profile = Profile {
                id: "measured".into(),
                name: format!(
                    "Measured ({}, {})",
                    r.from,
                    counted(r.threads, "thread", "threads")
                ),
                kind: "cpu".into(),
                speed,
                order: t.order,
                // The threads the run took, not the cores its machine has, which the file
                // doesn't say: unknown, as no warning about threads past them is sound.
                cores: None,
                ram: None,
                gpu_memory: None,
                host_speed: None,
                doubles: true,
                source: format!("measured where {from} was written: {taken}"),
                set_up_in_speed: t.kind == "inversion",
            };
            (profile, taken)
        }
        Some((driver, card)) => {
            let nearest = self::profile(if card.contains("Apple") {
                "apple-gpu"
            } else {
                "gpu"
            })?;
            let host = nearest.host_speed.unwrap_or(nearest.speed);
            let through = if driver == "cuda" { "CUDA" } else { "OpenCL" };
            let taken = format!("{at} on {} through {through}", short_gpu(card));
            let profile = Profile {
                id: "measured".into(),
                name: format!("Measured ({}, a GPU)", r.from),
                kind: "gpu".into(),
                speed,
                order: t.order,
                cores: None,
                ram: None,
                gpu_memory: None,
                host_speed: Some(at_order(host, nearest.order, t.order)),
                doubles: nearest.doubles,
                source: format!(
                    "measured where {from} was written: {taken}; the CPU beside it timed as the \
                     {}'s",
                    nearest.name
                ),
                set_up_in_speed: t.kind == "inversion",
            };
            (profile, taken)
        }
    };
    Ok(Measured {
        profile,
        machine: Some(r.from.clone()),
        runs: 1,
        guess: None,
        drivers: gpu
            .map(|(driver, _)| vec![driver.to_string()])
            .unwrap_or_default(),
        taken: Some(format!("{taken}; from {from}")),
    })
}

/// How a gradient run gets the forward wavefield back (`gradient`'s flags).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Rebuild {
    /// Replayed from checkpoints, the default.
    #[default]
    Checkpoints,
    /// `--reconstruct`.
    Reconstruct,
    /// `--surface`.
    Surface,
}

/// What a plan is for: a way of running the configuration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// `run`: one forward run, every source at once.
    Run,
    /// `run --shots`: a forward run per source.
    Shots,
    /// `gradient`.
    Gradient(Rebuild),
    /// `invert`; `reconstruct` as `[inversion] reconstruct` says when none; `cpu` for the
    /// CPU taking shots too beside the GPU (`--cpu`, with `--gpu` only).
    Invert {
        reconstruct: Option<bool>,
        cpu: bool,
    },
}

impl Mode {
    /// Reads `"run"`, or `{kind: "run" | "shots" | "gradient" | "invert", strategy:
    /// "checkpoints" | "reconstruct" | "surface", reconstruct: bool, cpu: bool}`; none is a
    /// run.
    pub fn from_json(v: &Json) -> Result<Self> {
        let kind = match v {
            Json::Null => "run",
            Json::String(k) => k.as_str(),
            Json::Object(o) => o.get("kind").and_then(Json::as_str).unwrap_or("run"),
            _ => bail!("a mode is a name or {{kind, …}}, not {v}"),
        };
        Ok(match kind {
            "run" => Mode::Run,
            "shots" => Mode::Shots,
            "gradient" => Mode::Gradient(match v["strategy"].as_str() {
                None | Some("checkpoints") => Rebuild::Checkpoints,
                Some("reconstruct") => Rebuild::Reconstruct,
                Some("surface") => Rebuild::Surface,
                Some(other) => bail!(
                    "a gradient's strategy is checkpoints, reconstruct or surface, not {other:?}"
                ),
            }),
            "invert" => Mode::Invert {
                reconstruct: v["reconstruct"].as_bool(),
                cpu: v["cpu"].as_bool().unwrap_or(false),
            },
            other => bail!("a mode is run, shots, gradient or invert, not {other:?}"),
        })
    }

    /// The memory it needs at most, from the plan; none for an inversion without
    /// `[inversion]`, or a gradient inside a surface that doesn't fit.
    pub fn peak(self, p: &Preview) -> Option<u64> {
        let m = &p.memory;
        Some(match self {
            Mode::Run => m.run.peak,
            Mode::Shots => m.shot.peak,
            Mode::Gradient(Rebuild::Checkpoints) => m.gradient.checkpoints.peak,
            Mode::Gradient(Rebuild::Reconstruct) => m.gradient.reconstruct.as_ref()?.peak,
            Mode::Gradient(Rebuild::Surface) => m.gradient.surface.as_ref()?.peak,
            Mode::Invert { reconstruct, .. } => {
                let i = m.invert.as_ref()?;
                if reconstruct.unwrap_or(i.reconstructs) {
                    i.reconstruct.as_ref()?.peak
                } else {
                    i.checkpoints.peak
                }
            }
        })
    }

    /// Whether a GPU takes it (`--gpu`): forward runs, gradients that replay checkpoints and
    /// inversions, whose gradients replay them whatever `reconstruct` says; not a gradient that
    /// rebuilds the forward wavefield (`--reconstruct`, `--surface`), which `gradient --gpu`
    /// refuses.
    pub fn on_gpu(self) -> bool {
        !matches!(
            self,
            Mode::Gradient(Rebuild::Reconstruct | Rebuild::Surface)
        )
    }
}

/// Trials of the line search per iteration: L-BFGS took the full step at the first try every
/// time on Marmousi2's central part (the research log's Marmousi2 entry, "Inversion"). A
/// search makes its first trial as its gradient run wherever L-BFGS scales the step by its
/// pairs (`Inversion::iterate`), so only each stage's first iteration has a trial's forward
/// runs besides its gradient's.
const TRIALS: f64 = 1.0;
/// A GPU run's start: the context 0.13 s, NVRTC 0.13 s and loading the compiled kernels 0.07
/// s (the research log's "The time step on a GPU").
const GPU_START: f64 = 0.33;
/// Outside the stepping a GPU run spends about 1 s on small grids and 4.5 s on the whole
/// Marmousi2 section's 19.3 M nodes, setting the model up and writing outputs (the research
/// log's "The time step on a GPU", the host's share): 1 s and 0.18 µs a node, with
/// [`GPU_START`].
const GPU_SET_UP: (f64, f64) = (1.0, 0.18e-6);
/// Outside the stepping a run on a CPU spends less, with nothing to copy to a card: 0.07–0.18 s
/// on 2D grids of 7–34 k nodes, 0.12–0.22 s on explosion.toml's 0.68 M, 0.25–0.47 s on
/// layered.toml's and Marmousi2's central part's 1.35–1.39 M and 2.7 s on the whole section's
/// 19.3 M, on a cloud container's 4 cores (the research log, "A run's set-up on a CPU"); 0.3–0.4
/// s on the central part's on the dev container (the research log's Marmousi2 entry, 15.1–15.5
/// s against 14.7–15.2 s of stepping): 0.2 s and the GPU's 0.18 µs a node. An inversion's runs
/// inside it, which read and write no files, are counted at this too: on a grid as small as
/// the sphere's, it stands for their stepping slower than larger grids do.
const SET_UP: (f64, f64) = (0.2, 0.18e-6);
/// 2D grids are small, and their rows too short to keep threads busy: 30–36 Mcell/s on 101 ×
/// 101 nodes (one thread and four) and 44–70 on 201 × 201 on a cloud container's 4 cores (the
/// research log, "Speed, and many products at once"; Marmousi2's 2D part ran at 40 there).
const SPEED_2D: [f64; 2] = [30.0, 70.0];
/// A run the page watches on the run server takes about 12% longer than one left headless
/// (AGENTS.md, Notes, "Remote runs": 18.7–19.6 s against 21.3–22.1 s watched).
const WATCHED: f64 = 1.0 / 0.88;

/// The speed at stencil order `order` relative to order 8's, from the README's "Speeds on 4
/// cores: order 4 about 220 Mcell/s, 8 about 160, 12 about 130, 16 about 105" (Accuracy):
/// the time per update is interpolated linearly between those orders, and extrapolated to
/// order 2 as from 4 to 8.
pub fn order_speed(order: usize) -> f64 {
    const MEASURED: [(f64, f64); 4] = [(4.0, 220.0), (8.0, 160.0), (12.0, 130.0), (16.0, 105.0)];
    let o = order as f64;
    let cost = |i: usize| 160.0 / MEASURED[i].1;
    let i = MEASURED[..3]
        .iter()
        .rposition(|&(at, _)| at <= o)
        .unwrap_or(0);
    let (a, b) = (MEASURED[i].0, MEASURED[i + 1].0);
    let c = cost(i) + (cost(i + 1) - cost(i)) * (o - a) / (b - a);
    1.0 / c
}

/// How long a run takes on a machine: a range, in seconds, and what it rests on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TimeEstimate {
    /// At the profile's fastest speed, and at its slowest.
    pub low: f64,
    pub high: f64,
    /// For people: "20–25 min", "about 3 s", "50 min – 1 h 10 min" ([`format_range`]).
    pub text: String,
    /// The work, least and most: a forward run's cell updates times `equivalents`.
    pub cell_updates: [f64; 2],
    /// The work in forward runs, least and most: 1 for `run`, the shots for `run --shots`,
    /// 4.5–5 for a gradient, and for an inversion its gradients and line-search trials.
    pub equivalents: [f64; 2],
    /// The speeds used, in Mcell/s: the profile's at this order, on this grid.
    pub speed: [f64; 2],
    /// The machine it is for.
    pub profile: String,
    /// What else it assumes, for people.
    pub notes: Vec<String>,
}

/// What a way of running a planned run writes ([`written`]), in bytes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Written {
    /// All of it: what comes back from another machine.
    pub total: u64,
    /// The forward runs whose files it writes (the plan's `disk.total` each: traces, gathers,
    /// snapshots, run.json): one, one per source with `--shots`, none for `invert`.
    pub runs: usize,
    /// Whether it writes the model's three arrays besides (the plan's `disk.model`): a
    /// gradient's grad_vp, grad_vs and grad_rho, an inversion's vp, vs and rho (with
    /// inversion.json, its history: a few kB).
    pub model: bool,
}

/// What `mode` writes for the run `plan` describes: `run` the run's files, `run --shots`
/// those of a run per source, `gradient` the run's and the gradient's three arrays, and
/// `invert` the model it ends with (memory::Disk).
pub fn written(plan: &Preview, mode: Mode) -> Written {
    let (runs, model) = match mode {
        Mode::Run => (1, false),
        Mode::Shots => (plan.sources.max(1), false),
        Mode::Gradient(_) => (1, true),
        Mode::Invert { .. } => (0, true),
    };
    let d = &plan.disk;
    Written {
        total: d
            .total
            .saturating_mul(runs as u64)
            .saturating_add(if model { d.model } else { 0 }),
        runs,
        model,
    }
}

/// How long `mode` takes for the run `plan` describes on the machine `profile`: its work in
/// forward runs, at the profile's speeds measured at its order scaled to this run's order
/// ([`order_speed`]), capped at what 2D grids reach, plus setting each run up, and a GPU's
/// start; an inversion on a profile whose speed inversions were measured at is set up in
/// that speed ([`Profile::set_up_in_speed`]). `watched` for a run the page draws as it steps on the run server.
///
/// On a GPU profile a gradient takes [`GPU_GRADIENT_RUNS`] of the card's forward runs, and an
/// inversion's runs are set up as a CPU's are (they read and write no files; the card is
/// opened afresh for each, 0.2 s); the receivers' runs of its preconditioner step on the CPU
/// beside the card, at `host_speed`. A gradient rebuilding the forward wavefield, or any
/// gradient on a GPU without double precision (Apple's), steps on that CPU instead. With
/// `cpu` the CPU takes shots too ([`spread`]).
pub fn estimate_time(
    plan: &Preview,
    mode: Mode,
    profile: &Profile,
    watched: bool,
) -> Result<TimeEstimate> {
    estimate(plan, mode, profile, watched, true)
}

/// [`estimate_time`], with an inversion's searches as they run (`eager`: the first trial of
/// every iteration but a stage's first is its gradient run), or as they ran until 2026-12-22,
/// a forward run per shot for every iteration's trial: what the times measured before then
/// are of.
fn estimate(
    plan: &Preview,
    mode: Mode,
    profile: &Profile,
    watched: bool,
    eager: bool,
) -> Result<TimeEstimate> {
    ensure!(
        profile.speed[0] > 0.0 && profile.speed[1] >= profile.speed[0],
        "a profile's speeds are [slowest, fastest], above 0, not {:?}",
        profile.speed
    );
    if let (Mode::Gradient(Rebuild::Surface), Some(why)) =
        (mode, &plan.memory.gradient.surface_refused)
    {
        bail!("gradient --surface is refused here: {why}");
    }
    let mut notes = Vec::new();
    let gpu = profile.kind == "gpu";
    let gradients = matches!(mode, Mode::Gradient(_) | Mode::Invert { .. });
    // Whether the card steps it, and else, on a GPU profile, why the CPU beside it does.
    let on_card = gpu && mode.on_gpu() && (profile.doubles || !gradients);
    let host = profile.host_speed.unwrap_or(profile.speed);
    if gpu && !mode.on_gpu() {
        notes.push(
            "on the CPU beside the GPU: a GPU's gradient replays checkpoints, and this one \
             rebuilds the forward wavefield"
                .into(),
        );
    } else if gpu && !on_card {
        notes.push(
            "on the CPU beside the GPU: the GPU has no double precision, in which a gradient's \
             correlations are summed"
                .into(),
        );
    }
    let order = order_speed(plan.order) / order_speed(profile.order);
    let at = |s: [f64; 2]| -> [f64; 2] {
        let s = s.map(|s| s * order);
        if plan.is_2d {
            [s[0].min(SPEED_2D[0]), s[1].min(SPEED_2D[1])]
        } else {
            s
        }
    };
    let speed = at(if gpu && !on_card { host } else { profile.speed });
    let host = at(host);
    if plan.is_2d {
        notes.push(format!(
            "a 2D grid: rows too short to keep threads busy ({}–{} Mcell/s measured)",
            SPEED_2D[0], SPEED_2D[1]
        ));
    }

    let rebuilt = |r: Rebuild| match r {
        Rebuild::Checkpoints => 1.0,
        Rebuild::Reconstruct => REBUILT,
        Rebuild::Surface => INSIDE_A_SURFACE,
    };
    let invert = match (mode, &plan.memory.invert, &plan.memory.invert_refused) {
        (Mode::Invert { .. }, None, Some(why)) => bail!("invert refuses its [inversion]: {why}"),
        (Mode::Invert { .. }, None, None) => bail!("an inversion needs an [inversion] section"),
        (Mode::Invert { reconstruct, cpu }, Some(i), _) => Some((i, reconstruct, cpu)),
        _ => None,
    };
    // An inversion's shots take a round of `shots` shots' time, or less with the CPU beside
    // the card.
    let shots = invert.map_or(0, |(i, ..)| i.shots);
    let round = match invert {
        Some((_, _, true)) if on_card => {
            let (round, taken) = spread(shots);
            let slower = vibe_rations::shots::CPU_SLOWER;
            notes.push(if taken > 0 {
                format!(
                    "--cpu: the CPU takes {taken} of every {}, {slower} times slower than the \
                     GPU as measured, so a round of them takes {} on the GPU",
                    counted(shots, "shot", "shots"),
                    counted(round, "shot's time", "shots' time")
                )
            } else {
                format!(
                    "--cpu: the GPU takes all {}, since the CPU, {slower} times slower as \
                     measured, would end a round later",
                    counted(shots, "shot", "shots")
                )
            });
            round
        }
        _ => shots,
    };
    // The work in forward runs, with a gradient's fewest and most and an inversion's shots
    // `per_round` at a time: on the profile's machine, and on the CPU beside a GPU; and how
    // many runs are set up, one after another.
    let work = |g: f64, per_round: usize| -> (f64, f64, f64) {
        let Some((i, reconstruct, _)) = invert else {
            return match mode {
                Mode::Shots => (plan.sources as f64, 0.0, plan.sources as f64),
                Mode::Gradient(r) => (g * rebuilt(r), 0.0, 1.0),
                _ => (1.0, 0.0, 1.0),
            };
        };
        // A GPU's gradients replay checkpoints whatever `reconstruct` says.
        let g = g * if !on_card && reconstruct.unwrap_or(i.reconstructs) {
            REBUILT
        } else {
            1.0
        };
        let (shots, per_round) = (i.shots as f64, per_round as f64);
        let (probes, receivers) = (i.hessian_probes as f64, i.receiver_runs as f64);
        // Each stage starts with a gradient per shot, after its preconditioner's runs (the
        // probes' on the inversion's own worker); each iteration takes a gradient per shot,
        // and a trial's forward run per shot where the trial isn't that gradient run.
        let searched = if eager { i.guessed_steps } else { i.iterations };
        let (iterations, trials) = (i.iterations as f64, TRIALS * searched as f64);
        let stage = per_round * g + probes * shots * g;
        let set_ups = i.stages as f64 * (per_round + probes * shots + receivers)
            + (iterations + trials) * per_round;
        let all = i.stages as f64 * stage + (iterations * g + trials) * per_round;
        let receivers = i.stages as f64 * receivers;
        // On a card the receivers' runs stay on the CPU.
        if on_card {
            (all, receivers, set_ups)
        } else {
            (all + receivers, 0.0, set_ups)
        }
    };
    let runs = if on_card {
        GPU_GRADIENT_RUNS
    } else {
        GRADIENT_RUNS
    };
    let (fewest, fewest_beside, _) = work(runs[0], shots);
    let (most, most_beside, _) = work(runs[1], shots);
    let (quickest, quickest_beside, set_ups) = work(runs[0], round);
    let (slowest, slowest_beside, _) = work(runs[1], round);
    if on_card && gradients {
        notes.push(format!(
            "a gradient on the GPU takes {:.1}–{:.1} of its forward runs' time (a CPU's \
             {:.1}–{:.1})",
            runs[0], runs[1], GRADIENT_RUNS[0], GRADIENT_RUNS[1]
        ));
    }
    if let Some((i, reconstruct, _)) = invert {
        notes.push(format!(
            "{} starting with a gradient per shot, then {} of {}{}",
            counted(i.stages, "stage", "stages"),
            counted(i.iterations, "iteration", "iterations"),
            if eager {
                "a gradient per shot".to_string()
            } else {
                format!("{TRIALS} line-search trial and a gradient per shot")
            },
            match (reconstruct.unwrap_or(i.reconstructs), on_card) {
                (true, false) => ", the forward wavefield rebuilt",
                (true, true) => ", replaying checkpoints on the GPU whatever reconstruct says",
                _ => "",
            }
        ));
        if eager && i.iterations > 0 {
            notes.push(format!(
                "each line search taken to end at its first trial, which is the iteration's \
                 gradient run except where the step is a guess, tried with a forward run per \
                 shot before it: {} (a stage's first, and every one where no steps are \
                 remembered)",
                counted(i.guessed_steps, "iteration", "iterations")
            ));
        }
        if on_card && i.receiver_runs > 0 {
            notes.push(format!(
                "the receivers' {} a stage on the CPU beside the GPU",
                counted(i.receiver_runs, "run", "runs")
            ));
        }
    }
    let forward = plan.cell_updates as f64;
    // A run on its own reads and writes files, and on a GPU starts the card; an inversion's
    // runs inside it do neither.
    let (fixed, per_node) = if on_card && invert.is_none() {
        (GPU_SET_UP.0 + GPU_START, GPU_SET_UP.1)
    } else {
        SET_UP
    };
    // An inversion's speed measured has its runs' set-up in it: adding it again timed the
    // sphere inversion, which took 15.1 s, at 18.9–20.3 s.
    let extra = if invert.is_some() && profile.set_up_in_speed {
        notes.push("each run's set-up inside the speed, as in the inversions measured".into());
        0.0
    } else {
        set_ups * (fixed + per_node * plan.nodes.interior as f64)
    };
    let watched = if watched {
        notes.push("drawn as it steps: about 12% slower than headless".into());
        WATCHED
    } else {
        1.0
    };
    let time = |runs: f64, mcells: f64, beside: f64, host: f64| {
        (runs * forward / (mcells * 1e6) + beside * forward / (host * 1e6) + extra) * watched
    };
    let low = time(quickest, speed[1], quickest_beside, host[1]);
    let high = time(slowest, speed[0], slowest_beside, host[0]);
    let (fewest, most) = (fewest + fewest_beside, most + most_beside);
    Ok(TimeEstimate {
        low,
        high,
        text: format_range(low, high),
        cell_updates: [fewest * forward, most * forward],
        equivalents: [fewest, most],
        speed,
        profile: profile.id.clone(),
        notes,
    })
}

/// The time an inversion's `shots` take, in shots' time on the GPU, with the CPU beside it
/// taking shots too (`invert --gpu --cpu`), and how many the CPU takes: each shot goes to the
/// worker that would finish it first, as the shots are handed out (`shots.rs`), with the CPU
/// [`vibe_rations::shots::CPU_SLOWER`] times slower, as measured; a tie goes to the GPU.
fn spread(shots: usize) -> (usize, usize) {
    let slower = vibe_rations::shots::CPU_SLOWER;
    let (mut gpu, mut cpu, mut taken) = (0.0, 0.0, 0);
    for _ in 0..shots {
        if cpu + slower < gpu + 1.0 {
            cpu += slower;
            taken += 1;
        } else {
            gpu += 1.0;
        }
    }
    (f64::max(gpu, cpu).ceil() as usize, taken)
}

/// A duration for people, in s, min or h, never more than 59 of a unit before the next: "45
/// s", "12 min", "1 h 5 min", "14 h".
pub fn format_duration(seconds: f64) -> String {
    let s = seconds.max(0.0);
    if s < 0.5 {
        return "under 1 s".into();
    }
    if s < 89.5 {
        return format!("{} s", s.round());
    }
    let minutes = (s / 60.0).round() as u64;
    if minutes < 60 {
        return format!("{minutes} min");
    }
    let (h, m) = (minutes / 60, minutes % 60);
    if h >= 10 {
        return format!("{} h", (s / 3600.0).round());
    }
    if m == 0 {
        format!("{h} h")
    } else {
        format!("{h} h {m} min")
    }
}

/// A range of durations for people: "about 3 s", "20–25 min", "50 min – 1 h 10 min", "under
/// 1 s", "up to 2 s".
pub fn format_range(low: f64, high: f64) -> String {
    let (a, b) = (format_duration(low), format_duration(high));
    if a.starts_with("under ") {
        return if a == b { a } else { format!("up to {b}") };
    }
    if a == b {
        return format!("about {a}");
    }
    let unit = |t: &str| {
        let mut words = t.split(' ');
        match (words.next(), words.next(), words.next()) {
            (Some(n), Some(u), None) if n.parse::<u64>().is_ok() => Some(u.to_string()),
            _ => None,
        }
    };
    match (unit(&a), unit(&b)) {
        (Some(u), Some(v)) if u == v => format!("{}–{b}", a.trim_end_matches(&format!(" {u}"))),
        _ => format!("{a} – {b}"),
    }
}

// A bundle to take a run away: the configuration, its model files and how to run it.

/// A zip of everything a run needs elsewhere (decision D9: written here, stored without
/// compression, which model files hardly take): under a directory named after the run, the
/// configuration as `file`, its model files at the paths it names them by, `run.sh`, the
/// steps [`commands`] gives for `input` (its `mode`, `target` and flags) that belong in a
/// script, and `README.md`: how to run it, its plan ([`Preview::summary`]), what it writes
/// and, with `input.profile` (an id from [`profiles`] or a profile), how long it takes.
/// `files` holds the model files `toml` names, by those names; one missing, or of the wrong
/// shape, is refused as setting it up would.
///
/// `run.sh` runs from the bundle's directory, except for a Mac or the dev container, whose
/// steps use the repository's checkout (`just`, `out/mac`): it is then unzipped at the
/// checkout's root and runs from there.
pub fn bundle(
    file: &str,
    toml: &str,
    files: &[(String, Vec<u8>)],
    input: &Json,
) -> Result<Vec<u8>> {
    let mut zip = Vec::new();
    for piece in bundle_pieces(file, toml, files, input)? {
        match piece {
            Piece::Bytes(bytes) => zip.extend(bytes),
            Piece::File(name) => zip.extend(
                &files
                    .iter()
                    .find(|(n, _)| *n == name)
                    .expect("a file given")
                    .1,
            ),
        }
    }
    Ok(zip)
}

/// A piece of a bundle ([`bundle_pieces`]): bytes written here, or a model file's bytes, by
/// its name in `files`, as given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    Bytes(Vec<u8>),
    File(String),
}

/// [`bundle`]'s zip as the pieces it is made of, in order: the headers, the configuration,
/// run.sh, README.md and the directory written here, and each model file by name, its CRC and
/// size in the headers before it. A page joins them (a Blob of its own arrays) without copying
/// the model files again, nor holding the zip, in its 32-bit WebAssembly.
pub fn bundle_pieces(
    file: &str,
    toml: &str,
    files: &[(String, Vec<u8>)],
    input: &Json,
) -> Result<Vec<Piece>> {
    let name = run_name(file);
    ensure!(
        inside(file) && !file.ends_with('/'),
        "a bundle's configuration is a file name, relative and without .., not {file:?}"
    );
    let cfg = Config::from_toml(toml)?;
    let plan = vibe_rations::memory::preview(&cfg, vibe_rations::model::Files::Memory(files))?;
    let file = &normal(Path::new(file)).to_string_lossy().into_owned();
    let base = Path::new(file).parent().unwrap_or(Path::new(""));
    let mut entries = vec![Entry::written(
        format!("{name}/{file}"),
        toml.as_bytes(),
        false,
    )];
    let mut names = Vec::new();
    for wanted in cfg.model.file_paths() {
        let wanted = wanted.to_string_lossy().into_owned();
        if names.contains(&wanted) {
            continue;
        }
        ensure!(
            inside(&wanted),
            "{wanted} lies outside the configuration's directory: a bundle holds model files \
             beside it or below"
        );
        let (given, bytes) = files
            .iter()
            .find(|(n, _)| *n == wanted)
            .with_context(|| format!("{wanted} wasn't given"))?;
        let path = normal(&base.join(&wanted)).to_string_lossy().into_owned();
        entries.push(Entry {
            name: format!("{name}/{path}"),
            bytes,
            file: Some(given),
            executable: false,
        });
        names.push(wanted);
    }

    // The steps, for the target, naming the files as run.sh finds them.
    let target = Target::from_json(&input["target"])?;
    let from_checkout = matches!(target.kind, Place::Mac | Place::Devcontainer);
    let named = if from_checkout {
        format!("{name}/{file}")
    } else {
        file.to_string()
    };
    let mut asked = match input {
        Json::Object(_) => input.clone(),
        Json::Null => json!({}),
        _ => bail!("a bundle's commands are {{mode, target, …}}, not {input}"),
    };
    asked["file"] = json!(named);
    asked["files"] = json!(names);
    asked["plan"] = serde_json::to_value(&plan)?;
    // Its own copy, unzipped at the checkout's root for a Mac or the dev container.
    for key in ["run", "truth", "example"] {
        asked.as_object_mut().expect("an object").remove(key);
    }
    let steps: Vec<Step> = serde_json::from_value(commands(&asked)?)?;
    let script = run_script(&name, file, &steps, from_checkout);
    let estimate = match &input["profile"] {
        Json::Null => None,
        p => {
            let profile = match p {
                Json::String(id) => profile(id)?,
                p => serde_json::from_value(p.clone()).context("a profile is {id, speed, …}")?,
            };
            let mode = Mode::from_json(&input["mode"])?;
            // An inversion without [inversion] has no time; the steps warn of it.
            estimate_time(&plan, mode, &profile, false)
                .ok()
                .map(|t| (t, profile.name))
        }
    };
    let sizes: Vec<(&str, u64)> = names
        .iter()
        .map(|n| {
            let bytes = files
                .iter()
                .find(|(f, _)| f == n)
                .map_or(0, |(_, b)| b.len());
            (n.as_str(), bytes as u64)
        })
        .collect();
    let readme = bundle_readme(&name, file, &plan, &steps, &sizes, estimate, from_checkout);
    entries.push(Entry::written(
        format!("{name}/run.sh"),
        script.as_bytes(),
        true,
    ));
    entries.push(Entry::written(
        format!("{name}/README.md"),
        readme.as_bytes(),
        false,
    ));
    zip(&entries)
}

/// Whether `path` stays where it is put: relative, and without `..`.
fn inside(path: &str) -> bool {
    let p = normal(Path::new(path));
    !p.as_os_str().is_empty()
        && p.components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

/// Text as shell comments, a line each.
fn comment(text: &str) -> String {
    text.lines().map(|l| format!("# {l}\n")).collect()
}

/// The steps as lines of a script: those that belong in one, each after what it does (and its
/// warning), the others as comments.
fn steps_script(steps: &[Step]) -> String {
    let mut s = String::new();
    for step in steps {
        s += "\n";
        s += &comment(&format!("{}: {}", step.group, step.what));
        if let Some(w) = &step.warning {
            s += &comment(&format!("Warning: {w}"));
        }
        if step.script {
            s += &step.command;
            s += "\n";
        } else {
            s += &comment(&format!("By hand, not here: {}", step.command));
        }
    }
    s
}

/// run.sh: the steps that belong in a script, each after what it does, the others as
/// comments, for bash with `set -euo pipefail`.
fn run_script(name: &str, file: &str, steps: &[Step], from_checkout: bool) -> String {
    let mut s = String::from("#!/usr/bin/env bash\n");
    s += &comment(&format!(
        "{name}: {file}, planned and bundled by the vibe-rations web page. The steps that \
         run it, in order; the README says what it writes."
    ));
    s += "set -euo pipefail\n";
    if from_checkout {
        s += &comment(
            "From the repository's checkout, where this bundle is unzipped (its Justfile, \
             out/mac).",
        );
        s += "cd \"$(dirname \"$0\")/..\"\n";
        s += "[ -f Justfile ] || { echo \"unzip this bundle at the root of the repository's \
              checkout\" >&2; exit 1; }\n";
    } else {
        s += "cd \"$(dirname \"$0\")\"\n";
    }
    s += &steps_script(steps);
    s
}

/// The steps [`commands`] gives for `input`, as a script to paste into bash where the
/// configuration is (for a Mac or the dev container, the repository's checkout): those that
/// belong in a script, each after what it does, the others as comments, under `set -euo
/// pipefail`. The page's "Copy all as script"; a bundle's run.sh is the same steps.
pub fn script(input: &Json) -> Result<String> {
    let steps: Vec<Step> = serde_json::from_value(commands(input)?)?;
    let file = input["file"]
        .as_str()
        .filter(|f| !f.is_empty())
        .unwrap_or("run.toml");
    let mut s = String::from("#!/usr/bin/env bash\n");
    s += &comment(&format!(
        "{file}: the steps that run it, from where it is, as the vibe-rations web page planned \
         them."
    ));
    s += "set -euo pipefail\n";
    s += &steps_script(&steps);
    Ok(s)
}

/// README.md: what the bundle holds, how to run it, its plan, what it writes and how long it
/// takes.
fn bundle_readme(
    name: &str,
    file: &str,
    plan: &Preview,
    steps: &[Step],
    sizes: &[(&str, u64)],
    estimate: Option<(TimeEstimate, String)>,
    from_checkout: bool,
) -> String {
    use vibe_rations::memory::human;
    let mut s = format!("# {name}\n\n");
    s += &format!(
        "A vibe-rations run, bundled by the web page: `{file}`, its model files, `run.sh` (the \
         steps that run it) and this README.\n\n## Run it\n\n"
    );
    if from_checkout {
        s += &format!(
            "Unzip it at the root of the repository's checkout, then from there:\n\n    bash \
             {name}/run.sh\n\n"
        );
    } else {
        s += "Wherever it is unzipped, with `vibe-rations` on the PATH here and wherever the \
              steps run it (`cargo install --locked --path .` in the repository's checkout puts \
              it there):\n\n    bash run.sh\n\n";
    }
    s += "It runs, in order:\n\n";
    for step in steps.iter().filter(|s| s.script) {
        s += &format!("1. {} ({}): `{}`\n", step.what, step.group, step.command);
    }
    let by_hand: Vec<&Step> = steps.iter().filter(|s| !s.script).collect();
    if !by_hand.is_empty() {
        s += "\nBy hand, as you need them:\n\n";
        for step in by_hand {
            s += &format!("- {}: `{}`\n", step.what, step.command);
        }
    }
    let warnings: Vec<&String> = steps.iter().filter_map(|s| s.warning.as_ref()).collect();
    if !warnings.is_empty() || !plan.warnings.is_empty() {
        s += "\n## Warnings\n\n";
        for w in warnings.into_iter().chain(&plan.warnings) {
            s += &format!("- {w}\n");
        }
    }
    if let Some((t, machine)) = estimate {
        let runs = |[a, b]: [f64; 2]| {
            let one = |x: f64| format!("{}", (x * 10.0).round() / 10.0);
            if one(a) == one(b) {
                one(a)
            } else {
                format!("{}–{}", one(a), one(b))
            }
        };
        let work = match runs(t.equivalents).as_str() {
            "1" => "a forward run's".to_string(),
            n => format!("{n} forward runs'"),
        };
        s += &format!(
            "\n## How long\n\n**{}** on this kind of machine: {machine}. That is {work} \
             work ({:.2e} cell updates or more) at {:.0}–{:.0} Mcell/s.\n\n",
            t.text, t.cell_updates[0], t.speed[0], t.speed[1]
        );
        for n in &t.notes {
            s += &format!("- {n}\n");
        }
    }
    s += &format!(
        "\n## Its plan\n\n`vibe-rations plan {file}`, allocating nothing:\n\n```\n{}\n```\n",
        plan.summary(None)
    );
    let d = &plan.disk;
    s += "\n## What it writes\n\nA forward run, at most (`run --shots`: each shot as much \
          again):\n\n| Output | Size |\n|---|---|\n";
    s += &format!(
        "| traces: {} .npy, time.npy, receivers.csv | {} |\n",
        plan.components.join(", "),
        human(d.traces)
    );
    s += &format!("| gathers (PNG) | {} |\n", human(d.gathers));
    for f in &d.snapshots {
        let at = f.index.map_or(String::new(), |i| format!(" at node {i}"));
        s += &format!(
            "| {} {} snapshots on {}{at} ({}) | {} |\n",
            f.count,
            f.field,
            f.plane,
            f.format,
            human(f.bytes)
        );
    }
    s += &format!("| run.json | {} |\n", human(d.run_json));
    s += &format!("| **total** | **{}** |\n", human(d.total));
    s += &format!(
        "\n`gradient` and `invert` also write the model's three arrays (vp, vs, rho or their \
         gradients): {} in all.\n",
        human(d.model)
    );
    s += "\n## Files\n\n";
    s += &format!("- `{file}`: the configuration\n");
    for (n, bytes) in sizes {
        s += &format!("- `{n}`: {}\n", human(*bytes));
    }
    s += "- `run.sh`, this `README.md`\n";
    s
}

/// A file in a zip: its name there, its bytes, the name of the model file they are (whose
/// bytes the zip's pieces leave to the caller) or none, and whether it runs.
struct Entry<'a> {
    name: String,
    bytes: &'a [u8],
    file: Option<&'a str>,
    executable: bool,
}

impl<'a> Entry<'a> {
    /// A file written here.
    fn written(name: String, bytes: &'a [u8], executable: bool) -> Self {
        Entry {
            name,
            bytes,
            file: None,
            executable,
        }
    }
}

/// A zip of `entries`, stored without compression, as its pieces ([`Piece`]): local headers,
/// the data (a model file's by name), the central directory and its end. Names are UTF-8;
/// times the format's earliest, 1980-01-01, so the same files make the same bytes.
fn zip(entries: &[Entry]) -> Result<Vec<Piece>> {
    const DATE: u16 = (1 << 5) | 1; // 1980-01-01
    ensure!(entries.len() < 0xffff, "too many files for a zip");
    let mut pieces = Vec::new();
    let mut out = Vec::new();
    // Bytes before `out`, in the pieces so far.
    let mut before = 0u64;
    let mut central = Vec::new();
    let small = |n: u64, what: &str| -> Result<u32> {
        u32::try_from(n)
            .ok()
            .filter(|&n| n < u32::MAX)
            .with_context(|| format!("{what} is too large for a zip (4 GiB at most)"))
    };
    for entry in entries {
        let name = &entry.name;
        let offset = small(before + out.len() as u64, "the bundle")?;
        let size = small(entry.bytes.len() as u64, name)?;
        let crc = crc32(entry.bytes);
        let flags: u16 = if name.is_ascii() { 0 } else { 1 << 11 };
        let name_len = u16::try_from(name.len()).context("a file name is too long for a zip")?;
        // version needed, flags, stored, time, date, crc, sizes, name, no extra
        let common = |v: &mut Vec<u8>| {
            v.extend(20u16.to_le_bytes());
            v.extend(flags.to_le_bytes());
            v.extend(0u16.to_le_bytes());
            v.extend(0u16.to_le_bytes());
            v.extend(DATE.to_le_bytes());
            v.extend(crc.to_le_bytes());
            v.extend(size.to_le_bytes());
            v.extend(size.to_le_bytes());
            v.extend(name_len.to_le_bytes());
            v.extend(0u16.to_le_bytes());
        };
        out.extend(0x04034b50u32.to_le_bytes());
        common(&mut out);
        out.extend(name.as_bytes());
        match entry.file {
            Some(file) => {
                before += out.len() as u64 + entry.bytes.len() as u64;
                pieces.push(Piece::Bytes(std::mem::take(&mut out)));
                pieces.push(Piece::File(file.to_string()));
            }
            None => out.extend_from_slice(entry.bytes),
        }

        central.extend(0x02014b50u32.to_le_bytes());
        // Made by Unix (3), zip 2.0, for the permissions in the external attributes.
        central.extend(((3u16 << 8) | 20).to_le_bytes());
        common(&mut central);
        central.extend(0u16.to_le_bytes()); // comment
        central.extend(0u16.to_le_bytes()); // disk
        central.extend(0u16.to_le_bytes()); // internal attributes
        let mode: u32 = if entry.executable { 0o100755 } else { 0o100644 };
        central.extend((mode << 16).to_le_bytes());
        central.extend(offset.to_le_bytes());
        central.extend(name.as_bytes());
    }
    let start = small(before + out.len() as u64, "the bundle")?;
    let size = small(central.len() as u64, "the bundle's directory")?;
    out.extend(central);
    small(before + out.len() as u64, "the bundle")?;
    let count = entries.len() as u16;
    out.extend(0x06054b50u32.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend(size.to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    pieces.push(Piece::Bytes(out));
    Ok(pieces)
}

/// The CRC-32 a zip checks its files by (IEEE 802.3, reflected, 0xEDB88320), eight bytes a
/// step ("slicing by 8"): a bundle's model files, hundreds of MB, on the page's own thread.
fn crc32(bytes: &[u8]) -> u32 {
    const TABLES: [[u32; 256]; 8] = {
        let mut t = [[0u32; 256]; 8];
        let mut i = 0;
        while i < 256 {
            let mut c = i as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 == 1 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
                k += 1;
            }
            t[0][i] = c;
            i += 1;
        }
        let mut i = 0;
        while i < 256 {
            let mut k = 1;
            while k < 8 {
                let c = t[k - 1][i];
                t[k][i] = t[0][(c & 0xff) as usize] ^ (c >> 8);
                k += 1;
            }
            i += 1;
        }
        t
    };
    let mut c = !0u32;
    let (eights, rest) = bytes.as_chunks::<8>();
    for b in eights {
        let lo = c ^ u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let hi = u32::from_le_bytes([b[4], b[5], b[6], b[7]]);
        c = TABLES[7][(lo & 0xff) as usize]
            ^ TABLES[6][((lo >> 8) & 0xff) as usize]
            ^ TABLES[5][((lo >> 16) & 0xff) as usize]
            ^ TABLES[4][(lo >> 24) as usize]
            ^ TABLES[3][(hi & 0xff) as usize]
            ^ TABLES[2][((hi >> 8) & 0xff) as usize]
            ^ TABLES[1][((hi >> 16) & 0xff) as usize]
            ^ TABLES[0][(hi >> 24) as usize];
    }
    for &b in rest {
        c = TABLES[0][((c ^ b as u32) & 0xff) as usize] ^ (c >> 8);
    }
    !c
}

#[cfg(test)]
mod tests {
    use super::*;
    use vibe_rations::config::MisfitKind;
    use vibe_rations::config::PlaneKind;
    use vibe_rations::receiver::Component;

    const CONFIG: &str = r#"# A test.

[grid]
points = [36, 32, 26]  # nodes
spacing = 10.0

[time]
duration = 0.3

[boundary]
pml_width = 8

[[model.layer]]  # the only layer
top = 0.0
vp = 2400.0
vs = 1300.0
rho = 2100.0

[[source]]
position = [110.0, 155.0, 30.0]
force = [0.0, 0.0, 1e9]
wavelet = { kind = "ricker", frequency = 12.0 }

[receivers]
components = ["vx", "vz"]

[[receivers.line]]
from = [90.0, 120.0, 0.0]
to = [260.0, 120.0, 0.0]
count = 18

[output]
dir = "out/test"
"#;

    fn edited(edits: Json) -> String {
        edit(CONFIG, &edits).unwrap()
    }

    #[test]
    fn reads_settings_with_the_defaults() {
        let s = settings(CONFIG).unwrap();
        assert_eq!(s["grid"]["points"], json!([36, 32, 26]));
        assert_eq!(s["grid"]["spacing"], json!([10.0, 10.0, 10.0]));
        assert_eq!(s["scheme"]["order"], 8);
        assert_eq!(s["scheme"]["coefficients"], "optimised");
        assert_eq!(s["scheme"]["remove_time_dispersion"], true);
        assert_eq!(s["time"]["dt"], Json::Null);
        assert_eq!(s["time"]["default_courant"], 0.85);
        assert_eq!(s["boundary"]["free_surface"], true);
        assert_eq!(s["output"]["record_every"], 1);
        assert_eq!(s["sources"][0]["wavelet"], "ricker");
        assert_eq!(s["sources"][0]["frequency"], 12.0);
        assert_eq!(s["sources"][0]["mechanism"], "force");
        assert_eq!(s["receivers"]["components"], json!(["vx", "vz"]));
        assert_eq!(s["receivers"]["count"], 18);
        assert_eq!(s["model"]["layers"][0]["vs"], 1300.0);
        assert_eq!(s["inversion"], Json::Null);
        assert_eq!(s["inversion_defaults"]["iterations"], 10);
        assert_eq!(s["inversion_defaults"]["parameters"], json!(["vp", "vs"]));
        assert!(settings("[grid]\npoints = 3").is_err());
    }

    #[test]
    fn edits_keep_comments_and_layout() {
        let text = edited(json!([
            { "path": "grid.points", "value": [40, 32, 26] },
            { "path": "time.duration", "value": 0.5 },
        ]));
        assert!(text.contains("points = [40, 32, 26]  # nodes\n"), "{text}");
        assert!(text.contains("duration = 0.5\n"), "{text}");
        assert!(text.starts_with("# A test.\n"));
        assert!(text.contains("[[model.layer]]  # the only layer"));
        // Nothing else moved.
        assert_eq!(text.lines().count(), CONFIG.lines().count());
        let c = Config::from_toml(&text).unwrap();
        assert_eq!(c.grid.points, [40, 32, 26]);
    }

    /// Every configuration under `examples/`, Marmousi2's studies too, by path from there.
    fn all_examples() -> Vec<(String, String)> {
        fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap() {
                let path = e.unwrap().path();
                if path.is_dir() {
                    walk(&path, out);
                } else if path.extension().is_some_and(|x| x == "toml") {
                    out.push(path);
                }
            }
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples");
        let mut paths = Vec::new();
        walk(&root, &mut paths);
        paths.sort();
        paths
            .into_iter()
            .map(|p| {
                let name = p.strip_prefix(&root).unwrap().display().to_string();
                (name, std::fs::read_to_string(&p).unwrap())
            })
            .collect()
    }

    /// The comments of `text`: each line's from its `#` on (no example has one in a string).
    fn comments(text: &str) -> Vec<&str> {
        text.lines()
            .filter_map(|l| l.find('#').map(|i| &l[i..]))
            .collect()
    }

    /// Every value `text` sets, as `edit` takes it: the path and the value as JSON, an inline
    /// table's members one by one, as the form sets them.
    fn values(text: &str) -> Vec<(String, Json)> {
        fn walk(v: &toml::Value, path: &str, out: &mut Vec<(String, Json)>) {
            let join = |k: &dyn std::fmt::Display| {
                if path.is_empty() {
                    k.to_string()
                } else {
                    format!("{path}.{k}")
                }
            };
            match v {
                toml::Value::Table(t) => t.iter().for_each(|(k, v)| walk(v, &join(k), out)),
                toml::Value::Array(a) if !a.is_empty() && a.iter().all(toml::Value::is_table) => a
                    .iter()
                    .enumerate()
                    .for_each(|(i, v)| walk(v, &join(&i), out)),
                v => out.push((path.to_string(), serde_json::to_value(v).unwrap())),
            }
        }
        let mut out = Vec::new();
        walk(&toml::from_str(text).unwrap(), "", &mut out);
        out
    }

    /// Any value of any example set again through `edit`, as the form sets one, leaves the
    /// configuration as it was, and every comment in its place: those above the key, which
    /// went once (`insert` formats the key it replaces), and the one after the value.
    #[test]
    fn a_value_set_again_leaves_the_configuration_and_its_comments() {
        let mut set = 0;
        for (name, text) in all_examples() {
            let before = format!("{:?}", Config::from_toml(&text).unwrap());
            for (path, value) in values(&text) {
                let out = edit(&text, &json!([{ "path": path, "value": value }]))
                    .unwrap_or_else(|e| panic!("{name}: {path}: {e:#}"));
                for comment in comments(&text) {
                    assert!(
                        out.contains(comment),
                        "{name}: {path} lost {comment:?}\n{out}"
                    );
                }
                let after =
                    Config::from_toml(&out).unwrap_or_else(|e| panic!("{name}: {path}: {e:#}"));
                assert_eq!(format!("{after:?}"), before, "{name}: {path}");
                assert_eq!(out.lines().count(), text.lines().count(), "{name}: {path}");
                set += 1;
            }
        }
        assert!(set > 500, "only {set} values");
    }

    /// The configuration's whole numbers are written whole, wherever they are.
    #[test]
    fn whole_numbers_are_written_whole() {
        let text = format!(
            "{CONFIG}\n[attenuation]\nmechanisms = 3\n\n[inversion]\nobserved = \"o\"\n\
             filter_order = 4\nreceiver_runs = 2\nhessian_probes = 2\n\n[[inversion.mute]]\n\
             keep = \"before\"\ndelay = 0.1\ntaper = 0.05\nshot = 0\n"
        );
        let edits = json!([
            { "path": "attenuation.mechanisms", "value": 4 },
            { "path": "inversion.filter_order", "value": 6 },
            { "path": "inversion.receiver_runs", "value": 1 },
            { "path": "inversion.hessian_probes", "value": 3 },
            { "path": "inversion.mute.0.shot", "value": 1 },
        ]);
        let out = edit(&text, &edits).unwrap();
        let c = Config::from_toml(&out).unwrap_or_else(|e| panic!("{e:#}\n{out}"));
        let i = c.inversion.unwrap();
        assert_eq!(c.attenuation.mechanisms, 4);
        assert_eq!(
            (i.filter_order, i.receiver_runs, i.hessian_probes),
            (6, 1, 3)
        );
        assert_eq!(i.mutes[0].shot, Some(1));
    }

    #[test]
    fn adds_missing_tables_and_keys_and_removes_them() {
        let text = edited(json!([
            { "path": "scheme.order", "value": 4 },
            { "path": "scheme.coefficients", "value": "taylor" },
            { "path": "time.courant", "value": 0.5 },
            { "path": "boundary.free_surface", "value": false },
            { "path": "output.record_every", "value": 2 },
        ]));
        let c = Config::from_toml(&text).unwrap();
        assert_eq!(c.scheme.order, 4);
        assert_eq!(c.scheme.coefficients, Coefficients::Taylor);
        assert_eq!(c.time.courant, Some(0.5));
        assert!(!c.boundary.free_surface);
        assert_eq!(c.output.record_every, 2);
        assert!(text.contains("\n[scheme]\norder = 4\n"), "{text}");
        // A Courant fraction, then a time step instead.
        let text = edit(
            &text,
            &json!([{ "path": "time.dt", "value": 1e-3 }, { "path": "time.courant", "value": null }]),
        )
        .unwrap();
        let c = Config::from_toml(&text).unwrap();
        assert_eq!((c.time.dt, c.time.courant), (Some(1e-3), None));
        // Removing what isn't there is nothing.
        assert_eq!(
            edit(CONFIG, &json!([{ "path": "scheme.order", "value": null }])).unwrap(),
            CONFIG
        );
    }

    #[test]
    fn numbers_are_typed_by_their_key() {
        let text = edited(json!([
            { "path": "source.0.wavelet.frequency", "value": 15 },
            { "path": "grid.spacing", "value": 12 },
        ]));
        assert!(text.contains("frequency = 15.0 }"), "{text}");
        assert!(text.contains("spacing = 12.0\n"), "{text}");
        // Sizes as the examples write them, in exponent form when large or small.
        let text = edited(json!([
            { "path": "source.0.force", "value": [0, -1e18, 2.5e9] },
            { "path": "time.dt", "value": 0.001 },
            { "path": "boundary.pml_reflection", "value": 2e-6 },
            { "path": "grid.spacing", "value": 999999.0 },
        ]));
        assert!(text.contains("force = [0.0, -1e18, 2.5e9]\n"), "{text}");
        assert!(text.contains("dt = 0.001\n"), "{text}");
        assert!(text.contains("pml_reflection = 2e-6\n"), "{text}");
        assert!(text.contains("spacing = 999999.0\n"), "{text}");
        let c = Config::from_toml(&text).unwrap();
        assert_eq!(c.sources[0].force, Some([0.0, -1e18, 2.5e9]));
        assert_eq!(c.boundary.pml_reflection, Some(2e-6));
        let e = edit(CONFIG, &json!([{ "path": "scheme.order", "value": 4.5 }]));
        assert!(format!("{:#}", e.unwrap_err()).contains("whole number"));
    }

    /// Each source's mechanism, as the form shows it: which one, and its values, defaults
    /// filled in (a moment tensor's components the configuration leaves out are 0).
    #[test]
    fn reads_each_mechanism() {
        let examples: std::collections::HashMap<_, _> = all_examples().into_iter().collect();
        let source =
            |name: &str, i: usize| settings(&examples[name]).unwrap()["sources"][i].clone();
        let s = source("explosion-2d.toml", 0);
        assert_eq!(
            (&s["mechanism"], &s["mechanisms"]),
            (&json!("explosion"), &json!(1))
        );
        assert_eq!(s["explosion"], 1e10);
        assert!(s["force"].is_null() && s["double_couple"].is_null() && s["moment"].is_null());
        let s = source("sphere-inversion.toml", 1);
        assert_eq!(
            (&s["mechanism"], &s["force"]),
            (&json!("force"), &json!([1e9, 0.0, 0.0]))
        );
        let s = source("layered.toml", 0);
        assert_eq!(s["mechanism"], "double_couple");
        assert_eq!(
            s["double_couple"],
            json!({ "strike": 30.0, "dip": 90.0, "rake": 0.0, "m0": 1e14 })
        );
        let s = source("loh1.toml", 0);
        assert_eq!(s["mechanism"], "moment");
        assert_eq!(
            s["moment"],
            json!({ "xx": 0.0, "yy": 0.0, "zz": 0.0, "xy": 1e18, "xz": 0.0, "yz": 0.0 })
        );
        // None, or two, which a run refuses: the form says so.
        let none = settings(&CONFIG.replace("force = [0.0, 0.0, 1e9]\n", "")).unwrap();
        assert_eq!(none["sources"][0]["mechanism"], "none");
        assert_eq!(none["sources"][0]["mechanisms"], 0);
        let two = CONFIG.replace(
            "force = [0.0, 0.0, 1e9]",
            "force = [0.0, 0.0, 1e9]\nexplosion = 2.0",
        );
        let two = settings(&two).unwrap();
        assert_eq!(two["sources"][0]["mechanism"], "explosion");
        assert_eq!(two["sources"][0]["mechanisms"], 2);
    }

    /// The comments that describe source `index`'s mechanism in `text`: on its line and on
    /// the comment lines just above it.
    fn mechanism_comments(text: &str, index: usize) -> Vec<String> {
        let lines: Vec<&str> = text.lines().collect();
        let start = lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.trim_start().starts_with("[[source]]"))
            .nth(index)
            .unwrap()
            .0;
        let at = (start + 1..lines.len())
            .find(|&i| {
                MECHANISMS
                    .iter()
                    .any(|m| lines[i].starts_with(&format!("{m} =")))
            })
            .unwrap();
        let mut found: Vec<String> = comments(lines[at]).into_iter().map(String::from).collect();
        let mut i = at;
        while i > 0 && lines[i - 1].trim_start().starts_with('#') {
            i -= 1;
            found.push(lines[i].trim_start().to_string());
        }
        found
    }

    /// Every source of every example takes every mechanism through `edit`, as the form's
    /// picker gives it: exactly that one (a run refuses two), where the one before was,
    /// before its wavelet; the rest of its table as it was; every other comment kept, those
    /// on the old mechanism's line and just above it gone with it, since they describe it;
    /// and the same source wherever the new mechanism can say it.
    #[test]
    fn a_source_takes_each_mechanism_in_place_of_its_own() {
        let mut switched = 0;
        for (name, text) in all_examples() {
            let before = Config::from_toml(&text).unwrap();
            for (i, source) in before.sources.iter().enumerate() {
                let own = mechanisms_given(source)[0];
                let gone = mechanism_comments(&text, i);
                for to in MECHANISMS {
                    let edits = json!([{ "path": format!("source.{i}"), "mechanism": to }]);
                    let out = edit(&text, &edits).unwrap_or_else(|e| panic!("{name}: {e:#}"));
                    let c =
                        Config::from_toml(&out).unwrap_or_else(|e| panic!("{name}: {e:#}\n{out}"));
                    let s = &c.sources[i];
                    let what = format!("{name}, source {i}, {own} to {to}");
                    assert_eq!(mechanisms_given(s), [to], "{what}");
                    assert!(s.mechanism().is_ok(), "{what}");
                    assert_eq!(s.position, source.position, "{what}");
                    assert_eq!(format!("{:?}", s.wavelet), format!("{:?}", source.wavelet));
                    // Every other source, and everything else, as it was.
                    let rest = |c: &Config| {
                        let mut c = c.clone();
                        c.sources.remove(i);
                        format!("{c:?}")
                    };
                    assert_eq!(rest(&c), rest(&before), "{what}");
                    if to == own {
                        assert_eq!(out, text, "{what}");
                        continue;
                    }
                    for comment in comments(&text) {
                        if !gone.iter().any(|g| g == comment) {
                            assert!(out.contains(comment), "{what} lost {comment:?}\n{out}");
                        }
                    }
                    // In the old one's place: the source's keys in their order.
                    let table = |t: &str| {
                        let doc: DocumentMut = t.parse().unwrap();
                        let keys: Vec<String> = doc["source"]
                            .as_array_of_tables()
                            .unwrap()
                            .get(i)
                            .unwrap()
                            .iter()
                            .map(|(k, _)| k.to_string())
                            .collect();
                        keys
                    };
                    let expected: Vec<String> = table(&text)
                        .into_iter()
                        .map(|k| if k == own { to.to_string() } else { k })
                        .collect();
                    assert_eq!(table(&out), expected, "{what}");
                    // The same source where both can say it.
                    let same = matches!(
                        (own, to),
                        ("explosion", "moment") | ("double_couple", "moment")
                    );
                    if same {
                        assert_same_tensor(
                            &s.mechanism().unwrap(),
                            &source.mechanism().unwrap(),
                            &what,
                        );
                    }
                    switched += 1;
                }
            }
        }
        assert!(switched > 100, "only {switched} switches");
    }

    /// There and back: the size goes with the source, so an explosion that becomes a force,
    /// a double couple or a moment tensor comes back the same; a moment tensor given as a
    /// double couple (LOH.1's Mxy alone: a vertical strike-slip fault along x) comes back
    /// the same tensor, to round-off; what a mechanism can't say (a force's direction) is
    /// set to the default the form's help gives.
    #[test]
    fn a_mechanism_switched_there_and_back() {
        let examples: std::collections::HashMap<_, _> = all_examples().into_iter().collect();
        let switch = |text: &str, i: usize, to: &str| {
            edit(
                text,
                &json!([{ "path": format!("source.{i}"), "mechanism": to }]),
            )
            .unwrap()
        };
        let explosion = &examples["explosion-2d.toml"];
        let before = Config::from_toml(explosion).unwrap();
        for to in ["force", "double_couple", "moment"] {
            let there = switch(explosion, 0, to);
            let back = switch(&there, 0, "explosion");
            let c = Config::from_toml(&back).unwrap();
            assert_eq!(
                format!("{c:?}"),
                format!("{before:?}"),
                "explosion to {to} and back"
            );
            // Only the mechanism's own line changed, its comment gone with it.
            assert_eq!(
                back,
                explosion.replace(
                    "explosion = 1e10  # peak moment rate per metre of line, N·m/s/m (the Ricker peaks at 1)",
                    "explosion = 1e10"
                ),
                "explosion to {to} and back"
            );
        }
        // An explosion is the moment tensor with it on the diagonal, and that tensor is it.
        let moment = Config::from_toml(&switch(explosion, 0, "moment")).unwrap();
        assert_eq!(
            moment.sources[0]
                .moment
                .as_ref()
                .map(|m| [m.xx, m.yy, m.zz, m.xy, m.xz, m.yz]),
            Some([1e10, 1e10, 1e10, 0.0, 0.0, 0.0])
        );
        // A force down comes back; one along x comes back down, its size kept.
        let forces = &examples["sphere-inversion.toml"];
        for (i, back) in [(0, [0.0, 0.0, 1e9]), (1, [0.0, 0.0, 1e9])] {
            let there = switch(forces, i, "explosion");
            assert_eq!(
                Config::from_toml(&there).unwrap().sources[i].explosion,
                Some(1e9)
            );
            let c = Config::from_toml(&switch(&there, i, "force")).unwrap();
            assert_eq!(c.sources[i].force, Some(back));
        }
        // LOH.1's moment tensor as a double couple, and back.
        let loh1 = &examples["loh1.toml"];
        let dc = Config::from_toml(&switch(loh1, 0, "double_couple")).unwrap();
        let d = dc.sources[0].double_couple.as_ref().unwrap();
        assert_eq!([d.strike, d.dip, d.rake, d.m0], [0.0, 90.0, 0.0, 1e18]);
        let back =
            Config::from_toml(&switch(&switch(loh1, 0, "double_couple"), 0, "moment")).unwrap();
        let (Ok(Mechanism::Moment(m)), Ok(Mechanism::Moment(was))) = (
            back.sources[0].mechanism(),
            Config::from_toml(loh1).unwrap().sources[0].mechanism(),
        ) else {
            panic!("not moment tensors")
        };
        // Exactly: the fault's round-off is rounded away.
        assert_eq!(m, was);
        // The strike-slip earthquake's double couple is its moment tensor, to seven figures.
        let layered = &examples["layered.toml"];
        let text = switch(layered, 0, "moment");
        assert!(
            text.contains(
                "moment = { xx = -8.660254e13, yy = 8.660254e13, zz = 0.0, xy = 5e13, \
                 xz = 0.0, yz = 0.0 }"
            ),
            "{text}"
        );
        let tensor = Config::from_toml(&text).unwrap();
        assert_same_tensor(
            &tensor.sources[0].mechanism().unwrap(),
            &Config::from_toml(layered).unwrap().sources[0]
                .mechanism()
                .unwrap(),
            "layered.toml",
        );
    }

    /// Two moment tensors the same to the largest component's seven figures, the grain a
    /// fault's tensor is rounded to.
    fn assert_same_tensor(a: &Mechanism, b: &Mechanism, what: &str) {
        let (Mechanism::Moment(a), Mechanism::Moment(b)) = (a, b) else {
            panic!("{what}: not moment tensors: {a:?}, {b:?}")
        };
        let largest = b.iter().fold(0.0_f64, |m, v| m.max(v.abs()));
        for (x, y) in a.iter().zip(b) {
            assert!((x - y).abs() <= 1e-6 * largest, "{what}: {a:?} for {b:?}");
        }
    }

    /// A source with no mechanism, or two, which a run refuses, takes the one chosen alone:
    /// its own value where it gives it, before its wavelet where it gave none.
    #[test]
    fn a_source_without_one_mechanism_takes_the_one_chosen() {
        let none = CONFIG.replace("force = [0.0, 0.0, 1e9]\n", "");
        let out = edit(
            &none,
            &json!([{ "path": "source.0", "mechanism": "explosion" }]),
        )
        .unwrap();
        assert!(
            out.contains("position = [110.0, 155.0, 30.0]\nexplosion = 1.0\nwavelet ="),
            "{out}"
        );
        let two = CONFIG.replace(
            "force = [0.0, 0.0, 1e9]",
            "force = [0.0, 0.0, 1e9]\nexplosion = 2.0",
        );
        let out = edit(
            &two,
            &json!([{ "path": "source.0", "mechanism": "explosion" }]),
        )
        .unwrap();
        let c = Config::from_toml(&out).unwrap();
        assert_eq!(
            (c.sources[0].explosion, c.sources[0].force),
            (Some(2.0), None)
        );
        assert!(
            out.contains("position = [110.0, 155.0, 30.0]\nexplosion = 2.0\nwavelet ="),
            "{out}"
        );
        let out = edit(&two, &json!([{ "path": "source.0", "mechanism": "force" }])).unwrap();
        let c = Config::from_toml(&out).unwrap();
        assert_eq!(
            (c.sources[0].explosion, c.sources[0].force),
            (None, Some([0.0, 0.0, 1e9]))
        );
        // Refused: a mechanism with no name the configuration knows, or not a source's.
        for (path, to) in [
            ("source.0", "implosion"),
            ("source.3", "force"),
            ("model.layer.0", "force"),
        ] {
            let e = edit(CONFIG, &json!([{ "path": path, "mechanism": to }]));
            assert!(e.is_err(), "{path}, {to}");
        }
    }

    /// Each mechanism's values set through `edit` as the form sets them read back as set, in
    /// every example with that mechanism, comments kept.
    #[test]
    fn edits_each_mechanisms_values() {
        for (name, text) in all_examples() {
            let c = Config::from_toml(&text).unwrap();
            for (i, s) in c.sources.iter().enumerate() {
                let edits = match mechanisms_given(s)[0] {
                    "explosion" => {
                        json!([{ "path": format!("source.{i}.explosion"), "value": 3e11 }])
                    }
                    "force" => {
                        json!([{ "path": format!("source.{i}.force"), "value": [1e8, -2e8, 3e8] }])
                    }
                    "double_couple" => json!([
                        { "path": format!("source.{i}.double_couple.strike"), "value": 45 },
                        { "path": format!("source.{i}.double_couple.dip"), "value": 60.0 },
                        { "path": format!("source.{i}.double_couple.rake"), "value": -90.0 },
                        { "path": format!("source.{i}.double_couple.m0"), "value": 2e15 },
                    ]),
                    _ => json!([
                        { "path": format!("source.{i}.moment.xz"), "value": 5e17 },
                        { "path": format!("source.{i}.moment.xy"), "value": 2e18 },
                    ]),
                };
                let out = edit(&text, &edits).unwrap_or_else(|e| panic!("{name}: {e:#}"));
                for comment in comments(&text) {
                    assert!(out.contains(comment), "{name}: lost {comment:?}");
                }
                let read = &settings(&out).unwrap()["sources"][i];
                match mechanisms_given(s)[0] {
                    "explosion" => assert_eq!(read["explosion"], 3e11),
                    "force" => assert_eq!(read["force"], json!([1e8, -2e8, 3e8])),
                    "double_couple" => assert_eq!(
                        read["double_couple"],
                        json!({ "strike": 45.0, "dip": 60.0, "rake": -90.0, "m0": 2e15 })
                    ),
                    _ => {
                        assert_eq!(
                            (&read["moment"]["xz"], &read["moment"]["xy"]),
                            (&json!(5e17), &json!(2e18))
                        );
                        assert_eq!(read["moment"]["yz"], s.moment.as_ref().unwrap().yz);
                    }
                }
                assert_eq!(read["position"], json!(s.position), "{name}");
            }
        }
    }

    /// The receivers' lines and points as the form reads and edits them, in every example
    /// with receivers: a line's ends and count set, a point and a line added after those there
    /// (before whatever table followed them), and the first removed; read back each gives
    /// what was set, every comment stays (but a removed entry's own) and `Config` parses.
    #[test]
    fn edits_the_receivers_lines_and_points() {
        let mut edited = 0;
        for (name, text) in all_examples() {
            let c = Config::from_toml(&text).unwrap();
            let r = &c.receivers;
            let (n, m) = (r.lines.len(), r.points.len());
            if n + m == 0 {
                continue;
            }
            let s = settings(&text).unwrap();
            assert_eq!(s["receivers"]["lines"], json!(r.lines), "{name}");
            assert_eq!(s["receivers"]["points"], json!(r.points), "{name}");
            let edited_text = |edits: Json| {
                let out = edit(&text, &edits).unwrap_or_else(|e| panic!("{name}: {e:#}"));
                let c = Config::from_toml(&out).unwrap_or_else(|e| panic!("{name}: {e:#}\n{out}"));
                (out, c)
            };
            let kept = |out: &str, what: &str| {
                for comment in comments(&text) {
                    assert!(
                        out.contains(comment),
                        "{name}: {what} lost {comment:?}\n{out}"
                    );
                }
            };
            if n > 0 {
                let (out, c) = edited_text(json!([
                    { "path": "receivers.line.0.from", "value": [10.0, 0.0, 5.0] },
                    { "path": "receivers.line.0.to", "value": [20.5, 0.0, 5.0] },
                    { "path": "receivers.line.0.count", "value": 3 },
                ]));
                kept(&out, "a line's ends and count");
                let line = &c.receivers.lines[0];
                assert_eq!(
                    (line.from, line.to, line.count),
                    ([10.0, 0.0, 5.0], [20.5, 0.0, 5.0], 3)
                );
                assert_eq!(
                    settings(&out).unwrap()["receivers"]["lines"][0],
                    json!({ "from": [10.0, 0.0, 5.0], "to": [20.5, 0.0, 5.0], "count": 3 }),
                    "{name}"
                );
            }
            let (out, c) = edited_text(json!([
                { "path": format!("receivers.point.{m}"), "value": { "position": [1.0, 0.0, 2.5] } },
                {
                    "path": format!("receivers.line.{n}"),
                    "value": { "count": 4, "to": [3.0, 0.0, 2.0], "from": [1.0, 0.0, 2.0] },
                },
            ]));
            kept(&out, "a point and a line added");
            assert_eq!(
                (c.receivers.lines.len(), c.receivers.points.len()),
                (n + 1, m + 1),
                "{name}"
            );
            assert_eq!(c.receivers.points[m].position, [1.0, 0.0, 2.5], "{name}");
            assert!(
                out.contains(
                    "[[receivers.line]]\nfrom = [1.0, 0.0, 2.0]\nto = [3.0, 0.0, 2.0]\ncount = 4\n"
                ),
                "{name}: the line isn't written from, to, count\n{out}"
            );
            assert_eq!(
                settings(&out).unwrap()["receivers"]["count"],
                json!(r.positions().unwrap().len() + 5),
                "{name}"
            );
            // Before the table that came after the receivers, if any: the receivers' tables
            // together, as they were.
            let after = |t: &str| {
                let last = t.rfind("[[receivers.").unwrap();
                t[last..]
                    .lines()
                    .skip(1)
                    .find(|l| l.starts_with('[') && !l.starts_with("[[receivers."))
                    .map(str::to_string)
            };
            if let Some(header) = after(&text) {
                assert_eq!(after(&out), Some(header.clone()), "{name}");
                assert!(
                    out.find("[[receivers.point]]").unwrap() < out.find(&header).unwrap(),
                    "{name}"
                );
            }
            // The first removed, if another stays.
            if n + m > 1 {
                let path = if n > 0 {
                    "receivers.line.0"
                } else {
                    "receivers.point.0"
                };
                let (_, c) = edited_text(json!([{ "path": path, "value": null }]));
                assert_eq!(
                    c.receivers.lines.len() + c.receivers.points.len(),
                    n + m - 1,
                    "{name}"
                );
            }
            edited += 1;
        }
        assert!(edited > 20, "only {edited} examples with receivers");
    }

    /// A section an edit adds goes where the examples have theirs ([`SECTION_ORDER`]), after
    /// the sections before it, not at the end: a first `[[snapshot]]` before `[output]` and
    /// `[inversion]`, `[attenuation]` after `[boundary]` and `[scheme]`, `[scheme]` after
    /// `[time]`; and one the document has goes where it is.
    #[test]
    fn a_new_section_goes_where_the_examples_have_it() {
        let examples: std::collections::HashMap<_, _> = all_examples().into_iter().collect();
        let headers = |text: &str| -> Vec<String> {
            text.lines()
                .filter(|l| l.starts_with('['))
                .map(|l| l[..l.find('#').unwrap_or(l.len())].trim().to_string())
                .collect()
        };
        let snapshot = json!({ "field": "vz", "plane": "xz", "at": 500.0, "interval": 0.5 });
        let central = edit(
            &examples["marmousi2/central.toml"],
            &json!([
                { "path": "snapshot.0", "value": snapshot },
                { "path": "attenuation.mechanisms", "value": 3 },
            ]),
        )
        .unwrap();
        assert_eq!(
            headers(&central),
            [
                "[grid]",
                "[time]",
                "[boundary]",
                "[scheme]",
                "[attenuation]",
                "[model.files]",
                "[[source]]",
                "[[source]]",
                "[[source]]",
                "[[source]]",
                "[[source]]",
                "[receivers]",
                "[[receivers.line]]",
                "[[snapshot]]",
                "[output]",
                "[inversion]",
            ],
            "{central}"
        );
        Config::from_toml(&central).unwrap();
        // A document without [scheme] gets it after [time], before [boundary].
        let loh1 = edit(
            &examples["loh1.toml"],
            &json!([{ "path": "scheme.order", "value": 4 }]),
        )
        .unwrap();
        assert_eq!(
            headers(&loh1)[..4],
            ["[grid]", "[time]", "[scheme]", "[boundary]"],
            "{loh1}"
        );
        // An array the document has takes a new entry after its own.
        let layered = edit(
            &examples["layered.toml"],
            &json!([{ "path": "snapshot.2", "value": snapshot }]),
        )
        .unwrap();
        assert_eq!(
            headers(&layered)[headers(&layered).len() - 4..],
            ["[[snapshot]]", "[[snapshot]]", "[[snapshot]]", "[output]"],
            "{layered}"
        );
    }

    /// The results' directory, the free surface's slope and the side layers' sponge, and
    /// where there are layers their interfaces, set as the form sets them in every example,
    /// then removed for their defaults: read back each gives what was set, the comments stay
    /// (but a removed key's own) and `Config` parses; a `[model]` written for the interfaces
    /// comes before the layers.
    #[test]
    fn edits_the_output_the_free_surface_and_the_interfaces() {
        for (name, text) in all_examples() {
            let layered = !Config::from_toml(&text).unwrap().model.layers.is_empty();
            let mut edits = vec![
                json!({ "path": "output.dir", "value": "out/elsewhere" }),
                json!({ "path": "boundary.surface_slope", "value": true }),
                json!({ "path": "boundary.pml_sponge", "value": 0.0 }),
            ];
            if layered {
                edits.push(json!({ "path": "model.interfaces", "value": "nodes" }));
            }
            let out = edit(&text, &Json::Array(edits.clone()))
                .unwrap_or_else(|e| panic!("{name}: {e:#}"));
            for comment in comments(&text) {
                assert!(out.contains(comment), "{name}: lost {comment:?}\n{out}");
            }
            let s = settings(&out).unwrap_or_else(|e| panic!("{name}: {e:#}\n{out}"));
            assert_eq!(s["output"]["dir"], "out/elsewhere", "{name}");
            assert_eq!(s["boundary"]["surface_slope"], true, "{name}");
            assert_eq!(s["boundary"]["pml_sponge"], 0.0, "{name}");
            if layered {
                assert_eq!(s["model"]["interfaces"], "nodes", "{name}");
                let model = out.find("\n[model]\n").expect("a [model] table");
                assert!(
                    model < out.find("[[model.layer]]").unwrap(),
                    "{name}\n{out}"
                );
            }
            let defaults: Vec<Json> = edits
                .iter()
                .map(|e| json!({ "path": e["path"], "value": null }))
                .collect();
            let back = edit(&out, &Json::Array(defaults)).unwrap();
            let s = settings(&back).unwrap_or_else(|e| panic!("{name}: {e:#}\n{back}"));
            assert_eq!(
                [
                    &s["output"]["dir"],
                    &s["boundary"]["surface_slope"],
                    &s["boundary"]["pml_sponge"],
                    &s["model"]["interfaces"]
                ],
                [
                    &json!("out"),
                    &json!(false),
                    &json!(0.2),
                    &json!("band-limited")
                ],
                "{name}"
            );
        }
    }

    /// The keys a quality factor's or `[attenuation]`'s edit sets, whose lines' comments go
    /// when they are removed.
    const LOSS_KEYS: [&str; 5] = ["qp", "qs", "mechanisms", "band", "reference_frequency"];

    /// The layers' and spheres' quality factors and `[attenuation]`, set as the form sets them
    /// in every example with layers or spheres, then removed: read back each gives what was
    /// set, the comments stay (but those on a removed key's line), `Config` parses, the model
    /// attenuates and then doesn't, and a new `[attenuation]` goes before the model, as the
    /// examples have it.
    #[test]
    fn edits_the_quality_factors_and_the_attenuation() {
        let headers = |text: &str| -> Vec<String> {
            text.lines()
                .filter(|l| l.starts_with('['))
                .map(|l| l[..l.find('#').unwrap_or(l.len())].trim().to_string())
                .collect()
        };
        let mut edited = 0;
        for (name, text) in all_examples() {
            let c = Config::from_toml(&text).unwrap();
            let counts = [
                ("layer", c.model.layers.len()),
                ("sphere", c.model.spheres.len()),
            ];
            if counts.iter().all(|(_, n)| *n == 0) {
                continue;
            }
            let mut edits = vec![];
            for (what, n) in counts {
                for i in 0..n {
                    edits.push(json!({ "path": format!("model.{what}.{i}.qs"), "value": 40.0 }));
                    edits.push(json!({ "path": format!("model.{what}.{i}.qp"), "value": 90.0 }));
                }
            }
            edits.extend([
                json!({ "path": "attenuation.mechanisms", "value": 4 }),
                json!({ "path": "attenuation.band", "value": [0.2, 20.0] }),
                json!({ "path": "attenuation.reference_frequency", "value": 2.5 }),
            ]);
            let out = edit(&text, &Json::Array(edits.clone()))
                .unwrap_or_else(|e| panic!("{name}: {e:#}"));
            for comment in comments(&text) {
                assert!(out.contains(comment), "{name}: lost {comment:?}\n{out}");
            }
            let s = settings(&out).unwrap_or_else(|e| panic!("{name}: {e:#}\n{out}"));
            assert_eq!(s["model"]["attenuates"], true, "{name}");
            for what in ["layers", "spheres"] {
                for m in s["model"][what].as_array().unwrap() {
                    assert_eq!([&m["qp"], &m["qs"]], [&json!(90.0), &json!(40.0)], "{name}");
                }
            }
            let a = &s["attenuation"];
            assert_eq!(
                [&a["mechanisms"], &a["band"], &a["reference_frequency"]],
                [&json!(4), &json!([0.2, 20.0]), &json!(2.5)],
                "{name}"
            );
            // After the grid, the time, the scheme and the boundary, before the rest.
            let h = headers(&out);
            let at = h.iter().position(|h| h == "[attenuation]").unwrap();
            assert!(
                h[..at]
                    .iter()
                    .all(|h| ["[grid]", "[time]", "[scheme]", "[boundary]"].contains(&h.as_str())),
                "{name}: {h:?}"
            );
            assert!(h[at + 1].starts_with("[model") || h[at + 1].starts_with("[[model"));
            let defaults: Vec<Json> = edits
                .iter()
                .map(|e| json!({ "path": e["path"], "value": null }))
                .collect();
            let back = edit(&out, &Json::Array(defaults)).unwrap();
            let s = settings(&back).unwrap_or_else(|e| panic!("{name}: {e:#}\n{back}"));
            assert_eq!(s["model"]["attenuates"], false, "{name}");
            for what in ["layers", "spheres"] {
                for m in s["model"][what].as_array().unwrap() {
                    assert_eq!([&m["qp"], &m["qs"]], [&Json::Null, &Json::Null], "{name}");
                }
            }
            let a = &s["attenuation"];
            assert_eq!(
                [&a["mechanisms"], &a["band"], &a["reference_frequency"]],
                [&json!(3), &Json::Null, &Json::Null],
                "{name}"
            );
            for line in text.lines() {
                let removed = LOSS_KEYS.iter().any(|k| {
                    line.trim_start()
                        .strip_prefix(k)
                        .is_some_and(|rest| rest.trim_start().starts_with('='))
                });
                if let Some(i) = line.find('#').filter(|_| !removed) {
                    assert!(
                        back.contains(&line[i..]),
                        "{name}: lost {:?}\n{back}",
                        &line[i..]
                    );
                }
            }
            edited += 1;
        }
        assert!(edited >= 7, "only {edited} examples with layers or spheres");
    }

    /// What the form shows for a band and a reference frequency left out is what a run takes
    /// (the plan's, which `simulation::mechanisms` makes), in every example with layers, given
    /// a qs; and nothing without a source.
    #[test]
    fn the_attenuations_defaults_are_a_runs() {
        let mut compared = 0;
        for (name, text) in all_examples() {
            let c = Config::from_toml(&text).unwrap();
            if c.model.layers.is_empty() {
                continue;
            }
            // A qs alone, so that P waves lose what their shear part does (LOH.3's own qp would
            // be more than that allows).
            let mut edits: Vec<Json> = (0..c.model.layers.len())
                .flat_map(|i| {
                    [
                        json!({ "path": format!("model.layer.{i}.qs"), "value": 40.0 }),
                        json!({ "path": format!("model.layer.{i}.qp"), "value": null }),
                    ]
                })
                .collect();
            edits.push(json!({ "path": "attenuation.band", "value": null }));
            edits.push(json!({ "path": "attenuation.reference_frequency", "value": null }));
            let lossy = edit(&text, &Json::Array(edits)).unwrap();
            let s = settings(&lossy).unwrap();
            let plan = planned(&lossy);
            let a = plan
                .attenuation
                .unwrap_or_else(|| panic!("{name}: no attenuation planned"));
            assert_eq!(s["attenuation"]["default_band"], json!(a.band), "{name}");
            assert_eq!(
                s["attenuation"]["default_reference"],
                json!(a.reference_frequency),
                "{name}"
            );
            compared += 1;
        }
        assert!(compared >= 6, "only {compared} examples with layers");
        let s = settings(&edited(json!([{ "path": "source.0", "value": null }]))).unwrap();
        assert_eq!(s["attenuation"]["default_band"], Json::Null);
        assert_eq!(s["attenuation"]["default_reference"], Json::Null);
    }

    /// LOH.3's quality factors and `[attenuation]` read as the form shows them, with what is
    /// left out; inf, which JSON can't say, reads as null, as nothing left out loses nothing
    /// either; and a new layer's quality factors follow its density, as the examples have them.
    #[test]
    fn reads_and_writes_the_quality_factors() {
        let examples: std::collections::HashMap<_, _> = all_examples().into_iter().collect();
        let s = settings(&examples["loh3.toml"]).unwrap();
        assert_eq!(s["model"]["attenuates"], true);
        assert_eq!(
            [
                &s["model"]["layers"][1]["qp"],
                &s["model"]["layers"][1]["qs"]
            ],
            [&json!(155.9), &json!(69.3)]
        );
        assert_eq!(s["attenuation"]["mechanisms"], 3);
        assert_eq!(s["attenuation"]["band"], json!([0.15, 15.0]));
        assert_eq!(s["attenuation"]["reference_frequency"], 2.5);
        // LOH.3's Gaussian of 3.751318 Hz: Q held up to 2.5 times it, its speeds at it.
        assert_eq!(s["attenuation"]["default_reference"], 3.751318);
        assert_eq!(s["attenuation"]["default_band"][1], 2.5 * 3.751318);
        let s = settings(CONFIG).unwrap();
        assert_eq!(s["model"]["attenuates"], false);
        assert_eq!(s["model"]["layers"][0]["qp"], Json::Null);
        assert_eq!(s["attenuation"]["default_band"], json!([0.3, 30.0]));
        assert_eq!(s["attenuation"]["default_reference"], 12.0);
        let s = settings(&CONFIG.replace("rho = 2100.0", "rho = 2100.0\nqs = inf")).unwrap();
        assert_eq!(s["model"]["layers"][0]["qs"], Json::Null);
        assert_eq!(s["model"]["attenuates"], true);
        let layer = json!({ "top": 100.0, "vp": 3000.0, "vs": 1700.0, "rho": 2300.0, "qp": 80.0, "qs": 40.0 });
        let text = edited(json!([{ "path": "model.layer.1", "value": layer }]));
        assert!(
            text.contains(
                "[[model.layer]]\ntop = 100.0\nvp = 3000.0\nvs = 1700.0\nrho = 2300.0\nqp = 80.0\nqs = 40.0\n"
            ),
            "{text}"
        );
        let c = Config::from_toml(&text).unwrap();
        assert_eq!(
            (c.model.layers[1].qp, c.model.layers[1].qs),
            (Some(80.0), Some(40.0))
        );
    }

    /// The snapshots as the form edits them, in every example: one added after those there,
    /// or before `[output]` and `[inversion]` where there were none, as the examples have
    /// them; the first's values set, its clip emptied; and the first removed. Read back each
    /// gives what was set, the comments stay (but a removed snapshot's own) and `Config`
    /// parses.
    #[test]
    fn edits_the_snapshots() {
        let mut edited = 0;
        for (name, text) in all_examples() {
            let n = Config::from_toml(&text).unwrap().snapshots.len();
            let run = |text: &str, edits: Json| {
                let out = edit(text, &edits).unwrap_or_else(|e| panic!("{name}: {e:#}"));
                let c = Config::from_toml(&out).unwrap_or_else(|e| panic!("{name}: {e:#}\n{out}"));
                for comment in comments(text) {
                    let removed = edits[0]["value"].is_null();
                    assert!(
                        removed || out.contains(comment),
                        "{name}: lost {comment:?}\n{out}"
                    );
                }
                (out, c)
            };
            // Added, the formats and clip left to their defaults.
            let new = json!({ "plane": "xz", "interval": 0.05, "field": "vz", "at": 0.0 });
            let (added, c) = run(
                &text,
                json!([{ "path": format!("snapshot.{n}"), "value": new }]),
            );
            assert_eq!(c.snapshots.len(), n + 1, "{name}");
            let s = &c.snapshots[n];
            assert_eq!(
                (s.field, s.plane, s.at, s.interval, &s.formats, s.clip),
                (
                    Component::Vz,
                    PlaneKind::Xz,
                    0.0,
                    0.05,
                    &vec![Format::Png],
                    None
                ),
                "{name}"
            );
            let at = added.rfind("[[snapshot]]").unwrap();
            assert!(
                added[at..].starts_with(
                    "[[snapshot]]\nfield = \"vz\"\nplane = \"xz\"\nat = 0.0\ninterval = 0.05\n"
                ),
                "{name}: the snapshot isn't written field, plane, at, interval\n{added}"
            );
            for before in [
                "[[source]]",
                "[receivers]",
                "[[receivers.",
                "[model",
                "[[model.",
            ] {
                assert!(
                    added.rfind(before).is_none_or(|b| b < at),
                    "{name}: after {before}\n{added}"
                );
            }
            for after in ["\n[output]", "\n[inversion]"] {
                assert!(
                    added.find(after).is_none_or(|a| at < a),
                    "{name}: before {after}\n{added}"
                );
            }
            // The first's values.
            let (out, c) = run(
                &added,
                json!([
                    { "path": "snapshot.0.field", "value": "p" },
                    { "path": "snapshot.0.plane", "value": "yz" },
                    { "path": "snapshot.0.at", "value": 10.0 },
                    { "path": "snapshot.0.interval", "value": 0.02 },
                    { "path": "snapshot.0.formats", "value": ["png", "npy"] },
                    { "path": "snapshot.0.clip", "value": 1e-3 },
                ]),
            );
            let s = &c.snapshots[0];
            assert_eq!(
                (s.field, s.plane, s.at, s.interval, &s.formats, s.clip),
                (
                    Component::P,
                    PlaneKind::Yz,
                    10.0,
                    0.02,
                    &vec![Format::Png, Format::Npy],
                    Some(1e-3)
                ),
                "{name}"
            );
            let read = &settings(&out).unwrap()["snapshots"][0];
            assert_eq!(
                [
                    &read["field"],
                    &read["plane"],
                    &read["at"],
                    &read["interval"],
                    &read["formats"],
                    &read["clip"]
                ],
                [
                    &json!("p"),
                    &json!("yz"),
                    &json!(10.0),
                    &json!(0.02),
                    &json!(["png", "npy"]),
                    &json!(1e-3)
                ],
                "{name}"
            );
            let (_, c) = run(&out, json!([{ "path": "snapshot.0.clip", "value": null }]));
            assert_eq!(c.snapshots[0].clip, None, "{name}");
            // The first removed.
            let (_, c) = run(&added, json!([{ "path": "snapshot.0", "value": null }]));
            assert_eq!(c.snapshots.len(), n, "{name}");
            edited += 1;
        }
        assert!(edited > 20, "only {edited} examples");
    }

    #[test]
    fn edits_inline_tables_and_arrays_of_tables() {
        let text = edited(json!([
            { "path": "source.0.wavelet.kind", "value": "gaussian" },
            { "path": "source.0.position", "value": [100.0, 150.0, 40.0] },
            { "path": "model.layer.0.vs", "value": 1200.0 },
            { "path": "model.layer.1", "value": { "top": 100.0, "vp": 3000.0, "vs": 1700.0, "rho": 2300.0 } },
            { "path": "model.sphere.0", "value": { "center": [180.0, 160.0, 130.0], "radius": 30.0, "vp": 2600.0, "vs": 1400.0, "rho": 2100.0 } },
            { "path": "source", "copy": 0 },
            { "path": "source.1.wavelet.frequency", "value": 10.0 },
        ]));
        let c = Config::from_toml(&text).unwrap();
        assert!(
            matches!(c.sources[0].wavelet, WaveletConfig::Gaussian { frequency, .. } if frequency == 12.0)
        );
        assert_eq!(c.sources[0].position, [100.0, 150.0, 40.0]);
        assert_eq!(c.model.layers.len(), 2);
        assert_eq!(c.model.layers[0].vs, 1200.0);
        assert_eq!(c.model.layers[1].top, 100.0);
        assert_eq!(c.model.spheres[0].radius, 30.0);
        assert_eq!(c.sources.len(), 2);
        assert!(
            text.contains("wavelet = { kind = \"gaussian\", frequency = 10.0 }"),
            "{text}"
        );
        assert!(
            text.contains("[[model.layer]]\ntop = 100.0\nvp = 3000.0\nvs = 1700.0\nrho = 2300.0\n"),
            "{text}"
        );
        assert_eq!(c.sources[1].force, Some([0.0, 0.0, 1e9]));
        // New layers follow the old ones, not the end of the file.
        let layers: Vec<usize> = text.match_indices("[[model.").map(|(i, _)| i).collect();
        assert!(
            layers.iter().all(|&i| i < text.find("[[source]]").unwrap()),
            "{text}"
        );
        // Removing the last of an array removes the array.
        let text = edit(&text, &json!([{ "path": "model.sphere.0", "value": null }])).unwrap();
        assert!(!text.contains("sphere"), "{text}");
        let e = edit(
            &text,
            &json!([{ "path": "model.layer.5", "value": { "top": 1.0 } }]),
        );
        assert!(e.is_err());
    }

    #[test]
    fn adds_an_inversion_section() {
        let text = edited(json!([
            { "path": "inversion.observed", "value": "observed" },
            { "path": "inversion.parameters", "value": ["vs"] },
            { "path": "inversion.iterations", "value": 3 },
            { "path": "inversion.vs_range", "value": [600.0, 2000.0] },
        ]));
        let c = Config::from_toml(&text).unwrap();
        let i = c.inversion.unwrap();
        assert_eq!(i.iterations, Some(3));
        assert_eq!(i.vs_range, Some([600.0, 2000.0]));
        assert!(
            text.contains("\n[inversion]\nobserved = \"observed\"\n"),
            "{text}"
        );
        let s = settings(&text).unwrap();
        assert_eq!(s["inversion"]["parameters"], json!(["vs"]));
    }

    /// The FWI tab's depth the model is held fixed below, its rebuilt or replayed wavefields,
    /// its receivers' runs and its step factors, set in every example (an [inversion] written
    /// first where there is none, as the form writes one), read back as set, every comment
    /// kept, and the factors' table among [inversion]'s; then each back as it was (the
    /// factors' table gone, as the form takes it away when every factor is 1), which gives
    /// the text back character for character.
    #[test]
    fn edits_the_inversions_depths_wavefields_receivers_and_factors() {
        let headers = |text: &str| -> Vec<String> {
            text.lines()
                .filter(|l| l.starts_with('['))
                .map(|l| l[..l.find('#').unwrap_or(l.len())].trim().to_string())
                .collect()
        };
        let (mut edited, mut had) = (0, 0);
        for (name, text) in all_examples() {
            let c = Config::from_toml(&text).unwrap();
            had += usize::from(c.inversion.is_some());
            let base = if c.inversion.is_some() {
                text.clone()
            } else {
                edit(
                    &text,
                    &json!([{ "path": "inversion.observed", "value": "observed" }]),
                )
                .unwrap()
            };
            let before = Config::from_toml(&base).unwrap().inversion.unwrap();
            let below = before.fixed_above.map_or(200.0, |a| a + 200.0);
            let out = edit(
                &base,
                &json!([
                    { "path": "inversion.fixed_below", "value": below },
                    { "path": "inversion.reconstruct", "value": true },
                    { "path": "inversion.receiver_runs", "value": 4 },
                    { "path": "inversion.scale.vs", "value": 0.5 },
                    { "path": "inversion.scale.rho", "value": 0.3 },
                ]),
            )
            .unwrap_or_else(|e| panic!("{name}: {e:#}"));
            for comment in comments(&base) {
                assert!(out.contains(comment), "{name}: lost {comment:?}\n{out}");
            }
            assert!(out.contains("receiver_runs = 4\n"), "{name}\n{out}");
            let i = Config::from_toml(&out)
                .unwrap_or_else(|e| panic!("{name}: {e:#}\n{out}"))
                .inversion
                .unwrap();
            assert_eq!(i.fixed_below, Some(below), "{name}");
            assert_eq!(i.reconstruct, Some(true), "{name}");
            assert_eq!(i.receiver_runs, 4, "{name}");
            assert_eq!([i.scale.vp, i.scale.vs, i.scale.rho], [1.0, 0.5, 0.3]);
            i.stages().unwrap_or_else(|e| panic!("{name}: {e:#}"));
            let s = settings(&out).unwrap_or_else(|e| panic!("{name}: {e:#}\n{out}"));
            let v = &s["inversion"];
            assert_eq!(
                [&v["fixed_below"], &v["reconstruct"], &v["receiver_runs"]],
                [&json!(below), &json!(true), &json!(4)],
                "{name}"
            );
            assert_eq!(v["scale"], json!({ "vp": 1.0, "vs": 0.5, "rho": 0.3 }));
            // Among [inversion]'s tables, after [inversion] itself: every table from there
            // to the factors' is the inversion's, and the root tables after it come after.
            let h = headers(&out);
            let (top, at) = (
                h.iter().position(|h| h == "[inversion]").unwrap(),
                h.iter().position(|h| h == "[inversion.scale]").unwrap(),
            );
            assert!(
                top < at && h[top..at].iter().all(|h| h.contains("[inversion")),
                "{name}: {h:?}"
            );
            assert_eq!(
                h.iter().filter(|h| !h.contains("[inversion")).count(),
                headers(&base)
                    .iter()
                    .filter(|h| !h.contains("[inversion"))
                    .count()
            );
            // Replayed, then each as it was: the factors' table goes whole.
            let replayed = edit(
                &out,
                &json!([{ "path": "inversion.reconstruct", "value": false }]),
            )
            .unwrap();
            let r = Config::from_toml(&replayed).unwrap().inversion.unwrap();
            assert_eq!(r.reconstruct, Some(false), "{name}");
            assert_eq!(
                settings(&replayed).unwrap()["inversion"]["reconstruct"],
                false
            );
            let back = edit(
                &replayed,
                &json!([
                    { "path": "inversion.fixed_below", "value": null },
                    { "path": "inversion.reconstruct", "value": before.reconstruct },
                    { "path": "inversion.receiver_runs", "value": null },
                    { "path": "inversion.scale", "value": null },
                ]),
            )
            .unwrap();
            assert_eq!(back, base, "{name}");
            let s = settings(&back).unwrap();
            let v = &s["inversion"];
            assert_eq!(v["scale"], json!({ "vp": 1.0, "vs": 1.0, "rho": 1.0 }));
            assert_eq!(v["receiver_runs"], 0, "{name}");
            edited += 1;
        }
        assert!(
            edited >= 20 && had >= 8,
            "{edited} examples, {had} with [inversion]"
        );
    }

    /// The FWI tab's stages in every example (an [inversion] written first where there is
    /// none): one put in first, as the form adds one, where there are stages, and where
    /// there are none the first two the form writes, a low-passed stage and the traces as
    /// recorded, the inversion's iterations going to each; then one put in between the
    /// first two. Each reads, every comment kept, the new stages' keys in the README's
    /// order, the stages there moved up with their own mutes, and the stages' tables after
    /// [inversion] and before the next root table. Taken out again, the stages there give
    /// the text back character for character.
    #[test]
    fn puts_in_and_takes_out_inversion_stages() {
        let headers = |text: &str| -> Vec<String> {
            text.lines()
                .filter(|l| l.starts_with('['))
                .map(|l| l[..l.find('#').unwrap_or(l.len())].trim().to_string())
                .collect()
        };
        let (mut edited, mut staged) = (0, 0);
        for (name, text) in all_examples() {
            let c = Config::from_toml(&text).unwrap();
            let base = if c.inversion.is_some() {
                text.clone()
            } else {
                edit(
                    &text,
                    &json!([{ "path": "inversion.observed", "value": "observed" }]),
                )
                .unwrap()
            };
            let before = Config::from_toml(&base).unwrap().inversion.unwrap();
            let first = json!({ "max_frequency": 3.0, "iterations": 2 });
            let had = before.stages.len();
            let edits = if had == 0 {
                let n = before.stages().unwrap()[0].iterations;
                json!([
                    { "path": "inversion.stage.0", "insert": first },
                    { "path": "inversion.stage.1", "insert": { "iterations": n } },
                    { "path": "inversion.iterations", "value": null },
                ])
            } else {
                staged += 1;
                json!([{ "path": "inversion.stage.0", "insert": first }])
            };
            let out = edit(&base, &edits).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            for comment in comments(&base) {
                assert!(out.contains(comment), "{name}: lost {comment:?}\n{out}");
            }
            assert!(
                out.contains("[[inversion.stage]]\nmax_frequency = 3.0\niterations = 2\n"),
                "{name}\n{out}"
            );
            let i = Config::from_toml(&out)
                .unwrap_or_else(|e| panic!("{name}: {e:#}\n{out}"))
                .inversion
                .unwrap();
            let stages = i
                .stages()
                .unwrap_or_else(|e| panic!("{name}: {e:#}\n{out}"));
            assert_eq!(
                (stages[0].max_frequency, stages[0].iterations),
                (Some(3.0), 2),
                "{name}"
            );
            if had == 0 {
                assert_eq!(i.iterations, None, "{name}");
                assert_eq!(stages.len(), 2, "{name}");
                assert_eq!(stages[1].max_frequency, None, "{name}");
                assert_eq!(stages[1].iterations, before.iterations.unwrap_or(10));
            } else {
                assert_eq!(i.stages[1..], before.stages[..], "{name}");
            }
            // The stages' tables follow [inversion], before any root table after it.
            let h = headers(&out);
            let top = h.iter().position(|h| h == "[inversion]").unwrap();
            let last = h.iter().rposition(|h| h == "[[inversion.stage]]").unwrap();
            assert!(
                h[top..=last].iter().all(|h| h.contains("[inversion")),
                "{name}: {h:?}"
            );
            let s = settings(&out).unwrap_or_else(|e| panic!("{name}: {e:#}\n{out}"));
            assert_eq!(
                s["inversion"]["stage"][0],
                json!({ "max_frequency": 3.0, "iterations": 2, "misfit": null }),
                "{name}"
            );
            // One between the first two, before the second's own mutes and comments.
            let between = edit(
                &out,
                &json!([{
                    "path": "inversion.stage.1",
                    "insert": { "max_frequency": 5.0, "misfit": "traveltime", "iterations": 1 },
                }]),
            )
            .unwrap();
            assert!(
                between.contains(
                    "[[inversion.stage]]\nmax_frequency = 5.0\nmisfit = \"traveltime\"\n\
                     iterations = 1\n"
                ),
                "{name}\n{between}"
            );
            let j = Config::from_toml(&between).unwrap().inversion.unwrap();
            assert_eq!(j.stages.len(), i.stages.len() + 1);
            assert_eq!(j.stages[0], i.stages[0], "{name}");
            assert_eq!(j.stages[2..], i.stages[1..], "{name}");
            assert_eq!(j.stages().unwrap()[1].misfit, Some(MisfitKind::Traveltime));
            // Taken out again.
            let back = edit(
                &between,
                &json!([
                    { "path": "inversion.stage.1", "value": null },
                    { "path": "inversion.stage.0", "value": null },
                ]),
            )
            .unwrap();
            if had > 0 {
                assert_eq!(back, base, "{name}");
            } else {
                // The as-recorded stage taken out too, and the iterations given back.
                let n = before.stages().unwrap()[0].iterations;
                let back = edit(
                    &back,
                    &json!([
                        { "path": "inversion.stage.0", "value": null },
                        { "path": "inversion.iterations", "value": n },
                    ]),
                )
                .unwrap();
                assert!(!back.contains("inversion.stage"), "{name}\n{back}");
                let k = Config::from_toml(&back).unwrap().inversion.unwrap();
                assert_eq!(k.stages().unwrap(), before.stages().unwrap(), "{name}");
            }
            edited += 1;
        }
        assert!(
            edited >= 20 && staged >= 1,
            "{edited} examples, {staged} with stages"
        );
    }

    /// An entry goes in only at an index of an array of tables, up to one past its end.
    #[test]
    fn refuses_an_entry_put_in_where_there_is_no_room() {
        let staged = edited(json!([
            { "path": "inversion.observed", "value": "observed" },
            { "path": "inversion.stage.0", "insert": { "iterations": 1 } },
        ]));
        assert!(
            staged.contains("[[inversion.stage]]\niterations = 1\n"),
            "{staged}"
        );
        for (path, entry) in [
            ("inversion.stage.2", json!({ "iterations": 1 })),
            ("inversion.stage", json!({ "iterations": 1 })),
            ("inversion.observed.0", json!({ "iterations": 1 })),
            ("inversion.stage.0", json!(3)),
        ] {
            let e = edit(&staged, &json!([{ "path": path, "insert": entry }]));
            assert!(e.is_err(), "{path} {entry}: {e:?}");
        }
        // One past the end appends, as a value there does.
        let two = edit(
            &staged,
            &json!([{ "path": "inversion.stage.1", "insert": { "iterations": 2 } }]),
        )
        .unwrap();
        let c = Config::from_toml(&two).unwrap().inversion.unwrap();
        assert_eq!(
            c.stages.iter().map(|s| s.iterations).collect::<Vec<_>>(),
            [1, 2]
        );
    }

    /// The sources' dominant frequency, which a first stage's corner halves: CONFIG's 12 Hz
    /// Ricker wavelet's, and none without a source.
    #[test]
    fn says_the_sources_dominant_frequency() {
        assert_eq!(settings(CONFIG).unwrap()["source_frequency"], 12.0);
        let none = edited(json!([{ "path": "source.0", "value": null }]));
        assert_eq!(settings(&none).unwrap()["source_frequency"], Json::Null);
    }

    /// A configuration's plan, with no model files.
    fn planned(text: &str) -> Preview {
        let cfg = Config::from_toml(text).unwrap();
        vibe_rations::memory::preview(&cfg, vibe_rations::model::Files::Memory(&[])).unwrap()
    }

    /// An example from examples/, with its model files' place taken by `layers` (TOML).
    fn with_layers(example: &str, layers: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../examples")
            .join(example);
        let mut doc: DocumentMut = std::fs::read_to_string(path).unwrap().parse().unwrap();
        doc.remove("model");
        format!("{doc}\n{layers}")
    }

    /// The same example's plan from its own model files, where `just marmousi2` has made them.
    fn planned_from_its_files(example: &str) -> Option<Preview> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../examples")
            .join(example);
        let cfg = Config::load(&path).unwrap();
        let dir = path.parent().unwrap();
        if cfg.model.file_paths().any(|f| !dir.join(f).exists()) {
            eprintln!("{example}: no model files; `just marmousi2` makes them");
            return None;
        }
        Some(vibe_rations::memory::preview(&cfg, vibe_rations::model::Files::Dir(dir)).unwrap())
    }

    /// The five iterations of Marmousi2's central part took 40 minutes on the dev container,
    /// replaying checkpoints (the research log's Marmousi2 entry; README, "Marmousi2"), each
    /// with a forward run per shot for its search's trial, as inversions ran then: the
    /// estimate for that machine and way, counted so, contains it. As they run now, four of
    /// the five searches' trials are their gradient runs. The workstation CPU's estimate,
    /// rebuilding as the configuration now does, is within a factor of 2 of the 40 minutes.
    #[test]
    fn times_the_central_marmousi2_inversion_as_it_took() {
        // Its time step is pinned, so a stand-in model gives the same steps.
        let text = with_layers(
            "marmousi2/central.toml",
            "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n\
             [[model.layer]]\ntop = 450.0\nvp = 3000.0\nvs = 1500.0\nrho = 2200.0\n",
        );
        let p = planned(&text);
        assert_eq!((p.points, p.steps, p.sources), ([241, 41, 141], 1750, 5));
        if let Some(real) = planned_from_its_files("marmousi2/central.toml") {
            assert_eq!(real.cell_updates, p.cell_updates);
        }
        let minutes = 40.0 * 60.0;
        let checkpoints = Mode::Invert {
            reconstruct: Some(false),
            cpu: false,
        };
        let devcontainer = profile("devcontainer").unwrap();
        let t = estimate(&p, checkpoints, &devcontainer, false, false).unwrap();
        assert!(t.low <= minutes && minutes <= t.high, "{t:?}");
        // 5 gradients, then 5 iterations of a trial and 5 gradients.
        assert_eq!(
            t.equivalents,
            [5.0 * 4.5 + 5.0 * 5.0 * 5.5, 5.0 * 5.0 + 5.0 * 5.0 * 6.0]
        );
        // Now: 5 gradients, a trial of 5 forward runs, and 5 iterations of 5 gradients.
        let now = estimate_time(&p, checkpoints, &devcontainer, false).unwrap();
        assert_eq!(
            now.equivalents,
            [6.0 * 5.0 * 4.5 + 5.0, 6.0 * 5.0 * 5.0 + 5.0]
        );
        assert!(now.high < t.high && now.low > 0.8 * t.low, "{now:?} {t:?}");
        let rebuilt = Mode::Invert {
            reconstruct: None,
            cpu: false,
        };
        let t = estimate_time(&p, rebuilt, &profile("workstation").unwrap(), false).unwrap();
        assert!(t.low / 2.0 <= minutes && minutes <= 2.0 * t.high, "{t:?}");
        assert!(
            t.text.contains(" h") || t.text.contains("min"),
            "{}",
            t.text
        );
        assert!(
            t.notes.iter().any(|n| n.contains("rebuilt")),
            "{:?}",
            t.notes
        );
    }

    /// On a GTX 1080 Marmousi2's central part, 5 shots, took 1 h 33 min 51 s to invert over 30
    /// iterations (the research log's "Inversions on a GPU") and 10 min 22.8 s over 3, or 8 min
    /// 11.4 s with the CPU beside the card (`--cpu`; "Shots spread over workers and
    /// machines"); a gradient alone took 30.3–31.5 s there, and 103.5 s on the workstation CPU
    /// ("The GPU's kernels through OpenCL"). The GPU's estimates contain each, `--cpu` the
    /// quicker by the round it saves; the reconstruct the configuration asks for doesn't
    /// change them, since a card replays checkpoints. The inversions' times are of a forward
    /// run per shot for every iteration's trial, as inversions ran then, and are held against
    /// estimates counted so; as they run now, every iteration after the first has those
    /// forward runs less.
    #[test]
    fn times_the_central_marmousi2_inversion_on_a_gpu_as_it_took() {
        let central = |iterations: usize| {
            planned(
                &with_layers(
                    "marmousi2/central.toml",
                    "[[model.layer]]\ntop = 0.0\nvp = 1500.0\nvs = 0.0\nrho = 1000.0\n\
                     [[model.layer]]\ntop = 450.0\nvp = 3000.0\nvs = 1500.0\nrho = 2200.0\n",
                )
                .replace("iterations = 5", &format!("iterations = {iterations}")),
            )
        };
        let gpu = profile("gpu").unwrap();
        let contains = |t: &TimeEstimate, took: f64| {
            assert!(t.low <= took && took <= t.high, "{took} s: {t:?}");
        };
        let invert = |reconstruct, cpu| Mode::Invert { reconstruct, cpu };
        let thirty = central(30);
        assert_eq!(thirty.memory.invert.as_ref().unwrap().iterations, 30);
        // As they ran when timed, and as they run now.
        let then = |p: &Preview, mode| estimate(p, mode, &gpu, false, false).unwrap();
        let now = |p: &Preview, mode| estimate_time(p, mode, &gpu, false).unwrap();
        let t = then(&thirty, invert(Some(false), false));
        contains(&t, 5631.0);
        assert_eq!(t.speed, gpu.speed);
        let rebuilt = then(&thirty, invert(Some(true), false));
        assert_eq!((rebuilt.low, rebuilt.high), (t.low, t.high));
        assert!(
            rebuilt
                .notes
                .iter()
                .any(|n| n.contains("whatever reconstruct says"))
        );
        // 29 of the 30 searches' trials are their gradient runs now: 5 forward runs less each.
        let eager = now(&thirty, invert(Some(false), false));
        for (new, old) in eager.equivalents.iter().zip(t.equivalents) {
            assert!((old - new - 29.0 * 5.0).abs() < 1e-9, "{eager:?} {t:?}");
        }
        assert!(eager.high < t.high && eager.low > 0.8 * t.low, "{eager:?}");
        let three = central(3);
        let alone = then(&three, invert(None, false));
        contains(&alone, 622.8);
        let beside = then(&three, invert(None, true));
        contains(&beside, 491.4);
        // The CPU takes one shot in five, so a round takes four shots' time on the card: the
        // stepping 4/5 of the card's alone; the work the same.
        assert_eq!(beside.equivalents, alone.equivalents);
        assert!(beside.high < 0.81 * alone.high && beside.high > 0.79 * alone.high);
        let note = beside.notes.join("; ");
        assert!(note.contains("the CPU takes 1 of every 5 shots"), "{note}");
        assert!(note.contains("4 shots' time on the GPU"), "{note}");
        // Without a GPU, --cpu is nothing.
        let cpu = profile("workstation").unwrap();
        let on_cpu = |c| estimate_time(&three, invert(None, c), &cpu, false).unwrap();
        assert_eq!(on_cpu(true), on_cpu(false));
        // A gradient alone.
        let gradient = Mode::Gradient(Rebuild::Checkpoints);
        let t = estimate_time(&three, gradient, &gpu, false).unwrap();
        assert_eq!(t.equivalents, GPU_GRADIENT_RUNS);
        contains(&t, 30.3);
        contains(&t, 31.5);
        contains(
            &estimate_time(&three, gradient, &cpu, false).unwrap(),
            103.5,
        );
    }

    /// The whole Marmousi2 section's forward run took 68–69 s on the dev container (README,
    /// "Marmousi2"): its estimate there contains that.
    #[test]
    fn times_the_whole_marmousi2_section_as_it_ran() {
        // A stand-in with the model's fastest P and slowest S waves has its time step.
        let text = with_layers(
            "marmousi2/marmousi2.toml",
            "[[model.layer]]\ntop = 0.0\nvp = 4700.0\nvs = 303.15423583984375\nrho = 2000.0\n",
        );
        let p = planned(&text);
        assert_eq!((p.points, p.steps), ([681, 41, 141], 3034));
        if let Some(real) = planned_from_its_files("marmousi2/marmousi2.toml") {
            assert_eq!((real.cell_updates, real.dt), (p.cell_updates, p.dt));
        }
        let t = estimate_time(&p, Mode::Run, &profile("devcontainer").unwrap(), false).unwrap();
        for measured in [68.0, 69.0] {
            assert!(t.low <= measured && measured <= t.high, "{t:?}");
        }
        assert_eq!(t.equivalents, [1.0, 1.0]);
        assert_eq!(t.cell_updates, [p.cell_updates as f64; 2]);
        // Its gradient fits the dev container as it is now (24 GiB; 8 until 2026-11-23).
        let dev = profile("devcontainer").unwrap();
        let need = Mode::Gradient(Rebuild::Checkpoints).peak(&p).unwrap();
        assert!(need > 8 * GIB && need < dev.ram.unwrap(), "{need}");
        let run = steps(
            json!({ "target": { "kind": "devcontainer", "ram": dev.ram },
            "mode": { "kind": "gradient", "observed": "obs" }, "plan": p }),
        )
        .into_iter()
        .find(|s| s.group == "run")
        .unwrap();
        // Only that it reads observed traces these steps don't make.
        assert!(
            run.warning
                .as_ref()
                .is_some_and(|w| w.starts_with("It reads the observed traces in obs")
                    && !w.contains("memory")),
            "{:?}",
            run.warning
        );
    }

    /// The sphere inversion's synthetic pair, as the FWI tab makes it, took 0.39–0.46 s for the
    /// truth's two shots and 10.96–11.01 s to invert on a cloud container's 4 cores, whose 3D
    /// runs there reached 71–113 Mcell/s at order 8 (the research log, "A run's set-up on a
    /// CPU"). Timed on that machine, the estimates hold them: not a GPU host's second a run.
    #[test]
    fn times_the_sphere_inversion_as_it_took() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/sphere-inversion.toml");
        let text = std::fs::read_to_string(path).unwrap();
        let (start, truth) = synthetic(&text, &default_truth(&text).unwrap(), "observed").unwrap();
        let (p, t) = (planned(&start), planned(&truth));
        assert_eq!((p.nodes.interior, p.steps, p.sources), (29_952, 213, 2));
        let i = p.memory.invert.as_ref().unwrap();
        assert_eq!((i.shots, i.iterations, i.stages), (2, 5, 1));
        let cloud = Profile {
            id: "cloud".into(),
            name: "A cloud container's 4 cores".into(),
            kind: "cpu".into(),
            speed: [71.0, 113.0],
            order: 8,
            cores: Some(4),
            ram: None,
            gpu_memory: None,
            host_speed: None,
            doubles: true,
            source: String::new(),
            set_up_in_speed: false,
        };
        let invert = Mode::Invert {
            reconstruct: None,
            cpu: false,
        };
        // Timed with a forward run per shot for every iteration's trial, as inversions ran
        // then.
        let inverted = estimate(&p, invert, &cloud, false, false).unwrap();
        for took in [10.96, 11.01] {
            assert!(
                inverted.low <= took && took <= inverted.high,
                "{inverted:?}"
            );
        }
        // Counted for people: one stage, five iterations, each word as many as it counts.
        assert!(
            inverted.notes.contains(
                &"1 stage starting with a gradient per shot, then 5 iterations of 1 line-search \
                  trial and a gradient per shot, the forward wavefield rebuilt"
                    .to_string()
            ),
            "{:?}",
            inverted.notes
        );
        // As they run now: four of the five trials are their iterations' gradient runs, a
        // forward run per shot less each.
        let now = estimate_time(&p, invert, &cloud, false).unwrap();
        assert!(
            now.notes.contains(
                &"1 stage starting with a gradient per shot, then 5 iterations of a gradient \
                  per shot, the forward wavefield rebuilt"
                    .to_string()
            ),
            "{:?}",
            now.notes
        );
        assert!(
            now.notes.iter().any(|n| n.contains("its first trial")),
            "{:?}",
            now.notes
        );
        for (new, old) in now.equivalents.iter().zip(inverted.equivalents) {
            assert!((old - new - 4.0 * 2.0).abs() < 1e-9, "{now:?} {inverted:?}");
        }
        assert!(now.high < inverted.high && now.low < inverted.low);
        let once = start.replace("iterations = 5", "iterations = 1");
        let p1 = planned(&once);
        let note = |p: &Preview| {
            estimate_time(p, invert, &cloud, false)
                .unwrap()
                .notes
                .join("; ")
        };
        assert!(note(&p1).contains("then 1 iteration of"), "{}", note(&p1));
        // One iteration is a stage's first: its trial is a forward run per shot, as before.
        assert_eq!(
            estimate_time(&p1, invert, &cloud, false)
                .unwrap()
                .equivalents,
            estimate(&p1, invert, &cloud, false, false)
                .unwrap()
                .equivalents
        );
        // With no steps remembered every step is a guess, so every trial is a forward run per
        // shot still, and the note counts all five; with a stage of none before the five,
        // one is.
        let unremembered = start.replace("iterations = 5", "iterations = 5\nmemory = 0");
        let p0 = planned(&unremembered);
        assert_eq!(
            estimate_time(&p0, invert, &cloud, false)
                .unwrap()
                .equivalents,
            inverted.equivalents
        );
        assert!(
            note(&p0).contains("before it: 5 iterations"),
            "{}",
            note(&p0)
        );
        assert!(note(&p).contains("before it: 1 iteration "), "{}", note(&p));
        // Under a second, as they took.
        let shots = estimate_time(&t, Mode::Shots, &cloud, false).unwrap();
        assert!(shots.high < 1.0, "{shots:?}");
    }

    /// Each way of running it, each machine: more work takes longer, the slower machine
    /// longer, and the GPU steps forward runs only.
    #[test]
    fn estimates_each_way_of_running_it() {
        let text = format!(
            "{CONFIG}\n[[source]]\nposition = [200.0, 155.0, 30.0]\nexplosion = 1e9\nwavelet = {{ kind = \"ricker\", frequency = 12.0 }}\n[inversion]\nobserved = \"o\"\niterations = 3\n"
        );
        let p = planned(&text);
        let cpu = profile("workstation").unwrap();
        let time = |mode, profile: &Profile| estimate_time(&p, mode, profile, false).unwrap();
        let run = time(Mode::Run, &cpu);
        assert!(run.low > 0.0 && run.low < run.high);
        let shots = time(Mode::Shots, &cpu);
        assert_eq!(shots.equivalents, [2.0, 2.0]);
        assert!(shots.low > run.low);
        let gradients: Vec<f64> = [Rebuild::Checkpoints, Rebuild::Reconstruct, Rebuild::Surface]
            .map(|r| time(Mode::Gradient(r), &cpu).equivalents[0])
            .to_vec();
        assert_eq!(gradients, [4.5, 4.5 * 1.16, 4.5 * 1.25]);
        assert_eq!(
            time(Mode::Gradient(Rebuild::Checkpoints), &cpu).equivalents[1],
            5.0
        );
        let invert = time(
            Mode::Invert {
                reconstruct: None,
                cpu: false,
            },
            &cpu,
        );
        assert!(invert.low > 10.0 * run.low);
        // On the GPU, forward runs at its speed and with its start, and gradients replaying
        // checkpoints too; one rebuilding the forward wavefield on its CPU.
        let gpu = profile("gpu").unwrap();
        let on_gpu = time(Mode::Run, &gpu);
        assert_eq!(on_gpu.speed, gpu.speed);
        // This grid is small: setting it up and the GPU's start take longer than stepping.
        assert!(
            on_gpu.low > run.low && on_gpu.low > GPU_START + GPU_SET_UP.0,
            "{on_gpu:?}"
        );
        let gradient = time(Mode::Gradient(Rebuild::Checkpoints), &gpu);
        assert_eq!(gradient.speed, gpu.speed);
        assert_eq!(gradient.equivalents, GPU_GRADIENT_RUNS);
        assert!(
            gradient
                .notes
                .iter()
                .any(|n| n.contains("gradient on the GPU takes"))
        );
        let rebuilt = time(Mode::Gradient(Rebuild::Reconstruct), &gpu);
        assert_eq!(rebuilt.speed, gpu.host_speed.unwrap());
        assert_eq!(rebuilt.equivalents[0], 4.5 * 1.16);
        assert!(
            rebuilt
                .notes
                .iter()
                .any(|n| n.contains("rebuilds the forward wavefield"))
        );
        for (way, alone) in [(true, false), (false, true)] {
            let t = time(
                Mode::Invert {
                    reconstruct: Some(way),
                    cpu: alone,
                },
                &gpu,
            );
            assert_eq!(t.speed, gpu.speed);
            assert!(
                !t.notes.iter().any(|n| n.contains("takes forward runs")),
                "{:?}",
                t.notes
            );
        }
        // Apple's GPU has no double precision: forward runs there, gradients on its CPU.
        let apple = profile("apple-gpu").unwrap();
        assert!(!apple.doubles && gpu.doubles);
        assert_eq!(time(Mode::Run, &apple).speed, apple.speed);
        for mode in [
            Mode::Gradient(Rebuild::Checkpoints),
            Mode::Invert {
                reconstruct: None,
                cpu: true,
            },
        ] {
            let t = time(mode, &apple);
            assert_eq!(t.speed, apple.host_speed.unwrap());
            assert!(
                t.notes.iter().any(|n| n.contains("no double precision")),
                "{mode:?}"
            );
            assert!(!t.notes.iter().any(|n| n.contains("--cpu")), "{mode:?}");
        }
        // Watched on the server: slower.
        assert!(estimate_time(&p, Mode::Run, &cpu, true).unwrap().low > run.low);
        // Fourth order steps faster than eighth, sixteenth slower.
        let at = |order: usize| {
            let text = text.replace(
                "[boundary]",
                &format!("[scheme]\norder = {order}\n\n[boundary]"),
            );
            estimate_time(&planned(&text), Mode::Run, &cpu, false)
                .unwrap()
                .speed[0]
        };
        assert!(at(4) > at(8) && at(8) > at(16));
        assert_eq!(at(8), cpu.speed[0]);
        assert!((order_speed(4) - 220.0 / 160.0).abs() < 1e-12);
        assert!((order_speed(16) - 105.0 / 160.0).abs() < 1e-12);
        assert!(order_speed(2) > order_speed(4) && order_speed(10) < 1.0);
        // A 2D grid's short rows.
        let flat = planned(&to_2d(&text).unwrap());
        assert!(flat.is_2d);
        let t = estimate_time(&flat, Mode::Run, &profile("apple-laptop").unwrap(), false).unwrap();
        assert_eq!(t.speed, [30.0, 70.0]);
        // An inversion needs [inversion]; a profile's speeds must make sense.
        assert!(
            estimate_time(
                &planned(CONFIG),
                Mode::Invert {
                    reconstruct: None,
                    cpu: false
                },
                &cpu,
                false
            )
            .is_err()
        );
        let odd = Profile {
            speed: [0.0, 1.0],
            ..cpu.clone()
        };
        assert!(estimate_time(&p, Mode::Run, &odd, false).is_err());
    }

    /// Profiles name kinds of machine, never a host (D8), and read back as the page sends
    /// them, its own included.
    #[test]
    fn profiles_name_kinds_of_machine() {
        let all = profiles();
        let ids: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "browser-1",
                "browser",
                "devcontainer",
                "apple-laptop",
                "workstation",
                "gpu",
                "apple-gpu"
            ]
        );
        for p in &all {
            for host in ["gauss", "M1 Max", "Xeon", "MacBook", "vehagn"] {
                assert!(!p.name.contains(host), "{}", p.name);
            }
            assert!(p.speed[0] > 0.0 && p.speed[0] <= p.speed[1] && !p.source.is_empty());
            let back: Profile = serde_json::from_value(serde_json::to_value(p).unwrap()).unwrap();
            assert_eq!(&back, p);
        }
        let measured: Profile = serde_json::from_value(json!({
            "id": "this-browser", "name": "This browser", "kind": "browser",
            "speed": [40.0, 45.0], "order": 8
        }))
        .unwrap();
        assert_eq!((measured.ram, measured.cores), (None, None));
        assert!(measured.doubles);
        assert!(profile("nowhere").is_err());
        assert_eq!(Mode::from_json(&json!("shots")).unwrap(), Mode::Shots);
        assert_eq!(
            Mode::from_json(&json!({ "kind": "gradient", "strategy": "surface" })).unwrap(),
            Mode::Gradient(Rebuild::Surface)
        );
        assert_eq!(
            Mode::from_json(&json!({ "kind": "invert", "reconstruct": false })).unwrap(),
            Mode::Invert {
                reconstruct: Some(false),
                cpu: false
            }
        );
        assert_eq!(
            Mode::from_json(&json!({ "kind": "invert", "cpu": true })).unwrap(),
            Mode::Invert {
                reconstruct: None,
                cpu: true
            }
        );
        assert_eq!(Mode::from_json(&Json::Null).unwrap(), Mode::Run);
        assert!(Mode::from_json(&json!("fly")).is_err());
        assert!(Mode::from_json(&json!({ "kind": "gradient", "strategy": "guess" })).is_err());
    }

    /// A speed as a run server lists it (machine::Ran's fields), `finished` seconds after a
    /// start.
    fn ran(kind: &str, device: &str, mcells: f64, order: usize, finished: u64) -> Json {
        json!({
            "kind": kind, "device": device, "mcells_per_second": mcells, "order": order,
            "wall_seconds": 4.8, "forward_runs": 1.0, "cell_updates": 364971378,
            "points": [101, 101, 67], "threads": 12, "kernels": "avx2",
            "finished": 1_796_000_000 + finished
        })
    }

    /// What a run server with a Xeon, a GTX 1080 that CUDA and OpenCL both list, and a
    /// card without double precision says of itself, with `speeds`.
    fn server_info(speeds: Json) -> Json {
        json!({
            "version": "0.1.0", "threads": 12, "available": 60 * GIB,
            "machine": {
                "cpu": "Intel(R) Xeon(R) CPU E5-2620 v4 @ 2.10GHz", "cores": 6, "threads": 12,
                "memory": 64 * GIB, "kernels": "avx2", "os": "linux", "arch": "x86_64"
            },
            "gpus": [
                { "kind": "cuda", "name": "NVIDIA GeForce GTX 1080", "memory": 8 * GIB,
                  "free": 7 * GIB, "checked": 1_796_000_000, "doubles": true },
                { "kind": "opencl", "name": "NVIDIA GeForce GTX 1080", "memory": 8 * GIB,
                  "free": null, "checked": null, "doubles": true },
                { "kind": "opencl", "name": "Single Card", "memory": 4 * GIB,
                  "free": null, "checked": null, "doubles": false }
            ],
            "gpu_search": { "finished": true, "cuda": "gpus", "opencl": "gpus" },
            "speeds": speeds
        })
    }

    /// The run server's machine is planned for as it is: its cores, the memory a run may have
    /// now, each card once with its memory, and the speeds of its newest runs of the work
    /// planned, at the newest one's order, on that device; a card nothing finished on is
    /// timed as the nearest built-in profile is, said to be a guess.
    #[test]
    fn a_run_servers_profiles_are_its_machine_timed_by_its_runs() {
        let gtx = "cuda: NVIDIA GeForce GTX 1080";
        let info = server_info(json!([
            ran("run", "cpu", 80.0, 8, 50),
            ran("gradient", "cpu", 70.0, 8, 40),
            ran("run", "cpu", 60.0, 8, 30),
            // Older, at another order: not with the newest's.
            ran("run", "cpu", 200.0, 4, 20),
            ran("run", "opencl: NVIDIA GeForce GTX 1080", 480.0, 8, 10),
            ran("run", gtx, 500.0, 8, 5),
            // No run's: left out.
            ran("run", "cpu", 0.0, 8, 60),
            ran("run", "cpu", 1e9, 8, 61),
            ran("run", "cpu", 90.0, 3, 62),
            json!({ "kind": "run", "device": "cpu" }),
        ]));
        let all = server_profiles(&info, "run");
        let ids: Vec<&str> = all.iter().map(|m| m.profile.id.as_str()).collect();
        assert_eq!(
            ids,
            ["this-server", "this-server-gpu-0", "this-server-gpu-1"]
        );
        let [cpu, gtx1080, single] = &all[..] else {
            unreachable!()
        };
        assert_eq!(cpu.profile.name, "Run server, Xeon E5-2620 v4");
        assert_eq!(cpu.machine.as_deref(), Some("Xeon E5-2620 v4"));
        assert_eq!(
            (cpu.profile.speed, cpu.profile.order, cpu.runs),
            ([60.0, 80.0], 8, 2)
        );
        assert_eq!(cpu.profile.kind, "cpu");
        assert_eq!(
            (cpu.profile.cores, cpu.profile.ram),
            (Some(6), Some(60 * GIB))
        );
        assert_eq!(cpu.guess, None);
        assert_eq!(
            cpu.profile.source,
            "measured on the run server: 2 forward runs at order 8, 60.0–80.0 Mcell/s"
        );
        // One card, under both drivers, timed by its runs through either.
        assert_eq!(gtx1080.profile.name, "Run server, GTX 1080");
        assert_eq!(gtx1080.drivers, ["cuda", "opencl"]);
        assert_eq!(gtx1080.profile.kind, "gpu");
        assert_eq!(gtx1080.profile.gpu_memory, Some(8 * GIB));
        assert_eq!((gtx1080.profile.speed, gtx1080.runs), ([480.0, 500.0], 2));
        // The CPU beside it is the server's.
        assert_eq!(gtx1080.profile.host_speed, Some([60.0, 80.0]));
        assert!(gtx1080.profile.doubles);
        // Nothing finished on this one: a guess, from Apple's GPU, which has no doubles either.
        let apple = profile("apple-gpu").unwrap();
        assert_eq!(single.profile.name, "Run server, Single Card (not timed)");
        assert_eq!(
            (single.runs, single.guess.as_deref()),
            (0, Some(apple.name.as_str()))
        );
        assert_eq!(
            (single.profile.speed, single.profile.order),
            (apple.speed, 8)
        );
        assert!(!single.profile.doubles);
        assert_eq!(single.drivers, ["opencl"]);
        assert_eq!(
            single.profile.source,
            "a guess: no 3D run has finished on the run server's GPU yet, so it is timed as \
             the Apple-silicon laptop's GPU (OpenCL) is (682–700 Mcell/s at order 8)"
        );

        // A gradient is timed by the gradients that finished there, else by its other runs.
        let gradient = server_profiles(&info, "gradient");
        assert_eq!(
            (gradient[0].profile.speed, gradient[0].runs),
            ([70.0, 70.0], 1)
        );
        assert_eq!(
            gradient[0].profile.source,
            "measured on the run server: 1 gradient at order 8, 70.0 Mcell/s"
        );
        assert_eq!(gradient[1].profile.speed, [480.0, 500.0]);
        assert_eq!(
            gradient[1].profile.source,
            "measured on the run server: 2 finished runs at order 8 (none a gradient yet), \
             480–500 Mcell/s"
        );
        // And an inversion, said as one says it.
        assert_eq!(
            server_profiles(&info, "inversion")[1].profile.source,
            "measured on the run server: 2 finished runs at order 8 (none an inversion yet), \
             480–500 Mcell/s"
        );

        // Each reads back as a profile, its own time estimated on it.
        let p = planned(CONFIG);
        for m in &all {
            let back: Profile = serde_json::from_value(serde_json::to_value(m).unwrap()).unwrap();
            assert_eq!(&back, &m.profile);
            let t = estimate_time(&p, Mode::Run, &back, false).unwrap();
            assert!(t.low > 0.0 && t.low <= t.high, "{t:?}");
        }
    }

    /// The newest run's order is the one planned at, and a run server that finished nothing
    /// is timed as the nearest built-in profile is: a guess, said so in its name and source.
    #[test]
    fn a_run_server_that_finished_nothing_is_timed_as_the_nearest_profile() {
        let newest_at_4 = server_info(json!([
            ran("run", "cpu", 200.0, 4, 90),
            ran("run", "cpu", 80.0, 8, 50),
        ]));
        let cpu = &server_profiles(&newest_at_4, "run")[0];
        assert_eq!((cpu.profile.speed, cpu.profile.order), ([200.0, 200.0], 4));

        for (os, arch, nearest) in [
            ("linux", "x86_64", "workstation"),
            ("macos", "aarch64", "apple-laptop"),
            ("linux", "aarch64", "devcontainer"),
        ] {
            let mut info = server_info(json!([]));
            info["machine"]["os"] = json!(os);
            info["machine"]["arch"] = json!(arch);
            info["machine"]["cpu"] = Json::Null;
            info["machine"]["cores"] = Json::Null;
            info["available"] = Json::Null;
            let nearest = profile(nearest).unwrap();
            let cpu = &server_profiles(&info, "inversion")[0];
            assert_eq!(cpu.profile.name, "Run server's CPU (not timed)");
            assert_eq!(
                (cpu.profile.speed, cpu.profile.order),
                (nearest.speed, nearest.order)
            );
            assert_eq!(cpu.guess.as_deref(), Some(nearest.name.as_str()));
            assert!(
                cpu.profile.source.starts_with(
                    "a guess: no 3D run has finished on the run server's CPU yet, so it is \
                     timed as the "
                ),
                "{}",
                cpu.profile.source
            );
            // No cores where it doesn't know them (its 12 threads are not cores), and all its
            // memory where what a run may have isn't.
            assert_eq!((cpu.profile.cores, cpu.profile.ram), (None, Some(64 * GIB)));
            // A card's CPU beside it is guessed too, at the card's order.
            let gtx = &server_profiles(&info, "run")[1];
            assert_eq!(gtx.profile.host_speed, Some(nearest.speed));
        }
        // Runs that flushed subnormal numbers time nothing, the runs planned keeping them,
        // and a server with no others is a guess that says why.
        let flushed = |mcells: f64, finished: u64| {
            let mut r = ran("run", "cpu", mcells, 8, finished);
            r["subnormals"] = json!("flushed");
            r
        };
        let both = server_info(json!([flushed(150.0, 90), ran("run", "cpu", 110.0, 8, 50)]));
        assert_eq!(
            server_profiles(&both, "run")[0].profile.speed,
            [110.0, 110.0]
        );
        let only = server_info(json!([flushed(150.0, 90)]));
        let cpu = &server_profiles(&only, "run")[0];
        assert_eq!(
            cpu.guess.as_deref(),
            Some("Workstation CPU (AVX2, 6 cores)")
        );
        assert!(
            cpu.profile.source.starts_with(
                "a guess: the 3D runs finished on the run server's CPU flushed subnormal \
                 numbers (it was started with --flush-subnormals), which takes up to a third \
                 less time on an Intel CPU than the runs these steps make, so it is timed as \
                 the Workstation CPU (AVX2, 6 cores) is"
            ),
            "{}",
            cpu.profile.source
        );
        // A server from before it said what it runs on: nothing to plan for.
        assert!(server_profiles(&json!({ "version": "0.1.0", "threads": 4 }), "run").is_empty());
        assert!(server_profiles(&Json::Null, "run").is_empty());
    }

    /// A 2D run's speed times no run, as this browser's own doesn't (app.js keeps 3D runs'
    /// only): 2D grids run slower, their rows too short to keep threads busy, and a 2D speed
    /// taken for a 3D run's timed explosion.toml at 28 s on a run server where it stepped in
    /// 5.2 s. A server with 2D runs only is a guess, saying so; its 3D runs time it, whatever
    /// 2D runs finished after them; a 2D plan is timed by them as estimate_time caps it.
    #[test]
    fn a_2d_runs_speed_times_no_run() {
        let flat = |kind: &str, mcells: f64, finished: u64| {
            let mut r = ran(kind, "cpu", mcells, 8, finished);
            r["points"] = json!([101, 1, 67]);
            r
        };
        let only_2d = server_info(json!([flat("run", 13.2, 50)]));
        let cpu = &server_profiles(&only_2d, "run")[0];
        let workstation = profile("workstation").unwrap();
        assert_eq!((cpu.runs, cpu.profile.speed), (0, workstation.speed));
        assert_eq!(cpu.profile.name, "Run server, Xeon E5-2620 v4 (not timed)");
        assert!(
            cpu.profile.source.starts_with(
                "a guess: no 3D run has finished on the run server's CPU yet, so it is timed \
                 as the Workstation CPU"
            ),
            "{}",
            cpu.profile.source
        );
        // Nor does a 2D gradient's stand in for a run's.
        let cpu = &server_profiles(&server_info(json!([flat("gradient", 9.0, 50)])), "run")[0];
        assert_eq!(cpu.runs, 0);
        let both = server_info(json!([
            flat("run", 13.2, 50),
            ran("run", "cpu", 70.7, 8, 40)
        ]));
        let cpu = &server_profiles(&both, "run")[0];
        assert_eq!((cpu.runs, cpu.profile.speed), (1, [70.7, 70.7]));
        let example = |name: &str| {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples");
            planned(&std::fs::read_to_string(dir.join(name)).unwrap())
        };
        let t = estimate_time(&example("explosion.toml"), Mode::Run, &cpu.profile, false).unwrap();
        assert!((5.0..6.5).contains(&t.low), "{t:?}");
        let t = estimate_time(
            &example("explosion-2d.toml"),
            Mode::Run,
            &cpu.profile,
            false,
        )
        .unwrap();
        assert_eq!(t.speed, [30.0, 70.0]);

        // Nor is a 2D run's file imported: the page would time 3D runs by it.
        let mut run: Json =
            serde_json::from_str(include_str!("../e2e/fixtures/speeds/run.json")).unwrap();
        run["points"] = json!([101, 1, 67]);
        let said = format!(
            "{:#}",
            imported_speed("run.json", &run.to_string()).expect_err("a 2D run's")
        );
        assert_eq!(
            said,
            "run.json is a 2D run's (101 × 1 × 67 nodes), and 2D grids run slower than 3D \
             ones, their rows too short to keep threads busy: its speed would time 3D runs \
             several times too long. Import a 3D run's file"
        );
        // Kept from before, or edited by hand: nothing.
        let record =
            imported_speed("run.json", include_str!("../e2e/fixtures/speeds/run.json")).unwrap();
        let mut record = serde_json::to_value(&record).unwrap();
        assert_eq!(record["points"], json!([41, 41, 31]));
        record["points"] = json!([101, 1, 67]);
        assert!(imported_profile(&record).is_err());
        record.as_object_mut().unwrap().remove("points");
        assert!(imported_profile(&record).is_err());
    }

    /// An inversion times its runs whole, each one's set-up with its stepping (crate::speed),
    /// so a profile at an inversion's speed times an inversion without adding set-up again:
    /// it centres `estimate_time`'s range on the time the inversion took, as a run's speed
    /// does a run's. Adding it timed the sphere inversion, which took 15.1 s at 37.7 Mcell/s
    /// over 76.12 forward runs (the middle of the planner's 72.64–79.6), at 18.9–20.3 s.
    #[test]
    fn an_inversions_speed_times_an_inversion_without_its_set_up_again() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/sphere-inversion.toml");
        let p = planned(&std::fs::read_to_string(path).unwrap());
        let invert = Mode::Invert {
            reconstruct: None,
            cpu: false,
        };
        let mut timed = ran("inversion", "cpu", 37.7, 8, 50);
        timed["points"] = json!(p.points);
        let cpu = server_profiles(&server_info(json!([timed])), "inversion").remove(0);
        let t = estimate_time(&p, invert, &cpu.profile, false).unwrap();
        let middle = |[a, b]: [f64; 2]| (a + b) / 2.0;
        let took = middle(t.equivalents) * p.cell_updates as f64 / 37.7e6;
        assert!(
            (middle([t.low, t.high]) - took).abs() < 1e-9 * took,
            "{t:?}, against {took} s"
        );
        // Imported from its inversion.json, the same.
        let record = json!({
            "kind": "inversion", "device": "cpu", "mcells_per_second": 37.7, "order": 8,
            "points": p.points, "threads": 4, "kernels": "avx2", "from": "inversion.json"
        });
        let imported = imported_profile(&record).unwrap();
        let t = estimate_time(&p, invert, &imported.profile, false).unwrap();
        assert!(
            (middle([t.low, t.high]) - took).abs() < 1e-9 * took,
            "{t:?}"
        );
        // A forward run's speed leaves its set-up out, which the planner adds, as it does for
        // an inversion timed by forward runs.
        let mut timed = ran("run", "cpu", 37.7, 8, 50);
        timed["points"] = json!(p.points);
        let runs = server_profiles(&server_info(json!([timed])), "inversion").remove(0);
        let t = estimate_time(&p, invert, &runs.profile, false).unwrap();
        assert!(middle([t.low, t.high]) > took + 1.0, "{t:?}");
        let t = estimate_time(&p, Mode::Run, &cpu.profile, false).unwrap();
        assert!(t.low > p.cell_updates as f64 / 37.7e6 + 0.2, "{t:?}");
    }

    /// The files `run`, `gradient` and `invert` wrote, imported: their speed, work, device,
    /// threads and loops, the run's and the gradient's as the solver wrote them for
    /// `web/e2e/fixtures/tiny.toml` (`web/e2e/fixtures/speeds`).
    #[test]
    fn imports_the_speed_a_runs_file_records() {
        let run =
            imported_speed("run.json", include_str!("../e2e/fixtures/speeds/run.json")).unwrap();
        assert_eq!(run.timed.kind, "run");
        assert_eq!(run.timed.device, "cpu");
        assert_eq!(run.timed.order, 8);
        assert_eq!(run.threads, 4);
        assert_eq!(run.kernels, "avx2");
        assert_eq!(run.from, "run.json");
        assert!((run.timed.mcells_per_second - 35.451279).abs() < 1e-6);
        assert_eq!(run.timed.finished, Some(1796917462));
        let gradient = imported_speed(
            "gradient.json",
            include_str!("../e2e/fixtures/speeds/gradient.json"),
        )
        .unwrap();
        assert_eq!(gradient.timed.kind, "gradient");
        assert_eq!(gradient.timed.device, "cpu");
        // As a run server lists its runs: the same fields, the same values.
        let server = Ran::parse(
            "gradient",
            include_str!("../e2e/fixtures/speeds/gradient.json"),
        )
        .unwrap();
        assert_eq!(gradient.timed.mcells_per_second, server.mcells_per_second);
        // An inversion on a GPU, told by its fields whatever the file is called.
        let inversion = json!({
            "settings": {}, "unknowns": 3000, "starting_misfit": 1.0, "stages": [],
            "iterations": [], "memory_bytes": 1, "stopped": null, "points": [41, 41, 31],
            "order": 4, "kernels": "avx2", "setup_seconds": 0.1,
            "device": "NVIDIA GeForce GTX 1080 (CUDA, compute capability 6.1, 8.0 GiB)",
            "wall_seconds": 10.0, "cell_updates": 1000000, "forward_runs": 3000.0,
            "mcells_per_second": 300.0, "threads": 12, "finished": 1796000000u64,
        });
        let gpu = imported_speed("downloaded.json", &inversion.to_string()).unwrap();
        assert_eq!(gpu.timed.kind, "inversion");
        assert_eq!(gpu.timed.device, "cuda: NVIDIA GeForce GTX 1080");
        assert_eq!(gpu.timed.order, 4);
    }

    /// What isn't a run's file with a speed is refused, saying why in words.
    #[test]
    fn refuses_a_file_without_a_speed_in_words() {
        let run: Json =
            serde_json::from_str(include_str!("../e2e/fixtures/speeds/run.json")).unwrap();
        let with = |key: &str, value: Json| {
            let mut r = run.clone();
            r[key] = value;
            r.to_string()
        };
        let refused =
            |name: &str, text: &str| format!("{:#}", imported_speed(name, text).expect_err(text));
        let cases = [
            (
                include_str!("../e2e/fixtures/speeds/broken/run.json").to_string(),
                "run.json isn't JSON, as a run's run.json, gradient.json or inversion.json is: \
                 EOF while parsing",
            ),
            (
                "{}".into(),
                "run.json holds no fields: it isn't a run's run.json, gradient.json or \
                 inversion.json",
            ),
            ("[1, 2]".into(), "run.json holds no fields"),
            (
                r#"{"mcells_per_second": 50, "order": 8}"#.into(),
                "run.json isn't a run's run.json, gradient.json or inversion.json: it has none \
                 of their fields",
            ),
            (
                include_str!("../e2e/fixtures/speeds/old/run.json").to_string(),
                "run.json records no speed: a version of vibe-rations from before runs recorded \
                 theirs wrote it",
            ),
            (
                with("mcells_per_second", json!(0.0)),
                "run.json records 0 Mcell/s: its run was over too soon to be timed",
            ),
            (
                with("mcells_per_second", json!(-12.5)),
                "run.json records -12.5 Mcell/s, and a speed is more than 0",
            ),
            (
                with("mcells_per_second", json!("fast")),
                "run.json records a speed of \"fast\", which isn't a number",
            ),
            (
                with("mcells_per_second", json!(1e9)),
                "run.json records 1000000000 Mcell/s at order 8, which no run reaches",
            ),
            (
                with("order", json!(7)),
                "run.json records 35.45127909449362 Mcell/s at order 7, which no run reaches",
            ),
            (
                with("threads", json!(0)),
                "run.json records a run on no threads",
            ),
            (
                with("shared", json!(true)),
                "run.json's run shared its machine's CPU with other work (an inversion beside \
                 it on a run server), so its 35.45127909449362 Mcell/s is not the machine's",
            ),
            (
                with("subnormals", json!("flushed")),
                "run.json's run flushed subnormal numbers (--flush-subnormals), which takes up \
                 to a third less time on an Intel CPU than the runs the page times",
            ),
            (
                {
                    let mut r = run.clone();
                    r.as_object_mut().unwrap().remove("threads");
                    r.to_string()
                },
                "run.json records a speed without all it is of (the work, order, threads and \
                 loops): an older version of vibe-rations wrote it",
            ),
        ];
        for (text, words) in cases {
            let said = refused("run.json", &text);
            assert!(said.starts_with(words), "{said}\nnot: {words}");
        }
    }

    /// An imported speed is a profile of its own, `measured`, which says what it took from
    /// what; one kept that is no run's is refused, as the page's stored speeds are.
    #[test]
    fn an_imported_speed_stands_for_its_machine() {
        let run =
            imported_speed("run.json", include_str!("../e2e/fixtures/speeds/run.json")).unwrap();
        let record = serde_json::to_value(&run).unwrap();
        let m = imported_profile(&record).unwrap();
        assert_eq!(m.profile.id, "measured");
        assert_eq!(m.profile.name, "Measured (run.json, 4 threads)");
        assert_eq!(m.profile.kind, "cpu");
        assert_eq!(m.profile.speed, [run.timed.mcells_per_second; 2]);
        assert_eq!(m.profile.order, 8);
        // Its run's 4 threads say nothing of its machine's cores.
        assert_eq!(m.profile.cores, None);
        assert_eq!(m.profile.ram, None);
        assert_eq!(m.machine.as_deref(), Some("run.json"));
        assert_eq!(
            m.taken.as_deref(),
            Some("35.5 Mcell/s at order 8, 4 threads, AVX2 loops; from run.json")
        );
        assert_eq!(
            m.profile.source,
            "measured where run.json was written: 35.5 Mcell/s at order 8, 4 threads, AVX2 loops"
        );
        // It times a run as a profile at that speed does.
        let p = planned(include_str!("../e2e/fixtures/tiny.toml"));
        let t = estimate_time(&p, Mode::Run, &m.profile, false).unwrap();
        assert_eq!(t.speed, [run.timed.mcells_per_second; 2]);
        // A GPU's, renamed: the card through its driver, the CPU beside it the consumer GPU's.
        let mut gpu = run.clone();
        gpu.timed.device = "opencl: NVIDIA GeForce GTX 1080".into();
        gpu.timed.kind = "gradient".into();
        gpu.timed.mcells_per_second = 512.0;
        gpu.from = "noether.json".into();
        let g = imported_profile(&serde_json::to_value(&gpu).unwrap()).unwrap();
        assert_eq!(g.profile.name, "Measured (noether.json, a GPU)");
        assert_eq!(g.profile.kind, "gpu");
        assert_eq!(g.drivers, ["opencl"]);
        let consumer = profile("gpu").unwrap();
        assert_eq!(g.profile.host_speed, consumer.host_speed);
        assert_eq!(
            g.taken.as_deref(),
            Some(
                "512 Mcell/s at order 8 on GTX 1080 through OpenCL; from noether.json (a \
                 gradient's)"
            )
        );
        // Kept, then edited by hand or by another version: nothing.
        for (key, value) in [
            ("mcells_per_second", json!(0.01)),
            ("mcells_per_second", json!(-3)),
            ("order", json!(5)),
            ("threads", json!(0)),
            ("kind", json!("shots")),
        ] {
            let mut r = record.clone();
            r[key] = value;
            assert!(imported_profile(&r).is_err(), "{key}");
        }
        let mut r = record.clone();
        r.as_object_mut().unwrap().remove("order");
        assert!(imported_profile(&r).is_err());
        assert!(imported_profile(&json!("run.json")).is_err());
    }

    /// Machines named short: no marks, vendors, generations, core counts or clocks.
    #[test]
    fn names_cpus_and_gpus_short() {
        for (long, short) in [
            (
                "Intel(R) Xeon(R) CPU E5-2620 v4 @ 2.10GHz",
                "Xeon E5-2620 v4",
            ),
            ("Intel(R) Core(TM) i7-8700K CPU @ 3.70GHz", "Core i7-8700K"),
            ("13th Gen Intel(R) Core(TM) i7-13700K", "Core i7-13700K"),
            ("AMD Ryzen 9 5950X 16-Core Processor", "Ryzen 9 5950X"),
            ("AMD EPYC 7763 64-Core Processor", "EPYC 7763"),
            (
                "AMD Ryzen Threadripper PRO 7995WX 96-Cores",
                "Ryzen Threadripper PRO 7995WX",
            ),
            (
                "AMD Ryzen 7 PRO 4750U with Radeon Graphics",
                "Ryzen 7 PRO 4750U",
            ),
            ("Apple M1 Max", "Apple M1 Max"),
            (
                "Raspberry Pi 4 Model B Rev 1.4",
                "Raspberry Pi 4 Model B Rev 1.4",
            ),
            (
                "CPU implementer 0x41, part 0xd0c",
                "CPU implementer 0x41, part 0xd0c",
            ),
        ] {
            assert_eq!(short_cpu(long), short, "{long}");
        }
        for (long, short) in [
            ("NVIDIA GeForce GTX 1080", "GTX 1080"),
            ("NVIDIA GeForce RTX 4090", "RTX 4090"),
            ("NVIDIA A100-SXM4-80GB", "A100-SXM4-80GB"),
            ("Tesla V100-PCIE-32GB", "Tesla V100-PCIE-32GB"),
            ("AMD Radeon RX 6800", "Radeon RX 6800"),
            ("Apple M1 Max", "Apple M1 Max"),
        ] {
            assert_eq!(short_gpu(long), short, "{long}");
        }
    }

    /// Durations read in s, min and h, never 180 min or 90 s.
    #[test]
    fn formats_durations_in_hours_minutes_and_seconds() {
        assert_eq!(format_duration(0.2), "under 1 s");
        assert_eq!(format_duration(45.0), "45 s");
        assert_eq!(format_duration(89.0), "89 s");
        assert_eq!(format_duration(90.0), "2 min");
        assert_eq!(format_duration(12.0 * 60.0), "12 min");
        assert_eq!(format_duration(180.0 * 60.0), "3 h");
        assert_eq!(format_duration(3600.0 + 7.0 * 60.0), "1 h 7 min");
        assert_eq!(format_duration(3599.0), "1 h");
        assert_eq!(format_duration(25.0 * 3600.0 + 8.0 * 60.0), "25 h");
        let mut s = 0.3;
        while s < 1e6 {
            let t = format_duration(s);
            let words: Vec<&str> = t.split(' ').collect();
            for pair in words.windows(2) {
                if let Ok(n) = pair[0].parse::<f64>() {
                    match pair[1] {
                        "s" => assert!(n < 90.0, "{s} s: {t}"),
                        "min" => assert!(n < 60.0, "{s} s: {t}"),
                        "h" => {}
                        u => panic!("{s} s: {t}: unit {u}"),
                    }
                }
            }
            s *= 1.07;
        }
        assert_eq!(format_range(20.0 * 60.0, 25.0 * 60.0), "20–25 min");
        assert_eq!(format_range(3.2, 3.4), "about 3 s");
        assert_eq!(
            format_range(50.0 * 60.0, 70.0 * 60.0),
            "50 min – 1 h 10 min"
        );
        assert_eq!(format_range(3.0 * 3600.0, 4.0 * 3600.0), "3–4 h");
        // Not "about under 1 s", nor "under 1 s – 2 s".
        assert_eq!(format_range(0.2, 0.3), "under 1 s");
        assert_eq!(format_range(0.4, 1.8), "up to 2 s");
    }

    /// The steps for `input`, as [`Step`]s.
    fn steps(input: Json) -> Vec<Step> {
        serde_json::from_value(commands(&input).unwrap()).unwrap()
    }

    fn lines(steps: &[Step]) -> Vec<&str> {
        steps.iter().map(|s| s.command.as_str()).collect()
    }

    /// Whether a quoted word is a command line given to another (ssh's remote command,
    /// tmux's), rather than a name with a space in it.
    fn nested(word: &str, quoted: bool) -> bool {
        quoted
            && ["cd ", "mkdir ", "while ", "data=", "vibe-rations ", "{ "]
                .iter()
                .any(|start| word.starts_with(start))
    }

    /// A command line's words as a POSIX shell splits them, its operators (`&&`, `;`, `|`)
    /// words of their own, and whether each was quoted.
    fn shell_words(line: &str) -> Vec<(String, bool)> {
        let mut out = Vec::new();
        let (mut word, mut quoted, mut started) = (String::new(), false, false);
        let mut chars = line.chars().peekable();
        let end = |word: &mut String, quoted: &mut bool, started: &mut bool, out: &mut Vec<_>| {
            if *started {
                out.push((std::mem::take(word), *quoted));
            }
            (*quoted, *started) = (false, false);
        };
        while let Some(c) = chars.next() {
            match c {
                ' ' => end(&mut word, &mut quoted, &mut started, &mut out),
                ';' | '|' => {
                    end(&mut word, &mut quoted, &mut started, &mut out);
                    out.push((c.to_string(), false));
                }
                '&' if chars.peek() == Some(&'&') => {
                    chars.next();
                    end(&mut word, &mut quoted, &mut started, &mut out);
                    out.push(("&&".into(), false));
                }
                '\'' => {
                    (quoted, started) = (true, true);
                    for c in chars.by_ref() {
                        if c == '\'' {
                            break;
                        }
                        word.push(c);
                    }
                }
                '"' => {
                    (quoted, started) = (true, true);
                    while let Some(c) = chars.next() {
                        match c {
                            '"' => break,
                            '\\' => word.push(chars.next().unwrap()),
                            c => word.push(c),
                        }
                    }
                }
                '\\' => {
                    started = true;
                    word.push(chars.next().unwrap());
                }
                c => {
                    started = true;
                    word.push(c);
                }
            }
        }
        end(&mut word, &mut quoted, &mut started, &mut out);
        out
    }

    /// The command line's own words for every vibe-rations it runs in `line`, however nested
    /// (ssh's remote command, tmux's, `id=$(…)`): `just in` recipes as the commands they run,
    /// and the run server's image as the program, its arguments after it.
    fn invocations(line: &str) -> Vec<Vec<String>> {
        let line = line
            .strip_prefix("id=$(")
            .and_then(|l| l.strip_suffix(')'))
            .unwrap_or(line);
        let words = shell_words(line);
        let mut found = Vec::new();
        for (w, quoted) in &words {
            if nested(w, *quoted) {
                found.extend(invocations(w));
            }
        }
        for segment in words.split(|(w, q)| !q && ["&&", ";", "|"].contains(&w.as_str())) {
            let mut w: Vec<String> = segment.iter().map(|(w, _)| w.clone()).collect();
            if w.first().is_some_and(|w| w == "caffeinate") {
                w.drain(..2);
            }
            // A group's first command, the redirections after it left out.
            if w.first().is_some_and(|w| w == "{") {
                w.remove(0);
            }
            let Some(first) = w.first() else { continue };
            if first == "vibe-rations" || first.ends_with("/vibe-rations") {
                found.push(w);
            } else if w.len() > 2 && w[0] == "just" && w[1] == "in" && w[2] != "mac" {
                // run, plan and invert take the file and pass the rest on; gradient takes
                // the observed traces second.
                let mut argv = words_of(&["vibe-rations", &w[2], &w[3]]);
                let mut rest = &w[4..];
                if w[2] == "gradient" {
                    argv.extend(words_of(&["--observed", &w[4]]));
                    rest = &w[5..];
                }
                argv.extend(rest.iter().cloned());
                found.push(argv);
            } else if let Some(at) = w.iter().position(|w| w == IMAGE) {
                // With no arguments, the image runs its own: `serve`, as `just remote-up`.
                if at + 1 < w.len() {
                    found.push([vec!["vibe-rations".to_string()], w[at + 1..].to_vec()].concat());
                }
            }
        }
        found
    }

    fn words_of(w: &[&str]) -> Vec<String> {
        w.iter().map(|s| s.to_string()).collect()
    }

    /// Bash reads every step, and the commands nested in it.
    fn bash_reads(line: &str) {
        let status = std::process::Command::new("bash")
            .args(["-n", "-c", line])
            .status()
            .expect("bash runs");
        assert!(status.success(), "bash can't read {line}");
        for (w, quoted) in shell_words(line) {
            if nested(&w, quoted) {
                bash_reads(&w);
            }
        }
    }

    #[test]
    fn writes_the_commands_for_each_place() {
        use clap::Parser;
        use vibe_rations::cli::Cli;
        let modes = [
            json!("run"),
            json!("shots"),
            json!({ "kind": "gradient", "observed": "obs", "balance": true }),
            json!({ "kind": "gradient", "strategy": "reconstruct" }),
            json!({ "kind": "gradient", "strategy": "surface" }),
            json!({ "kind": "invert" }),
            json!({ "kind": "invert", "reconstruct": false, "observed": "../o" }),
            json!({ "kind": "invert", "cpu": true }),
        ];
        let targets = [
            json!("here"),
            json!({ "kind": "mac" }),
            json!("devcontainer"),
            json!({ "kind": "server", "host": "me@box", "port": 8090 }),
            json!({ "kind": "server", "host": "http://localhost:8089" }),
            json!({ "kind": "server" }),
            json!({ "kind": "ssh", "host": "me@box", "dir": "runs/x" }),
        ];
        for target in &targets {
            for mode in &modes {
                for gpu in [None, Some("auto"), Some("cuda"), Some("opencl")] {
                    for threads in [Json::Null, json!(3)] {
                        let mut target = target.clone();
                        if let Some(gpu) = gpu {
                            if target.is_string() {
                                target = json!({ "kind": target });
                            }
                            target["gpu"] = json!(gpu);
                        }
                        let input = json!({
                            "file": "my run.toml", "mode": mode, "target": target,
                            "threads": threads, "out": "out/mine", "quiet": true,
                            "files": ["m/vp.npy", "m/vs.npy", "m/rho.npy"],
                        });
                        let all = steps(input.clone());
                        let kind = &target.get("kind").unwrap_or(&target);
                        let remote = *kind == "server" || *kind == "ssh";
                        let groups = ["prepare", "plan", "run", "follow", "fetch"];
                        let order: Vec<usize> = all
                            .iter()
                            .map(|s| groups.iter().position(|g| *g == s.group).unwrap())
                            .collect();
                        assert!(order.is_sorted(), "{input}: {order:?}");
                        assert!(all.iter().any(|s| s.group == "plan"), "{input}");
                        let run = all.iter().find(|s| s.group == "run").unwrap();
                        // A GPU takes every run it can: forward runs, gradients replaying
                        // checkpoints and inversions, with the CPU beside it where asked;
                        // not in the dev container, nor a Mac's but for forward runs.
                        let flag = gpu.map(|g| match g {
                            "auto" => "--gpu".to_string(),
                            g => format!("--gpu={g}"),
                        });
                        let rebuilds = mode["strategy"].is_string();
                        let gradient = mode["kind"] == "gradient" || mode["kind"] == "invert";
                        let takes = flag.is_some()
                            && !rebuilds
                            && *kind != "devcontainer"
                            && !(*kind == "mac" && (gpu == Some("cuda") || gradient));
                        let argv = invocations(&run.command).pop().unwrap();
                        assert_eq!(
                            argv.iter().any(|w| w.starts_with("--gpu")),
                            takes,
                            "{input}: {}",
                            run.command
                        );
                        if takes {
                            assert!(argv.contains(flag.as_ref().unwrap()), "{input}");
                        }
                        assert_eq!(
                            argv.iter().any(|w| w == "--cpu"),
                            takes && mode["cpu"] == true,
                            "{input}: {}",
                            run.command
                        );
                        // Only `run` keeps quiet (`remote attach` for the server's).
                        let has = |w: &str| argv.iter().any(|a| a == w);
                        assert_eq!(has("--quiet"), has("run") && !has("--remote"), "{input}");
                        // Why a GPU the target has doesn't take it, where it doesn't.
                        let warning = run.warning.clone().unwrap_or_default();
                        if flag.is_some() && !takes {
                            assert!(warning.contains("CPU"), "{input}: {warning}");
                        }
                        assert!(!warning.contains("--gpu takes forward runs"), "{warning}");
                        // The file, quoted, however deep in the line (ssh's, tmux's).
                        assert!(
                            invocations(&run.command)
                                .iter()
                                .any(|a| a.iter().any(|w| w == "my run.toml")),
                            "{input}: {}",
                            run.command
                        );
                        for s in &all {
                            let c = &s.command;
                            bash_reads(c);
                            // --gpu and --shots can't go through the run server.
                            assert!(!(c.contains("--remote") && c.contains("--gpu")), "{c}");
                            assert!(!(c.contains("--remote") && c.contains("--shots")), "{c}");
                            for argv in invocations(c) {
                                if let Err(e) = Cli::try_parse_from(&argv) {
                                    panic!("{input}: {c}: {argv:?}: {e}");
                                }
                                if *kind == "mac" {
                                    assert_eq!(argv[0], "out/mac/vibe-rations", "{c}");
                                }
                                if argv.iter().any(|a| a == "--threads") {
                                    if *kind == "server" && c.contains("--remote") {
                                        panic!("{input}: --threads with --remote: {c}");
                                    }
                                    // Only where the work is done: the run, or the server.
                                    let serve = argv.iter().any(|a| a == "serve");
                                    assert!(serve || s.group == "run", "{input}: {c}");
                                    if remote {
                                        assert!(serve || c.starts_with("ssh "), "{input}: {c}");
                                    }
                                }
                            }
                        }
                        // Every step's program is checked, not none: the plan and the run at
                        // least, and the server's own line where it gets the threads.
                        let argvs: Vec<Vec<String>> =
                            all.iter().flat_map(|s| invocations(&s.command)).collect();
                        assert!(argvs.len() >= 2, "{input}: {argvs:?}");
                        let serves = argvs.iter().any(|a| a.contains(&"serve".to_string()));
                        let on_server = *kind == "server" && mode == "run" && gpu.is_none();
                        let at_url = target["host"]
                            .as_str()
                            .is_some_and(|h| h.starts_with("http"));
                        let by_ssh = !at_url;
                        assert_eq!(serves, on_server && by_ssh && !threads.is_null(), "{input}");
                        if threads.is_null() {
                            assert!(!all.iter().any(|s| s.command.contains("--threads")));
                        } else {
                            assert!(
                                all.iter().any(|s| s.command.contains("--threads 3")
                                    || s.warning.as_ref().is_some_and(|w| w.contains("threads"))),
                                "{input}"
                            );
                        }
                        let script: Vec<&Step> = all.iter().filter(|s| s.script).collect();
                        assert!(!script.iter().any(|s| s.command.contains("tmux attach")
                            || s.command.contains("just tunnel")));
                    }
                }
            }
        }
    }

    /// `--flush-subnormals` goes where the CPU steps in the process given it: the run, the
    /// true model's traces, the run server's start; never beside a GPU, on a Mac, with
    /// `--remote` or `remote`, nor on a plan, which steps nothing. Where it is asked for and
    /// left out, or may be refused, the run step says why.
    #[test]
    fn flushes_subnormal_numbers_where_the_cpu_steps() {
        use clap::Parser;
        use vibe_rations::cli::Cli;
        let modes = [
            json!("run"),
            json!({ "kind": "gradient", "observed": "obs" }),
            json!({ "kind": "invert", "cpu": true }),
        ];
        let targets = [
            json!({ "kind": "here" }),
            json!({ "kind": "mac" }),
            json!({ "kind": "devcontainer" }),
            json!({ "kind": "server", "host": "me@box" }),
            json!({ "kind": "server", "host": "http://localhost:8089" }),
            json!({ "kind": "ssh", "host": "me@box" }),
        ];
        for target in &targets {
            for mode in &modes {
                for gpu in ["none", "auto"] {
                    let mut target = target.clone();
                    target["gpu"] = json!(gpu);
                    let kind = target["kind"].as_str().unwrap();
                    let input = json!({
                        "file": "a.toml", "mode": mode, "target": target,
                        "flush_subnormals": true, "truth": "truth.toml",
                    });
                    let all = steps(input.clone());
                    // A GPU's runs are those it takes: not the dev container's.
                    let on_gpu = gpu != "none" && kind != "devcontainer";
                    let through_server = kind == "server" && mode == "run" && !on_gpu;
                    let flushes = !on_gpu && kind != "mac";
                    let mut flushed = false;
                    for s in &all {
                        for argv in invocations(&s.command) {
                            let cli = Cli::try_parse_from(&argv)
                                .unwrap_or_else(|e| panic!("{input}: {argv:?}: {e}"));
                            if !cli.flush_subnormals {
                                continue;
                            }
                            flushed = true;
                            let has = |w: &str| argv.iter().any(|a| a == w);
                            assert!(!argv.iter().any(|a| a.starts_with("--gpu")), "{input}");
                            assert!(!has("--remote") && !has("remote") && !has("plan"));
                            assert!(has("serve") || s.group != "plan", "{input}");
                        }
                    }
                    // Through a server at a URL nothing here starts it, so nothing flushes.
                    let at_url = target["host"]
                        .as_str()
                        .is_some_and(|h| h.starts_with("http"));
                    assert_eq!(flushed, flushes && !(through_server && at_url), "{input}");
                    let run = all.iter().find(|s| s.group == "run").unwrap();
                    let warning = run.warning.clone().unwrap_or_default();
                    let said = warning.contains("--flush-subnormals");
                    let expected = on_gpu
                        || kind == "mac"
                        || kind == "devcontainer"
                        || (through_server && at_url);
                    assert_eq!(said, expected, "{input}: {warning}");
                }
            }
        }
        // Not asked for, nothing says it.
        let all = steps(json!({ "file": "a.toml", "target": { "kind": "mac" } }));
        assert!(!all.iter().any(|s| {
            s.command.contains("--flush-subnormals")
                || s.warning
                    .as_ref()
                    .is_some_and(|w| w.contains("--flush-subnormals"))
        }));
    }

    #[test]
    fn writes_the_commands() {
        // Here: plan, then run, the file last.
        let all = steps(json!({ "file": "explosion.toml" }));
        assert_eq!(
            lines(&all),
            [
                "vibe-rations plan explosion.toml",
                "vibe-rations run explosion.toml"
            ]
        );
        // `check` sets the run up, allocating it; `plan` doesn't.
        assert!(!lines(&all).iter().any(|c| c.contains(" check ")));
        let gpu = steps(
            json!({ "file": "a.toml", "target": { "kind": "here", "gpu": true },
                                "threads": 4, "out": "out/a", "quiet": true }),
        );
        assert_eq!(
            gpu.last().unwrap().command,
            "vibe-rations run --gpu --threads 4 --out out/a --quiet a.toml"
        );
        // On a Mac: its binary, built in the dev container, kept awake.
        let mac = steps(json!({ "file": "a.toml", "target": "mac", "mode": "shots" }));
        assert_eq!(
            lines(&mac),
            [
                "just in mac",
                "out/mac/vibe-rations plan a.toml",
                "caffeinate -i out/mac/vibe-rations run --shots a.toml"
            ]
        );
        // Its GPU takes forward runs through OpenCL, not CUDA, and no gradients.
        let on_mac = |gpu: &str, mode: Json| {
            let all = steps(
                json!({ "file": "a.toml", "target": { "kind": "mac", "gpu": gpu },
                                    "keep_awake": false, "mode": mode }),
            );
            let run = all.last().unwrap().clone();
            (run.command, run.warning.unwrap_or_default())
        };
        for gpu in ["auto", "opencl"] {
            let flag = if gpu == "auto" {
                "--gpu"
            } else {
                "--gpu=opencl"
            };
            let (line, warning) = on_mac(gpu, json!("run"));
            assert_eq!(line, format!("out/mac/vibe-rations run {flag} a.toml"));
            assert!(warning.contains("not the same bit for bit"), "{warning}");
        }
        let (line, warning) = on_mac("cuda", json!("run"));
        assert_eq!(line, "out/mac/vibe-rations run a.toml");
        assert!(warning.contains("no NVIDIA GPU"), "{warning}");
        let (line, warning) = on_mac("auto", json!({ "kind": "invert" }));
        assert_eq!(line, "out/mac/vibe-rations invert a.toml");
        assert!(warning.contains("no double precision"), "{warning}");
        // The dev container's recipes.
        let dev = steps(json!({ "file": "a.toml", "target": "devcontainer", "mode":
                                { "kind": "gradient", "observed": "obs", "balance": true,
                                  "strategy": "reconstruct" } }));
        assert_eq!(
            lines(&dev),
            [
                "just in plan a.toml",
                "just in gradient a.toml obs --reconstruct --balance"
            ]
        );
        // The run server, reached over SSH: started there, sent the run, followed, fetched
        // into out/NAME, as over SSH.
        let server = steps(json!({ "file": "a.toml", "out": "out/a",
                                   "target": { "kind": "server", "host": "me@box" } }));
        let id = "\"${id:?the id of the run, as remote list shows it}\"";
        assert_eq!(
            lines(&server)[1..],
            [
                "vibe-rations plan a.toml".to_string(),
                "id=$(vibe-rations run --remote me@box --detach a.toml)".into(),
                "vibe-rations remote me@box list".into(),
                format!("vibe-rations remote me@box attach {id} --out out/a"),
                "ssh -N -o ExitOnForwardFailure=yes -L 8089:127.0.0.1:8088 me@box".into(),
                format!("vibe-rations remote me@box fetch {id} --out out/a"),
                format!("vibe-rations remote me@box cancel {id}"),
            ]
        );
        let script: Vec<&str> = server
            .iter()
            .filter(|s| s.script)
            .map(|s| s.command.as_str())
            .collect();
        assert_eq!(script.len(), 4, "{script:?}");
        let unnamed = steps(json!({ "file": "b c.toml",
                                    "target": { "kind": "server", "host": "me@box" } }));
        assert!(
            unnamed[4].command.ends_with(" --out out/b-c") && unnamed[4].what.contains("out/b-c"),
            "{:?}",
            unnamed[4]
        );
        // The server started as `just remote-up` starts it, written out, since the steps run
        // without the checkout (run.sh wherever it is unzipped); its tunnel as `just tunnel`.
        let justfile =
            std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../Justfile"))
                .unwrap();
        let recipe = |name: &str| -> String {
            let at = justfile.find(&format!("\n{name} host ")).unwrap();
            let body = justfile[at..]
                .lines()
                .map(str::trim)
                .find(|l| l.starts_with("ssh "))
                .unwrap();
            body.replace("{{ engine }}", "docker")
                .replace("{{ image }}", IMAGE)
                .replace("{{ port }}", "8089")
                .replace("{{ host }}", "me@box")
        };
        assert!(justfile.contains(&format!("remote-up host image=\"{IMAGE}\":")));
        assert_eq!(
            shell_words(&server[0].command),
            shell_words(&recipe("remote-up"))
        );
        assert_eq!(server[5].command, recipe("tunnel"));
        assert!(!server.iter().any(|s| s.command.starts_with("just ")));
        // Its threads on the line that starts it.
        let threaded = steps(json!({ "target": { "kind": "server", "host": "me@box" },
                                     "threads": 6 }));
        let serve = &threaded[0].command;
        assert!(
            serve.starts_with("ssh me@box '") && serve.contains(" --threads 6 serve "),
            "{serve}"
        );
        assert!(
            threaded[0]
                .warning
                .as_ref()
                .unwrap()
                .contains("runs in progress")
        );
        assert!(serve.contains(
            "run -d --name vibe-rations --restart unless-stopped -p 127.0.0.1:8088:8088 -v \
             \"$data\":/data"
        ));
        // The page's own server, and a run already on it.
        let page = steps(json!({ "file": "my run.toml", "run": "explosion-1-ab",
                                 "target": { "kind": "server", "host": "http://localhost:8089" } }));
        assert_eq!(
            lines(&page),
            [
                "vibe-rations plan 'my run.toml'",
                "vibe-rations remote http://localhost:8089 list",
                "vibe-rations remote http://localhost:8089 attach explosion-1-ab --out out/my-run",
                "vibe-rations remote http://localhost:8089 fetch explosion-1-ab --out out/my-run",
                "vibe-rations remote http://localhost:8089 cancel explosion-1-ab",
            ]
        );
        // --gpu goes over SSH, in tmux, planned there.
        let ssh = steps(
            json!({ "file": "a.toml", "target": { "kind": "server", "host": "me@box",
                                "gpu": true }, "files": ["m/vp.npy"] }),
        );
        let l = lines(&ssh);
        assert_eq!(
            [l[0], l[1], l[2], l[4], l[6]],
            [
                "ssh me@box 'mkdir -p vibe-rations/a'",
                "rsync -aR a.toml m/vp.npy me@box:vibe-rations/a/",
                "ssh me@box 'cd vibe-rations/a && vibe-rations plan a.toml'",
                "ssh -t me@box tmux attach -t =a",
                "mkdir -p out/a && rsync -a me@box:vibe-rations/a/out/a/ out/a/",
            ]
        );
        assert_eq!(
            invocations(l[3]),
            [words_of(&[
                "vibe-rations",
                "run",
                "--gpu",
                "--out",
                "out/a",
                "a.toml"
            ])]
        );
        assert!(ssh[0].warning.as_ref().unwrap().contains("not --gpu"));
        // Gradients and inversions step on the GPU too, the CPU taking shots beside it where
        // asked; a gradient that rebuilds the forward wavefield stays on the CPU, and says so.
        let on_card = |mode: Json| {
            let all = steps(json!({ "file": "a.toml", "mode": mode,
                                    "target": { "kind": "ssh", "host": "me@box", "gpu": "cuda" } }));
            let run = all.iter().find(|s| s.group == "run").unwrap().clone();
            (invocations(&run.command), run.warning.unwrap_or_default())
        };
        let (argv, warning) = on_card(json!({ "kind": "invert", "cpu": true }));
        assert_eq!(
            argv,
            [words_of(&[
                "vibe-rations",
                "invert",
                "--gpu=cuda",
                "--cpu",
                "--out",
                "out/a",
                "a.toml"
            ])]
        );
        assert!(!warning.contains("forward runs"), "{warning}");
        let (argv, _) = on_card(json!({ "kind": "gradient", "observed": "obs" }));
        assert_eq!(
            argv,
            [words_of(&[
                "vibe-rations",
                "gradient",
                "--observed",
                "obs",
                "--gpu=cuda",
                "--out",
                "out/a",
                "a.toml"
            ])]
        );
        let (argv, warning) =
            on_card(json!({ "kind": "gradient", "observed": "obs", "strategy": "surface" }));
        assert!(!argv[0].iter().any(|w| w.starts_with("--gpu")), "{argv:?}");
        assert!(warning.contains("rebuilds on the CPU"), "{warning}");
        // `true`, as the page kept it, is `--gpu` alone.
        let auto = steps(json!({ "file": "a.toml", "mode": "invert",
                                 "target": { "kind": "here", "gpu": true } }));
        assert_eq!(
            auto.last().unwrap().command,
            "vibe-rations invert --gpu a.toml"
        );
        let wrong = json!({ "target": { "kind": "here", "gpu": "metal" } });
        let e = commands(&wrong).unwrap_err();
        assert!(
            format!("{e:#}").contains("auto, cuda, opencl or none"),
            "{e:#}"
        );
        // Model files beside the configuration, copied relative to it so that it is at the
        // top of the run's directory there; a synthetic inversion's observed traces made
        // there first.
        let fwi = steps(
            json!({ "file": "runs/start.toml", "truth": "runs/truth.toml",
                                "mode": "invert", "files": ["../m/vp.npy", "./m/vs.npy"],
                                "target": { "kind": "ssh", "host": "me@box" } }),
        );
        assert_eq!(
            fwi[1].command,
            "rsync -aR runs/./start.toml runs/./m/vs.npy runs/truth.toml me@box:vibe-rations/start/"
        );
        assert!(
            fwi[1]
                .warning
                .as_ref()
                .unwrap()
                .contains("../m/vp.npy lies outside this directory: copy it there by hand")
        );
        let two = steps(
            json!({ "file": "a.toml", "files": ["../vp.npy", "../vs.npy"],
                                "target": { "kind": "ssh" } }),
        );
        assert!(
            two[1]
                .warning
                .as_ref()
                .unwrap()
                .contains("../vp.npy, ../vs.npy lie outside this directory: copy them there"),
            "{:?}",
            two[1].warning
        );
        assert_eq!(
            invocations(&fwi[3].command),
            [
                words_of(&["vibe-rations", "run", "--shots", "runs/truth.toml"]),
                words_of(&["vibe-rations", "invert", "--out", "out/start", "start.toml"])
            ],
            "{}",
            fwi[3].command
        );
        let here = steps(json!({ "file": "start.toml", "truth": "truth.toml",
                                 "mode": { "kind": "invert" } }));
        assert_eq!(
            lines(&here),
            [
                "vibe-rations run --shots truth.toml",
                "vibe-rations plan start.toml",
                "vibe-rations invert start.toml"
            ]
        );
        // Odd names quoted, at every level.
        let odd =
            steps(json!({ "file": "it's.toml", "target": { "kind": "ssh", "host": "me@box" } }));
        assert!(odd[3].command.contains(r#"'\''"#), "{}", odd[3].command);
        bash_reads(&odd[3].command);
        assert_eq!(quote("it's"), r"'it'\''s'");
        assert!(server.iter().all(|s| !s.what.contains("it's")));
        assert!(commands(&json!({ "mode": "fly" })).is_err());
        assert!(commands(&json!({ "target": "moon" })).is_err());
        assert!(commands(&json!({ "threads": 0 })).is_err());
    }

    /// A directory standing in for another machine, its `bin` first on the PATH with the
    /// programs given (name, sh script), and a way to run there what an `ssh HOST COMMAND`
    /// step runs: its status and what it printed.
    struct Machine {
        home: std::path::PathBuf,
    }

    impl Machine {
        fn new(name: &str, programs: &[(&str, &str)]) -> Self {
            use std::os::unix::fs::PermissionsExt;
            let home =
                std::env::temp_dir().join(format!("vibe-rations-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&home);
            std::fs::create_dir_all(home.join("bin")).unwrap();
            for (program, text) in programs {
                let path = home.join("bin").join(program);
                std::fs::write(&path, format!("#!/bin/sh\n{text}\n")).unwrap();
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            }
            Machine { home }
        }

        /// Runs `line` with bash there, as a shell here would (`ssh` steps: what they run
        /// there).
        fn bash(&self, line: &str, env: &[(&str, &str)]) -> (bool, String) {
            let out = std::process::Command::new("bash")
                .args(["-c", line])
                .current_dir(&self.home)
                .env_clear()
                .env("HOME", &self.home)
                .env(
                    "PATH",
                    format!("{}:/usr/bin:/bin", self.home.join("bin").display()),
                )
                .envs(env.iter().copied())
                .output()
                .expect("bash runs");
            let said = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
            (out.status.success(), said.into_owned())
        }

        /// What an `ssh HOST COMMAND` step runs there, run there.
        fn ssh(&self, step: &Step, env: &[(&str, &str)]) -> (bool, String) {
            let w = shell_words(&step.command);
            assert!(w.len() == 3 && w[0].0 == "ssh", "{}", step.command);
            self.bash(&w[2].0, env)
        }

        fn read(&self, path: &str) -> String {
            std::fs::read_to_string(self.home.join(path)).unwrap_or_default()
        }
    }

    impl Drop for Machine {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.home);
        }
    }

    /// Over SSH, a run that fails in tmux (here as one without NVIDIA's driver does) fails the
    /// wait with its output, which stays there; the steps run again wait for the run already
    /// started rather than start a second; and a run that succeeds is waited for. The
    /// configuration, named from elsewhere here, is planned and run at the top of the run's
    /// directory there. The machine's tmux runs its job at once, as tmux does in the
    /// background; its vibe-rations says where it was run and with what.
    #[test]
    fn over_ssh_a_failed_run_fails_the_wait_with_its_output_and_starts_once() {
        let there = Machine::new(
            "ssh",
            &[
                (
                    "tmux",
                    "[ \"$1\" = new ] || exit 1  # no session outlives its job here\n\
                     echo \"$*\" >> \"$HOME/tmux.log\"\nshift 4\nsh -c \"$1\" || true",
                ),
                (
                    "vibe-rations",
                    "echo \"$(pwd): $*\" >> \"$HOME/vibe-rations.log\"\n\
                     [ \"$1\" = plan ] || [ -z \"$FAIL\" ] || \
                     { echo 'error: no NVIDIA driver here' >&2; exit 1; }",
                ),
            ],
        );
        let all = steps(json!({ "file": "cfg/a.toml", "files": ["./m/vp.npy"],
                                "target": { "kind": "ssh", "host": "me@box", "gpu": true } }));
        let groups: Vec<&str> = all.iter().map(|s| s.group.as_str()).collect();
        assert_eq!(
            groups,
            [
                "prepare", "prepare", "plan", "run", "follow", "follow", "fetch"
            ]
        );
        let (mkdir, copy, plan, run, wait) = (&all[0], &all[1], &all[2], &all[3], &all[5]);
        assert!(there.ssh(mkdir, &[]).0);
        let fail = [("FAIL", "1")];
        let (ok, said) = there.ssh(run, &fail);
        assert!(ok, "{said}");
        let (ok, said) = there.ssh(wait, &fail);
        assert!(!ok, "the wait passed a failed run");
        assert!(
            said.contains("error: no NVIDIA driver here")
                && said.contains("a failed there (exit 1)")
                && said.contains("vibe-rations/a/out/a/output.log"),
            "{said}"
        );
        assert!(
            there
                .read("vibe-rations/a/out/a/output.log")
                .contains("no NVIDIA driver")
        );
        // Run again, as run.sh would be after a broken wait: no second run, the same answer.
        let (ok, said) = there.ssh(run, &fail);
        assert!(ok && said.contains("has started there already"), "{said}");
        assert_eq!(there.read("tmux.log").lines().count(), 1);
        assert!(!there.ssh(wait, &fail).0);
        // Started afresh once its exit status is gone, and it succeeds.
        std::fs::remove_file(there.home.join("vibe-rations/a/out/a/exit-status")).unwrap();
        assert!(there.ssh(run, &[]).0);
        let (ok, said) = there.ssh(wait, &[]);
        assert!(ok, "{said}");
        assert_eq!(there.read("tmux.log").lines().count(), 2);
        // Copied and planned at the top of the run's directory there.
        assert_eq!(
            copy.command,
            "rsync -aR cfg/./a.toml cfg/./m/vp.npy me@box:vibe-rations/a/"
        );
        assert!(there.ssh(plan, &[]).0);
        let dir = there.home.join("vibe-rations/a");
        let ran = there.read("vibe-rations.log");
        assert_eq!(
            ran.lines().collect::<Vec<_>>(),
            [
                format!("{}: run --gpu --out out/a a.toml", dir.display()),
                format!("{}: run --gpu --out out/a a.toml", dir.display()),
                format!("{}: plan a.toml", dir.display()),
            ]
        );
        // tmux's sessions by their whole names, not the start of another's.
        for step in [run, wait, &all[4]] {
            let w = shell_words(&step.command);
            let nested = shell_words(&w.last().unwrap().0);
            assert!(
                w.iter().chain(&nested).any(|(w, _)| w == "=a"),
                "{}",
                step.command
            );
        }
    }

    /// The configuration copied there, wherever it is named from here: under `./`, in full,
    /// or from above; a `~` the shell won't expand is warned of. Model files named `./m/…`
    /// go where the run reads them, and a bundle takes them.
    #[test]
    fn over_ssh_the_configuration_goes_to_the_top_of_the_runs_directory() {
        for (file, copied) in [
            ("./a.toml", "a.toml"),
            ("/home/me/runs/a.toml", "/home/me/runs/./a.toml"),
            ("../a.toml", ".././a.toml"),
        ] {
            let all = steps(json!({ "file": file, "files": ["./m/vp.npy"],
                                    "target": { "kind": "ssh", "host": "me@box" } }));
            let m = if copied == "a.toml" {
                "m/vp.npy".to_string()
            } else {
                copied.replace("a.toml", "m/vp.npy")
            };
            assert_eq!(
                all[1].command,
                format!("rsync -aR {copied} {m} me@box:vibe-rations/a/"),
                "{file}"
            );
            assert_eq!(all[1].warning, None, "{file}");
            let runs: Vec<Vec<String>> = all.iter().flat_map(|s| invocations(&s.command)).collect();
            assert!(
                runs.iter().all(|a| a.last().unwrap() == "a.toml"),
                "{runs:?}"
            );
        }
        let home = steps(json!({ "file": "~/a.toml", "target": { "kind": "ssh" } }));
        let run = home.iter().find(|s| s.group == "run").unwrap();
        assert!(
            run.warning
                .as_ref()
                .unwrap()
                .contains("a quoted ~ isn't expanded"),
            "{run:?}"
        );
        let (text, files) = with_model_files();
        let dotted = text.replace("\"m/", "\"./m/");
        let named: Vec<(String, Vec<u8>)> = files
            .iter()
            .map(|(n, b)| (format!("./{n}"), b.clone()))
            .collect();
        let zip = bundle("./a.toml", &dotted, &named, &Json::Null).unwrap();
        let names: Vec<String> = unzip(&zip).into_iter().map(|e| e.0).collect();
        assert_eq!(
            names,
            [
                "a/a.toml",
                "a/m/vp.npy",
                "a/m/vs.npy",
                "a/m/rho.npy",
                "a/run.sh",
                "a/README.md"
            ]
        );
    }

    /// The run server's steps run without the checkout (run.sh wherever it is unzipped): the
    /// server started as `just remote-up` starts it, its container publishing the port the
    /// run and the tunnel use. Copied into a shell where `id` isn't set, a line that names the
    /// run says so and runs nothing.
    #[test]
    fn the_run_servers_steps_need_no_checkout_and_name_their_run() {
        let there = Machine::new(
            "server",
            &[
                (
                    "docker",
                    "echo \"docker $*\" >> \"$HOME/docker.log\"\n[ \"$1\" = run ]",
                ),
                (
                    "vibe-rations",
                    "echo \"vibe-rations $*\" >> \"$HOME/vibe-rations.log\"",
                ),
            ],
        );
        for threads in [Json::Null, json!(6)] {
            let all = steps(json!({ "target": { "kind": "server", "host": "me@box",
                                                "port": 9000 }, "threads": threads }));
            assert!(
                !all.iter().any(|s| s.command.starts_with("just ")),
                "{all:?}"
            );
            let (ok, said) = there.ssh(&all[0], &[]);
            assert!(ok, "{said}");
            let docker = there.read("docker.log");
            let run = docker.lines().last().unwrap();
            assert!(
                run.starts_with(
                    "docker run -d --name vibe-rations --restart unless-stopped -p \
                                 127.0.0.1:9000:8088 -v vibe-rations:/data "
                ),
                "{run}"
            );
            for s in &all[2..] {
                if s.command.contains("vibe-rations ") {
                    assert!(s.command.contains(" --port 9000 "), "{}", s.command);
                }
            }
            let tunnel = all
                .iter()
                .find(|s| s.command.starts_with("ssh -N"))
                .unwrap();
            assert!(
                tunnel.command.contains(" -L 8089:127.0.0.1:9000 "),
                "{tunnel:?}"
            );
        }
        assert!(
            there
                .read("docker.log")
                .contains("docker start vibe-rations")
        );
        let all = steps(json!({ "target": { "kind": "server", "host": "me@box" } }));
        for s in all.iter().filter(|s| {
            s.command.contains("attach")
                || s.command.contains("fetch")
                || s.command.contains("cancel")
        }) {
            let (ok, said) = there.bash(&s.command, &[]);
            assert!(
                !ok && said.contains("id: the id of the run"),
                "{}: {said}",
                s.command
            );
            let (ok, _) = there.bash(&s.command, &[("id", "run-1-ab")]);
            assert!(ok, "{}", s.command);
        }
        let ran = there.read("vibe-rations.log");
        assert_eq!(ran.lines().count(), 3, "{ran}");
        assert!(ran.lines().all(|l| l.contains(" run-1-ab")), "{ran}");
    }

    /// A gradient's or an inversion's run reads observed traces these steps don't make: said
    /// on every target, and a gradient whose traces weren't named is left out of a script
    /// (over SSH with its wait and fetch), as nothing would be there to read. A synthetic
    /// inversion makes them first.
    #[test]
    fn the_observed_traces_no_step_makes_are_said_and_a_gradient_without_them_left_out() {
        let targets = [
            json!("here"),
            json!("mac"),
            json!("devcontainer"),
            json!({ "kind": "server", "host": "me@box" }),
            json!({ "kind": "ssh", "host": "me@box" }),
        ];
        for target in &targets {
            let run_of = |mode: Json, truth: Option<&str>| -> (Vec<Step>, Step) {
                let all = steps(json!({ "file": "a.toml", "mode": mode, "target": target,
                                        "truth": truth }));
                let run = all.iter().find(|s| s.group == "run").unwrap().clone();
                (all, run)
            };
            let (all, run) = run_of(json!({ "kind": "gradient" }), None);
            let w = run.warning.clone().unwrap_or_default();
            assert!(
                w.contains("Name the observed traces' directory"),
                "{target}: {w}"
            );
            assert!(!run.script, "{target}");
            // Nothing after it in a script either.
            let at = all.iter().position(|s| s.group == "run").unwrap();
            assert!(all[at..].iter().all(|s| !s.script), "{target}: {all:?}");
            let (_, run) = run_of(json!({ "kind": "gradient", "observed": "obs" }), None);
            assert!(run.script, "{target}");
            assert!(
                run.warning
                    .unwrap_or_default()
                    .contains("observed traces in obs"),
                "{target}"
            );
            let (_, run) = run_of(json!({ "kind": "invert" }), None);
            let w = run.warning.unwrap_or_default();
            assert!(
                w.contains("shot-NNN/<component>.npy") && run.script,
                "{target}: {w}"
            );
            let (_, run) = run_of(json!({ "kind": "invert" }), Some("truth.toml"));
            assert!(
                !run.warning.unwrap_or_default().contains("observed traces"),
                "{target}"
            );
            let (_, run) = run_of(json!("run"), None);
            assert!(
                !run.warning.unwrap_or_default().contains("observed"),
                "{target}"
            );
        }
    }

    /// `just in` hands the dev container every word unquoted: any with a space or a quote is
    /// warned of, the file's, the results' and the traces' alike.
    #[test]
    fn the_dev_containers_odd_words_are_warned_of() {
        let warning = |input: Json| -> Option<String> {
            steps(input)
                .into_iter()
                .find(|s| s.group == "run")
                .unwrap()
                .warning
        };
        let input = json!({ "file": "a.toml", "target": "devcontainer", "out": "res dir",
                            "mode": { "kind": "gradient", "observed": "obs all" } });
        let w = warning(input.clone()).unwrap();
        assert!(
            w.contains("`just in` passes words on unquoted: rename res dir, obs all"),
            "{w}"
        );
        let mut here = input.clone();
        here["target"] = json!("here");
        assert!(!warning(here).unwrap_or_default().contains("just in"));
        let plain = json!({ "file": "a.toml", "target": "devcontainer", "out": "res" });
        assert_eq!(warning(plain), None);
    }

    /// A Mac and the dev container run from the checkout's root, where an example is
    /// examples/<file>: named so there, as the checkout has it. The visitor's own file is said
    /// where to go; anywhere else the file is as given.
    #[test]
    fn an_example_is_named_from_the_checkout_on_a_mac_and_in_the_dev_container() {
        let plan_and_run = |input: Json| -> (Step, Step) {
            let all = steps(input);
            let find = |g: &str| all.iter().find(|s| s.group == g).unwrap().clone();
            (find("plan"), find("run"))
        };
        for (target, program) in [("mac", "out/mac/vibe-rations"), ("devcontainer", "just in")] {
            let (plan, run) =
                plan_and_run(json!({ "file": "m.toml", "example": true, "target": target }));
            assert_eq!(plan.command, format!("{program} plan examples/m.toml"));
            assert!(run.command.ends_with(" examples/m.toml"), "{}", run.command);
            assert!(!plan.what.contains("checkout's root"), "{}", plan.what);
            let (plan, run) = plan_and_run(json!({ "file": "m.toml", "target": target }));
            assert_eq!(plan.command, format!("{program} plan m.toml"));
            assert!(run.command.ends_with(" m.toml"), "{}", run.command);
            assert!(
                plan.what.contains(
                    "from the checkout's root: put m.toml there, and the model \
                                    files it names"
                ),
                "{}",
                plan.what
            );
        }
        for target in [
            json!("here"),
            json!({ "kind": "ssh", "host": "me@box" }),
            json!({ "kind": "server", "host": "me@box" }),
        ] {
            let all = steps(json!({ "file": "m.toml", "example": true, "target": target }));
            assert!(
                all.iter().all(|s| !s.command.contains("examples/")),
                "{all:?}"
            );
            assert!(
                all.iter().all(|s| !s.what.contains("checkout's root")),
                "{all:?}"
            );
        }
    }

    /// More memory than the machine has, on its CPU or its GPU, is warned of on the run step.
    #[test]
    fn warns_of_what_the_machine_lacks() {
        let text = format!("{CONFIG}\n[inversion]\nobserved = \"o\"\niterations = 2\n");
        let plan = serde_json::to_value(planned(&text)).unwrap();
        let p: Preview = serde_json::from_value(plan.clone()).unwrap();
        let warning = |mode: Json, target: Json| -> Option<String> {
            steps(json!({ "mode": mode, "target": target, "plan": plan, "threads": 8 }))
                .into_iter()
                .find(|s| s.group == "run")
                .unwrap()
                .warning
        };
        let roomy = json!({ "kind": "here", "ram": 64 * GIB });
        assert_eq!(warning(json!("run"), roomy.clone()), None);
        let small = json!({ "kind": "here", "ram": p.memory.run.peak - 1 });
        assert!(
            warning(json!("run"), small)
                .unwrap()
                .contains("more than the")
        );
        // The gradient's memory, not the run's.
        let between = json!({ "kind": "here", "ram": p.memory.run.peak + 1 });
        assert_eq!(warning(json!("run"), between.clone()), None);
        let w = warning(json!({ "kind": "gradient" }), between).unwrap();
        assert!(w.contains("more than the"), "{w}");
        // The GPU's own memory, as the way chosen takes it there: a gradient holds two
        // solvers' and the strains it correlates, an inversion a shot's gradient at a time.
        let card = |need: u64| json!({ "kind": "ssh", "gpu": "cuda", "gpu_memory": need - 1 });
        let on_card = |mode: Json, need: u64| {
            let short = warning(mode.clone(), card(need)).unwrap_or_default();
            let enough = warning(mode, card(need + 1)).unwrap_or_default();
            (short.contains("on the GPU"), enough.contains("on the GPU"))
        };
        let invert = p.memory.invert.as_ref().unwrap();
        let gradient = json!({ "kind": "gradient" });
        assert!(p.memory.gradient.gpu_device > p.memory.gpu_device);
        assert_eq!(on_card(json!("run"), p.memory.gpu_device), (true, false));
        assert_eq!(
            on_card(gradient.clone(), p.memory.gradient.gpu_device),
            (true, false)
        );
        assert_eq!(
            on_card(json!({ "kind": "invert" }), invert.gpu_device),
            (true, false)
        );
        // Not where the GPU doesn't take it: a Mac's, for a gradient.
        let mac = json!({ "kind": "mac", "gpu": "opencl", "gpu_memory": 1 });
        assert!(!warning(gradient, mac).unwrap().contains("on the GPU"));
        // With the CPU beside the GPU, its gradients are held beside the inversion's, as
        // `invert --cpu` checks.
        let both = invert.reconstruct.as_ref().unwrap().peak + p.memory.gradient.checkpoints.peak;
        let ram = json!({ "kind": "ssh", "gpu": "auto", "ram": both - 1 });
        let beside = json!({ "kind": "invert", "cpu": true });
        let w = warning(beside.clone(), ram.clone()).unwrap();
        assert!(w.contains("with the CPU's gradients beside"), "{w}");
        let roomier = json!({ "kind": "ssh", "gpu": "auto", "ram": both });
        assert!(
            !warning(beside, roomier)
                .unwrap_or_default()
                .contains("more than the")
        );
        // Without --cpu it needs the inversion's own.
        let alone = warning(json!({ "kind": "invert" }), ram).unwrap_or_default();
        assert!(!alone.contains("more than the"), "{alone}");
        let cores = json!({ "kind": "here", "cores": 4 });
        assert!(
            warning(json!("run"), cores)
                .unwrap()
                .contains("8 threads on 4 cores")
        );
        // An inversion's way of rebuilding is its configuration's; a GPU replays checkpoints
        // whatever it says.
        let w = warning(json!({ "kind": "invert", "reconstruct": false }), roomy).unwrap();
        assert!(w.contains("reconstruct = true"), "{w}");
        assert!(invert.reconstructs);
        let w = warning(
            json!({ "kind": "invert" }),
            json!({ "kind": "ssh", "gpu": true }),
        );
        assert!(
            w.unwrap()
                .contains("replay checkpoints, whatever reconstruct says")
        );
        let none = serde_json::to_value(planned(CONFIG)).unwrap();
        let w = steps(json!({ "mode": "invert", "plan": none }))
            .into_iter()
            .find(|s| s.group == "run")
            .unwrap()
            .warning
            .unwrap();
        assert!(w.contains("no [inversion]"), "{w}");
        // One it would refuse says why, and has no time.
        let text = format!("{CONFIG}\n[inversion]\nobserved = \"o\"\nparameters = []\n");
        let refused = planned(&text);
        let invert = Mode::Invert {
            reconstruct: None,
            cpu: false,
        };
        let e = estimate_time(&refused, invert, &profile("workstation").unwrap(), false);
        assert!(e.unwrap_err().to_string().contains("nothing to invert for"));
        let w = steps(json!({ "mode": "invert", "plan": refused }))
            .into_iter()
            .find(|s| s.group == "run")
            .unwrap()
            .warning
            .unwrap();
        assert!(
            w.contains("invert refuses its [inversion]: nothing to invert for"),
            "{w}"
        );
    }

    /// A 2D grid has no room for a surface inside its layers: `gradient --surface` there has
    /// no memory or time, and its step says the run refuses it.
    #[test]
    fn a_surface_the_run_refuses_is_neither_counted_nor_timed() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples/explosion-2d.toml");
        let plan = planned(&std::fs::read_to_string(path).unwrap());
        let g = &plan.memory.gradient;
        assert_eq!(g.surface, None);
        let why = g.surface_refused.clone().unwrap();
        assert!(why.contains("leaves no room"), "{why}");
        let surface = Mode::Gradient(Rebuild::Surface);
        assert_eq!(surface.peak(&plan), None);
        let e = estimate_time(&plan, surface, &profile("workstation").unwrap(), false)
            .unwrap_err()
            .to_string();
        assert!(e.contains(&why), "{e}");
        let w = steps(json!({
            "mode": { "kind": "gradient", "strategy": "surface" },
            "plan": plan,
        }))
        .into_iter()
        .find(|s| s.group == "run")
        .unwrap()
        .warning
        .unwrap();
        assert!(
            w.contains("--surface is refused") && w.contains(&why),
            "{w}"
        );
        // The others are, and a 3D grid's surface too.
        assert!(Mode::Gradient(Rebuild::Reconstruct).peak(&plan).is_some());
        let roomy = planned(CONFIG).memory.gradient;
        assert!(roomy.surface.is_some() && roomy.surface_refused.is_none());
    }

    /// The files in a zip, from its central directory, each checked against its local header
    /// and its CRC: (name, bytes, Unix mode).
    fn unzip(zip: &[u8]) -> Vec<(String, Vec<u8>, u32)> {
        let u16_at = |i: usize| u16::from_le_bytes([zip[i], zip[i + 1]]) as usize;
        let u32_at = |i: usize| u32::from_le_bytes(zip[i..i + 4].try_into().unwrap());
        let end = zip.len() - 22;
        assert_eq!(u32_at(end), 0x06054b50);
        let (count, size, start) = (u16_at(end + 10), u32_at(end + 12), u32_at(end + 16));
        assert_eq!(start as usize + size as usize, end);
        let mut at = start as usize;
        let mut out = Vec::new();
        for _ in 0..count {
            assert_eq!(u32_at(at), 0x02014b50);
            assert_eq!(u16_at(at + 10), 0, "stored");
            let (crc, packed, unpacked) = (u32_at(at + 16), u32_at(at + 20), u32_at(at + 24));
            assert_eq!(packed, unpacked);
            let (n, extra, comment) = (u16_at(at + 28), u16_at(at + 30), u16_at(at + 32));
            let name = String::from_utf8(zip[at + 46..at + 46 + n].to_vec()).unwrap();
            let local = u32_at(at + 42) as usize;
            assert_eq!(u32_at(local), 0x04034b50);
            assert_eq!(zip[local + 4..local + 26], zip[at + 6..at + 28], "{name}");
            let data_at = local + 30 + u16_at(local + 26) + u16_at(local + 28);
            assert_eq!(&zip[local + 30..local + 30 + n], name.as_bytes());
            let data = zip[data_at..data_at + packed as usize].to_vec();
            assert_eq!(crc32(&data), crc, "{name}");
            out.push((name, data, u32_at(at + 38) >> 16));
            at += 46 + n + extra + comment;
        }
        assert_eq!(at, end);
        out
    }

    /// CONFIG with its model in files, and the files.
    fn with_model_files() -> (String, Vec<(String, Vec<u8>)>) {
        let text = CONFIG.replace(
            "[[model.layer]]  # the only layer\ntop = 0.0\nvp = 2400.0\nvs = 1300.0\nrho = 2100.0",
            "[model.files]\nvp = \"m/vp.npy\"\nvs = \"m/vs.npy\"\nrho = \"m/rho.npy\"",
        );
        assert_ne!(text, CONFIG);
        let section = |v: f32| vibe_rations::npy::to_bytes(&[26, 36], &vec![v; 26 * 36]).unwrap();
        let files = vec![
            ("m/vp.npy".to_string(), section(2400.0)),
            ("m/vs.npy".to_string(), section(1300.0)),
            ("m/rho.npy".to_string(), section(2100.0)),
        ];
        (text, files)
    }

    #[test]
    fn a_script_of_the_steps_holds_those_that_belong_in_one() {
        for target in [
            json!("here"),
            json!({ "kind": "server", "host": "me@box" }),
            json!({ "kind": "ssh", "host": "gpu box", "gpu": true }),
            json!("mac"),
        ] {
            let input = json!({ "file": "my run.toml", "target": target, "files": ["m/vp.npy"] });
            let text = script(&input).unwrap();
            let steps: Vec<Step> = serde_json::from_value(commands(&input).unwrap()).unwrap();
            assert!(
                text.starts_with("#!/usr/bin/env bash\n# my run.toml: "),
                "{text}"
            );
            assert!(text.contains("\nset -euo pipefail\n"));
            let lines: Vec<&str> = text.lines().collect();
            for step in &steps {
                // In it as a line of its own, or only in a comment.
                assert_eq!(
                    lines.contains(&step.command.as_str()),
                    step.script,
                    "{target}: {}",
                    step.command
                );
            }
            assert!(steps.iter().any(|s| s.script));
            let status = std::process::Command::new("bash")
                .args(["-n", "-c", &text])
                .status()
                .expect("bash runs");
            assert!(status.success(), "bash can't read\n{text}");
        }
        assert!(script(&json!({ "target": "moon" })).is_err());
    }

    /// A page joins the bundle's pieces with its own model files: the bytes written here hold
    /// none of theirs, and the pieces joined are the bundle.
    #[test]
    fn a_bundles_pieces_leave_the_model_files_to_the_page() {
        let (text, files) = with_model_files();
        let input = json!({ "mode": "run", "target": "here" });
        let pieces = bundle_pieces("a.toml", &text, &files, &input).unwrap();
        let named: Vec<&str> = pieces
            .iter()
            .filter_map(|p| match p {
                Piece::File(n) => Some(n.as_str()),
                Piece::Bytes(_) => None,
            })
            .collect();
        assert_eq!(named, ["m/vp.npy", "m/vs.npy", "m/rho.npy"]);
        let written: usize = pieces
            .iter()
            .map(|p| match p {
                Piece::Bytes(b) => b.len(),
                Piece::File(_) => 0,
            })
            .sum();
        let zip = bundle("a.toml", &text, &files, &input).unwrap();
        let held: usize = files.iter().map(|(_, b)| b.len()).sum();
        assert_eq!(written + held, zip.len());
        assert!(written < 8192, "{written} bytes written");
        assert_eq!(unzip(&zip).len(), 6);
    }

    /// The disk a way of running writes: the run's files once, per shot, with the gradient's
    /// arrays, or the inversion's model alone.
    #[test]
    fn what_each_way_writes() {
        let plan = vibe_rations::memory::preview(
            &Config::from_toml(CONFIG).unwrap(),
            vibe_rations::model::Files::Memory(&[]),
        )
        .unwrap();
        let (run, model) = (plan.disk.total, plan.disk.model);
        assert!(run > 0 && model > 0);
        let w = |mode| written(&plan, mode);
        assert_eq!(
            w(Mode::Run),
            Written {
                total: run,
                runs: 1,
                model: false
            }
        );
        let shots = w(Mode::Shots);
        assert_eq!(
            (shots.total, shots.runs),
            (run * plan.sources as u64, plan.sources)
        );
        assert_eq!(w(Mode::Gradient(Rebuild::Reconstruct)).total, run + model);
        assert_eq!(
            w(Mode::Invert {
                reconstruct: None,
                cpu: false
            }),
            Written {
                total: model,
                runs: 0,
                model: true
            }
        );
    }

    /// Eight bytes a step, as one at a time: any length, any start.
    #[test]
    fn checks_files_as_zip_does() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        assert_eq!(crc32(b""), 0);
        let bytewise = |bytes: &[u8]| {
            !bytes.iter().fold(!0u32, |mut c, &b| {
                c ^= b as u32;
                for _ in 0..8 {
                    c = if c & 1 == 1 {
                        0xEDB8_8320 ^ (c >> 1)
                    } else {
                        c >> 1
                    };
                }
                c
            })
        };
        let bytes: Vec<u8> = (0..1000u32)
            .map(|i| (i.wrapping_mul(2654435761) >> 13) as u8)
            .collect();
        for (from, to) in [(0, 1000), (3, 1000), (1, 8), (0, 7), (5, 21), (999, 1000)] {
            assert_eq!(
                crc32(&bytes[from..to]),
                bytewise(&bytes[from..to]),
                "{from}..{to}"
            );
        }
    }

    #[test]
    fn bundles_a_run_to_take_away() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        let (text, files) = with_model_files();
        let input = json!({ "mode": "run", "target": { "kind": "ssh", "host": "me@box" },
                            "threads": 4, "profile": "workstation" });
        let zip = bundle("my run.toml", &text, &files, &input).unwrap();
        // The same files make the same bytes.
        assert_eq!(zip, bundle("my run.toml", &text, &files, &input).unwrap());
        let entries = unzip(&zip);
        let names: Vec<&str> = entries.iter().map(|(n, _, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "my-run/my run.toml",
                "my-run/m/vp.npy",
                "my-run/m/vs.npy",
                "my-run/m/rho.npy",
                "my-run/run.sh",
                "my-run/README.md"
            ]
        );
        assert_eq!(entries[0].1, text.as_bytes());
        assert_eq!(entries[1].1, files[0].1);
        let modes: Vec<u32> = entries.iter().map(|e| e.2).collect();
        assert_eq!(
            modes,
            [0o100644, 0o100644, 0o100644, 0o100644, 0o100755, 0o100644]
        );

        // run.sh: the script's steps, the rest as comments, and bash reads it.
        let script = String::from_utf8(entries[4].1.clone()).unwrap();
        assert!(script.starts_with("#!/usr/bin/env bash\n"));
        assert!(
            script.contains("\nset -euo pipefail\ncd \"$(dirname \"$0\")\"\n"),
            "{script}"
        );
        let all = steps(json!({ "file": "my run.toml", "mode": "run", "threads": 4,
                                "target": { "kind": "ssh", "host": "me@box" },
                                "files": ["m/vp.npy", "m/vs.npy", "m/rho.npy"] }));
        for s in &all {
            let as_line = format!("\n{}\n", s.command);
            assert_eq!(script.contains(&as_line), s.script, "{}", s.command);
        }
        assert!(script.contains("rsync -aR 'my run.toml' m/vp.npy m/vs.npy m/rho.npy me@box:"));
        assert!(script.contains("# By hand, not here: ssh -t me@box tmux attach -t =my-run\n"));
        let dir = std::env::temp_dir().join(format!("vibe-rations-bundle-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("run.sh");
        std::fs::write(&path, &script).unwrap();
        let bash = std::process::Command::new("bash")
            .arg("-n")
            .arg(&path)
            .status()
            .unwrap();
        // And unzip, where there is one, finds nothing wrong.
        let archive = dir.join("bundle.zip");
        std::fs::write(&archive, &zip).unwrap();
        let unzip = std::process::Command::new("unzip")
            .arg("-tq")
            .arg(&archive)
            .output();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(bash.success(), "{script}");
        if let Ok(o) = unzip {
            assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stdout));
        }

        // README.md: how to run it, its plan, what it writes, how long it takes.
        let readme = String::from_utf8(entries[5].1.clone()).unwrap();
        let p = vibe_rations::memory::preview(
            &Config::from_toml(&text).unwrap(),
            vibe_rations::model::Files::Memory(&files),
        )
        .unwrap();
        assert!(readme.contains(&p.summary(None)), "{readme}");
        assert!(readme.contains(&format!(
            "| **total** | **{}** |",
            vibe_rations::memory::human(p.disk.total)
        )));
        assert!(readme.contains("    bash run.sh\n"));
        assert!(readme.contains("## How long\n\n"), "{readme}");
        assert!(readme.contains("Workstation CPU"), "{readme}");
        assert!(
            readme.contains("That is a forward run's work ("),
            "{readme}"
        );
        assert!(readme.contains("- `m/rho.npy`: "));
    }

    /// For a Mac or the dev container the steps use the checkout: run.sh runs from its root,
    /// naming the files inside the bundle, an example's too (not the checkout's examples/).
    #[test]
    fn bundles_for_the_checkout_and_refuses_what_it_cannot_hold() {
        let (text, files) = with_model_files();
        let input = json!({ "target": "mac", "example": true });
        let zip = bundle("a.toml", &text, &files, &input).unwrap();
        let entries = unzip(&zip);
        let script = String::from_utf8(entries[4].1.clone()).unwrap();
        assert!(
            script.contains("cd \"$(dirname \"$0\")/..\"\n[ -f Justfile ]"),
            "{script}"
        );
        assert!(
            script.contains("\ncaffeinate -i out/mac/vibe-rations run a/a.toml\n"),
            "{script}"
        );
        let readme = String::from_utf8(entries[5].1.clone()).unwrap();
        assert!(readme.contains("    bash a/run.sh\n"), "{readme}");
        // A model file missing, outside, or not what the configuration needs.
        let e = format!(
            "{:#}",
            bundle("a.toml", &text, &files[..2], &Json::Null).unwrap_err()
        );
        assert!(e.contains("m/rho.npy wasn't given"), "{e}");
        let outside = text.replace("\"m/vp.npy\"", "\"../vp.npy\"");
        let mut moved = files.clone();
        moved[0].0 = "../vp.npy".into();
        let e = format!(
            "{:#}",
            bundle("a.toml", &outside, &moved, &Json::Null).unwrap_err()
        );
        assert!(e.contains("outside"), "{e}");
        let mut short = files.clone();
        short[2].1.truncate(200);
        assert!(bundle("a.toml", &text, &short, &Json::Null).is_err());
        assert!(bundle("../a.toml", &text, &files, &Json::Null).is_err());
        assert!(bundle("/a.toml", &text, &files, &Json::Null).is_err());
        // Without model files: the configuration, run.sh and the README.
        let input = json!({ "mode": "invert", "profile": "gpu" });
        let zip = bundle("b.toml", CONFIG, &[], &input).unwrap();
        let entries = unzip(&zip);
        let names: Vec<&str> = entries.iter().map(|e| e.0.as_str()).collect();
        assert_eq!(names, ["b/b.toml", "b/run.sh", "b/README.md"]);
        // An inversion without [inversion]: warned of, and no time.
        let readme = String::from_utf8(entries[2].1.clone()).unwrap();
        assert!(
            readme.contains("no [inversion]") && !readme.contains("How long"),
            "{readme}"
        );
    }

    /// Editing the inversion leaves the forward part as it was, wherever `[inversion]` sits and
    /// whatever it holds; editing the run changes it.
    #[test]
    fn the_forward_part_leaves_out_the_inversion() {
        assert_eq!(forward_part(CONFIG).unwrap(), CONFIG);
        let fwi = edited(json!([
            { "path": "inversion.observed", "value": "observed" },
            { "path": "inversion.iterations", "value": 3 },
        ]));
        assert_ne!(fwi, CONFIG);
        assert_eq!(forward_part(&fwi).unwrap(), CONFIG);
        let staged = format!(
            "{fwi}\n[[inversion.stage]]  # low frequencies first\nmax_frequency = 8.0\n\
             iterations = 2\n"
        );
        assert_eq!(forward_part(&staged).unwrap(), CONFIG);
        // In the middle, with a comment of its own.
        let middle = CONFIG.replace(
            "[[source]]",
            "# What to invert.\n[inversion]\nobserved = \"o\"\n\n[[source]]",
        );
        assert_eq!(forward_part(&middle).unwrap(), CONFIG);
        assert!(Config::from_toml(&middle).unwrap().inversion.is_some());
        // An edit to the run shows.
        let run = edit(
            &fwi,
            &json!([{ "path": "grid.points", "value": [40, 32, 26] }]),
        )
        .unwrap();
        assert_ne!(forward_part(&run).unwrap(), forward_part(&fwi).unwrap());
        assert!(forward_part("points = [1").is_err());
    }

    /// Revert takes back the run's edits and keeps the inversion's: the result is the set-up
    /// run with the edited text's `[inversion]`, wherever either sits, stages and all.
    #[test]
    fn the_inversion_of_one_configuration_goes_into_another() {
        let loaded = edited(json!([
            { "path": "inversion.observed", "value": "observed" },
            { "path": "inversion.iterations", "value": 10 },
        ]));
        let staged = format!(
            "{}\n[[inversion.stage]]  # low frequencies first\nmax_frequency = 8.0\n\
             iterations = 2\n",
            edit(
                &loaded,
                &json!([{ "path": "inversion.iterations", "value": null }])
            )
            .unwrap()
        );
        // The run edited as well, then reverted.
        let editing = edit(
            &staged,
            &json!([{ "path": "grid.points", "value": [40, 32, 26] }]),
        )
        .unwrap();
        let reverted = with_inversion_of(&loaded, &editing).unwrap();
        assert_eq!(
            forward_part(&reverted).unwrap(),
            forward_part(&loaded).unwrap()
        );
        assert_eq!(reverted, staged);
        let config = Config::from_toml(&reverted).unwrap();
        assert_eq!(config.inversion.unwrap().stages().unwrap().len(), 1);
        // The inversion where the set-up text had none goes at the end, whole.
        let added = with_inversion_of(CONFIG, &editing).unwrap();
        assert_eq!(forward_part(&added).unwrap(), CONFIG);
        assert!(added.starts_with(CONFIG), "{added}");
        assert!(added.ends_with("iterations = 2\n"), "{added}");
        // In the middle of the set-up text: it stays there.
        let middle = CONFIG.replace(
            "[[source]]",
            "# What to invert.\n[inversion]\nobserved = \"o\"\n\n[[source]]",
        );
        let kept = with_inversion_of(&middle, &middle.replace("\"o\"", "\"p\"")).unwrap();
        assert_eq!(kept, middle.replace("\"o\"", "\"p\""));
        // An edited text without one leaves none.
        assert_eq!(with_inversion_of(&staged, CONFIG).unwrap(), CONFIG);
        assert!(with_inversion_of(CONFIG, "points = [1").is_err());
    }

    /// On a 2D grid the true sphere is sized and placed by x and z alone, on y = 0: y's one
    /// node, with no layers, once made its radius the smallest allowed, twice the spacing.
    #[test]
    fn a_2d_grid_gets_a_true_sphere_of_its_own_size() {
        let text = CONFIG
            .replace("[36, 32, 26]", "[201, 1, 101]")
            .replace("[110.0, 155.0, 30.0]", "[110.0, 0.0, 30.0]")
            .replace(", 120.0, 0.0]", ", 0.0, 0.0]");
        let (_, truth) = synthetic(&text, &default_truth(&text).unwrap(), "observed").unwrap();
        let truth = Config::from_toml(&truth).unwrap();
        let sphere = &truth.model.spheres[0];
        // Within the layers, 8 nodes: x over 80–1920 m, z from 3 nodes below the source (60 m)
        // to 920 m; the radius is the smaller of a sixth of x's and a quarter of z's.
        let (x, z) = ((1920.0 - 80.0) / 6.0, (920.0 - 60.0) / 4.0);
        assert_eq!(sphere.radius, f64::min(x, z), "{sphere:?}");
        assert_eq!(sphere.radius, 215.0);
        assert_eq!(sphere.center, [1000.0, 0.0, 490.0]);
        // On the grid's plane: the true model is faster 200 m either side of its centre.
        let grid = vibe_rations::simulation::Simulation::grid(&truth).unwrap();
        let model =
            vibe_rations::model::Model::from_config(grid, &truth.model, Path::new(".")).unwrap();
        let vs = |i: usize| {
            model.values(vibe_rations::config::Parameter::Vs)[grid.interior_idx(i, 0, 49)]
        };
        assert_eq!(
            [vs(80), vs(100), vs(120), vs(10)],
            [1430.0, 1430.0, 1430.0, 1300.0]
        );
    }

    /// Where the model attenuates, the true sphere loses as the rock at its centre does: an
    /// inversion holds the start's quality factors, so a sphere that lost nothing would put a
    /// difference in the observed traces that no change of vp, vs or ρ can make. A rock that
    /// loses nothing gives a sphere that loses nothing.
    #[test]
    fn a_true_sphere_loses_as_its_rock_does() {
        let sphere = |text: &str| {
            let (_, truth) = synthetic(text, &default_truth(text).unwrap(), "observed").unwrap();
            let sphere = Config::from_toml(&truth).unwrap().model.spheres[0].clone();
            (sphere.qp, sphere.qs)
        };
        assert_eq!(sphere(CONFIG), (None, None));
        // Its rock is the first layer, not the one below the absorbing layers.
        let layers = |first: &str| {
            CONFIG.replace(
                "rho = 2100.0\n",
                &format!(
                    "rho = 2100.0\n{first}\n[[model.layer]]\ntop = 200.0\nvp = 3000.0\n\
                     vs = 1700.0\nrho = 2300.0\nqp = 150.0\nqs = 70.0\n"
                ),
            )
        };
        assert_eq!(
            sphere(&layers("qp = 80.0\nqs = 40.0\n")),
            (Some(80.0), Some(40.0))
        );
        assert_eq!(sphere(&layers("qs = 40.0\n")), (None, Some(40.0)));
    }

    /// The true sphere is a tenth faster than what is at its centre and loses as that does, a
    /// sphere of the start's included, the last that holds the centre (later ones are filled
    /// over earlier ones). Add a sphere puts one in the middle, where the true one often sits:
    /// given the layer's speeds and quality factors there, the true model differed from the
    /// start in what it loses, which an inversion holds, and hardly in speed.
    #[test]
    fn a_true_sphere_takes_what_is_at_its_centre() {
        let lossy = CONFIG.replace("rho = 2100.0\n", "rho = 2100.0\nqp = 80.0\nqs = 40.0\n");
        let truth = |spheres: &[([f64; 3], f64)]| {
            let mut text = lossy.clone();
            for (i, (center, vp)) in spheres.iter().enumerate() {
                let q = 50.0 - 10.0 * i as f64;
                text = text.replace(
                    "\n[[source]]",
                    &format!(
                        "\n[[model.sphere]]\ncenter = {center:?}\nradius = 40.0\nvp = {vp:?}\n\
                         vs = 1100.0\nrho = 1900.0\nqp = {q:?}\nqs = 25.0\n\n[[source]]"
                    ),
                );
            }
            let (_, truth) = synthetic(&text, &default_truth(&text).unwrap(), "observed").unwrap();
            let s = Config::from_toml(&truth).unwrap().model.spheres;
            assert_eq!(s.len(), spheres.len() + 1);
            let s = s.last().unwrap().clone();
            (s.center, s.vp, s.vs, s.rho, s.qp, s.qs)
        };
        let (center, ..) = truth(&[]);
        assert_eq!(
            truth(&[]),
            (center, 2640.0, 1430.0, 2100.0, Some(80.0), Some(40.0))
        );
        // A sphere of the start's about its centre, then a second over the first.
        assert_eq!(
            truth(&[(center, 2000.0)]),
            (center, 2200.0, 1210.0, 1900.0, Some(50.0), Some(25.0))
        );
        let beside = [center[0] + 20.0, center[1], center[2]];
        assert_eq!(
            truth(&[(center, 2000.0), (beside, 1800.0)]),
            (center, 1980.0, 1210.0, 1900.0, Some(40.0), Some(25.0))
        );
        // One that doesn't reach its centre leaves the layer's.
        let away = [center[0] + 60.0, center[1], center[2]];
        assert_eq!(
            truth(&[(away, 2000.0)]),
            (center, 2640.0, 1430.0, 2100.0, Some(80.0), Some(40.0))
        );
    }

    #[test]
    fn makes_a_true_model_and_the_synthetic_pair() {
        let truth = default_truth(CONFIG).unwrap();
        assert!(
            truth.contains("[[model.layer]]  # the only layer"),
            "{truth}"
        );
        assert!(truth.contains("[[model.sphere]]"), "{truth}");
        let (start, true_text) = synthetic(CONFIG, &truth, "test-observed").unwrap();
        let s = Config::from_toml(&start).unwrap();
        let t = Config::from_toml(&true_text).unwrap();
        assert_eq!(s.model.spheres.len(), 0);
        assert_eq!(t.model.spheres.len(), 1);
        assert_eq!(t.model.spheres[0].vs, 1430.0);
        // Below the source (at 30 m) and clear of it, above the bottom layer (from 170 m).
        let sphere = &t.model.spheres[0];
        assert!(sphere.center[2] - sphere.radius >= 50.0, "{sphere:?}");
        assert!(sphere.center[2] + sphere.radius <= 170.0, "{sphere:?}");
        assert!(t.inversion.is_none());
        assert_eq!(t.output.dir, Path::new("test-observed"));
        // The true model where the start has its own.
        let at = |k: &str| true_text.find(k).unwrap();
        assert!(at("[boundary]") < at("[[model.layer]]"), "{true_text}");
        assert!(at("[[model.sphere]]") < at("[[source]]"), "{true_text}");
        let i = s.inversion.unwrap();
        assert_eq!(i.observed, Path::new("test-observed"));
        // The same operator for both, set for the faster model.
        assert!(s.time.dt.is_some() && s.time.dt == t.time.dt && s.time.courant.is_none());
        assert_eq!(s.boundary.pml_vp_max, Some(2640.0));
        assert_eq!(t.boundary.pml_vp_max, s.boundary.pml_vp_max);
        assert!(s.scheme.optimised_for.is_some());
        assert_eq!(s.scheme.optimised_for, t.scheme.optimised_for);
        // The start's own [inversion] stays.
        let with = edit(
            CONFIG,
            &json!([
                { "path": "inversion.observed", "value": "x" },
                { "path": "inversion.iterations", "value": 2 },
            ]),
        )
        .unwrap();
        let (start, _) = synthetic(&with, &truth, "obs").unwrap();
        let i = Config::from_toml(&start).unwrap().inversion.unwrap();
        assert_eq!((i.iterations, i.observed.to_str()), (Some(2), Some("obs")));
        assert!(synthetic(CONFIG, "[grid]\npoints = [1, 2, 3]", "obs").is_err());
        // The truth's model alone, as the page shows it, makes the same pair again.
        let shown = model_of(&true_text).unwrap();
        assert!(
            shown.contains("[[model.layer]]  # the only layer"),
            "{shown}"
        );
        assert!(!shown.contains("[grid]") && shown.contains("[[model.sphere]]"));
        assert_eq!(
            synthetic(CONFIG, &shown, "test-observed").unwrap().1,
            true_text
        );
    }

    /// The configurations in `examples/` (not the Marmousi2 studies under it), by name.
    fn examples() -> Vec<(String, String)> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../examples");
        let mut out: Vec<(String, String)> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "toml"))
            .map(|p| {
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                (name, std::fs::read_to_string(&p).unwrap())
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn describes_a_configuration_from_its_first_comments() {
        let text = "# An explosion under a free surface,\n# in 2D.\n#\n# Look for: the P wave\n\
                    # and the S wave behind it.\n#\n#   just run it.toml\n\n# Not this.\n\
                    [grid]\n";
        assert_eq!(
            describe(text),
            json!({
                "about": "An explosion under a free surface, in 2D.",
                "look_for": "the P wave and the S wave behind it.",
            })
        );
        // A command line ends a paragraph, and is in none.
        let text = "# About it.\n#   just run it.toml\n# Look for: waves.\n";
        assert_eq!(
            describe(text),
            json!({ "about": "About it.", "look_for": "waves." })
        );
        assert_eq!(
            describe("[grid]\n"),
            json!({ "about": "", "look_for": null })
        );
        assert_eq!(
            describe("# Only this."),
            json!({ "about": "Only this.", "look_for": null })
        );
    }

    /// Every example says what it is and what to look for, as the page shows it.
    #[test]
    fn every_example_says_what_to_look_for() {
        for (name, text) in examples() {
            let d = describe(&text);
            assert!(d["about"].as_str().unwrap().len() > 40, "{name}: {d}");
            let look = d["look_for"]
                .as_str()
                .unwrap_or_else(|| panic!("{name} has no Look for: {d}"));
            assert!(look.len() > 40 && !look.contains('#'), "{name}: {look}");
        }
    }

    /// The snapshots, as the page starts from them: where each looks, as metres and as the
    /// node a run takes.
    #[test]
    fn reads_the_snapshots() {
        let examples: std::collections::HashMap<_, _> = examples().into_iter().collect();
        let layered = settings(&examples["layered.toml"]).unwrap();
        assert_eq!(
            layered["snapshots"],
            json!([
                { "field": "vz", "plane": "xy", "at": 0.0, "index": 0, "interval": 0.25,
                  "formats": ["png"], "clip": null },
                { "field": "vz", "plane": "xz", "at": 1600.0, "index": 64, "interval": 0.25,
                  "formats": ["png"], "clip": null },
            ])
        );
        let flat = settings(&examples["explosion-2d.toml"]).unwrap();
        assert_eq!(flat["snapshots"][0]["plane"], "xz");
        assert_eq!(flat["snapshots"][0]["index"], 0);
        // None; a volume, and a plane off the grid, have no node.
        assert_eq!(settings(CONFIG).unwrap()["snapshots"], json!([]));
        let more = format!(
            "{CONFIG}\n[[snapshot]]\nfield = \"p\"\nplane = \"volume\"\ninterval = 0.1\n\
             formats = [\"npy\"]\n\n[[snapshot]]\nfield = \"vx\"\nplane = \"yz\"\n\
             at = 1000.0\ninterval = 0.1\nclip = 2e-6\n"
        );
        let s = &settings(&more).unwrap()["snapshots"];
        assert_eq!(s[0]["plane"], "volume");
        assert!(s[0]["index"].is_null());
        assert_eq!(s[0]["formats"], json!(["npy"]));
        assert_eq!(s[1]["at"], 1000.0);
        assert!(s[1]["index"].is_null(), "36 nodes of 10 m end at 350 m");
        assert_eq!(s[1]["clip"], 2e-6);
    }

    /// Every y position a configuration gives: sources, receivers, sphere centres.
    fn ys(c: &Config) -> Vec<f64> {
        let mut ys: Vec<f64> = c.sources.iter().map(|s| s.position[1]).collect();
        ys.extend(c.receivers.lines.iter().flat_map(|l| [l.from[1], l.to[1]]));
        ys.extend(c.receivers.points.iter().map(|p| p.position[1]));
        ys.extend(c.model.spheres.iter().map(|s| s.center[1]));
        ys
    }

    /// Every example in 2D is a configuration that sets up its grid, with every y at 0 and
    /// its snapshots on the x–z plane through it; those that need no model files set up and
    /// run a step without warnings.
    #[test]
    fn every_example_goes_2d() {
        use vibe_rations::config::PlaneKind;
        use vibe_rations::simulation::Simulation;
        let examples = examples();
        assert!(examples.len() >= 8, "{examples:?}");
        for (name, text) in examples {
            let flat = to_2d(&text).unwrap();
            let c = Config::from_toml(&flat).unwrap_or_else(|e| panic!("{name}: {e:#}\n{flat}"));
            let g = Simulation::grid(&c).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            assert!(g.is_2d(), "{name}");
            let before = Config::from_toml(&text).unwrap();
            assert_eq!(
                [c.grid.points[0], c.grid.points[2]],
                [before.grid.points[0], before.grid.points[2]],
                "{name}"
            );
            assert!(ys(&c).iter().all(|&y| y == 0.0), "{name}: {:?}", ys(&c));
            assert_eq!(c.snapshots.len(), before.snapshots.len(), "{name}");
            for s in &c.snapshots {
                assert!(s.plane == PlaneKind::Xz && s.at == 0.0, "{name}: {s:?}");
            }
            // Comments are kept: every comment line of the original is still there.
            for line in text.lines().filter(|l| l.starts_with('#')) {
                assert!(flat.contains(line), "{name} lost {line:?}");
            }
            if c.model.files.is_none() {
                let mut sim =
                    Simulation::new(&c, Path::new(".")).unwrap_or_else(|e| panic!("{name}: {e:#}"));
                assert!(
                    sim.info.warnings.is_empty(),
                    "{name}: {:?}",
                    sim.info.warnings
                );
                sim.advance();
            }
        }
    }

    /// 2D and back: the explosion, whose y positions are its grid's middle, comes back as
    /// it was, byte for byte; one that is 2D or 3D already is left as it is.
    #[test]
    fn goes_2d_and_back_keeping_the_text() {
        let examples: std::collections::HashMap<_, _> = examples().into_iter().collect();
        let explosion = &examples["explosion.toml"];
        let flat = to_2d(explosion).unwrap();
        assert_ne!(&flat, explosion);
        assert!(
            flat.contains("points = [101, 1, 67]  # nodes along x, y and z"),
            "{flat}"
        );
        assert!(flat.contains("position = [600.0, 0.0, 300.0]"), "{flat}");
        assert!(flat.contains("from = [180.0, 0.0, 0.0]"), "{flat}");
        assert_eq!(&to_3d(&flat, 101).unwrap(), explosion);
        // Already 2D, or already 3D: unchanged.
        let explosion_2d = &examples["explosion-2d.toml"];
        assert_eq!(&to_2d(explosion_2d).unwrap(), explosion_2d);
        assert_eq!(&to_3d(explosion, 41).unwrap(), explosion);
        assert_eq!(to_2d(&flat).unwrap(), flat);
        // An xy snapshot (layered.toml's surface) can't come back: it is on the x–z plane now,
        // through the new middle.
        let layered = &examples["layered.toml"];
        let round = to_3d(&to_2d(layered).unwrap(), 129).unwrap();
        let c = Config::from_toml(&round).unwrap();
        assert_eq!(c.grid.points, [129, 129, 81]);
        // The [scheme] that turned the transform off in 2D goes with it.
        assert!(c.scheme.remove_time_dispersion, "{round}");
        assert!(!round.contains("[scheme]"), "{round}");
        assert!(c.snapshots.iter().all(|s| s.at == 1600.0), "{round}");
        let comments = |t: &str| {
            t.lines()
                .filter(|l| l.trim_start().starts_with('#'))
                .count()
        };
        assert_eq!(comments(&round), comments(layered));
    }

    /// A 2D configuration in 3D: ny nodes across y, everything in the middle of them, the
    /// x–z snapshots too, and it sets up cleanly.
    #[test]
    fn goes_3d_around_the_middle() {
        use vibe_rations::simulation::Simulation;
        let examples: std::collections::HashMap<_, _> = examples().into_iter().collect();
        let text = to_3d(&examples["explosion-2d.toml"], 67).unwrap();
        let c = Config::from_toml(&text).unwrap();
        assert_eq!(c.grid.points, [101, 67, 67]);
        // (67 - 1) / 2 nodes of 12 m.
        assert!(ys(&c).iter().all(|&y| y == 396.0), "{:?}", ys(&c));
        assert_eq!(c.snapshots[0].at, 396.0);
        assert!(
            text.contains("# The whole x–z plane every 50 ms."),
            "{text}"
        );
        // Its own `remove_time_dispersion = false` stays.
        assert!(!c.scheme.remove_time_dispersion, "{text}");
        let sim = Simulation::new(&c, Path::new(".")).unwrap();
        assert!(sim.info.warnings.is_empty(), "{:?}", sim.info.warnings);
        // A snapshot with no `at` gets one; spacing per axis takes y's; spheres and points
        // move too; an array of inline tables is edited like headers.
        let inline = r#"
source = [{ position = [100.0, 0.0, 50.0], explosion = 1.0, wavelet = { kind = "ricker", frequency = 10.0 } }]
[grid]
points = [30, 1, 20]
spacing = [10.0, 5.0, 10.0]
[time]
duration = 0.1
[boundary]
pml_width = 4
[[model.layer]]
top = 0.0
vp = 2000.0
vs = 1000.0
rho = 2000.0
[[model.sphere]]
center = [150.0, 0.0, 100.0]  # the centre
radius = 30.0
vp = 2200.0
vs = 1100.0
rho = 2000.0
[[receivers.point]]
position = [120.0, 0.0, 0.0]
[[snapshot]]
field = "vz"
plane = "xz"
interval = 0.01
"#;
        let text = to_3d(inline, 21).unwrap();
        let c = Config::from_toml(&text).unwrap();
        assert_eq!(c.grid.points, [30, 21, 20]);
        assert!(ys(&c).iter().all(|&y| y == 50.0), "{text}");
        assert_eq!(c.snapshots[0].at, 50.0);
        assert!(
            text.contains("center = [150.0, 50.0, 100.0]  # the centre"),
            "{text}"
        );
        // And back, the `at` it gained kept, and the transform off, saying why; then 3D again
        // without that.
        let at = inline.replace("interval = 0.01", "interval = 0.01\nat = 0.0");
        let flat = to_2d(&text).unwrap();
        assert_eq!(
            flat,
            at.replace(
                "duration = 0.1\n",
                &format!(
                    "duration = 0.1\n\n[scheme]\nremove_time_dispersion = false{NO_TRANSFORM_IN_2D}\n"
                )
            )
        );
        assert_eq!(to_3d(&flat, 21).unwrap(), text);
        // Too few nodes for a 3D grid: 8 at least, and here the layers' 4 each side with 9
        // between them.
        let c = Config::from_toml(&to_3d(inline, 4).unwrap()).unwrap();
        assert_eq!(c.grid.points, [30, 17, 20]);
        assert!(ys(&c).iter().all(|&y| y == 40.0), "{:?}", ys(&c));
        let no_layers = inline.replace("pml_width = 4", "pml_width = 0");
        let c = Config::from_toml(&to_3d(&no_layers, 2).unwrap()).unwrap();
        assert_eq!(c.grid.points, [30, 9, 20]);
    }

    /// However few nodes across y it is asked for, a 2D grid goes 3D as one that sets up, the
    /// sources and receivers clear of the layers: a shallow 2D explosion's nodes along z (30,
    /// what the page asks for when it knows no better) once left none between y's layers.
    #[test]
    fn goes_3d_with_room_between_the_layers() {
        use vibe_rations::simulation::Simulation;
        let examples: std::collections::HashMap<_, _> = examples().into_iter().collect();
        let shallow = edit(
            &examples["explosion-2d.toml"],
            &json!([
                { "path": "grid.points", "value": [101, 1, 30] },
                { "path": "source.0.position", "value": [600.0, 0.0, 100.0] },
            ]),
        )
        .unwrap();
        let flat = Simulation::new(&Config::from_toml(&shallow).unwrap(), Path::new(".")).unwrap();
        // The line's end receivers are next to the side layers along x, in 2D too.
        let next_to_layers = flat.receivers_next_to_layers();
        for ny in [0, 8, 20, 30] {
            let text = to_3d(&shallow, ny).unwrap();
            let c = Config::from_toml(&text).unwrap();
            // 15-node layers each side, and 9 between them.
            assert_eq!(c.grid.points, [101, 39, 30], "{ny}");
            let sim = Simulation::new(&c, Path::new(".")).unwrap_or_else(|e| panic!("{ny}: {e:#}"));
            assert!(
                sim.info.warnings.is_empty(),
                "{ny}: {:?}",
                sim.info.warnings
            );
            assert_eq!(sim.receivers_next_to_layers(), next_to_layers, "{ny}");
        }
        assert_eq!(
            Config::from_toml(&to_3d(&shallow, 50).unwrap())
                .unwrap()
                .grid
                .points,
            [101, 50, 30]
        );
    }

    /// The true model follows the 2D switch: its sphere goes where the configuration's
    /// sources and receivers go, to y = 0 in 2D and the middle across y back in 3D, comments
    /// kept. Left at y = 155 m, the 2D inversion's true model was its start, and its gradient
    /// nothing.
    #[test]
    fn the_true_model_follows_the_2d_switch() {
        let truth = default_truth(CONFIG).unwrap();
        assert!(truth.contains("center = [175.0, 155.0, 115.0]"), "{truth}");
        let flat = to_2d(CONFIG).unwrap();
        let moved = truth_across(&truth, &flat).unwrap();
        assert!(moved.contains("center = [175.0, 0.0, 115.0]"), "{moved}");
        assert!(moved.starts_with("# The true model: "), "{moved}");
        // On the 2D grid's one plane the true model is faster than the start at the sphere's
        // centre; left where it was, it is the start.
        let vs_at_the_centre = |truth: &str| {
            let (_, c) = synthetic(&flat, truth, "observed").unwrap();
            let c = Config::from_toml(&c).unwrap();
            let grid = vibe_rations::simulation::Simulation::grid(&c).unwrap();
            let model =
                vibe_rations::model::Model::from_config(grid, &c.model, Path::new(".")).unwrap();
            model.values(vibe_rations::config::Parameter::Vs)[grid.interior_idx(17, 0, 11)]
        };
        assert_eq!(vs_at_the_centre(&truth), 1300.0);
        assert_eq!(vs_at_the_centre(&moved), 1430.0);
        // Back in 3D, 32 nodes across y: the middle, 155 m, as it was.
        let back = to_3d(&flat, 32).unwrap();
        assert_eq!(truth_across(&moved, &back).unwrap(), truth);
        // A centre that isn't three numbers stays as it is; a truth without a model is refused.
        let odd = "[[model.sphere]]\ncenter = [1.0, 2.0]\n";
        assert_eq!(truth_across(odd, &flat).unwrap(), odd);
        assert!(truth_across("radius = 3", &flat).is_err());
        assert!(truth_across(&truth, "points = [1").is_err());
    }

    /// A 3D configuration with the time-dispersion transform, the default, goes 2D without it:
    /// a 2D trace's tail never ends, and un-warped at the record's end it spoilt the last
    /// tenth of `layered.toml`'s 2.5 s (2–6% of the peak, 30% of a trace's own, against a
    /// reference at a tenth of the stability limit). Without it, at the 0.3 that follows, the
    /// traces are within 3·10⁻⁴ of the reference's peak.
    #[test]
    fn goes_2d_without_the_time_dispersion_transform() {
        use vibe_rations::simulation::Simulation;
        let examples: std::collections::HashMap<_, _> = examples().into_iter().collect();
        let layered = &examples["layered.toml"];
        let flat = to_2d(layered).unwrap();
        let c = Config::from_toml(&flat).unwrap();
        assert!(!c.scheme.remove_time_dispersion, "{flat}");
        let run = |c: &Config| {
            let mut sim = Simulation::new(c, Path::new(".")).unwrap();
            sim.run(None, false).unwrap();
            sim
        };
        let fine = edit(&flat, &json!([{ "path": "time.courant", "value": 0.1 }])).unwrap();
        let reference = run(&Config::from_toml(&fine).unwrap());
        let coarse = run(&c);
        let (t, tr) = (coarse.sample_times(), reference.sample_times());
        let r = &coarse.receivers;
        for (k, component) in r.components.iter().enumerate() {
            let (x, rx) = (&coarse.receivers.traces[k], &reference.receivers.traces[k]);
            let n = reference.receivers.samples;
            let mut peak = 0.0f64;
            let mut worst = 0.0f64;
            for p in 0..r.points.len() {
                let row = &rx[p * n..(p + 1) * n];
                peak = row.iter().fold(peak, |m, &v| m.max(f64::from(v).abs()));
                for (m, &time) in t.iter().enumerate() {
                    // The reference, linearly between its samples, ten times as dense.
                    let at = ((time - tr[0]) / (tr[1] - tr[0])).clamp(0.0, (n - 1) as f64);
                    let (i, f) = (at.floor() as usize, at.fract());
                    let j = (i + 1).min(n - 1);
                    let expected = f64::from(row[i]) * (1.0 - f) + f64::from(row[j]) * f;
                    worst = worst.max((f64::from(x[p * r.samples + m]) - expected).abs());
                }
            }
            assert!(
                worst <= 1e-3 * peak,
                "{component:?}: {:.2e} of the peak",
                worst / peak
            );
        }
    }

    /// What a textarea holding `text` has as its value: CRLF, then a lone CR, made LF (HTML's
    /// API value), in UTF-16 code units, as JavaScript's strings and the selection count.
    fn textarea(text: &str) -> Vec<u16> {
        text.replace("\r\n", "\n")
            .replace('\r', "\n")
            .encode_utf16()
            .collect()
    }

    #[test]
    fn places_a_byte_as_a_textarea_counts() {
        // Bytes: a 0, é 1–2, 😀 3–6 (two UTF-16 units), b 7, CR 8, LF 9, Ω 10–11, a lone CR
        // 12, c 13; 14 bytes.
        let text = "aé😀b\r\nΩ\rc";
        assert_eq!(place(text, 0), (1, 1, 0));
        assert_eq!(
            place(text, 7),
            (1, 4, 4),
            "b, after three characters of four units"
        );
        assert_eq!(place(text, 4), (1, 3, 2), "inside 😀: 😀's place");
        assert_eq!(place(text, 8), (1, 5, 5), "the CR of a CRLF: the break");
        assert_eq!(place(text, 9), (1, 5, 5), "its LF: the same break");
        assert_eq!(place(text, 10), (2, 1, 6), "Ω, after one unit for the CRLF");
        assert_eq!(place(text, 12), (2, 2, 7), "a lone CR: a break of its own");
        assert_eq!(place(text, 13), (3, 1, 8));
        assert_eq!(place(text, 14), (3, 2, 9), "the end");
        assert_eq!(place(text, 99), (3, 2, 9), "past the end: the end");
        // The offsets are those of the same characters in the textarea's value.
        let value = textarea(text);
        assert_eq!(value.len(), 9);
        assert_eq!(value[4], u16::from(b'b'));
        assert_eq!(value[6], 'Ω' as u16);
        assert_eq!(value[8], u16::from(b'c'));
    }

    /// The JSON's place, checked against `text`: `line` and `column` counted afresh from the
    /// first byte of `at` (a place in LF text), and `from`..`to` selecting `selected` in the
    /// textarea's value.
    fn assert_place(error: &Json, text: &str, at: usize, selected: &str) {
        let before = &text[..at];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().unwrap().chars().count() + 1;
        assert_eq!(error["line"], json!(line), "{error}");
        assert_eq!(error["column"], json!(column), "{error}");
        let (from, to) = (
            error["from"].as_u64().unwrap(),
            error["to"].as_u64().unwrap(),
        );
        assert_eq!(from as usize, before.encode_utf16().count(), "{error}");
        let value = textarea(text);
        let chosen = String::from_utf16(&value[from as usize..to as usize]).unwrap();
        assert_eq!(chosen, selected, "{error}");
    }

    #[test]
    fn says_where_a_configuration_goes_wrong_past_multibyte_text_and_crlf() {
        // An unknown key after words of more than one byte, on its line and the line above:
        // line 2, column 35 (34 characters before it, of 35 units: 😀 is two), and 27 units
        // in line 1 and its break.
        let text = CONFIG
            .replace("[output]\ndir = \"out/test\"\n", "")
            .replace(
                "# A test.\n",
                "# Ångström – ρ in kg/m³ 😀\noutput = { dir = \"résultats – 😀\", bogus = 1 }\n",
            );
        let error = config_error(&text).unwrap();
        assert_eq!(
            error,
            json!({
                "message": "unknown field `bogus`, expected `dir` or `record_every`",
                "line": 2, "column": 35, "from": 62, "to": 67,
            })
        );
        assert_place(&error, &text, text.find("bogus").unwrap(), "bogus");
        // With CRLF line ends, the same place: a textarea's value has LF.
        let crlf = text.replace('\n', "\r\n");
        assert_eq!(config_error(&crlf).unwrap(), error);
        // A wrong type, at its value, and a parse error, at what can't be read.
        let text = text.replace(", bogus = 1", "");
        assert_eq!(config_error(&text), None);
        let typed = text.replace("duration = 0.3", "duration = \"½ s\"");
        let error = config_error(&typed).unwrap();
        assert_eq!(
            error["message"],
            "invalid type: string \"½ s\", expected f64"
        );
        assert_place(&error, &typed, typed.find("\"½").unwrap(), "\"½ s\"");
        assert_eq!(config_error(&typed.replace('\n', "\r\n")).unwrap(), error);
        let broken = text.replace("vs = 1300.0", "vs = = 1300.0 # ½");
        let error = config_error(&broken).unwrap();
        assert_place(&error, &broken, broken.find("= = ").unwrap() + 2, "=");
        assert_eq!(config_error(&broken.replace('\n', "\r\n")).unwrap(), error);
    }

    #[test]
    fn says_why_without_a_place_and_nothing_for_a_configuration_that_reads() {
        assert_eq!(config_error(CONFIG), None);
        // Found after the reading: no place.
        assert_eq!(
            config_error(&CONFIG.replace("count = 18", "count = 0")).unwrap(),
            json!({ "message": "a receiver line needs a count of at least 1" })
        );
        // A missing key, at its table's header.
        let error = config_error(&CONFIG.replace("duration = 0.3\n", "")).unwrap();
        assert_eq!(error["message"], "missing field `duration`");
        assert_place(&error, CONFIG, CONFIG.find("[time]").unwrap(), "[time]");
        // A table missing from the root has none: toml's span for the root is empty at the
        // start, a comment line in every example, where nothing is wrong.
        assert_eq!(
            config_error("").unwrap(),
            json!({ "message": "missing field `grid`" })
        );
        for (name, text) in all_examples() {
            for table in ["[grid]", "[time]"] {
                let start = text.find(&format!("\n{table}\n")).unwrap() + 1;
                let end = text[start + 1..]
                    .find("\n[")
                    .map_or(text.len(), |e| start + 2 + e);
                let missing = format!("{}{}", &text[..start], &text[end..]);
                let key = &table[1..table.len() - 1];
                assert_eq!(
                    config_error(&missing).unwrap(),
                    json!({ "message": format!("missing field `{key}`") }),
                    "{name} without {table}"
                );
            }
        }
    }

    /// In every example, with LF and with CRLF line ends: an unknown key, a value of the
    /// wrong type and a parse error, each placed where toml's own message has it (in
    /// characters, by line) and selecting what it names in the textarea's value.
    #[test]
    fn places_an_error_in_every_example() {
        for (name, text) in all_examples() {
            let duration = text.find("\nduration = ").unwrap() + "\nduration = ".len();
            let number = text[duration..].find(char::is_whitespace).unwrap();
            let mistakes = [
                (
                    text.replacen("[time]", "[time]\nbogus = 1", 1),
                    "bogus = 1",
                    0,
                    "bogus",
                ),
                (
                    format!(
                        "{}\"soon\"{}",
                        &text[..duration],
                        &text[duration + number..]
                    ),
                    "\"soon\"",
                    0,
                    "\"soon\"",
                ),
                (
                    text.replacen("[time]", "[time]\nbogus = = 1", 1),
                    "bogus = = 1",
                    8,
                    "=",
                ),
            ];
            for (mistaken, found, offset, selected) in mistakes {
                let at = mistaken.find(found).unwrap() + offset;
                let error = config_error(&mistaken).unwrap_or_else(|| panic!("{name} reads"));
                assert_place(&error, &mistaken, at, selected);
                // toml's own message says the same line and column.
                let toml = settings(&mistaken).unwrap_err();
                let toml = toml.downcast_ref::<toml::de::Error>().unwrap().to_string();
                let said = format!("at line {}, column {}\n", error["line"], error["column"]);
                assert!(toml.contains(&said), "{name}: {error} against\n{toml}");
                let crlf = mistaken.replace('\n', "\r\n");
                assert_eq!(config_error(&crlf).unwrap(), error, "{name}, CRLF");
            }
        }
    }
}
