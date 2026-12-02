use super::{Branch, FactorStats, Factorization, Lu, Matrix, SparseRows, Stamp, refine_residual};

const MAX_PORTS: usize = 24;
const MIN_ELIMINATED: usize = 8;

pub(super) struct Reduction {
    ports: Vec<usize>,
    linear: Vec<usize>,
    lookup: Vec<Option<usize>>,
    base_port: Matrix,
    feedback: Matrix,
    response: Response,
    port_rows: Vec<Vec<(usize, f64)>>,
    // Port rows hold only their linear columns. The full port block is
    // restamped for each Newton iteration.
    static_rows: SparseRows,
    linear_factor: Lu,
    linear_rhs: Vec<f64>,
    linear_bias: Vec<f64>,
    repair_bias: Vec<f64>,
    port_rhs: Vec<f64>,
    port_solution: Vec<f64>,
    port_correction: Vec<f64>,
    port_factor: Option<PortFactor>,
    #[cfg(test)]
    pub(super) port_factor_reuses: usize,
}

struct PortFactor {
    stamped: Matrix,
    reduced: Matrix,
    factor: Lu,
}

enum Response {
    Dense(Vec<f64>),
    Sparse(SparseRows),
}

impl Response {
    fn new(values: Vec<f64>, width: usize) -> Self {
        let nonzero = values.iter().filter(|&&value| value != 0.0).count();
        let row_count = values.len() / width;
        let sparse_bytes =
            nonzero * size_of::<(usize, f64)>() + (row_count + 1) * size_of::<usize>();
        if sparse_bytes >= values.len() * size_of::<f64>() {
            return Self::Dense(values);
        }
        Self::Sparse(SparseRows::from_dense_rows(
            values.chunks_exact(width),
            nonzero,
            |_, _| true,
        ))
    }

    fn recover(&self, linear: &[usize], bias: &[f64], ports: &[f64], solution: &mut [f64]) {
        match self {
            Self::Dense(values) => {
                for ((&node, &bias), row) in linear
                    .iter()
                    .zip(bias)
                    .zip(values.chunks_exact(ports.len()))
                {
                    solution[node] = row
                        .iter()
                        .zip(ports)
                        .fold(bias, |sum, (&a, &b)| a.mul_add(b, sum));
                }
            }
            Self::Sparse(rows) => {
                for ((&node, &bias), row) in linear.iter().zip(bias).zip(rows.rows()) {
                    solution[node] = row
                        .iter()
                        .fold(bias, |sum, &(port, a)| a.mul_add(ports[port], sum));
                }
            }
        }
    }
}

impl Reduction {
    pub(super) fn new(
        matrix: &Matrix,
        branches: &[Option<Branch>],
        factorization: Factorization,
    ) -> Option<Self> {
        let mut retained = vec![false; matrix.size()];
        for branch in branches
            .iter()
            .flatten()
            .filter(|branch| branch.nonlinear())
        {
            for node in branch
                .terminals
                .into_iter()
                .chain(branch.controls)
                .chain(branch.op_amp_rails)
                .chain([branch.source, branch.sense_source, branch.op_amp_drive])
                .chain(
                    [branch.secondary, branch.internal]
                        .into_iter()
                        .flatten()
                        .flat_map(|(pins, _)| pins),
                )
                .flatten()
            {
                retained[node] = true;
            }
        }
        let mut count = retained.iter().filter(|&&keep| keep).count();
        if count == 0 || count > MAX_PORTS || matrix.size() - count < MIN_ELIMINATED {
            return None;
        }
        let mut static_rows = SparseRows::from_matrix(matrix, |_, _| true);
        loop {
            let previous = count;
            for (index, row) in static_rows.rows().enumerate() {
                if !retained[index] && !row.iter().any(|&(column, _)| !retained[column]) {
                    // Keep a constraint with its port variables, for example
                    // an ideal source that directly biases a transistor pin.
                    retained[index] = true;
                    count += 1;
                    if count > MAX_PORTS {
                        return None;
                    }
                }
            }
            if count == previous {
                break;
            }
        }
        let (ports, linear): (Vec<_>, Vec<_>) =
            (0..matrix.size()).partition(|&index| retained[index]);
        if linear.len() < MIN_ELIMINATED || count >= linear.len() {
            return None;
        }
        let mut lookup = vec![None; matrix.size()];
        let mut linear_lookup = vec![0; matrix.size()];
        for (index, &node) in ports.iter().enumerate() {
            lookup[node] = Some(index);
        }
        for (index, &node) in linear.iter().enumerate() {
            linear_lookup[node] = index;
        }
        static_rows.retain(|row, column| !(retained[row] && retained[column]));
        let linear_block = SparseRows::from_entries(
            linear.iter().map(|&node| {
                static_rows
                    .row(node)
                    .iter()
                    .filter(|&&(column, _)| lookup[column].is_none())
                    .map(|&(column, value)| (linear_lookup[column], value))
            }),
            linear.len() * 4,
        );
        let mut port_columns = vec![Vec::new(); count];
        for (index, &node) in linear.iter().enumerate() {
            for &(column, coefficient) in static_rows.row(node) {
                if let Some(port) = lookup[column] {
                    port_columns[port].push((index, -coefficient));
                }
            }
        }
        let mut linear_factor = linear_block.factor_cached_with(factorization)?;
        let mut linear_rhs = vec![0.0; linear.len()];
        let mut linear_bias = vec![0.0; linear.len()];
        let mut correction = vec![0.0; linear.len()];
        // Each column gives the eliminated variables produced by an imposed
        // unit port voltage/current. Its sign includes moving the port term
        // to the right of the linear equations.
        let mut response = vec![0.0; count * linear.len()];
        for (index, column) in port_columns.into_iter().enumerate() {
            // An uncoupled port has a zero response in the factored linear block.
            if column.is_empty() {
                continue;
            }
            linear_rhs.fill(0.0);
            for (row, coefficient) in column {
                linear_rhs[row] = coefficient;
            }
            if !linear_factor.solve_sparse_checked(&linear_rhs, &mut linear_bias, &mut correction) {
                return None;
            }
            for (row, &value) in response.chunks_exact_mut(count).zip(&linear_bias) {
                row[index] = value;
            }
        }
        let base_port = matrix.principal(&ports);
        let port_rows: Vec<Vec<_>> = ports
            .iter()
            .map(|&row| {
                static_rows
                    .row(row)
                    .iter()
                    .map(|&(column, value)| (linear_lookup[column], value))
                    .collect()
            })
            .collect();
        let feedback = Matrix::from_fn(count, |index, local| {
            port_rows[index].iter().fold(0.0, |sum, &(linear, cell)| {
                cell.mul_add(response[linear * count + local], sum)
            })
        });
        Some(Self {
            ports,
            linear,
            lookup,
            base_port,
            feedback,
            response: Response::new(response, count),
            port_rows,
            static_rows,
            linear_factor,
            linear_rhs,
            linear_bias,
            repair_bias: correction,
            port_rhs: vec![0.0; count],
            port_solution: vec![0.0; count],
            port_correction: vec![0.0; count],
            port_factor: None,
            #[cfg(test)]
            port_factor_reuses: 0,
        })
    }

    pub(super) fn prepare(&mut self, rhs: &[f64]) -> bool {
        for (value, &index) in self.linear_rhs.iter_mut().zip(&self.linear) {
            *value = rhs[index];
        }
        self.linear_bias.copy_from_slice(&self.linear_rhs);
        self.linear_factor.solve_in_place(&mut self.linear_bias)
    }

    /// Stored factor values and approximate storage for the eliminated
    /// linear block, for comparing factorizations.
    pub(super) fn linear_factor_stats(&self) -> Option<FactorStats> {
        self.linear_factor.stats()
    }

    pub(super) fn port_count(&self) -> usize {
        self.ports.len()
    }

    pub(super) fn stamp<'a>(&'a self, block: &'a mut Matrix) -> PortStamp<'a> {
        block.copy_from(&self.base_port);
        PortStamp {
            lookup: &self.lookup,
            block,
            complete: true,
        }
    }

    pub(super) fn solve(&mut self, port: &Matrix, rhs: &[f64], solution: &mut [f64]) -> bool {
        if self
            .linear
            .iter()
            .zip(&self.linear_rhs)
            .any(|(&index, &value)| rhs[index] != value)
        {
            return false;
        }
        let mut cached = match self.port_factor.take() {
            Some(cached) if &cached.stamped == port => {
                #[cfg(test)]
                {
                    self.port_factor_reuses += 1;
                }
                cached
            }
            old => {
                let (mut stamped, mut reduced) = old.map_or_else(
                    || (port.clone(), port.clone()),
                    |cached| (cached.stamped, cached.reduced),
                );
                stamped.copy_from(port);
                reduced.assign_sum(port, &self.feedback);
                let Some(factor) = reduced.factor() else {
                    return false;
                };
                PortFactor {
                    stamped,
                    reduced,
                    factor,
                }
            }
        };
        let solved = self.recover(&cached.reduced, &mut cached.factor, rhs, solution);
        self.port_factor = Some(cached);
        solved
    }

    /// Returns whether refinement changed the candidate, or `None` when the
    /// reconstructed solution cannot satisfy the full stamped equations.
    pub(super) fn certify(
        &mut self,
        rhs: &[f64],
        solution: &mut [f64],
        residual: &mut [f64],
    ) -> Option<bool> {
        let mut cached = self.port_factor.take()?;
        let result = self.certify_factored(&mut cached, rhs, solution, residual);
        self.port_factor = Some(cached);
        result
    }

    fn certify_factored(
        &mut self,
        cached: &mut PortFactor,
        rhs: &[f64],
        solution: &mut [f64],
        residual: &mut [f64],
    ) -> Option<bool> {
        let mut delta = Vec::new();
        refine_residual(
            &mut (self, cached),
            solution,
            residual,
            |(plan, cached), solution, residual| {
                Some(plan.check(&cached.stamped, rhs, solution, residual))
            },
            |(plan, cached), residual| {
                // Preserve the step's cached linear RHS for the next Newton iteration.
                delta.resize(rhs.len(), 0.0);
                std::mem::swap(&mut plan.linear_bias, &mut plan.repair_bias);
                for (value, &node) in plan.linear_bias.iter_mut().zip(&plan.linear) {
                    *value = residual[node];
                }
                let repaired = plan.linear_factor.solve_in_place(&mut plan.linear_bias)
                    && plan.recover(&cached.reduced, &mut cached.factor, residual, &mut delta);
                std::mem::swap(&mut plan.linear_bias, &mut plan.repair_bias);
                if repaired {
                    residual.copy_from_slice(&delta);
                }
                repaired
            },
        )
    }

    fn recover(
        &mut self,
        reduced: &Matrix,
        factor: &mut Lu,
        rhs: &[f64],
        solution: &mut [f64],
    ) -> bool {
        for ((entry, &node), row) in self
            .port_rhs
            .iter_mut()
            .zip(&self.ports)
            .zip(&self.port_rows)
        {
            *entry = row.iter().fold(rhs[node], |sum, &(column, cell)| {
                (-cell).mul_add(self.linear_bias[column], sum)
            });
        }
        if !factor.solve_checked(
            reduced,
            &self.port_rhs,
            &mut self.port_solution,
            &mut self.port_correction,
        ) {
            return false;
        }
        for (&node, &value) in self.ports.iter().zip(&self.port_solution) {
            solution[node] = value;
        }
        self.response.recover(
            &self.linear,
            &self.linear_bias,
            &self.port_solution,
            solution,
        );
        true
    }

    fn check(&self, port: &Matrix, rhs: &[f64], solution: &[f64], residual: &mut [f64]) -> bool {
        self.static_rows
            .check_with(rhs, solution, residual, |index| {
                let coefficients = self.lookup[index].map_or(&[][..], |row| port.row(row));
                self.ports
                    .iter()
                    .copied()
                    .zip(coefficients.iter().copied())
                    .filter(|&(_, value)| value != 0.0)
            })
    }
}

pub(super) struct PortStamp<'a> {
    lookup: &'a [Option<usize>],
    block: &'a mut Matrix,
    complete: bool,
}

impl PortStamp<'_> {
    pub(super) fn is_complete(&self) -> bool {
        self.complete
    }
}

impl Stamp for PortStamp<'_> {
    fn add(&mut self, row: Option<usize>, column: Option<usize>, value: f64) {
        if let (Some(row), Some(column)) = (row, column) {
            if let (Some(row), Some(column)) = (self.lookup[row], self.lookup[column]) {
                self.block.add(Some(row), Some(column), value);
            } else if value != 0.0 {
                self.complete = false;
            }
        }
    }
}
