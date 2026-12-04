pub const GRID: i32 = 20;

/// Largest absolute coordinate supported by schematic edits and native files.
pub const MAX_COORDINATE: i64 = 10_000_000;

#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Point(pub i32, pub i32);

impl std::ops::Add for Point {
    type Output = Self;

    #[inline]
    fn add(self, other: Self) -> Self {
        Self(self.0 + other.0, self.1 + other.1)
    }
}

impl std::ops::Sub for Point {
    type Output = Self;

    #[inline]
    fn sub(self, other: Self) -> Self {
        Self(self.0 - other.0, self.1 - other.1)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wire(pub Point, pub Point);

impl Wire {
    #[inline]
    pub fn contains(self, p: Point) -> bool {
        let Point(x, y) = self.1 - self.0;
        let Point(px, py) = p - self.0;
        i64::from(x) * i64::from(py) == i64::from(y) * i64::from(px)
            && (x.min(0)..=x.max(0)).contains(&px)
            && (y.min(0)..=y.max(0)).contains(&py)
    }
}
