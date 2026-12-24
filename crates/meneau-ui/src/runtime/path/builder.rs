//! Incremental [`PathBuilder`] and analytical curve bounding-box evaluation.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

use meneau_core::{Point, Rect};

use super::{MAX_PATH_COMMANDS, Path, PathError, PathVerb, canonical_f32, canonical_point};

/// Incremental builder for constructing an immutable [`Path`].
///
/// Coordinates use logical window pixels (`+X` right, `+Y` down). Call
/// [`PathBuilder::build`] for non-panicking construction that safely drops
/// malformed subpaths, or [`PathBuilder::try_build`] for strict validation.
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct PathBuilder {
    commands: Vec<PathVerb>,
    first_error: Option<PathError>,
    subpath_start_index: Option<usize>,
    subpath_origin: Option<Point>,
    current_point: Option<Point>,
    subpath_has_segments: bool,
    poisoned_subpath: bool,
    budget_exceeded: bool,
}

impl PathBuilder {
    /// Creates an empty path builder.
    pub fn new() -> Self {
        Self::default()
    }

    fn record_error(&mut self, err: PathError) {
        if self.first_error.is_none() {
            self.first_error = Some(err);
        }
    }

    fn rollback_current_subpath(&mut self) {
        if let Some(start) = self.subpath_start_index.take() {
            self.commands.truncate(start);
        }
        self.subpath_origin = None;
        self.current_point = None;
        self.subpath_has_segments = false;
    }

    fn poison_current_subpath(&mut self, err: PathError) {
        self.record_error(err);
        self.rollback_current_subpath();
        self.poisoned_subpath = true;
    }

    fn finish_open_subpath(&mut self) {
        if let Some(start) = self.subpath_start_index
            && !self.subpath_has_segments
        {
            self.commands.truncate(start);
        }
        self.subpath_start_index = None;
        self.subpath_origin = None;
        self.current_point = None;
        self.subpath_has_segments = false;
    }

    fn reserve_commands(&mut self, count: usize) -> bool {
        if self.budget_exceeded {
            return false;
        }
        let next_len = self.commands.len().checked_add(count);
        match next_len {
            Some(len) if len <= MAX_PATH_COMMANDS => true,
            _ => {
                self.budget_exceeded = true;
                self.poison_current_subpath(PathError::TooManyCommands {
                    limit: MAX_PATH_COMMANDS,
                });
                false
            }
        }
    }

    /// Starts a new subpath at `point`.
    pub fn move_to(&mut self, point: Point) -> &mut Self {
        self.finish_open_subpath();
        if !point_is_finite(point) {
            self.poison_current_subpath(PathError::NonFiniteValue);
            return self;
        }
        self.poisoned_subpath = false;
        if !self.reserve_commands(1) {
            return self;
        }
        let p = canonical_point(point);
        self.subpath_start_index = Some(self.commands.len());
        self.subpath_origin = Some(p);
        self.current_point = Some(p);
        self.subpath_has_segments = false;
        self.commands.push(PathVerb::MoveTo(p));
        self
    }

    /// Appends a straight line segment from the current point to `point`.
    pub fn line_to(&mut self, point: Point) -> &mut Self {
        if self.poisoned_subpath || self.budget_exceeded {
            if !point_is_finite(point) {
                self.record_error(PathError::NonFiniteValue);
            }
            return self;
        }
        if !point_is_finite(point) {
            self.poison_current_subpath(PathError::NonFiniteValue);
            return self;
        }
        if self.current_point.is_none() {
            self.record_error(PathError::InvalidContour);
            return self;
        }
        if !self.reserve_commands(1) {
            return self;
        }
        let p = canonical_point(point);
        self.commands.push(PathVerb::LineTo(p));
        self.current_point = Some(p);
        self.subpath_has_segments = true;
        self
    }

    /// Appends a quadratic Bézier curve from the current point through `control` to `end`.
    pub fn quad_to(&mut self, control: Point, end: Point) -> &mut Self {
        if self.poisoned_subpath || self.budget_exceeded {
            if !point_is_finite(control) || !point_is_finite(end) {
                self.record_error(PathError::NonFiniteValue);
            }
            return self;
        }
        if !point_is_finite(control) || !point_is_finite(end) {
            self.poison_current_subpath(PathError::NonFiniteValue);
            return self;
        }
        if self.current_point.is_none() {
            self.record_error(PathError::InvalidContour);
            return self;
        }
        if !self.reserve_commands(1) {
            return self;
        }
        let c = canonical_point(control);
        let e = canonical_point(end);
        self.commands.push(PathVerb::QuadTo(c, e));
        self.current_point = Some(e);
        self.subpath_has_segments = true;
        self
    }

    /// Appends a cubic Bézier curve from the current point through `control1` and `control2` to `end`.
    pub fn cubic_to(&mut self, control1: Point, control2: Point, end: Point) -> &mut Self {
        if self.poisoned_subpath || self.budget_exceeded {
            if !point_is_finite(control1) || !point_is_finite(control2) || !point_is_finite(end) {
                self.record_error(PathError::NonFiniteValue);
            }
            return self;
        }
        if !point_is_finite(control1) || !point_is_finite(control2) || !point_is_finite(end) {
            self.poison_current_subpath(PathError::NonFiniteValue);
            return self;
        }
        if self.current_point.is_none() {
            self.record_error(PathError::InvalidContour);
            return self;
        }
        if !self.reserve_commands(1) {
            return self;
        }
        let c1 = canonical_point(control1);
        let c2 = canonical_point(control2);
        let e = canonical_point(end);
        self.commands.push(PathVerb::CubicTo(c1, c2, e));
        self.current_point = Some(e);
        self.subpath_has_segments = true;
        self
    }

    /// Appends a circular arc centered at `center` with `radius` (in logical pixels),
    /// starting at `start_radians` and sweeping by `sweep_radians`.
    ///
    /// In screen coordinates (`+X` right, `+Y` down), `0` radians points right (`+X`)
    /// and a positive `sweep_radians` sweeps clockwise. Segment subdivision is bounded.
    pub fn arc(
        &mut self,
        center: Point,
        radius: f32,
        start_radians: f32,
        sweep_radians: f32,
    ) -> &mut Self {
        if !point_is_finite(center)
            || !radius.is_finite()
            || !start_radians.is_finite()
            || !sweep_radians.is_finite()
        {
            self.poison_current_subpath(PathError::NonFiniteValue);
            return self;
        }
        if radius < 0.0 {
            self.poison_current_subpath(PathError::NegativeRadius);
            return self;
        }
        if self.budget_exceeded {
            return self;
        }
        // If there is no active subpath, `arc` starts a new subpath cleanly even after a
        // previously poisoned subpath. If currently inside a poisoned subpath, keep ignoring.
        if self.poisoned_subpath && self.subpath_start_index.is_some() {
            return self;
        }
        self.poisoned_subpath = false;

        let clamped_sweep = sweep_radians.clamp(-TAU, TAU);
        // Normalize start angle modulo TAU so huge finite angles (e.g. 1e6 rad) preserve precision.
        let start = start_radians.rem_euclid(TAU).clamp(0.0, TAU);
        let start_pt = arc_point(center, radius, start);

        if radius == 0.0 || clamped_sweep.abs() <= 1e-7 {
            if let Some(curr) = self.current_point {
                if !points_nearly_equal(curr, start_pt) {
                    self.line_to(start_pt);
                }
            } else {
                self.move_to(start_pt);
            }
            return self;
        }

        let angles = split_arc_angles(start, clamped_sweep);
        let cubics_needed = angles.len().saturating_sub(1);
        let connect_needed = 1usize;
        if !self.reserve_commands(connect_needed + cubics_needed) {
            return self;
        }

        if let Some(curr) = self.current_point {
            if !points_nearly_equal(curr, start_pt) {
                self.commands.push(PathVerb::LineTo(start_pt));
                self.current_point = Some(start_pt);
                self.subpath_has_segments = true;
            }
        } else {
            self.subpath_start_index = Some(self.commands.len());
            self.subpath_origin = Some(start_pt);
            self.current_point = Some(start_pt);
            self.subpath_has_segments = false;
            self.commands.push(PathVerb::MoveTo(start_pt));
        }

        for pair in angles.windows(2) {
            let a0 = pair[0];
            let a1 = pair[1];
            let (c1, c2, end) = cubic_arc_segment(center, radius, a0, a1);
            if !point_is_finite(c1) || !point_is_finite(c2) || !point_is_finite(end) {
                self.poison_current_subpath(PathError::NonFiniteValue);
                return self;
            }
            self.commands.push(PathVerb::CubicTo(c1, c2, end));
            self.current_point = Some(end);
            self.subpath_has_segments = true;
        }
        self
    }

    /// Appends an axis-aligned closed rectangle subpath.
    pub fn rect(&mut self, rect: Rect) -> &mut Self {
        self.finish_open_subpath();
        if !rect.x.is_finite()
            || !rect.y.is_finite()
            || !rect.width.is_finite()
            || !rect.height.is_finite()
        {
            self.record_error(PathError::NonFiniteValue);
            self.poisoned_subpath = false;
            return self;
        }
        if rect.width < 0.0 || rect.height < 0.0 {
            self.record_error(PathError::InvalidContour);
            self.poisoned_subpath = false;
            return self;
        }
        let right = rect.x + rect.width;
        let bottom = rect.y + rect.height;
        if !right.is_finite() || !bottom.is_finite() {
            self.record_error(PathError::NonFiniteValue);
            self.poisoned_subpath = false;
            return self;
        }
        self.poisoned_subpath = false;
        if rect.width == 0.0 && rect.height == 0.0 {
            return self;
        }
        if !self.reserve_commands(5) {
            return self;
        }
        let tl = canonical_point(Point::new(rect.x, rect.y));
        let tr = canonical_point(Point::new(right, rect.y));
        let br = canonical_point(Point::new(right, bottom));
        let bl = canonical_point(Point::new(rect.x, bottom));
        self.commands.push(PathVerb::MoveTo(tl));
        self.commands.push(PathVerb::LineTo(tr));
        self.commands.push(PathVerb::LineTo(br));
        self.commands.push(PathVerb::LineTo(bl));
        self.commands.push(PathVerb::Close);
        self
    }

    /// Appends a closed circular subpath centered at `center` with `radius`.
    pub fn circle(&mut self, center: Point, radius: f32) -> &mut Self {
        self.finish_open_subpath();
        if !point_is_finite(center) || !radius.is_finite() {
            self.record_error(PathError::NonFiniteValue);
            self.poisoned_subpath = false;
            return self;
        }
        if radius < 0.0 {
            self.record_error(PathError::NegativeRadius);
            self.poisoned_subpath = false;
            return self;
        }
        self.poisoned_subpath = false;
        if radius == 0.0 {
            return self;
        }
        // Check extreme finite overflow like center.x + radius == INF.
        let right = center.x + radius;
        let left = center.x - radius;
        let bottom = center.y + radius;
        let top = center.y - radius;
        if !right.is_finite() || !left.is_finite() || !bottom.is_finite() || !top.is_finite() {
            self.record_error(PathError::NonFiniteValue);
            return self;
        }
        if !self.reserve_commands(10) {
            return self;
        }
        // 8 octants of PI/4 radians hitting all 4 cardinal extrema exactly.
        let start = canonical_point(Point::new(right, center.y));
        self.commands.push(PathVerb::MoveTo(start));
        let mut prev_angle = 0.0f32;
        for step in 1..=8 {
            let next_angle = if step == 8 {
                TAU
            } else {
                (step as f32) * FRAC_PI_4
            };
            let (c1, c2, end) = if step == 8 {
                let (c1, c2, _) = cubic_arc_segment(center, radius, prev_angle, next_angle);
                (c1, c2, start)
            } else if step == 2 {
                let (c1, c2, _) = cubic_arc_segment(center, radius, prev_angle, next_angle);
                (c1, c2, canonical_point(Point::new(center.x, bottom)))
            } else if step == 4 {
                let (c1, c2, _) = cubic_arc_segment(center, radius, prev_angle, next_angle);
                (c1, c2, canonical_point(Point::new(left, center.y)))
            } else if step == 6 {
                let (c1, c2, _) = cubic_arc_segment(center, radius, prev_angle, next_angle);
                (c1, c2, canonical_point(Point::new(center.x, top)))
            } else {
                cubic_arc_segment(center, radius, prev_angle, next_angle)
            };
            self.commands.push(PathVerb::CubicTo(c1, c2, end));
            prev_angle = next_angle;
        }
        self.commands.push(PathVerb::Close);
        self
    }

    /// Closes the active subpath by connecting back to its initial [`PathBuilder::move_to`] point.
    pub fn close(&mut self) -> &mut Self {
        if self.poisoned_subpath || self.budget_exceeded {
            return self;
        }
        if self.subpath_start_index.is_none() {
            // Allow idempotent `close()` immediately after closing a contour,
            // while flagging `close()` on a completely empty builder or before any contour.
            if !matches!(self.commands.last(), Some(PathVerb::Close)) {
                self.record_error(PathError::InvalidContour);
            }
            return self;
        }
        if !self.subpath_has_segments {
            // `move_to(p)` immediately followed by `close()` has no drawable geometry.
            self.finish_open_subpath();
            return self;
        }
        if !self.reserve_commands(1) {
            return self;
        }
        self.commands.push(PathVerb::Close);
        self.subpath_start_index = None;
        self.subpath_origin = None;
        self.current_point = None;
        self.subpath_has_segments = false;
        self
    }

    /// Builds an immutable [`Path`], gracefully dropping any malformed or non-finite subpaths
    /// without panicking.
    pub fn build(mut self) -> Path {
        self.finish_open_subpath();
        let bounds = compute_bounds(&self.commands);
        Path::from_parts(self.commands.into_boxed_slice(), bounds)
    }

    /// Strictly validates and builds an immutable [`Path`], returning the first [`PathError`]
    /// encountered during construction if any command was invalid.
    pub fn try_build(mut self) -> Result<Path, PathError> {
        if let Some(err) = self.first_error {
            return Err(err);
        }
        self.finish_open_subpath();
        let bounds = compute_bounds(&self.commands);
        Ok(Path::from_parts(self.commands.into_boxed_slice(), bounds))
    }
}

#[inline]
fn point_is_finite(p: Point) -> bool {
    p.x.is_finite() && p.y.is_finite()
}

#[inline]
fn points_nearly_equal(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= 1e-5 && (a.y - b.y).abs() <= 1e-5
}

#[inline]
fn arc_point(center: Point, radius: f32, angle: f32) -> Point {
    let (sin, cos) = angle.sin_cos();
    canonical_point(Point::new(center.x + radius * cos, center.y + radius * sin))
}

/// Splits `[start, start + sweep]` into at most 9 monotonic angle knots (`<= 8` cubic segments),
/// hitting every cardinal multiple of `PI / 2` crossed by the sweep so axis-aligned extrema are exact.
fn split_arc_angles(start: f32, sweep: f32) -> Vec<f32> {
    let end = start + sweep;
    let mut knots = Vec::with_capacity(10);
    knots.push(start);

    // Collect cardinal multiples of FRAC_PI_2 strictly inside the sweep interval.
    let (lo, hi) = if sweep >= 0.0 {
        (start, end)
    } else {
        (end, start)
    };
    let first_k = (lo / FRAC_PI_2).floor() as i32;
    let last_k = (hi / FRAC_PI_2).ceil() as i32;
    let mut cardinals = Vec::with_capacity(6);
    for k in first_k..=last_k {
        let angle = (k as f32) * FRAC_PI_2;
        if angle > lo + 1e-5 && angle < hi - 1e-5 {
            cardinals.push(angle);
        }
    }
    if sweep < 0.0 {
        cardinals.reverse();
    }

    let mut targets = cardinals;
    targets.push(end);

    let mut prev = start;
    for target in targets {
        let delta = target - prev;
        let sub_count = ((delta.abs() / FRAC_PI_4).ceil() as usize).clamp(1, 8);
        for i in 1..=sub_count {
            let t = (i as f32) / (sub_count as f32);
            let a = if i == sub_count {
                target
            } else {
                prev + delta * t
            };
            knots.push(a);
        }
        prev = target;
    }
    knots
}

fn cubic_arc_segment(center: Point, radius: f32, a0: f32, a1: f32) -> (Point, Point, Point) {
    let da = a1 - a0;
    let alpha = (4.0 / 3.0) * (da * 0.25).tan();
    let (sin0, cos0) = a0.sin_cos();
    let (sin1, cos1) = a1.sin_cos();
    let c1 = canonical_point(Point::new(
        center.x + radius * (cos0 - alpha * sin0),
        center.y + radius * (sin0 + alpha * cos0),
    ));
    let c2 = canonical_point(Point::new(
        center.x + radius * (cos1 + alpha * sin1),
        center.y + radius * (sin1 - alpha * cos1),
    ));
    let end = canonical_point(Point::new(
        center.x + radius * cos1,
        center.y + radius * sin1,
    ));
    (c1, c2, end)
}

#[derive(Clone, Copy)]
struct BBoxAccum {
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
    has_points: bool,
}

impl BBoxAccum {
    fn new() -> Self {
        Self {
            min_x: f64::INFINITY,
            min_y: f64::INFINITY,
            max_x: f64::NEG_INFINITY,
            max_y: f64::NEG_INFINITY,
            has_points: false,
        }
    }

    #[inline]
    fn include(&mut self, x: f64, y: f64) {
        if x.is_finite() && y.is_finite() {
            self.min_x = self.min_x.min(x);
            self.min_y = self.min_y.min(y);
            self.max_x = self.max_x.max(x);
            self.max_y = self.max_y.max(y);
            self.has_points = true;
        }
    }

    #[inline]
    fn include_point(&mut self, p: Point) {
        self.include(f64::from(p.x), f64::from(p.y));
    }

    fn finish(self) -> Option<Rect> {
        if !self.has_points {
            return None;
        }
        let x = self.min_x as f32;
        let y = self.min_y as f32;
        let w = ((self.max_x - self.min_x).max(0.0)) as f32;
        let h = ((self.max_y - self.min_y).max(0.0)) as f32;
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
            return None;
        }
        Some(Rect::new(
            canonical_f32(x),
            canonical_f32(y),
            canonical_f32(w),
            canonical_f32(h),
        ))
    }
}

/// Computes the exact analytical bounding box of `commands`, evaluating quadratic and cubic
/// Bézier interior derivative roots independently along X and Y.
pub(crate) fn compute_bounds(commands: &[PathVerb]) -> Option<Rect> {
    if commands.is_empty() {
        return None;
    }
    let mut acc = BBoxAccum::new();
    let mut subpath_start = Point::ZERO;
    let mut current = Point::ZERO;

    for &cmd in commands {
        match cmd {
            PathVerb::MoveTo(p) => {
                subpath_start = p;
                current = p;
                acc.include_point(p);
            }
            PathVerb::LineTo(p) => {
                acc.include_point(current);
                acc.include_point(p);
                current = p;
            }
            PathVerb::QuadTo(c, end) => {
                acc.include_point(current);
                acc.include_point(end);
                include_quad_extrema_1d(
                    f64::from(current.x),
                    f64::from(c.x),
                    f64::from(end.x),
                    |v| acc.include(v, f64::from(current.y)),
                );
                include_quad_extrema_1d(
                    f64::from(current.y),
                    f64::from(c.y),
                    f64::from(end.y),
                    |v| acc.include(f64::from(current.x), v),
                );
                current = end;
            }
            PathVerb::CubicTo(c1, c2, end) => {
                acc.include_point(current);
                acc.include_point(end);
                include_cubic_extrema_1d(
                    f64::from(current.x),
                    f64::from(c1.x),
                    f64::from(c2.x),
                    f64::from(end.x),
                    |v| acc.include(v, f64::from(current.y)),
                );
                include_cubic_extrema_1d(
                    f64::from(current.y),
                    f64::from(c1.y),
                    f64::from(c2.y),
                    f64::from(end.y),
                    |v| acc.include(f64::from(current.x), v),
                );
                current = end;
            }
            PathVerb::Close => {
                current = subpath_start;
            }
        }
    }

    acc.finish()
}

#[inline]
fn eval_quad_1d(p0: f64, p1: f64, p2: f64, t: f64) -> f64 {
    let mt = 1.0 - t;
    mt * mt * p0 + 2.0 * mt * t * p1 + t * t * p2
}

#[inline]
fn include_quad_extrema_1d(p0: f64, p1: f64, p2: f64, mut on_val: impl FnMut(f64)) {
    let denom = p0 - 2.0 * p1 + p2;
    if denom.abs() > 1e-12 {
        let t = (p0 - p1) / denom;
        if t > 0.0 && t < 1.0 {
            on_val(eval_quad_1d(p0, p1, p2, t));
        }
    }
}

#[inline]
fn eval_cubic_1d(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let mt = 1.0 - t;
    mt * mt * mt * p0 + 3.0 * mt * mt * t * p1 + 3.0 * mt * t * t * p2 + t * t * t * p3
}

#[inline]
fn include_cubic_extrema_1d(p0: f64, p1: f64, p2: f64, p3: f64, mut on_val: impl FnMut(f64)) {
    // B'(t) / 3 = a * t^2 + 2 * b * t + c = 0
    let a = -p0 + 3.0 * p1 - 3.0 * p2 + p3;
    let b = p0 - 2.0 * p1 + p2;
    let c = p1 - p0;

    if a.abs() <= 1e-12 {
        if b.abs() > 1e-12 {
            let t = -c / (2.0 * b);
            if t > 0.0 && t < 1.0 {
                on_val(eval_cubic_1d(p0, p1, p2, p3, t));
            }
        }
        return;
    }

    let disc = b * b - a * c;
    if disc < 0.0 {
        return;
    }
    let sqrt_disc = disc.sqrt();
    let t1 = (-b + sqrt_disc) / a;
    if t1 > 0.0 && t1 < 1.0 {
        on_val(eval_cubic_1d(p0, p1, p2, p3, t1));
    }
    let t2 = (-b - sqrt_disc) / a;
    if t2 > 0.0 && t2 < 1.0 {
        on_val(eval_cubic_1d(p0, p1, p2, p3, t2));
    }
}
