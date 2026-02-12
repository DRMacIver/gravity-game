use glam::DVec2;

/// A line segment in world coordinates representing part of a contour.
#[derive(Clone, Debug)]
pub struct ContourSegment {
    pub start: DVec2,
    pub end: DVec2,
}

/// Interpolate between two grid corner values to find where `level` crosses.
/// Returns a fraction in `[0, 1]` along the edge from `a` to `b`.
fn lerp_fraction(a: f64, b: f64, level: f64) -> f64 {
    let denom = b - a;
    if denom.abs() < f64::EPSILON {
        return 0.5;
    }
    ((level - a) / denom).clamp(0.0, 1.0)
}

/// Extract contour segments at a given `level` from a pre-computed potential
/// grid using marching squares.
///
/// - `potentials`: row-major grid of size `(ny + 1) * (nx + 1)`
/// - `nx`, `ny`: number of cells (grid has `nx+1` columns, `ny+1` rows)
/// - `origin`: world coordinate of the bottom-left corner of the grid
/// - `cell_size`: spacing between grid points in world units
pub fn extract_contour(
    potentials: &[f64],
    nx: usize,
    ny: usize,
    origin: DVec2,
    cell_size: f64,
    level: f64,
) -> Vec<ContourSegment> {
    let mut segments = Vec::new();
    let cols = nx + 1;

    for row in 0..ny {
        for col in 0..nx {
            // Four corners: bottom-left, bottom-right, top-right, top-left
            let bl = potentials[row * cols + col];
            let br = potentials[row * cols + col + 1];
            let tr = potentials[(row + 1) * cols + col + 1];
            let tl = potentials[(row + 1) * cols + col];

            // Marching squares case index (4-bit)
            let case = u8::from(bl > level)
                | (u8::from(br > level) << 1)
                | (u8::from(tr > level) << 2)
                | (u8::from(tl > level) << 3);

            if case == 0 || case == 15 {
                continue;
            }

            // Corner world positions
            let x0 = (col as f64).mul_add(cell_size, origin.x);
            let y0 = (row as f64).mul_add(cell_size, origin.y);
            let x1 = x0 + cell_size;
            let y1 = y0 + cell_size;

            // Edge midpoints via linear interpolation
            let bottom = DVec2::new(lerp_fraction(bl, br, level).mul_add(cell_size, x0), y0);
            let right = DVec2::new(x1, lerp_fraction(br, tr, level).mul_add(cell_size, y0));
            let top = DVec2::new(lerp_fraction(tl, tr, level).mul_add(cell_size, x0), y1);
            let left = DVec2::new(x0, lerp_fraction(bl, tl, level).mul_add(cell_size, y0));

            // Emit segments based on case
            match case {
                1 | 14 => segments.push(ContourSegment { start: bottom, end: left }),
                2 | 13 => segments.push(ContourSegment { start: right, end: bottom }),
                3 | 12 => segments.push(ContourSegment { start: right, end: left }),
                4 | 11 => segments.push(ContourSegment { start: top, end: right }),
                5 => {
                    // Saddle: use center average to disambiguate
                    let center = (bl + br + tr + tl) / 4.0;
                    if center > level {
                        segments.push(ContourSegment { start: bottom, end: right });
                        segments.push(ContourSegment { start: top, end: left });
                    } else {
                        segments.push(ContourSegment { start: bottom, end: left });
                        segments.push(ContourSegment { start: top, end: right });
                    }
                }
                6 | 9 => segments.push(ContourSegment { start: top, end: bottom }),
                7 | 8 => segments.push(ContourSegment { start: top, end: left }),
                10 => {
                    // Saddle: opposite corners
                    let center = (bl + br + tr + tl) / 4.0;
                    if center > level {
                        segments.push(ContourSegment { start: top, end: left });
                        segments.push(ContourSegment { start: bottom, end: right });
                    } else {
                        segments.push(ContourSegment { start: top, end: right });
                        segments.push(ContourSegment { start: bottom, end: left });
                    }
                }
                _ => unreachable!(),
            }
        }
    }
    segments
}

/// Evaluate a potential field on a grid and extract contour lines at multiple levels.
///
/// - `potential_fn`: evaluates gravitational potential at a world position
/// - `viewport_min`, `viewport_max`: world-space bounding box
/// - `levels`: iso-values to extract
/// - `nx`, `ny`: grid resolution (cells)
///
/// Returns `(level, segments)` pairs for each level that produced segments.
pub fn compute_contours(
    potential_fn: &dyn Fn(DVec2) -> f64,
    viewport_min: DVec2,
    viewport_max: DVec2,
    levels: &[f64],
    nx: usize,
    ny: usize,
) -> Vec<(f64, Vec<ContourSegment>)> {
    let size = viewport_max - viewport_min;
    let cell_w = size.x / nx as f64;
    let cell_h = size.y / ny as f64;

    let cols = nx + 1;
    let rows = ny + 1;
    let mut potentials = vec![0.0; cols * rows];
    for row in 0..rows {
        for col in 0..cols {
            let pos = DVec2::new(
                (col as f64).mul_add(cell_w, viewport_min.x),
                (row as f64).mul_add(cell_h, viewport_min.y),
            );
            potentials[row * cols + col] = potential_fn(pos);
        }
    }

    let mut result = Vec::new();
    for &level in levels {
        let segs = extract_contour(&potentials, nx, ny, viewport_min, cell_w, level);
        if !segs.is_empty() {
            result.push((level, segs));
        }
    }
    result
}

/// Choose iso-potential levels for equipotential line rendering.
///
/// Given the ship's potential and a set of sample potentials from the
/// viewport, computes evenly-spaced levels centered so the ship's
/// potential falls between two adjacent lines.
pub fn equipotential_levels(ship_phi: f64, phi_samples: &[f64], num_levels: usize) -> Vec<f64> {
    let mut phi_min = f64::MAX;
    let mut phi_max = f64::MIN;
    for &phi in phi_samples {
        if phi < phi_min {
            phi_min = phi;
        }
        if phi > phi_max {
            phi_max = phi;
        }
    }
    // Include ship potential in range
    if ship_phi < phi_min {
        phi_min = ship_phi;
    }
    if ship_phi > phi_max {
        phi_max = ship_phi;
    }

    let range = phi_max - phi_min;
    let spacing = range / num_levels as f64;
    if spacing < f64::EPSILON {
        return Vec::new();
    }

    // Offset so ship_phi sits at half-spacing between two levels
    let remainder = (ship_phi / spacing).floor().mul_add(-spacing, ship_phi);
    let base = (-0.5_f64).mul_add(spacing, remainder);

    let mut levels = Vec::new();
    let start = base + phi_min;
    let n = ((phi_max - start) / spacing).ceil() as u32 + 1;
    for i in 0..n {
        let level = f64::from(i).mul_add(spacing, start);
        if level > phi_max {
            break;
        }
        // Skip level very close to ship potential (avoid clutter)
        if (level - ship_phi).abs() > spacing * 0.1 {
            levels.push(level);
        }
    }
    levels
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Uniform field — no contours at any non-matching level.
    #[test]
    fn uniform_field_no_contours() {
        let potentials = vec![-1.0; 6 * 5]; // 5x4 cells, 6x5 nodes
        let segs = extract_contour(&potentials, 5, 4, DVec2::ZERO, 1.0, -0.5);
        assert!(segs.is_empty());
    }

    /// All corners above level — case 15, no contours.
    #[test]
    fn all_above_no_contours() {
        let potentials = vec![10.0; 4]; // 1x1 cell, 2x2 nodes
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 5.0);
        assert!(segs.is_empty());
    }

    /// All corners below level — case 0, no contours.
    #[test]
    fn all_below_no_contours() {
        let potentials = vec![-10.0; 4]; // 1x1 cell
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, -5.0);
        assert!(segs.is_empty());
    }

    /// Case 1: only bottom-left above level.
    #[test]
    fn case_1_bottom_left_above() {
        // 2x2 grid (1x1 cell): bl=1, br=-1, tr=-1, tl=-1
        let potentials = vec![1.0, -1.0, -1.0, -1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 1);
    }

    /// Case 2: only bottom-right above level.
    #[test]
    fn case_2_bottom_right_above() {
        let potentials = vec![-1.0, 1.0, -1.0, -1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 1);
    }

    /// Case 3: bottom-left and bottom-right above.
    #[test]
    fn case_3_bottom_above() {
        let potentials = vec![1.0, 1.0, -1.0, -1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 1);
    }

    /// Case 4: only top-right above.
    /// Memory layout [bl, br, tl, tr]; case = bit0:bl|bit1:br|bit2:tr|bit3:tl
    #[test]
    fn case_4_top_right_above() {
        // tr=1, rest=-1 → case 4
        let potentials = vec![-1.0, -1.0, -1.0, 1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 1);
    }

    /// Case 5: saddle — bottom-left and top-right above (center below).
    #[test]
    fn case_5_saddle() {
        // bl=1, tr=1, br=-1, tl=-1 → case 1|4 = 5; center = 0 → else branch
        let potentials = vec![1.0, -1.0, -1.0, 1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 2);
    }

    /// Case 5 saddle: center above level takes if-branch.
    #[test]
    fn case_5_saddle_center_above() {
        // bl=2, br=-0.1, tl=-0.1, tr=2 → center = 0.95 > 0
        let potentials = vec![2.0, -0.1, -0.1, 2.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 2);
    }

    /// Case 6: bottom-right and top-right above.
    #[test]
    fn case_6_right_above() {
        // br=1, tr=1 → case 2|4 = 6
        let potentials = vec![-1.0, 1.0, -1.0, 1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 1);
    }

    /// Case 7: all except top-left above (bl+br+tr).
    #[test]
    fn case_7_all_except_tl() {
        // bl=1, br=1, tl=-1, tr=1 → case 1|2|4 = 7
        let potentials = vec![1.0, 1.0, -1.0, 1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 1);
    }

    /// Case 8: only top-left above.
    #[test]
    fn case_8_top_left_above() {
        // tl=1 → case 8
        let potentials = vec![-1.0, -1.0, 1.0, -1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 1);
    }

    /// Case 9: bottom-left and top-left above.
    #[test]
    fn case_9_left_above() {
        // bl=1, tl=1 → case 1|8 = 9
        let potentials = vec![1.0, -1.0, 1.0, -1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 1);
    }

    /// Case 10: saddle — bottom-right and top-left above.
    #[test]
    fn case_10_saddle() {
        // br=1, tl=1 → case 2|8 = 10; center = 0 → else branch
        let potentials = vec![-1.0, 1.0, 1.0, -1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 2);
    }

    /// Case 10 saddle: center above level takes if-branch.
    #[test]
    fn case_10_saddle_center_above() {
        // br=2, tl=2, bl=-0.1, tr=-0.1 → center = 0.95 > 0
        let potentials = vec![-0.1, 2.0, 2.0, -0.1];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 2);
    }

    /// Case 11: bl+br+tl above.
    #[test]
    fn case_11_all_except_tr() {
        // bl=1, br=1, tl=1, tr=-1 → case 1|2|8 = 11
        let potentials = vec![1.0, 1.0, 1.0, -1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 1);
    }

    /// Case 12: tl+tr above.
    #[test]
    fn case_12_top_above() {
        // tl=1, tr=1 → case 4|8 = 12
        let potentials = vec![-1.0, -1.0, 1.0, 1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 1);
    }

    /// Case 13: bl+tl+tr above.
    #[test]
    fn case_13_all_except_br() {
        // bl=1, tl=1, tr=1 → case 1|4|8 = 13
        let potentials = vec![1.0, -1.0, 1.0, 1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 1);
    }

    /// Case 14: br+tr+tl above.
    #[test]
    fn case_14_all_except_bl() {
        // br=1, tl=1, tr=1 → case 2|4|8 = 14
        let potentials = vec![-1.0, 1.0, 1.0, 1.0];
        let segs = extract_contour(&potentials, 1, 1, DVec2::ZERO, 1.0, 0.0);
        assert_eq!(segs.len(), 1);
    }

    /// Single body creates roughly circular contours.
    #[test]
    fn single_body_circular_contours() {
        use crate::orbit::G;
        let star_mass = 2e30;
        let potential_fn = |pos: DVec2| {
            let dist = pos.length().max(1e9);
            -G * star_mass / dist
        };
        let extent = 5e11;
        let result = compute_contours(
            &potential_fn,
            DVec2::new(-extent, -extent),
            DVec2::new(extent, extent),
            &[-2e8, -1e8, -5e7],
            40,
            40,
        );
        assert!(!result.is_empty());
        // Each level should produce segments
        for (_, segs) in &result {
            assert!(!segs.is_empty());
        }
    }

    /// Multiple levels produce separate contour sets.
    #[test]
    fn multi_level_output() {
        // Linear ramp: potential = x
        let potential_fn = |pos: DVec2| pos.x;
        let result = compute_contours(
            &potential_fn,
            DVec2::new(0.0, 0.0),
            DVec2::new(10.0, 10.0),
            &[2.5, 5.0, 7.5],
            20,
            20,
        );
        assert_eq!(result.len(), 3);
    }

    /// Levels outside the field range produce no contours.
    #[test]
    fn levels_outside_range() {
        let potential_fn = |_pos: DVec2| -1.0;
        let result = compute_contours(
            &potential_fn,
            DVec2::new(0.0, 0.0),
            DVec2::new(1.0, 1.0),
            &[0.0, 1.0],
            10,
            10,
        );
        assert!(result.is_empty());
    }

    /// `lerp_fraction` handles equal values.
    #[test]
    fn lerp_fraction_equal_values() {
        assert!((lerp_fraction(1.0, 1.0, 1.0) - 0.5).abs() < f64::EPSILON);
    }

    /// `lerp_fraction` handles normal interpolation.
    #[test]
    fn lerp_fraction_normal() {
        assert!((lerp_fraction(0.0, 1.0, 0.5) - 0.5).abs() < f64::EPSILON);
        assert!((lerp_fraction(0.0, 1.0, 0.0)).abs() < f64::EPSILON);
        assert!((lerp_fraction(0.0, 1.0, 1.0) - 1.0).abs() < f64::EPSILON);
    }

    /// Equipotential levels with a normal spread.
    #[test]
    fn equip_levels_normal() {
        let samples = vec![-10.0, -5.0, -2.0, -1.0];
        let levels = equipotential_levels(-3.0, &samples, 12);
        assert!(!levels.is_empty());
        // Ship potential (-3) should fall between two adjacent levels
        let mut below = f64::NEG_INFINITY;
        let mut above = f64::INFINITY;
        for &l in &levels {
            if l < -3.0 && l > below {
                below = l;
            }
            if l > -3.0 && l < above {
                above = l;
            }
        }
        assert!(below < -3.0);
        assert!(above > -3.0);
    }

    /// Equipotential levels when ship is the max potential.
    #[test]
    fn equip_levels_ship_is_max() {
        // All samples below ship → ship_phi becomes phi_max
        let samples = vec![-100.0, -50.0, -20.0];
        let levels = equipotential_levels(-5.0, &samples, 10);
        assert!(!levels.is_empty());
    }

    /// Equipotential levels with uniform samples → no levels.
    #[test]
    fn equip_levels_uniform_returns_empty() {
        let samples = vec![-5.0, -5.0, -5.0];
        let levels = equipotential_levels(-5.0, &samples, 10);
        assert!(levels.is_empty());
    }

    /// Equipotential levels with empty samples uses ship only → no range.
    #[test]
    fn equip_levels_empty_samples() {
        let levels = equipotential_levels(-5.0, &[], 10);
        assert!(levels.is_empty());
    }
}
