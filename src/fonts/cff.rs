//! CFF fonts (FontFile3 Type1C / CIDFontType0C): reading widths, charsets and
//! encodings, and rewriting the font with patched widths and extra glyphs.

use super::data::{CFF_STRINGS, STANDARD_ENCODING};
use crate::convert::Ctx;
use crate::filters;
use crate::object::{ObjNum, Object, Stream};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug)]
pub enum Operand {
    Int(i32),
    Real(Vec<u8>),
}

impl Operand {
    fn f(&self) -> f64 {
        match self {
            Operand::Int(i) => *i as f64,
            Operand::Real(r) => parse_real(r),
        }
    }
}

fn parse_real(nib: &[u8]) -> f64 {
    let mut s = String::new();
    for &b in nib {
        for n in [b >> 4, b & 15] {
            match n {
                0..=9 => s.push((b'0' + n) as char),
                0xa => s.push('.'),
                0xb => s.push('E'),
                0xc => s.push_str("E-"),
                0xe => s.push('-'),
                0xf => return s.parse().unwrap_or(0.0),
                _ => {}
            }
        }
    }
    s.parse().unwrap_or(0.0)
}

pub type DictEntries = Vec<(u16, Vec<Operand>)>;

fn parse_dict(d: &[u8]) -> DictEntries {
    let mut out = Vec::new();
    let mut ops = Vec::new();
    let mut i = 0;
    while i < d.len() {
        let b = d[i];
        match b {
            0..=21 => {
                let op = if b == 12 {
                    i += 1;
                    0x0C00 | *d.get(i).unwrap_or(&0) as u16
                } else {
                    b as u16
                };
                out.push((op, std::mem::take(&mut ops)));
                i += 1;
            }
            28 => {
                let v =
                    i16::from_be_bytes([*d.get(i + 1).unwrap_or(&0), *d.get(i + 2).unwrap_or(&0)])
                        as i32;
                ops.push(Operand::Int(v));
                i += 3;
            }
            29 => {
                let v = i32::from_be_bytes([
                    *d.get(i + 1).unwrap_or(&0),
                    *d.get(i + 2).unwrap_or(&0),
                    *d.get(i + 3).unwrap_or(&0),
                    *d.get(i + 4).unwrap_or(&0),
                ]);
                ops.push(Operand::Int(v));
                i += 5;
            }
            30 => {
                let s = i + 1;
                let mut e = s;
                while e < d.len() {
                    let x = d[e];
                    e += 1;
                    if x & 15 == 15 || x >> 4 == 15 {
                        break;
                    }
                }
                ops.push(Operand::Real(d[s..e].to_vec()));
                i = e;
            }
            32..=246 => {
                ops.push(Operand::Int(b as i32 - 139));
                i += 1;
            }
            247..=250 => {
                ops.push(Operand::Int(
                    (b as i32 - 247) * 256 + *d.get(i + 1).unwrap_or(&0) as i32 + 108,
                ));
                i += 2;
            }
            251..=254 => {
                ops.push(Operand::Int(
                    -(b as i32 - 251) * 256 - *d.get(i + 1).unwrap_or(&0) as i32 - 108,
                ));
                i += 2;
            }
            _ => i += 1,
        }
    }
    out
}

fn enc_int_fixed(out: &mut Vec<u8>, v: i32) {
    out.push(29);
    out.extend_from_slice(&v.to_be_bytes());
}

fn enc_dict_int(out: &mut Vec<u8>, v: i32) {
    if (-107..=107).contains(&v) {
        out.push((v + 139) as u8);
    } else if (108..=1131).contains(&v) {
        let v = v - 108;
        out.push((v / 256 + 247) as u8);
        out.push((v % 256) as u8);
    } else if (-1131..=-108).contains(&v) {
        let v = -v - 108;
        out.push((v / 256 + 251) as u8);
        out.push((v % 256) as u8);
    } else if (-32768..=32767).contains(&v) {
        out.push(28);
        out.extend_from_slice(&(v as i16).to_be_bytes());
    } else {
        enc_int_fixed(out, v);
    }
}

fn write_dict(entries: &DictEntries, fixed_ops: &[u16]) -> Vec<u8> {
    let mut out = Vec::new();
    for (op, args) in entries {
        for a in args {
            match a {
                Operand::Int(v) => {
                    if fixed_ops.contains(op) {
                        enc_int_fixed(&mut out, *v)
                    } else {
                        enc_dict_int(&mut out, *v)
                    }
                }
                Operand::Real(r) => {
                    out.push(30);
                    out.extend_from_slice(r);
                }
            }
        }
        if *op >= 0x0C00 {
            out.push(12);
            out.push((*op & 0xff) as u8);
        } else {
            out.push(*op as u8);
        }
    }
    out
}

/// Parse an INDEX at `pos`: returns (items, end position).
fn parse_index(d: &[u8], pos: usize) -> Option<(Vec<Vec<u8>>, usize)> {
    let count = u16::from_be_bytes([*d.get(pos)?, *d.get(pos + 1)?]) as usize;
    if count == 0 {
        return Some((Vec::new(), pos + 2));
    }
    let osz = *d.get(pos + 2)? as usize;
    if !(1..=4).contains(&osz) {
        return None;
    }
    let off_at = |i: usize| -> Option<usize> {
        let p = pos + 3 + i * osz;
        let mut v = 0usize;
        for k in 0..osz {
            v = (v << 8) | *d.get(p + k)? as usize;
        }
        Some(v)
    };
    let base = pos + 3 + (count + 1) * osz - 1;
    let mut items = Vec::with_capacity(count);
    for i in 0..count {
        let a = off_at(i)?;
        let b = off_at(i + 1)?;
        if b < a || base + b > d.len() {
            return None;
        }
        items.push(d[base + a..base + b].to_vec());
    }
    let end = base + off_at(count)?;
    Some((items, end))
}

fn write_index(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(items.len() as u16).to_be_bytes());
    if items.is_empty() {
        return out;
    }
    let total: usize = items.iter().map(|i| i.len()).sum::<usize>() + 1;
    let osz = if total < 0x100 {
        1
    } else if total < 0x10000 {
        2
    } else if total < 0x1000000 {
        3
    } else {
        4
    };
    out.push(osz as u8);
    let mut off = 1usize;
    let put = |out: &mut Vec<u8>, v: usize| {
        for k in (0..osz).rev() {
            out.push((v >> (8 * k)) as u8);
        }
    };
    put(&mut out, off);
    for it in items {
        off += it.len();
        put(&mut out, off);
    }
    for it in items {
        out.extend_from_slice(it);
    }
    out
}

fn get(d: &DictEntries, op: u16) -> Option<&Vec<Operand>> {
    d.iter().find(|(o, _)| *o == op).map(|(_, a)| a)
}

fn get_int(d: &DictEntries, op: u16) -> Option<i64> {
    get(d, op).and_then(|a| a.last()).map(|o| o.f() as i64)
}

pub struct PrivInfo {
    pub default_w: f64,
    pub nominal_w: f64,
    pub entries: DictEntries,
    /// raw block: Private DICT plus local Subrs that follow (relative layout kept)
    pub block: Vec<u8>,
    pub dict_size: usize,
    pub subrs: Vec<Vec<u8>>,
}

pub struct Cff {
    pub data: Vec<u8>,
    pub header: Vec<u8>,
    pub names: Vec<Vec<u8>>,
    pub top: DictEntries,
    pub strings: Vec<Vec<u8>>,
    pub gsubrs_raw: Vec<u8>,
    pub gsubrs: Vec<Vec<u8>>,
    pub charstrings: Vec<Vec<u8>>,
    /// gid -> SID (non-CID) or CID
    pub charset: Vec<u16>,
    pub encoding: Option<Vec<u8>>, // raw custom encoding bytes
    pub encoding_predef: Option<i64>,
    pub privs: Vec<PrivInfo>,
    pub fd_dicts: Vec<DictEntries>,
    pub fdselect: Vec<u8>,
}

fn parse_private(d: &[u8], size: usize, off: usize) -> Option<PrivInfo> {
    let pd = d.get(off..off + size)?;
    let entries = parse_dict(pd);
    let default_w = get(&entries, 20)
        .and_then(|a| a.last())
        .map(|o| o.f())
        .unwrap_or(0.0);
    let nominal_w = get(&entries, 21)
        .and_then(|a| a.last())
        .map(|o| o.f())
        .unwrap_or(0.0);
    let mut block_len = size;
    let mut subrs = Vec::new();
    if let Some(rel) = get_int(&entries, 19) {
        let at = off + rel as usize;
        if let Some((items, end)) = parse_index(d, at) {
            block_len = block_len.max(end - off);
            subrs = items;
        }
    }
    Some(PrivInfo {
        default_w,
        nominal_w,
        entries,
        block: d.get(off..off + block_len)?.to_vec(),
        dict_size: size,
        subrs,
    })
}

fn bias(n: usize) -> i32 {
    if n < 1240 {
        107
    } else if n < 33900 {
        1131
    } else {
        32768
    }
}

impl Cff {
    pub fn parse(d: &[u8]) -> Option<Cff> {
        if d.len() < 4 || d[0] != 1 {
            return None;
        }
        let hdr = d[2] as usize;
        let header = d.get(..hdr)?.to_vec();
        let (names, p1) = parse_index(d, hdr)?;
        let (tops, p2) = parse_index(d, p1)?;
        let (strings, p3) = parse_index(d, p2)?;
        let (gsubrs, p4) = parse_index(d, p3)?;
        let gsubrs_raw = d.get(p3..p4)?.to_vec();
        let top = parse_dict(tops.first()?);
        let cs_off = get_int(&top, 17)? as usize;
        let (charstrings, _) = parse_index(d, cs_off)?;
        let n = charstrings.len();
        let is_cid = get(&top, 0x0C1E).is_some();
        // charset
        let mut charset = vec![0u16; n];
        let cso = get_int(&top, 15).unwrap_or(0) as usize;
        if cso > 2 {
            let fmt = *d.get(cso)?;
            let mut p = cso + 1;
            let mut g = 1usize;
            match fmt {
                0 => {
                    while g < n {
                        charset[g] = u16::from_be_bytes([*d.get(p)?, *d.get(p + 1)?]);
                        p += 2;
                        g += 1;
                    }
                }
                1 | 2 => {
                    while g < n {
                        let first = u16::from_be_bytes([*d.get(p)?, *d.get(p + 1)?]);
                        let left = if fmt == 1 {
                            *d.get(p + 2)? as usize
                        } else {
                            u16::from_be_bytes([*d.get(p + 2)?, *d.get(p + 3)?]) as usize
                        };
                        p += if fmt == 1 { 3 } else { 4 };
                        for k in 0..=left {
                            if g >= n {
                                break;
                            }
                            charset[g] = first.wrapping_add(k as u16);
                            g += 1;
                        }
                    }
                }
                _ => return None,
            }
        } else if cso == 0 {
            // ISOAdobe: SIDs 1..228 in order
            for (g, c) in charset.iter_mut().enumerate().skip(1) {
                *c = g as u16;
            }
        }
        let mut encoding = None;
        let mut encoding_predef = None;
        if !is_cid {
            let eo = get_int(&top, 16).unwrap_or(0);
            if eo > 1 {
                let eo = eo as usize;
                let fmt = *d.get(eo)?;
                let mut len = match fmt & 0x7f {
                    0 => 2 + *d.get(eo + 1)? as usize,
                    1 => 2 + *d.get(eo + 1)? as usize * 2,
                    _ => return None,
                };
                if fmt & 0x80 != 0 {
                    let ns = *d.get(eo + len)? as usize;
                    len += 1 + ns * 3;
                }
                encoding = Some(d.get(eo..eo + len)?.to_vec());
            } else {
                encoding_predef = Some(eo);
            }
        }
        let mut privs = Vec::new();
        let mut fd_dicts = Vec::new();
        let mut fdselect = vec![0u8; n];
        if is_cid {
            let fda = get_int(&top, 0x0C24)? as usize;
            let (fds, _) = parse_index(d, fda)?;
            for f in &fds {
                let fdd = parse_dict(f);
                let pv = get(&fdd, 18)?;
                let (size, off) = (pv.first()?.f() as usize, pv.get(1)?.f() as usize);
                privs.push(parse_private(d, size, off)?);
                fd_dicts.push(fdd);
            }
            let fso = get_int(&top, 0x0C25)? as usize;
            match *d.get(fso)? {
                0 => {
                    for (g, slot) in fdselect.iter_mut().enumerate() {
                        *slot = *d.get(fso + 1 + g)?;
                    }
                }
                3 => {
                    let nr = u16::from_be_bytes([*d.get(fso + 1)?, *d.get(fso + 2)?]) as usize;
                    for r in 0..nr {
                        let p = fso + 3 + r * 3;
                        let first = u16::from_be_bytes([*d.get(p)?, *d.get(p + 1)?]) as usize;
                        let fd = *d.get(p + 2)?;
                        let next = u16::from_be_bytes([*d.get(p + 3)?, *d.get(p + 4)?]) as usize;
                        for slot in fdselect.iter_mut().take(next.min(n)).skip(first) {
                            *slot = fd;
                        }
                    }
                }
                _ => return None,
            }
        } else {
            let pv = get(&top, 18)?;
            let (size, off) = (pv.first()?.f() as usize, pv.get(1)?.f() as usize);
            privs.push(parse_private(d, size, off)?);
        }
        Some(Cff {
            data: d.to_vec(),
            header,
            names,
            top,
            strings,
            gsubrs_raw,
            gsubrs,
            charstrings,
            charset,
            encoding,
            encoding_predef,
            privs,
            fd_dicts,
            fdselect,
        })
    }

    pub fn is_cid(&self) -> bool {
        get(&self.top, 0x0C1E).is_some()
    }

    pub fn sid_name(&self, sid: u16) -> String {
        let s = sid as usize;
        if s < 391 {
            CFF_STRINGS[s].to_string()
        } else {
            self.strings
                .get(s - 391)
                .map(|b| String::from_utf8_lossy(b).into_owned())
                .unwrap_or_default()
        }
    }

    pub fn gid_by_name(&self, name: &str) -> Option<u16> {
        if self.is_cid() {
            return None;
        }
        (0..self.charset.len())
            .find(|&g| self.sid_name(self.charset[g]) == name)
            .map(|g| g as u16)
    }

    pub fn gid_by_cid(&self, cid: u32) -> Option<u16> {
        if cid == 0 {
            return Some(0);
        }
        self.charset
            .iter()
            .position(|&c| c as u32 == cid)
            .map(|g| g as u16)
    }

    fn priv_of(&self, gid: u16) -> &PrivInfo {
        let fd = *self.fdselect.get(gid as usize).unwrap_or(&0) as usize;
        self.privs.get(fd).unwrap_or(&self.privs[0])
    }

    /// Built-in encoding (code -> glyph name).
    /// Does the custom encoding use supplements (codes some readers ignore)?
    pub fn has_supplements(&self) -> bool {
        self.encoding
            .as_ref()
            .is_some_and(|e| e.first().is_some_and(|f| f & 0x80 != 0))
    }

    pub fn builtin_encoding(&self) -> Option<[Option<String>; 256]> {
        let mut out: [Option<String>; 256] = std::array::from_fn(|_| None);
        match (&self.encoding, self.encoding_predef) {
            (Some(e), _) => {
                let fmt = e[0];
                match fmt & 0x7f {
                    0 => {
                        let nc = e[1] as usize;
                        for g in 1..=nc {
                            if let Some(&code) = e.get(1 + g)
                                && g < self.charset.len()
                            {
                                out[code as usize] = Some(self.sid_name(self.charset[g]));
                            }
                        }
                    }
                    1 => {
                        let nr = e[1] as usize;
                        let mut g = 1;
                        for r in 0..nr {
                            let (Some(&first), Some(&left)) = (e.get(2 + r * 2), e.get(3 + r * 2))
                            else {
                                break;
                            };
                            for k in 0..=left as usize {
                                let code = first as usize + k;
                                if code < 256 && g < self.charset.len() {
                                    out[code] = Some(self.sid_name(self.charset[g]));
                                }
                                g += 1;
                            }
                        }
                    }
                    _ => {}
                }
                if fmt & 0x80 != 0 {
                    let base = match fmt & 0x7f {
                        0 => 2 + e[1] as usize,
                        _ => 2 + e[1] as usize * 2,
                    };
                    let ns = *e.get(base).unwrap_or(&0) as usize;
                    for s in 0..ns {
                        let p = base + 1 + s * 3;
                        if let (Some(&code), Some(&h), Some(&l)) =
                            (e.get(p), e.get(p + 1), e.get(p + 2))
                        {
                            out[code as usize] = Some(self.sid_name(u16::from_be_bytes([h, l])));
                        }
                    }
                }
            }
            (None, Some(0)) => {
                for (i, n) in STANDARD_ENCODING.iter().enumerate() {
                    if !n.is_empty() {
                        out[i] = Some(n.to_string());
                    }
                }
            }
            _ => return None,
        }
        Some(out)
    }

    /// Advance width of a glyph, and where the width operand sits.
    /// Advance width of a glyph and, when the width operand is the first
    /// number of the top-level charstring, its byte length there. Follows
    /// subroutine calls until the first stack-clearing operator.
    fn width_info(&self, gid: u16) -> Option<(f64, Option<usize>)> {
        let (w, pos) = self.width_info2(gid)?;
        match pos {
            // width present but inside a subroutine: readable, not patchable
            Some(None) => Some((w, None)),
            Some(Some(l)) => Some((w, Some(l))),
            None => Some((w, None)),
        }
    }

    /// Can the width of this glyph be rewritten?
    fn width_patchable(&self, gid: u16) -> bool {
        !matches!(self.width_info2(gid), Some((_, Some(None))) | None)
    }

    fn width_info2(&self, gid: u16) -> Option<(f64, Option<Option<usize>>)> {
        let cs = self.charstrings.get(gid as usize)?;
        self.width_of_bytes(cs, self.priv_of(gid))
    }

    fn width_of_bytes(&self, cs: &[u8], p: &PrivInfo) -> Option<(f64, Option<Option<usize>>)> {
        // stack of (value, Some(byte length) if pushed at top level as the first operand)
        let mut stack: Vec<(f64, Option<usize>)> = Vec::new();
        let mut first_top: Option<usize> = None;
        let r = self.interp(cs, p, &mut stack, &mut first_top, 0, true)?;
        let n = stack.len();
        let has_w = match r {
            1 | 3 | 18 | 23 | 19 | 20 => n % 2 == 1,
            21 => n == 3,
            22 | 4 => n == 2,
            14 => n == 1 || n == 5,
            _ => return None,
        };
        if has_w {
            let (v, top_len) = stack[0];
            Some((p.nominal_w + v, Some(top_len)))
        } else {
            Some((p.default_w, None))
        }
    }

    /// The charstring with every subroutine call inlined.
    fn flatten(&self, gid: u16) -> Option<Vec<u8>> {
        let cs = self.charstrings.get(gid as usize)?;
        let p = self.priv_of(gid);
        let mut out = Vec::with_capacity(cs.len() * 2);
        let mut st = FlatState {
            nargs: 0,
            nstems: 0,
            last_num: None,
            seen_clear: false,
        };
        match self.flat_run(cs, p, &mut out, &mut st, 0)? {
            true => Some(out),
            false => {
                out.push(14);
                Some(out)
            }
        }
    }

    /// Returns Some(true) when endchar was reached.
    fn flat_run(
        &self,
        cs: &[u8],
        p: &PrivInfo,
        out: &mut Vec<u8>,
        st: &mut FlatState,
        depth: usize,
    ) -> Option<bool> {
        if depth > 10 {
            return None;
        }
        let mut i = 0;
        while i < cs.len() {
            let b = cs[i];
            let len = match b {
                28 => 3,
                32..=246 => 1,
                247..=254 => 2,
                255 => 5,
                _ => 0,
            };
            if len > 0 {
                let start = out.len();
                out.extend_from_slice(cs.get(i..i + len)?);
                st.last_num = Some((start, cs.get(i..i + len)?.to_vec()));
                st.nargs += 1;
                i += len;
                continue;
            }
            match b {
                10 | 29 => {
                    let (start, bytes) = st.last_num.take()?;
                    if start + bytes.len() != out.len() {
                        return None; // index not pushed right before the call
                    }
                    let idx = self.width_of_bytes_num(&bytes)?;
                    out.truncate(start);
                    st.nargs -= 1;
                    let subrs = if b == 10 { &p.subrs } else { &self.gsubrs };
                    let k = idx as i64 + bias(subrs.len()) as i64;
                    let sub = subrs.get(usize::try_from(k).ok()?)?;
                    if self.flat_run(sub, p, out, st, depth + 1)? {
                        return Some(true);
                    }
                    i += 1;
                }
                11 => return Some(false),
                14 => {
                    out.push(14);
                    return Some(true);
                }
                1 | 3 | 18 | 23 => {
                    st.nstems += st.nargs / 2;
                    out.push(b);
                    st.nargs = 0;
                    st.last_num = None;
                    i += 1;
                }
                19 | 20 => {
                    st.nstems += st.nargs / 2;
                    st.nargs = 0;
                    st.last_num = None;
                    let nb = st.nstems.div_ceil(8);
                    out.push(b);
                    out.extend_from_slice(cs.get(i + 1..i + 1 + nb)?);
                    i += 1 + nb;
                }
                12 => {
                    out.extend_from_slice(cs.get(i..i + 2)?);
                    st.nargs = 0;
                    st.last_num = None;
                    i += 2;
                }
                _ => {
                    out.push(b);
                    st.nargs = 0;
                    st.last_num = None;
                    i += 1;
                }
            }
            st.seen_clear = true;
        }
        Some(false)
    }

    fn width_of_bytes_num(&self, b: &[u8]) -> Option<f64> {
        let v = b[0];
        Some(match v {
            28 => i16::from_be_bytes([*b.get(1)?, *b.get(2)?]) as f64,
            32..=246 => v as f64 - 139.0,
            247..=250 => (v as f64 - 247.0) * 256.0 + *b.get(1)? as f64 + 108.0,
            251..=254 => -(v as f64 - 251.0) * 256.0 - *b.get(1)? as f64 - 108.0,
            _ => {
                i32::from_be_bytes([*b.get(1)?, *b.get(2)?, *b.get(3)?, *b.get(4)?]) as f64
                    / 65536.0
            }
        })
    }

    /// Run until the first stack-clearing operator; returns that operator.
    fn interp(
        &self,
        cs: &[u8],
        p: &PrivInfo,
        stack: &mut Vec<(f64, Option<usize>)>,
        first_top: &mut Option<usize>,
        depth: usize,
        top: bool,
    ) -> Option<u8> {
        if depth > 10 {
            return None;
        }
        let mut i = 0;
        while i < cs.len() {
            let b = cs[i];
            let (len, val) = match b {
                28 => (
                    3,
                    i16::from_be_bytes([*cs.get(i + 1)?, *cs.get(i + 2)?]) as f64,
                ),
                32..=246 => (1, b as f64 - 139.0),
                247..=250 => (
                    2,
                    ((b as f64 - 247.0) * 256.0) + *cs.get(i + 1)? as f64 + 108.0,
                ),
                251..=254 => (
                    2,
                    -((b as f64 - 251.0) * 256.0) - *cs.get(i + 1)? as f64 - 108.0,
                ),
                255 => (
                    5,
                    i32::from_be_bytes([
                        *cs.get(i + 1)?,
                        *cs.get(i + 2)?,
                        *cs.get(i + 3)?,
                        *cs.get(i + 4)?,
                    ]) as f64
                        / 65536.0,
                ),
                10 | 29 => {
                    let (idx, _) = stack.pop()?;
                    let subrs = if b == 10 { &p.subrs } else { &self.gsubrs };
                    let k = idx as i64 + bias(subrs.len()) as i64;
                    let sub = subrs.get(usize::try_from(k).ok()?)?;
                    match self.interp(sub, p, stack, first_top, depth + 1, false) {
                        Some(11) => {} // return: continue here
                        other => return other,
                    }
                    i += 1;
                    continue;
                }
                11 => return Some(11),
                12 => return Some(12), // escape ops (flex etc.) clear the stack; no width info
                _ => return Some(b),
            };
            let at_top = top && stack.is_empty() && first_top.is_none();
            stack.push((val, if at_top { Some(len) } else { None }));
            if at_top {
                *first_top = Some(len);
            }
            i += len;
        }
        Some(14)
    }

    /// Glyph-space to 1/1000 em scale (FontMatrix[0] * 1000).
    pub fn scale(&self, gid: u16) -> f64 {
        let fm = |d: &DictEntries| {
            get(d, 0x0C07)
                .and_then(|a| a.first())
                .map(|o| o.f())
                .filter(|v| *v != 0.0)
        };
        let top = fm(&self.top);
        let fdm = if self.is_cid() {
            let fd = *self.fdselect.get(gid as usize).unwrap_or(&0) as usize;
            self.fd_dicts.get(fd).and_then(fm)
        } else {
            None
        };
        // the FD matrix concatenates with the top one; a missing top matrix
        // only defaults to 1/1000 when there is no FD matrix
        let eff = match (fdm, top) {
            (Some(f), Some(t)) => f * t,
            (Some(f), None) => f,
            (None, Some(t)) => t,
            (None, None) => 0.001,
        };
        let eff = if eff > 0.1 && fdm.is_some() {
            eff * 0.001
        } else {
            eff
        };
        eff * 1000.0
    }

    /// Advance in 1/1000 em.
    pub fn width(&self, gid: u16) -> Option<f64> {
        self.width_info(gid).map(|w| w.0 * self.scale(gid))
    }

    fn with_width_nom(&self, gid: u16, w: f64, int_nominal: bool) -> Option<Vec<u8>> {
        let p = self.priv_of(gid);
        let flat;
        let (cs, pos): (&[u8], Option<usize>) = if self.width_patchable(gid) {
            (&self.charstrings[gid as usize], self.width_info(gid)?.1)
        } else {
            // width hidden in a subroutine: inline the subroutines first
            flat = self.flatten(gid)?;
            match self.width_of_bytes(&flat, p)? {
                (_, Some(Some(l))) => (&flat, Some(l)),
                (_, None) => (&flat, None),
                _ => return None,
            }
        };
        let sc = self.scale(gid);
        let w = if sc != 0.0 { w / sc } else { w };
        let nom = if int_nominal {
            p.nominal_w.round()
        } else {
            p.nominal_w
        };
        let mut out = Vec::new();
        enc_cs_num(&mut out, w - nom);
        match pos {
            Some(len) => out.extend_from_slice(&cs[len..]),
            None => out.extend_from_slice(cs),
        }
        Some(out)
    }

    /// `w` is in 1/1000 em.
    #[allow(dead_code)]
    fn with_width(&self, gid: u16, w: f64) -> Option<Vec<u8>> {
        let (_, pos) = self.width_info(gid)?;
        let cs = &self.charstrings[gid as usize];
        let p = self.priv_of(gid);
        let sc = self.scale(gid);
        let w = if sc != 0.0 { w / sc } else { w };
        let mut out = Vec::new();
        enc_cs_num(&mut out, w - p.nominal_w);
        match pos {
            Some(len) => out.extend_from_slice(&cs[len..]),
            None => out.extend_from_slice(cs),
        }
        Some(out)
    }

    /// Rewrite the font: new widths per gid, appended blank glyphs.
    /// Fractional nominal/default widths are read differently by different
    /// readers (some truncate them).
    pub fn needs_int_widths(&self) -> bool {
        self.privs
            .iter()
            .any(|p| p.nominal_w.fract() != 0.0 || p.default_w.fract() != 0.0)
            || self.has_identity_fd_matrix()
    }

    fn has_identity_fd_matrix(&self) -> bool {
        self.fd_dicts.iter().any(is_identity_matrix)
    }

    pub fn rebuild(
        &self,
        widths: &BTreeMap<u16, f64>,
        add: &[(NewGlyph, Option<u16>, f64)],
    ) -> Option<Vec<u8>> {
        let normalize = self.needs_int_widths();
        let mut cs = self.charstrings.clone();
        let mut privs_blocks: Vec<(Vec<u8>, usize)> = self
            .privs
            .iter()
            .map(|p| (p.block.clone(), p.dict_size))
            .collect();
        if normalize {
            // explicit width on every glyph relative to an integer nominal
            for g in 0..cs.len() {
                let p = self.priv_of(g as u16);
                let _ = p;
                if let Some(w) = self.width(g as u16)
                    && let Some(out) = self.with_width_nom(g as u16, w, true)
                {
                    cs[g] = out;
                }
            }
            for (i, p) in self.privs.iter().enumerate() {
                let mut e = p.entries.clone();
                let setv = |e: &mut DictEntries, op: u16, v: i32| {
                    if let Some(x) = e.iter_mut().find(|(o, _)| *o == op) {
                        x.1 = vec![Operand::Int(v)];
                    } else {
                        e.push((op, vec![Operand::Int(v)]));
                    }
                };
                setv(&mut e, 20, p.default_w.round() as i32);
                setv(&mut e, 21, p.nominal_w.round() as i32);
                let has_subrs = !p.subrs.is_empty();
                if has_subrs {
                    setv(&mut e, 19, 0);
                }
                let size = write_dict(&e, &[19]).len();
                if has_subrs {
                    setv(&mut e, 19, size as i32);
                }
                let mut block = write_dict(&e, &[19]);
                if has_subrs {
                    block.extend_from_slice(&write_index(&p.subrs));
                }
                privs_blocks[i] = (block, size);
            }
        }
        for (&g, &w) in widths {
            if let Some(n) = self.with_width_nom(g, w, normalize) {
                cs[g as usize] = n;
            }
        }
        let mut charset = self.charset.clone();
        let mut strings = self.strings.clone();
        let mut fdselect = self.fdselect.clone();
        for (ng, src, w) in add {
            let copied = src.and_then(|g| self.with_width_nom(g, *w, normalize));
            let fdsel = src
                .and_then(|g| self.fdselect.get(g as usize).copied())
                .unwrap_or(0);
            match copied {
                Some(c) => cs.push(c),
                None => {
                    let p = &self.privs[0];
                    let sc = self.scale(0);
                    let w = if sc != 0.0 { w / sc } else { *w };
                    let nom = if normalize {
                        p.nominal_w.round()
                    } else {
                        p.nominal_w
                    };
                    let mut c = Vec::new();
                    enc_cs_num(&mut c, w - nom);
                    c.push(14);
                    cs.push(c);
                }
            }
            match ng {
                NewGlyph::Name(name) => {
                    let sid = match CFF_STRINGS.iter().position(|s| s == name) {
                        Some(i) => i as u16,
                        None => match strings.iter().position(|s| s == name.as_bytes()) {
                            Some(i) => (391 + i) as u16,
                            None => {
                                strings.push(name.as_bytes().to_vec());
                                (391 + strings.len() - 1) as u16
                            }
                        },
                    };
                    charset.push(sid);
                }
                NewGlyph::Cid(cid) => charset.push(*cid as u16),
            }
            fdselect.push(fdsel);
        }
        let n = cs.len();
        let is_cid = self.is_cid();
        // sections after the fixed part
        let mut charset_bytes = vec![0u8];
        for &c in charset.iter().skip(1) {
            charset_bytes.extend_from_slice(&c.to_be_bytes());
        }
        let cs_index = write_index(&cs);
        let fdselect_bytes: Vec<u8> = if is_cid {
            let mut v = vec![0u8];
            v.extend_from_slice(&fdselect[..n]);
            v
        } else {
            Vec::new()
        };
        let top_fixed = [15u16, 16, 17, 18, 0x0C24, 0x0C25];
        // Two passes: compute sizes with placeholder offsets, then fill
        let mut top = self.top.clone();
        let set = |top: &mut DictEntries, op: u16, vals: Vec<Operand>| {
            if let Some(e) = top.iter_mut().find(|(o, _)| *o == op) {
                e.1 = vals;
            } else {
                top.push((op, vals));
            }
        };
        set(&mut top, 15, vec![Operand::Int(0)]);
        set(&mut top, 17, vec![Operand::Int(0)]);
        if !is_cid {
            if self.encoding.is_some() {
                set(&mut top, 16, vec![Operand::Int(0)]);
            }
            set(&mut top, 18, vec![Operand::Int(0), Operand::Int(0)]);
        } else {
            set(&mut top, 0x0C24, vec![Operand::Int(0)]);
            set(&mut top, 0x0C25, vec![Operand::Int(0)]);
            // CIDCount must cover new CIDs
            let maxcid = charset.iter().copied().max().unwrap_or(0) as i32 + 1;
            let cur = get_int(&top, 0x0C22).unwrap_or(8720) as i32;
            if maxcid > cur {
                set(&mut top, 0x0C22, vec![Operand::Int(maxcid)]);
            }
        }
        top.retain(|(o, _)| *o != 0x0C14); // SyntheticBase not supported
        let names_idx = write_index(&self.names);
        let strings_idx = write_index(&strings);
        let top_len = write_index(&[write_dict(&top, &top_fixed)]).len();
        let fixed_len = self.header.len()
            + names_idx.len()
            + top_len
            + strings_idx.len()
            + self.gsubrs_raw.len();
        let mut off = fixed_len;
        let charset_off = off;
        off += charset_bytes.len();
        let enc_off = off;
        if let Some(e) = &self.encoding {
            off += e.len();
        }
        let cs_off = off;
        off += cs_index.len();
        let mut tail = Vec::new();
        let mut priv_offsets = Vec::new();
        for (block, _) in &privs_blocks {
            priv_offsets.push(off + tail.len());
            tail.extend_from_slice(block);
        }
        let mut fdsel_off = 0;
        let mut fda_off = 0;
        if is_cid {
            fdsel_off = off + tail.len();
            tail.extend_from_slice(&fdselect_bytes);
            fda_off = off + tail.len();
            let mut fds = Vec::new();
            for (i, fdd) in self.fd_dicts.iter().enumerate() {
                let mut f = fdd.clone();
                if is_identity_matrix(&f) {
                    f.retain(|(o, _)| *o != 0x0C07);
                }
                if let Some(e) = f.iter_mut().find(|(o, _)| *o == 18) {
                    e.1 = vec![
                        Operand::Int(privs_blocks[i].1 as i32),
                        Operand::Int(priv_offsets[i] as i32),
                    ];
                }
                fds.push(write_dict(&f, &[18]));
            }
            tail.extend_from_slice(&write_index(&fds));
        }
        set(&mut top, 15, vec![Operand::Int(charset_off as i32)]);
        set(&mut top, 17, vec![Operand::Int(cs_off as i32)]);
        if !is_cid {
            if self.encoding.is_some() {
                set(&mut top, 16, vec![Operand::Int(enc_off as i32)]);
            }
            set(
                &mut top,
                18,
                vec![
                    Operand::Int(privs_blocks[0].1 as i32),
                    Operand::Int(priv_offsets[0] as i32),
                ],
            );
        } else {
            set(&mut top, 0x0C24, vec![Operand::Int(fda_off as i32)]);
            set(&mut top, 0x0C25, vec![Operand::Int(fdsel_off as i32)]);
        }
        let top_idx = write_index(&[write_dict(&top, &top_fixed)]);
        if top_idx.len() != top_len {
            return None;
        }
        let mut out = Vec::with_capacity(off + tail.len());
        out.extend_from_slice(&self.header);
        out.extend_from_slice(&names_idx);
        out.extend_from_slice(&top_idx);
        out.extend_from_slice(&strings_idx);
        out.extend_from_slice(&self.gsubrs_raw);
        out.extend_from_slice(&charset_bytes);
        if let Some(e) = &self.encoding {
            out.extend_from_slice(e);
        }
        out.extend_from_slice(&cs_index);
        out.extend_from_slice(&tail);
        let _ = (&self.data, bias(0), &self.gsubrs);
        Some(out)
    }
}

fn is_identity_matrix(d: &DictEntries) -> bool {
    get(d, 0x0C07).is_some_and(|m| {
        let v: Vec<f64> = m.iter().map(|o| o.f()).collect();
        v.len() == 6
            && v[0] == 1.0
            && v[1] == 0.0
            && v[2] == 0.0
            && v[3] == 1.0
            && v[4] == 0.0
            && v[5] == 0.0
    })
}

struct FlatState {
    nargs: usize,
    nstems: usize,
    last_num: Option<(usize, Vec<u8>)>,
    #[allow(dead_code)]
    seen_clear: bool,
}

pub enum NewGlyph {
    Name(String),
    Cid(u32),
}

fn enc_cs_num(out: &mut Vec<u8>, v: f64) {
    if v.fract().abs() > 1e-6 {
        out.push(255);
        out.extend_from_slice(&((v * 65536.0).round() as i32).to_be_bytes());
        return;
    }
    let v = v.round() as i32;
    if (-107..=107).contains(&v) {
        out.push((v + 139) as u8);
    } else if (108..=1131).contains(&v) {
        let v = v - 108;
        out.push((v / 256 + 247) as u8);
        out.push((v % 256) as u8);
    } else if (-1131..=-108).contains(&v) {
        let v = -v - 108;
        out.push((v / 256 + 251) as u8);
        out.push((v % 256) as u8);
    } else {
        out.push(28);
        out.extend_from_slice(&(v.clamp(-32768, 32767) as i16).to_be_bytes());
    }
}

/// CID-keyed CFF fonts: widths that match W, glyphs for every CID shown.
pub fn fix_cid_cff(
    ctx: &mut Ctx,
    _desc: ObjNum,
    fdn: ObjNum,
    cids: &BTreeSet<u32>,
    width_of: &dyn Fn(u32) -> f64,
) {
    let Some(fd) = ctx.doc.get(fdn).and_then(|o| o.as_dict()).cloned() else {
        return;
    };
    let Some(Object::Stream(ps)) = fd.get("FontFile3").map(|o| ctx.doc.resolve(o).clone()) else {
        return;
    };
    let Some(raw) = filters::decode_full(&ps) else {
        return;
    };
    let opentype = ps.dict.name("Subtype") == Some(b"OpenType");
    let raw_otf = raw.clone();
    let data = if opentype {
        match super::truetype::TtFont::parse(&raw)
            .and_then(|t| t.table(b"CFF ").map(|c| c.to_vec()))
        {
            Some(c) => c,
            None => return,
        }
    } else {
        raw
    };
    let Some(cf) = Cff::parse(&data) else {
        ctx.warn("an embedded CID CFF font could not be parsed".into());
        return;
    };
    let mut widths = BTreeMap::new();
    let mut add = Vec::new();
    for &cid in cids {
        let want = width_of(cid);
        // non-CID CFF in a CIDFontType0: CID = GID
        let gid = if cf.is_cid() {
            cf.gid_by_cid(cid)
        } else {
            (cid < cf.charstrings.len() as u32).then_some(cid as u16)
        };
        match gid {
            Some(g) if g != 0 || cid == 0 => {
                if let Some(w) = cf.width(g)
                    && (w - want).abs() > 1.0
                {
                    widths.insert(g, want);
                }
            }
            _ => {
                if cf.is_cid() {
                    add.push((NewGlyph::Cid(cid), None, want));
                }
            }
        }
    }
    if widths.is_empty() && add.is_empty() && !cf.needs_int_widths() {
        return;
    }
    let Some(newcff) = cf.rebuild(&widths, &add) else {
        ctx.warn("an embedded CID CFF font could not be rebuilt".into());
        return;
    };
    let mut s = Stream::default();
    if opentype {
        let Some(otf) = rewrap_otf(&raw_otf, &newcff) else {
            return;
        };
        filters::set_stream_data(&mut s, &otf, &[]);
        s.dict.set("Subtype", Object::name("OpenType"));
    } else {
        filters::set_stream_data(&mut s, &newcff, &[]);
        s.dict.set(
            "Subtype",
            Object::name(if cf.is_cid() {
                "CIDFontType0C"
            } else {
                "Type1C"
            }),
        );
    }
    let sn = ctx.doc.add(Object::Stream(s));
    if let Some(d) = ctx.doc.get_mut(fdn).and_then(|o| o.as_dict_mut()) {
        d.set("FontFile3", Object::Ref(sn));
    }
    if !widths.is_empty() {
        ctx.fix("matched CFF glyph widths to the font dictionary");
    }
    if !add.is_empty() {
        ctx.fix("added blank glyphs for undefined CIDs");
    }
}

/// Put a rebuilt CFF back into its OpenType container, with hmtx/hhea/maxp
/// matching the new glyph set and widths.
pub fn rewrap_otf(orig: &[u8], new_cff: &[u8]) -> Option<Vec<u8>> {
    let tt = super::truetype::TtFont::parse(orig)?;
    let cf = Cff::parse(new_cff)?;
    let n = cf.charstrings.len();
    let upem = tt.upem as f64;
    let mut hmtx = Vec::with_capacity(n * 4);
    let mut maxadv = 0u16;
    for g in 0..n {
        let adv = match cf.width(g as u16) {
            Some(w) => (w * upem / 1000.0).round().clamp(0.0, 65535.0) as u16,
            None => tt.advance(g as u16),
        };
        maxadv = maxadv.max(adv);
        let lsb = if (g as u16) < tt.num_glyphs {
            tt.lsb(g as u16)
        } else {
            0
        };
        hmtx.extend_from_slice(&adv.to_be_bytes());
        hmtx.extend_from_slice(&lsb.to_be_bytes());
    }
    let mut hhea = tt.table(b"hhea")?.to_vec();
    if hhea.len() < 36 {
        return None;
    }
    hhea[10..12].copy_from_slice(&maxadv.to_be_bytes());
    hhea[34..36].copy_from_slice(&(n as u16).to_be_bytes());
    let mut maxp = tt.table(b"maxp")?.to_vec();
    if maxp.len() < 6 {
        return None;
    }
    maxp[4..6].copy_from_slice(&(n as u16).to_be_bytes());
    let changed_count = n != tt.num_glyphs as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = Vec::new();
    for tag in tt.tables.keys() {
        let data = match tag {
            b"CFF " => new_cff.to_vec(),
            b"hmtx" => hmtx.clone(),
            b"hhea" => hhea.clone(),
            b"maxp" => maxp.clone(),
            b"DSIG" => continue,
            b"vmtx" | b"vhea" | b"VORG" | b"hdmx" | b"LTSH" if changed_count => continue,
            b"post" if changed_count => {
                let mut p = tt.table(b"post")?.to_vec();
                p.truncate(32);
                if p.len() < 32 {
                    p.resize(32, 0);
                }
                p[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());
                p
            }
            t => tt.table(t)?.to_vec(),
        };
        let mut t4 = [0u8; 4];
        t4.copy_from_slice(tag);
        tables.push((t4, data));
    }
    // OpenType CFF fonts use the 'OTTO' tag
    let mut out = super::truetype::assemble(tables);
    out[0..4].copy_from_slice(b"OTTO");
    Some(out)
}
