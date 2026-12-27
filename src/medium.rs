//! Whether a medium attenuates, decided once where a run is set up and carried from there.
//!
//! The gradient, the Born run, the Hessian and their GPU twins each hold more in a medium
//! that attenuates (sums for 1/Q, what the relaxations kept, a plane of the free surface)
//! and less in an elastic one (the adjoint strain, which a run that attenuates keeps
//! itself). Held as a [`Medium`] rather than as `Option`s that must all be `Some` together,
//! a branch matches once and finds everything its kind needs, and two parts can't disagree
//! about which kind it is. The elastic branches keep their own operations, so that their
//! results stay what they were bit for bit.

use crate::model::Loss;
use crate::solver::Relaxation;

/// What a run holds for an elastic medium (`E`) or for one that attenuates (`L`).
#[derive(Clone, Copy, Debug)]
pub enum Medium<E, L> {
    Elastic(E),
    Lossy(L),
}

impl<E, L> Medium<E, L> {
    pub fn as_ref(&self) -> Medium<&E, &L> {
        match self {
            Medium::Elastic(e) => Medium::Elastic(e),
            Medium::Lossy(l) => Medium::Lossy(l),
        }
    }

    pub fn as_mut(&mut self) -> Medium<&mut E, &mut L> {
        match self {
            Medium::Elastic(e) => Medium::Elastic(e),
            Medium::Lossy(l) => Medium::Lossy(l),
        }
    }

    /// Whether the medium attenuates.
    pub fn is_lossy(&self) -> bool {
        matches!(self, Medium::Lossy(_))
    }

    /// What it holds for a medium that attenuates, if it is one.
    pub fn lossy(self) -> Option<L> {
        match self {
            Medium::Lossy(l) => Some(l),
            Medium::Elastic(_) => None,
        }
    }

    /// What it holds for an elastic medium, if it is one.
    pub fn elastic(self) -> Option<E> {
        match self {
            Medium::Elastic(e) => Some(e),
            Medium::Lossy(_) => None,
        }
    }

    /// The same kind of medium, holding what `elastic` or `lossy` makes of its parts.
    pub fn map<F, M>(
        self,
        elastic: impl FnOnce(E) -> F,
        lossy: impl FnOnce(L) -> M,
    ) -> Medium<F, M> {
        match self {
            Medium::Elastic(e) => Medium::Elastic(elastic(e)),
            Medium::Lossy(l) => Medium::Lossy(lossy(l)),
        }
    }
}

/// A solver's medium where it attenuates ([`crate::solver::Solver::medium`]): how its moduli
/// relax, and the model's own 1/Q, from which the relaxation was made.
#[derive(Clone, Copy, Debug)]
pub struct Attenuating<'a> {
    pub relaxation: &'a Relaxation,
    pub loss: &'a Loss,
}
