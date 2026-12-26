//! The command line's arguments: [`Cli`], which `vibe-rations` parses. Here rather than in
//! the program so that what builds command lines (the web page's commands and bundles) can
//! check them against the real parser.

use anyhow::{Result, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;
use std::time::Duration;

use crate::gradient::Strategy;
use crate::server::guard::Host;

/// 3D elastic seismic wave simulator.
#[derive(Parser)]
#[command(version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
    /// Worker threads; by default one per core.
    #[arg(long, global = true)]
    pub threads: Option<usize>,
    /// Have the CPU take subnormal numbers as zero (an x86-64 CPU under Linux only). Ahead
    /// of every first arrival a wave's numerical precursors pass through these numbers,
    /// below 1.2e-38, and Intel's CPUs are some hundred times slower on each. A run, a
    /// gradient or an inversion on the CPU then takes up to a third less time, and its
    /// results are close to the default's, no longer the same bit for bit. Not with --gpu,
    /// --remote or workers.
    #[arg(long, global = true)]
    pub flush_subnormals: bool,
}

#[derive(Subcommand)]
pub enum Command {
    /// Run a simulation, here or on a machine running `vibe-rations serve`.
    Run(RunArgs),
    /// Keep simulations for clients that come and go: the command line's `--remote` and the
    /// web page. Listens on localhost only by default; reach it through an SSH tunnel.
    Serve(ServeArgs),
    /// Look after the runs on a machine running `vibe-rations serve`.
    Remote(RemoteArgs),
    /// Plan a simulation without setting it up or allocating anything, however large: grid,
    /// time step, accuracy and warnings, the memory each way of running it needs (run,
    /// --shots, --gpu, gradient, invert), and what it writes.
    Plan(PlanArgs),
    /// Set up a simulation without running it: grid, time step, accuracy and memory.
    Check(CheckArgs),
    /// Invert observed traces for the model with L-BFGS, as the configuration's [inversion]
    /// section says: each source is a shot.
    ///
    /// Writes the model as it stands after each iteration (vp.npy, vs.npy, rho.npy, shape nz,
    /// ny, nx, ready for [model.files]) and inversion.json, the settings and every
    /// iteration's misfit.
    Invert(InvertArgs),
    /// Take shots of an inversion run elsewhere (`invert --worker`), reading jobs on standard
    /// input and answering on standard output, until the input ends.
    Worker(WorkerArgs),
    /// The gradient of the L2 misfit to observed traces with respect to vp, vs and ρ.
    ///
    /// Runs the configured model, then the adjoint of its receivers, and writes
    /// grad_vp.npy, grad_vs.npy and grad_rho.npy (shape nz, ny, nx, like model files), the
    /// synthetic traces and gradient.json. Exact for the discrete run outside the absorbing
    /// layers, with the time step and layers held fixed. A model that attenuates adds
    /// grad_inverse_qp.npy and grad_inverse_qs.npy, with respect to 1/Qp and 1/Qs.
    Gradient(GradientArgs),
    /// Make model files from a 2D section: SEG-Y files of vp, vs and ρ, a trace per x position
    /// and a sample per depth, the first at the surface.
    ///
    /// Averages them over cells `spacing` wide around each node (ρ arithmetically, ρvp² and
    /// ρvs² harmonically; a node is fluid if most of its cell is). Writes vp.npy, vs.npy and
    /// rho.npy for [model.files]: sections, shape (nz, nx), which a run repeats along y to
    /// whatever the grid has, or with --ny the whole grid, (nz, ny, nx). Prints the [grid]
    /// they fit.
    Extrude(ExtrudeArgs),
    /// Make an inversion's shots from receiver gathers in SEG-Y, by reciprocity: each
    /// ocean-bottom seismometer a source, every airgun shot a receiver of pressure.
    ///
    /// Reads the manifest's gathers (a file an OBS and component, a trace a shot), places
    /// the OBS and the shots on the line the 2D section runs along, and writes survey.toml
    /// (the sources and receivers to append to the manifest's configuration), each gather's
    /// traces as observed/shot-NNN/p.npy sampled at the run's times, with time.npy and
    /// live.npy, and sources.csv and receivers.csv to check the placing by.
    Gathers(GathersArgs),
    /// Work out the memory a simulation needs, part by part, without setting it up.
    Memory(MemoryArgs),
    /// Ask a GPU driver for its GPUs and print what it said as a line of JSON: `serve` asks
    /// each driver in such a process of its own, which a driver's fault ends rather than the
    /// server (crate::machine::in_processes).
    #[command(hide = true)]
    Gpus(GpusArgs),
}

/// The arguments of [`Command::Gpus`].
#[derive(clap::Args)]
pub struct GpusArgs {
    /// The driver to ask.
    #[arg(value_enum)]
    pub driver: GpuDriver,
    /// CUDA's free memory too, from a context on each card.
    #[arg(long)]
    pub free: bool,
}

/// A GPU driver, as `gpus` takes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum GpuDriver {
    Cuda,
    Opencl,
}

/// The arguments of [`Command::Run`].
#[derive(clap::Args)]
pub struct RunArgs {
    /// The TOML configuration.
    pub config: PathBuf,
    /// Where to write results, instead of the configuration's [output] dir.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Don't report progress.
    #[arg(long, short)]
    pub quiet: bool,
    /// Run it on another machine: an SSH destination (user@host, or a Host from
    /// ~/.ssh/config) whose `vibe-rations serve` this reaches through an SSH tunnel, or the
    /// server's URL. The run carries on there if this stops; `remote attach` picks it up.
    #[arg(long)]
    pub remote: Option<String>,
    /// The port `vibe-rations serve` listens on, on the remote machine.
    #[arg(long, default_value_t = 8088)]
    pub port: u16,
    /// With --remote: start the run and return at once, without following it. `remote
    /// list` shows its progress and `remote fetch` its results.
    #[arg(long, requires = "remote")]
    pub detach: bool,
    /// Fire the sources one at a time, each shot's results in its own shot-NNN
    /// directory, as an inversion takes them.
    #[arg(long, conflicts_with = "remote")]
    pub shots: bool,
    /// Step it on this machine's GPU instead of its CPU, with the same results bit for
    /// bit: through CUDA (--gpu=cuda: an NVIDIA GPU, its driver and CUDA's run-time
    /// compiler, libnvrtc) or OpenCL (--gpu=opencl: any GPU whose driver brings OpenCL).
    /// --gpu alone takes CUDA where it is, else OpenCL.
    #[arg(
        long,
        value_enum,
        value_name = "HOW",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "auto",
        conflicts_with = "remote"
    )]
    pub gpu: Option<Gpu>,
    /// Step with fused multiply-adds, a product and the sum it feeds rounded once instead
    /// of twice: on the CPU where it has them (x86-64 with AVX2 and FMA, 64-bit ARM), with
    /// --gpu on the card. The results are then close to the default's, no longer the same
    /// bit for bit.
    #[arg(long, conflicts_with = "remote")]
    pub fma: bool,
    /// Split the grid along x into this many slabs, each stepped by a solver of its own
    /// over its nodes alone, their halos swapped between the half steps: the same traces bit
    /// for bit. A prototype of splitting a model over GPUs or machines, here threads on the
    /// CPU: sources must lie the stencil's half-length from a cut, so the cuts move to keep
    /// them clear, and no snapshots are written.
    #[arg(long, value_name = "N", conflicts_with_all = ["remote", "shots", "gpu", "fma"])]
    pub slabs: Option<usize>,
}

/// The arguments of [`Command::Serve`].
#[derive(clap::Args)]
pub struct ServeArgs {
    /// Address to listen on.
    #[arg(long, default_value = "127.0.0.1:8088")]
    pub listen: String,
    /// Where runs keep their configurations, model files and results.
    #[arg(long, default_value = "runs")]
    pub data: PathBuf,
    /// The web page's files (`web/dist`), to serve at /.
    #[arg(long)]
    pub page: Option<PathBuf>,
    /// Print every request and its answer.
    #[arg(long)]
    pub log: bool,
    /// Forget a run that was never started (created, or set up paused and never resumed) this
    /// many seconds after the last request about it.
    #[arg(long, value_name = "SECONDS", default_value = "3600", value_parser = seconds)]
    pub forget_unstarted: Duration,
    /// Forget a run that was started and is paused this many seconds after the last request
    /// about it. A running run is never forgotten, and a finished one is kept until deleted.
    #[arg(long, value_name = "SECONDS", default_value = "86400", value_parser = seconds)]
    pub forget_paused: Duration,
    /// Answer requests addressed to this host name or address too, at any port, besides
    /// localhost, loopback addresses and the address it listens on: host.docker.internal, say,
    /// for the dev container's command line through a tunnel on its host (the solver image
    /// gives that one). Others are refused, so that no other site's page reaches it through a
    /// name of its own (DNS rebinding); a name given here is only as safe as the DNS that
    /// answers for it. Not for a proxy serving the page over https: the changes its page asks
    /// for are refused (their Origin is not the server's own). Give it once for each.
    #[arg(long, value_name = "NAME", value_parser = Host::allowed)]
    pub allow_host: Vec<Host>,
}

/// A time in seconds, more than none (fractions too: the tests' times are short).
fn seconds(text: &str) -> Result<Duration, String> {
    let s: f64 = text
        .parse()
        .map_err(|_| format!("{text} isn't a number of seconds"))?;
    Duration::try_from_secs_f64(s)
        .ok()
        .filter(|d| !d.is_zero())
        .ok_or_else(|| format!("{text} isn't a time: give more than 0 seconds"))
}

/// The arguments of [`Command::Remote`].
#[derive(clap::Args)]
pub struct RemoteArgs {
    /// An SSH destination (user@host, or a Host from ~/.ssh/config), or the server's URL.
    pub target: String,
    /// The port `vibe-rations serve` listens on, on the remote machine.
    #[arg(long, default_value_t = 8088)]
    pub port: u16,
    #[command(subcommand)]
    pub action: RemoteAction,
}

/// The arguments of [`Command::Plan`].
#[derive(clap::Args)]
pub struct PlanArgs {
    /// The TOML configuration.
    pub config: PathBuf,
    /// Print the plan as JSON (`memory::Preview`), for programs.
    #[arg(long)]
    pub json: bool,
}

/// The arguments of [`Command::Check`].
#[derive(clap::Args)]
pub struct CheckArgs {
    /// The TOML configuration.
    pub config: PathBuf,
}

/// The arguments of [`Command::Invert`].
#[derive(clap::Args)]
pub struct InvertArgs {
    /// The TOML configuration, with the starting model and an [inversion] section.
    pub config: PathBuf,
    /// Where to write results, instead of the configuration's [output] dir.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Step the forward and gradient runs on this machine's GPU, with the same results
    /// bit for bit, through CUDA or OpenCL as `run --gpu` takes them
    /// (`VIBE_RATIONS_SIMD=fma` lets the card fuse products into sums, and then they
    /// differ). Gradients replay checkpoints unless `[inversion] reconstruct = true` is
    /// written, which rebuilds them from the band there too.
    #[arg(
        long,
        value_enum,
        value_name = "HOW",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "auto"
    )]
    pub gpu: Option<Gpu>,
    /// With --gpu: the CPU takes shots too, each worker the next shot whenever it is
    /// free, on a pool of threads that leaves the GPU one. The results are the same bit
    /// for bit; every gradient run then replays checkpoints, or with `reconstruct = true`
    /// written rebuilds from the band.
    #[arg(long, requires = "gpu")]
    pub cpu: bool,
    /// A shell command that starts `vibe-rations worker` on another machine, such as
    /// `ssh noether /srv/data/bin/vibe-rations worker --gpu`, to take shots as well
    /// (repeat it for more). It must be built from the same code; its runs are this
    /// machine's bit for bit only if it sets them up alike (the same maths library).
    #[arg(long, value_name = "COMMAND")]
    pub worker: Vec<String>,
}

/// The arguments of [`Command::Worker`].
#[derive(clap::Args)]
pub struct WorkerArgs {
    /// Step the runs on this machine's GPU, as `invert --gpu` does.
    #[arg(
        long,
        value_enum,
        value_name = "HOW",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "auto"
    )]
    pub gpu: Option<Gpu>,
}

/// The arguments of [`Command::Gradient`].
#[derive(clap::Args)]
pub struct GradientArgs {
    /// The TOML configuration of the model to differentiate around.
    pub config: PathBuf,
    /// A directory with the observed traces, `<component>.npy` for every recorded
    /// component, shaped as `run` writes them.
    #[arg(long)]
    pub observed: PathBuf,
    /// Where to write results, instead of the configuration's [output] dir.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// Weigh each component by 1/(its observed energy), so pressure and velocity count
    /// alike.
    #[arg(long)]
    pub balance: bool,
    #[command(flatten)]
    pub strategy: StrategyArgs,
    /// Step it on this machine's GPU, with the same results bit for bit, through CUDA or
    /// OpenCL as `run --gpu` takes them: replaying checkpoints, or with --reconstruct
    /// rebuilding from the band, which keeps one copy of the velocities on the card where a
    /// replay keeps a segment's. Not with --surface.
    #[arg(
        long,
        value_enum,
        value_name = "HOW",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "auto",
        conflicts_with = "surface"
    )]
    pub gpu: Option<Gpu>,
}

/// The arguments of [`Command::Extrude`].
#[derive(clap::Args)]
pub struct ExtrudeArgs {
    /// P-wave speed, SEG-Y.
    pub vp: PathBuf,
    /// S-wave speed, SEG-Y; 0 in fluids.
    pub vs: PathBuf,
    /// Density, SEG-Y.
    pub rho: PathBuf,
    /// The P waves' quality factor, SEG-Y, for a model that attenuates: written as qp.npy,
    /// 1/Q averaged by compliance.
    #[arg(long, value_name = "FILE")]
    pub qp: Option<PathBuf>,
    /// The S waves' quality factor, SEG-Y, likewise as qs.npy.
    #[arg(long, value_name = "FILE")]
    pub qs: Option<PathBuf>,
    /// The section's sample spacing in metres, along x and z alike.
    #[arg(long)]
    pub input_spacing: f64,
    /// The nodes' spacing in metres.
    #[arg(long)]
    pub spacing: f64,
    /// Repeat the section this many times along y, writing the whole grid; by default
    /// the files are sections, a twentieth or less of the size.
    #[arg(long)]
    pub ny: Option<usize>,
    /// Keep only this part along x, in metres from the first trace: FROM,TO.
    #[arg(long, value_delimiter = ',', value_name = "FROM,TO")]
    pub x: Option<Vec<f64>>,
    /// Keep only this part along z, in metres from the first sample, which becomes the
    /// surface: FROM,TO.
    #[arg(long, value_delimiter = ',', value_name = "FROM,TO")]
    pub z: Option<Vec<f64>>,
    /// Multiply the speeds by this to make them m/s: 1000 for km/s.
    #[arg(long, default_value_t = 1.0)]
    pub speed_scale: f64,
    /// Multiply the densities by this to make them kg/m³: 1000 for g/cm³.
    #[arg(long, default_value_t = 1.0)]
    pub rho_scale: f64,
    /// Smooth the solid part with a Gaussian of this standard deviation in metres, leaving
    /// the fluid as it is: a starting model for an inversion.
    #[arg(long, value_name = "METRES")]
    pub smooth: Option<f64>,
    /// With --smooth, smooth the slownesses 1/vp and 1/vs instead of the speeds (harmonic
    /// means), which keeps the time waves take through thin slow layers.
    #[arg(long, requires = "smooth")]
    pub slowness: bool,
    /// Raise vs wherever Poisson's ratio exceeds this (vs = vp/√3 at 0.25), sample by
    /// sample before averaging; fluids stay fluid.
    #[arg(long, value_name = "RATIO")]
    pub max_poisson: Option<f64>,
    /// The directory to write the model files into.
    #[arg(long)]
    pub out: PathBuf,
}

/// The arguments of [`Command::Gathers`].
#[derive(clap::Args)]
pub struct GathersArgs {
    /// The manifest (TOML): the configuration, the line and the gathers.
    pub manifest: PathBuf,
    /// The directory to write the survey and the observed traces into.
    #[arg(long)]
    pub out: PathBuf,
}

/// The arguments of [`Command::Memory`].
#[derive(clap::Args)]
pub struct MemoryArgs {
    /// The TOML configuration.
    pub config: PathBuf,
    /// The memory of `gradient` instead, which keeps checkpoints of the forward run and
    /// runs the adjoint beside it.
    #[arg(long, conflicts_with = "invert")]
    pub gradient: bool,
    /// The memory of `invert` instead: a gradient run per shot, every shot's observed
    /// traces, and L-BFGS's memory.
    #[arg(long)]
    pub invert: bool,
    #[command(flatten)]
    pub strategy: StrategyArgs,
}

/// How `--gpu` reaches the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Gpu {
    /// CUDA where it is, else OpenCL.
    Auto,
    /// An NVIDIA GPU through its driver, the kernels compiled by NVRTC.
    Cuda,
    /// Any GPU through its OpenCL driver.
    Opencl,
}

/// How a gradient run gets the forward wavefield back.
#[derive(clap::Args)]
pub struct StrategyArgs {
    /// Rebuild the forward wavefield backwards from the band around the absorbing layers
    /// instead of replaying it from checkpoints: less memory, one more pass, and exact only up
    /// to single-precision round-off; on the CPU or, with `gradient --gpu`, on the GPU, with
    /// the same bits. With `memory --invert`, as `[inversion] reconstruct = true` does.
    #[arg(long, conflicts_with = "surface")]
    pub reconstruct: bool,
    /// Rebuild the forward wavefield inside a closed surface one node wide from the velocities
    /// and tractions recorded on it, injected as sources (Aaker et al. 2020): less memory than
    /// --reconstruct, approximate, and the gradient means something only inside the surface.
    /// For comparisons; `gradient` and `memory --gradient` only.
    #[arg(long)]
    pub surface: bool,
    /// With --surface: nodes between the absorbing layers and the surface (by default, and at
    /// least, the stencil's half-length).
    #[arg(long, requires = "surface")]
    pub inset: Option<usize>,
    /// With --reconstruct or --surface: steps per segment, each but the last replayed from a
    /// checkpoint to save its band or surface (by default the length that needs least memory;
    /// the run's length or more saves it for the whole run and replays nothing).
    #[arg(long)]
    pub segment: Option<usize>,
}

impl StrategyArgs {
    pub fn strategy(&self) -> Result<Strategy> {
        ensure!(
            self.segment.is_none() || self.reconstruct || self.surface,
            "--segment goes with --reconstruct or --surface"
        );
        Ok(if self.surface {
            Strategy::Surface {
                segment: self.segment,
                inset: self.inset,
            }
        } else if self.reconstruct {
            Strategy::Reconstruct {
                segment: self.segment,
            }
        } else {
            Strategy::Checkpoints { every: None }
        })
    }
}

#[derive(Subcommand)]
pub enum RemoteAction {
    /// The server's machine: its CPU, memory and GPUs, and how fast its recent runs went.
    Info,
    /// Every run on the server, newest first.
    List,
    /// Follow a run until it finishes, then fetch its results.
    Attach {
        /// The run's id, as `list` shows it.
        id: String,
        /// Where to write the results; out/<id> by default.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Don't report progress.
        #[arg(long, short)]
        quiet: bool,
    },
    /// Fetch a finished run's results now, without waiting.
    Fetch {
        /// The run's id, as `list` shows it.
        id: String,
        /// Where to write the results; out/<id> by default.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Stop a run and delete it with its files.
    Cancel {
        /// The run's id, as `list` shows it.
        id: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `serve`'s times: seconds, fractions too, more than none; the defaults an hour and a day.
    #[test]
    fn reads_times_in_seconds() {
        assert_eq!(seconds("3600"), Ok(Duration::from_secs(3600)));
        assert_eq!(seconds("1.5"), Ok(Duration::from_millis(1500)));
        for bad in ["0", "-1", "nan", "inf", "an hour", ""] {
            assert!(seconds(bad).is_err(), "{bad}");
        }
        let cli = Cli::try_parse_from(["vibe-rations", "serve"]).unwrap();
        let Command::Serve(args) = cli.command else {
            panic!("serve parses as serve");
        };
        assert_eq!(args.forget_unstarted, Duration::from_secs(3600));
        assert_eq!(args.forget_paused, Duration::from_secs(86_400));
        let cli = Cli::try_parse_from(["vibe-rations", "serve", "--forget-paused", "2.5"]).unwrap();
        let Command::Serve(args) = cli.command else {
            panic!("serve parses as serve");
        };
        assert_eq!(args.forget_paused, Duration::from_millis(2500));
    }
}
