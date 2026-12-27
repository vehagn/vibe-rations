//! 3D elastic wave propagation with staggered-grid finite differences.
//!
//! The solver integrates the velocity–stress form of the isotropic elastic wave equation
//! (Virieux 1986, Levander 1988): particle velocities and stresses live on a staggered grid,
//! of order 2–16 in space (8 by default) and second order (leapfrog) in time, whose time error
//! the traces can be cleared of (`tdt`). Convolutional PMLs absorb waves at the sides and
//! bottom, and the top is either absorbing or a free surface (stress imaging).

pub mod adjoint;
pub mod attenuation;
pub mod born;
#[cfg(feature = "cli")]
pub mod cli;
pub mod config;
pub mod cpml;
// Libraries are found at run time with the system's loader, which a browser hasn't got.
#[cfg(unix)]
pub mod cuda;
pub mod fd;
pub mod fft;
pub mod gathers;
pub mod gradient;
pub mod grid;
pub mod hessian;
pub mod image;
pub mod inversion;
pub mod machine;
pub mod maths;
pub mod medium;
pub mod memory;
pub mod misfit;
pub mod model;
pub mod noise;
pub mod npy;
pub mod parametrisation;
pub mod receiver;
#[cfg(feature = "cli")]
pub mod remote;
pub(crate) mod replay;
pub mod section;
pub mod segy;
#[cfg(feature = "cli")]
pub mod server;
pub mod shots;
pub mod simd;
pub mod simulation;
pub mod slabs;
pub mod snapshot;
pub mod solver;
pub mod source;
pub mod speed;
pub mod surface;
pub mod tdt;
pub mod view;
