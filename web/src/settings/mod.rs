//! The page's settings form and its commands. The configuration's text stays the source of
//! truth: [`settings`] reads what it sets, defaults filled in, for the form to show, and
//! [`edit`] writes the form's changes back into the text, keeping its comments and layout
//! (`form`). [`commands`] are the command lines that run the configuration without the page,
//! on this machine or another (`commands`), [`estimate_time`] how long it takes on each kind
//! of machine (`estimate`), [`profiles()`] those machines (`profiles`), [`synthetic`] makes
//! the pair of configurations a synthetic inversion needs (`transforms`, with the switch to
//! 2D), and [`bundle()`] a run to take away (`bundle`). Each module holds its own tests;
//! what they share is `testing`.

mod bundle;
mod commands;
mod estimate;
mod form;
mod profiles;
mod transforms;

pub use bundle::{Piece, bundle, bundle_pieces, script};
pub use commands::{Gpu, Place, Step, Target, commands};
pub use estimate::{
    Mode, Rebuild, TimeEstimate, Written, estimate_time, format_duration, format_range,
    order_speed, written,
};
pub use form::{config_error, edit, settings};
pub use profiles::{
    Imported, Measured, Profile, SPEED_RANGE, Timed, imported_profile, imported_speed, profile,
    profiles, server_profiles, short_cpu, short_gpu,
};
pub use transforms::{
    default_truth, describe, forward_part, model_of, synthetic, to_2d, to_3d, truth_across,
    with_inversion_of,
};

/// Bytes in a GiB.
const GIB: u64 = 1 << 30;

/// What the modules' tests share: a small configuration and the examples.
#[cfg(test)]
mod testing {
    use super::bundle::crc32;
    use super::*;
    use serde_json::Value as Json;
    use std::path::Path;
    use vibe_rations::config::Config;
    use vibe_rations::memory::Preview;

    pub const CONFIG: &str = r#"# A test.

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

    /// Every configuration under `examples/`, Marmousi2's studies too, by path from there.
    pub fn all_examples() -> Vec<(String, String)> {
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

    /// The configurations in `examples/` (not the Marmousi2 studies under it), by name.
    pub fn examples() -> Vec<(String, String)> {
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
    /// A configuration's plan, with no model files.
    pub fn planned(text: &str) -> Preview {
        let cfg = Config::from_toml(text).unwrap();
        vibe_rations::memory::preview(&cfg, vibe_rations::model::Files::Memory(&[])).unwrap()
    }

    /// The steps for `input`, as [`Step`]s.
    pub fn steps(input: Json) -> Vec<Step> {
        serde_json::from_value(commands(&input).unwrap()).unwrap()
    }

    pub fn edited(edits: Json) -> String {
        edit(CONFIG, &edits).unwrap()
    }

    /// The files in a zip, from its central directory, each checked against its local header
    /// and its CRC: (name, bytes, Unix mode).
    pub fn unzip(zip: &[u8]) -> Vec<(String, Vec<u8>, u32)> {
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
    pub fn with_model_files() -> (String, Vec<(String, Vec<u8>)>) {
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
}
