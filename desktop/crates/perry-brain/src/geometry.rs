//! Core Graphics value types with their Darwin semantics.

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CgPoint {
    pub x: f64,
    pub y: f64,
}

impl CgPoint {
    pub const ZERO: CgPoint = CgPoint { x: 0.0, y: 0.0 };

    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CgSize {
    pub width: f64,
    pub height: f64,
}

impl CgSize {
    pub const fn new(width: f64, height: f64) -> Self {
        Self { width, height }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CgVector {
    pub dx: f64,
    pub dy: f64,
}

impl CgVector {
    pub const fn new(dx: f64, dy: f64) -> Self {
        Self { dx, dy }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CgRect {
    pub origin: CgPoint,
    pub size: CgSize,
}

impl CgRect {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { origin: CgPoint { x, y }, size: CgSize { width, height } }
    }

    pub fn min_x(&self) -> f64 {
        self.origin.x.min(self.origin.x + self.size.width)
    }

    pub fn min_y(&self) -> f64 {
        self.origin.y.min(self.origin.y + self.size.height)
    }

    pub fn max_x(&self) -> f64 {
        self.origin.x.max(self.origin.x + self.size.width)
    }

    pub fn max_y(&self) -> f64 {
        self.origin.y.max(self.origin.y + self.size.height)
    }

    /// `CGRect.width`: always non-negative.
    pub fn width(&self) -> f64 {
        self.size.width.abs()
    }

    pub fn height(&self) -> f64 {
        self.size.height.abs()
    }

    /// `CGRectContainsPoint`: minimum edges inclusive, maximum edges exclusive.
    pub fn contains(&self, point: CgPoint) -> bool {
        point.x >= self.min_x() && point.x < self.max_x() && point.y >= self.min_y() && point.y < self.max_y()
    }

    /// `CGRect.integral`.
    pub fn integral(&self) -> CgRect {
        let (x, y) = (self.min_x().floor(), self.min_y().floor());
        CgRect::new(x, y, self.max_x().ceil() - x, self.max_y().ceil() - y)
    }
}
