use super::{DENSE_KERNEL_MIN_SIZE, LuKernel, Matrix};
use proptest::prelude::*;

fn scaled_system() -> impl Strategy<Value = Vec<(i8, i8, i8, i8)>> {
    prop_oneof![
        Just(DENSE_KERNEL_MIN_SIZE - 1),
        Just(DENSE_KERNEL_MIN_SIZE),
        4..=40usize,
    ]
    .prop_flat_map(|size| {
        prop::collection::vec((-8_i8..=8, -8_i8..=8, -20_i8..=20, -16_i8..=16), size)
    })
}

proptest! {
    #[test]
    fn lu_recovers_manufactured_solutions_after_row_permutation_and_scaling(
        rows in scaled_system(),
        permutation in any::<usize>(),
        independent_blocks in any::<bool>(),
    ) {
        let size = rows.len();
        let shift = 1 + permutation % (size - 1);
        let expected: Vec<_> = rows.iter().map(|&(_, _, _, x)| f64::from(x)).collect();
        // A cyclic tridiagonal system is nonsingular by strict diagonal
        // dominance. Move every diagonal off its original row before factoring.
        // Independent four-column blocks bound fill regardless of pivot order.
        let equation = |row: usize| {
            let center = (row + shift) % size;
            let (left, right, exponent, _) = rows[center];
            let left = if independent_blocks && center.is_multiple_of(4) { 0 } else { left };
            let right = if independent_blocks && (center % 4 == 3 || center + 1 == size) { 0 } else { right };
            let (left, right) = (f64::from(left), f64::from(right));
            let scale = 2.0_f64.powi(i32::from(exponent));
            let diagonal = 1.0 + left.abs() + right.abs();
            [
                ((center + size - 1) % size, left * scale),
                (center, diagonal * scale),
                ((center + 1) % size, right * scale),
            ]
        };
        let matrix = Matrix::from_fn(size, |row, column| {
            equation(row).into_iter()
                .find_map(|(index, value)| (index == column).then_some(value))
                .unwrap_or(0.0)
        });
        for cached in [false, true] {
            let mut factor = if cached { matrix.factor_cached() } else { matrix.factor() }
                .ok_or_else(|| TestCaseError::fail("strictly diagonally dominant system was rejected"))?;
            if size < DENSE_KERNEL_MIN_SIZE {
                prop_assert!(matches!(factor.kernel, LuKernel::Portable { .. }), "expected a portable factor");
            } else if cached && independent_blocks {
                prop_assert!(matches!(factor.kernel, LuKernel::Sparse(_)));
            } else if !cached {
                #[cfg(target_os = "macos")]
                prop_assert!(matches!(factor.kernel, LuKernel::Accelerate(_)));
            }

            let mut solution = vec![0.0; size];
            let mut correction = vec![0.0; size];
            // The factor must also handle a new RHS without stale pivot or scale state.
            for sign in [1.0, -1.0] {
                let rhs: Vec<_> = (0..size).map(|row| equation(row).into_iter()
                    .map(|(column, coefficient)| coefficient * expected[column] * sign)
                    .sum()).collect();
                solution.copy_from_slice(&rhs);
                prop_assert!(factor.solve_in_place(&mut solution));
                for (column, (&value, &expected)) in solution.iter().zip(&expected).enumerate() {
                    prop_assert!((value - sign * expected).abs() <= 1e-10,
                        "column {}: {} vs {}", column, value, sign * expected);
                }

                // The certificate uses componentwise backward error, which can
                // reject a tiny error in a row with an exact zero RHS and zero terms.
                let mut candidate: Vec<_> = expected.iter().map(|&value| sign * value).collect();
                prop_assert!(factor.check_residual(&matrix, &rhs, &candidate, &mut correction));
                candidate[shift] += 0.25;
                prop_assert!(!factor.check_residual(&matrix, &rhs, &candidate, &mut correction));
            }
        }
    }

    #[test]
    fn factorization_rejects_a_duplicate_equation_without_a_zero_row(
        size in prop_oneof![4..12usize, Just(DENSE_KERNEL_MIN_SIZE)],
        row_index in any::<usize>(),
        other_index in any::<usize>(),
    ) {
        let repeated = row_index % size;
        let overwritten = (repeated + 1 + other_index % (size - 1)) % size;
        let matrix = Matrix::from_fn(size, |row, column| {
            let row = if row == overwritten { repeated } else { row };
            if row == column { 4.0 } else if column == (row + 1) % size { -1.0 } else { 0.0 }
        });
        prop_assert!(matrix.factor().is_none());
        prop_assert!(matrix.factor_cached().is_none());
    }
}
