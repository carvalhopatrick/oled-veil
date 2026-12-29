use crate::config::{ImageProfileMode, MidtoneBoost};

/// 38 non-uniform knot positions in 12-bit code space [0, 4095].
pub const X_KNOTS: [f64; 38] = [
    0.0, 16.0, 32.0, 64.0, 96.0, 128.0, 192.0, 256.0, 384.0, 512.0, 640.0, 768.0, 896.0, 1024.0,
    1152.0, 1280.0, 1408.0, 1536.0, 1664.0, 1792.0, 1920.0, 2048.0, 2176.0, 2304.0, 2432.0,
    2560.0, 2688.0, 2816.0, 2944.0, 3072.0, 3200.0, 3328.0, 3456.0, 3584.0, 3712.0, 3840.0,
    3968.0, 4095.0,
];

/// Stage 1: HDR S-Curve (HDR Tone Mapping Active relative delta on top of Static baseline).
pub const HDR_ACTIVE_REL_Y: [f64; 38] = [
    0.0, 8.0, 20.0, 47.0, 80.0, 111.0, 171.0, 230.0, 353.0, 485.0, 618.0, 752.0, 886.0, 1024.0,
    1164.0, 1308.0, 1452.0, 1599.0, 1745.0, 1887.0, 2024.0, 2163.0, 2299.0, 2436.0, 2575.0,
    2712.0, 2840.0, 2960.0, 3077.0, 3198.0, 3315.0, 3430.0, 3542.0, 3654.0, 3765.0, 3876.0,
    3986.0, 4095.0,
];

/// Stage 2: Midtone Boost (Contrast Enhancer) — SDR Low.
pub const CE_SDR_LOW_Y: [f64; 38] = [
    0.0, 13.0, 27.0, 60.0, 94.0, 130.0, 206.0, 281.0, 428.0, 568.0, 707.0, 846.0, 984.0, 1123.0,
    1262.0, 1399.0, 1535.0, 1670.0, 1801.0, 1930.0, 2059.0, 2188.0, 2316.0, 2447.0, 2575.0,
    2700.0, 2825.0, 2948.0, 3071.0, 3190.0, 3310.0, 3427.0, 3544.0, 3659.0, 3773.0, 3887.0,
    3992.0, 4095.0,
];

/// Stage 2: Midtone Boost (Contrast Enhancer) — SDR High.
pub const CE_SDR_HIGH_Y: [f64; 38] = [
    0.0, 19.0, 43.0, 98.0, 159.0, 217.0, 313.0, 400.0, 556.0, 701.0, 844.0, 986.0, 1128.0, 1275.0,
    1416.0, 1557.0, 1699.0, 1835.0, 1964.0, 2091.0, 2217.0, 2345.0, 2471.0, 2601.0, 2728.0,
    2849.0, 2969.0, 3086.0, 3202.0, 3311.0, 3421.0, 3529.0, 3633.0, 3735.0, 3834.0, 3934.0,
    4016.0, 4095.0,
];

/// Stage 2: Midtone Boost (Contrast Enhancer) — HDR Low.
pub const CE_HDR_LOW_Y: [f64; 38] = [
    0.0, 19.0, 37.0, 74.0, 109.0, 145.0, 215.0, 284.0, 422.0, 560.0, 696.0, 830.0, 964.0, 1097.0,
    1231.0, 1365.0, 1498.0, 1631.0, 1765.0, 1898.0, 2029.0, 2157.0, 2286.0, 2415.0, 2545.0,
    2672.0, 2798.0, 2922.0, 3046.0, 3169.0, 3290.0, 3407.0, 3523.0, 3639.0, 3755.0, 3870.0,
    3983.0, 4095.0,
];

/// Stage 2: Midtone Boost (Contrast Enhancer) — HDR High.
pub const CE_HDR_HIGH_Y: [f64; 38] = [
    0.0, 23.0, 43.0, 84.0, 123.0, 162.0, 238.0, 313.0, 461.0, 608.0, 752.0, 892.0, 1032.0, 1171.0,
    1311.0, 1450.0, 1588.0, 1727.0, 1866.0, 2004.0, 2138.0, 2267.0, 2397.0, 2527.0, 2659.0,
    2785.0, 2908.0, 3029.0, 3149.0, 3267.0, 3380.0, 3487.0, 3591.0, 3694.0, 3798.0, 3900.0,
    3999.0, 4095.0,
];

#[derive(Debug, Clone, Copy)]
pub struct CurveParams {
    pub mode: ImageProfileMode,
    pub hdr_s_curve: bool,
    pub midtone_boost: MidtoneBoost,
    pub shadow_lift: i8,
}

/// Fritsch-Carlson Monotone Cubic Hermite (PCHIP) spline over the 38 normalized knots.
struct PchipCurve {
    x: [f64; 38],
    y: [f64; 38],
    m: [f64; 38],
}

impl PchipCurve {
    fn from_knots(y_knots: &[f64; 38]) -> Self {
        let mut x = [0.0; 38];
        let mut y = [0.0; 38];
        for i in 0..38 {
            x[i] = X_KNOTS[i] / 4095.0;
            y[i] = (y_knots[i] / 4095.0).clamp(0.0, 1.0);
        }

        let n = 38usize;
        let mut h = [0.0; 37];
        let mut delta = [0.0; 37];
        for i in 0..(n - 1) {
            h[i] = x[i + 1] - x[i];
            delta[i] = (y[i + 1] - y[i]) / h[i];
        }

        let mut m = [0.0; 38];
        for i in 1..(n - 1) {
            if delta[i - 1] * delta[i] > 0.0 {
                let w1 = 2.0 * h[i] + h[i - 1];
                let w2 = h[i] + 2.0 * h[i - 1];
                m[i] = (w1 + w2) / (w1 / delta[i - 1] + w2 / delta[i]);
            }
        }

        // Endpoint tangents (non-centered 3-point formula clamped to preserve monotonicity)
        m[0] = endpoint_slope(h[0], h[1], delta[0], delta[1]);
        m[n - 1] = endpoint_slope(h[n - 2], h[n - 3], delta[n - 2], delta[n - 3]);

        Self { x, y, m }
    }

    fn eval(&self, xq: f64) -> f64 {
        if xq <= 0.0 {
            return 0.0;
        }
        if xq >= 1.0 {
            return 1.0;
        }
        let idx = match self
            .x
            .binary_search_by(|v| v.partial_cmp(&xq).unwrap_or(std::cmp::Ordering::Equal))
        {
            Ok(i) => return self.y[i],
            Err(ins) => ins.saturating_sub(1).min(36),
        };
        let h = self.x[idx + 1] - self.x[idx];
        let t = (xq - self.x[idx]) / h;
        let t2 = t * t;
        let t3 = t2 * t;
        let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
        let h10 = t3 - 2.0 * t2 + t;
        let h01 = -2.0 * t3 + 3.0 * t2;
        let h11 = t3 - t2;
        (h00 * self.y[idx] + h10 * h * self.m[idx] + h01 * self.y[idx + 1] + h11 * h * self.m[idx + 1])
            .clamp(0.0, 1.0)
    }
}

fn endpoint_slope(h0: f64, h1: f64, d0: f64, d1: f64) -> f64 {
    let mut d = ((2.0 * h0 + h1) * d0 - h0 * d1) / (h0 + h1);
    if d.signum() != d0.signum() {
        d = 0.0;
    } else if d0.signum() != d1.signum() && d.abs() > (3.0 * d0).abs() {
        d = 3.0 * d0;
    }
    d
}

/// Stage 3: Shadow Lift (-5..=+5, 0 = neutral). Strictly confined to x < 0.5.
pub fn apply_lower_half_gamma(x: f64, step: i8) -> f64 {
    let s = step.clamp(-5, 5) as f64;
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    if s == 0.0 || x >= 0.5 {
        return x;
    }
    let p = (2.2 - 0.1 * s) / 2.2;
    (0.5 * (2.0 * x).powf(p)).clamp(0.0, 1.0)
}

/// Evaluates the composed 3-stage tone curve at normalized signal `x` in [0.0, 1.0].
pub fn evaluate_curve(params: &CurveParams, x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }

    // Stage 1: HDR S-Curve (HDR only)
    let x1 = if params.mode == ImageProfileMode::Hdr && params.hdr_s_curve {
        PchipCurve::from_knots(&HDR_ACTIVE_REL_Y).eval(x)
    } else {
        x
    };

    // Stage 2: Midtone Boost (Off / Low / High, separate curves for SDR vs HDR)
    let x2 = match (params.mode, params.midtone_boost) {
        (_, MidtoneBoost::Off) => x1,
        (ImageProfileMode::Sdr, MidtoneBoost::Low) => PchipCurve::from_knots(&CE_SDR_LOW_Y).eval(x1),
        (ImageProfileMode::Sdr, MidtoneBoost::High) => {
            PchipCurve::from_knots(&CE_SDR_HIGH_Y).eval(x1)
        }
        (ImageProfileMode::Hdr, MidtoneBoost::Low) => PchipCurve::from_knots(&CE_HDR_LOW_Y).eval(x1),
        (ImageProfileMode::Hdr, MidtoneBoost::High) => {
            PchipCurve::from_knots(&CE_HDR_HIGH_Y).eval(x1)
        }
    };

    // Stage 3: Shadow Lift (-5..+5) on lower half x < 0.5
    apply_lower_half_gamma(x2, params.shadow_lift).clamp(0.0, 1.0)
}

/// Samples `n` evenly spaced points across [0.0, 1.0], reusing PCHIP tables once per call.
pub fn sample_lut(params: &CurveParams, n: usize) -> Vec<f64> {
    assert!(n >= 2, "LUT sample count must be >= 2");
    let hdr_curve = if params.mode == ImageProfileMode::Hdr && params.hdr_s_curve {
        Some(PchipCurve::from_knots(&HDR_ACTIVE_REL_Y))
    } else {
        None
    };
    let mid_curve = match (params.mode, params.midtone_boost) {
        (_, MidtoneBoost::Off) => None,
        (ImageProfileMode::Sdr, MidtoneBoost::Low) => Some(PchipCurve::from_knots(&CE_SDR_LOW_Y)),
        (ImageProfileMode::Sdr, MidtoneBoost::High) => Some(PchipCurve::from_knots(&CE_SDR_HIGH_Y)),
        (ImageProfileMode::Hdr, MidtoneBoost::Low) => Some(PchipCurve::from_knots(&CE_HDR_LOW_Y)),
        (ImageProfileMode::Hdr, MidtoneBoost::High) => Some(PchipCurve::from_knots(&CE_HDR_HIGH_Y)),
    };

    let mut out = Vec::with_capacity(n);
    let denom = (n - 1) as f64;
    for i in 0..n {
        if i == 0 {
            out.push(0.0);
            continue;
        }
        if i == n - 1 {
            out.push(1.0);
            continue;
        }
        let x0 = i as f64 / denom;
        let x1 = match &hdr_curve {
            Some(c) => c.eval(x0),
            None => x0,
        };
        let x2 = match &mid_curve {
            Some(c) => c.eval(x1),
            None => x1,
        };
        let x3 = apply_lower_half_gamma(x2, params.shadow_lift);
        out.push(x3.clamp(0.0, 1.0));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_curve_is_exact() {
        for mode in [ImageProfileMode::Sdr, ImageProfileMode::Hdr] {
            let params = CurveParams {
                mode,
                hdr_s_curve: false,
                midtone_boost: MidtoneBoost::Off,
                shadow_lift: 0,
            };
            let lut = sample_lut(&params, 1024);
            for (i, &v) in lut.iter().enumerate() {
                let expected = i as f64 / 1023.0;
                assert!((v - expected).abs() < 1e-12, "mismatch at {i}: {v} vs {expected}");
            }
        }
    }

    #[test]
    fn endpoints_and_monotonicity_hold_for_all_combinations() {
        for mode in [ImageProfileMode::Sdr, ImageProfileMode::Hdr] {
            for hdr_s_curve in [false, true] {
                for midtone_boost in [MidtoneBoost::Off, MidtoneBoost::Low, MidtoneBoost::High] {
                    for shadow_lift in -5..=5 {
                        let params = CurveParams {
                            mode,
                            hdr_s_curve,
                            midtone_boost,
                            shadow_lift,
                        };
                        let lut = sample_lut(&params, 1024);
                        assert_eq!(lut[0], 0.0);
                        assert_eq!(lut[1023], 1.0);
                        for w in lut.windows(2) {
                            assert!(
                                w[1] >= w[0],
                                "non-monotonic for {params:?}: {} -> {}",
                                w[0],
                                w[1]
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn hdr_s_curve_matches_knots_and_is_ignored_in_sdr() {
        let hdr_params = CurveParams {
            mode: ImageProfileMode::Hdr,
            hdr_s_curve: true,
            midtone_boost: MidtoneBoost::Off,
            shadow_lift: 0,
        };
        for i in 0..38 {
            let x = X_KNOTS[i] / 4095.0;
            let expected = HDR_ACTIVE_REL_Y[i] / 4095.0;
            let got = evaluate_curve(&hdr_params, x);
            assert!((got - expected).abs() < 1e-12, "knot {i}: {got} vs {expected}");
        }

        let sdr_params = CurveParams {
            mode: ImageProfileMode::Sdr,
            hdr_s_curve: true,
            midtone_boost: MidtoneBoost::Off,
            shadow_lift: 0,
        };
        assert!((evaluate_curve(&sdr_params, 0.35) - 0.35).abs() < 1e-12);
    }

    #[test]
    fn shadow_lift_only_affects_lower_half() {
        let lift = CurveParams {
            mode: ImageProfileMode::Sdr,
            hdr_s_curve: false,
            midtone_boost: MidtoneBoost::Off,
            shadow_lift: 4,
        };
        let crush = CurveParams {
            mode: ImageProfileMode::Sdr,
            hdr_s_curve: false,
            midtone_boost: MidtoneBoost::Off,
            shadow_lift: -4,
        };
        assert!(evaluate_curve(&lift, 0.25) > 0.25);
        assert!(evaluate_curve(&crush, 0.25) < 0.25);
        assert!((evaluate_curve(&lift, 0.5) - 0.5).abs() < 1e-12);
        assert!((evaluate_curve(&lift, 0.75) - 0.75).abs() < 1e-12);
        assert!((evaluate_curve(&crush, 0.5) - 0.5).abs() < 1e-12);
        assert!((evaluate_curve(&crush, 0.75) - 0.75).abs() < 1e-12);
    }

    #[test]
    fn stacking_order_matters_near_mid_signal() {
        // Midtone Boost High lifts x=0.45 above 0.50, so Shadow Lift (which runs after and only
        // affects < 0.50) leaves it untouched, whereas Shadow Lift first would have lifted it.
        let params = CurveParams {
            mode: ImageProfileMode::Sdr,
            hdr_s_curve: false,
            midtone_boost: MidtoneBoost::High,
            shadow_lift: -5,
        };
        let stage2_only = evaluate_curve(
            &CurveParams {
                shadow_lift: 0,
                ..params
            },
            0.48,
        );
        assert!(stage2_only >= 0.5);
        assert!((evaluate_curve(&params, 0.48) - stage2_only).abs() < 1e-12);
    }
}
