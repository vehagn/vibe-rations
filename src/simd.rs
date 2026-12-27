//! Which compiled version of the update loops a solver runs: the plain loops, compiled for the
//! build's target (SSE2 on x86-64 by default, NEON on Apple silicon, SIMD128 in the browser),
//! or on x86-64 the same loops compiled again with AVX2 enabled, chosen at run time where the
//! CPU has it. The default build therefore runs on any x86-64 CPU.
//!
//! The AVX2 loops are the same source, so they do the same arithmetic in the same order, only
//! eight values at a time instead of four: the compiler vectorises them across the nodes of a
//! row, never reassociates floating-point sums, and Rust never fuses a·b + c into one rounding
//! (FMA is not enabled, and wouldn't be used for it if it were). Both give the same results
//! bit for bit; a test checks it.
//!
//! `VIBE_RATIONS_SIMD=off` runs the plain loops, for comparisons and for machines or virtual
//! machines where AVX2 misbehaves. In a build for the host's CPU (`-C target-cpu=native`) the
//! plain loops are themselves compiled with its features, so running without AVX2 means the
//! default build.
//!
//! A third version fuses: where the loops add a product to something, a·b + c, it rounds the
//! result once ([`Fused`], `f32::mul_add`) instead of the product and then the sum
//! ([`Separate`]). That is one instruction instead of two on CPUs that have it (x86-64 with
//! FMA beside AVX2, any 64-bit ARM), but other bits: the results are close to the others',
//! not the same. So it runs only when asked for, `VIBE_RATIONS_SIMD=fma` or `run --fma`.
//!
//! Subnormal numbers are the other thing a CPU can be asked to treat differently
//! ([`Subnormals`]). Ahead of every first arrival the stencils' precursors fall through the
//! numbers below 1.2 × 10⁻³⁸, the smallest with full precision, on their way to zero, and
//! Intel's x86-64 CPUs leave each operation on one to microcode, some hundred times slower
//! than their circuits: a shell of such nodes runs ahead of the wavefront until it leaves the
//! grid, and a run takes a tenth to a third longer for it (the research log's "Subnormal
//! numbers ahead of the first arrivals"). `--flush-subnormals` sets the two flags of an
//! x86-64 CPU's control register that make it read such a number as zero and round to zero
//! where it would make one ([`flush_subnormals`]; under Linux only, which starts every
//! thread with them). It is off unless asked for, for two reasons. The results are then
//! close to the default's, not the same bits, and not a GPU's, which keeps them at no cost.
//! And Rust's compiler assumes the flags are as a program starts with them: its
//! documentation calls changing them undefined behaviour, since whatever the compiler works
//! out itself it works out with subnormal numbers kept. That is the position of a C program
//! GCC links with `-ffast-math`, whose start-up code sets the same two flags.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

/// The environment variable that turns the AVX2 loops off (`off`), read once per process.
pub const SIMD_VARIABLE: &str = "VIBE_RATIONS_SIMD";

/// A compiled version of the update loops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kernels {
    /// Compiled for the build's target.
    Plain,
    /// Compiled with AVX2, on x86-64 CPUs that have it.
    Avx2,
    /// With fused multiply-adds: compiled with AVX2 and FMA on x86-64 CPUs that have both,
    /// for the build's target on 64-bit ARM. Not the others' results bit for bit.
    Fma,
}

impl Kernels {
    /// Whether this CPU can run them.
    pub fn available(self) -> bool {
        match self {
            Kernels::Plain => true,
            Kernels::Avx2 => has_avx2(),
            Kernels::Fma => has_fma(),
        }
    }

    /// What a solver runs unless told otherwise: AVX2 where the CPU has it, unless
    /// [`SIMD_VARIABLE`] says `off`.
    pub fn chosen() -> Kernels {
        choice().0
    }

    /// A warning about [`SIMD_VARIABLE`], if it holds something it can't do.
    pub fn warning() -> Option<&'static str> {
        choice().1.as_deref()
    }

    /// `self` where this CPU can run it, else the plain loops.
    pub fn or_plain(self) -> Kernels {
        if self.available() {
            self
        } else {
            Kernels::Plain
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kernels::Plain => "plain",
            Kernels::Avx2 => "avx2",
            Kernels::Fma => "fma",
        }
    }
}

impl std::fmt::Display for Kernels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// The kernels to run and a warning about the variable, decided once.
fn choice() -> &'static (Kernels, Option<String>) {
    static CHOICE: OnceLock<(Kernels, Option<String>)> = OnceLock::new();
    CHOICE.get_or_init(|| decide(std::env::var(SIMD_VARIABLE).ok().as_deref()))
}

/// The kernels a value of [`SIMD_VARIABLE`] asks for, given this CPU: `off` (or `plain`) the
/// plain loops; unset, empty, `auto` or `avx2` the AVX2 ones where the CPU has them; `fma`
/// the fused ones. Anything else is ignored with a warning, as are `avx2` and `fma` where the
/// CPU can't run them.
fn decide(value: Option<&str>) -> (Kernels, Option<String>) {
    let best = Kernels::Avx2.or_plain();
    match value.map(str::trim) {
        None | Some("" | "auto") => (best, None),
        Some("off" | "plain") => (Kernels::Plain, None),
        Some("avx2") if best == Kernels::Avx2 => (best, None),
        Some("avx2") => (
            best,
            Some(format!(
                "{SIMD_VARIABLE}=avx2, but this CPU can't run AVX2: running the plain loops"
            )),
        ),
        Some("fma") if Kernels::Fma.available() => (Kernels::Fma, None),
        Some("fma") => (
            best,
            Some(format!(
                "{SIMD_VARIABLE}=fma, but this CPU has no fused multiply-add the loops can use: \
                 running the {best} loops"
            )),
        ),
        Some(other) => (
            best,
            Some(format!(
                "{SIMD_VARIABLE}={other} means nothing (it takes off, avx2 or fma): running the \
                 {best} loops"
            )),
        ),
    }
}

fn has_avx2() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// Whether the fused loops have an instruction to run on: FMA beside AVX2 on x86-64 (every CPU
/// with one has had the other, bar a few), always on 64-bit ARM, and nowhere else (without the
/// instruction a fused product is a call into a maths library for every value).
fn has_fma() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        cfg!(target_arch = "aarch64")
    }
}

/// What a process does with subnormal numbers, those too small to have full precision
/// (below 1.2 × 10⁻³⁸ in single precision).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Subnormals {
    /// Computed with, as IEEE 754 has them: the results every machine gives, bit for bit.
    #[default]
    Kept,
    /// Read as zero, and zero written where one would be made ([`flush_subnormals`]): close
    /// to those results, not the same.
    Flushed,
}

impl Subnormals {
    /// What this process does: it keeps them unless [`flush_subnormals`] has been called.
    pub fn here() -> Self {
        match FLUSHED.load(Ordering::Relaxed) {
            true => Subnormals::Flushed,
            false => Subnormals::Kept,
        }
    }

    /// Whether they are kept: what a run's record leaves unsaid.
    pub fn kept(&self) -> bool {
        *self == Subnormals::Kept
    }
}

/// Whether [`flush_subnormals`] has been called in this process.
static FLUSHED: AtomicBool = AtomicBool::new(false);

/// Has this process flush subnormal numbers from here on (`--flush-subnormals`): the calling
/// thread at once, and the runs set up after it say so in what they write. Only an x86-64
/// CPU has the flags, and only there do subnormal numbers cost what flushing saves. And only
/// under Linux is it known that every thread flushes: there a thread starts with the flags
/// of the one that started it, so the threads a run server or an inversion starts later need
/// no telling (a test holds that). Another system may start each thread with the default's,
/// and a run would then flush in some threads and not in others while its record said
/// flushed, so the process is refused there. A pool's threads are given [`flush_here`] to
/// start with all the same.
pub fn flush_subnormals() -> Result<()> {
    ensure!(
        FLUSHES,
        "--flush-subnormals is for an x86-64 CPU under Linux: it sets flags of that CPU, and \
         counts on a system that starts every thread with them. This program is built for {} \
         under {}",
        std::env::consts::ARCH,
        std::env::consts::OS
    );
    FLUSHED.store(true, Ordering::Relaxed);
    flush_here();
    Ok(())
}

/// Whether this program can flush subnormal numbers in every thread ([`flush_subnormals`]).
pub const FLUSHES: bool = cfg!(all(target_arch = "x86_64", target_os = "linux"));

/// Sets the calling thread's flush-to-zero and denormals-are-zero flags, on x86-64; nothing
/// elsewhere. From then on the thread's arithmetic takes a subnormal operand as zero and
/// writes zero where the result would be subnormal, in single and in double precision.
pub fn flush_here() {
    #[cfg(target_arch = "x86_64")]
    {
        /// MXCSR's bits: results that would be subnormal become zero; subnormal operands
        /// are zero.
        const FLUSH_TO_ZERO: u32 = 1 << 15;
        const DENORMALS_ARE_ZERO: u32 = 1 << 6;
        let mut mxcsr = 0u32;
        // SAFETY: the instructions store and load the thread's control register through a
        // pointer to a u32 that lives here, and every x86-64 CPU has both flags. What they
        // change is what the module's documentation says: the compiler assumes they are
        // never set, so anything it computed itself kept its subnormal numbers.
        unsafe {
            std::arch::asm!(
                "stmxcsr [{register}]",
                register = in(reg) &mut mxcsr,
                options(nostack, preserves_flags)
            );
            mxcsr |= FLUSH_TO_ZERO | DENORMALS_ARE_ZERO;
            std::arch::asm!(
                "ldmxcsr [{register}]",
                register = in(reg) &mxcsr,
                options(nostack, preserves_flags, readonly)
            );
        }
    }
}

/// How the update loops round a product added to something, a·b + c: the one place where the
/// compiled versions' arithmetic may differ. The loops take it as a type, so each version is
/// compiled with its own.
pub trait Arithmetic {
    /// a·b + c.
    fn product_plus(a: f32, b: f32, c: f32) -> f32;
}

/// The product rounded, then the sum: the reference, the same on every machine.
pub struct Separate;

/// Product and sum rounded once (a fused multiply-add): half a unit in the last place closer
/// to a·b + c each time, and so not [`Separate`]'s bits.
pub struct Fused;

impl Arithmetic for Separate {
    #[inline(always)]
    fn product_plus(a: f32, b: f32, c: f32) -> f32 {
        a * b + c
    }
}

impl Arithmetic for Fused {
    #[inline(always)]
    fn product_plus(a: f32, b: f32, c: f32) -> f32 {
        a.mul_add(b, c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_variable_turns_avx2_off_and_nothing_else_on() {
        let best = Kernels::Avx2.or_plain();
        assert_eq!(decide(None), (best, None));
        assert_eq!(decide(Some("")), (best, None));
        assert_eq!(decide(Some("auto")), (best, None));
        assert_eq!(decide(Some("off")), (Kernels::Plain, None));
        assert_eq!(decide(Some(" plain ")), (Kernels::Plain, None));
        let (k, warning) = decide(Some("avx2"));
        assert_eq!(k, best);
        assert_eq!(warning.is_some(), best == Kernels::Plain);
        let (k, warning) = decide(Some("sse"));
        assert_eq!(k, best);
        assert!(warning.unwrap().contains("sse"));
        // The fused loops only when asked for, and only where they have an instruction.
        let (k, warning) = decide(Some("fma"));
        if Kernels::Fma.available() {
            assert_eq!((k, warning), (Kernels::Fma, None));
        } else {
            assert_eq!(k, best);
            assert!(warning.unwrap().contains("fma"));
        }
    }

    /// A fused product is the exact a·b + c rounded once: where the product alone isn't a
    /// single-precision number, the two differ.
    #[test]
    fn fused_products_round_once() {
        let (a, b, c) = (1.0 + f32::EPSILON, 1.0 + f32::EPSILON, -1.0);
        // (1 + ε)² = 1 + 2ε + ε²: the product drops ε², the fused sum keeps it.
        assert_eq!(Separate::product_plus(a, b, c), 2.0 * f32::EPSILON);
        assert_eq!(
            Fused::product_plus(a, b, c),
            2.0 * f32::EPSILON + f32::EPSILON * f32::EPSILON
        );
        assert_eq!(Separate::product_plus(3.0, 4.0, 5.0), 17.0);
        assert_eq!(Fused::product_plus(3.0, 4.0, 5.0), 17.0);
    }

    #[test]
    fn only_x86_64_runs_avx2() {
        assert!(Kernels::Plain.available());
        if !cfg!(target_arch = "x86_64") {
            assert!(!Kernels::Avx2.available());
            assert_eq!(Kernels::Avx2.or_plain(), Kernels::Plain);
            assert_eq!(Kernels::Fma.available(), cfg!(target_arch = "aarch64"));
        }
    }

    /// The smallest single-precision number with full precision, halved: a subnormal number,
    /// unless the thread that makes it flushes.
    fn made() -> f32 {
        std::hint::black_box(f32::MIN_POSITIVE) * std::hint::black_box(0.5)
    }

    /// The smallest subnormal number times 2²⁴: a number with full precision again, unless
    /// the thread reads the subnormal one as zero.
    fn read() -> f32 {
        std::hint::black_box(f32::from_bits(1)) * std::hint::black_box(16_777_216.0)
    }

    /// A thread told to flush takes a subnormal operand as zero and writes zero where it
    /// would make one, in double precision too; the thread that started it keeps them, and
    /// the process has said nothing. Where the CPU isn't an x86-64 one, nothing changes.
    #[test]
    fn a_thread_that_flushes_takes_subnormal_numbers_as_zero() {
        let kept = (f32::from_bits(1 << 22), f32::MIN_POSITIVE * 2.0);
        assert_eq!((made(), read()), kept);
        let flushed = std::thread::spawn(|| {
            flush_here();
            let double = std::hint::black_box(f64::MIN_POSITIVE) * std::hint::black_box(0.5);
            (made(), read(), double)
        })
        .join()
        .unwrap();
        if cfg!(target_arch = "x86_64") {
            assert_eq!(flushed, (0.0, 0.0, 0.0));
        } else {
            assert_eq!((flushed.0, flushed.1), kept);
            assert!(flushed.2 > 0.0);
        }
        assert_eq!((made(), read()), kept);
        assert_eq!(Subnormals::here(), Subnormals::Kept);
    }

    /// A pool whose threads start with [`flush_here`], as the program's does when asked to
    /// flush, flushes in every one of them, and the thread that made it doesn't.
    #[test]
    fn a_pools_threads_flush_from_their_start() {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(3)
            .start_handler(|_| flush_here())
            .build()
            .unwrap();
        let products = pool.broadcast(|_| (made(), read()));
        assert_eq!(products.len(), 3);
        for product in products {
            assert_eq!(product == (0.0, 0.0), cfg!(target_arch = "x86_64"));
        }
        assert!(made() > 0.0 && read() > 0.0);
    }

    /// What the option rests on under Linux: a thread started by one that flushes flushes
    /// too, so the threads a run server or an inversion starts need no telling.
    #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
    #[test]
    fn a_thread_starts_with_the_flags_of_the_one_that_started_it() {
        let child = std::thread::spawn(|| {
            flush_here();
            std::thread::spawn(|| (made(), read())).join().unwrap()
        })
        .join()
        .unwrap();
        assert_eq!(child, (0.0, 0.0));
    }

    /// Only an x86-64 CPU has the flags, and only Linux is known to start every thread with
    /// them: elsewhere the process is told so and keeps its subnormal numbers. (Where it can
    /// flush, the command line's tests ask, in a process of their own: here it would flush
    /// for every test after this one.)
    #[cfg(not(all(target_arch = "x86_64", target_os = "linux")))]
    #[test]
    fn a_process_flushes_on_x86_64_under_linux_alone() {
        let refused = flush_subnormals().unwrap_err().to_string();
        assert!(refused.contains("x86-64 CPU under Linux"), "{refused}");
        assert_eq!(Subnormals::here(), Subnormals::Kept);
    }

    /// A run's record says that subnormal numbers were flushed, and leaves the default
    /// unsaid, so that what a run writes by default is what it wrote.
    #[test]
    fn a_record_says_flushed_and_leaves_kept_unsaid() {
        #[derive(Serialize)]
        struct Record {
            #[serde(skip_serializing_if = "Subnormals::kept")]
            subnormals: Subnormals,
        }
        let json = |subnormals| serde_json::to_string(&Record { subnormals }).unwrap();
        assert_eq!(json(Subnormals::Kept), "{}");
        assert_eq!(json(Subnormals::Flushed), r#"{"subnormals":"flushed"}"#);
    }
}
