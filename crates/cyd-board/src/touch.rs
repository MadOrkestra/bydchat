//! Touch maths: raw XPT2046 samples in, panel coordinates out.
//!
//! No hardware here, so this is host-tested. That matters because every failure mode of
//! a resistive panel is a *math* failure: single readings that hit the rails, a wiring
//! where raw X runs along the short screen edge, or an axis that counts backwards. The
//! probe measured all three risks on this board (`docs/bringup-log.md` §3):
//!
//! * raw values reach `0x000`/`0xFFF`, i.e. invalid samples are mixed in with real ones;
//! * the axis assignment (`0xD0` = X, `0x90` = Y) is conventional, not proven;
//! * nothing said whether either axis is inverted.
//!
//! So: reject rails, take a median, and derive swap/invert from four corner taps instead
//! of assuming them.

/// Samples kept per axis per reading. Odd, so the median is a real sample.
pub const SAMPLES: usize = 5;

/// Values this close to either rail are treated as invalid, not as "a tap at the edge".
pub const RAIL_MARGIN: u16 = 40;

/// One untransformed reading pair.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Raw {
    pub x: u16,
    pub y: u16,
}

impl Raw {
    pub const fn new(x: u16, y: u16) -> Self {
        Self { x, y }
    }
}

/// Is this sample plausible as a touch position rather than a floating-ADC artefact?
pub const fn plausible(v: u16) -> bool {
    v > RAIL_MARGIN && v < (0x0FFF - RAIL_MARGIN)
}

/// Median of the plausible values in `samples`, or `None` if none survive.
///
/// Median rather than mean on purpose: one stray rail value among five real ones would
/// drag a mean by hundreds of counts, which is several centimetres of cursor travel.
pub fn median(samples: &[u16]) -> Option<u16> {
    let mut buf = [0u16; SAMPLES];
    let mut n = 0;
    for &s in samples {
        if plausible(s) && n < buf.len() {
            buf[n] = s;
            n += 1;
        }
    }
    if n == 0 {
        return None;
    }
    // Insertion sort: N is 5, and it keeps the crate free of sort assumptions.
    let mut i = 1;
    while i < n {
        let key = buf[i];
        let mut j = i;
        while j > 0 && buf[j - 1] > key {
            buf[j] = buf[j - 1];
            j -= 1;
        }
        buf[j] = key;
        i += 1;
    }
    Some(buf[n / 2])
}

/// Maps raw counts onto panel pixels. Built from four corner taps so the wiring is
/// measured rather than guessed.
///
/// The reference points are the *pixel coordinates that were tapped* (`x_at_min` etc.),
/// not the panel edges. That distinction is not pedantry: the acceptance demo aims at
/// crosshairs inset from the edges, and treating those taps as the panel edges compresses
/// the whole mapping by that inset — measured on the board on 2026-12-12 as a systematic
/// 24 px inward error at every corner, i.e. the demo failing its own tolerance test while
/// the touch controller was behaving perfectly.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Calibration {
    pub x_min: u16,
    pub x_max: u16,
    pub y_min: u16,
    pub y_max: u16,
    /// Panel x that the `x_min` / `x_max` taps were aimed at.
    pub x_at_min: u16,
    pub x_at_max: u16,
    /// Panel y that the `y_min` / `y_max` taps were aimed at.
    pub y_at_min: u16,
    pub y_at_max: u16,
    /// Raw X actually runs along the panel's short edge (the XPT2046 reports the axes
    /// the other way round on some boards).
    pub swap: bool,
    /// Raw counts *decrease* as the panel coordinate increases. Derived, and reported in
    /// the log; the mapping itself uses the anchors above and needs no flags.
    pub invert_x: bool,
    pub invert_y: bool,
}

impl Calibration {
    /// Derive a calibration from four taps, in order top-left, top-right, bottom-left,
    /// bottom-right, and the panel coordinates those four targets were drawn at.
    ///
    /// Swap is decided by where the corners actually landed: across the top edge the raw
    /// value that changes most is the one that runs horizontally in raw space. If that is
    /// the "y" sample, the wiring is swapped.
    pub fn from_targets(tl: Raw, tr: Raw, bl: Raw, _br: Raw, targets: [(u16, u16); 4]) -> Self {
        // Swap is decided from the TOP edge alone: that edge is horizontal on the glass, so
        // whichever raw axis moves most along it is the horizontal one. Summing both edges
        // (the old rule) mis-reads a panel whose vertical raw span happens to exceed its
        // horizontal span, and then the whole transform comes out rotated — measured on the
        // CYD2USB boards 2026-12-14: across the top edge x moved 2,904 counts while y moved
        // 15, but y's total span (3,157) beat x's (2,973) and the fit was 344 px out.
        let dx = tl.x.abs_diff(tr.x) as u32;
        let dy = tl.y.abs_diff(tr.y) as u32;
        let swap = dy > dx;

        // In raw space, "horizontal" is y when swapped.
        let (left_h, right_h) = if swap { (tl.y, tr.y) } else { (tl.x, tr.x) };
        let (top_v, bottom_v) = if swap { (tl.x, bl.x) } else { (tl.y, bl.y) };

        // Which corner's tap produced the raw extreme decides the pixel anchor.
        let (x_at_min, x_at_max) = if left_h <= right_h {
            (targets[0].0, targets[1].0)
        } else {
            (targets[1].0, targets[0].0)
        };
        let (y_at_min, y_at_max) = if top_v <= bottom_v {
            (targets[0].1, targets[2].1)
        } else {
            (targets[2].1, targets[0].1)
        };

        Self {
            x_min: left_h.min(right_h),
            x_max: left_h.max(right_h),
            y_min: top_v.min(bottom_v),
            y_max: top_v.max(bottom_v),
            x_at_min,
            x_at_max,
            y_at_min,
            y_at_max,
            swap,
            invert_x: x_at_max < x_at_min,
            invert_y: y_at_max < y_at_min,
        }
    }

    /// Raw → panel pixel, clamped to the panel. `None` when the reading cannot be trusted
    /// (rails) or the calibration span is degenerate.
    pub fn map(&self, raw: Raw, panel_w: u16, panel_h: u16) -> Option<(u16, u16)> {
        if !plausible(raw.x) || !plausible(raw.y) {
            return None;
        }
        let (h_raw, v_raw) = if self.swap {
            (raw.y, raw.x)
        } else {
            (raw.x, raw.y)
        };

        let x = anchor(
            h_raw,
            self.x_min,
            self.x_max,
            self.x_at_min,
            self.x_at_max,
            panel_w,
        )?;
        let y = anchor(
            v_raw,
            self.y_min,
            self.y_max,
            self.y_at_min,
            self.y_at_max,
            panel_h,
        )?;
        Some((x, y))
    }

    /// Re-anchor the map so it covers the whole panel instead of only the inset targets
    /// the calibration was measured at.
    ///
    /// The panel itself has **no dead zone**: the XPT2046 keeps reporting plausible values
    /// past the outermost anchors all the way to the edge (bringup-log §3, 2026-12-14).
    /// But `map` clamps raw to the anchor span, so with anchors at 24/216 px every edge
    /// tap collapsed onto the anchor pixel — an artificial 24 px dead zone that swallowed
    /// the left keyboard column (1/Q/A/Z at x=0..23) and the top room row in the P7 UI.
    /// Extending assumes the panel stays linear past the anchors, the same assumption
    /// the inter-anchor map already makes.
    pub fn extend_to_edges(&self, panel_w: u16, panel_h: u16) -> Self {
        assert!(panel_w > 0 && panel_h > 0);
        // Raw counts that the linear map assigns to the panel edges, by inverting the
        // anchor mapping: raw(p) = min + (p - at_min) * (max - min) / (at_max - at_min).
        let raw_at = |min: u16, max: u16, at_min: u16, at_max: u16, pixel: u16| -> u16 {
            if at_max == at_min {
                return min;
            }
            let offset = (max as i32 - min as i32) * (pixel as i32 - at_min as i32)
                / (at_max as i32 - at_min as i32);
            (min as i32 + offset).clamp(0, 0x0FFF) as u16
        };
        // Keep the invariant x_min <= x_max, with x_at_min the pixel at the smaller raw
        // (`anchor` subtracts u16 min/max and would wrap otherwise).
        let (x_lo, x_hi) = (
            raw_at(self.x_min, self.x_max, self.x_at_min, self.x_at_max, 0),
            raw_at(
                self.x_min,
                self.x_max,
                self.x_at_min,
                self.x_at_max,
                panel_w - 1,
            ),
        );
        let (y_lo, y_hi) = (
            raw_at(self.y_min, self.y_max, self.y_at_min, self.y_at_max, 0),
            raw_at(
                self.y_min,
                self.y_max,
                self.y_at_min,
                self.y_at_max,
                panel_h - 1,
            ),
        );
        let (x_min, x_max, x_at_min, x_at_max) = if x_lo <= x_hi {
            (x_lo, x_hi, 0, panel_w - 1)
        } else {
            (x_hi, x_lo, panel_w - 1, 0)
        };
        let (y_min, y_max, y_at_min, y_at_max) = if y_lo <= y_hi {
            (y_lo, y_hi, 0, panel_h - 1)
        } else {
            (y_hi, y_lo, panel_h - 1, 0)
        };
        Self {
            x_min,
            x_max,
            y_min,
            y_max,
            x_at_min,
            x_at_max,
            y_at_min,
            y_at_max,
            swap: self.swap,
            invert_x: self.invert_x,
            invert_y: self.invert_y,
        }
    }
}

/// Linear map from the raw span `min..=max` onto the pixel span `at_min..=at_max`, then
/// clamped to `0..extent`. Signed arithmetic so a decreasing axis needs no special case.
fn anchor(value: u16, min: u16, max: u16, at_min: u16, at_max: u16, extent: u16) -> Option<u16> {
    if max <= min || extent == 0 {
        return None;
    }
    let value = value.clamp(min, max);
    let raw_span = (max - min) as i32;
    let raw_offset = (value - min) as i32;
    let pixel_span = at_max as i32 - at_min as i32;
    let pixel = at_min as i32 + (raw_offset * pixel_span) / raw_span;
    Some(pixel.clamp(0, extent as i32 - 1) as u16)
}

/// Distance between two points, without libm: no `f32::sqrt` in `core`, so use the
/// octagonal approximation, which is within a few percent of Euclid — plenty for a pixel
/// tolerance check.
pub fn approx_distance(dx: i32, dy: i32) -> u32 {
    let (ax, ay) = (dx.unsigned_abs(), dy.unsigned_abs());
    let (hi, lo) = (ax.max(ay), ax.min(ay));
    hi + (lo * 3) / 8
}

/// Distance, in pixels, between where `raw` maps and the target it was aimed at.
pub fn tap_error(
    cal: &Calibration,
    raw: Raw,
    target: (u16, u16),
    panel: (u16, u16),
) -> Option<u32> {
    let (x, y) = cal.map(raw, panel.0, panel.1)?;
    Some(approx_distance(
        x as i32 - target.0 as i32,
        y as i32 - target.1 as i32,
    ))
}

/// Worst tap error across the four corner taps that produced this calibration.
///
/// This is the guard that keeps a mis-aimed pass from becoming a wrong transform: four
/// taps that do not map back to their own targets cannot describe the panel, and a
/// demo that silently accepts them turns a user's aiming mistake into "touch is broken".
/// `None` when any tap cannot be mapped at all (rails, degenerate span).
pub fn worst_corner_error(
    cal: &Calibration,
    taps: [Raw; 4],
    targets: [(u16, u16); 4],
    panel: (u16, u16),
) -> Option<u32> {
    let mut worst = 0u32;
    for (raw, target) in taps.into_iter().zip(targets) {
        worst = worst.max(tap_error(cal, raw, target, panel)?);
    }
    Some(worst)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Targets at the panel edges: what a calibration pass aimed at the corners would use.
    const EDGE_TARGETS: [(u16, u16); 4] = [(0, 0), (239, 0), (0, 319), (239, 319)];

    /// What the P2 demo actually draws: crosshairs inset so they are fully visible.
    const INSET_TARGETS: [(u16, u16); 4] = [(24, 24), (216, 24), (24, 296), (216, 296)];

    #[test]
    fn rails_are_rejected() {
        assert!(!plausible(0));
        assert!(!plausible(0x0FFF));
        assert!(!plausible(RAIL_MARGIN));
        assert!(plausible(RAIL_MARGIN + 1));
        assert!(plausible(2000));
    }

    #[test]
    fn median_ignores_a_single_stray_rail_value() {
        // A mean here would land near 1000; the median must stay at the real value.
        assert_eq!(median(&[1200, 0, 1198, 0x0FFF, 1202]), Some(1200));
    }

    #[test]
    fn median_needs_one_plausible_sample() {
        assert_eq!(median(&[0, 0x0FFF, 0, 0, 0]), None);
        assert_eq!(median(&[1500]), Some(1500));
    }

    /// Axis-swap detection from the top edge only (2026-12-14, CYD2USB boards).
    ///
    /// Measured taps on the green board: TL (3528, 464), TR (624, 449), BL (3550, 3595),
    /// BR (555, 3606). Across the top edge raw x moves 2,904 counts and raw y moves 15 — so
    /// the axes are NOT swapped — but the vertical span (3,157) exceeds the horizontal span
    /// (2,973), which made the old two-edge rule choose `swap = true` and fit the transform
    /// 344 px off. The fit must come out unswapped and tight.
    #[test]
    fn swap_is_decided_from_the_top_edge_not_the_total_span() {
        let taps = [
            Raw { x: 3528, y: 464 },
            Raw { x: 624, y: 449 },
            Raw { x: 3550, y: 3595 },
            Raw { x: 555, y: 3606 },
        ];
        let cal = Calibration::from_targets(taps[0], taps[1], taps[2], taps[3], INSET_TARGETS);
        assert!(
            !cal.swap,
            "top edge says unswapped; the total-span rule said swapped"
        );
        let worst = worst_corner_error(&cal, taps, INSET_TARGETS, (240, 320)).unwrap();
        assert!(worst <= 10, "corner taps land {worst}px from their targets");
    }

    /// The P7 keyboard bug (2026-12-14): anchors inset at 24/216 px made `map` clamp every
    /// edge tap onto the anchor pixel, so x=0..23 was unreachable and the left key column
    /// (1/Q/A/Z at x=0..23, KEY_W=24) could never register. The panel has no such dead
    /// zone — raw keeps moving past the anchors — so the fix is to extend the linear map
    /// to the panel edges. These raws are the measured §3-run-2 corners of the primary
    /// board (`6c:c8:40:5c:54:fc`).
    #[test]
    fn extend_to_edges_keeps_anchors_and_unlocks_the_edges() {
        let taps = [
            Raw { x: 3519, y: 495 },
            Raw { x: 549, y: 486 },
            Raw { x: 3429, y: 3390 },
            Raw { x: 536, y: 3443 },
        ];
        let cal = Calibration::from_targets(taps[0], taps[1], taps[2], taps[3], INSET_TARGETS);
        let full = cal.extend_to_edges(240, 320);

        // The extension must not disturb the measured region: the three taps inside the
        // anchor span map to (within 2 px of) where the un-extended calibration put them.
        for tap in &taps[..3] {
            let before = cal.map(*tap, 240, 320).unwrap();
            let after = full.map(*tap, 240, 320).unwrap();
            let drift = approx_distance(
                after.0 as i32 - before.0 as i32,
                after.1 as i32 - before.1 as i32,
            );
            assert!(drift <= 2, "tap {tap:?} drifted {drift}px under extension");
        }
        // The fourth (bottom-right) tap sat *past* the anchors, which is why the old clamp
        // lost it; extended, it lands near its own target again.
        let err = tap_error(&full, taps[3], INSET_TARGETS[3], (240, 320)).unwrap();
        assert!(err <= 8, "out-of-span corner tap is {err}px off its target");

        // Before the fix, an edge tap clamped onto the anchor pixel…
        let (x, _) = cal.map(Raw { x: 3900, y: 1500 }, 240, 320).unwrap();
        assert_eq!(x, 24, "un-extended calibration should clamp at the anchor");
        // …after it, the same tap reaches the panel edge instead.
        let (x, _) = full.map(Raw { x: 3900, y: 1500 }, 240, 320).unwrap();
        assert!(x <= 1, "edge tap mapped to x={x}, want the left edge");
        let (x, _) = full.map(Raw { x: 200, y: 1500 }, 240, 320).unwrap();
        assert!(x >= 238, "right edge tap mapped to x={x}");
        let (_, y) = full.map(Raw { x: 2000, y: 200 }, 240, 320).unwrap();
        assert!(y <= 1, "top edge tap mapped to y={y}");
        let (_, y) = full.map(Raw { x: 2000, y: 3900 }, 240, 320).unwrap();
        assert!(y >= 318, "bottom edge tap mapped to y={y}");
    }

    #[test]
    fn median_is_order_independent() {
        let a = median(&[900, 800, 1000, 700, 950]);
        let b = median(&[700, 950, 900, 1000, 800]);
        assert_eq!(a, b);
        assert_eq!(a, Some(900));
    }

    /// Standard wiring: raw x grows to the right, raw y grows downwards.
    #[test]
    fn corners_unswapped_uninverted() {
        let cal = Calibration::from_targets(
            Raw::new(300, 400),
            Raw::new(3800, 420),
            Raw::new(320, 3700),
            Raw::new(3790, 3680),
            EDGE_TARGETS,
        );
        assert!(!cal.swap, "x spans more across the top edge than y");
        assert!(!cal.invert_x);
        assert!(!cal.invert_y);
        assert_eq!(cal.map(Raw::new(300, 400), 240, 320), Some((0, 0)));
        assert_eq!(cal.map(Raw::new(3800, 3700), 240, 320), Some((239, 319)));
    }

    /// Swapped wiring: what the driver calls "y" is what runs across the screen.
    #[test]
    fn corners_swapped_are_detected() {
        let cal = Calibration::from_targets(
            Raw::new(400, 300),
            Raw::new(420, 3800),
            Raw::new(3700, 320),
            Raw::new(3680, 3790),
            EDGE_TARGETS,
        );
        assert!(cal.swap);
        assert_eq!(cal.map(Raw::new(400, 300), 240, 320), Some((0, 0)));
        assert_eq!(cal.map(Raw::new(3700, 3800), 240, 320), Some((239, 319)));
    }

    #[test]
    fn inverted_axes_are_detected_and_respected() {
        // x counts down to the right, y counts up downwards.
        let cal = Calibration::from_targets(
            Raw::new(3800, 3700),
            Raw::new(300, 3680),
            Raw::new(3780, 400),
            Raw::new(320, 420),
            EDGE_TARGETS,
        );
        assert!(!cal.swap);
        assert!(cal.invert_x);
        assert!(cal.invert_y);
        // Top-left raw (largest values) must still map to panel (0, 0).
        assert_eq!(cal.map(Raw::new(3800, 3700), 240, 320), Some((0, 0)));
        assert_eq!(cal.map(Raw::new(300, 400), 240, 320), Some((239, 319)));
    }

    #[test]
    fn raw_outside_the_calibrated_span_is_clamped_not_wrapped() {
        let cal = Calibration::from_targets(
            Raw::new(1000, 1000),
            Raw::new(3000, 1000),
            Raw::new(1000, 3000),
            Raw::new(3000, 3000),
            EDGE_TARGETS,
        );
        // Below min and above max both clamp into the panel.
        assert_eq!(cal.map(Raw::new(500, 500), 240, 320), Some((0, 0)));
        assert_eq!(cal.map(Raw::new(3500, 3500), 240, 320), Some((239, 319)));
    }

    #[test]
    fn rail_readings_map_to_nothing() {
        let cal = Calibration::from_targets(
            Raw::new(1000, 1000),
            Raw::new(3000, 1000),
            Raw::new(1000, 3000),
            Raw::new(3000, 3000),
            EDGE_TARGETS,
        );
        assert_eq!(cal.map(Raw::new(0, 2000), 240, 320), None);
        assert_eq!(cal.map(Raw::new(2000, 0x0FFF), 240, 320), None);
    }

    #[test]
    fn a_misaimed_corner_pass_is_rejected_by_its_own_check() {
        // Board C, 2026-12-12, second session: the tolerance pass recorded the previous
        // corner's position for TR and BL (aiming lag), which is exactly what
        // `worst_corner_error` exists to catch instead of trusting.
        let cal = Calibration::from_targets(
            Raw::new(3519, 495),
            Raw::new(549, 486),
            Raw::new(3429, 3390),
            Raw::new(536, 3443),
            INSET_TARGETS,
        );
        // A good pass: the calibration taps map back onto their own targets.
        let good = worst_corner_error(
            &cal,
            [
                Raw::new(3519, 495),
                Raw::new(549, 486),
                Raw::new(3429, 3390),
                Raw::new(536, 3443),
            ],
            INSET_TARGETS,
            (240, 320),
        )
        .expect("mapped");
        // 6 px, not 0: the corner taps themselves spread by ~90 raw counts (BL read x=3429
        // where TL read 3519) because film resistance varies with pressure. That is real
        // and unavoidable; it is also why the acceptance threshold is 40 px and not 5.
        assert!(
            good < 15,
            "a clean pass should map near itself, got {good}px"
        );

        // The bad pass: TR and BL were recorded at the previous corner's position.
        let bad = worst_corner_error(
            &cal,
            [
                Raw::new(3448, 481),
                Raw::new(3437, 515),
                Raw::new(523, 476),
                Raw::new(520, 3446),
            ],
            INSET_TARGETS,
            (240, 320),
        )
        .expect("mapped");
        assert!(bad > 100, "a mis-aimed pass must be obvious, got {bad}px");
    }

    #[test]
    fn distance_approximation_is_close_enough_to_euclid() {
        // Exact for axis-aligned moves; within ~8% on the diagonal, which is below the
        // 25 px tolerance this is used for.
        assert_eq!(approx_distance(0, 0), 0);
        assert_eq!(approx_distance(5, 0), 5);
        assert_eq!(approx_distance(-5, 0), 5);
        assert_eq!(approx_distance(0, 12), 12);
        assert_eq!(approx_distance(3, 4), 5); // 3-4-5 by luck of the 3/8 term
        assert_eq!(approx_distance(100, 100), 137); // 141.4 by Euclid
    }

    /// Board C, 2026-12-12: the real four corner taps, then the second pass aimed at the
    /// same inset targets. Before anchoring the mapping to the tapped pixels this pass read
    /// 32 px at worst (every corner ~24 px inward, exactly the inset); with the fix it
    /// reads under 10 px. These exact numbers are in `docs/bringup-log.md` §3.
    #[test]
    fn board_c_measured_taps_land_within_ten_pixels() {
        let cal = Calibration::from_targets(
            Raw::new(3527, 461),
            Raw::new(585, 475),
            Raw::new(3435, 3476),
            Raw::new(557, 3484),
            INSET_TARGETS,
        );
        assert!(!cal.swap, "raw x spans the long way across the top edge");
        assert!(cal.invert_x, "raw x counts down to the right on this panel");
        assert!(!cal.invert_y);
        assert_eq!((cal.x_min, cal.x_max), (585, 3527));
        assert_eq!((cal.y_min, cal.y_max), (461, 3476));
        assert_eq!((cal.x_at_min, cal.x_at_max), (216, 24));
        assert_eq!((cal.y_at_min, cal.y_at_max), (24, 296));

        // The four taps from the tolerance pass, in corner order.
        let taps = [
            (Raw::new(3519, 460), (24u16, 24u16)),
            (Raw::new(606, 469), (216, 24)),
            (Raw::new(3419, 3459), (24, 296)),
            (Raw::new(585, 3459), (216, 296)),
        ];
        for (raw, target) in taps {
            let (x, y) = cal.map(raw, 240, 320).expect("mapped");
            let dx = x as i32 - target.0 as i32;
            let dy = y as i32 - target.1 as i32;
            let err_sq = dx * dx + dy * dy;
            assert!(
                err_sq <= 10 * 10,
                "tap at {raw:?} mapped to ({x},{y}), target {target:?}, dx={dx} dy={dy}"
            );
        }

        // And the mapping must still cover the whole panel: a tap past the calibrated
        // extremes is clamped to the edge, not compressed towards the inset targets.
        assert_eq!(cal.map(Raw::new(3527, 461), 240, 320), Some((24, 24)));
        // Past the calibrated extremes (but still plausible values, not rails): clamp to
        // the anchor pixels rather than running off the panel or wrapping.
        assert_eq!(cal.map(Raw::new(4000, 4000), 240, 320), Some((24, 296)));
        assert_eq!(cal.map(Raw::new(41, 41), 240, 320), Some((216, 24)));
    }

    #[test]
    fn degenerate_calibration_maps_to_nothing() {
        let cal = Calibration::from_targets(
            Raw::new(2000, 2000),
            Raw::new(2000, 2000),
            Raw::new(2000, 2000),
            Raw::new(2000, 2000),
            EDGE_TARGETS,
        );
        assert_eq!(cal.map(Raw::new(2000, 2000), 240, 320), None);
    }
}
