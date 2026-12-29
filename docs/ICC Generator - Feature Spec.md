# Specification: Dynamic ICC Profile Generator (CE, BE, Shadow Detail & HDR Active Emulation)

## Goal
Generate dynamic ICC profiles (SDR `vcgt`/1D LUT and Windows HDR `MHC2` 1D LUT) that accurately emulate stacked **HDR Tone Mapping (Active)**, **Contrast Enhancer (Off / Low / High)**, **Shadow Detail (-5..+5)**, and **Black Equalizer (0..10)** adjustments from the Samsung G5 OLED monitor.

All four features are **100% static 1D per-channel tone curves** (identical for R, G, and B). None of them perform real-time histogram or scene analysis.

---

## Pipeline & Stacking Order

All stages operate on a normalized encoded signal $x \in [0.0, 1.0]$ (equivalent to 12-bit code space $[0, 4095]$: gamma-encoded in SDR, ST.2084 PQ-encoded in HDR).

Apply the stages in this **exact order** (order matters because Shadow Detail and Black Equalizer only affect values below `0.5`):

```text
x_0 = x                                          // input in [0.0, 1.0]
x_1 = apply_hdr_active(x_0, hdr_active)          // HDR only (identity in SDR or when Static)
x_2 = apply_contrast_enhancer(x_1, mode, is_hdr) // Off / Low / High (different curves for SDR vs HDR)
x_3 = apply_lower_half_gamma(x_2, shadow_detail) // Shadow Detail: -5..+5 (0 = identity), x < 0.5 only
x_4 = apply_lower_half_gamma(x_3, black_eq - 5)  // Black Equalizer: 0..10 (5 = identity), x < 0.5 only
out = clamp(x_4, 0.0, 1.0)
```

*(True black `0.0` must always map to `0.0`, and peak `1.0` to `1.0`.)*

---

## Stage Definitions

### Shared Knot Grid (Stages 1 & 2)
All lookup curves below share the same 38 non-uniform knot positions on $[0, 4095]$ (denser near black for shadow precision; linear interpolation matches the exact curves to within `0.03%–0.13%`, and monotone cubic / PCHIP interpolation is even smoother). Normalize both `X` and `Y` by dividing by `4095.0`.

```text
X_KNOTS = [
     0,   16,   32,   64,   96,  128,  192,  256,
   384,  512,  640,  768,  896, 1024, 1152, 1280,
  1408, 1536, 1664, 1792, 1920, 2048, 2176, 2304,
  2432, 2560, 2688, 2816, 2944, 3072, 3200, 3328,
  3456, 3584, 3712, 3840, 3968, 4095
]
```

---

### Stage 1: HDR Tone Mapping (`Static` vs `Active`) — HDR Only
- **`Static` (or SDR):** Identity (`y = x`).
- **`Active` (relative delta on top of a `Static` monitor baseline):** Fixed S-curve that slightly deepens shadows below `25%` signal (`1024`) and boosts midtones/upper-midtones above `25%`, peaking at `+152 / 4095` around `65%` signal.

```text
HDR_ACTIVE_REL_Y = [
     0,    8,   20,   47,   80,  111,  171,  230,
   353,  485,  618,  752,  886, 1024, 1164, 1308,
  1452, 1599, 1745, 1887, 2024, 2163, 2299, 2436,
  2575, 2712, 2840, 2960, 3077, 3198, 3315, 3430,
  3542, 3654, 3765, 3876, 3986, 4095
]
```

*(Note: `HDR Active` also removes a `4,000`-nit mastering-luminance metadata cap in favor of `10,000` nits for ultra-bright HDR10 metadata, which cannot be modeled in a static 1D ICC LUT; for ≤ 4,000-nit content, the S-curve above is the entire visual difference.)*

---

### Stage 2: Contrast Enhancer (`Off` / `Low` / `High`)
- **`Off`:** Identity (`y = x`).
- **`Low` / `High`:** Separate curves for **SDR** and **HDR**:
  - **SDR Low:** Slight near-black dip (`0–2.7%`), then mild midtone lift (effective gamma drops from `2.2` to `~2.0`).
  - **SDR High:** Aggressive shadow/midtone lift (effective gamma `~1.75–1.85`), compressing highlights.
  - **HDR Low:** Pure monotonic PQ lift (~`1.30×` nits across `0.3–400` nits).
  - **HDR High:** Pure monotonic PQ lift, equal to `2×` the code-space delta of HDR Low (~`1.65×` nits across `0.3–400` nits).

```text
CE_SDR_LOW_Y = [
     0,   13,   27,   60,   94,  130,  206,  281,
   428,  568,  707,  846,  984, 1123, 1262, 1399,
  1535, 1670, 1801, 1930, 2059, 2188, 2316, 2447,
  2575, 2700, 2825, 2948, 3071, 3190, 3310, 3427,
  3544, 3659, 3773, 3887, 3992, 4095
]

CE_SDR_HIGH_Y = [
     0,   19,   43,   98,  159,  217,  313,  400,
   556,  701,  844,  986, 1128, 1275, 1416, 1557,
  1699, 1835, 1964, 2091, 2217, 2345, 2471, 2601,
  2728, 2849, 2969, 3086, 3202, 3311, 3421, 3529,
  3633, 3735, 3834, 3934, 4016, 4095
]

CE_HDR_LOW_Y = [
     0,   19,   37,   74,  109,  145,  215,  284,
   422,  560,  696,  830,  964, 1097, 1231, 1365,
  1498, 1631, 1765, 1898, 2029, 2157, 2286, 2415,
  2545, 2672, 2798, 2922, 3046, 3169, 3290, 3407,
  3523, 3639, 3755, 3870, 3983, 4095
]

CE_HDR_HIGH_Y = [
     0,   23,   43,   84,  123,  162,  238,  313,
   461,  608,  752,  892, 1032, 1171, 1311, 1450,
  1588, 1727, 1866, 2004, 2138, 2267, 2397, 2527,
  2659, 2785, 2908, 3029, 3149, 3267, 3380, 3487,
  3591, 3694, 3798, 3900, 3999, 4095
]
```

*(Optional color note: On accurate/neutral picture modes such as `Graphic`/`Eco`, setting `Contrast Enhancer = High` also adds a `+10%` global saturation boost and hue-selective saturation/hue shifts. A pure 1D LUT ICC profile will replicate the exact luminance/contrast behavior without altering color accuracy; if you want to mimic the extra saturation pop in `High`, apply a ~`1.10×` saturation matrix separately.)*

---

### Stages 3 & 4: Shadow Detail (`-5..+5`) & Black Equalizer (`0..10`)
Both features use the **exact same closed-form power-law function**, applied identically in SDR and HDR, and **strictly confined to the lower half of the signal ($x < 0.5$)**:

Let $s \in \{-5, -4, \dots, 0, \dots, +5\}$ be the signed step (`s = shadow_detail` for Stage 3; `s = black_equalizer - 5` for Stage 4):

$$p(s) = \frac{2.2 - 0.1 \cdot s}{2.2}$$

$$f_s(x) = \begin{cases} 0.5 \cdot (2x)^{p(s)} & \text{if } 0 \le x < 0.5 \\ x & \text{if } 0.5 \le x \le 1.0 \end{cases}$$

- **`s = 0`** (`Black Equalizer = 5` / `Shadow Detail = 0`): $p = 1.0$, exact identity.
- **`s < 0`** (`BE 0..4`): Darkens shadows (lower-half gamma increases by `+0.10` per step, up to `2.70` at `s = -5`).
- **`s > 0`** (`BE 6..10`): Lifts shadows (lower-half gamma decreases by `-0.10` per step, down to `1.70` at `s = +5`).
- **Upper half ($x \ge 0.5$):** Completely untouched (`≥ 50%` IRE in SDR; `≥ 92.4 nits` in HDR PQ).
- **Stacking both:** Applying Stage 3 then Stage 4 compounds their exponents multiplicatively on $[0, 0.5)$: $p_{\text{combined}} = p(s_{\text{shadow}}) \cdot p(s_{\text{be}})$.
- **Black floor:** $f_s(0) = 0$ for all settings (true OLED black is preserved).

---

## ICC Profile Integration Notes

1. **LUT Sampling & Format:**
   - **SDR profiles (`vcgt` tag):** Evaluate the composed function $F(x)$ on $N$ evenly spaced inputs $x_i = i / (N - 1)$ (recommended $N = 1024$, or $256$ minimum) and write identical R, G, B 16-bit channels `round(F(x_i) * 65535)`.
   - **Windows HDR profiles (`MHC2` tag):** Write the composed function $F(x)$ directly into the `MHC2` 1D LUT (R = G = B, `s15Fixed16Number` in `[0.0, 1.0]`, recommended $N = 1024$ or $4096$ entries) with an identity 3×3 matrix (unless adding optional saturation) and the display's existing min/max nits metadata.
2. **Interpolation Choice:** Use **monotone cubic (PCHIP)** or **piecewise linear** interpolation on `X_KNOTS` — avoid unconstrained cubic splines, which can overshoot below `0` near black or above `1` near peak white.
3. **SDR vs HDR Caveat:** In SDR, the ICC 1D LUT sits in the exact same signal domain as the monitor's curve, so the match is effectively 1:1. In HDR, the Windows `MHC2` 1D LUT operates on PQ values *before* the display's peak-luminance roll-off rather than *after* it—shadows and midtones (`0–400` nits) will match closely, while near-peak highlights above the display's max nits will be shaped slightly differently by the display's static roll-off.