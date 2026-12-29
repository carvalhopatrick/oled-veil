import type { ImageProfileMode, MidtoneBoost } from '../api/veil';

const X_KNOTS = [
  0, 16, 32, 64, 96, 128, 192, 256, 384, 512, 640, 768, 896, 1024, 1152, 1280, 1408, 1536, 1664,
  1792, 1920, 2048, 2176, 2304, 2432, 2560, 2688, 2816, 2944, 3072, 3200, 3328, 3456, 3584, 3712,
  3840, 3968, 4095,
];

const HDR_ACTIVE_REL_Y = [
  0, 8, 20, 47, 80, 111, 171, 230, 353, 485, 618, 752, 886, 1024, 1164, 1308, 1452, 1599, 1745,
  1887, 2024, 2163, 2299, 2436, 2575, 2712, 2840, 2960, 3077, 3198, 3315, 3430, 3542, 3654, 3765,
  3876, 3986, 4095,
];

const CE_SDR_LOW_Y = [
  0, 13, 27, 60, 94, 130, 206, 281, 428, 568, 707, 846, 984, 1123, 1262, 1399, 1535, 1670, 1801,
  1930, 2059, 2188, 2316, 2447, 2575, 2700, 2825, 2948, 3071, 3190, 3310, 3427, 3544, 3659, 3773,
  3887, 3992, 4095,
];

const CE_SDR_HIGH_Y = [
  0, 19, 43, 98, 159, 217, 313, 400, 556, 701, 844, 986, 1128, 1275, 1416, 1557, 1699, 1835, 1964,
  2091, 2217, 2345, 2471, 2601, 2728, 2849, 2969, 3086, 3202, 3311, 3421, 3529, 3633, 3735, 3834,
  3934, 4016, 4095,
];

const CE_HDR_LOW_Y = [
  0, 19, 37, 74, 109, 145, 215, 284, 422, 560, 696, 830, 964, 1097, 1231, 1365, 1498, 1631, 1765,
  1898, 2029, 2157, 2286, 2415, 2545, 2672, 2798, 2922, 3046, 3169, 3290, 3407, 3523, 3639, 3755,
  3870, 3983, 4095,
];

const CE_HDR_HIGH_Y = [
  0, 23, 43, 84, 123, 162, 238, 313, 461, 608, 752, 892, 1032, 1171, 1311, 1450, 1588, 1727, 1866,
  2004, 2138, 2267, 2397, 2527, 2659, 2785, 2908, 3029, 3149, 3267, 3380, 3487, 3591, 3694, 3798,
  3900, 3999, 4095,
];

function endpointSlope(h0: number, h1: number, d0: number, d1: number): number {
  let d = ((2 * h0 + h1) * d0 - h0 * d1) / (h0 + h1);
  if (Math.sign(d) !== Math.sign(d0)) {
    d = 0;
  } else if (Math.sign(d0) !== Math.sign(d1) && Math.abs(d) > Math.abs(3 * d0)) {
    d = 3 * d0;
  }
  return d;
}

class PchipCurve {
  private x: number[];
  private y: number[];
  private m: number[];

  constructor(yKnots: number[]) {
    const n = X_KNOTS.length;
    this.x = X_KNOTS.map((v) => v / 4095);
    this.y = yKnots.map((v) => Math.max(0, Math.min(1, v / 4095)));
    const h: number[] = [];
    const delta: number[] = [];
    for (let i = 0; i < n - 1; i++) {
      const hi = this.x[i + 1] - this.x[i];
      h.push(hi);
      delta.push((this.y[i + 1] - this.y[i]) / hi);
    }
    this.m = new Array(n).fill(0);
    for (let i = 1; i < n - 1; i++) {
      if (delta[i - 1] * delta[i] > 0) {
        const w1 = 2 * h[i] + h[i - 1];
        const w2 = h[i] + 2 * h[i - 1];
        this.m[i] = (w1 + w2) / (w1 / delta[i - 1] + w2 / delta[i]);
      }
    }
    this.m[0] = endpointSlope(h[0], h[1], delta[0], delta[1]);
    this.m[n - 1] = endpointSlope(h[n - 2], h[n - 3], delta[n - 2], delta[n - 3]);
  }

  eval(xq: number): number {
    if (xq <= 0) return 0;
    if (xq >= 1) return 1;
    let lo = 0;
    let hi = this.x.length - 1;
    while (lo + 1 < hi) {
      const mid = (lo + hi) >> 1;
      if (this.x[mid] <= xq) lo = mid;
      else hi = mid;
    }
    const h = this.x[lo + 1] - this.x[lo];
    const t = (xq - this.x[lo]) / h;
    const t2 = t * t;
    const t3 = t2 * t;
    const h00 = 2 * t3 - 3 * t2 + 1;
    const h10 = t3 - 2 * t2 + t;
    const h01 = -2 * t3 + 3 * t2;
    const h11 = t3 - t2;
    const val =
      h00 * this.y[lo] + h10 * h * this.m[lo] + h01 * this.y[lo + 1] + h11 * h * this.m[lo + 1];
    return Math.max(0, Math.min(1, val));
  }
}

const pchipHdrActive = new PchipCurve(HDR_ACTIVE_REL_Y);
const pchipCeSdrLow = new PchipCurve(CE_SDR_LOW_Y);
const pchipCeSdrHigh = new PchipCurve(CE_SDR_HIGH_Y);
const pchipCeHdrLow = new PchipCurve(CE_HDR_LOW_Y);
const pchipCeHdrHigh = new PchipCurve(CE_HDR_HIGH_Y);

export function applyLowerHalfGamma(x: number, step: number): number {
  const s = Math.max(-5, Math.min(5, Math.round(step)));
  if (x <= 0) return 0;
  if (x >= 1) return 1;
  if (s === 0 || x >= 0.5) return x;
  const p = (2.2 - 0.1 * s) / 2.2;
  return Math.max(0, Math.min(1, 0.5 * Math.pow(2 * x, p)));
}

export interface CurveParams {
  mode: ImageProfileMode;
  hdrSCurve: boolean;
  midtoneBoost: MidtoneBoost;
  shadowLift: number;
}

export function evaluateCurve(params: CurveParams, x: number): number {
  if (x <= 0) return 0;
  if (x >= 1) return 1;
  const x1 = params.mode === 'hdr' && params.hdrSCurve ? pchipHdrActive.eval(x) : x;
  let x2 = x1;
  if (params.midtoneBoost === 'low') {
    x2 = params.mode === 'hdr' ? pchipCeHdrLow.eval(x1) : pchipCeSdrLow.eval(x1);
  } else if (params.midtoneBoost === 'high') {
    x2 = params.mode === 'hdr' ? pchipCeHdrHigh.eval(x1) : pchipCeSdrHigh.eval(x1);
  }
  return applyLowerHalfGamma(x2, params.shadowLift);
}

export function sampleCurvePoints(params: CurveParams, count = 65): { x: number; y: number }[] {
  const pts: { x: number; y: number }[] = [];
  for (let i = 0; i < count; i++) {
    const x = i / (count - 1);
    pts.push({ x, y: evaluateCurve(params, x) });
  }
  return pts;
}
