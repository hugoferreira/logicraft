//! Sparse LU factorization via faer, as an alternative to the portable dense
//! kernel for the reduced-Newton linear block.
//!
//! The factor holds faer's simplicial LU over the eliminated linear block: a
//! COLAMD fill-reducing column ordering, a partial-pivoting numeric
//! factorization, and a reusable solve scratch buffer, so a solve never
//! allocates. Construction returns `None` when faer cannot factor the block
//! (singular), and the caller falls back to the portable kernel.

use super::SparseRows;
use faer::dyn_stack::{MemBuffer, MemStack};
use faer::perm::PermRef;
use faer::sparse::linalg::colamd::{self, Control};
use faer::sparse::linalg::lu::simplicial::{
    SimplicialLu, factorize_simplicial_numeric_lu, factorize_simplicial_numeric_lu_scratch,
    solve_in_place_scratch,
};
use faer::sparse::{SparseColMat, Triplet};
use faer::{Conj, MatMut, Par};

pub(super) struct FaerFactor {
    lu: SimplicialLu<usize, f64>,
    row_perm: Vec<usize>,
    row_perm_inv: Vec<usize>,
    col_perm: Vec<usize>,
    col_perm_inv: Vec<usize>,
    solve_scratch: MemBuffer,
}

impl FaerFactor {
    /// Setup cost: O(nnz) to build the triplets plus the COLAMD ordering and
    /// simplicial numeric factorization, whose time grows with the factor
    /// fill. Peak scratch is O(nnz + n) for the triplets and the ordering and
    /// factorization buffers, all dropped on return. Retained after the call:
    /// the L and U factors, four permutation vectors of length n, and one
    /// solve scratch buffer sized O(n). Here n is the number of unknowns
    /// and nnz the number of stored entries in the sparse rows.
    pub(super) fn new(rows: &SparseRows) -> Option<Self> {
        let size = rows.len();
        let mut triplets = Vec::with_capacity(rows.nnz());
        for (row, entries) in rows.rows().enumerate() {
            for &(column, value) in entries {
                triplets.push(Triplet::new(row, column, value));
            }
        }
        let matrix = SparseColMat::try_new_from_triplets(size, size, &triplets).ok()?;
        let mut col_perm = vec![0; size];
        let mut col_perm_inv = vec![0; size];
        {
            let mut buffer =
                MemBuffer::new(colamd::order_scratch::<usize>(size, size, triplets.len()));
            let stack = MemStack::new(&mut buffer);
            colamd::order(
                &mut col_perm,
                &mut col_perm_inv,
                matrix.symbolic(),
                Control::default(),
                stack,
            )
            .ok()?;
        }
        let mut lu = SimplicialLu::new();
        let mut row_perm = vec![0; size];
        let mut row_perm_inv = vec![0; size];
        {
            let mut buffer = MemBuffer::new(
                factorize_simplicial_numeric_lu_scratch::<usize, f64>(size, size),
            );
            let stack = MemStack::new(&mut buffer);
            // SAFETY: the column permutation comes from faer's own ordering,
            // so it is a valid permutation by construction.
            let col_perm = unsafe { PermRef::new_unchecked(&col_perm, &col_perm_inv, size) };
            factorize_simplicial_numeric_lu(
                &mut row_perm,
                &mut row_perm_inv,
                &mut lu,
                matrix.as_ref(),
                col_perm,
                stack,
            )
            .ok()?;
        }
        let solve_scratch =
            MemBuffer::new(solve_in_place_scratch::<usize, f64>(size, 1, Par::Seq));
        Some(Self {
            lu,
            row_perm,
            row_perm_inv,
            col_perm,
            col_perm_inv,
            solve_scratch,
        })
    }

    /// Per-solve cost: O(fill) time for the two triangular solves, where
    /// fill is the number of stored L and U entries, and O(1) auxiliary
    /// space: the solve reuses the preallocated scratch buffer and allocates
    /// nothing.
    pub(super) fn solve(&mut self, x: &mut [f64]) -> bool {
        let size = self.lu.nrows();
        if x.len() != size {
            return false;
        }
        let stack = MemStack::new(&mut self.solve_scratch);
        // SAFETY: the row permutation comes from faer's own factorization,
        // so it is a valid permutation by construction.
        let row_perm = unsafe { PermRef::new_unchecked(&self.row_perm, &self.row_perm_inv, size) };
        // SAFETY: the column permutation comes from faer's own ordering,
        // so it is a valid permutation by construction.
        let col_perm = unsafe { PermRef::new_unchecked(&self.col_perm, &self.col_perm_inv, size) };
        let rhs = MatMut::from_column_major_slice_mut(x, size, 1);
        self.lu
            .solve_in_place_with_conj(row_perm, col_perm, Conj::No, rhs, Par::Seq, stack);
        x.iter().all(|value| value.is_finite())
    }

    /// Stored factor values (L without its unit diagonal, U with its
    /// diagonal), for comparing fill against the other kernels.
    pub(super) fn entries(&self) -> usize {
        self.lu.l_factor_unsorted().compute_nnz() + self.lu.u_factor_unsorted().compute_nnz()
    }

    /// Approximate factor storage: one index and one value per stored entry,
    /// plus a column pointer per column of each factor.
    pub(super) fn bytes(&self) -> usize {
        self.entries() * size_of::<(usize, f64)>()
            + 2 * (self.lu.ncols() + 1) * size_of::<usize>()
    }
}
