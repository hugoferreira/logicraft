//! Sparse triangular solves for reused factorizations.

pub(super) struct Factor {
    rows: Vec<Row>,
    entries: Vec<(usize, f64)>,
    row_scales: Vec<f64>,
}

struct Row {
    start: usize,
    split: usize,
    end: usize,
    pivot: usize,
    diagonal: f64,
}

impl Factor {
    /// Stored factor values: the off-diagonal entries plus one diagonal per
    /// row, which lives in the row itself rather than in `entries`.
    pub(super) fn entries(&self) -> usize {
        self.entries.len() + self.rows.len()
    }

    /// Approximate factor storage: one index and one value per entry, plus
    /// one row (four indices and a diagonal) and one row scale per row.
    pub(super) fn bytes(&self) -> usize {
        self.entries.len() * size_of::<(usize, f64)>()
            + self.rows.len() * (4 * size_of::<usize>() + 2 * size_of::<f64>())
    }

    pub(super) fn new(
        swaps: &[usize],
        row_scales: &[f64],
        coefficient: impl Fn(usize, usize) -> f64,
    ) -> Option<Self> {
        let size = swaps.len();
        // Dense triangular kernels remain preferable when factorization fills
        // much of the matrix, even if the original stamps were sparse.
        let limit = size * size.saturating_sub(1) / 8;
        let mut rows = Vec::with_capacity(size);
        let mut entries = Vec::with_capacity(size * 3);
        for (row, &pivot) in swaps.iter().enumerate() {
            let start = entries.len();
            add_entries(&mut entries, 0..row, |column| coefficient(row, column));
            let split = entries.len();
            add_entries(&mut entries, row + 1..size, |column| {
                coefficient(row, column)
            });
            if entries.len() > limit {
                return None;
            }
            rows.push(Row {
                start,
                split,
                end: entries.len(),
                pivot,
                diagonal: coefficient(row, row),
            });
        }
        Some(Self {
            rows,
            entries,
            row_scales: row_scales.to_vec(),
        })
    }

    pub(super) fn solve(&self, x: &mut [f64]) -> bool {
        debug_assert_eq!(x.len(), self.rows.len());
        for (value, &scale) in x.iter_mut().zip(&self.row_scales) {
            *value /= scale;
        }
        for (index, row) in self.rows.iter().enumerate() {
            x.swap(index, row.pivot);
        }
        for (index, row) in self.rows.iter().enumerate() {
            x[index] = self.subtract(row.start..row.split, x, x[index]);
        }
        for (index, row) in self.rows.iter().enumerate().rev() {
            x[index] = self.subtract(row.split..row.end, x, x[index]) / row.diagonal;
        }
        true
    }

    fn subtract(&self, range: std::ops::Range<usize>, x: &[f64], rhs: f64) -> f64 {
        self.entries[range]
            .iter()
            .fold(rhs, |sum, &(column, value)| {
                (-value).mul_add(x[column], sum)
            })
    }
}

fn add_entries(
    entries: &mut Vec<(usize, f64)>,
    columns: std::ops::Range<usize>,
    coefficient: impl Fn(usize) -> f64,
) {
    entries.extend(columns.filter_map(|column| {
        let value = coefficient(column);
        (value != 0.0).then_some((column, value))
    }));
}
