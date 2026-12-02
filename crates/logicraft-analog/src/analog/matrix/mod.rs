//! Matrix assembly, LU factorization, and residual certification.

#[cfg(target_os = "macos")]
mod accelerate;
#[cfg(feature = "faer")]
mod faer;
mod sparse_lu;

#[cfg(test)]
mod properties;

// Below this size, the portable factorization avoids LAPACK setup overhead.
pub(super) const DENSE_KERNEL_MIN_SIZE: usize = 24;

#[derive(Clone, PartialEq)]
pub(super) struct Matrix {
    size: usize,
    cells: Vec<f64>,
}

pub(super) trait Stamp {
    fn add(&mut self, row: Option<usize>, column: Option<usize>, value: f64);

    fn conductance(&mut self, [a, b]: [Option<usize>; 2], g: f64) {
        if a == b {
            return;
        }
        self.add(a, a, g);
        self.add(b, b, g);
        self.add(a, b, -g);
        self.add(b, a, -g);
    }

    fn voltage_source(&mut self, [a, b]: [Option<usize>; 2], source: usize) {
        if a == b {
            return;
        }
        self.add(a, Some(source), 1.0);
        self.add(b, Some(source), -1.0);
        self.add(Some(source), a, 1.0);
        self.add(Some(source), b, -1.0);
    }

    fn vccs(&mut self, [a, b]: [Option<usize>; 2], [p, n]: [Option<usize>; 2], g: f64) {
        if a == b || p == n {
            return;
        }
        self.add(a, p, g);
        self.add(a, n, -g);
        self.add(b, p, -g);
        self.add(b, n, g);
    }

    fn cccs(&mut self, [a, b]: [Option<usize>; 2], sense: Option<usize>, gain: f64) {
        if a != b {
            self.add(a, sense, gain);
            self.add(b, sense, -gain);
        }
    }
}

impl Stamp for Matrix {
    fn add(&mut self, row: Option<usize>, column: Option<usize>, value: f64) {
        if let (Some(row), Some(column)) = (row, column) {
            self.cells[row * self.size + column] += value;
        }
    }
}

impl Matrix {
    pub(super) fn zero(size: usize) -> Self {
        Self {
            size,
            cells: vec![0.0; size * size],
        }
    }

    pub(super) fn from_fn(size: usize, mut coefficient: impl FnMut(usize, usize) -> f64) -> Self {
        let mut matrix = Self::zero(size);
        for (row, cells) in matrix.cells.chunks_exact_mut(size.max(1)).enumerate() {
            for (column, value) in cells.iter_mut().enumerate() {
                *value = coefficient(row, column);
            }
        }
        matrix
    }

    pub(super) fn size(&self) -> usize {
        self.size
    }

    pub(super) fn rows(&self) -> std::slice::ChunksExact<'_, f64> {
        self.cells.chunks_exact(self.size.max(1))
    }

    pub(super) fn row(&self, row: usize) -> &[f64] {
        &self.cells[row * self.size..(row + 1) * self.size]
    }

    pub(super) fn coefficient(&self, row: usize, column: usize) -> f64 {
        self.row(row)[column]
    }

    pub(super) fn principal(&self, indices: &[usize]) -> Self {
        Self::from_fn(indices.len(), |row, column| {
            self.coefficient(indices[row], indices[column])
        })
    }

    pub(super) fn expanded_to(&self, size: usize) -> Self {
        assert!(size >= self.size);
        let mut expanded = Self::zero(size);
        for (source, destination) in self
            .rows()
            .zip(expanded.cells.chunks_exact_mut(size.max(1)))
        {
            destination[..self.size].copy_from_slice(source);
        }
        expanded
    }

    pub(super) fn copy_from(&mut self, source: &Self) {
        assert_eq!(self.size, source.size);
        self.cells.copy_from_slice(&source.cells);
    }

    pub(super) fn assign_sum(&mut self, left: &Self, right: &Self) {
        assert_eq!(self.size, left.size);
        assert_eq!(self.size, right.size);
        for ((value, &a), &b) in self.cells.iter_mut().zip(&left.cells).zip(&right.cells) {
            *value = a + b;
        }
    }

    pub(super) fn factor(&self) -> Option<Lu> {
        if self.size < DENSE_KERNEL_MIN_SIZE {
            let kernel = self.factor_portable(self.row_maxima()?)?;
            return Some(Lu {
                kernel,
                residual: None,
            });
        }

        Lu::from_sparse_rows(SparseRows::from_matrix(self, |_, _| true), Some(self))
    }

    pub(super) fn factor_cached(&self) -> Option<Lu> {
        Some(self.factor()?.into_cached(self.size))
    }

    fn row_maxima(&self) -> Option<Vec<f64>> {
        if self.cells.iter().any(|v| !v.is_finite()) {
            return None;
        }
        self.rows()
            .map(|row| {
                let max = row.iter().fold(0.0_f64, |max, v| max.max(v.abs()));
                (max > 0.0).then_some(max)
            })
            .collect()
    }

    fn check_residual(&self, rhs: &[f64], x: &[f64], out: &mut [f64]) -> bool {
        let mut accurate = true;
        for ((row, &rhs), correction) in self.rows().zip(rhs).zip(out) {
            let entries = row.iter().copied().enumerate().filter(|&(_, a)| a != 0.0);
            accurate &= check_row(rhs, x, entries, correction);
        }
        accurate
    }

    fn factor_portable(&self, scales: Vec<f64>) -> Option<LuKernel> {
        self.clone().into_portable_factor(scales)
    }

    fn into_portable_factor(mut self, mut scales: Vec<f64>) -> Option<LuKernel> {
        let n = self.size;
        let mut swaps = Vec::with_capacity(n);
        for k in 0..n {
            let pivot = (k..n).max_by(|&a, &b| {
                let score = |row: usize| self.cells[row * n + k].abs() / scales[row];
                score(a).total_cmp(&score(b))
            })?;
            let diagonal = self.cells[pivot * n + k];
            if !diagonal.is_finite() || diagonal.abs() / scales[pivot] <= f64::EPSILON {
                return None;
            }
            swaps.push(pivot);
            if pivot != k {
                scales.swap(k, pivot);
                for j in 0..n {
                    self.cells.swap(k * n + j, pivot * n + j);
                }
            }
            for i in k + 1..n {
                let index = i * n + k;
                if self.cells[index] == 0.0 {
                    continue;
                }
                self.cells[index] /= diagonal;
                let scale = self.cells[index];
                for j in k + 1..n {
                    self.cells[i * n + j] =
                        (-scale).mul_add(self.cells[k * n + j], self.cells[i * n + j]);
                }
            }
        }
        Some(LuKernel::Portable {
            matrix: self,
            swaps,
        })
    }
}

pub(super) struct SparseRows {
    offsets: Vec<usize>,
    entries: Vec<(usize, f64)>,
}

impl SparseRows {
    pub(super) fn from_matrix(matrix: &Matrix, keep: impl Fn(usize, usize) -> bool) -> Self {
        Self::from_dense_rows(matrix.rows(), matrix.size * 4, keep)
    }

    pub(super) fn from_dense_rows(
        rows: std::slice::ChunksExact<'_, f64>,
        entry_capacity: usize,
        keep: impl Fn(usize, usize) -> bool,
    ) -> Self {
        let keep = &keep;
        Self::from_entries(
            rows.enumerate().map(move |(row, coefficients)| {
                coefficients
                    .iter()
                    .copied()
                    .enumerate()
                    .filter(move |&(column, value)| value != 0.0 && keep(row, column))
            }),
            entry_capacity,
        )
    }

    pub(super) fn from_entries<I: Iterator<Item = (usize, f64)>>(
        rows: impl ExactSizeIterator<Item = I>,
        entry_capacity: usize,
    ) -> Self {
        let mut offsets = Vec::with_capacity(rows.len() + 1);
        let mut entries = Vec::with_capacity(entry_capacity);
        for row in rows {
            offsets.push(entries.len());
            entries.extend(row);
        }
        offsets.push(entries.len());
        Self { offsets, entries }
    }

    pub(super) fn factor_cached_with(self, factorization: Factorization) -> Option<Lu> {
        let size = self.len();
        Some(Lu::from_sparse_rows_with(self, None, factorization)?.into_cached(size))
    }

    /// Number of rows (and columns: the rows always describe a square system).
    pub(super) fn len(&self) -> usize {
        self.offsets.len() - 1
    }

    /// Number of stored entries across all rows.
    pub(super) fn nnz(&self) -> usize {
        self.entries.len()
    }

    fn factor_portable(&self, scales: Vec<f64>) -> Option<LuKernel> {
        let size = self.offsets.len() - 1;
        let mut matrix = Matrix::zero(size);
        for (row, entries) in self.rows().enumerate() {
            for &(column, value) in entries {
                matrix.cells[row * size + column] = value;
            }
        }
        matrix.into_portable_factor(scales)
    }

    pub(super) fn row(&self, index: usize) -> &[(usize, f64)] {
        &self.entries[self.offsets[index]..self.offsets[index + 1]]
    }

    pub(super) fn rows(&self) -> impl Iterator<Item = &[(usize, f64)]> {
        self.offsets
            .windows(2)
            .map(|bounds| &self.entries[bounds[0]..bounds[1]])
    }

    pub(super) fn retain(&mut self, keep: impl Fn(usize, usize) -> bool) {
        let mut start = 0;
        let mut write = 0;
        for row in 0..self.offsets.len() - 1 {
            let end = self.offsets[row + 1];
            self.offsets[row] = write;
            for index in start..end {
                let entry = self.entries[index];
                if keep(row, entry.0) {
                    self.entries[write] = entry;
                    write += 1;
                }
            }
            start = end;
        }
        *self.offsets.last_mut().unwrap() = write;
        self.entries.truncate(write);
    }

    fn maxima(&self) -> Option<Vec<f64>> {
        self.rows()
            .map(|row| {
                let maximum = row.iter().try_fold(0.0_f64, |max, &(_, value)| {
                    value.is_finite().then(|| max.max(value.abs()))
                })?;
                (maximum > 0.0).then_some(maximum)
            })
            .collect()
    }

    fn check(&self, rhs: &[f64], x: &[f64], out: &mut [f64]) -> bool {
        self.check_with(rhs, x, out, |_| std::iter::empty())
    }

    pub(super) fn check_with<I: Iterator<Item = (usize, f64)>>(
        &self,
        rhs: &[f64],
        x: &[f64],
        out: &mut [f64],
        extra_entries: impl Fn(usize) -> I,
    ) -> bool {
        let mut accurate = true;
        for (i, correction) in out.iter_mut().enumerate() {
            let entries = self.row(i).iter().copied().chain(extra_entries(i));
            accurate &= check_row(rhs[i], x, entries, correction);
        }
        accurate
    }
}

fn check_row(
    rhs: f64,
    x: &[f64],
    entries: impl Iterator<Item = (usize, f64)>,
    correction: &mut f64,
) -> bool {
    let mut sum = rhs;
    let mut rounding = 0.0;
    let mut magnitude = sum.abs();
    for (column, a) in entries {
        let value = x[column];
        let term = -a * value;
        let next = sum + term;
        rounding += if sum.abs() >= term.abs() {
            (sum - next) + term
        } else {
            (term - next) + sum
        };
        rounding += (-a).mul_add(value, -term);
        magnitude += term.abs();
        sum = next;
    }
    *correction = sum + rounding;
    correction.is_finite()
        && magnitude.is_finite()
        && correction.abs() <= 16.0 * f64::EPSILON * magnitude
}

/// Certify a candidate, solving the residual equation at most twice.
/// A successful result records whether any correction was applied. The check
/// returns `None` when the candidate must be rejected without a correction.
pub(super) fn refine_residual<C>(
    context: &mut C,
    solution: &mut [f64],
    residual: &mut [f64],
    mut check: impl FnMut(&mut C, &[f64], &mut [f64]) -> Option<bool>,
    mut solve_correction: impl FnMut(&mut C, &mut [f64]) -> bool,
) -> Option<bool> {
    const MAX_CORRECTIONS: usize = 2;
    for attempt in 0..=MAX_CORRECTIONS {
        if check(context, solution, residual)? {
            return Some(attempt != 0);
        }
        if attempt == MAX_CORRECTIONS || !solve_correction(context, residual) {
            return None;
        }
        for (value, &delta) in solution.iter_mut().zip(residual.iter()) {
            *value += delta;
        }
    }
    None
}

/// Which factorization the reduced-Newton linear block uses. `Current` is
/// the existing portable/sparse path; `Faer` is the faer evaluation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Factorization {
    Current,
    #[cfg(feature = "faer")]
    Faer,
}

/// Stored factor values and approximate storage for a factorization, for
/// comparing factorizations. `kernel` names the factorization that produced
/// the factor; `entries` counts stored factor values as held (dense: all
/// cells; sparse: off-diagonal entries plus the diagonals; faer: the L
/// entries without its unit diagonal plus the U entries with its diagonal).
pub struct FactorStats {
    pub kernel: &'static str,
    pub entries: usize,
    pub bytes: usize,
}

pub(super) struct Lu {
    kernel: LuKernel,
    residual: Option<SparseRows>,
}

enum LuKernel {
    Portable {
        matrix: Matrix,
        swaps: Vec<usize>,
    },
    #[cfg(target_os = "macos")]
    Accelerate(accelerate::Factor),
    Sparse(sparse_lu::Factor),
    #[cfg(feature = "faer")]
    Faer(Box<faer::FaerFactor>),
}

impl Lu {
    fn from_sparse_rows(residual: SparseRows, dense: Option<&Matrix>) -> Option<Self> {
        Self::from_sparse_rows_with(residual, dense, Factorization::Current)
    }

    fn from_sparse_rows_with(
        residual: SparseRows,
        dense: Option<&Matrix>,
        factorization: Factorization,
    ) -> Option<Self> {
        #[cfg(feature = "faer")]
        if factorization == Factorization::Faer
            && let Some(factor) = faer::FaerFactor::new(&residual)
        {
            return Some(Self {
                kernel: LuKernel::Faer(Box::new(factor)),
                residual: Some(residual),
            });
        }
        let scales = residual.maxima()?;
        #[cfg(target_os = "macos")]
        if scales.len() >= DENSE_KERNEL_MIN_SIZE
            && let Some(factor) = accelerate::Factor::new(&residual, &scales)
        {
            return Some(Self {
                kernel: LuKernel::Accelerate(factor),
                residual: Some(residual),
            });
        }
        let kernel = match dense {
            Some(matrix) => matrix.factor_portable(scales)?,
            None => residual.factor_portable(scales)?,
        };
        Some(Self {
            kernel,
            residual: Some(residual),
        })
    }

    fn into_cached(mut self, size: usize) -> Self {
        if size >= DENSE_KERNEL_MIN_SIZE {
            let sparse = match &self.kernel {
                LuKernel::Portable { matrix, swaps } => {
                    sparse_lu::Factor::new(swaps, &[], |row, column| {
                        matrix.cells[row * matrix.size + column]
                    })
                }
                #[cfg(target_os = "macos")]
                LuKernel::Accelerate(kernel) => kernel.sparse(),
                LuKernel::Sparse(_) => unreachable!(),
                #[cfg(feature = "faer")]
                LuKernel::Faer(_) => None,
            };
            if let Some(sparse) = sparse {
                self.kernel = LuKernel::Sparse(sparse);
            }
        }
        self
    }

    /// Stored factor values and approximate storage, when the kernel exposes
    /// its factor. `None` for the Accelerate kernel, which is opaque.
    pub(super) fn stats(&self) -> Option<FactorStats> {
        match &self.kernel {
            LuKernel::Portable { matrix, .. } => Some(FactorStats {
                kernel: "portable",
                entries: matrix.size * matrix.size,
                bytes: matrix.size * matrix.size * size_of::<f64>(),
            }),
            #[cfg(target_os = "macos")]
            LuKernel::Accelerate(_) => None,
            LuKernel::Sparse(factor) => Some(FactorStats {
                kernel: "sparse",
                entries: factor.entries(),
                bytes: factor.bytes(),
            }),
            #[cfg(feature = "faer")]
            LuKernel::Faer(factor) => Some(FactorStats {
                kernel: "faer",
                entries: factor.entries(),
                bytes: factor.bytes(),
            }),
        }
    }

    // The caller certifies the final solution after using the factored system.
    pub(super) fn solve_in_place(&mut self, x: &mut [f64]) -> bool {
        self.kernel.solve(x)
    }

    pub(super) fn check_residual(
        &self,
        matrix: &Matrix,
        rhs: &[f64],
        x: &[f64],
        out: &mut [f64],
    ) -> bool {
        self.check_residual_with(Some(matrix), rhs, x, out)
    }

    fn check_residual_with(
        &self,
        matrix: Option<&Matrix>,
        rhs: &[f64],
        x: &[f64],
        out: &mut [f64],
    ) -> bool {
        match &self.residual {
            Some(rows) => rows.check(rhs, x, out),
            None => matrix.unwrap().check_residual(rhs, x, out),
        }
    }

    pub(super) fn solve_checked(
        &mut self,
        matrix: &Matrix,
        rhs: &[f64],
        x: &mut [f64],
        correction: &mut [f64],
    ) -> bool {
        self.solve_checked_with(Some(matrix), rhs, x, correction)
    }

    pub(super) fn solve_sparse_checked(
        &mut self,
        rhs: &[f64],
        x: &mut [f64],
        correction: &mut [f64],
    ) -> bool {
        self.solve_checked_with(None, rhs, x, correction)
    }

    fn solve_checked_with(
        &mut self,
        matrix: Option<&Matrix>,
        rhs: &[f64],
        x: &mut [f64],
        correction: &mut [f64],
    ) -> bool {
        if self.refine(matrix, rhs, x, correction) {
            return true;
        }
        let use_portable = match self.kernel {
            LuKernel::Portable { .. } => false,
            #[cfg(target_os = "macos")]
            LuKernel::Accelerate(_) => true,
            LuKernel::Sparse(_) => true,
            #[cfg(feature = "faer")]
            LuKernel::Faer(_) => true,
        };
        if use_portable
            && let Some(rows) = &self.residual
            && let Some(kernel) = rows
                .maxima()
                .and_then(|scales| rows.factor_portable(scales))
        {
            self.kernel = kernel;
            return self.refine(matrix, rhs, x, correction);
        }
        false
    }

    fn refine(
        &mut self,
        matrix: Option<&Matrix>,
        rhs: &[f64],
        x: &mut [f64],
        correction: &mut [f64],
    ) -> bool {
        x.copy_from_slice(rhs);
        if !self.kernel.solve(x) {
            return false;
        }
        refine_residual(
            self,
            x,
            correction,
            |factor, x, residual| {
                x.iter()
                    .all(|value| value.is_finite())
                    .then(|| factor.check_residual_with(matrix, rhs, x, residual))
            },
            |factor, residual| factor.kernel.solve(residual),
        )
        .is_some()
    }
}

impl LuKernel {
    fn solve(&mut self, x: &mut [f64]) -> bool {
        let (matrix, swaps) = match self {
            Self::Portable { matrix, swaps } => (matrix, swaps),
            #[cfg(target_os = "macos")]
            Self::Accelerate(factor) => return factor.solve(x),
            Self::Sparse(factor) => return factor.solve(x),
            #[cfg(feature = "faer")]
            Self::Faer(factor) => return factor.solve(x),
        };
        let n = matrix.size;
        for (k, &pivot) in swaps.iter().enumerate() {
            x.swap(k, pivot);
        }
        for i in 0..n {
            for j in 0..i {
                x[i] = (-matrix.cells[i * n + j]).mul_add(x[j], x[i]);
            }
        }
        for i in (0..n).rev() {
            for j in i + 1..n {
                x[i] = (-matrix.cells[i * n + j]).mul_add(x[j], x[i]);
            }
            x[i] /= matrix.cells[i * n + i];
        }
        true
    }
}

pub(super) fn stamp_current(rhs: &mut [f64], [a, b]: [Option<usize>; 2], current: f64) {
    if a == b {
        return;
    }
    if let Some(a) = a {
        rhs[a] -= current;
    }
    if let Some(b) = b {
        rhs[b] += current;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(actual: f64, expected: f64, tolerance: f64) {
        assert!(
            (actual - expected).abs() <= tolerance,
            "{actual} != {expected}"
        );
    }

    #[test]
    fn sparse_rows_certify_solutions_with_both_factor_sizes() {
        for size in [6, DENSE_KERNEL_MIN_SIZE + 2] {
            let matrix = Matrix::from_fn(size, |row, column| {
                if row == column {
                    4.0
                } else if row.abs_diff(column) == 1 {
                    -1.0
                } else {
                    0.0
                }
            });
            let expected: Vec<_> = (0..size).map(|index| (index + 1) as f64).collect();
            let rhs: Vec<_> = matrix
                .rows()
                .map(|row| row.iter().zip(&expected).map(|(a, b)| a * b).sum())
                .collect();
            let mut factor = SparseRows::from_matrix(&matrix, |_, _| true)
                .factor_cached_with(Factorization::Current)
                .unwrap();
            let mut output = vec![0.0; size];
            let mut correction = vec![0.0; size];
            assert!(factor.solve_sparse_checked(&rhs, &mut output, &mut correction));
            for (&actual, &expected) in output.iter().zip(&expected) {
                approx(actual, expected, 1e-13);
            }
        }
    }

    #[test]
    fn sparse_row_filter_preserves_order_and_empty_rows() {
        let matrix = Matrix::from_fn(4, |row, column| (row * 4 + column) as f64);
        let keep = |row, column| row != 1 && row != 3 && (row + column) % 2 == 0;
        let expected = SparseRows::from_matrix(&matrix, keep);
        let mut filtered = SparseRows::from_matrix(&matrix, |_, _| true);
        filtered.retain(keep);
        assert_eq!(
            filtered.rows().collect::<Vec<_>>(),
            expected.rows().collect::<Vec<_>>()
        );
    }

    #[test]
    fn matrix_checks_each_equation_at_its_own_scale() {
        let mut matrix = Matrix::zero(2);
        matrix.cells = vec![1e-28, 0.0, 0.0, 1e24];
        let rhs = [2e-28, -3e24];
        let mut x = [0.0; 2];
        let mut correction = [0.0; 2];
        let mut factor = matrix.factor().unwrap();
        assert!(factor.solve_checked(&matrix, &rhs, &mut x, &mut correction));
        approx(x[0], 2.0, 1e-15);
        approx(x[1], -3.0, 1e-15);
        assert!(!matrix.check_residual(&rhs, &[0.0, -3.0], &mut correction));

        matrix.cells = vec![1.0, 2.0, 3.0, 6.0];
        assert!(matrix.factor().is_none());

        let large = 2.0_f64.powi(53);
        let matrix = Matrix {
            size: 3,
            cells: vec![large, 1.0, -large, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
        };
        let mut correction = [0.0; 3];
        let residual = SparseRows::from_matrix(&matrix, |_, _| true);
        assert!(residual.check(&[1.0; 3], &[1.0; 3], &mut correction));
        assert_eq!(correction, [0.0; 3]);
    }

    fn scaled_cyclic_matrix() -> (Matrix, [f64; 64], [f64; 64]) {
        const N: usize = 64;
        let mut matrix = Matrix::zero(N);
        let expected: [f64; N] = std::array::from_fn(|i| (i % 7) as f64 - 3.0);
        let rhs: [f64; N] = std::array::from_fn(|i| {
            let column = (i + 1) % N;
            let scale = 2.0_f64.powi(i as i32 - 32);
            matrix.add(Some(i), Some(i), scale);
            matrix.add(Some(i), Some(column), 8.0 * scale);
            scale * (expected[i] + 8.0 * expected[column])
        });
        (matrix, rhs, expected)
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn lapack_solves_unsymmetric_equations_and_refines_with_the_same_scales() {
        const N: usize = 64;
        let (matrix, rhs, expected) = scaled_cyclic_matrix();
        let mut factor = matrix.factor().unwrap();
        assert!(matches!(factor.kernel, LuKernel::Accelerate(_)));
        let mut solution = [0.0; N];
        let mut correction = [0.0; N];
        assert!(factor.solve_checked(&matrix, &rhs, &mut solution, &mut correction));
        assert!(matches!(factor.kernel, LuKernel::Accelerate(_)));
        for (actual, expected) in solution.into_iter().zip(expected) {
            approx(actual, expected, 1e-14);
        }
        // Correction solves use original row numbers even after LAPACK pivots.
        solution[0] += 0.125;
        assert!(
            !factor
                .residual
                .as_ref()
                .unwrap()
                .check(&rhs, &solution, &mut correction)
        );
        assert!(factor.kernel.solve(&mut correction));
        approx(correction[0], -0.125, 1e-14);
        assert!(correction[1..].iter().all(|v| v.abs() < 1e-14));
    }

    #[test]
    fn cached_sparse_lu_keeps_pivots_row_scales_and_checked_residuals() {
        const N: usize = 64;
        let (mut matrix, rhs, expected) = scaled_cyclic_matrix();
        let LuKernel::Portable {
            matrix: portable,
            swaps,
        } = matrix
            .factor_portable(matrix.row_maxima().unwrap())
            .unwrap()
        else {
            unreachable!();
        };
        let sparse =
            sparse_lu::Factor::new(&swaps, &[], |row, column| portable.cells[row * N + column])
                .unwrap();
        let mut solution = rhs;
        assert!(sparse.solve(&mut solution));
        for (actual, expected) in solution.into_iter().zip(expected) {
            approx(actual, expected, 1e-14);
        }

        let mut cached = matrix.factor_cached().unwrap();
        assert!(matches!(cached.kernel, LuKernel::Sparse(_)));
        let mut solution = [0.0; N];
        let mut correction = [0.0; N];
        assert!(cached.solve_checked(&matrix, &rhs, &mut solution, &mut correction));
        assert!(matches!(cached.kernel, LuKernel::Sparse(_)));
        for (actual, expected) in solution.into_iter().zip(expected) {
            approx(actual, expected, 1e-14);
        }
        solution[N - 1] -= 0.125;
        assert!(!cached.check_residual(&matrix, &rhs, &solution, &mut correction));
        assert!(cached.kernel.solve(&mut correction));
        approx(correction[N - 1], 0.125, 1e-14);
        assert!(correction[..N - 1].iter().all(|v| v.abs() < 1e-14));

        matrix.cells.fill(1.0);
        for i in 0..N {
            matrix.add(Some(i), Some(i), 2.0);
        }
        assert!(!matches!(
            matrix.factor_cached().unwrap().kernel,
            LuKernel::Sparse(_)
        ));
    }

    #[test]
    fn shorted_passive_branches_do_not_erase_weaker_stamps() {
        let pin = Some(0);
        let mut matrix = Matrix::zero(1);
        matrix.conductance([pin, None], 1e-12);
        matrix.conductance([pin, pin], 1e12);
        let mut rhs = [1e-12];
        stamp_current(&mut rhs, [pin, pin], 1e12);
        assert_eq!(matrix.cells, [1e-12]);
        assert_eq!(rhs, [1e-12]);
    }

    fn sparse_test_matrix() -> Matrix {
        // Diagonally dominant and sparse, so both the faer and portable
        // kernels factor it exactly.
        let mut matrix = Matrix::zero(6);
        for (row, column, value) in [
            (0, 0, 4.0),
            (0, 2, 1.0),
            (0, 5, -1.0),
            (1, 1, 5.0),
            (1, 3, 2.0),
            (2, 0, 1.0),
            (2, 2, 6.0),
            (2, 4, 1.0),
            (3, 1, 1.0),
            (3, 3, 4.0),
            (3, 5, 1.0),
            (4, 2, 2.0),
            (4, 4, 5.0),
            (5, 0, 1.0),
            (5, 3, 1.0),
            (5, 5, 7.0),
        ] {
            matrix.cells[row * 6 + column] = value;
        }
        matrix
    }

    #[test]
    #[cfg(feature = "faer")]
    fn faer_factor_matches_portable() {
        let matrix = sparse_test_matrix();
        let rhs = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let mut correction = vec![0.0; 6];
        let mut faer = SparseRows::from_matrix(&matrix, |_, _| true)
            .factor_cached_with(Factorization::Faer)
            .unwrap();
        let mut portable = SparseRows::from_matrix(&matrix, |_, _| true)
            .factor_cached_with(Factorization::Current)
            .unwrap();
        let mut x_faer = rhs;
        let mut x_portable = rhs;
        assert!(faer.solve_sparse_checked(&rhs, &mut x_faer, &mut correction));
        assert!(portable.solve_sparse_checked(&rhs, &mut x_portable, &mut correction));
        for (actual, expected) in x_faer.iter().zip(&x_portable) {
            assert!((actual - expected).abs() <= 1e-12, "{actual} vs {expected}");
        }
        let stats = faer.stats().unwrap();
        assert_eq!(stats.kernel, "faer");
        assert!(stats.entries > 0 && stats.bytes > 0);
    }

    #[test]
    #[cfg(feature = "faer")]
    fn faer_solve_failure_falls_back_to_portable() {
        // A faer factor of one matrix paired with another matrix's residual
        // rows: the residual check fails on the faer solve, so the certified
        // solve rebuilds the portable kernel from the residual rows.
        let matrix = sparse_test_matrix();
        let mut other = Matrix::zero(6);
        for row in 0..6 {
            other.cells[row * 6 + row] = 3.0 + row as f64;
            other.cells[row * 6 + (row + 1) % 6] = 1.0;
        }
        let rows = SparseRows::from_matrix(&other, |_, _| true);
        let factor =
            faer::FaerFactor::new(&SparseRows::from_matrix(&matrix, |_, _| true)).unwrap();
        let mut lu = Lu {
            kernel: LuKernel::Faer(Box::new(factor)),
            residual: Some(rows),
        };
        let rhs = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
        let mut x = rhs;
        let mut correction = vec![0.0; 6];
        assert!(lu.solve_sparse_checked(&rhs, &mut x, &mut correction));
        assert!(matches!(lu.kernel, LuKernel::Portable { .. }));
        let check_rows = SparseRows::from_matrix(&other, |_, _| true);
        let mut out = vec![0.0; 6];
        assert!(check_rows.check(&rhs, &x, &mut out));
    }

    #[test]
    #[cfg(feature = "faer")]
    fn singular_rows_return_none_for_faer() {
        let mut matrix = Matrix::zero(4);
        matrix.cells[0] = 1.0;
        matrix.cells[5] = 1.0;
        // Rows 2 and 3 are zero: singular, so neither kernel can factor it.
        let rows = SparseRows::from_matrix(&matrix, |_, _| true);
        assert!(rows.factor_cached_with(Factorization::Faer).is_none());
    }
}
