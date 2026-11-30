//! JPEG 2000 images: PDF/A wants JP2 files with a proper header. Raw
//! codestreams (and JP2 files without a usable colour box) are wrapped in a
//! fresh JP2 container built from the codestream's SIZ marker. The pixels are
//! not touched.

fn be16(d: &[u8], o: usize) -> Option<u32> {
    Some(u16::from_be_bytes([*d.get(o)?, *d.get(o + 1)?]) as u32)
}
fn be32(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes([
        *d.get(o)?,
        *d.get(o + 1)?,
        *d.get(o + 2)?,
        *d.get(o + 3)?,
    ]))
}

pub struct Siz {
    pub width: u32,
    pub height: u32,
    pub comps: u32,
    /// per-component (depth, signed)
    pub depths: Vec<(u8, bool)>,
}

pub fn parse_siz(cs: &[u8]) -> Option<Siz> {
    if cs.get(0..4)? != [0xFF, 0x4F, 0xFF, 0x51] {
        return None;
    }
    let p = 4;
    let xsiz = be32(cs, p + 4)?;
    let ysiz = be32(cs, p + 8)?;
    let xo = be32(cs, p + 12)?;
    let yo = be32(cs, p + 16)?;
    let c = be16(cs, p + 36)?;
    let mut depths = Vec::new();
    for i in 0..c as usize {
        let s = *cs.get(p + 38 + i * 3)?;
        depths.push(((s & 0x7f) + 1, s & 0x80 != 0));
    }
    Some(Siz {
        width: xsiz.saturating_sub(xo),
        height: ysiz.saturating_sub(yo),
        comps: c,
        depths,
    })
}

/// Find the codestream inside a JP2 file (jp2c box) or return the input if
/// it already is one.
pub fn codestream(d: &[u8]) -> Option<&[u8]> {
    if d.starts_with(&[0xFF, 0x4F]) {
        return Some(d);
    }
    let mut p = 0;
    while p + 8 <= d.len() {
        let mut len = be32(d, p)? as usize;
        let ty = &d[p + 4..p + 8];
        let mut hdr = 8;
        if len == 1 {
            len = u64::from_be_bytes(d.get(p + 8..p + 16)?.try_into().ok()?) as usize;
            hdr = 16;
        } else if len == 0 {
            len = d.len() - p;
        }
        if ty == b"jp2c" {
            return d.get(p + hdr..(p + len).min(d.len()));
        }
        if len < hdr {
            return None;
        }
        p += len;
    }
    None
}

/// Does the JP2 header have exactly what PDF/A needs?
fn header_ok(d: &[u8]) -> bool {
    if !d.starts_with(&[0, 0, 0, 0x0C, 0x6A, 0x50, 0x20, 0x20]) {
        return false;
    }
    // look for a colr box with METH 1/2/3 and an ihdr with BPC != 255
    let find = |tag: &[u8]| d.windows(4).position(|w| w == tag);
    match (find(b"ihdr"), find(b"colr")) {
        (Some(i), Some(c)) => {
            let nc = be16(d, i + 12).unwrap_or(0);
            let bpc = *d.get(i + 14).unwrap_or(&255);
            let meth = *d.get(c + 4).unwrap_or(&0);
            (nc == 1 || nc == 3 || nc == 4) && bpc != 255 && (1..=3).contains(&meth)
        }
        _ => false,
    }
}

/// Return a rewritten JP2 when the input needs one.
pub fn fix(d: &[u8]) -> Option<Vec<u8>> {
    if header_ok(d) {
        return None;
    }
    let cs = codestream(d)?;
    let siz = parse_siz(cs)?;
    if !matches!(siz.comps, 1 | 3 | 4) {
        return None;
    }
    let (d0, s0) = siz.depths[0];
    if siz.depths.iter().any(|&x| x != (d0, s0)) || d0 > 38 {
        return None;
    }
    let enumcs: u32 = match siz.comps {
        1 => 17,
        3 => 16,
        _ => 12,
    };
    let mut out = Vec::with_capacity(cs.len() + 80);
    out.extend_from_slice(&[
        0, 0, 0, 0x0C, 0x6A, 0x50, 0x20, 0x20, 0x0D, 0x0A, 0x87, 0x0A,
    ]);
    out.extend_from_slice(&20u32.to_be_bytes());
    out.extend_from_slice(b"ftypjp2 \0\0\0\0jp2 ");
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&22u32.to_be_bytes());
    ihdr.extend_from_slice(b"ihdr");
    ihdr.extend_from_slice(&siz.height.to_be_bytes());
    ihdr.extend_from_slice(&siz.width.to_be_bytes());
    ihdr.extend_from_slice(&(siz.comps as u16).to_be_bytes());
    ihdr.push((d0 - 1) | if s0 { 0x80 } else { 0 });
    ihdr.extend_from_slice(&[7, 0, 0]);
    let mut colr = Vec::new();
    colr.extend_from_slice(&15u32.to_be_bytes());
    colr.extend_from_slice(b"colr");
    colr.extend_from_slice(&[1, 0, 0]);
    colr.extend_from_slice(&enumcs.to_be_bytes());
    out.extend_from_slice(&((8 + ihdr.len() + colr.len()) as u32).to_be_bytes());
    out.extend_from_slice(b"jp2h");
    out.extend_from_slice(&ihdr);
    out.extend_from_slice(&colr);
    out.extend_from_slice(&((8 + cs.len()) as u32).to_be_bytes());
    out.extend_from_slice(b"jp2c");
    out.extend_from_slice(cs);
    Some(out)
}
