use logicraft_circuit::Signal;
use std::collections::VecDeque;
use std::ops::{Index, Range};

/// A bounded rolling history that publishes samples in chronological order.
#[derive(Default)]
pub struct TraceHistory {
    times: VecDeque<f64>,
    values: Vec<Signal>,
    width: usize,
    first: usize,
}

impl TraceHistory {
    /// Appends one row of the same width as the current capture. Capacity
    /// must be positive. Call `trim` before changing it so the ring is in
    /// chronological order when it starts filling at the new capacity.
    #[inline]
    pub fn push(
        &mut self,
        time: f64,
        capacity: usize,
        values: impl ExactSizeIterator<Item = Signal>,
    ) {
        if self.times.is_empty() {
            self.width = values.len();
        }
        debug_assert_eq!(values.len(), self.width);
        let time = self
            .times
            .back()
            .map_or(time, |&previous| time.max(previous));
        if self.times.len() == capacity {
            self.times.pop_front();
            let start = self.first * self.width;
            for (slot, value) in self.values[start..start + self.width]
                .iter_mut()
                .zip(values)
            {
                *slot = value;
            }
            self.first += 1;
            if self.first == capacity {
                self.first = 0;
            }
        } else {
            debug_assert_eq!(self.first, 0);
            if self.values.capacity() - self.values.len() < self.width {
                let remaining = (capacity - self.times.len()) * self.width;
                let growth = self.values.capacity().max(self.width).min(remaining);
                self.values.reserve_exact(growth);
            }
            self.values.extend(values);
        }
        self.times.push_back(time);
    }

    pub fn trim(&mut self, capacity: usize) {
        let excess = self.times.len().saturating_sub(capacity);
        self.values.rotate_left(self.first * self.width);
        self.first = 0;
        self.times.drain(..excess);
        self.values.drain(..excess * self.width);
        self.values.shrink_to(capacity * self.width);
        self.times.shrink_to(capacity);
    }

    /// Drops one channel from every recorded row, keeping the other
    /// channels, their order, and the timestamps. Removing the last
    /// channel empties the capture. With R rows and C channels, time is
    /// O(R × C) and extra space is O(1).
    pub fn remove_column(&mut self, column: usize) {
        if column >= self.width {
            return;
        }
        if self.width == 1 {
            *self = Self::default();
            return;
        }
        self.values.rotate_left(self.first * self.width);
        self.first = 0;
        let width = self.width;
        let mut index = 0;
        self.values.retain(|_| {
            let keep = index != column;
            index += 1;
            if index == width {
                index = 0;
            }
            keep
        });
        self.width -= 1;
    }

    pub fn snapshot(&self) -> (Vec<f64>, TraceRows) {
        let (newest, oldest) = self.values.split_at(self.first * self.width);
        let mut values = Vec::with_capacity(self.values.len());
        values.extend_from_slice(oldest);
        values.extend_from_slice(newest);
        (
            self.times.iter().copied().collect(),
            TraceRows {
                values,
                width: self.width,
                len: self.times.len(),
            },
        )
    }
}

/// A published digital capture has the same channels in every row.
#[derive(Clone, Default)]
pub struct TraceRows {
    values: Vec<Signal>,
    width: usize,
    len: usize,
}

impl TraceRows {
    pub fn push(&mut self, values: &[Signal]) {
        if self.len == 0 {
            self.width = values.len();
        }
        assert_eq!(self.width, values.len());
        self.values.extend_from_slice(values);
        self.len += 1;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub fn get(&self, row: usize) -> Option<&[Signal]> {
        if row >= self.len {
            return None;
        }
        let start = row * self.width;
        Some(&self.values[start..start + self.width])
    }

    #[inline]
    pub fn range(&self, range: Range<usize>) -> impl Iterator<Item = &[Signal]> {
        assert!(range.start <= range.end && range.end <= self.len);
        range.map(|row| &self[row])
    }

    pub fn iter(&self) -> impl Iterator<Item = &[Signal]> {
        self.range(0..self.len)
    }

    pub fn back(&self) -> Option<&[Signal]> {
        self.get(self.len.checked_sub(1)?)
    }

    pub fn remove_column(&mut self, column: usize) {
        if column >= self.width {
            return;
        }
        let mut index = 0;
        self.values.retain(|_| {
            let keep = index != column;
            index += 1;
            if index == self.width {
                index = 0;
            }
            keep
        });
        self.width -= 1;
    }
}

impl Index<usize> for TraceRows {
    type Output = [Signal];

    fn index(&self, row: usize) -> &Self::Output {
        self.get(row).expect("trace row out of bounds")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrapped_history_keeps_multichannel_rows_aligned_after_trimming() {
        let row = |index: u64| [Signal::Bits(index, 8), Signal::Z, Signal::Conflict];
        let mut history = TraceHistory::default();
        for index in 0..13 {
            history.push(index as f64, 5, row(index).into_iter());
        }
        let (times, full) = history.snapshot();
        assert_eq!(times, [8.0, 9.0, 10.0, 11.0, 12.0]);
        assert!(
            full.iter()
                .zip(8..13)
                .all(|(values, index)| values == row(index))
        );

        history.trim(3);
        history.push(11.0, 3, row(13).into_iter());
        let (times, trimmed) = history.snapshot();
        assert_eq!(times, [11.0, 12.0, 12.0]);
        assert!(
            trimmed
                .iter()
                .zip(11..14)
                .all(|(values, index)| values == row(index))
        );
        assert_eq!(full[0], row(8));
    }

    #[test]
    fn removing_the_last_channel_keeps_the_rows_addressable() {
        let mut trace = TraceRows::default();
        trace.push(&[Signal::Z]);
        trace.push(&[Signal::Conflict]);
        let original = trace.clone();
        trace.remove_column(0);
        assert_eq!(trace.len(), 2);
        assert_eq!(trace.get(1), Some(&[][..]));
        assert!(trace.get(2).is_none());
        assert_eq!(trace.range(0..2).count(), 2);
        assert_eq!(&original[1], &[Signal::Conflict]);
    }

    #[test]
    fn removing_a_history_column_keeps_other_rows_and_timestamps() {
        let row = |index: u64| [Signal::Bits(index, 8), Signal::Z, Signal::Conflict];
        let mut history = TraceHistory::default();
        for index in 0..13 {
            history.push(index as f64, 5, row(index).into_iter());
        }
        // The ring wrapped: only rows 8..13 remain, at times 8..13.
        history.remove_column(1);
        let (times, kept) = history.snapshot();
        assert_eq!(times, [8.0, 9.0, 10.0, 11.0, 12.0]);
        assert!(
            kept.iter()
                .zip(8..13)
                .all(|(values, index)| values == [Signal::Bits(index, 8), Signal::Conflict])
        );
        // An out-of-range column is a no-op.
        history.remove_column(2);
        let (_, kept) = history.snapshot();
        assert_eq!(kept.iter().count(), 5);
        // Removing the last channel empties the capture.
        history.remove_column(0);
        history.remove_column(0);
        let (times, kept) = history.snapshot();
        assert!(times.is_empty());
        assert_eq!(kept.len(), 0);
    }
}
