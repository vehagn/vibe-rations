//! The command-line interface, run as its own process.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn vibe(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_vibe-rations"))
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("the binary runs")
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

/// A fresh, empty directory for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vibe-rations-cli-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

const TINY: &str = r#"
[grid]
points = [24, 24, 20]
spacing = 10.0
[time]
duration = 0.05
[boundary]
pml_width = 8
[[model.layer]]
top = 0.0
vp = 2000.0
vs = 1000.0
rho = 2000.0
[[source]]
position = [120.0, 120.0, 60.0]
explosion = 1e12
wavelet = { kind = "ricker", frequency = 10.0 }
[receivers]
components = ["vz", "p"]
[[receivers.line]]
from = [90.0, 120.0, 0.0]
to = [150.0, 120.0, 0.0]
count = 4
[[snapshot]]
field = "vz"
plane = "xz"
at = 120.0
interval = 0.025
formats = ["png", "npy"]
"#;

#[test]
fn check_describes_a_configuration() {
    let out = vibe(&["check", "examples/explosion.toml"]);
    let err = stderr(&out);
    assert!(out.status.success(), "{err}");
    for label in [
        "grid", "model", "time", "accuracy", "boundary", "output", "memory",
    ] {
        assert!(
            err.lines().any(|l| l.starts_with(label)),
            "no {label} line in\n{err}"
        );
    }
}

/// `memory` itemises a model's memory without setting it up, so even one far larger than this
/// machine is answered at once; `check` refuses such a model before allocating it.
#[test]
fn memory_itemises_a_model_without_building_it() {
    let out = vibe(&["memory", "examples/explosion.toml"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{}", stderr(&out));
    for part in ["wavefield", "material", "model", "traces", "at most"] {
        assert!(text.contains(part), "no {part} in\n{text}");
    }
    // A gradient run holds the adjoint's solver, checkpoints and a replayed segment too.
    let out = vibe(&["memory", "--gradient", "examples/explosion.toml"]);
    let gradient = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{}", stderr(&out));
    for part in [
        "adjoint's solver",
        "checkpoints",
        "replayed segment",
        "strains",
    ] {
        assert!(gradient.contains(part), "no {part} in\n{gradient}");
    }
    assert!(gradient.contains("with --reconstruct"), "{gradient}");
    let out = vibe(&[
        "memory",
        "--gradient",
        "--reconstruct",
        "examples/explosion.toml",
    ]);
    let rebuilt = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{}", stderr(&out));
    for part in ["the band around the layers", "without --reconstruct"] {
        assert!(rebuilt.contains(part), "no {part} in\n{rebuilt}");
    }
    let dir = scratch("memory");
    let huge = dir.join("huge.toml");
    fs::write(
        &huge,
        TINY.replace("points = [24, 24, 20]", "points = [4000, 4000, 2000]"),
    )
    .unwrap();
    let out = vibe(&["memory", huge.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(text.contains("GiB"), "{text}");
    if Path::new("/proc/meminfo").exists() {
        let out = vibe(&["check", huge.to_str().unwrap()]);
        assert!(!out.status.success());
        assert!(stderr(&out).contains("only"), "{}", stderr(&out));
    }
    fs::remove_dir_all(dir).unwrap();
}

/// `plan` describes a run without setting it up, for people or as JSON, with the warnings
/// `check` gives; it answers for a model larger than this machine, which `check` refuses.
#[test]
fn plan_answers_where_check_is_refused() {
    let out = vibe(&["plan", "examples/explosion.toml"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{}", stderr(&out));
    for label in [
        "grid", "nodes", "time", "accuracy", "output", "work", "memory", "disk",
    ] {
        assert!(
            text.lines().any(|l| l.starts_with(label)),
            "no {label} line in\n{text}"
        );
    }
    for what in [
        "gradient --reconstruct",
        "run --gpu",
        "gradient --gpu",
        "run writes",
    ] {
        assert!(text.contains(what), "no {what} in\n{text}");
    }
    // An inversion's, on a GPU a shot at a time.
    let out = vibe(&["plan", "examples/sphere-inversion.toml"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        text.contains("invert --gpu: on the GPU, a shot at a time"),
        "{text}"
    );
    // A 2D grid has no room for a surface inside its layers: no figure, but why.
    let out = vibe(&["plan", "examples/explosion-2d.toml"]);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.status.success(), "{}", stderr(&out));
    let surface: Vec<&str> = text.lines().filter(|l| l.contains("--surface")).collect();
    assert_eq!(surface.len(), 1, "{text}");
    assert!(
        surface[0].contains("–  gradient --surface: refused, the surface"),
        "{text}"
    );
    // As JSON, the steps `check` sets up.
    let out = vibe(&["plan", "--json", "examples/explosion.toml"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let plan: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let checked = stderr(&vibe(&["check", "examples/explosion.toml"]));
    let steps = format!(", {} steps to", plan["steps"]);
    assert!(checked.contains(&steps), "{steps} not in\n{checked}");
    assert_eq!(plan["warnings"], serde_json::json!([]));
    assert!(
        plan["memory"]["gradient"]["checkpoints"]["peak"]
            .as_u64()
            .unwrap()
            > 0
    );
    let gpu = |what: &serde_json::Value| what["gpu_device"].as_u64().unwrap();
    assert!(gpu(&plan["memory"]["gradient"]) > 2 * gpu(&plan["memory"]));

    let dir = scratch("plan");
    // Thin layers: the same warning as `check`'s, on stderr.
    let thin = dir.join("thin.toml");
    fs::write(&thin, TINY.replace("pml_width = 8", "pml_width = 6")).unwrap();
    let warnings = |out: &Output| -> Vec<String> {
        stderr(out)
            .lines()
            .filter(|l| l.starts_with("warning:"))
            .map(str::to_string)
            .collect()
    };
    let planned = vibe(&["plan", thin.to_str().unwrap()]);
    assert!(planned.status.success(), "{}", stderr(&planned));
    let checked = vibe(&["check", thin.to_str().unwrap()]);
    assert_eq!(warnings(&planned).len(), 1, "{}", stderr(&planned));
    assert_eq!(warnings(&planned), warnings(&checked));

    let huge = dir.join("huge.toml");
    fs::write(
        &huge,
        TINY.replace("points = [24, 24, 20]", "points = [4000, 4000, 2000]"),
    )
    .unwrap();
    let out = vibe(&["plan", "--json", huge.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    let plan: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let need = plan["memory"]["run"]["peak"].as_u64().unwrap();
    assert!(need > 1 << 40, "{need}");
    let out = vibe(&["plan", huge.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    if Path::new("/proc/meminfo").exists() {
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(text.contains("more than is available"), "{text}");
        let out = vibe(&["check", huge.to_str().unwrap()]);
        assert!(!out.status.success());
        assert!(stderr(&out).contains("only"), "{}", stderr(&out));
    }
    // What can't be set up can't be planned either, and says why.
    let off = dir.join("off.toml");
    fs::write(
        &off,
        TINY.replace(
            "position = [120.0, 120.0, 60.0]",
            "position = [120.0, 120.0, 600.0]",
        ),
    )
    .unwrap();
    let out = vibe(&["plan", off.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("off the grid"), "{}", stderr(&out));
    fs::remove_dir_all(dir).unwrap();
}

/// `vibe(args)`, or a failure if it hasn't finished within `seconds`: for what must answer,
/// not for how fast.
fn vibe_within(args: &[&str], seconds: u64) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vibe-rations"))
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("the binary runs");
    let start = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed().as_secs() >= seconds {
            child.kill().unwrap();
            panic!("{args:?} hadn't finished after {seconds} s");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    child.wait_with_output().unwrap()
}

#[test]
fn plans_billions_of_steps_and_refuses_what_no_run_takes() {
    let dir = scratch("long");
    let example = fs::read_to_string("examples/explosion-2d.toml").unwrap();
    let with = |duration: &str| {
        let text = example
            .lines()
            .map(|l| {
                if l.starts_with("duration") {
                    format!("duration = {duration}")
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert_ne!(text, example);
        let path = dir.join(format!("d{}.toml", duration.replace('.', "_")));
        fs::write(&path, text).unwrap();
        path
    };
    // Billions of steps, close to the most there may be: planned, the gradients' segments
    // and all (once a search of every length, which took minutes).
    let long = with("2.5e6");
    let out = vibe_within(&["plan", "--json", long.to_str().unwrap()], 60);
    assert!(out.status.success(), "{}", stderr(&out));
    let plan: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let steps = plan["steps"].as_u64().unwrap();
    assert!(steps > 3_000_000_000 && steps <= u32::MAX as u64, "{steps}");
    // More steps than a run counts, or no end: refused, as `check` refuses them.
    for (duration, says) in [
        ("1e12", "more than the"),
        ("inf", "positive number"),
        ("nan", "positive number"),
    ] {
        let path = with(duration);
        for command in ["plan", "check"] {
            let out = vibe_within(&[command, path.to_str().unwrap()], 60);
            assert!(!out.status.success(), "{command} {duration}");
            assert!(
                stderr(&out).contains(says),
                "{command} {duration}: {}",
                stderr(&out)
            );
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn remote_refuses_an_empty_id_and_says_where_ids_are() {
    // As a step copied into a shell where `id` isn't set sends it, before reaching any server.
    for action in ["attach", "fetch", "cancel"] {
        let out = vibe(&["remote", "http://127.0.0.1:9", action, ""]);
        assert!(!out.status.success(), "{action}");
        let says = stderr(&out);
        assert!(
            says.contains("the run's id is empty")
                && says.contains("vibe-rations remote http://127.0.0.1:9 list"),
            "{action}: {says}"
        );
    }
}

#[test]
fn run_writes_traces_gathers_snapshots_and_settings() {
    let dir = scratch("run");
    let config = dir.join("tiny.toml");
    fs::write(&config, TINY).unwrap();
    let out_dir = dir.join("out");
    let out = vibe(&[
        "run",
        config.to_str().unwrap(),
        "--out",
        out_dir.to_str().unwrap(),
        "--quiet",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    for file in [
        "vz.npy",
        "p.npy",
        "time.npy",
        "receivers.csv",
        "run.json",
        "vz_gather.png",
        "p_gather.png",
    ] {
        assert!(out_dir.join(file).is_file(), "no {file}");
    }
    let snapshots: Vec<String> = fs::read_dir(out_dir.join("snapshots"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        snapshots.iter().any(|s| s.ends_with(".png")),
        "{snapshots:?}"
    );
    assert!(
        snapshots.iter().any(|s| s.ends_with(".npy")),
        "{snapshots:?}"
    );
    let csv = fs::read_to_string(out_dir.join("receivers.csv")).unwrap();
    assert_eq!(csv.lines().count(), 1 + 4);
    let info: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(out_dir.join("run.json")).unwrap()).unwrap();
    assert_eq!(info["receivers"], 4);
    assert_eq!(info["points"], serde_json::json!([24, 24, 20]));
    // How fast it went: one forward run of every node at every step.
    let steps = info["steps"].as_u64().unwrap();
    records_its_speed(&info, 24 * 24 * 20 * steps, 1.0);
    assert_eq!(info["order"], 8);
    assert_eq!(
        info["kernels"],
        vibe_rations::simd::Kernels::chosen().name()
    );
    fs::remove_dir_all(dir).unwrap();
}

/// What `run.json` measures, which differs from run to run.
const MEASURED: [&str; 4] = [
    "setup_seconds",
    "wall_seconds",
    "mcells_per_second",
    "finished",
];

/// That `info` (run.json, gradient.json or inversion.json) records its speed for `runs`
/// forward runs of `cells` cell updates each: measured, and consistent with its time.
fn records_its_speed(info: &serde_json::Value, cells: u64, runs: f64) {
    for measured in MEASURED {
        assert!(info[measured].as_f64().unwrap() > 0.0, "{measured}: {info}");
    }
    assert_eq!(info["cell_updates"], cells, "{info}");
    assert_eq!(info["forward_runs"], runs, "{info}");
    assert!(info["threads"].as_u64().unwrap() >= 1, "{info}");
    let wall = info["wall_seconds"].as_f64().unwrap();
    let speed = info["mcells_per_second"].as_f64().unwrap();
    let expected = runs * cells as f64 / wall / 1e6;
    assert!((speed - expected).abs() <= 1e-9 * expected, "{info}");
    // Recorded as it was written, within the last hour.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let finished = info["finished"].as_u64().unwrap();
    assert!(finished <= now && finished + 3600 > now, "{info}");
}

/// The steps of the run whose run.json is at `path`.
fn steps_of(path: &Path) -> u64 {
    let info: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    info["steps"].as_u64().unwrap()
}

/// Every file under `dir`, by its path from there.
fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut left = vec![dir.to_path_buf()];
    while let Some(d) = left.pop() {
        for entry in fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else {
                found.push(path.strip_prefix(dir).unwrap().to_path_buf());
            }
        }
    }
    found.sort();
    found
}

/// With --slabs the grid is split along x into slabs, each stepped by a solver of its own, and
/// the run writes what `run` writes, byte for byte, but its snapshots, which it doesn't write
/// yet, and a run.json that says how it was split. The receivers lie across both cuts.
#[test]
fn run_in_slabs_writes_what_run_writes() {
    let dir = scratch("slabs");
    let config = dir.join("wide.toml");
    let wide = TINY
        .replace("points = [24, 24, 20]", "points = [40, 20, 20]")
        .replace("pml_width = 8", "pml_width = 6")
        .replace(
            "position = [120.0, 120.0, 60.0]",
            "position = [100.0, 95.0, 60.0]",
        )
        .replace("from = [90.0, 120.0, 0.0]", "from = [70.0, 95.0, 0.0]")
        .replace("to = [150.0, 120.0, 0.0]", "to = [330.0, 95.0, 0.0]")
        .replace("count = 4", "count = 27");
    fs::write(&config, wide).unwrap();
    let run = |out: &Path, more: &[&str]| {
        let mut args = vec![
            "run",
            config.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--quiet",
        ];
        args.extend(more);
        vibe(&args)
    };
    let (whole, split) = (dir.join("whole"), dir.join("split"));
    let ran = run(&whole, &[]);
    assert!(ran.status.success(), "{}", stderr(&ran));
    let ran = run(&split, &["--slabs", "3"]);
    let err = stderr(&ran);
    assert!(ran.status.success(), "{err}");
    // Three even slabs would cut at nodes 13 and 26; the first cut moves to keep the source,
    // at node 10, four nodes clear of it.
    assert!(err.contains("slab 0: nodes 0..15 along x"), "{err}");
    assert!(err.contains("slab 2: nodes 26..40 along x"), "{err}");
    assert!(err.contains("writes no snapshots yet"), "{err}");
    let expected: Vec<PathBuf> = files(&whole)
        .into_iter()
        .filter(|f| !f.starts_with("snapshots"))
        .collect();
    assert_eq!(files(&split), expected);
    for file in expected {
        let (a, b) = (
            fs::read(whole.join(&file)).unwrap(),
            fs::read(split.join(&file)).unwrap(),
        );
        if file.ends_with("run.json") {
            let mut a: serde_json::Value = serde_json::from_slice(&a).unwrap();
            let b: serde_json::Value = serde_json::from_slice(&b).unwrap();
            assert!(a.get("slabs").is_none());
            assert_eq!(b["slabs"], serde_json::json!([[0, 15], [15, 11], [26, 14]]));
            assert_eq!(b["snapshots"], 0);
            records_its_speed(&b, 40 * 20 * 20 * b["steps"].as_u64().unwrap(), 1.0);
            for key in ["slabs", "snapshots", "warnings"]
                .into_iter()
                .chain(MEASURED)
            {
                a[key] = b[key].clone();
            }
            assert_eq!(a, b);
        } else {
            assert!(a == b, "{} differs", file.display());
        }
    }
    let ran = run(&dir.join("refused"), &["--slabs", "9"]);
    assert!(!ran.status.success());
    assert!(
        stderr(&ran).contains("no place for cut"),
        "{}",
        stderr(&ran)
    );
    fs::remove_dir_all(dir).unwrap();
}

/// With --gpu the run steps on a GPU, through CUDA or OpenCL, and writes what `run` writes,
/// byte for byte; where there is no GPU, or nothing to compile its kernels, it says what is
/// missing. --gpu=opencl and --gpu=cuda ask for one of the two.
#[test]
fn run_on_a_gpu_writes_what_run_writes_or_says_what_is_missing() {
    let dir = scratch("gpu");
    let config = dir.join("tiny.toml");
    fs::write(&config, TINY).unwrap();
    let run = |out: &Path, more: &[&str]| {
        let mut args = vec![
            "run",
            config.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--quiet",
        ];
        args.extend(more);
        vibe(&args)
    };
    let (cpu, gpu) = (dir.join("cpu"), dir.join("gpu"));
    let on_gpu = run(&gpu, &["--gpu"]);
    if on_gpu.status.success() {
        let on_cpu = run(&cpu, &[]);
        assert!(on_cpu.status.success(), "{}", stderr(&on_cpu));
        assert_eq!(files(&cpu), files(&gpu));
        for file in files(&cpu) {
            let (a, b) = (
                fs::read(cpu.join(&file)).unwrap(),
                fs::read(gpu.join(&file)).unwrap(),
            );
            if file.ends_with("run.json") {
                // The same but for the device that stepped it and the times measured.
                let mut a: serde_json::Value = serde_json::from_slice(&a).unwrap();
                let mut b: serde_json::Value = serde_json::from_slice(&b).unwrap();
                assert!(a.get("device").is_none());
                for measured in MEASURED {
                    assert!(b[measured].as_f64().unwrap() > 0.0, "{measured}: {b}");
                    a[measured] = b[measured].take();
                }
                a["device"] = b["device"].clone();
                let device = b["device"].as_str().unwrap();
                assert!(device.contains("CUDA") || device.contains("OpenCL"), "{b}");
                assert_eq!(a, b);
            } else {
                assert!(a == b, "{} differs", file.display());
            }
        }
    } else {
        let err = stderr(&on_gpu);
        // Both ways are named, each with what it lacks.
        assert!(err.contains("no GPU to run on. CUDA: no "), "{err}");
        assert!(err.contains("OpenCL: no "), "{err}");
        assert!(!gpu.join("run.json").exists());
    }
    // Each way by name: the same files, or its own word on what is missing.
    for (how, device, missing) in [
        (
            "--gpu=cuda",
            "CUDA",
            &[
                "no NVIDIA driver here",
                "no CUDA device here",
                "no NVRTC here",
            ][..],
        ),
        (
            "--gpu=opencl",
            "OpenCL",
            &[
                "no OpenCL here",
                "no OpenCL device here",
                "no GPU among the OpenCL devices",
            ][..],
        ),
    ] {
        let named = dir.join(device);
        let ran = run(&named, &[how]);
        if ran.status.success() {
            assert!(on_gpu.status.success(), "{how} ran, --gpu alone did not");
            for file in files(&gpu) {
                let (a, b) = (
                    fs::read(gpu.join(&file)).unwrap(),
                    fs::read(named.join(&file)).unwrap(),
                );
                if file.ends_with("run.json") {
                    let info: serde_json::Value = serde_json::from_slice(&b).unwrap();
                    assert!(info["device"].as_str().unwrap().contains(device), "{info}");
                } else {
                    assert!(a == b, "{how}: {} differs", file.display());
                }
            }
        } else {
            let err = stderr(&ran);
            assert!(missing.iter().any(|m| err.contains(m)), "{how}: {err}");
            assert!(!named.join("run.json").exists());
        }
    }
    let unknown = run(&gpu, &["--gpu=metal"]);
    assert!(!unknown.status.success());
    assert!(
        stderr(&unknown).contains("possible values"),
        "{}",
        stderr(&unknown)
    );
    // With fused multiply-adds: a run that says so in `run.json`, with the same files, or the
    // same word on what is missing.
    let fused = dir.join("fused");
    let with_fma = run(&fused, &["--gpu", "--fma"]);
    assert_eq!(with_fma.status.success(), on_gpu.status.success());
    if with_fma.status.success() {
        assert_eq!(files(&gpu), files(&fused));
        let info: serde_json::Value =
            serde_json::from_slice(&fs::read(fused.join("run.json")).unwrap()).unwrap();
        assert!(info["device"].as_str().unwrap().contains("fused"), "{info}");
    } else {
        assert!(!fused.join("run.json").exists());
    }
    let both = run(&gpu, &["--gpu", "--remote", "nowhere"]);
    assert!(!both.status.success());
    assert!(
        stderr(&both).contains("cannot be used with"),
        "{}",
        stderr(&both)
    );
    fs::remove_dir_all(dir).unwrap();
}

/// With --shots each source fires on its own, into its own directory.
/// `run --fma` steps with the fused loops where the CPU has the instruction, and `run.json`
/// says so; the files are the same ones, their values close (the solver's tests measure how
/// close). Where it hasn't, the run says why and writes nothing.
#[test]
fn run_fuses_multiply_adds_when_asked_or_says_why_not() {
    let dir = scratch("fma");
    let config = dir.join("tiny.toml");
    fs::write(&config, TINY).unwrap();
    let run = |out: &Path, more: &[&str]| {
        let mut args = vec![
            "run",
            config.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
            "--quiet",
        ];
        args.extend(more);
        vibe(&args)
    };
    let (plain, fused) = (dir.join("plain"), dir.join("fused"));
    let kernels = |out: &Path| {
        let info: serde_json::Value =
            serde_json::from_slice(&fs::read(out.join("run.json")).unwrap()).unwrap();
        info["kernels"].as_str().unwrap().to_string()
    };
    let default = run(&plain, &[]);
    assert!(default.status.success(), "{}", stderr(&default));
    assert_ne!(kernels(&plain), "fma");
    let with_fma = run(&fused, &["--fma"]);
    if with_fma.status.success() {
        assert_eq!(kernels(&fused), "fma");
        assert_eq!(files(&plain), files(&fused));
    } else {
        let err = stderr(&with_fma);
        assert!(err.contains("no fused multiply-add"), "{err}");
        assert!(!fused.join("run.json").exists());
    }
    let remote = run(&fused, &["--fma", "--remote", "nowhere"]);
    assert!(!remote.status.success());
    assert!(
        stderr(&remote).contains("cannot be used with"),
        "{}",
        stderr(&remote)
    );
    fs::remove_dir_all(dir).unwrap();
}

/// A line of receivers far ahead of the first arrival, in 2D: what they record in the run's
/// 50 steps is the stencils' precursors, on their way up from nothing through the subnormal
/// numbers. As recorded, without the time-dispersion transform, which would mix every
/// sample of a trace into every other.
const PRECURSORS: &str = r#"
[grid]
points = [220, 1, 24]
spacing = 10.0
[time]
duration = 0.04
[scheme]
remove_time_dispersion = false
[boundary]
pml_width = 8
[[model.layer]]
top = 0.0
vp = 2000.0
vs = 1000.0
rho = 2000.0
[[source]]
position = [100.0, 0.0, 60.0]
explosion = 1e12
wavelet = { kind = "ricker", frequency = 10.0 }
[receivers]
components = ["vx", "vz"]
[[receivers.line]]
from = [300.0, 0.0, 60.0]
to = [2000.0, 0.0, 60.0]
count = 86
"#;

/// `--flush-subnormals` has an x86-64 CPU take subnormal numbers as zero: the receivers
/// ahead of the first arrival, which record hundreds of them by default, then record none,
/// the traces are otherwise the default's to a part in a million of their peak, and what a
/// run, a gradient and an inversion write says that it flushed, where the default says
/// nothing. On another CPU or system than Linux's, and where a GPU, a run server or a worker
/// would do the stepping, it is refused in words.
#[test]
fn flushes_subnormal_numbers_when_asked_or_says_why_not() {
    let dir = scratch("flush");
    let config = dir.join("precursors.toml");
    fs::write(&config, PRECURSORS).unwrap();
    let config = config.to_str().unwrap();
    let (kept, flushed) = (dir.join("kept"), dir.join("flushed"));
    let run = |out: &Path, first: &[&str], last: &[&str]| {
        let mut args = first.to_vec();
        args.extend(["run", config, "--out", out.to_str().unwrap(), "--quiet"]);
        args.extend(last);
        vibe(&args)
    };
    let info = |out: &Path| -> serde_json::Value {
        serde_json::from_slice(&fs::read(out.join("run.json")).unwrap()).unwrap()
    };
    let traces = |out: &Path| -> Vec<f32> {
        ["vx.npy", "vz.npy"]
            .iter()
            .flat_map(|name| vibe_rations::npy::read(&out.join(name)).unwrap().1)
            .collect()
    };
    let subnormal = |values: &[f32]| values.iter().filter(|v| v.is_subnormal()).count();

    let default = run(&kept, &[], &[]);
    assert!(default.status.success(), "{}", stderr(&default));
    assert!(info(&kept).get("subnormals").is_none());
    let recorded = traces(&kept);
    assert!(subnormal(&recorded) > 100, "{}", subnormal(&recorded));

    let asked = run(&flushed, &["--flush-subnormals"], &[]);
    if vibe_rations::simd::FLUSHES {
        assert!(asked.status.success(), "{}", stderr(&asked));
        assert!(stderr(&asked).contains("subnormal numbers flushed"));
        assert_eq!(info(&flushed)["subnormals"], "flushed");
        assert_eq!(files(&kept), files(&flushed));
        let without = traces(&flushed);
        assert_eq!(subnormal(&without), 0);
        let peak = recorded.iter().fold(0f32, |m, v| m.max(v.abs()));
        let apart = (recorded.iter().zip(&without)).fold(0f32, |m, (a, b)| m.max((a - b).abs()));
        assert!(peak > 0.0 && apart <= 1e-6 * peak, "{apart} of {peak}");
        // The option is the program's, so it may follow the subcommand too: the same run.
        let again = dir.join("again");
        let after = run(&again, &[], &["--flush-subnormals"]);
        assert!(after.status.success(), "{}", stderr(&after));
        assert_eq!(traces(&again), without);
        // A gradient and an inversion say it in their own records.
        let dt = info(&kept)["dt"].as_f64().unwrap();
        let guess = dir.join("guess.toml");
        let slower = PRECURSORS
            .replace("vp = 2000.0", "vp = 2040.0")
            .replace("duration = 0.04", &format!("duration = 0.04\ndt = {dt:?}"));
        fs::write(
            &guess,
            slower + "\n[inversion]\nobserved = \"shots\"\niterations = 0\n",
        )
        .unwrap();
        let guess = guess.to_str().unwrap();
        let shots = dir.join("shots");
        let shot = run(&shots, &[], &["--shots"]);
        assert!(shot.status.success(), "{}", stderr(&shot));
        let wrote = |command: &[&str], record: &str| {
            let out = dir.join(command[0]);
            let mut args = command.to_vec();
            args.extend([guess, "--out", out.to_str().unwrap(), "--flush-subnormals"]);
            let done = vibe(&args);
            assert!(done.status.success(), "{}", stderr(&done));
            let record: serde_json::Value =
                serde_json::from_slice(&fs::read(out.join(record)).unwrap()).unwrap();
            assert_eq!(record["subnormals"], "flushed", "{command:?}");
        };
        wrote(
            &["gradient", "--observed", kept.to_str().unwrap()],
            "gradient.json",
        );
        wrote(&["invert"], "inversion.json");
    } else {
        assert!(!asked.status.success());
        assert!(stderr(&asked).contains("x86-64"), "{}", stderr(&asked));
        assert!(!flushed.join("run.json").exists());
    }

    // Where this process's CPU wouldn't do the stepping, or mustn't differ from others.
    let refused = [
        (
            vec!["run", config, "--gpu"],
            "a GPU keeps subnormal numbers",
        ),
        (
            vec!["gradient", config, "--observed", "x", "--gpu"],
            "a GPU keeps subnormal numbers",
        ),
        (
            vec!["invert", config, "--gpu"],
            "a GPU keeps subnormal numbers",
        ),
        (
            vec!["run", config, "--remote", "nowhere"],
            "a run server flushes if",
        ),
        (vec!["remote", "nowhere", "list"], "a run server flushes if"),
        (
            vec!["invert", config, "--worker", "x"],
            "every worker keeps",
        ),
        (vec!["worker"], "every worker keeps"),
    ];
    for (mut args, why) in refused {
        args.push("--flush-subnormals");
        let out = vibe(&args);
        assert!(!out.status.success(), "{args:?}");
        assert!(stderr(&out).contains(why), "{args:?}: {}", stderr(&out));
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn run_fires_shots_one_at_a_time() {
    let dir = scratch("shots");
    let config = dir.join("two.toml");
    let two = TINY.replace(
        "[receivers]",
        "[[source]]\nposition = [60.0, 120.0, 60.0]\nforce = [0.0, 0.0, 1e9]\n\
         wavelet = { kind = \"ricker\", frequency = 10.0 }\n[receivers]",
    );
    fs::write(&config, two).unwrap();
    let out_dir = dir.join("out");
    let out = vibe(&[
        "run",
        config.to_str().unwrap(),
        "--out",
        out_dir.to_str().unwrap(),
        "--quiet",
        "--shots",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    for (shot, at) in [
        ("shot-000", [120.0, 120.0, 60.0]),
        ("shot-001", [60.0, 120.0, 60.0]),
    ] {
        assert!(out_dir.join(shot).join("vz.npy").is_file(), "{shot}");
        let info: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out_dir.join(shot).join("run.json")).unwrap())
                .unwrap();
        let sources = info["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 1, "{shot}");
        assert_eq!(sources[0]["position"], serde_json::json!(at), "{shot}");
        // Each shot is a run of its own, and so is its speed.
        let steps = info["steps"].as_u64().unwrap();
        records_its_speed(&info, 24 * 24 * 20 * steps, 1.0);
    }
    assert!(!out_dir.join("shot-002").exists());
    fs::remove_dir_all(dir).unwrap();
}

/// The gradient of a model's misfit to traces another model recorded.
#[test]
fn gradient_writes_one_array_per_parameter() {
    let dir = scratch("gradient");
    // The same time step for both, or the samples wouldn't line up.
    let tiny = TINY.replace("duration = 0.05", "duration = 0.05\ndt = 6e-4");
    let truth = dir.join("truth.toml");
    fs::write(&truth, &tiny).unwrap();
    let observed = dir.join("observed");
    let out = vibe(&[
        "run",
        truth.to_str().unwrap(),
        "--out",
        observed.to_str().unwrap(),
        "--quiet",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let guess = dir.join("guess.toml");
    fs::write(&guess, tiny.replace("vp = 2000.0", "vp = 2100.0")).unwrap();
    let grad = dir.join("grad");
    let args = |observed: &Path| {
        vibe(&[
            "gradient",
            guess.to_str().unwrap(),
            "--observed",
            observed.to_str().unwrap(),
            "--out",
            grad.to_str().unwrap(),
            "--balance",
        ])
    };
    let out = args(&observed);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(
        stderr(&out).contains("memory --gradient"),
        "{}",
        stderr(&out)
    );
    for name in ["vp", "vs", "rho"] {
        let bytes = fs::read(grad.join(format!("grad_{name}.npy"))).unwrap();
        assert!(bytes.starts_with(b"\x93NUMPY"), "grad_{name}.npy");
        assert!(bytes.len() > 4 * 24 * 24 * 20, "grad_{name}.npy");
    }
    // None for quality factors the model hasn't got.
    assert!(!grad.join("grad_inverse_qp.npy").exists());
    assert!(!grad.join("grad_inverse_qs.npy").exists());
    assert!(grad.join("vz.npy").is_file());
    let info: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(grad.join("gradient.json")).unwrap()).unwrap();
    assert!(info["misfit"].as_f64().unwrap() > 0.0, "{info}");
    assert_eq!(info["weights"].as_array().unwrap().len(), 2);
    // TINY's receivers are clear of the layers.
    assert_eq!(info["receivers_next_to_layers"], 0, "vz is read along z");
    assert!(info["strategy"]["checkpoints"]["every"].is_u64(), "{info}");
    // How fast it went, counted in forward runs as the planner counts a gradient.
    let checkpoints = vibe_rations::gradient::Strategy::default();
    let cells = 24 * 24 * 20 * steps_of(&grad.join("run.json"));
    let runs = vibe_rations::speed::gradient_runs(false, &checkpoints);
    records_its_speed(&info, cells, runs);
    assert!(info["setup_seconds"].as_f64().unwrap() > 0.0, "{info}");
    assert_eq!(info["order"], 8, "{info}");
    assert_eq!(info["points"], serde_json::json!([24, 24, 20]), "{info}");
    assert!(
        info["kernels"].is_string() && info["device"].is_null(),
        "{info}"
    );
    // Rebuilding the forward wavefield backwards instead: the same misfit.
    let rebuilt = dir.join("rebuilt");
    let out = vibe(&[
        "gradient",
        guess.to_str().unwrap(),
        "--observed",
        observed.to_str().unwrap(),
        "--out",
        rebuilt.to_str().unwrap(),
        "--balance",
        "--reconstruct",
        "--segment",
        "7",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("--reconstruct"), "{}", stderr(&out));
    let again: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(rebuilt.join("gradient.json")).unwrap()).unwrap();
    assert_eq!(again["misfit"], info["misfit"]);
    assert_eq!(again["strategy"]["reconstruct"]["segment"], 7, "{again}");
    // Which the planner times at REBUILT times a gradient that replays checkpoints.
    records_its_speed(&again, cells, runs * vibe_rations::speed::REBUILT);
    // The observed traces must be there, sampled as the receivers record.
    fs::write(&guess, TINY.replace("vp = 2000.0", "vp = 2100.0")).unwrap();
    let out = args(&observed);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("same [time] dt"), "{}", stderr(&out));
    fs::write(&guess, tiny.replace("vp = 2000.0", "vp = 2100.0")).unwrap();
    fs::remove_file(observed.join("p.npy")).unwrap();
    let out = args(&observed);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("p.npy"), "{}", stderr(&out));
    fs::remove_dir_all(dir).unwrap();
}

/// A model that attenuates has its gradient too, replayed from checkpoints that lie further
/// apart (each holds the mechanisms' memory); rebuilt backwards it is refused, by `memory`
/// as by `gradient`, since a step in such a medium can't be taken back.
#[test]
fn gradient_takes_a_model_that_attenuates() {
    let dir = scratch("gradient-q");
    let lossy = TINY
        .replace("duration = 0.05", "duration = 0.05\ndt = 6e-4")
        .replace("rho = 2000.0", "rho = 2000.0\nqp = 80.0\nqs = 40.0");
    let truth = dir.join("truth.toml");
    fs::write(&truth, &lossy).unwrap();
    let observed = dir.join("observed");
    let out = vibe(&[
        "run",
        truth.to_str().unwrap(),
        "--out",
        observed.to_str().unwrap(),
        "--quiet",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let guess = dir.join("guess.toml");
    fs::write(&guess, lossy.replace("vp = 2000.0", "vp = 2100.0")).unwrap();
    let grad = dir.join("grad");
    let gradient = |more: &[&str]| {
        let mut args = vec![
            "gradient",
            guess.to_str().unwrap(),
            "--observed",
            observed.to_str().unwrap(),
            "--out",
            grad.to_str().unwrap(),
        ];
        args.extend(more);
        vibe(&args)
    };
    let out = gradient(&[]);
    assert!(out.status.success(), "{}", stderr(&out));
    // With the model's own three, the gradient for 1/Qp and 1/Qs.
    for name in ["vp", "vs", "rho", "inverse_qp", "inverse_qs"] {
        let bytes = fs::read(grad.join(format!("grad_{name}.npy"))).unwrap();
        assert!(bytes.len() > 4 * 24 * 24 * 20, "grad_{name}.npy");
        let values = bytes[bytes.len() - 4 * 24 * 24 * 20..].as_chunks::<4>().0;
        assert!(
            values.iter().any(|v| f32::from_le_bytes(*v) != 0.0),
            "grad_{name}.npy is all zeros"
        );
    }
    let info: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(grad.join("gradient.json")).unwrap()).unwrap();
    assert!(info["misfit"].as_f64().unwrap() > 0.0, "{info}");
    // Three mechanisms: a checkpoint every ⌈√(9N)⌉ steps where an elastic run's are ⌈√(3N)⌉
    // apart.
    let steps = steps_of(&grad.join("run.json")) as f64;
    assert_eq!(
        info["strategy"]["checkpoints"]["every"],
        (9.0 * steps).sqrt().ceil() as u64,
        "{info}"
    );
    for flag in ["--reconstruct", "--surface"] {
        let out = gradient(&[flag]);
        assert!(!out.status.success(), "{flag}");
        let err = stderr(&out);
        assert!(err.contains("can't be taken back"), "{flag}: {err}");
        let out = vibe(&["memory", guess.to_str().unwrap(), "--gradient", flag]);
        assert!(!out.status.success(), "{flag}");
        let err = stderr(&out);
        assert!(err.contains("can't be taken back"), "{flag}: {err}");
    }
    let out = vibe(&["memory", guess.to_str().unwrap(), "--gradient"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let said = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(said.contains("the mechanisms'"), "{said}");
    assert!(said.contains("5 for 1/Q"), "{said}");
    assert!(!said.contains("--reconstruct"), "{said}");
    fs::remove_dir_all(dir).unwrap();
}

/// An inversion in a model that attenuates, Qp and Qs held: an iteration lowers the misfit,
/// its gradients replaying checkpoints, alone as with a second worker in another process,
/// which is sent what the model loses and gives the same model bit for bit; told to rebuild
/// the forward wavefield it is refused, by `memory` too.
#[test]
fn invert_takes_a_model_that_attenuates() {
    let dir = scratch("invert-q");
    let survey = TINY
        .replace("duration = 0.05", "duration = 0.05\ndt = 6e-4")
        .replace("pml_width = 8", "pml_width = 8\npml_vp_max = 2500.0")
        .replace("rho = 2000.0", "rho = 2000.0\nqp = 80.0\nqs = 40.0")
        .replace(
            "[receivers]",
            "[[source]]\nposition = [150.0, 110.0, 60.0]\nforce = [0.0, 0.0, 1e9]\n\
             wavelet = { kind = \"ricker\", frequency = 14.0 }\n[receivers]",
        );
    let truth = dir.join("truth.toml");
    fs::write(&truth, &survey).unwrap();
    let observed = dir.join("observed");
    let out = vibe(&[
        "run",
        truth.to_str().unwrap(),
        "--out",
        observed.to_str().unwrap(),
        "--quiet",
        "--shots",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let guess = dir.join("guess.toml");
    let inversion = |more: &str| {
        survey.replace("vp = 2000.0", "vp = 2080.0")
            + &format!("\n[inversion]\nobserved = \"observed\"\niterations = 1\n{more}\n")
    };
    fs::write(&guess, inversion("")).unwrap();
    let (alone, spread) = (dir.join("alone"), dir.join("spread"));
    let worker = format!("'{}' worker", env!("CARGO_BIN_EXE_vibe-rations"));
    for (out, extra) in [(&alone, None), (&spread, Some(worker.as_str()))] {
        let mut args = vec![
            "invert",
            guess.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ];
        args.extend(extra.map(|w| ["--worker", w]).into_iter().flatten());
        let run = vibe(&args);
        let err = stderr(&run);
        assert!(run.status.success(), "{err}");
        assert!(err.contains("iteration   1"), "{err}");
        if extra.is_some() {
            assert!(
                err.contains("gradient runs replay checkpoints on every worker"),
                "{err}"
            );
        }
    }
    for name in ["vp.npy", "vs.npy", "rho.npy"] {
        let read = |dir: &Path| fs::read(dir.join(name)).unwrap();
        assert!(read(&alone) == read(&spread), "{name} differs");
    }
    let info: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(alone.join("inversion.json")).unwrap()).unwrap();
    let iterations = info["iterations"].as_array().unwrap();
    let (start, now) = (
        info["starting_misfit"].as_f64().unwrap(),
        iterations[0]["misfit"].as_f64().unwrap(),
    );
    assert!(now < start, "{now} vs {start}");
    // Counted as replays: two trials' forward runs a shot, and a gradient a shot at the
    // start and after the step.
    let trials = iterations[0]["trials"].as_u64().unwrap() as f64;
    let replayed = vibe_rations::gradient::Strategy::default();
    let gradient = vibe_rations::speed::gradient_runs(false, &replayed);
    let cells = 24 * 24 * 20 * steps_of(&observed.join("shot-000/run.json"));
    records_its_speed(&info, cells, 2.0 * trials + 4.0 * gradient);

    let plan = vibe(&["memory", "--invert", guess.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&plan.stdout).into_owned();
    assert!(plan.status.success(), "{}", stderr(&plan));
    assert!(text.contains("the mechanisms'"), "{text}");
    assert!(!text.contains("reconstruct"), "{text}");
    fs::write(&guess, inversion("reconstruct = true")).unwrap();
    for command in [
        vec![
            "invert",
            guess.to_str().unwrap(),
            "--out",
            alone.to_str().unwrap(),
        ],
        vec!["memory", "--invert", guess.to_str().unwrap()],
    ] {
        let out = vibe(&command);
        assert!(!out.status.success(), "{command:?}");
        let err = stderr(&out);
        assert!(err.contains("can't be taken back"), "{command:?}: {err}");
    }
    fs::remove_dir_all(dir).unwrap();
}

/// An inversion for the quality factors themselves: from a start that loses otherwise than
/// the model the traces came from, an iteration lowers the misfit and writes other qp.npy
/// and qs.npy than it started from, the speeds as they were; a second worker in another
/// process, which sends the gradient for 1/Qp and 1/Qs back with the rest, gives the same
/// files.
#[test]
fn invert_takes_the_quality_factors_as_unknowns() {
    let dir = scratch("invert-for-q");
    let survey = |qp: f64, qs: f64| {
        TINY.replace("duration = 0.05", "duration = 0.05\ndt = 6e-4")
            .replace("pml_width = 8", "pml_width = 8\npml_vp_max = 2500.0")
            .replace(
                "rho = 2000.0",
                &format!("rho = 2000.0\nqp = {qp:?}\nqs = {qs:?}"),
            )
            .replace(
                "[receivers]",
                "[[source]]\nposition = [150.0, 110.0, 60.0]\nforce = [0.0, 0.0, 1e9]\n\
                 wavelet = { kind = \"ricker\", frequency = 14.0 }\n[receivers]",
            )
    };
    let truth = dir.join("truth.toml");
    fs::write(&truth, survey(80.0, 40.0)).unwrap();
    let observed = dir.join("observed");
    let out = vibe(&[
        "run",
        truth.to_str().unwrap(),
        "--out",
        observed.to_str().unwrap(),
        "--quiet",
        "--shots",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let guess = dir.join("guess.toml");
    let inversion = survey(50.0, 60.0)
        + "\n[inversion]\nobserved = \"observed\"\niterations = 1\n\
           parameters = [\"qp\", \"qs\"]\nqp_range = [20.0, inf]\nqs_range = [15.0, 500.0]\n";
    fs::write(&guess, inversion).unwrap();
    let (alone, spread) = (dir.join("alone"), dir.join("spread"));
    let worker = format!("'{}' worker", env!("CARGO_BIN_EXE_vibe-rations"));
    for (out, extra) in [(&alone, None), (&spread, Some(worker.as_str()))] {
        let mut args = vec![
            "invert",
            guess.to_str().unwrap(),
            "--out",
            out.to_str().unwrap(),
        ];
        args.extend(extra.map(|w| ["--worker", w]).into_iter().flatten());
        let run = vibe(&args);
        let err = stderr(&run);
        assert!(run.status.success(), "{err}");
        assert!(err.contains("iteration   1"), "{err}");
    }
    for name in ["vp.npy", "vs.npy", "rho.npy", "qp.npy", "qs.npy"] {
        let read = |dir: &Path| fs::read(dir.join(name)).unwrap();
        assert!(read(&alone) == read(&spread), "{name} differs");
    }
    // The quality factors moved off 50 and 60 somewhere, within their bounds, and the
    // speeds nowhere.
    let values = |name: &str| vibe_rations::npy::read(&alone.join(name)).unwrap().1;
    let (qp, qs) = (values("qp.npy"), values("qs.npy"));
    assert!(qp.iter().any(|&q| q != 50.0) && qs.iter().any(|&q| q != 60.0));
    assert!(qp.iter().all(|&q| q >= 20.0 * (1.0 - 1e-6)), "{qp:?}");
    assert!(
        qs.iter()
            .all(|&q| (15.0 * (1.0 - 1e-6)..=500.0 * (1.0 + 1e-6)).contains(&q)),
        "{qs:?}"
    );
    assert!(values("vp.npy").iter().all(|&v| v == 2000.0));
    assert!(values("vs.npy").iter().all(|&v| v == 1000.0));
    let info: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(alone.join("inversion.json")).unwrap()).unwrap();
    let iterations = info["iterations"].as_array().unwrap();
    let (start, now) = (
        info["starting_misfit"].as_f64().unwrap(),
        iterations[0]["misfit"].as_f64().unwrap(),
    );
    assert!(now < start, "{now} vs {start}");
    let plan = vibe(&["memory", "--invert", guess.to_str().unwrap()]);
    assert!(plan.status.success(), "{}", stderr(&plan));
    fs::remove_dir_all(dir).unwrap();
}

/// An inversion of two shots another model recorded, one iteration: the model and the
/// history come out, and a configuration without [inversion] is refused.
#[test]
fn invert_writes_the_model_and_its_history() {
    let dir = scratch("invert");
    let survey = TINY
        .replace("duration = 0.05", "duration = 0.05\ndt = 6e-4")
        .replace("pml_width = 8", "pml_width = 8\npml_vp_max = 2500.0")
        .replace(
            "[receivers]",
            "[[source]]\nposition = [150.0, 110.0, 60.0]\nforce = [0.0, 0.0, 1e9]\n\
             wavelet = { kind = \"ricker\", frequency = 10.0 }\n[receivers]",
        );
    let truth = dir.join("truth.toml");
    fs::write(&truth, &survey).unwrap();
    let observed = dir.join("observed");
    let out = vibe(&[
        "run",
        truth.to_str().unwrap(),
        "--out",
        observed.to_str().unwrap(),
        "--quiet",
        "--shots",
    ]);
    assert!(out.status.success(), "{}", stderr(&out));
    let guess = dir.join("guess.toml");
    let model_out = dir.join("inverted");
    fs::write(
        &guess,
        survey.replace("vp = 2000.0", "vp = 2080.0")
            + "\n[inversion]\nobserved = \"observed\"\niterations = 1\n",
    )
    .unwrap();
    let out = vibe(&[
        "invert",
        guess.to_str().unwrap(),
        "--out",
        model_out.to_str().unwrap(),
    ]);
    let err = stderr(&out);
    assert!(out.status.success(), "{err}");
    assert!(err.contains("iteration   1"), "{err}");
    assert!(err.contains("memory --invert"), "{err}");
    let plan = vibe(&["memory", "--invert", guess.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&plan.stdout).into_owned();
    assert!(plan.status.success(), "{}", stderr(&plan));
    for part in [
        "observed traces of 2 shot(s)",
        "L-BFGS: 5 pairs",
        "free nodes",
    ] {
        assert!(text.contains(part), "no {part} in\n{text}");
    }
    // Shaped like model files, (nz, ny, nx), and changed from the start somewhere.
    let mut moved = false;
    for (name, start) in [("vp", 2080.0), ("vs", 1000.0), ("rho", 2000.0)] {
        let (shape, values) =
            vibe_rations::npy::read(&model_out.join(format!("{name}.npy"))).unwrap();
        assert_eq!(shape, vec![20, 24, 24], "{name}.npy");
        moved |= values.iter().any(|&v| v != start);
    }
    assert!(moved, "the inverted model is the starting one");
    let info: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(model_out.join("inversion.json")).unwrap())
            .unwrap();
    let iterations = info["iterations"].as_array().unwrap();
    assert_eq!(iterations.len(), 1, "{info}");
    let (start, now) = (
        info["starting_misfit"].as_f64().unwrap(),
        iterations[0]["misfit"].as_f64().unwrap(),
    );
    assert!(now < start, "{now} vs {start}");
    assert!(info["memory_bytes"].as_u64().unwrap() > 0, "{info}");
    // How fast its runs went, in forward runs: the line search's trials, a forward run per
    // shot each, and a gradient per shot at the start and after the step, rebuilding the
    // forward wavefield (the default).
    let trials = iterations[0]["trials"].as_u64().unwrap() as f64;
    let rebuilt = vibe_rations::gradient::Strategy::Reconstruct { segment: None };
    let gradient = vibe_rations::speed::gradient_runs(false, &rebuilt);
    let cells = 24 * 24 * 20 * steps_of(&observed.join("shot-000/run.json"));
    records_its_speed(&info, cells, 2.0 * trials + 4.0 * gradient);
    assert!(info["setup_seconds"].as_f64().unwrap() > 0.0, "{info}");
    assert_eq!(info["order"], 8, "{info}");
    assert_eq!(info["points"], serde_json::json!([24, 24, 20]), "{info}");

    // Spread over a second worker in another process (`vibe-rations worker`), each taking a
    // shot: the model the same bit for bit as on one, both replaying checkpoints, and both
    // rebuilding from the band when told to.
    for reconstruct in [false, true] {
        fs::write(
            &guess,
            survey.replace("vp = 2000.0", "vp = 2080.0")
                + &format!(
                    "\n[inversion]\nobserved = \"observed\"\niterations = 1\n\
                     reconstruct = {reconstruct}\n"
                ),
        )
        .unwrap();
        let (alone, spread) = (dir.join("alone"), dir.join("spread"));
        let worker = format!("'{}' worker", env!("CARGO_BIN_EXE_vibe-rations"));
        for (out, extra) in [(&alone, None), (&spread, Some(worker.as_str()))] {
            let mut args = vec![
                "invert",
                guess.to_str().unwrap(),
                "--out",
                out.to_str().unwrap(),
            ];
            args.extend(extra.map(|w| ["--worker", w]).into_iter().flatten());
            let run = vibe(&args);
            let err = stderr(&run);
            assert!(run.status.success(), "{err}");
            assert_eq!(err.contains("shots spread over"), extra.is_some());
            if extra.is_some() {
                let how = if reconstruct { "rebuild" } else { "replay" };
                assert!(err.contains(&format!("gradient runs {how}")), "{err}");
            }
        }
        for name in ["vp.npy", "vs.npy", "rho.npy"] {
            let read = |dir: &Path| fs::read(dir.join(name)).unwrap();
            assert!(read(&alone) == read(&spread), "{name} differs");
        }
    }

    // Two stages: time shifts of low-passed traces, then the L2 misfit of the traces as
    // recorded, an iteration each.
    fs::write(
        &guess,
        survey.replace("vp = 2000.0", "vp = 2080.0")
            + "\n[inversion]\nobserved = \"observed\"\nmisfit = \"traveltime\"\n\
               [[inversion.stage]]\nmax_frequency = 8.0\niterations = 1\n\
               [[inversion.stage]]\nmisfit = \"l2\"\niterations = 1\n\
               [[inversion.stage]]\nmax_frequency = 6.0\niterations = 0\n",
    )
    .unwrap();
    let out = vibe(&[
        "invert",
        guess.to_str().unwrap(),
        "--out",
        model_out.to_str().unwrap(),
    ]);
    let err = stderr(&out);
    assert!(out.status.success(), "{err}");
    assert!(
        err.contains("stage 1: traveltime misfit below 8 Hz"),
        "{err}"
    );
    assert!(err.contains("stage 2: l2 misfit, 1 iteration"), "{err}");
    let info: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(model_out.join("inversion.json")).unwrap())
            .unwrap();
    let stages = info["stages"].as_array().unwrap();
    // The last stage takes no step, but it was begun.
    assert_eq!(stages.len(), 3, "{info}");
    assert_eq!(stages[0]["misfit"], "traveltime", "{info}");
    assert_eq!(
        stages[1]["max_frequency"],
        serde_json::Value::Null,
        "{info}"
    );
    let iterations = info["iterations"].as_array().unwrap();
    let stage_of: Vec<u64> = iterations
        .iter()
        .map(|i| i["stage"].as_u64().unwrap())
        .collect();
    assert_eq!(stage_of, vec![0, 1], "{info}");
    let plan = vibe(&["memory", "--invert", guess.to_str().unwrap()]);
    let text = String::from_utf8_lossy(&plan.stdout).into_owned();
    assert!(text.contains("the misfits' own arrays"), "{text}");
    // Iterations belong to the stages when there are any.
    fs::write(
        &guess,
        survey.clone()
            + "\n[inversion]\nobserved = \"observed\"\niterations = 2\n\
               [[inversion.stage]]\niterations = 1\n",
    )
    .unwrap();
    let out = vibe(&["invert", guess.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("each [[inversion.stage]]"),
        "{}",
        stderr(&out)
    );

    // Without [inversion] there is nothing to do.
    let out = vibe(&["invert", truth.to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("[inversion]"), "{}", stderr(&out));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reports_a_typo_and_fails() {
    let dir = scratch("typo");
    let config = dir.join("typo.toml");
    fs::write(&config, TINY.replace("duration", "duraton")).unwrap();
    let out = vibe(&["check", config.to_str().unwrap()]);
    let err = stderr(&out);
    assert!(!out.status.success());
    assert!(
        err.starts_with("error:") && err.contains("duraton"),
        "{err}"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reports_a_missing_file_and_fails() {
    let out = vibe(&["check", Path::new("no/such.toml").to_str().unwrap()]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("reading no/such.toml"),
        "{}",
        stderr(&out)
    );
}

/// A SEG-Y file of IEEE floats (format 5): `traces` columns of samples.
fn segy(path: &Path, traces: &[Vec<f32>]) {
    let mut b = vec![0u8; 3600];
    b[3220..3222].copy_from_slice(&(traces[0].len() as i16).to_be_bytes());
    b[3224..3226].copy_from_slice(&5i16.to_be_bytes());
    for t in traces {
        b.extend_from_slice(&[0u8; 240]);
        b.extend(t.iter().flat_map(|v| v.to_be_bytes()));
    }
    fs::write(path, b).unwrap();
}

#[test]
fn extrude_makes_model_files_a_configuration_can_use() {
    let dir = scratch("extrude");
    // 61 traces of 41 samples 1 m apart, in km/s and g/cm³: water down to 10 m over a solid
    // whose S speed grows to the right.
    let section = |water: f32, solid: &dyn Fn(usize) -> f32| -> Vec<Vec<f32>> {
        (0..61)
            .map(|t| {
                (0..41)
                    .map(|s| if s <= 10 { water } else { solid(t) })
                    .collect()
            })
            .collect()
    };
    segy(&dir.join("vp.sgy"), &section(1.5, &|_| 2.5));
    segy(
        &dir.join("vs.sgy"),
        &section(0.0, &|t| 1.0 + 0.01 * t as f32),
    );
    segy(&dir.join("rho.sgy"), &section(1.0, &|_| 2.2));
    let path = |name: &str| dir.join(name).to_str().unwrap().to_owned();
    let (vp, vs, rho, model) = (
        path("vp.sgy"),
        path("vs.sgy"),
        path("rho.sgy"),
        path("model"),
    );
    let common = [
        "extrude",
        &vp,
        &vs,
        &rho,
        "--input-spacing",
        "1",
        "--spacing",
        "2",
    ];
    let mut args = common.to_vec();
    args.extend([
        "--speed-scale",
        "1000",
        "--rho-scale",
        "1000",
        "--smooth",
        "4",
        "--out",
        &model,
    ]);
    let out = vibe(&args);
    assert!(out.status.success(), "{}", stderr(&out));
    let printed = String::from_utf8_lossy(&out.stdout);
    assert!(
        printed.contains("points = [31, <ny: any>, 21]"),
        "{printed}"
    );
    // Sections, (nz, nx), which the configuration below repeats over its 25 nodes along y.
    for name in ["vp", "vs", "rho"] {
        let file = dir.join("model").join(format!("{name}.npy"));
        let (shape, _) = vibe_rations::npy::read(&file).unwrap();
        assert_eq!(shape, [21, 31]);
    }
    // Smoothed, the S speeds still climb to the right, inside the range they had.
    let (_, speeds) = vibe_rations::npy::read(&dir.join("model/vs.npy")).unwrap();
    let solid: Vec<f32> = speeds.into_iter().filter(|&v| v > 0.0).collect();
    let [lo, hi] = [solid[0], solid[30]];
    assert!(1000.0 < lo && lo < hi && hi < 1600.0, "{lo} {hi}");
    // A configuration takes them as they are.
    let config = dir.join("model.toml");
    let toml = r#"
[grid]
points = [31, 25, 21]
spacing = 2.0
[time]
duration = 0.01
[boundary]
pml_width = 10
[model.files]
vp = "model/vp.npy"
vs = "model/vs.npy"
rho = "model/rho.npy"
[[source]]
position = [30.0, 24.0, 20.0]
force = [0.0, 0.0, 1.0]
wavelet = { kind = "ricker", frequency = 50.0 }
"#;
    fs::write(&config, toml).unwrap();
    let out = vibe(&["check", config.to_str().unwrap()]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stderr(&out).contains("vs 0–"), "{}", stderr(&out));
    // Smoothed through the slownesses, with Poisson's ratio capped: the cap raises the S
    // speeds below vp/√3, 1443 m/s (the left two thirds), to it, and leaves the faster ones.
    let hard = path("hard");
    let mut args = common.to_vec();
    args.extend([
        "--speed-scale",
        "1000",
        "--rho-scale",
        "1000",
        "--smooth",
        "4",
        "--slowness",
        "--max-poisson",
        "0.25",
        "--out",
        &hard,
    ]);
    let out = vibe(&args);
    assert!(out.status.success(), "{}", stderr(&out));
    let (_, speeds) = vibe_rations::npy::read(&dir.join("hard/vs.npy")).unwrap();
    let solid: Vec<f32> = speeds.into_iter().filter(|&v| v > 0.0).collect();
    let cap = 2500.0 / 3f32.sqrt();
    assert!((solid[0] - cap).abs() < 0.1, "{}", solid[0]);
    assert!(solid.iter().all(|&v| v > cap - 0.1 && v < 1600.0));
    // Slownesses need a smoothing length.
    let mut args = common.to_vec();
    args.extend(["--slowness", "--out", &hard]);
    assert!(!vibe(&args).status.success());
    // Two numbers or none.
    let mut args = common.to_vec();
    args.extend(["--x", "10", "--out", &model]);
    let out = vibe(&args);
    assert!(
        stderr(&out).contains("--x takes two numbers"),
        "{}",
        stderr(&out)
    );
    fs::remove_dir_all(dir).unwrap();
}

/// `gathers` turns SEG-Y receiver gathers into an inversion's shots: one a gather, every
/// airgun shot a receiver of pressure, a dead trace and a shot the gather lacks left out
/// (`live.npy`), the survey's sources and receivers in TOML that completes the run.
#[test]
fn gathers_turns_receiver_gathers_into_shots() {
    use vibe_rations::segy::{self, Trace, TraceHeader};

    let dir = scratch("gathers");
    fs::write(
        dir.join("line.toml"),
        r#"
[grid]
points = [101, 1, 41]
spacing = 10.0
[time]
duration = 0.6
[output]
record_every = 2
[boundary]
free_surface = true
pml_width = 10
[[model.layer]]
top = 0.0
vp = 1500.0
vs = 0.0
rho = 1030.0
[[model.layer]]
top = 200.0
vp = 2500.0
vs = 1200.0
rho = 2100.0
"#,
    )
    .unwrap();
    // Three shots along y = 0 in metres, 4 ms samples; a hydrophone at x 505 m, between
    // nodes, and a geophone at 800 m with the second shot dead and the third missing.
    let wiggle: Vec<f32> = (0..200).map(|k| ((k as f32) * 0.3).sin()).collect();
    let trace = |ffid: i32, x: f64, obs: f64, kind: i16, samples: Vec<f32>| Trace {
        header: TraceHeader {
            field_record: ffid,
            kind,
            source_x: x as i32,
            source_y: 0,
            receiver_x: obs as i32,
            receiver_y: 0,
            coordinate_scalar: 1,
            coordinate_units: 1,
            source_depth: 10,
            receiver_elevation: -190,
            elevation_scalar: 1,
            ..Default::default()
        },
        samples,
    };
    let shots = [(1, 200.0), (2, 400.0), (3, 700.0)];
    let hydrophone: Vec<Trace> = shots
        .iter()
        .map(|&(f, x)| trace(f, x, 505.0, 1, wiggle.clone()))
        .collect();
    let geophone = vec![
        trace(1, 200.0, 800.0, 1, wiggle.clone()),
        trace(2, 400.0, 800.0, 2, wiggle.clone()),
    ];
    segy::write(&dir.join("obs1_h.sgy"), 4000, &hydrophone).unwrap();
    segy::write(&dir.join("obs2_z.sgy"), 4000, &geophone).unwrap();
    fs::write(
        dir.join("gathers.toml"),
        r#"
config = "line.toml"
wavelet = { kind = "ricker", frequency = 10.0 }
[line]
from = [0.0, 0.0]
to = [1000.0, 0.0]
[[gather]]
file = "obs1_h.sgy"
component = "p"
name = "OBS1"
[[gather]]
file = "obs2_z.sgy"
component = "vz"
name = "OBS2"
"#,
    )
    .unwrap();
    let out = dir.join("out");
    let manifest = dir.join("gathers.toml");
    let done = vibe(&[
        "gathers",
        manifest.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    let said = stderr(&done);
    assert!(done.status.success(), "{said}");
    assert!(said.contains("OBS1's hydrophone at x = 505.0 m"), "{said}");
    assert!(said.contains("2 gathers, 3 shots"), "{said}");

    let read = |shot: &str, name: &str| {
        vibe_rations::npy::read(&out.join("observed").join(shot).join(name)).unwrap()
    };
    let (shape, _) = read("shot-000", "p.npy");
    let (times_shape, times) = read("shot-000", "time.npy");
    assert_eq!(shape, [3, times.len()]);
    assert_eq!(times_shape, [times.len()]);
    assert_eq!(read("shot-000", "live.npy").1, [1.0, 1.0, 1.0]);
    assert_eq!(read("shot-001", "live.npy").1, [1.0, 0.0, 0.0]);
    let (_, p) = read("shot-001", "p.npy");
    assert!(p[times.len()..].iter().all(|&v| v == 0.0));
    assert!(p[..times.len()].iter().any(|&v| v != 0.0));
    let sources = fs::read_to_string(out.join("sources.csv")).unwrap();
    assert_eq!(sources.lines().count(), 3, "{sources}");
    assert!(sources.lines().nth(2).unwrap().ends_with(",1"), "{sources}");
    assert_eq!(
        fs::read_to_string(out.join("receivers.csv"))
            .unwrap()
            .lines()
            .count(),
        4
    );

    // The survey completes the run, which then sets up as any other.
    let survey = fs::read_to_string(out.join("survey.toml")).unwrap();
    let line = fs::read_to_string(dir.join("line.toml")).unwrap();
    fs::write(dir.join("whole.toml"), format!("{line}\n{survey}")).unwrap();
    let checked = vibe(&["check", dir.join("whole.toml").to_str().unwrap()]);
    assert!(checked.status.success(), "{}", stderr(&checked));

    // A configuration with sources of its own is refused: the gathers give them.
    fs::write(dir.join("line.toml"), format!("{line}\n{survey}")).unwrap();
    let refused = vibe(&[
        "gathers",
        manifest.to_str().unwrap(),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert!(!refused.status.success());
    assert!(
        stderr(&refused).contains("has sources or receivers of its own"),
        "{}",
        stderr(&refused)
    );
    let _ = fs::remove_dir_all(&dir);
}
