use crate::config::ImageProfileMode;

/// Display chromaticity primaries and luminance bounds used to construct ICC/MHC2 profiles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DisplayColorimetry {
    pub red_xy: [f64; 2],
    pub green_xy: [f64; 2],
    pub blue_xy: [f64; 2],
    pub white_xy: [f64; 2],
    pub min_nits: f64,
    pub max_nits: f64,
}

impl DisplayColorimetry {
    pub fn sdr_default() -> Self {
        Self {
            red_xy: [0.64, 0.33],
            green_xy: [0.30, 0.60],
            blue_xy: [0.15, 0.06],
            white_xy: [0.3127, 0.3290],
            min_nits: 0.0,
            max_nits: 80.0,
        }
    }

    pub fn hdr_default() -> Self {
        Self {
            red_xy: [0.64, 0.33],
            green_xy: [0.30, 0.60],
            blue_xy: [0.15, 0.06],
            white_xy: [0.3127, 0.3290],
            min_nits: 0.0005,
            max_nits: 1000.0,
        }
    }

    pub fn has_valid_primaries(&self) -> bool {
        let pts = [self.red_xy, self.green_xy, self.blue_xy, self.white_xy];
        pts.iter()
            .all(|[x, y]| x.is_finite() && y.is_finite() && *x > 0.01 && *x < 0.99 && *y > 0.01 && *y < 0.99)
    }
}

const D50_XYZ: [f64; 3] = [0.96420288, 1.0, 0.82490540];

#[rustfmt::skip]
const BRADFORD: [[f64; 3]; 3] = [
    [ 0.8951,  0.2664, -0.1614],
    [-0.7502,  1.7135,  0.0367],
    [ 0.0389, -0.0685,  1.0296],
];

#[rustfmt::skip]
const BRADFORD_INV: [[f64; 3]; 3] = [
    [ 0.9869929, -0.1470543,  0.1599627],
    [ 0.4323053,  0.5183603,  0.0492912],
    [-0.0085287,  0.0400428,  0.9684867],
];

fn xy_to_xyz(xy: [f64; 2]) -> [f64; 3] {
    let x = xy[0];
    let y = xy[1].max(1e-6);
    [x / y, 1.0, (1.0 - x - y) / y]
}

fn mat3_mul_vec(m: &[[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

fn mat3_mul(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    out
}

fn mat3_inv(m: &[[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let a = m[0][0];
    let b = m[0][1];
    let c = m[0][2];
    let d = m[1][0];
    let e = m[1][1];
    let f = m[1][2];
    let g = m[2][0];
    let h = m[2][1];
    let i = m[2][2];

    let c00 = e * i - f * h;
    let c01 = -(d * i - f * g);
    let c02 = d * h - e * g;
    let det = a * c00 + b * c01 + c * c02;
    if det.abs() < 1e-12 {
        return None;
    }
    let inv_det = 1.0 / det;
    Some([
        [c00 * inv_det, -(b * i - c * h) * inv_det, (b * f - c * e) * inv_det],
        [c01 * inv_det, (a * i - c * g) * inv_det, -(a * f - c * d) * inv_det],
        [c02 * inv_det, -(a * h - b * g) * inv_det, (a * e - b * d) * inv_det],
    ])
}

/// Computes Bradford chromatic adaptation matrix (src_white -> D50) and adapted RGB->XYZ columns.
fn compute_pcs_matrices(col: &DisplayColorimetry) -> ([[f64; 3]; 3], [[f64; 3]; 3]) {
    let safe = if col.has_valid_primaries() {
        *col
    } else {
        DisplayColorimetry::sdr_default()
    };

    let r = xy_to_xyz(safe.red_xy);
    let g = xy_to_xyz(safe.green_xy);
    let b = xy_to_xyz(safe.blue_xy);
    let w = xy_to_xyz(safe.white_xy);

    let primaries_mat = [
        [r[0], g[0], b[0]],
        [r[1], g[1], b[1]],
        [r[2], g[2], b[2]],
    ];
    let Some(inv_p) = mat3_inv(&primaries_mat) else {
        return compute_pcs_matrices(&DisplayColorimetry::sdr_default());
    };
    let s = mat3_mul_vec(&inv_p, w);
    let rgb_to_xyz = [
        [r[0] * s[0], g[0] * s[1], b[0] * s[2]],
        [r[1] * s[0], g[1] * s[1], b[1] * s[2]],
        [r[2] * s[0], g[2] * s[1], b[2] * s[2]],
    ];

    let cone_src = mat3_mul_vec(&BRADFORD, w);
    let cone_dst = mat3_mul_vec(&BRADFORD, D50_XYZ);
    let scale = [
        [cone_dst[0] / cone_src[0].max(1e-9), 0.0, 0.0],
        [0.0, cone_dst[1] / cone_src[1].max(1e-9), 0.0],
        [0.0, 0.0, cone_dst[2] / cone_src[2].max(1e-9)],
    ];
    let chad = mat3_mul(&BRADFORD_INV, &mat3_mul(&scale, &BRADFORD));
    let adapted_rgb = mat3_mul(&chad, &rgb_to_xyz);
    (chad, adapted_rgb)
}

#[inline]
fn to_s15_fixed16(v: f64) -> i32 {
    (v * 65536.0)
        .round()
        .clamp(i32::MIN as f64, i32::MAX as f64) as i32
}

#[inline]
fn from_s15_fixed16(raw: i32) -> f64 {
    raw as f64 / 65536.0
}

fn push_u16_be(buf: &mut Vec<u8>, v: u16) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn push_u32_be(buf: &mut Vec<u8>, v: u32) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn push_i32_be(buf: &mut Vec<u8>, v: i32) {
    buf.extend_from_slice(&v.to_be_bytes());
}

fn make_mluc_tag(text: &str) -> Vec<u8> {
    let utf16: Vec<u16> = text.encode_utf16().collect();
    let str_len = (utf16.len() * 2) as u32;
    let mut out = Vec::with_capacity(28 + str_len as usize);
    out.extend_from_slice(b"mluc");
    push_u32_be(&mut out, 0); // reserved
    push_u32_be(&mut out, 1); // record count
    push_u32_be(&mut out, 12); // record size
    out.extend_from_slice(b"enUS");
    push_u32_be(&mut out, str_len);
    push_u32_be(&mut out, 28); // offset from start of tag
    for u in utf16 {
        push_u16_be(&mut out, u);
    }
    out
}

fn make_xyz_tag(xyz: [f64; 3]) -> Vec<u8> {
    let mut out = Vec::with_capacity(20);
    out.extend_from_slice(b"XYZ ");
    push_u32_be(&mut out, 0);
    push_i32_be(&mut out, to_s15_fixed16(xyz[0]));
    push_i32_be(&mut out, to_s15_fixed16(xyz[1]));
    push_i32_be(&mut out, to_s15_fixed16(xyz[2]));
    out
}

fn make_sf32_tag(vals: &[f64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + vals.len() * 4);
    out.extend_from_slice(b"sf32");
    push_u32_be(&mut out, 0);
    for &v in vals {
        push_i32_be(&mut out, to_s15_fixed16(v));
    }
    out
}

fn make_srgb_para_trc_tag() -> Vec<u8> {
    // parametricCurveType functionType 3: Y = (a*X + b)^g for X >= d, else c*X
    let mut out = Vec::with_capacity(32);
    out.extend_from_slice(b"para");
    push_u32_be(&mut out, 0);
    push_u16_be(&mut out, 3);
    push_u16_be(&mut out, 0);
    push_i32_be(&mut out, to_s15_fixed16(2.4));
    push_i32_be(&mut out, to_s15_fixed16(1.0 / 1.055));
    push_i32_be(&mut out, to_s15_fixed16(0.055 / 1.055));
    push_i32_be(&mut out, to_s15_fixed16(1.0 / 12.92));
    push_i32_be(&mut out, to_s15_fixed16(0.04045));
    out
}

fn make_mhc2_tag(lut: &[f64], min_nits: f64, max_nits: f64) -> Vec<u8> {
    let n = lut.len() as u32;
    let lut_block_len = 8 + n * 4;
    let matrix_offset = 36u32;
    let lut0_offset = matrix_offset + 48;
    let lut1_offset = lut0_offset + lut_block_len;
    let lut2_offset = lut1_offset + lut_block_len;

    let mut out = Vec::with_capacity((lut2_offset + lut_block_len) as usize);
    out.extend_from_slice(b"MHC2");
    push_u32_be(&mut out, 0); // reserved
    push_u32_be(&mut out, n);
    push_i32_be(&mut out, to_s15_fixed16(min_nits.max(0.0)));
    push_i32_be(&mut out, to_s15_fixed16(max_nits.max(1.0)));
    push_u32_be(&mut out, matrix_offset);
    push_u32_be(&mut out, lut0_offset);
    push_u32_be(&mut out, lut1_offset);
    push_u32_be(&mut out, lut2_offset);

    // 3x4 identity matrix
    let identity_3x4 = [
        1.0, 0.0, 0.0, 0.0,
        0.0, 1.0, 0.0, 0.0,
        0.0, 0.0, 1.0, 0.0,
    ];
    for v in identity_3x4 {
        push_i32_be(&mut out, to_s15_fixed16(v));
    }

    // 3 identical sf32 1D LUT blocks (R, G, B)
    for _ in 0..3 {
        out.extend_from_slice(b"sf32");
        push_u32_be(&mut out, 0);
        for &y in lut {
            push_i32_be(&mut out, to_s15_fixed16(y.clamp(0.0, 1.0)));
        }
    }
    out
}

fn make_vcgt_tag(lut: &[f64]) -> Vec<u8> {
    let n = lut.len() as u16;
    let mut out = Vec::with_capacity(18 + (n as usize) * 3 * 2);
    out.extend_from_slice(b"vcgt");
    push_u32_be(&mut out, 0); // reserved
    push_u32_be(&mut out, 0); // gammaType = table (0)
    push_u16_be(&mut out, 3); // channels
    push_u16_be(&mut out, n); // entryCount
    push_u16_be(&mut out, 2); // entrySize (u16)
    for _ in 0..3 {
        for &y in lut {
            let v = (y.clamp(0.0, 1.0) * 65535.0).round() as u16;
            push_u16_be(&mut out, v);
        }
    }
    out
}

/// Selects which calibration LUT tag to embed. Never emit both `vcgt` and `MHC2` in the same
/// profile: Windows 11 applies `MHC2` in the compositor pipeline *and* legacy `vcgt`/`SetDeviceGammaRamp`
/// on top, which would double-apply the curve (`F(F(x))`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IccTagKind {
    /// Legacy SDR (ACM off): `vcgt` only, no `MHC2`.
    VcgtOnly,
    /// HDR or Windows 11 SDR with ACM enabled: `MHC2` only, no `vcgt`.
    Mhc2Only,
}

/// Builds a valid ICC v4.3 `.icm` profile containing either `vcgt` OR `MHC2` (never both).
pub fn build_icc_profile(
    description: &str,
    mode: ImageProfileMode,
    tag_kind: IccTagKind,
    lut: &[f64],
    colorimetry: &DisplayColorimetry,
) -> Vec<u8> {
    let (chad, adapted_rgb) = compute_pcs_matrices(colorimetry);
    let r_xyz = [adapted_rgb[0][0], adapted_rgb[1][0], adapted_rgb[2][0]];
    let g_xyz = [adapted_rgb[0][1], adapted_rgb[1][1], adapted_rgb[2][1]];
    let b_xyz = [adapted_rgb[0][2], adapted_rgb[1][2], adapted_rgb[2][2]];
    let chad_flat = [
        chad[0][0], chad[0][1], chad[0][2],
        chad[1][0], chad[1][1], chad[1][2],
        chad[2][0], chad[2][1], chad[2][2],
    ];

    let min_nits = if mode == ImageProfileMode::Hdr {
        colorimetry.min_nits.max(0.0)
    } else {
        0.0
    };
    let max_nits = if mode == ImageProfileMode::Hdr {
        colorimetry.max_nits.max(50.0)
    } else {
        colorimetry.max_nits.max(80.0)
    };

    let trc_payload = make_srgb_para_trc_tag();
    let mut tags: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"desc", make_mluc_tag(description)),
        (*b"cprt", make_mluc_tag("Generated by OLED Veil")),
        (*b"wtpt", make_xyz_tag(D50_XYZ)),
        (*b"chad", make_sf32_tag(&chad_flat)),
        (*b"rXYZ", make_xyz_tag(r_xyz)),
        (*b"gXYZ", make_xyz_tag(g_xyz)),
        (*b"bXYZ", make_xyz_tag(b_xyz)),
        (*b"rTRC", trc_payload.clone()),
        (*b"gTRC", trc_payload.clone()),
        (*b"bTRC", trc_payload),
        (*b"lumi", make_xyz_tag([0.0, max_nits, 0.0])),
    ];
    match tag_kind {
        IccTagKind::VcgtOnly => tags.push((*b"vcgt", make_vcgt_tag(lut))),
        IccTagKind::Mhc2Only => tags.push((*b"MHC2", make_mhc2_tag(lut, min_nits, max_nits))),
    }

    let tag_count = tags.len() as u32;
    let table_start = 128usize;
    let data_start = table_start + 4 + (tags.len() * 12);

    let mut out = vec![0u8; data_start];
    // 128-byte ICC v4.3 header
    out[4..8].copy_from_slice(b"MSFT"); // Preferred CMM
    out[8..12].copy_from_slice(&0x0430_0000u32.to_be_bytes()); // v4.3.0.0
    out[12..16].copy_from_slice(b"mntr"); // Display device class
    out[16..20].copy_from_slice(b"RGB "); // Data color space
    out[20..24].copy_from_slice(b"XYZ "); // PCS
    // Creation date/time: 2026-01-01 00:00:00
    out[24..26].copy_from_slice(&2026u16.to_be_bytes());
    out[26..28].copy_from_slice(&1u16.to_be_bytes());
    out[28..30].copy_from_slice(&1u16.to_be_bytes());
    out[36..40].copy_from_slice(b"acsp"); // Profile file signature
    out[40..44].copy_from_slice(b"MSFT"); // Primary platform
    // PCS illuminant D50
    out[68..72].copy_from_slice(&to_s15_fixed16(D50_XYZ[0]).to_be_bytes());
    out[72..76].copy_from_slice(&to_s15_fixed16(D50_XYZ[1]).to_be_bytes());
    out[76..80].copy_from_slice(&to_s15_fixed16(D50_XYZ[2]).to_be_bytes());
    out[80..84].copy_from_slice(b"VEIL"); // Creator

    out[table_start..table_start + 4].copy_from_slice(&tag_count.to_be_bytes());

    for (idx, (sig, payload)) in tags.into_iter().enumerate() {
        let offset = out.len() as u32;
        let size = payload.len() as u32;
        out.extend_from_slice(&payload);
        while out.len() % 4 != 0 {
            out.push(0);
        }
        let rec = table_start + 4 + idx * 12;
        out[rec..rec + 4].copy_from_slice(&sig);
        out[rec + 4..rec + 8].copy_from_slice(&offset.to_be_bytes());
        out[rec + 8..rec + 12].copy_from_slice(&size.to_be_bytes());
    }

    let total_size = out.len() as u32;
    out[0..4].copy_from_slice(&total_size.to_be_bytes());
    out
}

fn read_u32_be(bytes: &[u8], off: usize) -> Option<u32> {
    let s = bytes.get(off..off + 4)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

fn read_i32_be(bytes: &[u8], off: usize) -> Option<i32> {
    let s = bytes.get(off..off + 4)?;
    Some(i32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

/// Lightweight parser extracting min/max nits and primaries from an existing `.icm`/`.icc` file.
pub fn extract_metadata_from_icc(bytes: &[u8]) -> Option<DisplayColorimetry> {
    if bytes.len() < 132 || &bytes[36..40] != b"acsp" {
        return None;
    }
    let tag_count = read_u32_be(bytes, 128)? as usize;
    if tag_count > 512 || 132 + tag_count * 12 > bytes.len() {
        return None;
    }

    let mut out = DisplayColorimetry::hdr_default();
    let mut found_nits = false;
    let mut r_xyz: Option<[f64; 3]> = None;
    let mut g_xyz: Option<[f64; 3]> = None;
    let mut b_xyz: Option<[f64; 3]> = None;
    let mut chad_mat: Option<[[f64; 3]; 3]> = None;

    for i in 0..tag_count {
        let rec = 132 + i * 12;
        let sig = &bytes[rec..rec + 4];
        let off = read_u32_be(bytes, rec + 4)? as usize;
        let size = read_u32_be(bytes, rec + 8)? as usize;
        let tag = bytes.get(off..off.saturating_add(size))?;

        match sig {
            b"MHC2" if tag.len() >= 20 && &tag[0..4] == b"MHC2" => {
                let min_n = from_s15_fixed16(read_i32_be(tag, 12)?);
                let max_n = from_s15_fixed16(read_i32_be(tag, 16)?);
                if min_n.is_finite() && max_n.is_finite() && max_n >= 50.0 {
                    out.min_nits = min_n.clamp(0.0, 10.0);
                    out.max_nits = max_n.clamp(50.0, 10000.0);
                    found_nits = true;
                }
            }
            b"lumi" if !found_nits && tag.len() >= 20 && &tag[0..4] == b"XYZ " => {
                let max_n = from_s15_fixed16(read_i32_be(tag, 12)?);
                if max_n.is_finite() && max_n >= 50.0 {
                    out.max_nits = max_n.clamp(50.0, 10000.0);
                    found_nits = true;
                }
            }
            b"rXYZ" | b"gXYZ" | b"bXYZ" if tag.len() >= 20 && &tag[0..4] == b"XYZ " => {
                let xyz = [
                    from_s15_fixed16(read_i32_be(tag, 8)?),
                    from_s15_fixed16(read_i32_be(tag, 12)?),
                    from_s15_fixed16(read_i32_be(tag, 16)?),
                ];
                match sig {
                    b"rXYZ" => r_xyz = Some(xyz),
                    b"gXYZ" => g_xyz = Some(xyz),
                    _ => b_xyz = Some(xyz),
                }
            }
            b"chad" if tag.len() >= 44 && &tag[0..4] == b"sf32" => {
                let mut m = [[0.0; 3]; 3];
                for r in 0..3 {
                    for c in 0..3 {
                        m[r][c] = from_s15_fixed16(read_i32_be(tag, 8 + (r * 3 + c) * 4)?);
                    }
                }
                chad_mat = Some(m);
            }
            _ => {}
        }
    }

    if let (Some(mut r), Some(mut g), Some(mut b)) = (r_xyz, g_xyz, b_xyz) {
        let mut white_xyz = D50_XYZ;
        if let Some(chad) = chad_mat {
            if let Some(inv_chad) = mat3_inv(&chad) {
                r = mat3_mul_vec(&inv_chad, r);
                g = mat3_mul_vec(&inv_chad, g);
                b = mat3_mul_vec(&inv_chad, b);
                white_xyz = mat3_mul_vec(&inv_chad, D50_XYZ);
            }
        }
        let to_xy = |v: [f64; 3]| -> Option<[f64; 2]> {
            let sum = v[0] + v[1] + v[2];
            if sum <= 1e-6 {
                None
            } else {
                Some([v[0] / sum, v[1] / sum])
            }
        };
        if let (Some(rx), Some(gx), Some(bx), Some(wx)) =
            (to_xy(r), to_xy(g), to_xy(b), to_xy(white_xyz))
        {
            let candidate = DisplayColorimetry {
                red_xy: rx,
                green_xy: gx,
                blue_xy: bx,
                white_xy: wx,
                ..out
            };
            if candidate.has_valid_primaries() {
                out = candidate;
            }
        }
    }

    if found_nits || r_xyz.is_some() {
        Some(out)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_tag<'a>(bytes: &'a [u8], target: &[u8; 4]) -> Option<&'a [u8]> {
        let count = read_u32_be(bytes, 128)? as usize;
        for i in 0..count {
            let rec = 132 + i * 12;
            if &bytes[rec..rec + 4] == target {
                let off = read_u32_be(bytes, rec + 4)? as usize;
                let size = read_u32_be(bytes, rec + 8)? as usize;
                return bytes.get(off..off + size);
            }
        }
        None
    }

    #[test]
    fn builds_valid_sdr_and_hdr_profiles_and_roundtrips_metadata() {
        let lut: Vec<f64> = (0..1024).map(|i| i as f64 / 1023.0).collect();
        let col = DisplayColorimetry {
            red_xy: [0.68, 0.31],
            green_xy: [0.26, 0.69],
            blue_xy: [0.15, 0.05],
            white_xy: [0.3127, 0.3290],
            min_nits: 0.0005,
            max_nits: 1050.0,
        };

        let sdr = build_icc_profile(
            "OLED Veil Test SDR",
            ImageProfileMode::Sdr,
            IccTagKind::VcgtOnly,
            &lut,
            &col,
        );
        assert_eq!(&sdr[36..40], b"acsp");
        assert_eq!(sdr.len() % 4, 0);
        assert!(find_tag(&sdr, b"vcgt").is_some());
        assert!(find_tag(&sdr, b"MHC2").is_none());

        let hdr = build_icc_profile(
            "OLED Veil Test HDR",
            ImageProfileMode::Hdr,
            IccTagKind::Mhc2Only,
            &lut,
            &col,
        );
        assert_eq!(&hdr[36..40], b"acsp");
        assert_eq!(hdr.len() % 4, 0);
        assert!(find_tag(&hdr, b"vcgt").is_none());
        let mhc2 = find_tag(&hdr, b"MHC2").unwrap();
        assert_eq!(read_u32_be(mhc2, 8), Some(1024));

        let parsed = extract_metadata_from_icc(&hdr).unwrap();
        assert!((parsed.min_nits - 0.0005).abs() < 0.001);
        assert!((parsed.max_nits - 1050.0).abs() < 0.1);
        assert!((parsed.red_xy[0] - 0.68).abs() < 0.002);
        assert!((parsed.green_xy[1] - 0.69).abs() < 0.002);
    }
}
