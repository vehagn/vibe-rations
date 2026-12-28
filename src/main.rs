use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use clap::Parser;

use vibe_rations::cli::{
    CheckArgs, Cli, Command, ExtrudeArgs, GathersArgs, Gpu, GpuDriver, GpusArgs, GradientArgs,
    InvertArgs, MemoryArgs, PlanArgs, RemoteAction, RemoteArgs, RunArgs, ServeArgs, WorkerArgs,
};
use vibe_rations::config::{Config, shot_dir};
use vibe_rations::gradient::{Strategy, balancing_weights, gradient_with, l2_misfit};
use vibe_rations::inversion::{Compute, Inversion, Placement};
use vibe_rations::model::Files;
use vibe_rations::npy;
use vibe_rations::receiver::Receivers;
use vibe_rations::shots::Worker;
use vibe_rations::simulation::{self, Simulation};
use vibe_rations::slabs::Split;
use vibe_rations::speed::{self, Speed};
use vibe_rations::{gathers, machine, memory, remote, section, server, simd};

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let mut pool = rayon::ThreadPoolBuilder::new();
    if let Some(n) = cli.threads {
        pool = pool.num_threads(n);
    }
    if cli.flush_subnormals {
        flushing_fits(&cli.command)?;
        simd::flush_subnormals()?;
        // The pool's threads as this one, whatever flags the system starts a thread with.
        pool = pool.start_handler(|_| simd::flush_here());
    }
    if cli.threads.is_some() || cli.flush_subnormals {
        pool.build_global()?;
    }
    match cli.command {
        Command::Run(args) if args.remote.is_some() => run_remote(args),
        Command::Run(args) if args.slabs.is_some() => run_split(args),
        Command::Run(args) => run_here(args),
        Command::Plan(args) => plan(args),
        Command::Check(args) => check(args),
        Command::Serve(args) => serve(args),
        Command::Remote(args) => remote(args),
        Command::Memory(args) => memory(args),
        Command::Extrude(args) => extrude(args),
        Command::Gathers(args) => gathers(args),
        Command::Worker(args) => worker(args),
        Command::Invert(args) => invert(args),
        Command::Gradient(args) => gradient(args),
        Command::Gpus(args) => gpus(args),
    }
}

/// Refuses `--flush-subnormals` where it would do nothing, or harm. A GPU keeps subnormal
/// numbers, at no cost. A run server and a worker are processes of their own, which this
/// one's flags don't reach. And an inversion's shots must come out the same bits whichever
/// worker takes each (crate::shots), which no mix of flushing and keeping gives.
fn flushing_fits(command: &Command) -> Result<()> {
    let (gpu, why_not) = match command {
        Command::Run(args) if args.remote.is_some() => (false, Some(SERVER_DECIDES)),
        Command::Remote(_) => (false, Some(SERVER_DECIDES)),
        Command::Run(args) => (args.gpu.is_some(), None),
        Command::Gradient(args) => (args.gpu.is_some(), None),
        Command::Invert(args) if !args.worker.is_empty() => (false, Some(WORKERS_KEEP)),
        Command::Invert(args) => (args.gpu.is_some(), None),
        Command::Worker(_) => (false, Some(WORKERS_KEEP)),
        _ => (false, None),
    };
    ensure!(
        !gpu,
        "--flush-subnormals is for the CPU: a GPU keeps subnormal numbers, and loses no time \
         by it"
    );
    match why_not {
        Some(why) => anyhow::bail!(why),
        None => Ok(()),
    }
}

const SERVER_DECIDES: &str = "--flush-subnormals is for runs in this process: a run server \
     flushes if it was started with it (`vibe-rations --flush-subnormals serve`)";

const WORKERS_KEEP: &str = "--flush-subnormals is not for an inversion spread over workers: a \
     shot's results must be the same bits whichever worker takes it, so every worker keeps \
     subnormal numbers";

/// Asks a GPU driver for its GPUs and prints what it said, for a server that asked in this
/// process rather than its own (machine::in_processes).
fn gpus(args: GpusArgs) -> Result<()> {
    // A driver hung here outlives no server: once the one that asked has gone (this process
    // handed to another parent), so does this. One hung as it is loaded holds the loader's
    // lock, which a thread's start and `exit`'s handlers take, so the watch is under way
    // before the driver is loaded and ends the process with `_exit`, which takes none.
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn _exit(status: std::ffi::c_int) -> !;
        }
        let parent = std::os::unix::process::parent_id();
        let (started, watching) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = started.send(());
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                if std::os::unix::process::parent_id() != parent {
                    // SAFETY: ends the process at once, as a fault would.
                    unsafe { _exit(1) }
                }
            }
        });
        let _ = watching.recv();
    }
    let driver = match args.driver {
        GpuDriver::Cuda => machine::Driver::Cuda,
        GpuDriver::Opencl => machine::Driver::Opencl,
    };
    println!(
        "{}",
        machine::listing_line(machine::list_gpus(driver, args.free))
    );
    Ok(())
}

/// Runs a simulation on a machine running `vibe-rations serve` and fetches its results.
fn run_remote(args: RunArgs) -> Result<()> {
    let RunArgs {
        config,
        out,
        quiet,
        remote,
        port,
        detach,
        ..
    } = args;
    let target = remote.expect("a remote run");
    let cfg = Config::load(&config)?;
    let out = out.unwrap_or_else(|| cfg.output.dir.clone());
    let r = remote::connect(&target, port)?;
    // Nothing here asks for pictures, so the server runs it headless.
    let s = r.submit(&config)?;
    if let Some(info) = &s.info {
        for w in info["warnings"].as_array().into_iter().flatten() {
            eprintln!("warning: {}", w.as_str().unwrap_or_default());
        }
    }
    if detach {
        println!("{}", s.id);
        eprintln!(
            "started {id} on {target}, headless. Progress: `vibe-rations remote {target} list`; \
             results, once done: `vibe-rations remote {target} fetch {id}`",
            id = s.id
        );
        return Ok(());
    }
    eprintln!(
        "running {id} on {target}; if this stops, the run carries on, and \
         `vibe-rations remote {target} attach {id}` picks it up",
        id = s.id
    );
    finish(&r, &s.id, &out, quiet)?;
    Ok(())
}

/// Runs a simulation here, on the CPU or a GPU, all its sources at once or a shot at a time.
fn run_here(args: RunArgs) -> Result<()> {
    let RunArgs {
        config,
        out,
        quiet,
        shots,
        gpu,
        fma,
        ..
    } = args;
    let (cfg, mut sim, _) = load(&config, Kind::Run)?;
    let out = out.unwrap_or_else(|| cfg.output.dir.clone());
    // On a GPU the card fuses; the CPU's loops step nothing there.
    let fuse = |sim: &mut Simulation| match fma && gpu.is_none() {
        true => sim.fuse(),
        false => Ok(()),
    };
    fuse(&mut sim)?;
    report(&sim);
    let run = |sim: &mut Simulation, dir: &Path| -> Result<()> {
        if let Some(how) = gpu {
            run_on_gpu(sim, dir, how, fma, !quiet)?;
        } else {
            sim.run(Some(dir), !quiet)?;
        }
        sim.write_outputs(dir)
    };
    if shots {
        // Each shot sets up its own; this one would only hold memory.
        drop(sim);
        for s in 0..cfg.sources.len() {
            let mut shot = Simulation::new(&cfg.shot(s)?, base(&config))?;
            fuse(&mut shot)?;
            if !quiet {
                eprintln!("shot {} of {}", s + 1, cfg.sources.len());
            }
            run(&mut shot, &out.join(shot_dir(s)))?;
        }
    } else {
        run(&mut sim, &out)?;
    }
    eprintln!("wrote {}", out.display());
    Ok(())
}

/// Runs a simulation here on the CPU, split along x into slabs stepped side by side.
fn run_split(args: RunArgs) -> Result<()> {
    let RunArgs {
        config,
        out,
        quiet,
        slabs,
        ..
    } = args;
    let count = slabs.expect("a split run");
    let cfg = Config::load(&config)?;
    // The undivided run's plan: the slabs hold about as much, and their halos a little more.
    let m = memory_of(&cfg, &config, Kind::Run)?;
    if let Some(free) = memory::available() {
        let [need, available] = memory::human_pair(m.peak, free);
        ensure!(
            m.peak <= free,
            "{} needs {need} but only {available} is available:\n{}",
            config.display(),
            m.table()
        );
    }
    let mut split = Split::new(&cfg, base(&config), count)
        .with_context(|| format!("setting up {} in {count} slabs", config.display()))?;
    eprintln!("{}", split.info.summary());
    for w in &split.info.warnings {
        eprintln!("warning: {w}");
    }
    for (s, slab) in split.slabs().iter().enumerate() {
        let nodes = slab.nodes();
        eprintln!(
            "slab {s}: nodes {}..{} along x ({} m to {} m), {}",
            nodes.start,
            nodes.end,
            nodes.start as f64 * split.info.spacing[0],
            (nodes.end - 1) as f64 * split.info.spacing[0],
            memory::human(slab.memory_bytes() as u64)
        );
    }
    let out = out.unwrap_or_else(|| cfg.output.dir.clone());
    split.run(!quiet)?;
    split.write_outputs(&out)?;
    eprintln!("wrote {}", out.display());
    Ok(())
}

/// Prints the plan of a simulation, set up and allocating nothing.
fn plan(args: PlanArgs) -> Result<()> {
    let PlanArgs { config, json } = args;
    let cfg = Config::load(&config)?;
    let p = memory::preview(&cfg, Files::Dir(base(&config)))
        .with_context(|| format!("planning {}", config.display()))?;
    if json {
        println!("{}", serde_json::to_string_pretty(&p)?);
    } else {
        println!("{}", p.summary(memory::available()));
        for w in &p.warnings {
            eprintln!("warning: {w}");
        }
    }
    Ok(())
}

/// Sets a simulation up and reports it, without running it.
fn check(args: CheckArgs) -> Result<()> {
    let CheckArgs { config } = args;
    let (_, sim, _) = load(&config, Kind::Run)?;
    report(&sim);
    Ok(())
}

/// Keeps simulations for clients that come and go.
fn serve(args: ServeArgs) -> Result<()> {
    let ServeArgs {
        listen,
        data,
        page,
        log,
        forget_unstarted,
        forget_paused,
        allow_host,
    } = args;
    server::serve(server::Options {
        listen,
        data,
        page,
        log,
        forget: server::Forget {
            unstarted: forget_unstarted,
            paused: forget_paused,
        },
        allow: allow_host,
    })?;
    Ok(())
}

/// Looks after the runs on a machine running `vibe-rations serve`.
fn remote(args: RemoteArgs) -> Result<()> {
    let RemoteArgs {
        target,
        port,
        action,
    } = args;
    if let RemoteAction::Attach { id, .. }
    | RemoteAction::Fetch { id, .. }
    | RemoteAction::Cancel { id } = &action
    {
        ensure!(
            !id.trim().is_empty(),
            "the run's id is empty: `vibe-rations remote {target} list` shows the runs' \
             ids"
        );
    }
    let r = remote::connect(&target, port)?;
    match action {
        RemoteAction::Info => print!(
            "{}",
            remote::describe(&serde_json::from_value(r.info()?)?, machine::now())
        ),
        RemoteAction::List => {
            for s in r.runs()? {
                let done = if s.total_steps > 0 {
                    format!("{:.0}%", 100.0 * s.step as f64 / s.total_steps as f64)
                } else {
                    "-".into()
                };
                let left = match (s.phase, remote::seconds_left(&s)) {
                    (server::Phase::Running, Some(t)) => simulation::human_time(t),
                    _ => "-".into(),
                };
                println!(
                    "{:<40} {:<11} {:>5} {:>7}  {}{}",
                    s.id,
                    s.phase.name(),
                    done,
                    left,
                    match (&s.error, s.kind) {
                        (Some(e), _) => e.clone(),
                        (None, server::Kind::Inversion) => format!("{} (inversion)", s.name),
                        (None, server::Kind::Run) => s.name.clone(),
                    },
                    if s.headless || s.phase.finished() {
                        ""
                    } else {
                        " (watched)"
                    }
                );
            }
        }
        RemoteAction::Fetch { id, out } => {
            let out = out.unwrap_or_else(|| PathBuf::from("out").join(&id));
            let n = r.fetch(&id, &out)?;
            eprintln!("wrote {n} files to {}", out.display());
        }
        RemoteAction::Attach { id, out, quiet } => {
            let out = out.unwrap_or_else(|| PathBuf::from("out").join(&id));
            finish(&r, &id, &out, quiet)?;
        }
        RemoteAction::Cancel { id } => {
            r.delete(&id)?;
            eprintln!("deleted {id}");
        }
    }
    Ok(())
}

/// Prints the memory a run, a gradient or an inversion needs, part by part.
fn memory(args: MemoryArgs) -> Result<()> {
    let MemoryArgs {
        config,
        gradient,
        invert,
        strategy,
    } = args;
    let mut cfg = Config::load(&config)?;
    if invert {
        ensure!(
            strategy.segment.is_none(),
            "an inversion rebuilds in segments of the length that needs least memory; \
             --segment is for --gradient"
        );
        ensure!(
            !strategy.surface,
            "an inversion rebuilds from the band around the layers; --surface is for \
             --gradient"
        );
        let inversion = cfg
            .inversion
            .as_mut()
            .context("the configuration has no [inversion] section")?;
        if strategy.reconstruct {
            inversion.reconstruct = Some(true);
        }
    }
    let kind = match (gradient, invert) {
        (true, _) => Kind::Gradient(strategy.strategy()?),
        (_, true) => Kind::Invert,
        _ => Kind::Run,
    };
    let m = memory_of(&cfg, &config, kind)?;
    println!("{}", m.table());
    // The other way to get the forward fields back, for comparison; a model that attenuates
    // has the one.
    let other = match kind {
        Kind::Run => None,
        Kind::Gradient(_) if cfg.model.attenuates() => None,
        Kind::Gradient(Strategy::Checkpoints { .. }) => Some((
            Kind::Gradient(Strategy::Reconstruct { segment: None }),
            "with --reconstruct".to_string(),
        )),
        Kind::Gradient(Strategy::Reconstruct { .. }) => Some((
            Kind::Gradient(Strategy::Checkpoints { every: None }),
            "without --reconstruct".to_string(),
        )),
        Kind::Gradient(Strategy::Surface { .. }) => Some((
            Kind::Gradient(Strategy::Reconstruct { segment: None }),
            "with --reconstruct instead".to_string(),
        )),
        Kind::Invert if cfg.model.attenuates() => None,
        Kind::Invert => {
            let inversion = cfg.inversion.as_mut().expect("checked above");
            let other = !inversion.reconstructs(true);
            inversion.reconstruct = Some(other);
            Some((Kind::Invert, format!("with reconstruct = {other}")))
        }
    };
    if let Some((kind, flag)) = other {
        let o = memory_of(&cfg, &config, kind)?;
        println!("  {:>10}  at most {flag}", memory::human(o.peak));
    }
    if let Some(free) = memory::available() {
        println!("  {:>10}  available now", memory::human(free));
    }
    Ok(())
}

/// Makes model files from a 2D section in SEG-Y files.
/// Receiver gathers to an inversion's shots (crate::gathers).
fn gathers(args: GathersArgs) -> Result<()> {
    let GathersArgs { manifest, out } = args;
    let m = gathers::Manifest::load(&manifest)?;
    let base = base(&manifest);
    let survey = gathers::survey(&m, base)?;
    let (n, samples) = (survey.shots.len(), survey.times.len());
    let interval = survey
        .times
        .get(1)
        .map_or(survey.dt, |t| t - survey.times[0]);
    eprintln!(
        "{} gathers, {n} shots along {:.1} km of line; the OBS up to {:.0} m from it, the shots \
         up to {:.0} m",
        survey.stations.len(),
        survey.line.length / 1e3,
        survey
            .stations
            .iter()
            .fold(0.0, |m: f64, s| m.max(s.across.abs())),
        survey
            .shots
            .iter()
            .fold(0.0, |m: f64, s| m.max(s.across.abs())),
    );
    let spread = survey.shots.iter().fold(0.0, |m: f64, s| m.max(s.spread));
    if spread > 1.0 {
        eprintln!("warning: the gathers put one shot up to {spread:.1} m apart");
    }
    let bytes = 4 * n as u64 * samples as u64;
    eprintln!(
        "{samples} samples {:.3} ms apart (dt {:.4} ms): {} a shot, {} for all {} \
         (an inversion holds them all)",
        interval * 1e3,
        survey.dt * 1e3,
        memory::human(bytes),
        memory::human(bytes * survey.stations.len() as u64),
        survey.stations.len()
    );
    for w in &survey.warnings {
        eprintln!("warning: {w}");
    }
    let observed = out.join("observed");
    let mut dead = Vec::with_capacity(survey.stations.len());
    for (g, station) in survey.stations.iter().enumerate() {
        let shot = gathers::shot(&m, base, &survey, g)?;
        gathers::write_shot(&observed.join(shot_dir(g)), &survey, &shot)?;
        let live = shot.live.iter().filter(|&&l| l > 0.0).count();
        eprintln!(
            "{}: {} {} at x {:.0} m, z {:.0} m: {live} of {n} shots{}{}",
            shot_dir(g),
            station.name,
            station.component.name(),
            station.position[0],
            station.position[2],
            match shot.dead {
                0 => String::new(),
                d => format!(", {d} dead or silent"),
            },
            match station.repeated {
                0 => String::new(),
                r => format!(", {r} repeated"),
            },
        );
        dead.push(shot.dead);
    }
    std::fs::write(out.join("survey.toml"), &survey.toml)
        .with_context(|| format!("writing {}", out.join("survey.toml").display()))?;
    let (sources, receivers) = gathers::tables(&survey, &dead);
    std::fs::write(out.join("sources.csv"), sources)?;
    std::fs::write(out.join("receivers.csv"), receivers)?;
    eprintln!(
        "wrote {}: append survey.toml to {} and set [inversion] observed to {}",
        out.display(),
        base.join(&m.config).display(),
        observed.display()
    );
    Ok(())
}

fn extrude(args: ExtrudeArgs) -> Result<()> {
    let ExtrudeArgs {
        vp,
        vs,
        rho,
        qp,
        qs,
        input_spacing,
        spacing,
        ny,
        x,
        z,
        speed_scale,
        rho_scale,
        smooth,
        slowness,
        max_poisson,
        out,
    } = args;
    let pair = |v: Option<Vec<f64>>, name: &str| -> Result<Option<[f64; 2]>> {
        v.map(|v| match v[..] {
            [from, to] => Ok([from, to]),
            _ => anyhow::bail!("--{name} takes two numbers, FROM,TO"),
        })
        .transpose()
    };
    let e = section::Extrusion {
        input_spacing,
        spacing,
        ny,
        x: pair(x, "x")?,
        z: pair(z, "z")?,
        speed_scale,
        rho_scale,
        smooth,
        slowness,
        max_poisson,
    };
    let [vp, vs, rho] = [&vp, &vs, &rho].map(|p| section::read_segy(p));
    let [qp, qs] = [&qp, &qs].map(|p| p.as_deref().map(section::read_segy).transpose());
    let (qp, qs) = (qp?, qs?);
    let m = section::extrude_with_q(&vp?, &vs?, &rho?, qp.as_ref(), qs.as_ref(), &e)?;
    std::fs::create_dir_all(&out).with_context(|| format!("creating {}", out.display()))?;
    let [nx, _, nz] = m.n;
    let mut names = vec!["vp", "vs", "rho"];
    for (name, values) in [("vp", &m.vp), ("vs", &m.vs), ("rho", &m.rho)] {
        npy::write(&out.join(format!("{name}.npy")), &m.shape, values)?;
    }
    for (name, values) in [("qp", &m.qp), ("qs", &m.qs)] {
        if let Some(values) = values {
            npy::write(&out.join(format!("{name}.npy")), &m.shape, values)?;
            names.push(name);
        }
    }
    let (what, ny) = match ny {
        Some(ny) => (format!("{nx} × {ny} × {nz} nodes"), ny.to_string()),
        None => (
            format!("sections of {nx} × {nz} nodes"),
            "<ny: any>".to_string(),
        ),
    };
    let range = |v: &[f32], solid: bool| {
        let it = v.iter().copied().filter(|&x| !solid || x > 0.0);
        let lo = it.clone().fold(f32::INFINITY, f32::min);
        format!("{lo:.0}–{:.0}", it.fold(0.0, f32::max))
    };
    // Quality factors where finite, qs where solid.
    let quality = |q: &Option<Vec<f32>>, name: &str| match q {
        Some(q) => {
            let solid = name == "qs";
            let it = q
                .iter()
                .zip(&m.vs)
                .filter(|&(q, &v)| q.is_finite() && (!solid || v > 0.0));
            let lo = it.clone().map(|(&q, _)| q).fold(f32::INFINITY, f32::min);
            let hi = it.map(|(&q, _)| q).fold(0.0, f32::max);
            format!(", {name} {lo:.1}–{hi:.1}")
        }
        None => String::new(),
    };
    let raised = match m.qp_raised {
        0 => String::new(),
        r => format!(" ({r} nodes' qp lowered so that their bulk modulus doesn't amplify)"),
    };
    println!(
        "wrote {}/{{{}}}.npy: {what} {spacing} m apart\n\
         vp {} m/s, vs {} m/s where solid ({} of {} nodes in a y plane fluid{}), \
         rho {} kg/m³{}{}{}\n\
         [grid]\npoints = [{nx}, {ny}, {nz}]\nspacing = {spacing:?}",
        out.display(),
        names.join(","),
        range(&m.vp, false),
        range(&m.vs, true),
        m.fluid_nodes,
        nx * nz,
        match m.hard_seabed_nodes {
            0 => String::new(),
            h => format!("; {h} solid ones holding fluid took the solid's averages alone"),
        },
        range(&m.rho, false),
        quality(&m.qp, "qp"),
        quality(&m.qs, "qs"),
        raised,
    );
    Ok(())
}

/// Takes shots of an inversion run elsewhere, over standard input and output.
fn worker(args: WorkerArgs) -> Result<()> {
    let WorkerArgs { gpu } = args;
    let compute = match gpu {
        Some(how) => gpu_compute(how)?,
        None => Compute::Cpu,
    };
    let host = std::fs::read_to_string("/etc/hostname")
        .map(|h| h.trim().to_string())
        .unwrap_or_else(|_| "?".into());
    let about = format!("{} on {host}", Worker::Here(compute).describe());
    eprintln!("worker: {about}");
    vibe_rations::shots::serve(std::io::stdin(), std::io::stdout(), compute, &about)?;
    Ok(())
}

/// Inverts observed traces for the model, stage by stage, writing it after each iteration.
fn invert(args: InvertArgs) -> Result<()> {
    let InvertArgs {
        config,
        out,
        gpu,
        cpu,
        worker,
    } = args;
    let (cfg, sim, planned) = load(&config, Kind::Invert)?;
    let out = out.unwrap_or_else(|| cfg.output.dir.clone());
    report(&sim);
    eprintln!(
        "inversion {} at most, with a gradient run per shot and L-BFGS's memory; \
         `vibe-rations memory --invert` itemises it",
        memory::human(planned.peak)
    );
    warn_next_to_layers(&sim);
    drop(sim);
    eprintln!(
        "the starting misfit and gradient, {} shot(s)",
        cfg.sources.len()
    );
    let placement = placement(&cfg, &config, planned.peak, gpu, cpu, &worker)?;
    let mut inversion = Inversion::from_config(&cfg, base(&config), placement)?;
    if gpu.is_some() {
        eprintln!("device    {}", inversion.device().unwrap_or_default());
    }
    eprintln!(
        "{} unknowns; misfit {:.6e}",
        inversion.unknowns(),
        inversion.misfit()
    );
    print_shots(&inversion);
    inversion.write_outputs(&out, None)?;
    iterate_stages(&mut inversion, &out)?;
    eprintln!("wrote {}", out.display());
    Ok(())
}

/// Where an inversion's shots run: the GPU `gpu` names or the CPU, the CPU beside it if
/// `cpu`, and each `vibe-rations worker` command in `workers`. `peak` is the inversion's
/// planned memory on its own.
fn placement(
    cfg: &Config,
    config: &Path,
    peak: u64,
    gpu: Option<Gpu>,
    cpu: bool,
    workers: &[String],
) -> Result<Placement> {
    let alone = gpu.is_none() && !cpu && workers.is_empty();
    // Never in a model that attenuates, where a step can't be taken back.
    let lossy = cfg.model.attenuates();
    let rebuilds = !lossy
        && cfg
            .inversion
            .as_ref()
            .is_some_and(|i| i.reconstructs(alone));
    if !alone {
        eprintln!(
            "the gradient runs {} on every worker",
            if rebuilds {
                "rebuild the forward wavefield from the band"
            } else if lossy {
                "replay checkpoints"
            } else {
                "replay checkpoints (reconstruct = true rebuilds them from the band)"
            }
        );
    }
    let compute = if let Some(how) = gpu {
        gpu_compute(how)?
    } else {
        Compute::Cpu
    };
    let mut others = Vec::new();
    if cpu {
        // The CPU's gradient runs are held beside the GPU's.
        let strategy = if rebuilds {
            Strategy::Reconstruct { segment: None }
        } else {
            Strategy::Checkpoints { every: None }
        };
        let both = peak + memory_of(cfg, config, Kind::Gradient(strategy))?.peak;
        if let Some(free) = memory::available() {
            ensure!(
                both <= free,
                "with the CPU beside the GPU the inversion needs {} but only {} is \
                 available",
                memory::human(both),
                memory::human(free)
            );
        }
        others.push(Worker::Here(Compute::Cpu));
    }
    for command in workers {
        let remote = vibe_rations::shots::Remote::start(command)?;
        others.push(Worker::Process(Box::new(remote)));
    }
    if !others.is_empty() {
        eprintln!("shots spread over:");
        eprintln!("  w0 {}", Worker::Here(compute).describe());
        for (w, worker) in others.iter().enumerate() {
            eprintln!("  w{} {}", w + 1, worker.describe());
        }
    }
    Ok(Placement { compute, others })
}

/// Runs an inversion's stages, from its first iteration, writing its outputs into `out`
/// after each iteration and at each stage's start.
fn iterate_stages(inversion: &mut Inversion, out: &Path) -> Result<()> {
    let stages = inversion.stages().to_vec();
    for (s, stage) in stages.iter().enumerate() {
        if s > 0 {
            inversion.begin_stage(s)?;
            // So that inversion.json lists every stage begun, even one that takes no
            // step.
            inversion.write_outputs(out, None)?;
        }
        let start = inversion.misfit();
        if stages.len() > 1 {
            eprintln!(
                "stage {}: {} misfit{}, {} iteration(s); misfit {start:.6e}",
                s + 1,
                stage.misfit.unwrap_or_default().name(),
                stage
                    .max_frequency
                    .map_or(String::new(), |f| format!(" below {f} Hz")),
                stage.iterations
            );
        }
        for _ in 0..stage.iterations {
            let Some(it) = inversion.iterate()? else {
                eprintln!("no step lowers the misfit further; ending the stage");
                break;
            };
            eprintln!(
                "iteration {:>3}: misfit {:.6e} ({:.1}% of the stage's start), step \
                 {:.2} after {} trial(s), largest change {:.1}%{}",
                it.iteration,
                it.misfit,
                100.0 * it.misfit / start,
                it.step,
                it.trials,
                100.0 * it.largest_change,
                if it.restarted { ", restarted" } else { "" }
            );
            print_shots(inversion);
            inversion.write_outputs(out, None)?;
        }
    }
    Ok(())
}

/// Writes the gradient of the L2 misfit to observed traces for vp, vs and ρ, and in a model
/// that attenuates for 1/Qp and 1/Qs.
fn gradient(args: GradientArgs) -> Result<()> {
    let GradientArgs {
        config,
        observed,
        out,
        balance,
        strategy,
        gpu,
    } = args;
    let strategy = strategy.strategy()?;
    let (cfg, mut sim, planned) = load(&config, Kind::Gradient(strategy))?;
    let out = out.unwrap_or_else(|| cfg.output.dir.clone());
    report(&sim);
    let (how, flag) = match strategy {
        Strategy::Checkpoints { .. } => ("the checkpoints", ""),
        Strategy::Reconstruct { .. } => ("the band around the layers", " --reconstruct"),
        Strategy::Surface { .. } => ("the surface inside the layers", " --surface"),
    };
    eprintln!(
        "gradient  {} at most, with {how} and the adjoint run; \
         `vibe-rations memory --gradient{flag}` itemises it",
        memory::human(planned.peak)
    );
    let next_to_layers = warn_next_to_layers(&sim);
    let data = read_observed(&sim.receivers, &observed)?;
    let r = &sim.receivers;
    let weights = if balance {
        balancing_weights(&data, &r.components)
    } else {
        vec![1.0; data.len()]
    };
    eprintln!(
        "running forward, then the adjoint back with the forward run {}",
        match strategy {
            Strategy::Checkpoints { .. } => "replayed",
            Strategy::Reconstruct { .. } => "rebuilt from the band",
            Strategy::Surface { .. } => "rebuilt inside the surface",
        }
    );
    let adjoint_source = |r: &Receivers| l2_misfit(&r.traces, &data, &weights);
    // The whole gradient, a GPU's opening too: the planner's forward runs a gradient takes
    // were measured so, from shots each opening the card afresh.
    let clock = Instant::now();
    let (run, device) = if let Some(how) = gpu {
        let (run, device) = gradient_on_gpu(&mut sim, adjoint_source, strategy, how)?;
        (run, Some(device))
    } else {
        (gradient_with(&mut sim, adjoint_source, strategy)?, None)
    };
    let seconds = clock.elapsed().as_secs_f64();
    sim.write_outputs(&out)?;
    let shape = sim.solver.grid().shape();
    let [vp, vs, rho] = run.gradient.velocities(sim.solver.model());
    let mut parts = vec![("vp", vp), ("vs", vs), ("rho", rho)];
    // Where the model attenuates, for its quality factors too: with respect to 1/Qp and
    // 1/Qs, which the misfit is nearly linear in, the speeds and the density held.
    if let Some([qp, qs]) = run.gradient.loss.clone() {
        parts.extend([("inverse_qp", qp), ("inverse_qs", qs)]);
    }
    for (name, values) in parts {
        let single: Vec<f32> = values.iter().map(|&v| v as f32).collect();
        npy::write(&out.join(format!("grad_{name}.npy")), &shape, &single)?;
    }
    // What the run held at its peak, with the observed traces: what the plan counts.
    let held = run.memory_bytes + 4 * data.iter().map(Vec::len).sum::<usize>();
    let info = &sim.info;
    let cells = sim.solver.grid().interior_len() as u64 * sim.steps as u64;
    let runs = speed::gradient_runs(device.is_some(), &run.strategy);
    let mut summary = serde_json::json!({
        "misfit": run.misfit,
        "weights": weights,
        "checkpoint_every": run.checkpoint_every,
        "strategy": run.strategy,
        "memory_bytes": held,
        "receivers_next_to_layers": next_to_layers,
        "points": info.points,
        "order": info.order,
        "kernels": info.kernels,
        "device": device,
        "setup_seconds": info.setup_seconds,
    });
    if !info.subnormals.kept() {
        summary["subnormals"] = serde_json::json!(info.subnormals);
    }
    speed::merge(&mut summary, &Speed::new(seconds, cells, runs));
    std::fs::write(
        out.join("gradient.json"),
        serde_json::to_string_pretty(&summary)? + "\n",
    )?;
    let how = match run.strategy {
        Strategy::Checkpoints { .. } => "checkpoints every",
        Strategy::Reconstruct { .. } => "rebuilt in segments of",
        Strategy::Surface { .. } => "rebuilt inside the surface in segments of",
    };
    eprintln!(
        "misfit {:.6e}; {how} {} steps; {} at most",
        run.misfit,
        run.checkpoint_every,
        memory::human(held as u64)
    );
    eprintln!("wrote {}", out.display());
    Ok(())
}

/// The observed traces in `dir` of each component the receivers `r` record, which must
/// share their sampling.
fn read_observed(r: &Receivers, dir: &Path) -> Result<Vec<Vec<f32>>> {
    let want = [r.points.len(), r.samples];
    r.components
        .iter()
        .map(|c| {
            let path = dir.join(format!("{}.npy", c.name()));
            let (shape, data) =
                npy::read(&path).with_context(|| format!("reading {}", path.display()))?;
            ensure!(
                shape == want,
                "{} has shape {shape:?}; the receivers record {want:?} \
                 (observed and synthetic traces must share their sampling: \
                 give both configurations the same [time] dt)",
                path.display()
            );
            Ok(data)
        })
        .collect()
}

/// Follows a remote run to its end and fetches its results into `out`.
fn finish(r: &remote::Remote, id: &str, out: &Path, quiet: bool) -> Result<()> {
    let s = r.follow(id, !quiet)?;
    ensure!(
        s.phase == server::Phase::Done,
        "the run {}: {}",
        s.phase.name(),
        s.error.unwrap_or_default()
    );
    let n = r.download(id, out)?;
    eprintln!("wrote {n} files to {}", out.display());
    Ok(())
}

fn base(path: &Path) -> &Path {
    path.parent().unwrap_or(Path::new("."))
}

/// What a configuration is loaded for, which decides the memory it needs.
#[derive(Clone, Copy)]
enum Kind {
    Run,
    Gradient(Strategy),
    Invert,
}

/// The memory the run `cfg` (loaded from `path`) needs for `kind`.
fn memory_of(cfg: &Config, path: &Path, kind: Kind) -> Result<memory::Memory> {
    let m = match kind {
        Kind::Run => memory::estimate(cfg, base(path)),
        Kind::Gradient(strategy) => memory::estimate_gradient_with(cfg, base(path), strategy),
        Kind::Invert => memory::estimate_inversion(cfg, base(path)),
    };
    m.with_context(|| format!("planning {}", path.display()))
}

/// Loads and sets up the simulation `path` describes, once the memory `kind` needs, which it
/// returns too, is known to fit.
fn load(path: &Path, kind: Kind) -> Result<(Config, Simulation, memory::Memory)> {
    let cfg = Config::load(path)?;
    let m = memory_of(&cfg, path, kind)?;
    if let Some(free) = memory::available() {
        let [need, available] = memory::human_pair(m.peak, free);
        ensure!(
            m.peak <= free,
            "{} needs {need} but only {available} is available:\n{}",
            path.display(),
            m.table()
        );
    }
    let sim = Simulation::new(&cfg, base(path))
        .with_context(|| format!("setting up {}", path.display()))?;
    Ok((cfg, sim, m))
}

/// A device's kernels: a GPU's here.
#[cfg(unix)]
type Card = Box<dyn vibe_rations::cuda::Device>;

/// Whether a card is to fuse products into sums: as `run --fma` asks (`asked`), or as the
/// variable that asks it of the CPU's loops does, which is all `gradient` and `invert` have.
#[cfg(unix)]
fn fuses(asked: bool) -> bool {
    asked || std::env::var(simd::SIMD_VARIABLE).is_ok_and(|v| v.trim().eq_ignore_ascii_case("fma"))
}

/// Opens this machine's GPU as `how` says, to fuse products into sums if `fused`.
#[cfg(unix)]
fn open_gpu(how: Gpu, fused: bool) -> Result<Card> {
    use vibe_rations::cuda::{self, Cuda, OpenCl};
    // CUDA needs its compiler as well as the driver, which often comes without it.
    let nvidia = || Cuda::open().and_then(|device| cuda::nvrtc_found().map(|()| device));
    Ok(match how {
        Gpu::Cuda => Box::new(Cuda::open()?.fuse(fused)),
        Gpu::Opencl => Box::new(OpenCl::open()?.fuse(fused)),
        Gpu::Auto => match nvidia() {
            Ok(device) => Box::new(device.fuse(fused)),
            Err(no_cuda) => match OpenCl::open() {
                Ok(device) => Box::new(device.fuse(fused)),
                Err(no_opencl) => {
                    anyhow::bail!("no GPU to run on. CUDA: {no_cuda:#}. OpenCL: {no_opencl:#}")
                }
            },
        },
    })
}

/// What `--gpu` answers elsewhere.
#[cfg(not(unix))]
const NOT_HERE: &str = "--gpu finds a GPU's driver as Unix systems load libraries; not here";

/// Runs `sim` on this machine's GPU (`run --gpu`), reached as `how` says, with fused
/// multiply-adds if `fma`.
#[cfg(unix)]
fn run_on_gpu(sim: &mut Simulation, out: &Path, how: Gpu, fma: bool, progress: bool) -> Result<()> {
    vibe_rations::cuda::run(sim, open_gpu(how, fuses(fma))?, Some(out), progress)
}

#[cfg(not(unix))]
fn run_on_gpu(_: &mut Simulation, _: &Path, _: Gpu, _: bool, _: bool) -> Result<()> {
    anyhow::bail!(NOT_HERE)
}

/// The gradient of `sim` on this machine's GPU (`gradient --gpu`), reached as `how` says,
/// getting the forward wavefield back as `strategy` says, and the GPU's name.
#[cfg(unix)]
fn gradient_on_gpu(
    sim: &mut Simulation,
    adjoint_source: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    strategy: Strategy,
    how: Gpu,
) -> Result<(vibe_rations::gradient::Run, String)> {
    let device = open_gpu(how, fuses(false))?;
    let name = device.name();
    eprintln!("device    {name}");
    Ok((
        vibe_rations::cuda::gradient_with(sim, adjoint_source, strategy, device)?,
        name,
    ))
}

#[cfg(not(unix))]
fn gradient_on_gpu(
    _: &mut Simulation,
    _: impl FnOnce(&Receivers) -> Result<(f64, Vec<Vec<f32>>)>,
    _: Strategy,
    _: Gpu,
) -> Result<(vibe_rations::gradient::Run, String)> {
    anyhow::bail!(NOT_HERE)
}

/// An inversion's runs on this machine's GPU, each opening it afresh (`invert --gpu`).
#[cfg(unix)]
fn gpu_compute(how: Gpu) -> Result<Compute> {
    // A function for each way, since an inversion keeps a function and nothing with it.
    fn auto() -> Result<Card> {
        open_gpu(Gpu::Auto, fuses(false))
    }
    fn cuda() -> Result<Card> {
        open_gpu(Gpu::Cuda, fuses(false))
    }
    fn opencl() -> Result<Card> {
        open_gpu(Gpu::Opencl, fuses(false))
    }
    Ok(Compute::Device(match how {
        Gpu::Auto => auto,
        Gpu::Cuda => cuda,
        Gpu::Opencl => opencl,
    }))
}

#[cfg(not(unix))]
fn gpu_compute(_: Gpu) -> Result<Compute> {
    anyhow::bail!(NOT_HERE)
}

/// Which worker took each shot since the last time, and how long it took, for an inversion
/// spread over several (by their places in the list printed at the start).
fn print_shots(inversion: &Inversion) {
    let taken = inversion.shots_taken();
    for kind in ["gradient", "forward"] {
        let line: Vec<String> = taken
            .iter()
            .filter(|t| t.kind == kind)
            .map(|t| format!("{}:w{} {:.1}s", t.shot, t.worker, t.seconds))
            .collect();
        if !line.is_empty() {
            eprintln!("  {kind} shots  {}", line.join("  "));
        }
    }
}

fn report(sim: &Simulation) {
    eprintln!("{}", sim.info.summary());
    for w in &sim.info.warnings {
        eprintln!("warning: {w}");
    }
}

/// Warns about receivers whose adjoint sources would reach into the absorbing layers, and
/// returns how many there are.
fn warn_next_to_layers(sim: &Simulation) -> usize {
    let n = sim.receivers_next_to_layers();
    if n > 0 {
        eprintln!(
            "warning: {n} receiver(s) next to the absorbing layers read velocities inside them, \
             which makes the gradient approximate; move them a node further in"
        );
    }
    n
}
