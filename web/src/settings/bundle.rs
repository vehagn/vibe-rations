//! A run to take away ([`bundle`]): its configuration, model files, script and README in a
//! store-only zip, or the pieces the page joins itself ([`bundle_pieces`]).

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value as Json, json};
use std::path::Path;
use vibe_rations::config::Config;
use vibe_rations::memory::Preview;

use super::commands::{Place, Step, Target, commands, normal, run_name};
use super::estimate::{Mode, TimeEstimate, estimate_time};
use super::profiles::profile;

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
pub(super) fn inside(path: &str) -> bool {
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
pub(super) fn crc32(bytes: &[u8]) -> u32 {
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
    use crate::settings::testing::*;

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
}
