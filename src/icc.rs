//! ICC profiles generated in code (no third-party profile files): an sRGB
//! display profile, a gray profile and a CMYK printer profile with naive
//! separations that match what viewers do for DeviceCMYK.

fn be32(v: u32) -> [u8; 4] {
    v.to_be_bytes()
}

fn s15(v: f64) -> [u8; 4] {
    ((v * 65536.0).round() as i32).to_be_bytes()
}

fn xyz_tag(x: f64, y: f64, z: f64) -> Vec<u8> {
    let mut t = b"XYZ \0\0\0\0".to_vec();
    t.extend_from_slice(&s15(x));
    t.extend_from_slice(&s15(y));
    t.extend_from_slice(&s15(z));
    t
}

fn desc_tag(s: &str) -> Vec<u8> {
    let mut t = b"desc\0\0\0\0".to_vec();
    t.extend_from_slice(&be32(s.len() as u32 + 1));
    t.extend_from_slice(s.as_bytes());
    t.push(0);
    t.extend_from_slice(&[0; 4]); // unicode language
    t.extend_from_slice(&[0; 4]); // unicode count
    t.extend_from_slice(&[0; 2]); // scriptcode code
    t.push(0); // scriptcode count
    t.extend_from_slice(&[0; 67]);
    t
}

fn text_tag(s: &str) -> Vec<u8> {
    let mut t = b"text\0\0\0\0".to_vec();
    t.extend_from_slice(s.as_bytes());
    t.push(0);
    t
}

fn srgb_to_linear(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(v: f64) -> f64 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.0031308 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

fn curve_tag() -> Vec<u8> {
    let n = 1024;
    let mut t = b"curv\0\0\0\0".to_vec();
    t.extend_from_slice(&be32(n));
    for i in 0..n {
        let v = srgb_to_linear(i as f64 / (n - 1) as f64);
        t.extend_from_slice(&((v * 65535.0).round() as u16).to_be_bytes());
    }
    t
}

fn assemble(
    class: &[u8; 4],
    space: &[u8; 4],
    pcs: &[u8; 4],
    tags: Vec<([u8; 4], Vec<u8>)>,
) -> Vec<u8> {
    let n = tags.len();
    let mut offset = 128 + 4 + 12 * n;
    let mut table = Vec::new();
    let mut body = Vec::new();
    // identical tag data (e.g. shared TRCs) is stored once
    let mut placed: Vec<(Vec<u8>, usize)> = Vec::new();
    for (sig, data) in &tags {
        let at = if let Some((_, o)) = placed.iter().find(|(d, _)| d == data) {
            *o
        } else {
            let o = offset;
            body.extend_from_slice(data);
            while body.len() % 4 != 0 {
                body.push(0);
            }
            offset = 128 + 4 + 12 * n + body.len();
            placed.push((data.clone(), o));
            o
        };
        table.extend_from_slice(sig);
        table.extend_from_slice(&be32(at as u32));
        table.extend_from_slice(&be32(data.len() as u32));
    }
    let total = 128 + 4 + 12 * n + body.len();
    let mut h = Vec::with_capacity(total);
    h.extend_from_slice(&be32(total as u32));
    h.extend_from_slice(&[0; 4]); // preferred CMM
    h.extend_from_slice(&be32(0x0210_0000)); // version 2.1
    h.extend_from_slice(class);
    h.extend_from_slice(space);
    h.extend_from_slice(pcs);
    // date 2026-11-30 00:00:00
    for v in [2026u16, 11, 30, 0, 0, 0] {
        h.extend_from_slice(&v.to_be_bytes());
    }
    h.extend_from_slice(b"acsp");
    h.extend_from_slice(&[0; 4]); // platform
    h.extend_from_slice(&[0; 4]); // flags
    h.extend_from_slice(&[0; 4]); // manufacturer
    h.extend_from_slice(&[0; 4]); // model
    h.extend_from_slice(&[0; 8]); // attributes
    h.extend_from_slice(&be32(0)); // intent perceptual
    h.extend_from_slice(&s15(0.9642));
    h.extend_from_slice(&s15(1.0));
    h.extend_from_slice(&s15(0.8249));
    h.extend_from_slice(&[0; 4]); // creator
    h.extend_from_slice(&[0; 16]); // id
    h.extend_from_slice(&[0; 28]);
    assert_eq!(h.len(), 128);
    h.extend_from_slice(&be32(n as u32));
    h.extend_from_slice(&table);
    h.extend_from_slice(&body);
    h
}

/// sRGB IEC61966-2.1 display profile, D50-adapted primaries.
pub fn srgb() -> Vec<u8> {
    let trc = curve_tag();
    assemble(
        b"mntr",
        b"RGB ",
        b"XYZ ",
        vec![
            (*b"desc", desc_tag("sRGB IEC61966-2.1 (Aspic)")),
            (*b"cprt", text_tag("No copyright, use freely")),
            (*b"wtpt", xyz_tag(0.9642, 1.0, 0.8249)),
            (*b"rXYZ", xyz_tag(0.4361, 0.2225, 0.0139)),
            (*b"gXYZ", xyz_tag(0.3851, 0.7169, 0.0971)),
            (*b"bXYZ", xyz_tag(0.1431, 0.0606, 0.7141)),
            (*b"rTRC", trc.clone()),
            (*b"gTRC", trc.clone()),
            (*b"bTRC", trc),
        ],
    )
}

/// Gray profile with the sRGB tone curve.
pub fn gray() -> Vec<u8> {
    assemble(
        b"mntr",
        b"GRAY",
        b"XYZ ",
        vec![
            (*b"desc", desc_tag("Gray sRGB TRC (Aspic)")),
            (*b"cprt", text_tag("No copyright, use freely")),
            (*b"wtpt", xyz_tag(0.9642, 1.0, 0.8249)),
            (*b"kTRC", curve_tag()),
        ],
    )
}

fn srgb_to_lab(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let (r, g, b) = (srgb_to_linear(r), srgb_to_linear(g), srgb_to_linear(b));
    let x = 0.4361 * r + 0.3851 * g + 0.1431 * b;
    let y = 0.2225 * r + 0.7169 * g + 0.0606 * b;
    let z = 0.0139 * r + 0.0971 * g + 0.7141 * b;
    let f = |t: f64| {
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            (24389.0 / 27.0 * t + 16.0) / 116.0
        }
    };
    let (fx, fy, fz) = (f(x / 0.9642), f(y / 1.0), f(z / 0.8249));
    (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))
}

fn lab_to_srgb(l: f64, a: f64, b: f64) -> (f64, f64, f64) {
    let fy = (l + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let inv = |t: f64| {
        if t.powi(3) > 216.0 / 24389.0 {
            t.powi(3)
        } else {
            (116.0 * t - 16.0) * 27.0 / 24389.0
        }
    };
    let (x, y, z) = (inv(fx) * 0.9642, inv(fy), inv(fz) * 0.8249);
    // inverse of the D50 matrix above
    let r = 3.1339 * x - 1.6169 * y - 0.4906 * z;
    let g = -0.9788 * x + 1.9161 * y + 0.0335 * z;
    let bb = 0.0719 * x - 0.2290 * y + 1.4052 * z;
    (linear_to_srgb(r), linear_to_srgb(g), linear_to_srgb(bb))
}

/// v2 16-bit Lab encoding.
fn enc_lab(l: f64, a: f64, b: f64) -> [u16; 3] {
    let l = (l.clamp(0.0, 100.0) / 100.0 * 65280.0).round() as u16;
    let a = ((a.clamp(-128.0, 127.996) + 128.0) * 256.0).round() as u16;
    let b = ((b.clamp(-128.0, 127.996) + 128.0) * 256.0).round() as u16;
    [l, a, b]
}

fn lut16(inputs: usize, outputs: usize, grid: usize, f: impl Fn(&[f64]) -> Vec<f64>) -> Vec<u8> {
    let mut t = b"mft2\0\0\0\0".to_vec();
    t.push(inputs as u8);
    t.push(outputs as u8);
    t.push(grid as u8);
    t.push(0);
    for i in 0..9 {
        let v = if i % 4 == 0 { 1.0 } else { 0.0 };
        t.extend_from_slice(&s15(v));
    }
    t.extend_from_slice(&2u16.to_be_bytes()); // input table entries
    t.extend_from_slice(&2u16.to_be_bytes()); // output table entries
    for _ in 0..inputs {
        t.extend_from_slice(&0u16.to_be_bytes());
        t.extend_from_slice(&65535u16.to_be_bytes());
    }
    let total = grid.pow(inputs as u32);
    let mut idx = vec![0usize; inputs];
    for _ in 0..total {
        let x: Vec<f64> = idx.iter().map(|&i| i as f64 / (grid - 1) as f64).collect();
        let y = f(&x);
        for v in y {
            t.extend_from_slice(&((v.clamp(0.0, 1.0) * 65535.0).round() as u16).to_be_bytes());
        }
        // increment, last input varies fastest
        for d in (0..inputs).rev() {
            idx[d] += 1;
            if idx[d] < grid {
                break;
            }
            idx[d] = 0;
        }
    }
    for _ in 0..outputs {
        t.extend_from_slice(&0u16.to_be_bytes());
        t.extend_from_slice(&65535u16.to_be_bytes());
    }
    t
}

/// DeviceCMYK to RGB the way PDF viewers do it without a profile: a
/// multilinear blend of the 16 ink corners measured on SWOP-like press
/// output (the same model xpdf/poppler use, close to Acrobat's default).
pub fn cmyk_to_rgb(c: f64, m: f64, y: f64, k: f64) -> (f64, f64, f64) {
    let (c1, m1, y1, k1) = (1.0 - c, 1.0 - m, 1.0 - y, 1.0 - k);
    // (weight, r, g, b) per corner: c m y k
    let corners: [(f64, f64, f64, f64); 16] = [
        (c1 * m1 * y1 * k1, 1.0, 1.0, 1.0),
        (c1 * m1 * y1 * k, 0.1373, 0.1216, 0.1255),
        (c1 * m1 * y * k1, 1.0, 0.9490, 0.0),
        (c1 * m1 * y * k, 0.1098, 0.1020, 0.0),
        (c1 * m * y1 * k1, 0.9255, 0.0, 0.5490),
        (c1 * m * y1 * k, 0.1412, 0.0, 0.0),
        (c1 * m * y * k1, 0.9294, 0.1098, 0.1412),
        (c1 * m * y * k, 0.1333, 0.0, 0.0),
        (c * m1 * y1 * k1, 0.0, 0.6784, 0.9373),
        (c * m1 * y1 * k, 0.0, 0.0588, 0.1412),
        (c * m1 * y * k1, 0.0, 0.6510, 0.3137),
        (c * m1 * y * k, 0.0, 0.0745, 0.0),
        (c * m * y1 * k1, 0.1804, 0.1922, 0.5725),
        (c * m * y1 * k, 0.0, 0.0, 0.0078),
        (c * m * y * k1, 0.2118, 0.2119, 0.2235),
        (c * m * y * k, 0.0, 0.0, 0.0),
    ];
    let mut rgb = (0.0, 0.0, 0.0);
    for (w, r, g, b) in corners {
        rgb.0 += w * r;
        rgb.1 += w * g;
        rgb.2 += w * b;
    }
    rgb
}

/// CMYK printer profile reproducing what viewers show for DeviceCMYK.
pub fn cmyk() -> Vec<u8> {
    let a2b = lut16(4, 3, 11, |x| {
        let (c, m, y, k) = (x[0], x[1], x[2], x[3]);
        let (r, g, b) = cmyk_to_rgb(c, m, y, k);
        let (l, a, bb) = srgb_to_lab(r, g, b);
        enc_lab(l, a, bb)
            .iter()
            .map(|&v| v as f64 / 65535.0)
            .collect()
    });
    let b2a = lut16(3, 4, 17, |x| {
        let l = x[0] * 65535.0 / 65280.0 * 100.0;
        let a = x[1] * 65535.0 / 256.0 - 128.0;
        let b = x[2] * 65535.0 / 256.0 - 128.0;
        let (r, g, bl) = lab_to_srgb(l, a, b);
        let k = 1.0 - r.max(g).max(bl);
        if k >= 1.0 {
            return vec![0.0, 0.0, 0.0, 1.0];
        }
        vec![
            (1.0 - r - k) / (1.0 - k),
            (1.0 - g - k) / (1.0 - k),
            (1.0 - bl - k) / (1.0 - k),
            k,
        ]
    });
    let gamt = lut16(3, 1, 2, |_| vec![0.0]);
    assemble(
        b"prtr",
        b"CMYK",
        b"Lab ",
        vec![
            (*b"desc", desc_tag("Naive CMYK (Aspic)")),
            (*b"cprt", text_tag("No copyright, use freely")),
            (*b"wtpt", xyz_tag(0.9642, 1.0, 0.8249)),
            (*b"A2B0", a2b.clone()),
            (*b"A2B1", a2b.clone()),
            (*b"A2B2", a2b),
            (*b"B2A0", b2a.clone()),
            (*b"B2A1", b2a.clone()),
            (*b"B2A2", b2a),
            (*b"gamt", gamt),
        ],
    )
}

/// Basic facts read from an ICC profile header.
#[derive(Debug, Clone)]
pub struct IccInfo {
    pub major: u8,
    pub class: [u8; 4],
    pub space: [u8; 4],
    pub components: usize,
}

pub fn info(p: &[u8]) -> Option<IccInfo> {
    if p.len() < 132 || &p[36..40] != b"acsp" {
        return None;
    }
    let size = u32::from_be_bytes(p[0..4].try_into().ok()?) as usize;
    if size > p.len() + 4 || size < 132 {
        return None;
    }
    let mut class = [0; 4];
    class.copy_from_slice(&p[12..16]);
    let mut space = [0; 4];
    space.copy_from_slice(&p[16..20]);
    let components = match &space {
        b"GRAY" => 1,
        b"RGB " | b"Lab " | b"XYZ " => 3,
        b"CMYK" => 4,
        _ => 0,
    };
    Some(IccInfo {
        major: p[8],
        class,
        space,
        components,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profiles_parse() {
        for p in [srgb(), gray(), cmyk()] {
            let i = info(&p).unwrap();
            assert_eq!(i.major, 2);
            assert_eq!(
                u32::from_be_bytes(p[0..4].try_into().unwrap()) as usize,
                p.len()
            );
        }
        assert_eq!(info(&cmyk()).unwrap().components, 4);
    }
}
