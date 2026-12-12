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
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Calibration {
    pub x_min: u16,
    pub x_max: u16,
    pub y_min: u16,
    pub y_max: u16,
    /// Raw X actually runs along the panel's short edge (the XPT2046 reports the axes
    /// the other way round on some boards).
    pub swap: bool,
    pub invert_x: bool,
    pub invert_y: bool,
}

impl Calibration {
    /// Derive a calibration from taps at the four corners, in order
    /// top-left, top-right, bottom-left, bottom-right.
    ///
    /// Swap is decided by where the corners actually landed: across the top edge the raw
    /// value that changes most is the one that runs horizontally in raw space. If that is
    /// the "y" sample, the wiring is swapped.
    pub fn from_corners(tl: Raw, tr: Raw, bl: Raw, _br: Raw) -> Self {
        let dx = tl.x.abs_diff(tr.x) as u32 + tl.x.abs_diff(bl.x) as u32;
        let dy = tl.y.abs_diff(tr.y) as u32 + tl.y.abs_diff(bl.y) as u32;
        let swap = dy > dx;

        // In raw space, "horizontal" is y when swapped.
        let (left_h, right_h) = if swap { (tl.y, tr.y) } else { (tl.x, tr.x) };
        let (top_v, bottom_v) = if swap { (tl.x, bl.x) } else { (tl.y, bl.y) };

        let invert_x = left_h > right_h;
        let invert_y = top_v > bottom_v;

        let xs = [left_h, right_h];
        let ys = [top_v, bottom_v];
        let (x_min, x_max) = (xs[0].min(xs[1]), xs[0].max(xs[1]));
        let (y_min, y_max) = (ys[0].min(ys[1]), ys[0].max(ys[1]));

        Self {
            x_min,
            x_max,
            y_min,
            y_max,
            swap,
            invert_x,
            invert_y,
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
        let (h_inv, v_inv) = (self.invert_x, self.invert_y);

        let x = scale(h_raw, self.x_min, self.x_max, panel_w, h_inv)?;
        let y = scale(v_raw, self.y_min, self.y_max, panel_h, v_inv)?;
        Some((x, y))
    }
}

fn scale(value: u16, min: u16, max: u16, extent: u16, invert: bool) -> Option<u16> {
    if max <= min || extent == 0 {
        return None;
    }
    let value = value.clamp(min, max);
    let span = (max - min) as u32;
    let offset = (value - min) as u32;
    let scaled = (offset * (extent as u32 - 1)) / span;
    let scaled = scaled as u16;
    Some(if invert {
        (extent - 1).saturating_sub(scaled)
    } else {
        scaled
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let cal = Calibration::from_corners(
            Raw::new(300, 400),
            Raw::new(3800, 420),
            Raw::new(320, 3700),
            Raw::new(3790, 3680),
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
        let cal = Calibration::from_corners(
            Raw::new(400, 300),
            Raw::new(420, 3800),
            Raw::new(3700, 320),
            Raw::new(3680, 3790),
        );
        assert!(cal.swap);
        assert_eq!(cal.map(Raw::new(400, 300), 240, 320), Some((0, 0)));
        assert_eq!(cal.map(Raw::new(3700, 3800), 240, 320), Some((239, 319)));
    }

    #[test]
    fn inverted_axes_are_detected_and_respected() {
        // x counts down to the right, y counts up downwards.
        let cal = Calibration::from_corners(
            Raw::new(3800, 3700),
            Raw::new(300, 3680),
            Raw::new(3780, 400),
            Raw::new(320, 420),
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
        let cal = Calibration::from_corners(
            Raw::new(1000, 1000),
            Raw::new(3000, 1000),
            Raw::new(1000, 3000),
            Raw::new(3000, 3000),
        );
        // Below min and above max both clamp into the panel.
        assert_eq!(cal.map(Raw::new(500, 500), 240, 320), Some((0, 0)));
        assert_eq!(cal.map(Raw::new(3500, 3500), 240, 320), Some((239, 319)));
    }

    #[test]
    fn rail_readings_map_to_nothing() {
        let cal = Calibration::from_corners(
            Raw::new(1000, 1000),
            Raw::new(3000, 1000),
            Raw::new(1000, 3000),
            Raw::new(3000, 3000),
        );
        assert_eq!(cal.map(Raw::new(0, 2000), 240, 320), None);
        assert_eq!(cal.map(Raw::new(2000, 0x0FFF), 240, 320), None);
    }

    #[test]
    fn degenerate_calibration_maps_to_nothing() {
        let cal = Calibration::from_corners(
            Raw::new(2000, 2000),
            Raw::new(2000, 2000),
            Raw::new(2000, 2000),
            Raw::new(2000, 2000),
        );
        assert_eq!(cal.map(Raw::new(2000, 2000), 240, 320), None);
    }
}
