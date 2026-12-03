//! The command line's arguments: [`Cli`], which `vibe-rations` parses. Here rather than in
//! the program so that what builds command lines (the web page's commands and bundles) can
//! check them against the real parser.

use anyhow::{Result, ensure};
use clap::{Parser, Subcommand, ValueEnum};
use std::path::PathBuf;

use crate::gradient::Strategy;

/// 3D elastic seismic wave simulator.
#[derive(Parser)]
#[command(version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
    /// Worker threads; by default one per core.
    #[arg(long, global = true)]
    pub threads: Option<usize>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Run a simulation, here or on a machine running `vibe-rations serve`.
    Run {
        /// The TOML configuration.
        config: PathBuf,
        /// Where to write results, instead of the configuration's [output] dir.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Don't report progress.
        #[arg(long, short)]
        quiet: bool,
        /// Run it on another machine: an SSH destination (user@host, or a Host from
        /// ~/.ssh/config) whose `vibe-rations serve` this reaches through an SSH tunnel, or the
        /// server's URL. The run carries on there if this stops; `remote attach` picks it up.
        #[arg(long)]
        remote: Option<String>,
        /// The port `vibe-rations serve` listens on, on the remote machine.
        #[arg(long, default_value_t = 8088)]
        port: u16,
        /// With --remote: start the run and return at once, without following it. `remote
        /// list` shows its progress and `remote fetch` its results.
        #[arg(long, requires = "remote")]
        detach: bool,
        /// Fire the sources one at a time, each shot's results in its own shot-NNN
        /// directory, as an inversion takes them.
        #[arg(long, conflicts_with = "remote")]
        shots: bool,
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
        gpu: Option<Gpu>,
        /// Step with fused multiply-adds, a product and the sum it feeds rounded once instead
        /// of twice: on the CPU where it has them (x86-64 with AVX2 and FMA, 64-bit ARM), with
        /// --gpu on the card. The results are then close to the default's, no longer the same
        /// bit for bit.
        #[arg(long, conflicts_with = "remote")]
        fma: bool,
    },
    /// Keep simulations for clients that come and go: the command line's `--remote` and the
    /// web page. Listens on localhost only by default; reach it through an SSH tunnel.
    Serve {
        /// Address to listen on.
        #[arg(long, default_value = "127.0.0.1:8088")]
        listen: String,
        /// Where runs keep their configurations, model files and results.
        #[arg(long, default_value = "runs")]
        data: PathBuf,
        /// The web page's files (`web/dist`), to serve at /.
        #[arg(long)]
        page: Option<PathBuf>,
        /// Print every request and its answer.
        #[arg(long)]
        log: bool,
    },
    /// Look after the runs on a machine running `vibe-rations serve`.
    Remote {
        /// An SSH destination (user@host, or a Host from ~/.ssh/config), or the server's URL.
        target: String,
        /// The port `vibe-rations serve` listens on, on the remote machine.
        #[arg(long, default_value_t = 8088)]
        port: u16,
        #[command(subcommand)]
        action: RemoteAction,
    },
    /// Plan a simulation without setting it up or allocating anything, however large: grid,
    /// time step, accuracy and warnings, the memory each way of running it needs (run,
    /// --shots, --gpu, gradient, invert), and what it writes.
    Plan {
        /// The TOML configuration.
        config: PathBuf,
        /// Print the plan as JSON (`memory::Preview`), for programs.
        #[arg(long)]
        json: bool,
    },
    /// Set up a simulation without running it: grid, time step, accuracy and memory.
    Check {
        /// The TOML configuration.
        config: PathBuf,
    },
    /// Invert observed traces for the model with L-BFGS, as the configuration's [inversion]
    /// section says: each source is a shot.
    ///
    /// Writes the model as it stands after each iteration (vp.npy, vs.npy, rho.npy, shape nz,
    /// ny, nx, ready for [model.files]) and inversion.json, the settings and every
    /// iteration's misfit.
    Invert {
        /// The TOML configuration, with the starting model and an [inversion] section.
        config: PathBuf,
        /// Where to write results, instead of the configuration's [output] dir.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Step the forward and gradient runs on this machine's GPU, with the same results
        /// bit for bit, through CUDA or OpenCL as `run --gpu` takes them
        /// (`VIBE_RATIONS_SIMD=fma` lets the card fuse products into sums, and then they
        /// differ). Gradients replay checkpoints, whatever `reconstruct` says.
        #[arg(
            long,
            value_enum,
            value_name = "HOW",
            num_args = 0..=1,
            require_equals = true,
            default_missing_value = "auto"
        )]
        gpu: Option<Gpu>,
        /// With --gpu: the CPU takes shots too, each worker the next shot whenever it is
        /// free, on a pool of threads that leaves the GPU one. The results are the same bit
        /// for bit; every gradient run then replays checkpoints.
        #[arg(long, requires = "gpu")]
        cpu: bool,
        /// A shell command that starts `vibe-rations worker` on another machine, such as
        /// `ssh noether /srv/data/bin/vibe-rations worker --gpu`, to take shots as well
        /// (repeat it for more). It must be built from the same code; its runs are this
        /// machine's bit for bit only if it sets them up alike (the same maths library).
        #[arg(long, value_name = "COMMAND")]
        worker: Vec<String>,
    },
    /// Take shots of an inversion run elsewhere (`invert --worker`), reading jobs on standard
    /// input and answering on standard output, until the input ends.
    Worker {
        /// Step the runs on this machine's GPU, as `invert --gpu` does.
        #[arg(
            long,
            value_enum,
            value_name = "HOW",
            num_args = 0..=1,
            require_equals = true,
            default_missing_value = "auto"
        )]
        gpu: Option<Gpu>,
    },
    /// The gradient of the L2 misfit to observed traces with respect to vp, vs and ρ.
    ///
    /// Runs the configured model, then the adjoint of its receivers, and writes
    /// grad_vp.npy, grad_vs.npy and grad_rho.npy (shape nz, ny, nx, like model files), the
    /// synthetic traces and gradient.json. Exact for the discrete run outside the absorbing
    /// layers, with the time step and layers held fixed.
    Gradient {
        /// The TOML configuration of the model to differentiate around.
        config: PathBuf,
        /// A directory with the observed traces, `<component>.npy` for every recorded
        /// component, shaped as `run` writes them.
        #[arg(long)]
        observed: PathBuf,
        /// Where to write results, instead of the configuration's [output] dir.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Weigh each component by 1/(its observed energy), so pressure and velocity count
        /// alike.
        #[arg(long)]
        balance: bool,
        #[command(flatten)]
        strategy: StrategyArgs,
        /// Step it on this machine's GPU, with the same results bit for bit, through CUDA or
        /// OpenCL as `run --gpu` takes them; it replays checkpoints.
        #[arg(
            long,
            value_enum,
            value_name = "HOW",
            num_args = 0..=1,
            require_equals = true,
            default_missing_value = "auto",
            conflicts_with_all = ["reconstruct", "surface"]
        )]
        gpu: Option<Gpu>,
    },
    /// Make model files from a 2D section: SEG-Y files of vp, vs and ρ, a trace per x position
    /// and a sample per depth, the first at the surface.
    ///
    /// Averages them over cells `spacing` wide around each node (ρ arithmetically, ρvp² and
    /// ρvs² harmonically; a node is fluid if most of its cell is). Writes vp.npy, vs.npy and
    /// rho.npy for [model.files]: sections, shape (nz, nx), which a run repeats along y to
    /// whatever the grid has, or with --ny the whole grid, (nz, ny, nx). Prints the [grid]
    /// they fit.
    Extrude {
        /// P-wave speed, SEG-Y.
        vp: PathBuf,
        /// S-wave speed, SEG-Y; 0 in fluids.
        vs: PathBuf,
        /// Density, SEG-Y.
        rho: PathBuf,
        /// The section's sample spacing in metres, along x and z alike.
        #[arg(long)]
        input_spacing: f64,
        /// The nodes' spacing in metres.
        #[arg(long)]
        spacing: f64,
        /// Repeat the section this many times along y, writing the whole grid; by default
        /// the files are sections, a twentieth or less of the size.
        #[arg(long)]
        ny: Option<usize>,
        /// Keep only this part along x, in metres from the first trace: FROM,TO.
        #[arg(long, value_delimiter = ',', value_name = "FROM,TO")]
        x: Option<Vec<f64>>,
        /// Keep only this part along z, in metres from the first sample, which becomes the
        /// surface: FROM,TO.
        #[arg(long, value_delimiter = ',', value_name = "FROM,TO")]
        z: Option<Vec<f64>>,
        /// Multiply the speeds by this to make them m/s: 1000 for km/s.
        #[arg(long, default_value_t = 1.0)]
        speed_scale: f64,
        /// Multiply the densities by this to make them kg/m³: 1000 for g/cm³.
        #[arg(long, default_value_t = 1.0)]
        rho_scale: f64,
        /// Smooth the solid part with a Gaussian of this standard deviation in metres, leaving
        /// the fluid as it is: a starting model for an inversion.
        #[arg(long, value_name = "METRES")]
        smooth: Option<f64>,
        /// With --smooth, smooth the slownesses 1/vp and 1/vs instead of the speeds (harmonic
        /// means), which keeps the time waves take through thin slow layers.
        #[arg(long, requires = "smooth")]
        slowness: bool,
        /// Raise vs wherever Poisson's ratio exceeds this (vs = vp/√3 at 0.25), sample by
        /// sample before averaging; fluids stay fluid.
        #[arg(long, value_name = "RATIO")]
        max_poisson: Option<f64>,
        /// The directory to write the model files into.
        #[arg(long)]
        out: PathBuf,
    },
    /// Work out the memory a simulation needs, part by part, without setting it up.
    Memory {
        /// The TOML configuration.
        config: PathBuf,
        /// The memory of `gradient` instead, which keeps checkpoints of the forward run and
        /// runs the adjoint beside it.
        #[arg(long, conflicts_with = "invert")]
        gradient: bool,
        /// The memory of `invert` instead: a gradient run per shot, every shot's observed
        /// traces, and L-BFGS's memory.
        #[arg(long)]
        invert: bool,
        #[command(flatten)]
        strategy: StrategyArgs,
    },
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
    /// to single-precision round-off. With `memory --invert`, as `[inversion] reconstruct =
    /// true` does.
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
    /// The server: version, threads, memory available.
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
