//! Transcendental functions computed alike on every machine.
//!
//! The standard library's `sin`, `exp` and the rest call the system's maths library, whose
//! last bits differ between systems, and on one system between CPUs: glibc picks versions
//! with fused multiply-adds where the CPU has them, and macOS has a library of its own. A
//! run's set-up (the stencil's design, the layers' damping, the wavelets, the time-dispersion
//! transform) and the misfits take theirs from the `libm` crate instead, Rust's port of
//! musl's, which is the same code everywhere and differs between architectures only in
//! operations rounded exactly (square roots, fused multiply-adds). So a run is set up alike
//! wherever it is, and shots spread over machines sum as on one (`crate::shots`).
//! Square roots and integer powers stay the standard library's: exactly rounded, or the same
//! sequence of products, everywhere.

pub use libm::{
    asin, atan, atan2, cos, exp, hypot, log as ln, log1p as ln_1p, log10, pow as powf, sin,
    sincos as sin_cos, tan,
};
