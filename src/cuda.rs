//! The time step on a GPU.
//!
//! A [`GpuSolver`] holds a [`Solver`]'s wavefield, material and absorbing layers on a
//! [`Device`] and steps them there with the kernels of `cuda/kernels.cu`: one thread per node
//! doing what the solver's rows do, in the same order and with the same single-precision
//! operations. A GPU's additions, multiplications and divisions round as a CPU's do
//! (IEEE 754), so as long as no product is fused into a sum the fields and traces of a run on
//! the GPU are the CPU's bit for bit, and the CPU stays the reference: the tests here compare
//! bits, not tolerances.
//!
//! The whole step runs on the device (the updates, the layers, the free surface's mirrors,
//! the sponge, sources and receivers), since copying nine fields across every step would cost
//! more than stepping them where they are. What crosses is small: the sources' values before
//! the run, what the receivers' terms read in chunks, the largest velocity now and then, and
//! the fields when a snapshot or the end of the run wants them.
//!
//! Nothing is linked when this is built: the kernels are source held in the binary, written
//! in what CUDA C and OpenCL C share and compiled when a run starts, for an NVIDIA GPU by
//! NVRTC and launched through the driver's API ([`Cuda`]), for any GPU by its OpenCL driver
//! ([`OpenCl`]), all found at run time. A build is the same with or without a GPU, and the
//! same kernels compile for a CPU ([`Host`]), where a test steps them a thread at a time
//! against the solver. Forward runs ([`run`]), gradients replayed from checkpoints or
//! rebuilt backwards from the band ([`gradient`], [`gradient_with`], `cuda/replay.rs`) and so
//! inversions, and the Born run and the Hessian's products and entries between nodes
//! ([`born`], [`hessian_product`], [`hessian_block`], `cuda/hessian.rs`); rebuilding inside a
//! surface and the receivers' runs step on the CPU. Where the model attenuates the stress
//! update is the mechanisms' ([`Kernel::Relax`], `Relaxation::update` in `solver.rs`), their
//! memory on the device with the fields. A gradient there replays checkpoints, as on the
//! CPU: its adjoint run keeps what its relaxations make of its strain ([`Kernel::Keep`]),
//! takes the pressure residuals as strains ([`Kernel::Impulse`]) and is correlated with the
//! forward run's strain rates ([`Kernel::CorrelateRelaxed`]). The Born run there scatters
//! what the forward step's relaxations kept ([`Kernel::ScatterRelaxed`]), and a Hessian
//! product's changed adjoint run adds the share of 1/Q's change to what it keeps
//! ([`Kernel::LossChange`]). For the Hessian between nodes the gradient run keeps both
//! runs' relaxed strains at the positions around the nodes, and each column's Born run
//! scatters and correlates them there ([`Kernel::ScatterRelaxedAt`],
//! [`Kernel::CorrelateRelaxedAt`]). Only a gradient rebuilt backwards is refused: a step in
//! such a medium can't be taken back.

use std::cell::RefCell;
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};

use crate::attenuation::{MAX_MECHANISMS, TERMS};
use crate::cpml::Stagger;
use crate::grid::Grid;
use crate::machine::Listing;
use crate::receiver::Receivers;
use crate::simulation::{Simulation, human_time};
use crate::solver::{Band, Field, PointOp, Relaxed, Solver, State, StrainOp};
use crate::source::Source;

mod driver;
mod hessian;
mod host;
mod opencl;
mod replay;

pub use driver::{Cuda, NVRTC_VARIABLE, compile, nvrtc_found};
pub use hessian::{born, hessian_block, hessian_product};
pub use host::Host;
pub use opencl::{OPENCL_DEVICE_VARIABLE, OPENCL_OPTIONS_VARIABLE, OPENCL_VARIABLE, OpenCl};
pub use replay::{gradient, gradient_with};

/// The NVIDIA GPUs the CUDA driver offers, each with its memory free if asked.
pub fn cuda_gpus(free: bool) -> Listing {
    driver::gpus(free)
}

/// The GPUs the OpenCL drivers offer.
pub fn opencl_gpus() -> Listing {
    opencl::gpus()
}

/// The kernels' source: CUDA C and OpenCL C at once, in what they share with C.
pub const KERNELS: &str = include_str!("cuda/kernels.cu");

/// The environment variable that sets the threads along x, y and z of a block of the
/// updates, as `32,4,4`: for tuning.
pub const BLOCK_VARIABLE: &str = "VIBE_RATIONS_CUDA_BLOCK";

/// A kernel of `cuda/kernels.cu`, in the order of [`Kernel::ALL`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kernel {
    Velocity,
    Stress,
    Damp,
    Mirror,
    Inject,
    Gather,
    Peak,
    Layout,
    Strain,
    Correlate,
    Copy,
    ScatterVelocity,
    ScatterStress,
    ScatterAt,
    CorrelateAt,
    Relax,
    Place,
    Keep,
    Impulse,
    CorrelateRelaxed,
    ScatterRelaxed,
    LossChange,
    Accumulate,
    ScatterRelaxedAt,
    CorrelateRelaxedAt,
}

impl Kernel {
    pub const ALL: [Kernel; 25] = [
        Kernel::Velocity,
        Kernel::Stress,
        Kernel::Damp,
        Kernel::Mirror,
        Kernel::Inject,
        Kernel::Gather,
        Kernel::Peak,
        Kernel::Layout,
        Kernel::Strain,
        Kernel::Correlate,
        Kernel::Copy,
        Kernel::ScatterVelocity,
        Kernel::ScatterStress,
        Kernel::ScatterAt,
        Kernel::CorrelateAt,
        Kernel::Relax,
        Kernel::Place,
        Kernel::Keep,
        Kernel::Impulse,
        Kernel::CorrelateRelaxed,
        Kernel::ScatterRelaxed,
        Kernel::LossChange,
        Kernel::Accumulate,
        Kernel::ScatterRelaxedAt,
        Kernel::CorrelateRelaxedAt,
    ];

    /// Whether it sums in double precision, and so exists only on a device that has it.
    pub fn needs_doubles(self) -> bool {
        matches!(
            self,
            Kernel::Correlate
                | Kernel::CorrelateAt
                | Kernel::CorrelateRelaxed
                | Kernel::CorrelateRelaxedAt
        )
    }

    /// Its function's name in the source.
    pub fn name(self) -> &'static str {
        match self {
            Kernel::Velocity => "velocity",
            Kernel::Stress => "stress",
            Kernel::Damp => "damp",
            Kernel::Mirror => "mirror",
            Kernel::Inject => "inject",
            Kernel::Gather => "gather",
            Kernel::Peak => "peak",
            Kernel::Layout => "layout",
            Kernel::Strain => "strain",
            Kernel::Correlate => "correlate",
            Kernel::Copy => "copy",
            Kernel::ScatterVelocity => "scatter_velocity",
            Kernel::ScatterStress => "scatter_stress",
            Kernel::ScatterAt => "scatter_at",
            Kernel::CorrelateAt => "correlate_at",
            Kernel::Relax => "relax",
            Kernel::Place => "place",
            Kernel::Keep => "keep",
            Kernel::Impulse => "impulse",
            Kernel::CorrelateRelaxed => "correlate_relaxed",
            Kernel::ScatterRelaxed => "scatter_relaxed",
            Kernel::LossChange => "loss_change",
            Kernel::Accumulate => "accumulate",
            Kernel::ScatterRelaxedAt => "scatter_relaxed_at",
            Kernel::CorrelateRelaxedAt => "correlate_relaxed_at",
        }
    }

    /// The families of arrays it takes after the numbers, in order: `ARRAYS_<name>` in
    /// `cuda/kernels.cu`, which a test holds this to.
    pub fn families(self) -> &'static [Family] {
        use Family::*;
        match self {
            Kernel::Velocity | Kernel::Stress => &[Fields, Material, Layers],
            Kernel::Relax => &[Fields, Material, Layers, Loss, PsiQ],
            Kernel::Keep => &[Fields, Material, Layers, Loss, PsiQ, Kept, Noted],
            Kernel::Impulse => &[
                Fields, Material, TermIndex, TermWeight, TermSource, Values, Loss, PsiQ, Kept,
            ],
            Kernel::Damp => &[Fields, Sponge],
            Kernel::Mirror => &[Fields],
            Kernel::Inject => &[
                Fields, TermField, TermIndex, TermWeight, TermSource, Values, Strains,
            ],
            Kernel::Gather | Kernel::Place => &[Fields, TermField, TermIndex, Gathered],
            Kernel::Peak => &[Fields, Peak],
            Kernel::Layout => &[Peak],
            Kernel::Strain => &[Velocities, Strains, Noted],
            Kernel::Correlate => &[Fields, Strains, AdjointStrains, Before, After, Sums, Lit],
            Kernel::CorrelateAt => &[Fields, TermIndex, Gathered, Before, Sums],
            Kernel::CorrelateRelaxed => &[Fields, Strains, Before, After, Sums, Lit, Kept, Lost],
            Kernel::CorrelateRelaxedAt => {
                &[Fields, TermIndex, Gathered, Before, Sums, Kept, Noted, Lost]
            }
            Kernel::ScatterAt => &[Fields, Material, TermIndex, Values],
            Kernel::Copy => &[Fields, Velocities],
            Kernel::ScatterVelocity => &[Fields, Material, Before, After],
            Kernel::ScatterStress => &[Fields, Material, Strains],
            Kernel::ScatterRelaxed => &[Fields, Material, Loss, PsiQ, Kept, Noted, Stepped, Moved],
            Kernel::ScatterRelaxedAt => &[
                Fields, Material, TermIndex, Values, Loss, PsiQ, Kept, Noted, Stepped, Moved,
            ],
            Kernel::LossChange => &[Loss, PsiQ, Kept, Stepped, Moved],
            Kernel::Accumulate => &[Kept, Stepped],
        }
    }
}

/// A family of arrays the kernels take, `A_<name>` in `cuda/kernels.cu`: a kernel takes the
/// families it reads, each as parameters of its own, and no others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Fields,
    Material,
    Layers,
    Sponge,
    TermField,
    TermIndex,
    TermWeight,
    TermSource,
    Values,
    Gathered,
    Peak,
    Velocities,
    Strains,
    AdjointStrains,
    Before,
    After,
    Sums,
    Lit,
    Loss,
    PsiQ,
    Kept,
    Noted,
    Lost,
    Stepped,
    Moved,
}

impl Family {
    /// Its name in the source, after `A_`.
    pub fn name(self) -> &'static str {
        match self {
            Family::Fields => "FIELDS",
            Family::Material => "MATERIAL",
            Family::Layers => "LAYERS",
            Family::Sponge => "SPONGE",
            Family::TermField => "TERM_FIELD",
            Family::TermIndex => "TERM_INDEX",
            Family::TermWeight => "TERM_WEIGHT",
            Family::TermSource => "TERM_SOURCE",
            Family::Values => "VALUES",
            Family::Gathered => "GATHERED",
            Family::Peak => "PEAK",
            Family::Velocities => "V",
            Family::Strains => "E",
            Family::AdjointStrains => "EA",
            Family::Before => "BEFORE",
            Family::After => "AFTER",
            Family::Sums => "SUMS",
            Family::Lit => "LIT",
            Family::Loss => "LOSS",
            Family::PsiQ => "PSI_Q",
            Family::Kept => "KEPT",
            Family::Noted => "NOTED",
            Family::Lost => "LOST",
            Family::Stepped => "STEPPED",
            Family::Moved => "MOVED",
        }
    }
}

/// The most arrays a kernel takes: `keep`'s.
pub(crate) const MOST_ARRAYS: usize = 37;

/// The addresses of the arrays a kernel takes, in the order of its parameters.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Arrays {
    at: [u64; MOST_ARRAYS],
    len: usize,
}

impl Arrays {
    fn push(&mut self, at: &[u64]) {
        self.at[self.len..self.len + at.len()].copy_from_slice(at);
        self.len += at.len();
    }

    pub(crate) fn as_slice(&self) -> &[u64] {
        &self.at[..self.len]
    }
}

/// What the kernels read: the arrays' addresses, the device's, of which each kernel takes the
/// families it reads as parameters of their own ([`Args::arrays`]), then the numbers, which
/// every kernel takes by value as its first parameter: `Args` in `cuda/kernels.cu`, member
/// for member from `volume` on (the comments are there and at the families).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Args {
    f: [u64; 9],
    m: [u64; 8],
    psi_v: [u64; 3],
    psi_s: [u64; 3],
    profile: u64,
    sponge: u64,
    term_field: u64,
    term_index: u64,
    term_weight: u64,
    term_source: u64,
    values: u64,
    gathered: u64,
    peak: u64,
    v: [u64; 3],
    e: [u64; 6],
    ea: [u64; 6],
    before: [u64; 3],
    after: [u64; 3],
    sums: u64,
    lit: u64,
    loss: [u64; 5],
    psi_q: [u64; 6],
    kept: u64,
    noted: u64,
    lost: u64,
    stepped: u64,
    moved: u64,
    volume: f64,
    n: [i32; 3],
    halo: [i32; 3],
    padded: [i32; 3],
    lo: [i32; 3],
    hi: [i32; 3],
    profile_at: [i32; 3],
    l: i32,
    free_surface: i32,
    layers: i32,
    which: i32,
    from: i32,
    to: i32,
    row: i32,
    sources: i32,
    check: i32,
    skip: i32,
    mechanisms: i32,
    negate: i32,
    keep: i32,
    note: i32,
    sign: f32,
    c: [[f32; 8]; 3],
    qb: [f32; MAX_MECHANISMS],
    qa: [[f32; TERMS]; MAX_MECHANISMS],
    qk: [f32; TERMS],
}

impl Args {
    /// The addresses of the arrays `kernel` takes, in the order of its parameters.
    pub(crate) fn arrays(&self, kernel: Kernel) -> Arrays {
        let mut arrays = Arrays {
            at: [0; MOST_ARRAYS],
            len: 0,
        };
        for &family in kernel.families() {
            self.push(family, &mut arrays);
        }
        arrays
    }

    /// Adds the addresses of `family`'s arrays to `arrays`, in the order `A_<name>` lists
    /// them in `cuda/kernels.cu`.
    fn push(&self, family: Family, arrays: &mut Arrays) {
        match family {
            Family::Fields => arrays.push(&self.f),
            Family::Material => arrays.push(&self.m),
            Family::Layers => {
                arrays.push(&self.psi_v);
                arrays.push(&self.psi_s);
                arrays.push(&[self.profile]);
            }
            Family::Sponge => arrays.push(&[self.sponge]),
            Family::TermField => arrays.push(&[self.term_field]),
            Family::TermIndex => arrays.push(&[self.term_index]),
            Family::TermWeight => arrays.push(&[self.term_weight]),
            Family::TermSource => arrays.push(&[self.term_source]),
            Family::Values => arrays.push(&[self.values]),
            Family::Gathered => arrays.push(&[self.gathered]),
            Family::Peak => arrays.push(&[self.peak]),
            Family::Velocities => arrays.push(&self.v),
            Family::Strains => arrays.push(&self.e),
            Family::AdjointStrains => arrays.push(&self.ea),
            Family::Before => arrays.push(&self.before),
            Family::After => arrays.push(&self.after),
            Family::Sums => arrays.push(&[self.sums]),
            Family::Lit => arrays.push(&[self.lit]),
            Family::Loss => arrays.push(&self.loss),
            Family::PsiQ => arrays.push(&self.psi_q),
            Family::Kept => arrays.push(&[self.kept]),
            Family::Noted => arrays.push(&[self.noted]),
            Family::Lost => arrays.push(&[self.lost]),
            Family::Stepped => arrays.push(&[self.stepped]),
            Family::Moved => arrays.push(&[self.moved]),
        }
    }

    /// The numbers, as bytes: the structure every kernel takes as its first parameter.
    pub(crate) fn numbers(&self) -> &[u8] {
        let whole: *const Args = self;
        let from = std::mem::offset_of!(Args, volume);
        // SAFETY: the structure's last bytes, an eight-byte number and four-byte ones without
        // padding (a test checks its layout).
        unsafe {
            std::slice::from_raw_parts(whole.cast::<u8>().add(from), size_of::<Args>() - from)
        }
    }
}

/// Somewhere the kernels run: a GPU ([`Cuda`], [`OpenCl`]), or a CPU standing in for one
/// ([`Host`]).
/// Memory is addressed as the device addresses it, and freed with the device.
pub trait Device {
    /// What it is, for people.
    fn name(&self) -> String;

    /// Whether it computes in double precision, in which a gradient's correlations are
    /// summed: a device without it steps forward runs only.
    fn doubles(&self) -> bool {
        true
    }

    /// Makes the kernels ready for stencils `half_length` nodes long each way, and for
    /// `mechanisms` relaxation mechanisms (none where the model doesn't attenuate).
    fn prepare(&mut self, half_length: usize, mechanisms: usize) -> Result<()>;

    /// Bytes it can still allocate, if it knows.
    fn free_bytes(&mut self) -> Result<Option<usize>>;

    /// Allocates `bytes` bytes, holding anything, and returns their address.
    fn alloc(&mut self, bytes: usize) -> Result<u64>;

    /// Copies `data` to the device at `to`.
    fn upload(&mut self, to: u64, data: &[u8]) -> Result<()>;

    /// Fills `out` from the device at `from`, once the kernels launched before have run.
    fn download(&mut self, from: u64, out: &mut [u8]) -> Result<()>;

    /// Starts `kernel` on `grid` blocks of `block` threads; it may still be running when this
    /// returns. Kernels run in the order they were launched.
    fn launch(
        &mut self,
        kernel: Kernel,
        grid: [u32; 3],
        block: [u32; 3],
        args: &Args,
    ) -> Result<()>;

    /// Returns once every kernel launched has run.
    fn wait(&mut self) -> Result<()>;
}

impl<D: Device + ?Sized> Device for Box<D> {
    fn name(&self) -> String {
        (**self).name()
    }

    fn doubles(&self) -> bool {
        (**self).doubles()
    }

    fn prepare(&mut self, half_length: usize, mechanisms: usize) -> Result<()> {
        (**self).prepare(half_length, mechanisms)
    }

    fn free_bytes(&mut self) -> Result<Option<usize>> {
        (**self).free_bytes()
    }

    fn alloc(&mut self, bytes: usize) -> Result<u64> {
        (**self).alloc(bytes)
    }

    fn upload(&mut self, to: u64, data: &[u8]) -> Result<()> {
        (**self).upload(to, data)
    }

    fn download(&mut self, from: u64, out: &mut [u8]) -> Result<()> {
        (**self).download(from, out)
    }

    fn launch(
        &mut self,
        kernel: Kernel,
        grid: [u32; 3],
        block: [u32; 3],
        args: &Args,
    ) -> Result<()> {
        (**self).launch(kernel, grid, block, args)
    }

    fn wait(&mut self) -> Result<()> {
        (**self).wait()
    }
}

/// One device that several hold, each launching on it in turn: what is launched runs in the
/// order launched, whoever launched it. The kernels are compiled once for each stencil
/// length and number of mechanisms.
pub struct Shared<D>(Rc<RefCell<(D, Option<[usize; 2]>)>>);

impl<D> Shared<D> {
    pub fn new(device: D) -> Self {
        Self(Rc::new(RefCell::new((device, None))))
    }
}

impl<D> Clone for Shared<D> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<D: Device> Device for Shared<D> {
    fn name(&self) -> String {
        self.0.borrow().0.name()
    }

    fn doubles(&self) -> bool {
        self.0.borrow().0.doubles()
    }

    fn prepare(&mut self, half_length: usize, mechanisms: usize) -> Result<()> {
        let mut held = self.0.borrow_mut();
        if held.1 != Some([half_length, mechanisms]) {
            held.0.prepare(half_length, mechanisms)?;
            held.1 = Some([half_length, mechanisms]);
        }
        Ok(())
    }

    fn free_bytes(&mut self) -> Result<Option<usize>> {
        self.0.borrow_mut().0.free_bytes()
    }

    fn alloc(&mut self, bytes: usize) -> Result<u64> {
        self.0.borrow_mut().0.alloc(bytes)
    }

    fn upload(&mut self, to: u64, data: &[u8]) -> Result<()> {
        self.0.borrow_mut().0.upload(to, data)
    }

    fn download(&mut self, from: u64, out: &mut [u8]) -> Result<()> {
        self.0.borrow_mut().0.download(from, out)
    }

    fn launch(
        &mut self,
        kernel: Kernel,
        grid: [u32; 3],
        block: [u32; 3],
        args: &Args,
    ) -> Result<()> {
        self.0.borrow_mut().0.launch(kernel, grid, block, args)
    }

    fn wait(&mut self) -> Result<()> {
        self.0.borrow_mut().0.wait()
    }
}

/// The values of a slice as bytes, to cross to a device.
fn bytes<T: Plain>(v: &[T]) -> &[u8] {
    // SAFETY: `Plain` types have no padding and any bytes are a value of them.
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast(), size_of_val(v)) }
}

fn bytes_mut<T: Plain>(v: &mut [T]) -> &mut [u8] {
    // SAFETY: as in `bytes`.
    unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr().cast(), size_of_val(v)) }
}

/// Numbers that are the same bytes on the device.
trait Plain: Copy {}
impl Plain for f32 {}
impl Plain for i32 {}
impl Plain for f64 {}
impl Plain for [f64; 8] {}
impl Plain for [f64; 5] {}
impl Plain for [f32; 9] {}
impl Plain for [f32; 6] {}
impl Plain for [f32; 4] {}

/// Threads per block of the short kernels that run along one index.
const LINE: u32 = 256;

/// What a run keeps of its relaxations as the kernels take it (`kept` in `cuda/kernels.cu`):
/// twelve values a padded node, of `len`, the strain's six and then the loss's.
fn interleaved(relaxed: &Relaxed, len: usize) -> Result<Vec<f32>> {
    let mut of_nodes = vec![0.0f32; 12 * len];
    for (c, values) in relaxed.strain.iter().chain(&relaxed.loss).enumerate() {
        ensure!(values.len() == len, "what is kept is on the padded grid");
        for (node, &v) in of_nodes.as_chunks_mut::<12>().0.iter_mut().zip(values) {
            node[c] = v;
        }
    }
    Ok(of_nodes)
}

/// Bytes of receivers' readings kept on the device before they are fetched.
const GATHERED_BYTES: usize = crate::memory::GPU_RECEIVER_BUFFER as usize;

/// A solver's wavefield on a device, stepped there.
pub struct GpuSolver<D: Device> {
    device: D,
    args: Args,
    grid: Grid,
    dt: f64,
    free_surface: bool,
    sponge: bool,
    /// Whether the model attenuates, and the stress update is the mechanisms' ([`Kernel::Relax`]).
    relaxing: bool,
    /// Threads along x, y and z of a block of the sweeps over the nodes.
    block: [u32; 3],
    /// Steps taken.
    pub step: usize,
    /// The terms of the forces, the moment tensors and the receivers, among all the terms on
    /// the device.
    forces: Range<usize>,
    moments: Range<usize>,
    receivers: Range<usize>,
    /// Steps the sources have values for.
    steps: usize,
    /// The strains that enter with the stresses in a medium that attenuates, if any are
    /// attached ([`GpuSolver::attach_strains`]).
    strains: Option<Strains>,
    /// Samples the device keeps before they must be fetched, and how many it holds now.
    chunk: usize,
    held: usize,
    /// Bytes allocated on the device.
    bytes: usize,
}

impl<D: Device> GpuSolver<D> {
    /// The state of `solver` on `device`, ready to step from there.
    pub fn new(mut device: D, solver: &Solver) -> Result<Self> {
        let g = solver.grid();
        let l = solver.stencil().half_length();
        let sponge = solver.sponge();
        let memory = solver.layers().map(|p| p.each_ref().map(Vec::len));
        let layers: usize = memory.iter().flatten().sum();
        let relaxation = solver.relaxation();
        // Each strain rate's memory of the mechanisms, where the model attenuates.
        let relaxing = solver.relaxing()[0].len();
        // The kernels index with 32-bit integers.
        ensure!(
            g.padded_len() < i32::MAX as usize
                && 3 * layers < i32::MAX as usize
                && relaxing < i32::MAX as usize,
            "{} nodes are more than the GPU's kernels index",
            g.padded_len()
        );
        let losses = if relaxation.is_some() { 5 } else { 0 };
        let need = 4 * ((17 + losses) * g.padded_len() + layers + 6 * relaxing);
        if let Some(free) = device.free_bytes()? {
            ensure!(
                need <= free,
                "the run needs {:.2} GiB on the GPU, which has {:.2} GiB free",
                need as f64 / (1u64 << 30) as f64,
                free as f64 / (1u64 << 30) as f64
            );
        }
        device.prepare(l, relaxation.map_or(0, |r| r.stepping.b.len()))?;

        let mut gpu = Self {
            device,
            args: Args::default(),
            grid: g,
            dt: solver.dt(),
            free_surface: solver.free_surface(),
            sponge: sponge.is_some(),
            relaxing: relaxation.is_some(),
            block: block_shape(&g)?,
            step: solver.step,
            forces: 0..0,
            moments: 0..0,
            receivers: 0..0,
            steps: 0,
            strains: None,
            chunk: 0,
            held: 0,
            bytes: 0,
        };
        let int = |v: usize| v as i32;
        let a = &mut gpu.args;
        a.n = g.n.map(int);
        a.halo = g.halos().map(int);
        a.padded = g.padded().map(int);
        a.l = int(l);
        a.free_surface = solver.free_surface() as i32;
        a.layers = 1;
        a.sign = 1.0;
        for axis in 0..3 {
            let inside = solver.cpml()[axis].interior();
            a.lo[axis] = int(inside.start);
            a.hi[axis] = int(g.n[axis] - inside.end);
            // As Stencil::forward and backward scale them, in single precision.
            let ih = (1.0 / g.h[axis]) as f32;
            for (c, &s) in a.c[axis].iter_mut().zip(solver.stencil().single()) {
                *c = s * ih;
            }
        }

        // Each axis's layers: at the nodes a, b and 1/κ for every slab node, then the same
        // at the half nodes.
        let mut profile = Vec::new();
        for (axis, start) in gpu.args.profile_at.iter_mut().enumerate() {
            *start = int(profile.len());
            for at in [Stagger::Node, Stagger::Half] {
                let p = solver.cpml()[axis].profile(at);
                for part in [&p.a, &p.b, &p.inv_kappa] {
                    profile.extend_from_slice(part);
                }
            }
        }
        gpu.args.profile = gpu.put(&profile)?;
        if let Some(factors) = sponge {
            gpu.args.sponge = gpu.put(&factors.concat())?;
        }
        let m = solver.material();
        for (to, values) in [&m.bx, &m.by, &m.bz, &m.lam, &m.l2m, &m.mxy, &m.mxz, &m.myz]
            .into_iter()
            .enumerate()
        {
            gpu.args.m[to] = gpu.put(values)?;
        }
        if let Some(r) = relaxation {
            // 1/Q where each modulus acts, and what steps the mechanisms.
            for (to, values) in [&r.bulk, &r.shear, &r.sxy, &r.sxz, &r.syz]
                .into_iter()
                .enumerate()
            {
                gpu.args.loss[to] = gpu.put(values)?;
            }
            let step = &r.stepping;
            gpu.args.mechanisms = int(step.b.len());
            gpu.args.qb[..step.b.len()].copy_from_slice(&step.b);
            gpu.args.qa[..step.a.len()].copy_from_slice(&step.a);
            gpu.args.qk = step.k;
        }
        for q in 0..9 {
            gpu.args.f[q] = gpu.reserve(4 * g.padded_len())?;
        }
        let [of_v, of_s] = memory;
        for (axis, (v, s)) in of_v.into_iter().zip(of_s).enumerate() {
            gpu.args.psi_v[axis] = gpu.reserve(4 * v)?;
            gpu.args.psi_s[axis] = gpu.reserve(4 * s)?;
        }
        if relaxing > 0 {
            for q in 0..6 {
                gpu.args.psi_q[q] = gpu.reserve(4 * relaxing)?;
            }
        }
        gpu.args.peak = gpu.reserve(4 * (g.n[1] * g.n[2]).max(4))?;
        gpu.check_layout()?;
        gpu.upload(solver)?;
        Ok(gpu)
    }

    /// What it runs on.
    pub fn device(&self) -> &D {
        &self.device
    }

    /// Bytes it holds on the device.
    pub fn memory_bytes(&self) -> usize {
        self.bytes
    }

    fn reserve(&mut self, bytes: usize) -> Result<u64> {
        self.bytes += bytes;
        self.device.alloc(bytes)
    }

    /// `values` on the device, in an array of their own.
    fn put<T: Plain>(&mut self, values: &[T]) -> Result<u64> {
        let at = self.reserve(size_of_val(values))?;
        self.device.upload(at, bytes(values))?;
        Ok(at)
    }

    /// Makes sure the kernels read the arguments as they are written here: a kernel sends
    /// back the structure's size and its last members.
    fn check_layout(&mut self) -> Result<()> {
        let mut args = self.args;
        (args.check, args.sign, args.qk[2]) = (0x5eed, -3.5, 0.625);
        self.device.launch(Kernel::Layout, [1; 3], [1; 3], &args)?;
        let mut back = [0.0f32; 4];
        self.device.download(self.args.peak, bytes_mut(&mut back))?;
        ensure!(
            back == [self.args.numbers().len() as f32, 0x5eed as f32, -3.5, 0.625],
            "the kernels read their arguments differently from how they are passed \
             ({back:?} came back)"
        );
        Ok(())
    }

    /// Takes `solver`'s fields, layers' memory and step count.
    pub fn upload(&mut self, solver: &Solver) -> Result<()> {
        ensure!(solver.grid() == self.grid, "another grid's solver");
        self.upload_parts(
            solver.fields.arrays(),
            solver.layers(),
            solver.relaxing(),
            solver.step,
        )
    }

    /// Takes up `state`, one of this solver's ([`Solver::state`]).
    pub fn upload_state(&mut self, state: &State) -> Result<()> {
        self.upload_parts(
            state.fields().arrays(),
            state.layers(),
            state.relaxing(),
            state.step(),
        )
    }

    fn upload_parts(
        &mut self,
        fields: [&Vec<f32>; 9],
        [psi_v, psi_s]: [&[Vec<f32>; 3]; 2],
        psi_q: &[Vec<f32>; 6],
        step: usize,
    ) -> Result<()> {
        ensure!(
            fields.iter().all(|f| f.len() == self.grid.padded_len()),
            "another grid's fields"
        );
        for (at, values) in self.args.f.into_iter().zip(fields) {
            self.device.upload(at, bytes(values))?;
        }
        for (at, values) in
            (self.args.psi_v.into_iter().zip(psi_v)).chain(self.args.psi_s.into_iter().zip(psi_s))
        {
            self.device.upload(at, bytes(values))?;
        }
        if self.relaxing {
            for (at, values) in self.args.psi_q.into_iter().zip(psi_q) {
                self.device.upload(at, bytes(values))?;
            }
        }
        self.step = step;
        Ok(())
    }

    /// Gives `solver` the fields, the layers' memory and the step count held here.
    pub fn download(&mut self, solver: &mut Solver) -> Result<()> {
        ensure!(solver.grid() == self.grid, "another grid's solver");
        // Apart from the solver for a moment, to borrow both.
        let mut fields = std::mem::replace(&mut solver.fields, crate::solver::Fields::zeros(0));
        let (layers, relaxing) = solver.memory_mut();
        let done = Self::download_parts(
            &mut self.device,
            &self.args,
            fields.arrays_mut(),
            layers,
            relaxing,
        );
        solver.fields = fields;
        done?;
        solver.step = self.step;
        Ok(())
    }

    /// Gives `state` (one of this solver's) the fields, the layers' memory and the step count
    /// held here.
    pub fn download_state(&mut self, state: &mut State) -> Result<()> {
        let (fields, layers, relaxing, step) = state.parts_mut();
        ensure!(
            fields
                .arrays()
                .iter()
                .all(|f| f.len() == self.grid.padded_len()),
            "another grid's state"
        );
        Self::download_parts(
            &mut self.device,
            &self.args,
            fields.arrays_mut(),
            layers,
            relaxing,
        )?;
        *step = self.step;
        Ok(())
    }

    fn download_parts(
        device: &mut D,
        args: &Args,
        fields: [&mut Vec<f32>; 9],
        [psi_v, psi_s]: [&mut [Vec<f32>; 3]; 2],
        psi_q: &mut [Vec<f32>; 6],
    ) -> Result<()> {
        for (at, values) in args.f.into_iter().zip(fields) {
            device.download(at, bytes_mut(values))?;
        }
        for (at, values) in (args.psi_v.into_iter().zip(psi_v.iter_mut()))
            .chain(args.psi_s.into_iter().zip(psi_s.iter_mut()))
        {
            device.download(at, bytes_mut(values))?;
        }
        // Where the model doesn't attenuate there is none, here or there.
        if args.mechanisms > 0 {
            for (at, values) in args.psi_q.into_iter().zip(psi_q.iter_mut()) {
                device.download(at, bytes_mut(values))?;
            }
        }
        Ok(())
    }

    /// Puts the sources of a run of `steps` steps, and its receivers, on the device:
    /// [`GpuSolver::step`] then adds the sources, and [`GpuSolver::record`] reads the
    /// receivers.
    pub fn attach(
        &mut self,
        sources: &[Source],
        steps: usize,
        receivers: &Receivers,
    ) -> Result<()> {
        // Forces, then moment tensors: each kind in the sources' order, as a step adds them.
        let of_kind = |forces: bool| -> Vec<(&PointOp, usize)> {
            (sources.iter().enumerate())
                .filter(|(_, s)| s.is_force() == forces)
                .map(|(i, s)| (&s.op, i))
                .collect()
        };
        // What each source adds at each step, as Solver::step_with asks for it: a force with
        // the velocities at n·dt, a moment tensor with the stresses half a step later.
        let mut values = Vec::with_capacity(steps * sources.len());
        for n in 0..steps {
            let t = n as f64 * self.dt;
            for source in sources {
                let t = if source.is_force() {
                    t
                } else {
                    t + 0.5 * self.dt
                };
                values.push(source.value(n, t));
            }
        }
        let receiving: Vec<&PointOp> = receivers.ops.iter().flatten().collect();
        self.attach_ops(
            [&of_kind(true), &of_kind(false)],
            sources.len(),
            &values,
            steps,
            &receiving,
            receivers.samples,
        )
    }

    /// Puts on the device what a run of `steps` steps adds and reads: `added` the operators
    /// added with the velocities, then those added with the stresses, each with its column in
    /// the row of `columns` values that `values` holds for each step; and the operators of the
    /// receivers, which read `samples` samples.
    fn attach_ops(
        &mut self,
        added: [&[(&PointOp, usize)]; 2],
        columns: usize,
        values: &[f32],
        steps: usize,
        receivers: &[&PointOp],
        samples: usize,
    ) -> Result<()> {
        ensure!(
            values.len() == steps * columns
                && added
                    .iter()
                    .flat_map(|a| a.iter())
                    .all(|&(_, c)| c < columns),
            "{} values for {steps} steps of {columns}",
            values.len()
        );
        let mut terms = Terms::default();
        for (k, ops) in added.into_iter().enumerate() {
            let start = terms.len();
            for &(op, column) in ops {
                terms.extend(op, column);
            }
            let range = start..terms.len();
            terms.by_target(range.clone());
            if k == 0 {
                self.forces = range;
            } else {
                self.moments = range;
            }
        }
        let start = terms.len();
        for op in receivers {
            terms.extend(op, 0);
        }
        self.receivers = start..terms.len();
        ensure!(
            terms.len() < i32::MAX as usize
                && steps < i32::MAX as usize
                && values.len() < i32::MAX as usize,
            "too many terms"
        );
        self.steps = steps;
        self.args.sources = columns as i32;
        self.args.values = self.put(values)?;
        self.args.term_field = self.put(&terms.field)?;
        self.args.term_index = self.put(&terms.index)?;
        self.args.term_weight = self.put(&terms.weight)?;
        self.args.term_source = self.put(&terms.source)?;

        let row = 4 * self.receivers.len();
        self.chunk = match row {
            0 => samples.max(1),
            _ => (GATHERED_BYTES / row).clamp(1, samples.max(1)),
        };
        self.held = 0;
        self.args.gathered = self.reserve(self.chunk * row)?;
        Ok(())
    }

    /// Advances one step, with the sources attached: [`Solver::step_with`], in its order.
    pub fn step(&mut self) -> Result<()> {
        self.step_with(|_| Ok(()), |_| Ok(()))
    }

    /// [`GpuSolver::step`], `velocity` and `stress` adding sources of their own after the
    /// attached ones, where [`Solver::step_with`] calls its `force` and `moment`.
    fn step_with(
        &mut self,
        velocity: impl FnOnce(&mut Self) -> Result<()>,
        stress: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<()> {
        self.step_velocity_with(velocity)?;
        self.step_stress_with(stress)
    }

    /// The first half of [`GpuSolver::step_with`]: the velocities
    /// ([`Solver::step_velocity_with`]). A gradient in a medium that attenuates correlates
    /// between the halves of its adjoint run's steps.
    fn step_velocity_with(&mut self, velocity: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        (self.args.sign, self.args.layers) = (1.0, 1);
        self.sweep(Kernel::Velocity)?;
        self.inject(self.forces.clone())?;
        velocity(self)?;
        if self.free_surface {
            self.mirror(0, 1.0)?;
        }
        Ok(())
    }

    /// The second half: the stresses ([`Solver::step_stress_with`], or in a medium that
    /// attenuates [`Solver::step_stress_keeping`], with what [`GpuSolver::keep`] and
    /// [`GpuSolver::note`] asked for); it counts the step. The strains attached enter after
    /// the attached sources, as an adjoint run's pressure residuals do
    /// ([`crate::adjoint::Adjoint`]).
    fn step_stress_with(&mut self, stress: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        (self.args.sign, self.args.layers) = (1.0, 1);
        self.sweep(match self.relaxing {
            true if self.args.keep != 0 || self.args.note != 0 => Kernel::Keep,
            true => Kernel::Relax,
            false => Kernel::Stress,
        })?;
        self.inject(self.moments.clone())?;
        self.impulses()?;
        stress(self)?;
        if self.sponge {
            self.sweep(Kernel::Damp)?;
        }
        if self.free_surface {
            self.mirror(1, -1.0)?;
        }
        self.step += 1;
        Ok(())
    }

    /// From here on, keeps on the device what the relaxations make of this run's strain
    /// rates, and of the strains attached, as an adjoint run keeps it for a gradient
    /// ([`Relaxed`]), starting from `relaxed`: twelve values a padded node, the strain's six
    /// and then the loss's.
    fn keep(&mut self, relaxed: &Relaxed) -> Result<()> {
        ensure!(
            self.relaxing,
            "only a medium that attenuates keeps its relaxed strain"
        );
        let of_nodes = interleaved(relaxed, self.grid.padded_len())?;
        self.args.kept = self.put(&of_nodes)?;
        self.args.keep = 1;
        Ok(())
    }

    /// From here on what is kept is each step's alone, written over the step's before
    /// ([`Relaxed::clear`] before each step): what a Born run scatters of the forward run,
    /// and an adjoint run's change of the adjoint run. Where it is kept, from zeros unless
    /// [`GpuSolver::keep`] put something there.
    fn keep_each_step(&mut self) -> Result<u64> {
        ensure!(
            self.relaxing,
            "only a medium that attenuates keeps its relaxed strain"
        );
        if self.args.kept == 0 {
            self.args.kept = self.put(&vec![0.0f32; 12 * self.grid.padded_len()])?;
        }
        self.args.keep = 2;
        Ok(self.args.kept)
    }

    /// From here on, writes ∂z vz as each step's free surface fixes it into `plane` on the
    /// device, a value a node of the surface's plane ([`Solver::step_noting`]); 0 for
    /// nowhere. Only a medium that attenuates notes it.
    fn note(&mut self, plane: u64) {
        self.args.noted = plane;
        self.args.note = (plane != 0 && self.relaxing && self.free_surface) as i32;
    }

    /// Attaches strains that enter with the stresses of a medium that attenuates
    /// ([`Solver::add_strain`]): each of `ops` with its column in the rows of values
    /// attached before ([`GpuSolver::attach_ops`]).
    fn attach_strains(&mut self, ops: &[(&StrainOp, usize)]) -> Result<()> {
        ensure!(self.relaxing, "a strain enters a medium that attenuates");
        let columns = self.args.sources as usize;
        let (mut index, mut weight, mut source) = (Vec::new(), Vec::new(), Vec::new());
        for &(op, column) in ops {
            ensure!(column < columns, "column {column} of {columns}");
            for &(p, _, w) in &op.nodes {
                index.push(p as i32);
                weight.extend(w);
                source.push(column as i32);
            }
        }
        ensure!(index.len() < i32::MAX as usize / 3, "too many terms");
        self.strains = Some(Strains {
            nodes: index.len(),
            index: self.put(&index)?,
            weight: self.put(&weight)?,
            source: self.put(&source)?,
        });
        Ok(())
    }

    /// Adds the strains attached for the step being taken, if the sources have values for
    /// it.
    fn impulses(&mut self) -> Result<()> {
        let Some(strains) = &self.strains else {
            return Ok(());
        };
        if strains.nodes == 0 || self.step >= self.steps {
            return Ok(());
        }
        let args = Args {
            term_index: strains.index,
            term_weight: strains.weight,
            term_source: strains.source,
            from: 0,
            to: strains.nodes as i32,
            row: self.step as i32,
            ..self.args
        };
        self.device.launch(Kernel::Impulse, [1; 3], [1; 3], &args)
    }

    /// Launches a kernel that takes a thread per node.
    fn sweep(&mut self, kernel: Kernel) -> Result<()> {
        let args = self.args;
        self.sweep_with(kernel, &args)
    }

    /// Launches a kernel that takes a thread per node, with `args`.
    fn sweep_with(&mut self, kernel: Kernel, args: &Args) -> Result<()> {
        let grid = std::array::from_fn(|a| (self.grid.n[a] as u32).div_ceil(self.block[a]));
        self.device.launch(kernel, grid, self.block, args)
    }

    /// Launches a kernel that takes a thread per value of a padded array, with `args`.
    fn along(&mut self, kernel: Kernel, args: &Args) -> Result<()> {
        let grid = [(self.grid.padded_len() as u32).div_ceil(LINE), 1, 1];
        self.device.launch(kernel, grid, [LINE, 1, 1], args)
    }

    /// Where its velocities are.
    fn velocities(&self) -> [u64; 3] {
        let [vx, vy, vz, ..] = self.args.f;
        [vx, vy, vz]
    }

    /// Adds the sources' terms `terms` for the step being taken, if they have values for it.
    fn inject(&mut self, terms: Range<usize>) -> Result<()> {
        if terms.is_empty() || self.step >= self.steps {
            return Ok(());
        }
        let args = Args {
            from: terms.start as i32,
            to: terms.end as i32,
            row: self.step as i32,
            ..self.args
        };
        let grid = [(terms.len() as u32).div_ceil(LINE), 1, 1];
        self.device
            .launch(Kernel::Inject, grid, [LINE, 1, 1], &args)
    }

    /// Mirrors the velocities (`which` 0) or the stresses that vanish on the free surface (1)
    /// across it, with `sign`.
    fn mirror(&mut self, which: i32, sign: f32) -> Result<()> {
        let args = Args {
            which,
            sign,
            ..self.args
        };
        let grid = [
            (self.grid.plane_len() as u32).div_ceil(LINE),
            self.grid.halos()[2] as u32,
            1,
        ];
        self.device
            .launch(Kernel::Mirror, grid, [LINE, 1, 1], &args)
    }

    /// Reads the receivers attached, as their next sample; `receivers` gets it, and those
    /// before it, when the device has kept as many as it has room for
    /// ([`GpuSolver::fetch`]). Nothing if they are full.
    pub fn record(&mut self, receivers: &mut Receivers) -> Result<()> {
        if receivers.recorded() + self.held == receivers.samples {
            return Ok(());
        }
        if !self.receivers.is_empty() {
            let args = Args {
                from: self.receivers.start as i32,
                to: self.receivers.end as i32,
                row: self.held as i32,
                ..self.args
            };
            let grid = [(self.receivers.len() as u32).div_ceil(LINE), 1, 1];
            self.device
                .launch(Kernel::Gather, grid, [LINE, 1, 1], &args)?;
        }
        self.held += 1;
        if self.held == self.chunk {
            self.fetch(receivers)?;
        }
        Ok(())
    }

    /// Hands `receivers` the samples the device still keeps: each trace's is the weighted sum
    /// of what its terms read, taken here exactly as [`PointOp::sample`] takes it.
    pub fn fetch(&mut self, receivers: &mut Receivers) -> Result<()> {
        let row = self.receivers.len();
        let mut gathered = vec![0.0f32; self.held * row];
        self.device
            .download(self.args.gathered, bytes_mut(&mut gathered))?;
        for m in 0..self.held {
            let mut read = &gathered[m * row..(m + 1) * row];
            receivers.record_with(|op| {
                let (values, rest) = read.split_at(op.terms.len());
                read = rest;
                op.weigh(values)
            });
        }
        self.held = 0;
        Ok(())
    }

    /// The largest particle-velocity component anywhere, or infinity if any is not finite
    /// ([`Solver::peak_velocity`]).
    pub fn peak_velocity(&mut self) -> Result<f32> {
        let [_, ny, nz] = self.grid.n;
        let grid = [(ny as u32).div_ceil(16), (nz as u32).div_ceil(16), 1];
        self.device
            .launch(Kernel::Peak, grid, [16, 16, 1], &self.args)?;
        let mut rows = vec![0.0f32; ny * nz];
        self.device.download(self.args.peak, bytes_mut(&mut rows))?;
        Ok(rows.into_iter().fold(0.0, f32::max))
    }

    /// Returns once the device has taken every step asked of it.
    pub fn wait(&mut self) -> Result<()> {
        self.device.wait()
    }

    /// `band` on the device: where each value of its records is read from, and room for one
    /// record, which [`GpuSolver::save_band`] and [`GpuSolver::step_back`] pass through. The
    /// records themselves stay with the caller.
    pub fn band(&mut self, band: &Band) -> Result<DeviceBand> {
        let len = band.len();
        ensure!(
            len < i32::MAX as usize,
            "a band of {len} values is more than the GPU's kernels index"
        );
        let (mut field, mut index) = (Vec::with_capacity(len), Vec::with_capacity(len));
        for (f, i) in band.positions() {
            field.push(Field::ALL.iter().position(|&g| g == f).expect("a field") as i32);
            index.push(i as i32);
        }
        Ok(DeviceBand {
            field: self.put(&field)?,
            index: self.put(&index)?,
            record: self.reserve(4 * len)?,
            len,
            velocities: band.velocity_len(),
        })
    }

    /// Copies the band of the state held into `record`, one of `band`'s records
    /// ([`Band::save`]).
    pub fn save_band(&mut self, band: &DeviceBand, record: &mut [f32]) -> Result<()> {
        ensure!(record.len() == band.len, "another band's record");
        if band.len == 0 {
            return Ok(());
        }
        let args = Args {
            term_field: band.field,
            term_index: band.index,
            gathered: band.record,
            from: 0,
            to: band.len as i32,
            row: 0,
            ..self.args
        };
        let grid = [(band.len as u32).div_ceil(LINE), 1, 1];
        self.device
            .launch(Kernel::Gather, grid, [LINE, 1, 1], &args)?;
        self.device.download(band.record, bytes_mut(record))
    }

    /// Takes the last step back inside `band` ([`Solver::step_back_with`], in its order) from
    /// `before`, the band's record of the state before that step, withdrawing what the
    /// attached sources added during it ([`Source::withdraw`]). The layers' memory is left as
    /// it was, so upload a [`State`] before stepping forward again.
    pub fn step_back(&mut self, band: &DeviceBand, before: &[f32]) -> Result<()> {
        ensure!(self.step > 0, "no step to take back");
        ensure!(before.len() == band.len, "another band's record");
        if band.len > 0 {
            self.device.upload(band.record, bytes(before))?;
        }
        self.step -= 1;
        let kept = self.args;
        // The increments subtracted, the layers' memory left alone, the sources withdrawn.
        (self.args.sign, self.args.layers, self.args.negate) = (-1.0, 0, 1);
        let back = self.undo(band);
        (self.args.sign, self.args.layers, self.args.negate) =
            (kept.sign, kept.layers, kept.negate);
        back
    }

    /// [`GpuSolver::step_back`]'s operations, with its arguments set.
    fn undo(&mut self, band: &DeviceBand) -> Result<()> {
        self.inject(self.moments.clone())?;
        self.sweep(Kernel::Stress)?;
        self.place(band, band.velocities..band.len)?;
        if self.free_surface {
            self.mirror(1, -1.0)?;
        }
        self.inject(self.forces.clone())?;
        self.sweep(Kernel::Velocity)?;
        self.place(band, 0..band.velocities)?;
        if self.free_surface {
            self.mirror(0, 1.0)?;
        }
        Ok(())
    }

    /// Puts the values `terms` of the record on the device back where `band` read them.
    fn place(&mut self, band: &DeviceBand, terms: Range<usize>) -> Result<()> {
        if terms.is_empty() {
            return Ok(());
        }
        let args = Args {
            term_field: band.field,
            term_index: band.index,
            gathered: band.record,
            from: terms.start as i32,
            to: terms.end as i32,
            ..self.args
        };
        let grid = [(terms.len() as u32).div_ceil(LINE), 1, 1];
        self.device.launch(Kernel::Place, grid, [LINE, 1, 1], &args)
    }
}

/// A [`Band`] on a device ([`GpuSolver::band`]): where each value of a record is read from,
/// and one record.
pub struct DeviceBand {
    /// Each value's field and padded index.
    field: u64,
    index: u64,
    /// The record passing through.
    record: u64,
    /// Values in a record, and those of them that are velocities, its first.
    len: usize,
    velocities: usize,
}

/// Strains attached to a run on a device ([`GpuSolver::attach_strains`]): each node's padded
/// index, its weights for εxx, εyy and εzz (three a node), and the column of its value.
struct Strains {
    index: u64,
    weight: u64,
    source: u64,
    nodes: usize,
}

/// The terms of point operators, as the device holds them.
#[derive(Default)]
struct Terms {
    field: Vec<i32>,
    index: Vec<i32>,
    weight: Vec<f32>,
    /// The source whose value each takes.
    source: Vec<i32>,
}

impl Terms {
    fn len(&self) -> usize {
        self.field.len()
    }

    fn extend(&mut self, op: &PointOp, source: usize) {
        for &(field, index, weight) in &op.terms {
            let f = Field::ALL
                .iter()
                .position(|&f| f == field)
                .expect("a field");
            self.push(f as i32, index as i32, weight, source as i32);
        }
    }

    fn push(&mut self, field: i32, index: i32, weight: f32, source: i32) {
        self.field.push(field);
        self.index.push(index);
        self.weight.push(weight);
        self.source.push(source);
    }

    /// Puts the terms of `range` together by target, the field and index each adds to,
    /// keeping each target's terms in the order they came: the `inject` kernel adds a
    /// target's terms in one thread, one after another as the solver adds them, and
    /// different targets' at once, so a value ends with the same bits as when every term
    /// was added in turn. Terms that share a target are many where the receivers'
    /// interpolation overlaps: an adjoint run's residuals on a line of receivers a node
    /// apart, eight terms a component at order 8, came to 10,256 terms a step in one thread.
    fn by_target(&mut self, range: Range<usize>) {
        let mut order: Vec<usize> = range.clone().collect();
        // A stable sort: a target's terms stay in their order.
        order.sort_by_key(|&t| (self.field[t], self.index[t]));
        let take = |v: &mut Vec<i32>| {
            let picked: Vec<i32> = order.iter().map(|&t| v[t]).collect();
            v[range.clone()].copy_from_slice(&picked);
        };
        take(&mut self.field);
        take(&mut self.index);
        take(&mut self.source);
        let picked: Vec<f32> = order.iter().map(|&t| self.weight[t]).collect();
        self.weight[range.clone()].copy_from_slice(&picked);
    }
}

/// Threads along x, y and z of a block of the sweeps over the nodes of `g`: rows of 32 along
/// x, the direction memory runs, and a few rows and planes of them (one row on a 2D grid);
/// [`BLOCK_VARIABLE`] sets another.
fn block_shape(g: &Grid) -> Result<[u32; 3]> {
    if let Ok(text) = std::env::var(BLOCK_VARIABLE) {
        let parts: Vec<u32> = text
            .split(',')
            .map(|p| p.trim().parse())
            .collect::<Result<_, _>>()
            .with_context(|| format!("{BLOCK_VARIABLE}={text} isn't three numbers"))?;
        let block: [u32; 3] = parts
            .try_into()
            .ok()
            .with_context(|| format!("{BLOCK_VARIABLE}={text} isn't three numbers"))?;
        ensure!(
            block.iter().all(|&b| b > 0) && block.iter().product::<u32>() <= 1024,
            "{BLOCK_VARIABLE}={text}: a block is 1 to 1024 threads"
        );
        return Ok(block);
    }
    Ok(if g.is_2d() { [64, 1, 4] } else { [32, 4, 4] })
}

/// Runs every step of `sim` on `device` as [`Simulation::run`] does on the CPU, and leaves
/// it as that would: the traces, the fields and the snapshots written into `out` are the
/// same, bit for bit unless the device says otherwise ([`Device::name`]).
pub fn run<D: Device>(
    sim: &mut Simulation,
    device: D,
    out: Option<&Path>,
    progress: bool,
) -> Result<()> {
    let snap_dir = out.map(|d| d.join("snapshots"));
    if let Some(dir) = &snap_dir
        && !sim.snapshots.is_empty()
    {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let mut gpu = GpuSolver::new(device, &sim.solver)?;
    gpu.attach(&sim.sources, sim.steps, &sim.receivers)?;
    let name = gpu.device().name();
    if progress {
        eprintln!("device    {name}");
    }
    sim.info.device = Some(name);
    let start = Instant::now();
    let mut last_report = start;
    let cells = sim.solver.grid().interior_len() as f64;
    let first = gpu.step;
    while gpu.step < sim.steps {
        let n = gpu.step;
        gpu.step()?;
        if n.is_multiple_of(sim.record_every) {
            gpu.record(&mut sim.receivers)?;
        }
        let done = gpu.step;
        if let Some(dir) = &snap_dir
            && sim.snapshots.iter().any(|s| s.due(done))
        {
            gpu.download(&mut sim.solver)?;
            for s in sim.snapshots.iter().filter(|s| s.due(done)) {
                s.write(dir, &sim.solver)?;
            }
        }
        // The steps are queued, not waited for, so the clock is read only now and then; the
        // check below waits for them.
        let report = progress
            && (done == sim.steps
                || (done % 20 == 0 && last_report.elapsed() >= Duration::from_secs(2)));
        if report || done % 100 == 0 || done == sim.steps {
            let peak = gpu.peak_velocity()?;
            if !peak.is_finite() {
                bail!(
                    "the wavefield blew up by step {done}; check the model, or lower dt or courant"
                );
            }
            if report {
                last_report = Instant::now();
                let elapsed = start.elapsed().as_secs_f64();
                let eta = elapsed / (done - first) as f64 * (sim.steps - done) as f64;
                eprintln!(
                    "step {done:>6}/{}  t {:.4} s  peak |v| {peak:.3e} m/s  {:.0} Mcells/s  {} left",
                    sim.steps,
                    done as f64 * sim.solver.dt(),
                    cells * (done - first) as f64 / elapsed / 1e6,
                    human_time(eta),
                );
            }
        }
    }
    // The last step's check above waited for the card, so this is the stepping's time, as
    // the progress line's.
    sim.record_speed(gpu.step - first, start.elapsed().as_secs_f64());
    gpu.fetch(&mut sim.receivers)?;
    gpu.download(&mut sim.solver)?;
    sim.finish();
    Ok(())
}

/// The environment variable that makes the OpenCL tests fail, instead of pass idly, where
/// there is no OpenCL device.
#[cfg(test)]
pub(crate) const REQUIRE_OPENCL: &str = "VIBE_RATIONS_OPENCL_REQUIRED";

/// What a gradient run of `sim` on a device holds there that a plan leaves out
/// ([`crate::memory::Plan::gpu_gradient_bytes`]): the operators' weights, 16 bytes a term
/// (the sources' and receivers' in the forward run, the residuals' in the adjoint run, and
/// the pressure residuals' into the adjoint strain, or where the model attenuates their
/// strains', 20 bytes a node); and the bytes the receivers' readings take, which the plan
/// counts at their most, [`GATHERED_BYTES`].
#[cfg(test)]
pub(crate) fn unplanned_gradient_bytes(sim: &Simulation) -> (usize, usize) {
    let mut forward = GpuSolver::new(Host::build().unwrap(), &sim.solver).unwrap();
    forward
        .attach(&sim.sources, sim.steps, &sim.receivers)
        .unwrap();
    let r = &sim.receivers;
    let residuals = vec![vec![0.0f32; r.points.len() * r.samples]; r.components.len()];
    let adjoint = crate::adjoint::Adjoint::new(sim, residuals.clone()).unwrap();
    let ([velocity, stress], _) = adjoint.injections();
    let adjoint_terms: usize = velocity
        .iter()
        .chain(&stress)
        .map(|op| op.terms.len())
        .sum();
    let pressure = crate::gradient::PressureResiduals::new(sim, &residuals);
    let pressure_terms: usize = match pressure.parts() {
        (terms, Some(_), _) if sim.solver.relaxation().is_none() => {
            terms.iter().map(Vec::len).sum()
        }
        _ => 0,
    };
    let strains: usize = adjoint.strains().iter().map(|op| op.nodes.len()).sum();
    let weights = 16 * (forward.receivers.end + adjoint_terms + pressure_terms) + 20 * strains;
    (weights, forward.chunk * 4 * forward.receivers.len())
}

/// A device that adds the bytes allocated on it to `bytes`, for the tests that hold the
/// memory plan to what a run puts on the device (nothing is freed but with the device); with
/// a `capacity`, it has that many bytes and tells what is left of them as free.
#[cfg(test)]
pub(crate) struct Counting<D> {
    pub(crate) device: D,
    pub(crate) bytes: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    pub(crate) capacity: Option<usize>,
}

#[cfg(test)]
impl<D: Device> Device for Counting<D> {
    fn name(&self) -> String {
        self.device.name()
    }

    fn doubles(&self) -> bool {
        self.device.doubles()
    }

    fn prepare(&mut self, half_length: usize, mechanisms: usize) -> Result<()> {
        self.device.prepare(half_length, mechanisms)
    }

    fn free_bytes(&mut self) -> Result<Option<usize>> {
        match self.capacity {
            Some(c) => Ok(Some(c.saturating_sub(
                self.bytes.load(std::sync::atomic::Ordering::Relaxed),
            ))),
            None => self.device.free_bytes(),
        }
    }

    fn alloc(&mut self, bytes: usize) -> Result<u64> {
        (self.bytes).fetch_add(bytes, std::sync::atomic::Ordering::Relaxed);
        self.device.alloc(bytes)
    }

    fn upload(&mut self, to: u64, data: &[u8]) -> Result<()> {
        self.device.upload(to, data)
    }

    fn download(&mut self, from: u64, out: &mut [u8]) -> Result<()> {
        self.device.download(from, out)
    }

    fn launch(
        &mut self,
        kernel: Kernel,
        grid: [u32; 3],
        block: [u32; 3],
        args: &Args,
    ) -> Result<()> {
        self.device.launch(kernel, grid, block, args)
    }

    fn wait(&mut self) -> Result<()> {
        self.device.wait()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    /// A solid under water with a free surface, uneven spacing, a force and a moment tensor
    /// between nodes, and receivers of every component on and off the nodes: every kernel and
    /// every branch of them has work.
    const SURFACE: &str = r#"
        [grid]
        points = [26, 22, 24]
        spacing = [10.0, 12.0, 8.0]
        [time]
        duration = 0.12
        [boundary]
        pml_width = 6
        [[model.layer]]
        top = 0.0
        vp = 1500.0
        vs = 0.0
        rho = 1000.0
        [[model.layer]]
        top = 40.0
        vp = 2400.0
        vs = 1200.0
        rho = 2100.0
        [[source]]
        position = [120.0, 130.0, 64.0]
        double_couple = { strike = 30.0, dip = 70.0, rake = 20.0, m0 = 1e12 }
        wavelet = { kind = "ricker", frequency = 12.0 }
        [[source]]
        position = [83.0, 121.0, 100.0]
        force = [1e9, -2e9, 3e9]
        wavelet = { kind = "ricker", frequency = 10.0 }
        [receivers]
        components = ["vx", "vy", "vz", "p"]
        [[receivers.point]]
        position = [100.0, 120.0, 0.0]
        [[receivers.point]]
        position = [147.0, 101.0, 21.0]
        [[receivers.line]]
        from = [80.0, 96.0, 48.0]
        to = [170.0, 168.0, 120.0]
        count = 7
    "#;

    /// Absorbing layers on every side, fourth-order Taylor stencils, the time error kept.
    const FULL_SPACE: &str = r#"
        [grid]
        points = [24, 26, 22]
        spacing = 10.0
        [time]
        duration = 0.1
        [boundary]
        pml_width = 5
        free_surface = false
        [scheme]
        order = 4
        coefficients = "taylor"
        remove_time_dispersion = false
        [[model.layer]]
        top = 0.0
        vp = 3000.0
        vs = 1700.0
        rho = 2500.0
        [[source]]
        position = [110.0, 120.0, 100.0]
        explosion = 1e12
        wavelet = { kind = "ricker", frequency = 15.0 }
        [receivers]
        components = ["vz", "p"]
        [[receivers.line]]
        from = [60.0, 60.0, 60.0]
        to = [170.0, 180.0, 150.0]
        count = 5
    "#;

    /// A 2D grid, sixteenth order.
    const PLANE: &str = r#"
        [grid]
        points = [60, 1, 50]
        spacing = 10.0
        [time]
        duration = 0.15
        [boundary]
        pml_width = 10
        [scheme]
        order = 16
        [[model.layer]]
        top = 0.0
        vp = 2000.0
        vs = 900.0
        rho = 2000.0
        [[model.layer]]
        top = 200.0
        vp = 3200.0
        vs = 1800.0
        rho = 2400.0
        [[source]]
        position = [300.0, 0.0, 0.0]
        force = [0.0, 0.0, 1e9]
        wavelet = { kind = "ricker", frequency = 8.0 }
        [receivers]
        components = ["vx", "vz", "p"]
        [[receivers.line]]
        from = [150.0, 0.0, 0.0]
        to = [450.0, 0.0, 0.0]
        count = 11
    "#;

    fn simulation(text: &str) -> Simulation {
        Simulation::new(&Config::from_toml(text).unwrap(), Path::new(".")).unwrap()
    }

    /// `text` with quality factors where its layers say `rho`: a model that attenuates, with
    /// three mechanisms. The layers of water lose in their bulk modulus alone, and a layer
    /// with `qs` alone in its shear modulus.
    fn attenuating(text: &str) -> String {
        let mut out = String::new();
        for line in text.lines() {
            out.push_str(line);
            out.push('\n');
            let quality = match line.trim() {
                "rho = 1000.0" => "qp = 200.0",
                "rho = 2100.0" => "qp = 80.0\nqs = 40.0",
                "rho = 2500.0" => "qp = 60.0\nqs = 30.0",
                "rho = 2000.0" => "qp = 50.0\nqs = 25.0",
                "rho = 2400.0" => "qs = 40.0",
                _ => continue,
            };
            out.push_str(quality);
            out.push('\n');
        }
        assert_ne!(
            out.len(),
            text.len() + 1,
            "no layer to give a quality factor"
        );
        out
    }

    /// The three cases with quality factors, and a full space holding a sphere of its own.
    /// Layers alone leave 1/Q the same at the four nodes around a shear position in a
    /// horizontal plane, so only at the sphere's edge does 1/Q there change with the moduli;
    /// the edge runs between the nodes in the middle of the grid, which the Hessian between
    /// nodes is tested on.
    fn attenuating_cases() -> Vec<(String, String)> {
        const SPHERE: &str = r#"
            [[model.sphere]]
            center = [150.0, 150.0, 110.0]
            radius = 30.0
            vp = 2600.0
            vs = 1400.0
            rho = 2300.0
            qp = 40.0
            qs = 20.0
        "#;
        let mut cases: Vec<_> = CASES
            .iter()
            .map(|&(name, text)| (format!("{name}, attenuating"), attenuating(text)))
            .collect();
        cases.push((
            "a sphere of its own Q in a full space".to_string(),
            format!("{}{SPHERE}", attenuating(FULL_SPACE)),
        ));
        cases
    }

    /// Every case, without attenuation and with.
    fn every_case() -> Vec<(String, String)> {
        let elastic = CASES
            .iter()
            .map(|&(name, text)| (name.to_string(), text.to_string()));
        elastic.chain(attenuating_cases()).collect()
    }

    /// Every bit of what a run leaves: the fields, the layers' memory, the mechanisms' and
    /// the traces.
    fn bits(sim: &Simulation) -> Vec<(String, Vec<u32>)> {
        let [psi_v, psi_s] = sim.solver.layers();
        let fields = Field::ALL
            .iter()
            .zip(sim.solver.fields.arrays())
            .map(|(f, v)| (format!("{f:?}"), v));
        let relaxing = (sim.solver.relaxing().iter().enumerate())
            .map(|(m, v)| (format!("mechanisms' memory {m}"), v));
        let memory = psi_v
            .iter()
            .chain(psi_s)
            .enumerate()
            .map(|(m, v)| (format!("layer memory {m}"), v))
            .chain(relaxing);
        let traces = sim
            .receivers
            .components
            .iter()
            .zip(&sim.receivers.traces)
            .map(|(c, v)| (format!("traces of {}", c.name()), v));
        fields
            .chain(memory)
            .chain(traces)
            .map(|(name, v)| (name, v.iter().map(|x| x.to_bits()).collect()))
            .collect()
    }

    /// Runs `text` on the CPU and on `device`, and wants the same bits from both.
    fn runs_alike<D: Device>(name: &str, text: &str, device: D) {
        let mut cpu = simulation(text);
        cpu.run(None, false).unwrap();
        let mut gpu = simulation(text);
        let on = device.name();
        run(&mut gpu, device, None, false).unwrap();
        assert_eq!(gpu.solver.step, cpu.solver.step);
        let peak = cpu.solver.peak_velocity();
        assert!(peak > 0.0 && peak.is_finite(), "{name}: nothing to compare");
        for ((what, a), (_, b)) in bits(&cpu).into_iter().zip(bits(&gpu)) {
            let differ = a.iter().zip(&b).filter(|(x, y)| x != y).count();
            assert!(
                a.len() == b.len() && differ == 0,
                "{name}, {what}: {differ} of {} values differ on {on}",
                a.len()
            );
        }
    }

    const CASES: [(&str, &str); 3] = [
        ("water over rock under a free surface", SURFACE),
        ("a full space", FULL_SPACE),
        ("a 2D grid", PLANE),
    ];

    /// The kernels' source, compiled for this CPU and run a thread at a time, leaves the
    /// fields, the layers' memory and the traces the solver leaves, bit for bit.
    #[test]
    fn the_kernels_step_as_the_solver_bit_for_bit() {
        for (name, text) in CASES {
            runs_alike(name, text, Host::build().unwrap());
        }
    }

    /// And where the model attenuates: the mechanisms' memory too, under a free surface,
    /// where it enters the condition on σzz, in the layers and in 2D, with water that loses
    /// in its bulk modulus alone and rock that loses in its shear modulus alone.
    #[test]
    fn the_kernels_step_a_medium_that_attenuates_as_the_solver_bit_for_bit() {
        for (name, text) in CASES {
            let text = attenuating(text);
            let sim = simulation(&text);
            let count = sim.solver.relaxation().unwrap().mechanisms.count();
            let len = sim.solver.grid().interior_len();
            assert!((sim.solver.relaxing().iter()).all(|q| q.len() == count * len));
            runs_alike(name, &text, Host::build().unwrap());
            // Something to compare: every mechanism's memory moved, of every strain rate
            // the grid has (in 2D the xy and yz shears stay at rest).
            let mut cpu = simulation(&text);
            cpu.run(None, false).unwrap();
            let moved = (cpu.solver.relaxing().iter())
                .filter(|q| q.chunks(len).all(|m| m.iter().any(|&x| x != 0.0)))
                .count();
            let all = if cpu.solver.grid().is_2d() { 4 } else { 6 };
            assert_eq!(moved, all, "{name}");
        }
    }

    /// The environment variable that makes the GPU's tests fail, instead of pass idly, where
    /// there is no GPU: set it where there should be one.
    const REQUIRE: &str = "VIBE_RATIONS_CUDA_REQUIRED";

    /// How far from the solver's a fused run's values may be, as a fraction of their array's
    /// largest.
    const FUSED_APART: f32 = 1e-4;

    /// A GPU to test on, or None where there is none (unless [`REQUIRE`] is set).
    fn gpu() -> Option<Cuda> {
        match Cuda::open() {
            Ok(device) => Some(device),
            Err(e) if std::env::var_os(REQUIRE).is_some() => panic!("no GPU: {e:#}"),
            Err(e) => {
                eprintln!("no GPU to test on, skipped: {e:#}");
                None
            }
        }
    }

    /// A GPU, where there is one, leaves the same bits as the CPU too, with and without
    /// attenuation.
    #[test]
    fn a_gpu_steps_as_the_solver_bit_for_bit() {
        for (name, text) in CASES {
            for text in [text.to_string(), attenuating(text)] {
                let Some(device) = gpu() else { return };
                eprintln!("{name} on {}", device.name());
                runs_alike(name, &text, device);
            }
        }
    }

    /// Runs `text` on the CPU and on `device`, whose arithmetic is not the CPU's (products
    /// fused into sums, or what its name says its driver does), and wants every array
    /// within [`FUSED_APART`] of its largest value of the solver's. Each case's largest
    /// difference is printed.
    fn runs_close<D: Device>(name: &str, text: &str, device: D) {
        assert!(device.name().contains("bit for bit"), "{}", device.name());
        let mut cpu = simulation(text);
        cpu.run(None, false).unwrap();
        let mut gpu = simulation(text);
        run(&mut gpu, device, None, false).unwrap();
        assert_eq!(gpu.solver.step, cpu.solver.step);
        let (mut worst, mut changed) = (0.0f32, 0);
        for ((what, a), (_, b)) in bits(&cpu).into_iter().zip(bits(&gpu)) {
            assert_eq!(a.len(), b.len(), "{name}, {what}");
            let pairs = || {
                a.iter()
                    .zip(&b)
                    .map(|(&x, &y)| (f32::from_bits(x), f32::from_bits(y)))
            };
            let peak = pairs().fold(0.0f32, |m, (x, _)| m.max(x.abs()));
            let apart = pairs().fold(0.0f32, |m, (x, y)| m.max((x - y).abs()));
            assert!(apart.is_finite(), "{name}, {what}: not finite");
            if peak > 0.0 {
                worst = worst.max(apart / peak);
                assert!(
                    apart <= FUSED_APART * peak,
                    "{name}, {what}: {:.3e} of its largest value apart",
                    apart / peak
                );
            }
            changed += a.iter().zip(&b).filter(|(x, y)| x != y).count();
        }
        eprintln!(
            "{name}: fused, {changed} values differ, by up to {worst:.3e} of an array's peak"
        );
    }

    /// With fused multiply-adds (`run --gpu --fma`) a GPU's results are the solver's no longer,
    /// but stay close: products feeding sums are rounded once instead of twice, an error of
    /// half a unit in the last place a time, here and there.
    #[test]
    fn a_gpu_with_fused_multiply_adds_stays_close_to_the_solver() {
        for (name, text) in CASES {
            for text in [text.to_string(), attenuating(text)] {
                let Some(device) = gpu() else { return };
                let device = device.fuse(true);
                assert!(device.fused());
                runs_close(name, &text, device);
            }
        }
    }

    /// An OpenCL device to test on, a CPU's if there is no GPU's, or None where there is none
    /// (unless [`REQUIRE_OPENCL`] is set).
    fn opencl() -> Option<OpenCl> {
        match OpenCl::open_any() {
            Ok(device) => Some(device),
            Err(e) if std::env::var_os(REQUIRE_OPENCL).is_some() => panic!("no OpenCL: {e:#}"),
            Err(e) => {
                eprintln!("no OpenCL device to test on, skipped: {e:#}");
                None
            }
        }
    }

    /// The kernels compiled as OpenCL C by a driver, where there is one, leave the same bits
    /// as the CPU: the arrays reach them as parameters and the structure holds the numbers
    /// alone, and nothing else differs.
    #[test]
    fn an_opencl_device_steps_as_the_solver_bit_for_bit() {
        for (name, text) in CASES {
            for text in [text.to_string(), attenuating(text)] {
                let Some(device) = opencl() else { return };
                eprintln!("{name} on {}", device.name());
                if device.exact() {
                    runs_alike(name, &text, device);
                } else {
                    // A device whose arithmetic is not the CPU's (the M1 Max's GPU) stays
                    // close.
                    runs_close(name, &text, device);
                }
            }
        }
    }

    /// And with fused multiply-adds they stay close to it.
    #[test]
    fn an_opencl_device_with_fused_multiply_adds_stays_close_to_the_solver() {
        for (name, text) in CASES {
            for text in [text.to_string(), attenuating(text)] {
                let Some(device) = opencl() else { return };
                let device = device.fuse(true);
                assert!(device.fused());
                runs_close(name, &text, device);
            }
        }
    }

    /// Terms grouped by target, as `inject` takes them a thread a target: each target's
    /// terms one run of them, in the order they came, and those outside the range as they
    /// were.
    #[test]
    fn terms_go_together_by_target_in_their_order() {
        let mut terms = Terms::default();
        // (field, index) targets, shared by terms far apart; the weight numbers the term.
        let targets = [
            (8, 9),
            (3, 7),
            (1, 2),
            (3, 7),
            (0, 5),
            (1, 2),
            (3, 7),
            (0, 4),
            (1, 2),
        ];
        for (t, &(f, i)) in targets.iter().enumerate() {
            terms.push(f, i, t as f32, 100 + t as i32);
        }
        terms.by_target(1..8);
        assert_eq!((terms.field[0], terms.weight[0]), (8, 0.0));
        assert_eq!((terms.field[8], terms.weight[8]), (1, 8.0));
        let inside: Vec<(i32, i32, f32, i32)> = (1..8)
            .map(|t| {
                (
                    terms.field[t],
                    terms.index[t],
                    terms.weight[t],
                    terms.source[t],
                )
            })
            .collect();
        assert_eq!(
            inside,
            [
                (0, 4, 7.0, 107),
                (0, 5, 4.0, 104),
                (1, 2, 2.0, 102),
                (1, 2, 5.0, 105),
                (3, 7, 1.0, 101),
                (3, 7, 3.0, 103),
                (3, 7, 6.0, 106),
            ]
        );
    }

    /// Stepped by hand: receivers fetched in chunks smaller than the run, the fields taken
    /// back and handed over again midway, and the largest velocity, all as the solver's.
    #[test]
    fn fetches_in_chunks_and_resumes_from_a_download() {
        for text in [SURFACE.to_string(), attenuating(SURFACE)] {
            let mut cpu = simulation(&text);
            let mut sim = simulation(&text);
            let mut gpu = GpuSolver::new(Host::build().unwrap(), &sim.solver).unwrap();
            gpu.attach(&sim.sources, sim.steps, &sim.receivers).unwrap();
            assert!(gpu.chunk > 3 && sim.steps > 20);
            gpu.chunk = 3;
            for n in 0..sim.steps {
                cpu.advance();
                gpu.step().unwrap();
                if n.is_multiple_of(sim.record_every) {
                    gpu.record(&mut sim.receivers).unwrap();
                }
                if n == 17 {
                    assert_eq!(gpu.peak_velocity().unwrap(), cpu.solver.peak_velocity());
                    gpu.download(&mut sim.solver).unwrap();
                    assert_eq!(sim.solver.step, 18);
                    // Taken up from a state, as a replay takes up a checkpoint: the
                    // mechanisms' memory comes with it.
                    let state = sim.solver.state();
                    sim.solver.restore(&sim.solver.at_rest().state());
                    gpu.upload(&sim.solver).unwrap();
                    gpu.upload_state(&state).unwrap();
                    let mut back = sim.solver.blank_state();
                    gpu.download_state(&mut back).unwrap();
                    assert_eq!(back.step(), 18);
                    assert!(back.relaxing() == state.relaxing());
                    assert!(back.layers() == state.layers());
                }
            }
            gpu.fetch(&mut sim.receivers).unwrap();
            gpu.download(&mut sim.solver).unwrap();
            assert_eq!(sim.receivers.recorded(), cpu.receivers.recorded());
            assert_eq!(bits(&sim), bits(&cpu));
            assert!(gpu.memory_bytes() > 17 * 4 * sim.solver.grid().padded_len());
        }
    }

    /// A gradient rebuilt backwards on a device refuses a model that attenuates before
    /// anything steps, as on the CPU: a step there can't be taken back. All else is taken,
    /// replaying checkpoints: a gradient, the Born run, the Hessian's products and its
    /// entries between nodes
    /// ([`a_gradient_on_the_kernels_is_the_solvers_bit_for_bit_in_media_that_attenuate`],
    /// [`the_hessian_on_the_kernels_is_the_solvers_bit_for_bit_in_media_that_attenuate`],
    /// [`the_hessian_between_nodes_on_the_kernels_is_the_solvers_bit_for_bit_in_media_that_attenuate`]).
    #[test]
    fn a_gradient_in_a_medium_that_attenuates_is_not_rebuilt_on_the_kernels() {
        let mut sim = simulation(&attenuating(FULL_SPACE));
        let rebuilt = crate::gradient::Strategy::Reconstruct { segment: None };
        let refused = gradient_with(&mut sim, no_data, rebuilt, Host::build().unwrap());
        let said = format!("{:#}", refused.err().unwrap());
        assert!(
            said.contains("attenuates") && said.contains("can't be taken back"),
            "{said}"
        );
        assert_eq!(sim.solver.step, 0);
    }

    /// A plan counts what a run holds on the device ([`crate::memory::Memories::gpu_device`]):
    /// all of it but the operators' weights, and the receivers' readings at their most.
    #[test]
    fn a_plan_counts_what_the_device_holds() {
        for (name, text) in CASES {
            // With attenuation the device also holds 1/Q where each modulus acts, five
            // padded arrays, and the mechanisms' memory.
            let mut elastic = 0;
            for text in [text.to_string(), attenuating(text)] {
                let cfg = Config::from_toml(&text).unwrap();
                let planned =
                    crate::memory::preview(&cfg, crate::model::Files::Dir(Path::new(".")))
                        .unwrap()
                        .memory
                        .gpu_device;
                let sim = simulation(&text);
                let mut gpu = GpuSolver::new(Host::build().unwrap(), &sim.solver).unwrap();
                gpu.attach(&sim.sources, sim.steps, &sim.receivers).unwrap();
                let weights = 16 * gpu.receivers.end;
                let readings = gpu.chunk * 4 * gpu.receivers.len();
                assert!(readings > 0 && readings < GATHERED_BYTES, "{name}");
                assert_eq!(
                    gpu.memory_bytes() - weights - readings + GATHERED_BYTES,
                    planned as usize,
                    "{name}"
                );
                let g = sim.solver.grid();
                if sim.solver.relaxation().is_none() {
                    elastic = gpu.memory_bytes();
                } else {
                    // And a little more: the time step is the unrelaxed speeds', shorter, so
                    // the sources have more values and the receivers more readings.
                    let more = 4 * (5 * g.padded_len() + 6 * 3 * g.interior_len());
                    assert!(gpu.memory_bytes() >= elastic + more, "{name}");
                    assert!(gpu.memory_bytes() < elastic + more + more / 20, "{name}");
                }
            }
        }
    }

    /// A plan counts what a gradient run holds on the device, replaying checkpoints or
    /// rebuilding from the band ([`crate::memory::Gradients::gpu_device`],
    /// [`crate::memory::Gradients::gpu_reconstruct_device`]): all of it but the operators' weights (the
    /// sources' and receivers' in the forward run, the residuals' in the adjoint run and the
    /// pressure residuals' into the adjoint strain), with the receivers' readings at their
    /// most. On the kernels' CPU stand-in, every byte allocated counted; a GPU's driver adds
    /// its own (the context, some 100 MiB), which no plan knows.
    #[test]
    fn a_plan_counts_what_a_gradient_holds_on_the_device() {
        use crate::gradient::Strategy;
        use std::sync::{Arc, atomic::AtomicUsize};
        for (name, text) in CASES {
            // Where the model attenuates a gradient replays checkpoints and no other way:
            // the adjoint run holds the mechanisms' memory too and keeps its relaxed strain,
            // there are the sums for 1/Q, and under a free surface a plane a slot.
            for (text, relaxes) in [(text.to_string(), false), (attenuating(text), true)] {
                let cfg = Config::from_toml(&text).unwrap();
                let planned =
                    crate::memory::preview(&cfg, crate::model::Files::Dir(Path::new(".")))
                        .unwrap()
                        .memory
                        .gradient;
                let (weights, readings) = unplanned_gradient_bytes(&simulation(&text));
                let rebuilt = (
                    Strategy::Reconstruct { segment: None },
                    planned.gpu_reconstruct_device,
                );
                let ways = [(Strategy::default(), planned.gpu_device), rebuilt];
                for (strategy, planned) in &ways[..if relaxes { 1 } else { 2 }] {
                    let bytes = Arc::new(AtomicUsize::new(0));
                    let device = Counting {
                        device: Host::build().unwrap(),
                        bytes: bytes.clone(),
                        capacity: None,
                    };
                    let mut sim = simulation(&text);
                    gradient_with(&mut sim, no_data, *strategy, device).unwrap();
                    let held = bytes.load(std::sync::atomic::Ordering::Relaxed);
                    assert_eq!(
                        held - weights - readings + GATHERED_BYTES,
                        *planned as usize,
                        "{name}, {strategy:?}, attenuating: {relaxes}"
                    );
                }
            }
        }
    }

    /// A gradient that can't fit on the card is refused before its forward run steps, and a
    /// replay's refusal names the rebuild; one that just fits isn't refused.
    #[test]
    fn a_gradient_too_large_for_the_card_is_refused_before_it_steps() {
        use crate::gradient::{Strategy, checkpoint_interval};
        use std::sync::{Arc, atomic::AtomicUsize, atomic::Ordering};
        let (_, text) = CASES[0];
        let counting = |capacity| {
            let bytes = Arc::new(AtomicUsize::new(0));
            let device = Counting {
                device: Host::build().unwrap(),
                bytes: bytes.clone(),
                capacity,
            };
            (device, bytes)
        };
        for strategy in [Strategy::default(), Strategy::Reconstruct { segment: None }] {
            // Exactly what it holds: it runs.
            let (device, bytes) = counting(None);
            gradient_with(&mut simulation(text), no_data, strategy, device).unwrap();
            let held = bytes.load(Ordering::Relaxed);
            let (device, _) = counting(Some(held));
            gradient_with(&mut simulation(text), no_data, strategy, device).unwrap();
        }
        // A byte short of the adjoint's fields and the correlations beside the forward run,
        // which is what a replay holds when it would start stepping.
        let sim = simulation(text);
        let (device, bytes) = counting(None);
        let mut forward = GpuSolver::new(device, &sim.solver).unwrap();
        forward
            .attach(&sim.sources, sim.steps, &sim.receivers)
            .unwrap();
        let g = sim.solver.grid();
        let every = checkpoint_interval(sim.steps, None, 0);
        let (len, interior) = (g.padded_len(), g.interior_len());
        let need = 4 * (17 + 12 + 3 * (every + 1)) * len + 64 * len + 8 * interior;
        let short = bytes.load(Ordering::Relaxed) + need - 1;
        let (device, bytes) = counting(Some(short));
        let mut sim = simulation(text);
        let said = match gradient_with(&mut sim, no_data, Strategy::default(), device) {
            Ok(_) => panic!("a replay that can't fit ran"),
            Err(e) => format!("{e:#}"),
        };
        assert!(
            said.contains("beside the forward run") && said.contains("--reconstruct"),
            "{said}"
        );
        // Refused with the forward run set up and nothing more: no adjoint run, no step.
        assert_eq!(sim.solver.step, 0);
        assert!(bytes.load(Ordering::Relaxed) < short - need / 2);
    }

    /// The L2 misfit of the traces against no data: residuals the traces themselves, so
    /// that every receiver drives the adjoint run.
    fn no_data(r: &Receivers) -> Result<(f64, Vec<Vec<f32>>)> {
        let misfit = r.traces.iter().flatten().map(|&x| 0.5 * (x as f64).powi(2));
        Ok((misfit.sum(), r.traces.clone()))
    }

    /// A gradient of `text` on `device`, with another checkpoint interval than the CPU's,
    /// leaves the CPU's bits: the gradient, the illumination, the misfit, the traces and the
    /// forward run's last state.
    fn gradients_alike<D: Device>(name: &str, text: &str, device: D) {
        let mut cpu = simulation(text);
        let a = crate::gradient::gradient(&mut cpu, no_data, None).unwrap();
        let mut gpu = simulation(text);
        let on = device.name();
        let b = gradient(&mut gpu, no_data, Some(7), device).unwrap();
        assert_ne!(a.checkpoint_every, b.checkpoint_every);
        assert!(
            a.gradient.mu.iter().any(|&g| g != 0.0),
            "{name}: nothing to compare"
        );
        assert_eq!(a.misfit.to_bits(), b.misfit.to_bits(), "{name}: the misfit");
        let parts = [
            ("ρ", &a.gradient.rho, &b.gradient.rho),
            ("λ", &a.gradient.lambda, &b.gradient.lambda),
            ("μ", &a.gradient.mu, &b.gradient.mu),
            ("the illumination", &a.illumination, &b.illumination),
        ];
        for (what, x, y) in parts {
            let differ = x.iter().zip(y).filter(|(p, q)| p.to_bits() != q.to_bits());
            assert!(
                x.len() == y.len() && differ.count() == 0,
                "{name}, {what}: values differ on {on}"
            );
        }
        // Where the model attenuates, the gradient for 1/Qp and 1/Qs too: the same sums
        // taken to the nodes on the host.
        let relaxes = cpu.solver.relaxation().is_some();
        assert_eq!(a.gradient.loss.is_some(), relaxes, "{name}: for 1/Q");
        assert_eq!(
            b.gradient.loss.is_some(),
            relaxes,
            "{name}: for 1/Q on {on}"
        );
        if let (Some(x), Some(y)) = (&a.gradient.loss, &b.gradient.loss) {
            assert!(
                x.iter().flatten().any(|&g| g != 0.0),
                "{name}: nothing to compare for 1/Q"
            );
            for (what, x, y) in [("1/Qp", &x[0], &y[0]), ("1/Qs", &x[1], &y[1])] {
                let differ = x.iter().zip(y).filter(|(p, q)| p.to_bits() != q.to_bits());
                assert!(
                    x.len() == y.len() && differ.count() == 0,
                    "{name}, {what}: values differ on {on}"
                );
            }
        }
        let traces = |s: &Simulation| bits(s).into_iter().filter(|(w, _)| w.starts_with("traces"));
        assert!(traces(&cpu).eq(traces(&gpu)), "{name}: the traces");
    }

    /// Water over rock under a free surface with pressure receivers, a full space at order
    /// 4, and a 2D grid at order 16.
    #[test]
    fn a_gradient_on_the_kernels_is_the_solvers_bit_for_bit() {
        for (name, text) in CASES {
            gradients_alike(name, text, Host::build().unwrap());
        }
    }

    /// And where the model attenuates: the adjoint run keeps what its relaxations make of
    /// its strain, the pressure residuals enter it as strains, under the free surface the
    /// forward run notes the strain its condition fixed, and the sums for 1/Q come with the
    /// rest.
    #[test]
    fn a_gradient_on_the_kernels_is_the_solvers_bit_for_bit_in_media_that_attenuate() {
        for (name, text) in attenuating_cases() {
            gradients_alike(&name, &text, Host::build().unwrap());
        }
    }

    /// A GPU, where there is one, makes the CPU's gradients too, with attenuation and
    /// without.
    #[test]
    fn a_gpu_makes_the_solvers_gradient_bit_for_bit() {
        for (name, text) in every_case() {
            let Some(device) = gpu() else { return };
            eprintln!("{name} on {}", device.name());
            gradients_alike(&name, &text, device);
        }
    }

    /// And so does an OpenCL device that computes in double precision, as a gradient's sums
    /// need.
    #[test]
    fn an_opencl_device_makes_the_solvers_gradient_bit_for_bit() {
        for (name, text) in every_case() {
            let Some(device) = opencl() else { return };
            if !device.doubles() || !device.exact() {
                return eprintln!("{} can't make the solver's bits, skipped", device.name());
            }
            eprintln!("{name} on {}", device.name());
            gradients_alike(&name, &text, device);
        }
    }

    /// A gradient of `text` rebuilt from the band on `device`, in segments of `segment` steps
    /// (by default those that need least memory), leaves the CPU's rebuilt gradient's bits:
    /// the gradient, the illumination, the misfit, the traces, and the state rebuilt before
    /// the first step with the layers' memory the last replay left.
    fn rebuilt_gradients_alike<D: Device>(
        name: &str,
        text: &str,
        segment: Option<usize>,
        device: D,
    ) {
        let strategy = crate::gradient::Strategy::Reconstruct { segment };
        let mut cpu = simulation(text);
        let a = crate::gradient::gradient_with(&mut cpu, no_data, strategy).unwrap();
        let mut gpu = simulation(text);
        let on = device.name();
        let b = gradient_with(&mut gpu, no_data, strategy, device).unwrap();
        assert_eq!(a.strategy, b.strategy, "{name}: the segments");
        assert!(
            a.gradient.mu.iter().any(|&g| g != 0.0),
            "{name}: nothing to compare"
        );
        assert_eq!(a.misfit.to_bits(), b.misfit.to_bits(), "{name}: the misfit");
        let parts = [
            ("ρ", &a.gradient.rho, &b.gradient.rho),
            ("λ", &a.gradient.lambda, &b.gradient.lambda),
            ("μ", &a.gradient.mu, &b.gradient.mu),
            ("the illumination", &a.illumination, &b.illumination),
        ];
        for (what, x, y) in parts {
            let differ = x.iter().zip(y).filter(|(p, q)| p.to_bits() != q.to_bits());
            assert!(
                x.len() == y.len() && differ.count() == 0,
                "{name}, {what}: values differ on {on}"
            );
        }
        for ((what, x), (_, y)) in bits(&cpu).into_iter().zip(bits(&gpu)) {
            assert!(x == y, "{name}, {what}: differs on {on}");
        }
    }

    /// The same cases rebuilt from the band on the kernels: in one segment, saved on the way
    /// forward; in segments of 7 steps, each but the last replayed from a checkpoint; and in
    /// the segments that need least memory.
    #[test]
    fn a_rebuilt_gradient_on_the_kernels_is_the_solvers_bit_for_bit() {
        for (name, text) in CASES {
            for segment in [Some(usize::MAX), Some(7), None] {
                rebuilt_gradients_alike(name, text, segment, Host::build().unwrap());
            }
        }
    }

    /// A GPU, where there is one, rebuilds the CPU's gradients too.
    #[test]
    fn a_gpu_rebuilds_the_solvers_gradient_bit_for_bit() {
        for (name, text) in CASES {
            let Some(device) = gpu() else { return };
            eprintln!("{name} on {}", device.name());
            rebuilt_gradients_alike(name, text, Some(7), device);
        }
    }

    /// And an OpenCL device that computes in double precision.
    #[test]
    fn an_opencl_device_rebuilds_the_solvers_gradient_bit_for_bit() {
        for (name, text) in CASES {
            let Some(device) = opencl() else { return };
            if !device.doubles() || !device.exact() {
                return eprintln!("{} can't make the solver's bits, skipped", device.name());
            }
            eprintln!("{name} on {}", device.name());
            rebuilt_gradients_alike(name, text, Some(7), device);
        }
    }

    /// A change of every node's ρ, λ and μ by a few percent, smooth and different for each.
    fn some_change(sim: &Simulation) -> crate::born::Change {
        let m = sim.solver.model();
        let wave = |i: usize, k: f64| 0.02 * (k * i as f64).sin();
        let mut change = crate::born::Change {
            rho: vec![],
            lambda: vec![],
            mu: vec![],
            loss: None,
        };
        for i in 0..m.vp.len() {
            let (vp, vs, rho) = (m.vp[i] as f64, m.vs[i] as f64, m.rho[i] as f64);
            change.rho.push(rho * wave(i, 0.37));
            change.lambda.push(rho * vp * vp * wave(i, 0.11));
            change.mu.push(rho * vs * vs * wave(i, 0.23));
        }
        change
    }

    fn same_bits(
        name: &str,
        what: &str,
        a: &crate::gradient::Gradient,
        b: &crate::gradient::Gradient,
    ) {
        for (part, x, y) in [
            ("ρ", &a.rho, &b.rho),
            ("λ", &a.lambda, &b.lambda),
            ("μ", &a.mu, &b.mu),
        ] {
            let differ = x.iter().zip(y).filter(|(p, q)| p.to_bits() != q.to_bits());
            assert!(
                x.len() == y.len() && differ.count() == 0,
                "{name}, {what} in {part}: values differ"
            );
        }
    }

    /// A Born run and a Hessian product of `text` on devices from `device`, the product with
    /// another checkpoint interval than the CPU's, leave the CPU's bits: the Born traces, the
    /// product, both its terms, the gradient, the misfit and the traces.
    fn hessians_alike<D: Device>(name: &str, text: &str, device: impl Fn() -> D) {
        let cpu = simulation(text);
        let change = some_change(&cpu);
        if let Some(loss) = &cpu.solver.model().loss {
            // And a change of the quality factors with it, of every node's 1/Qp and 1/Qs.
            let wave = |i: usize, k: f64| 0.05 * (k * i as f64).cos();
            let of = |l: &[f32], k: f64| -> Vec<f64> {
                (l.iter().enumerate())
                    .map(|(i, &s)| s as f64 * wave(i, k))
                    .collect()
            };
            let losses = [of(&loss.p, 0.29), of(&loss.s, 0.13)];
            changes_alike(
                &format!("{name}, Q changed"),
                text,
                &device,
                change.clone().with_losses(losses),
            );
        }
        changes_alike(name, text, &device, change);
    }

    /// [`hessians_alike`] for the change `change`.
    fn changes_alike<D: Device>(
        name: &str,
        text: &str,
        device: &impl Fn() -> D,
        change: crate::born::Change,
    ) {
        let curvature = |d: &[Vec<f32>]| Ok(d.to_vec());
        let mut cpu = simulation(text);
        let a = crate::born::born(&mut cpu, &change).unwrap();
        let mut gpu = simulation(text);
        let b = born(&mut gpu, &change, device()).unwrap();
        assert!(
            a.traces.iter().flatten().any(|&t| t != 0.0),
            "{name}: no Born traces"
        );
        assert!(a.traces == b.traces, "{name}: the Born traces");
        let traces = |s: &Simulation| bits(s).into_iter().filter(|(w, _)| w.starts_with("traces"));
        assert!(traces(&cpu).eq(traces(&gpu)), "{name}: the traces");

        let mut cpu = simulation(text);
        let a =
            crate::hessian::hessian_product(&mut cpu, &change, no_data, curvature, None).unwrap();
        let mut gpu = simulation(text);
        let b = hessian_product(&mut gpu, &change, no_data, curvature, Some(7), device()).unwrap();
        assert!(
            a.product.mu.iter().any(|&g| g != 0.0) && a.terms[0].mu.iter().any(|&g| g != 0.0),
            "{name}: nothing to compare"
        );
        assert_eq!(a.misfit.to_bits(), b.misfit.to_bits(), "{name}: the misfit");
        same_bits(name, "the product", &a.product, &b.product);
        same_bits(name, "the Born run's term", &a.terms[0], &b.terms[0]);
        same_bits(name, "the changed adjoint's term", &a.terms[1], &b.terms[1]);
        same_bits(name, "the gradient", &a.gradient, &b.gradient);
        assert!(traces(&cpu).eq(traces(&gpu)), "{name}: the traces");
        // Where the model attenuates, the rows for 1/Qp and 1/Qs too.
        let rows = |p: &crate::hessian::Product| p.losses().cloned();
        let (x, y) = (rows(&a), rows(&b));
        assert_eq!(
            x.is_some(),
            cpu.solver.relaxation().is_some(),
            "{name}: for 1/Q"
        );
        if let (Some(x), Some(y)) = (x, y) {
            assert!(
                x.iter().flatten().any(|&g| g != 0.0),
                "{name}: nothing for 1/Q"
            );
            let bits =
                |v: &[Vec<f64>; 2]| v.iter().flatten().map(|g| g.to_bits()).collect::<Vec<_>>();
            assert!(bits(&x) == bits(&y), "{name}: the product's rows for 1/Q");
        }
    }

    /// The Hessian between a few nodes in the middle of `text`'s grid and one on its top, on
    /// devices from `device`, with another checkpoint interval, leaves the CPU's bits: every
    /// matrix, the Born traces, the gradient and the misfit.
    fn blocks_alike<D: Device>(name: &str, text: &str, device: impl Fn() -> D) {
        let curvature = |d: &[Vec<f32>]| Ok(d.to_vec());
        let mut cpu = simulation(text);
        let g = cpu.solver.grid();
        let [nx, ny, nz] = g.n;
        let node = |i: usize, j: usize, k: usize| g.interior_idx(i, j, k);
        let (i, j, k) = (nx / 2, ny / 2, nz / 2);
        let nodes = [
            node(i, j, k),
            node(i + 1, j, k),
            node(i, j, k + 1),
            node(i, j, 0),
        ];
        let a =
            crate::hessian::hessian_block(&mut cpu, &nodes, no_data, curvature, None, 1).unwrap();
        let mut gpu = simulation(text);
        let b = hessian_block(&mut gpu, &nodes, no_data, curvature, Some(7), device()).unwrap();
        assert!(
            a.scattered.iter().any(|&x| x != 0.0) && a.gauss_newton.iter().any(|&x| x != 0.0),
            "{name}: nothing to compare"
        );
        // Where the model attenuates, the entries where 1/Qp or 1/Qs takes part too.
        let side = a.side();
        assert_eq!(
            a.parameters(),
            [3, 5][cpu.solver.relaxation().is_some() as usize]
        );
        let for_q =
            |m: &[f64]| (0..side * side).any(|i| i % side >= 3 * nodes.len() && m[i] != 0.0);
        assert!(
            a.parameters() == 3
                || [&a.scattered, &a.factors, &a.gauss_newton].map(|m| for_q(m)) == [true; 3],
            "{name}: nothing for 1/Q"
        );
        assert_eq!(a.misfit.to_bits(), b.misfit.to_bits(), "{name}: the misfit");
        let bits = |v: &[f64]| v.iter().map(|x| x.to_bits()).collect::<Vec<_>>();
        assert!(
            bits(&a.gauss_newton) == bits(&b.gauss_newton),
            "{name}: JᵀWJ"
        );
        assert!(bits(&a.scattered) == bits(&b.scattered), "{name}: B");
        assert!(bits(&a.factors) == bits(&b.factors), "{name}: δT S");
        assert!(a.jacobian == b.jacobian, "{name}: the Born traces");
        same_bits(name, "the gradient", &a.gradient, &b.gradient);
    }

    /// The three cases; the 2D grid's top is solid, where the free surface's branch of the
    /// scattering acts (under water the surface's λ and μ change nothing).
    #[test]
    fn the_hessian_between_nodes_on_the_kernels_is_the_solvers_bit_for_bit() {
        for (name, text) in CASES {
            blocks_alike(name, text, || Host::build().unwrap());
        }
    }

    /// And where the model attenuates: the gradient run keeps at the positions what each
    /// forward step's relaxations made of its strain rates and what the adjoint run's had
    /// made of its strain, each with its derivative with respect to 1/Q, the Born runs
    /// scatter and correlate those, and what the gradient's sums gain as 1/Q changes comes
    /// from the rows kept. The 2D grid's solid top holds the surface there, and the
    /// sphere's edge runs between the nodes in the middle of its grid.
    #[test]
    fn the_hessian_between_nodes_on_the_kernels_is_the_solvers_bit_for_bit_in_media_that_attenuate()
    {
        for (name, text) in attenuating_cases() {
            blocks_alike(&name, &text, || Host::build().unwrap());
        }
    }

    /// A GPU, where there is one, makes the CPU's Hessian between nodes too, with
    /// attenuation and without.
    #[test]
    fn a_gpu_makes_the_solvers_hessian_between_nodes_bit_for_bit() {
        for (name, text) in every_case() {
            let Some(device) = gpu() else { return };
            eprintln!("{name} on {}", device.name());
            drop(device);
            blocks_alike(&name, &text, || gpu().unwrap());
        }
    }

    /// And so does an OpenCL device with double precision.
    #[test]
    fn an_opencl_device_makes_the_solvers_hessian_between_nodes_bit_for_bit() {
        for (name, text) in every_case() {
            let Some(device) = opencl() else { return };
            if !device.doubles() || !device.exact() {
                return eprintln!("{} can't make the solver's bits, skipped", device.name());
            }
            eprintln!("{name} on {}", device.name());
            drop(device);
            blocks_alike(&name, &text, || opencl().unwrap());
        }
    }

    /// Water over rock under a free surface with pressure receivers, a full space at order
    /// 4, and a 2D grid at order 16.
    #[test]
    fn the_hessian_on_the_kernels_is_the_solvers_bit_for_bit() {
        for (name, text) in CASES {
            hessians_alike(name, text, || Host::build().unwrap());
        }
    }

    /// And where the model attenuates: the Born run scatters what the forward step's
    /// relaxations kept, each adjoint run keeps its own, the changed one with the share of
    /// 1/Q's change, and under the free surface both replayed runs note the strain its
    /// condition fixed.
    #[test]
    fn the_hessian_on_the_kernels_is_the_solvers_bit_for_bit_in_media_that_attenuate() {
        for (name, text) in attenuating_cases() {
            hessians_alike(&name, &text, || Host::build().unwrap());
        }
    }

    /// A GPU, where there is one, makes the CPU's Hessian products too, with attenuation
    /// and without.
    #[test]
    fn a_gpu_makes_the_solvers_hessian_bit_for_bit() {
        for (name, text) in every_case() {
            let Some(device) = gpu() else { return };
            eprintln!("{name} on {}", device.name());
            drop(device);
            hessians_alike(&name, &text, || gpu().unwrap());
        }
    }

    /// And so does an OpenCL device with double precision.
    #[test]
    fn an_opencl_device_makes_the_solvers_hessian_bit_for_bit() {
        for (name, text) in every_case() {
            let Some(device) = opencl() else { return };
            if !device.doubles() || !device.exact() {
                return eprintln!("{} can't make the solver's bits, skipped", device.name());
            }
            eprintln!("{name} on {}", device.name());
            drop(device);
            hessians_alike(&name, &text, || opencl().unwrap());
        }
    }

    /// A device without double precision still steps as the solver, with the source compiled
    /// without what needs it, and refuses a gradient before running anything.
    #[test]
    fn an_opencl_device_without_double_precision_steps_and_refuses_gradients() {
        let (name, text) = CASES[0];
        let Some(device) = opencl() else { return };
        let device = device.without_doubles();
        assert!(!device.doubles());
        runs_alike(name, text, device);
        let device = opencl().unwrap().without_doubles();
        let mut sim = simulation(text);
        let Err(refused) = gradient(&mut sim, no_data, None, device) else {
            panic!("a gradient without double precision");
        };
        assert!(
            format!("{refused:#}").contains("no double precision"),
            "{refused:#}"
        );
        assert_eq!(sim.solver.step, 0);
    }

    /// NVRTC, where there is one, compiles the kernels without fusing any product into a sum.
    #[test]
    fn nvrtc_compiles_the_kernels_without_fused_multiply_adds() {
        let options = |fused: bool| {
            [
                "--gpu-architecture=compute_61".to_string(),
                format!("--fmad={fused}"),
                "-DSTENCIL_L=4".to_string(),
                "-DMECHANISMS=3".to_string(),
            ]
        };
        let (ptx, version) = match compile(KERNELS, &options(false)) {
            Ok(done) => done,
            Err(e) if std::env::var_os(REQUIRE).is_some() => panic!("no NVRTC: {e:#}"),
            Err(e) => return eprintln!("no NVRTC to test with, skipped: {e:#}"),
        };
        let ptx = String::from_utf8_lossy(&ptx).into_owned();
        eprintln!("NVRTC {version}: {} bytes of PTX", ptx.len());
        for kernel in Kernel::ALL {
            assert!(
                ptx.contains(&format!(".entry {}(", kernel.name())),
                "{kernel:?}"
            );
        }
        // The numbers arrive whole, by value: the structure from its member `volume` on.
        let numbers = Args::default().numbers().len();
        assert_eq!(numbers, 8 + 80 * 4);
        assert!(
            ptx.contains(&format!("velocity_param_0[{numbers}]")),
            "no velocity_param_0[{numbers}] in the PTX"
        );
        assert!(!ptx.contains("fma."));
        let (fused, _) = compile(KERNELS, &options(true)).unwrap();
        assert!(String::from_utf8_lossy(&fused).contains("fma."));
        // An error comes with the compiler's words.
        let e = compile("__global__ void broken( {", &options(false)).unwrap_err();
        assert!(format!("{e:#}").contains("error"), "{e:#}");
    }

    #[test]
    fn the_arguments_are_laid_out_as_the_kernels_declare_them() {
        // 71 addresses this side alone holds, then the numbers, as cuda/kernels.cu declares
        // them: a double and 80 four-byte members, with no padding.
        assert_eq!(size_of::<Args>(), 72 * 8 + 80 * 4);
        assert_eq!(align_of::<Args>(), 8);
        assert_eq!(std::mem::offset_of!(Args, volume), 71 * 8);
        assert_eq!(std::mem::offset_of!(Args, n), 576);
        let mut args = Args::default();
        (args.f[0], args.m[7], args.psi_v[0], args.psi_s[2]) = (1, 10, 18, 23);
        (args.profile, args.kept, args.noted) = (24, 67, 68);
        (args.loss[0], args.psi_q[5]) = (56, 66);
        (args.volume, args.n[0], args.qk[2]) = (0.375, 7, 0.625);
        // keep's arrays: the fields, the material, the layers' memory and coefficients, 1/Q,
        // the mechanisms' memory, then kept and noted.
        let at = args.arrays(Kernel::Keep);
        let at = at.as_slice();
        assert_eq!(at.len(), 9 + 8 + 7 + 5 + 6 + 2);
        assert_eq!(
            [0, 16, 17, 22, 23, 24, 34, 35, 36].map(|k| at[k]),
            [1, 10, 18, 23, 24, 56, 66, 67, 68]
        );
        assert_eq!(args.arrays(Kernel::Accumulate).as_slice(), [67, 0]);
        let numbers = args.numbers();
        assert_eq!(numbers.len(), 8 + 80 * 4);
        assert_eq!(numbers[..8], 0.375f64.to_ne_bytes());
        assert_eq!(numbers[8..12], 7i32.to_ne_bytes());
        assert_eq!(numbers[numbers.len() - 4..], 0.625f32.to_ne_bytes());
        // The stencil's coefficients, then the mechanisms' 23 numbers.
        assert_eq!(std::mem::offset_of!(Args, c), size_of::<Args>() - 96 - 92);
        assert_eq!(std::mem::offset_of!(Args, mechanisms), 576 + 28 * 4);
        assert_eq!(std::mem::offset_of!(Args, note), 576 + 31 * 4);
        assert_eq!(std::mem::offset_of!(Args, qb), size_of::<Args>() - 92);
        for (k, kernel) in Kernel::ALL.into_iter().enumerate() {
            assert_eq!(kernel as usize, k);
            assert!(KERNELS.contains(&format!("KERNEL({})", kernel.name())));
        }
    }

    /// The `#define`s of `cuda/kernels.cu` named `prefix…`, each with what it expands to,
    /// its lines joined.
    fn definitions(prefix: &str) -> Vec<(String, String)> {
        let mut found = Vec::new();
        let mut lines = KERNELS.lines();
        while let Some(line) = lines.next() {
            let Some(rest) = line.strip_prefix(&format!("#define {prefix}")) else {
                continue;
            };
            let (name, body) = rest.split_once("(X)").expect("a list of X");
            let mut body = body.to_string();
            while body.trim_end().ends_with('\\') {
                body = body.trim_end().trim_end_matches('\\').to_string();
                body.push_str(lines.next().expect("a line after a backslash"));
            }
            found.push((name.to_string(), body));
        }
        found
    }

    #[test]
    fn each_kernel_takes_the_arrays_the_source_lists() {
        // The families: as many arrays each as this side passes.
        let families = definitions("A_");
        assert_eq!(families.len(), 25);
        let mut every = Args::default();
        let mut next = 0;
        let mut number = |at: &mut u64| {
            next += 1;
            *at = next;
        };
        for at in (every.f.iter_mut())
            .chain(&mut every.m)
            .chain(&mut every.psi_v)
            .chain(&mut every.psi_s)
            .chain(&mut every.v)
            .chain(&mut every.e)
            .chain(&mut every.ea)
            .chain(&mut every.before)
            .chain(&mut every.after)
            .chain(&mut every.loss)
            .chain(&mut every.psi_q)
        {
            number(at);
        }
        for at in [
            &mut every.profile,
            &mut every.sponge,
            &mut every.term_field,
            &mut every.term_index,
            &mut every.term_weight,
            &mut every.term_source,
            &mut every.values,
            &mut every.gathered,
            &mut every.peak,
            &mut every.sums,
            &mut every.lit,
            &mut every.kept,
            &mut every.noted,
            &mut every.lost,
            &mut every.stepped,
            &mut every.moved,
        ] {
            number(at);
        }
        let mut seen = std::collections::BTreeSet::new();
        for (name, body) in &families {
            let family = (Kernel::ALL.iter())
                .flat_map(|k| k.families())
                .find(|f| f.name() == name)
                .unwrap_or_else(|| panic!("A_{name} is no family a kernel takes"));
            let mut arrays = Arrays {
                at: [0; MOST_ARRAYS],
                len: 0,
            };
            every.push(*family, &mut arrays);
            assert_eq!(body.matches("X(").count(), arrays.len, "A_{name}");
            seen.extend(arrays.as_slice().iter().copied());
        }
        // Every array is in a family, and in one only.
        assert_eq!((seen.len(), next), (71, 71));
        // Each kernel: the families the source lists, in its order.
        let lists = definitions("ARRAYS_");
        assert_eq!(lists.len(), Kernel::ALL.len());
        let mut most = 0;
        for kernel in Kernel::ALL {
            let (_, body) = (lists.iter())
                .find(|(name, _)| name == kernel.name())
                .unwrap_or_else(|| panic!("no ARRAYS_{}", kernel.name()));
            let listed: Vec<&str> = (body.split_whitespace())
                .map(|w| {
                    (w.strip_prefix("A_").and_then(|w| w.strip_suffix("(X)")))
                        .unwrap_or_else(|| panic!("{w} in ARRAYS_{}", kernel.name()))
                })
                .collect();
            let families: Vec<&str> = kernel.families().iter().map(|f| f.name()).collect();
            assert_eq!(listed, families, "{}", kernel.name());
            // OpenCL promises a kernel room for 1024 bytes of parameters and no more
            // (CL_DEVICE_MAX_PARAMETER_SIZE's least): the numbers and eight bytes an array.
            let arrays = every.arrays(kernel).len;
            assert!(
                every.numbers().len() + 8 * arrays <= 1024,
                "{}",
                kernel.name()
            );
            most = most.max(arrays);
        }
        assert_eq!(most, MOST_ARRAYS);
    }
}
