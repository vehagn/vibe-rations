//! The settings form: what a configuration sets, defaults filled in ([`settings`]), its
//! changes written back into its text with its comments and layout kept ([`edit`]), and why a
//! text doesn't read, and where ([`config_error`]).

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value as Json, json};
use toml_edit::{
    Array, ArrayOfTables, DocumentMut, InlineTable, Item, Key, Table, TableLike, Value,
};
use vibe_rations::config::{
    Coefficients, Config, Format, InversionConfig, SourceConfig, Spacing, WaveletConfig,
    default_courant,
};
use vibe_rations::misfit::Measure;
use vibe_rations::source::Mechanism;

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
pub(super) fn set(table: &mut dyn TableLike, path: &str, v: &Json) -> Result<()> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::testing::*;
    use vibe_rations::config::MisfitKind;
    use vibe_rations::config::PlaneKind;
    use vibe_rations::receiver::Component;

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
