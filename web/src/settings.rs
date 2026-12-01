//! The page's settings form and its commands. The configuration's text stays the source of
//! truth: [`settings`] reads what it sets, defaults filled in, for the form to show, and
//! [`edit`] writes the form's changes back into the text, keeping its comments and layout.
//! [`commands`] are the command lines that run the configuration without the page, and
//! [`synthetic`] makes the pair of configurations a synthetic inversion needs.

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value as Json, json};
use std::path::Path;
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, TableLike, Value};
use vibe_rations::config::{
    Coefficients, Config, Format, InversionConfig, Spacing, WaveletConfig, default_courant,
};
use vibe_rations::inversion::shared_operator;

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
            let mechanism = if s.explosion.is_some() {
                "explosion"
            } else if s.moment.is_some() {
                "moment"
            } else if s.double_couple.is_some() {
                "double couple"
            } else if s.force.is_some() {
                "force"
            } else {
                "none"
            };
            json!({
                "position": s.position,
                "wavelet": kind,
                "frequency": frequency,
                "delay": delay,
                "mechanism": mechanism,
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
            "pml_vp_max": c.boundary.pml_vp_max,
        },
        "output": { "record_every": c.output.record_every, "dir": c.output.dir },
        "snapshots": snapshots,
        "sources": sources,
        "receivers": {
            "components": c.receivers.components.iter().map(|c| c.name()).collect::<Vec<_>>(),
            "count": receivers,
            "lines": c.receivers.lines.len(),
            "points": c.receivers.points.len(),
        },
        "model": {
            "files": c.model.files.is_some(),
            "layers": c.model.layers.iter().map(|l| json!({
                "top": l.top, "vp": l.vp, "vs": l.vs, "rho": l.rho,
            })).collect::<Vec<_>>(),
            "spheres": c.model.spheres.iter().map(|s| json!({
                "center": s.center, "radius": s.radius, "vp": s.vp, "vs": s.vs, "rho": s.rho,
            })).collect::<Vec<_>>(),
        },
        "inversion": inversion,
        "inversion_defaults": inversion_json(&default_inversion()),
    }))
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

/// Keys whose values are whole numbers; every other number is written as a float, so that
/// `frequency = 12` from the form comes out as `12.0`.
const INTEGER_KEYS: [&str; 7] = [
    "points",
    "order",
    "pml_width",
    "record_every",
    "count",
    "iterations",
    "memory",
];

/// The configuration `text` with `edits` applied in turn: a JSON array of `{path, value}`.
///
/// A path is dotted keys, with numbers indexing arrays of tables: `scheme.order`,
/// `source.0.wavelet.frequency`, `model.layer.2.vp`. A `null` value removes the key (or that
/// table of the array, and the array with its last table); a path one past the end of an
/// array of tables appends the table its value describes. Tables and keys that don't exist yet
/// are added; everything else in the text is left as it was, comments included.
pub fn edit(text: &str, edits: &Json) -> Result<String> {
    let mut doc: DocumentMut = text.parse().context("the configuration isn't valid TOML")?;
    let edits = edits.as_array().context("edits must be a list")?;
    for e in edits {
        let path = e["path"].as_str().context("an edit needs a path")?;
        match e["copy"].as_u64() {
            Some(from) => copy(doc.as_table_mut(), path, from as usize),
            None => set(doc.as_table_mut(), path, &e["value"]),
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
    let segments: Vec<&str> = path.split('.').collect();
    ensure!(segments.iter().all(|s| !s.is_empty()), "an empty key");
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
                return set_element(t, key, index, v);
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
    // Keep the comment after the old value, and its spacing.
    if let Some(old) = t.get(key).and_then(Item::as_value) {
        *new.decor_mut() = old.decor().clone();
    }
    t.insert(key, Item::Value(new));
    Ok(())
}

/// Sets entry `index` of the array of tables `key` in `t`: removes it for null, appends it if
/// it is one past the end.
fn set_element(t: &mut dyn TableLike, key: &str, index: usize, v: &Json) -> Result<()> {
    if v.is_null() {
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
        t.insert(key, Item::ArrayOfTables(ArrayOfTables::new()));
    }
    let array = t
        .get_mut(key)
        .and_then(Item::as_array_of_tables_mut)
        .with_context(|| format!("{key} isn't an array of tables"))?;
    ensure!(
        index == array.len(),
        "{key} has {} entries; only entry {} can be added",
        array.len(),
        array.len() + 1
    );
    array.push(table);
    Ok(())
}

/// The order keys are written in, as the examples have them; others follow, alphabetically.
const KEY_ORDER: [&str; 16] = [
    "top",
    "center",
    "radius",
    "position",
    "vp",
    "vs",
    "rho",
    "explosion",
    "moment",
    "double_couple",
    "force",
    "wavelet",
    "kind",
    "frequency",
    "delay",
    "observed",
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
                Value::from(x)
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

/// The command lines that run a configuration saved as `file` without the page, as a list of
/// `{what, command}`. `input` is JSON: `file`, `target` (an SSH destination or a server's URL,
/// for remote runs), `run` (the id of the run on the page's server, if any), `sources`, and
/// for an inversion `start` and `truth` (the files [`synthetic`] makes), `observed` and
/// `balance`.
pub fn commands(input: &Json) -> Result<Json> {
    let file = input["file"]
        .as_str()
        .filter(|f| !f.is_empty())
        .unwrap_or("run.toml");
    let target = input["target"]
        .as_str()
        .filter(|t| !t.is_empty())
        .unwrap_or("user@host");
    let (f, t) = (quote(file), quote(target));
    let sources = input["sources"].as_u64().unwrap_or(1);
    let mut out = vec![
        json!({ "what": "Run it here", "command": format!("vibe-rations run {f}") }),
        json!({ "what": "Plan it, allocating nothing: time step, accuracy, memory and disk",
                "command": format!("vibe-rations plan {f}") }),
        json!({ "what": "In a checkout of the repository (the dev container)",
                "command": format!("just run {f}") }),
        json!({ "what": "On another machine, headless; the run carries on there",
                "command": format!("vibe-rations run --remote {t} --detach {f}") }),
        json!({ "what": "Its progress there", "command": format!("vibe-rations remote {t} list") }),
    ];
    if sources > 1 {
        out.push(json!({
            "what": "Each source a shot, as an inversion takes them",
            "command": format!("vibe-rations run --shots {f}"),
        }));
    }
    if let Some(id) = input["run"].as_str().filter(|r| !r.is_empty()) {
        let id = quote(id);
        out.push(
            json!({ "what": "Follow this run on the server, then fetch its results",
                         "command": format!("vibe-rations remote {t} attach {id}") }),
        );
        out.push(json!({ "what": "Fetch its results now",
                         "command": format!("vibe-rations remote {t} fetch {id}") }));
    }
    if let (Some(start), Some(truth)) = (input["start"].as_str(), input["truth"].as_str()) {
        let (s, tr) = (quote(start), quote(truth));
        out.push(
            json!({ "what": "Inversion: the observed traces, from the true model",
                         "command": format!("vibe-rations run --shots {tr}") }),
        );
        out.push(json!({ "what": "Inversion: its memory",
                         "command": format!("vibe-rations memory --invert {s}") }));
        out.push(json!({ "what": "Inversion: L-BFGS as [inversion] says",
                         "command": format!("vibe-rations invert {s}") }));
        if sources == 1 {
            let observed = input["observed"].as_str().unwrap_or("observed");
            let balance = if input["balance"].as_bool().unwrap_or(true) {
                " --balance"
            } else {
                ""
            };
            out.push(json!({
                "what": "Inversion: the gradient at the start only",
                "command": format!(
                    "vibe-rations gradient {s} --observed {}{balance}",
                    quote(&format!("{observed}/shot-000"))
                ),
            }));
        }
    }
    Ok(Json::Array(out))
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
/// (else in the middle), a tenth faster than what is there. On a 2D grid it is centred on
/// y = 0 and sized by x and z alone.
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
    let sphere = json!({
        "center": center,
        "radius": radius,
        "vp": round(1.1 * layer.vp),
        "vs": round(1.1 * layer.vs),
        "rho": layer.rho,
    });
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

#[cfg(test)]
mod tests {
    use super::*;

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
        let e = edit(CONFIG, &json!([{ "path": "scheme.order", "value": 4.5 }]));
        assert!(format!("{:#}", e.unwrap_err()).contains("whole number"));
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

    #[test]
    fn writes_the_commands() {
        let c = commands(&json!({ "file": "explosion.toml", "target": "me@box", "sources": 1 }))
            .unwrap();
        let all: Vec<&str> = c
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["command"].as_str().unwrap())
            .collect();
        assert!(all.contains(&"vibe-rations run explosion.toml"));
        assert!(all.contains(&"vibe-rations run --remote me@box --detach explosion.toml"));
        assert!(all.contains(&"just run explosion.toml"));
        // `check` sets the run up, allocating it; `plan` doesn't.
        assert!(all.contains(&"vibe-rations plan explosion.toml"));
        assert!(!all.iter().any(|c| c.contains(" check ")));
        assert!(
            !all.iter()
                .any(|c| c.contains("--shots") || c.contains("attach"))
        );
        let c = commands(&json!({
            "file": "my run.toml", "target": "http://localhost:8089", "run": "explosion-1-ab",
            "sources": 2, "start": "my-start.toml", "truth": "my-truth.toml",
        }))
        .unwrap();
        let all: Vec<&str> = c
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["command"].as_str().unwrap())
            .collect();
        assert!(all.contains(&"vibe-rations run 'my run.toml'"), "{all:?}");
        assert!(all.contains(&"vibe-rations remote http://localhost:8089 attach explosion-1-ab"));
        assert!(all.contains(&"vibe-rations run --shots 'my run.toml'"));
        assert!(all.contains(&"vibe-rations invert my-start.toml"));
        assert!(all.contains(&"vibe-rations run --shots my-truth.toml"));
        // The gradient command takes one source's traces.
        assert!(!all.iter().any(|c| c.contains("gradient")));
        assert_eq!(quote("it's"), r"'it'\''s'");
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
            format!("{at}\n[scheme]\nremove_time_dispersion = false{NO_TRANSFORM_IN_2D}\n")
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
}
