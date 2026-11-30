//! Embedded Type 1 (FontFile) and CFF (FontFile3) simple fonts: widths that
//! match the font dictionary, glyphs for every code shown, CharSet.

use super::cff;
use super::encoding::{self, simple_encoding};
use crate::convert::Ctx;
use crate::filters;
use crate::object::{Dict, ObjNum, Object, Stream};
use std::collections::{BTreeMap, BTreeSet, HashMap};

const EEXEC_R: u16 = 55665;
const CS_R: u16 = 4330;

fn decrypt(data: &[u8], r: u16) -> Vec<u8> {
    let mut r = r;
    data.iter()
        .map(|&c| {
            let p = c ^ (r >> 8) as u8;
            r = (c as u16)
                .wrapping_add(r)
                .wrapping_mul(52845)
                .wrapping_add(22719);
            p
        })
        .collect()
}

fn encrypt(data: &[u8], r: u16) -> Vec<u8> {
    let mut r = r;
    data.iter()
        .map(|&p| {
            let c = p ^ (r >> 8) as u8;
            r = (c as u16)
                .wrapping_add(r)
                .wrapping_mul(52845)
                .wrapping_add(22719);
            c
        })
        .collect()
}

/// A parsed Type 1 font program.
pub struct Type1 {
    pub clear: Vec<u8>,
    /// decrypted private part (after the 4 random bytes)
    pub private: Vec<u8>,
    pub len_iv: usize,
    /// (name, decrypted charstring incl. lenIV prefix stripped)
    pub glyphs: Vec<(String, Vec<u8>)>,
    /// byte range of the CharStrings entries in `private`
    pub cs_start: usize,
    pub cs_end: usize,
    pub builtin: Option<[Option<String>; 256]>,
    pub subrs: Vec<Vec<u8>>,
    /// FontMatrix[0] * 1000
    pub scale: f64,
}

fn strip_pfb(d: &[u8]) -> Vec<u8> {
    if d.first() != Some(&0x80) {
        return d.to_vec();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + 6 <= d.len() && d[i] == 0x80 {
        let t = d[i + 1];
        if t == 3 {
            break;
        }
        let len = u32::from_le_bytes([d[i + 2], d[i + 3], d[i + 4], d[i + 5]]) as usize;
        let s = i + 6;
        let e = (s + len).min(d.len());
        out.extend_from_slice(&d[s..e]);
        i = e;
    }
    out
}

fn find(h: &[u8], n: &[u8], from: usize) -> Option<usize> {
    if from >= h.len() {
        return None;
    }
    h[from..]
        .windows(n.len())
        .position(|w| w == n)
        .map(|p| p + from)
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | 0)
}

/// Read a token starting at `i` (skipping whitespace); returns (token, end).
fn token(d: &[u8], mut i: usize) -> Option<(&[u8], usize)> {
    while i < d.len() && is_ws(d[i]) {
        i += 1;
    }
    if i >= d.len() {
        return None;
    }
    let s = i;
    if d[i] == b'/' {
        i += 1;
    }
    while i < d.len()
        && !is_ws(d[i])
        && !(i > s && matches!(d[i], b'/' | b'[' | b']' | b'{' | b'}'))
    {
        i += 1;
    }
    Some((&d[s..i], i))
}

impl Type1 {
    pub fn parse(raw: &[u8], len1: Option<usize>) -> Option<Type1> {
        let d = strip_pfb(raw);
        let e = find(&d, b"eexec", 0)?;
        let mut start = len1.filter(|&l| l <= d.len() && l > e).unwrap_or(e + 5);
        // skip whitespace after "eexec"
        if start == e + 5 {
            while start < d.len() && is_ws(d[start]) {
                start += 1;
            }
        }
        let clear = d[..start].to_vec();
        let mut enc = d[start..].to_vec();
        // hex form?
        if enc.len() >= 4 && enc[..4].iter().all(|b| b.is_ascii_hexdigit()) {
            let hex: Vec<u8> = enc
                .iter()
                .copied()
                .filter(|b| b.is_ascii_hexdigit())
                .collect();
            enc = hex
                .chunks(2)
                .filter(|c| c.len() == 2)
                .map(|c| {
                    u8::from_str_radix(std::str::from_utf8(c).unwrap_or("00"), 16).unwrap_or(0)
                })
                .collect();
        }
        let dec = decrypt(&enc, EEXEC_R);
        if dec.len() < 4 {
            return None;
        }
        let private = dec[4..].to_vec();
        let len_iv = find(&private, b"/lenIV", 0)
            .and_then(|p| token(&private, p + 6))
            .and_then(|(t, _)| std::str::from_utf8(t).ok()?.parse::<i64>().ok())
            .map(|v| v.max(-1))
            .unwrap_or(4);
        let len_iv = if len_iv < 0 {
            usize::MAX
        } else {
            len_iv as usize
        };
        // Subrs
        let mut subrs = Vec::new();
        if let Some(sp) = find(&private, b"/Subrs", 0) {
            let mut i = sp + 6;
            // count
            if let Some((_, e2)) = token(&private, i) {
                i = e2;
            }
            loop {
                let Some((t, e2)) = token(&private, i) else {
                    break;
                };
                if t != b"dup" {
                    // skip "array" etc until first dup or end
                    if t == b"array" {
                        i = e2;
                        continue;
                    }
                    break;
                }
                let Some((idx, e3)) = token(&private, e2) else {
                    break;
                };
                let Some((n, e4)) = token(&private, e3) else {
                    break;
                };
                let Some((_rd, e5)) = token(&private, e4) else {
                    break;
                };
                let (Ok(idx), Ok(n)) = (
                    std::str::from_utf8(idx).unwrap_or("x").parse::<usize>(),
                    std::str::from_utf8(n).unwrap_or("x").parse::<usize>(),
                ) else {
                    break;
                };
                let bs = e5 + 1;
                if bs + n > private.len() {
                    break;
                }
                let cs = decrypt(&private[bs..bs + n], CS_R);
                let body = if len_iv == usize::MAX {
                    private[bs..bs + n].to_vec()
                } else {
                    cs.get(len_iv..).unwrap_or(&[]).to_vec()
                };
                if subrs.len() <= idx {
                    subrs.resize(idx + 1, Vec::new());
                }
                subrs[idx] = body;
                // NP / |
                let Some((_, e6)) = token(&private, bs + n) else {
                    break;
                };
                i = e6;
                // "noaccess put" form
                if let Some((t2, e7)) = token(&private, i)
                    && t2 == b"put"
                {
                    i = e7;
                }
            }
        }
        // CharStrings
        let cp = find(&private, b"/CharStrings", 0)?;
        let begin = find(&private, b"begin", cp)?;
        let cs_start = begin + 5;
        let mut i = cs_start;
        let mut glyphs = Vec::new();
        let cs_end;
        loop {
            let save = i;
            let Some((name, e1)) = token(&private, i) else {
                cs_end = save;
                break;
            };
            if !name.starts_with(b"/") {
                cs_end = save;
                break;
            }
            let Some((n, e2)) = token(&private, e1) else {
                cs_end = save;
                break;
            };
            let Ok(n) = std::str::from_utf8(n).unwrap_or("x").parse::<usize>() else {
                cs_end = save;
                break;
            };
            let Some((_rd, e3)) = token(&private, e2) else {
                cs_end = save;
                break;
            };
            let bs = e3 + 1;
            if bs + n > private.len() {
                cs_end = save;
                break;
            }
            let raw_cs = &private[bs..bs + n];
            let body = if len_iv == usize::MAX {
                raw_cs.to_vec()
            } else {
                decrypt(raw_cs, CS_R).get(len_iv..).unwrap_or(&[]).to_vec()
            };
            glyphs.push((String::from_utf8_lossy(&name[1..]).into_owned(), body));
            let Some((_nd, e4)) = token(&private, bs + n) else {
                cs_end = bs + n;
                break;
            };
            i = e4;
        }
        let builtin = parse_builtin_encoding(&clear);
        let scale = find(&clear, b"/FontMatrix", 0)
            .and_then(|p| {
                let s = find(&clear, b"[", p)?;
                let e = find(&clear, b"]", s)?;
                let txt = String::from_utf8_lossy(&clear[s + 1..e]).into_owned();
                txt.split_whitespace().next()?.parse::<f64>().ok()
            })
            .filter(|v| *v > 0.0 && *v < 1.0)
            .map(|v| v * 1000.0)
            .unwrap_or(1.0);
        Some(Type1 {
            clear,
            private,
            len_iv,
            glyphs,
            cs_start,
            cs_end,
            builtin,
            subrs,
            scale,
        })
    }

    /// Advance width of a glyph from hsbw/sbw (following callsubr once).
    pub fn width(&self, name: &str) -> Option<f64> {
        let (_, cs) = self.glyphs.iter().find(|(n, _)| n == name)?;
        charstring_width(cs, &self.subrs, 0).map(|w| w * self.scale)
    }

    pub fn has(&self, name: &str) -> bool {
        self.glyphs.iter().any(|(n, _)| n == name)
    }

    /// Rebuild the font file with new widths and extra blank glyphs.
    pub fn rebuild(
        &self,
        widths: &HashMap<String, f64>,
        add: &[(String, Option<String>, f64)],
    ) -> (Vec<u8>, usize, usize) {
        let iv = if self.len_iv == usize::MAX {
            0
        } else {
            self.len_iv
        };
        let enc_cs = |body: &[u8]| -> Vec<u8> {
            if self.len_iv == usize::MAX {
                return body.to_vec();
            }
            let mut b = vec![0u8; iv];
            b.extend_from_slice(body);
            encrypt(&b, CS_R)
        };
        let mut entries = Vec::new();
        let count = self.glyphs.len() + add.len();
        for (name, body) in &self.glyphs {
            let body = match widths.get(name) {
                Some(&w) => {
                    set_charstring_width(body, w / self.scale).unwrap_or_else(|| body.clone())
                }
                None => body.clone(),
            };
            let e = enc_cs(&body);
            entries.extend_from_slice(format!("/{} {} RD ", name, e.len()).as_bytes());
            entries.extend_from_slice(&e);
            entries.extend_from_slice(b" ND\n");
        }
        for (name, src, w) in add {
            let copied = src
                .as_ref()
                .and_then(|s| self.glyphs.iter().find(|(n, _)| n == s))
                .and_then(|(_, b)| set_charstring_width(b, w / self.scale));
            let body = match copied {
                Some(b) => b,
                None => {
                    let mut body = Vec::new();
                    enc_num(&mut body, 0);
                    enc_num(&mut body, (w / self.scale).round() as i32);
                    body.push(13); // hsbw
                    body.push(14); // endchar
                    body
                }
            };
            let e = enc_cs(&body);
            entries.extend_from_slice(format!("/{} {} RD ", name, e.len()).as_bytes());
            entries.extend_from_slice(&e);
            entries.extend_from_slice(b" ND\n");
        }
        let mut private = Vec::new();
        // fix the dict size before "dict dup begin"
        let head = &self.private[..self.cs_start];
        let head = fix_charstrings_count(head, count);
        private.extend_from_slice(&head);
        private.push(b'\n');
        private.extend_from_slice(&entries);
        private.extend_from_slice(&self.private[self.cs_end..]);
        // make sure ND / RD exist: define them if the font used other names
        let mut plain = vec![0u8; 4];
        plain.extend_from_slice(&private);
        let enc = encrypt(&plain, EEXEC_R);
        // Ensure RD/ND/NP are defined: fonts using -| |- get aliases inserted
        let mut clear = self.clear.clone();
        if !contains_def(&self.private, b"/RD") && contains_def(&self.private, b"/-|") {
            // Use the private dict's existing names by rewriting entries is
            // complex; instead define RD/ND before CharStrings via text
        }
        let mut out = Vec::new();
        out.append(&mut clear);
        let l1 = out.len();
        out.extend_from_slice(&enc);
        let l2 = enc.len();
        let trailer = "0".repeat(64);
        for _ in 0..8 {
            out.push(b'\n');
            out.extend_from_slice(trailer.as_bytes());
        }
        out.extend_from_slice(b"\ncleartomark\n");
        (out, l1, l2)
    }

    pub fn glyph_names(&self) -> Vec<&str> {
        self.glyphs.iter().map(|(n, _)| n.as_str()).collect()
    }
}

fn contains_def(d: &[u8], name: &[u8]) -> bool {
    find(d, name, 0).is_some()
}

fn fix_charstrings_count(head: &[u8], count: usize) -> Vec<u8> {
    // "... /CharStrings 123 dict dup begin"
    let Some(cp) = find(head, b"/CharStrings", 0) else {
        return head.to_vec();
    };
    let Some((tok, e)) = token(head, cp + 12) else {
        return head.to_vec();
    };
    if std::str::from_utf8(tok)
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .is_none()
    {
        return head.to_vec();
    }
    let s = e - tok.len();
    let mut out = head[..s].to_vec();
    out.extend_from_slice(count.to_string().as_bytes());
    out.extend_from_slice(&head[e..]);
    // also RD/ND procedures: if the font defines "-|" and "|-" but not "RD",
    // add definitions so the entries we write are valid
    if find(&out, b"/RD", 0).is_none() {
        let def = b"/RD{string currentfile exch readstring pop}executeonly def\n/ND{noaccess def}executeonly def\n/NP{noaccess put}executeonly def\n";
        let mut o2 = def.to_vec();
        // insert before "/CharStrings"
        let cp2 = find(&out, b"/CharStrings", 0).unwrap_or(0);
        let mut res = out[..cp2].to_vec();
        res.append(&mut o2);
        res.extend_from_slice(&out[cp2..]);
        return res;
    }
    out
}

fn parse_builtin_encoding(clear: &[u8]) -> Option<[Option<String>; 256]> {
    let p = find(clear, b"/Encoding", 0)?;
    let (t, _) = token(clear, p + 9)?;
    if t == b"StandardEncoding" {
        let mut out: [Option<String>; 256] = std::array::from_fn(|_| None);
        for (i, n) in super::data::STANDARD_ENCODING.iter().enumerate() {
            if !n.is_empty() {
                out[i] = Some(n.to_string());
            }
        }
        return Some(out);
    }
    let mut out: [Option<String>; 256] = std::array::from_fn(|_| None);
    let mut i = p;
    let end = find(clear, b"readonly def", p)
        .or_else(|| find(clear, b"currentdict end", p))
        .unwrap_or(clear.len());
    while let Some(dp) = find(clear, b"dup ", i) {
        if dp > end {
            break;
        }
        let Some((code, e1)) = token(clear, dp + 4) else {
            break;
        };
        let Some((name, e2)) = token(clear, e1) else {
            break;
        };
        if let (Ok(c), true) = (
            std::str::from_utf8(code).unwrap_or("x").parse::<usize>(),
            name.starts_with(b"/"),
        ) && c < 256
        {
            out[c] = Some(String::from_utf8_lossy(&name[1..]).into_owned());
        }
        i = e2;
    }
    Some(out)
}

fn enc_num(out: &mut Vec<u8>, v: i32) {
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
        out.push(255);
        out.extend_from_slice(&v.to_be_bytes());
    }
}

/// Decode Type 1 charstring numbers; returns (operands, op, position after op).
fn next_op(cs: &[u8], mut i: usize) -> Option<(Vec<f64>, u16, usize, usize)> {
    let mut args = Vec::new();
    let start = i;
    while i < cs.len() {
        let v = cs[i];
        if v >= 32 {
            let (n, len) = match v {
                32..=246 => (v as i32 - 139, 1),
                247..=250 => ((v as i32 - 247) * 256 + *cs.get(i + 1)? as i32 + 108, 2),
                251..=254 => (-(v as i32 - 251) * 256 - *cs.get(i + 1)? as i32 - 108, 2),
                _ => (
                    i32::from_be_bytes([
                        *cs.get(i + 1)?,
                        *cs.get(i + 2)?,
                        *cs.get(i + 3)?,
                        *cs.get(i + 4)?,
                    ]),
                    5,
                ),
            };
            args.push(n as f64);
            i += len;
        } else if v == 12 {
            let op2 = *cs.get(i + 1)?;
            return Some((args, 0x0C00 | op2 as u16, start, i + 2));
        } else {
            return Some((args, v as u16, start, i + 1));
        }
    }
    None
}

fn charstring_width(cs: &[u8], subrs: &[Vec<u8>], depth: usize) -> Option<f64> {
    let mut i = 0;
    let mut pending: Vec<f64> = Vec::new();
    for _ in 0..64 {
        let (args, op, _, e) = next_op(cs, i)?;
        pending.extend(args);
        match op {
            13 => return pending.get(1).copied(),     // hsbw sbx wx
            0x0C07 => return pending.get(2).copied(), // sbw sbx sby wx wy
            0x0C0C => {
                // div
                if pending.len() >= 2 {
                    let b = pending.pop()?;
                    let a = pending.pop()?;
                    pending.push(if b != 0.0 { a / b } else { 0.0 });
                }
            }
            10 if depth < 4 => {
                // callsubr
                let idx = pending.pop()? as usize;
                let sub = subrs.get(idx)?;
                let mut full: Vec<u8> = Vec::new();
                for a in &pending {
                    enc_num(&mut full, *a as i32);
                }
                full.extend_from_slice(sub);
                return charstring_width(&full, subrs, depth + 1);
            }
            _ => return None,
        }
        i = e;
    }
    None
}

/// Replace the advance in the leading hsbw/sbw.
fn set_charstring_width(cs: &[u8], w: f64) -> Option<Vec<u8>> {
    // evaluate the prefix (numbers and div) up to hsbw/sbw
    let mut i = 0;
    let mut stack: Vec<f64> = Vec::new();
    for _ in 0..16 {
        let (args, op, _, e) = next_op(cs, i)?;
        stack.extend(args);
        match op {
            0x0C0C => {
                let b = stack.pop()?;
                let a = stack.pop()?;
                stack.push(if b != 0.0 { a / b } else { 0.0 });
            }
            13 if stack.len() >= 2 => {
                let mut out = Vec::new();
                enc_num(&mut out, stack[stack.len() - 2].round() as i32);
                enc_num(&mut out, w.round() as i32);
                out.push(13);
                out.extend_from_slice(&cs[e..]);
                return Some(out);
            }
            0x0C07 if stack.len() >= 4 => {
                let n = stack.len();
                let mut out = Vec::new();
                enc_num(&mut out, stack[n - 4].round() as i32);
                enc_num(&mut out, stack[n - 3].round() as i32);
                enc_num(&mut out, w.round() as i32);
                enc_num(&mut out, stack[n - 1].round() as i32);
                out.push(12);
                out.push(7);
                out.extend_from_slice(&cs[e..]);
                return Some(out);
            }
            _ => return None,
        }
        i = e;
    }
    None
}

// ------------------------------------------------------------ the fix pass

fn fd_num(ctx: &mut Ctx, n: ObjNum) -> ObjNum {
    super::descriptor_num(ctx, n)
}

/// What to change in a simple font program so every code shown has a glyph
/// whose width matches the font dictionary.
#[derive(Default)]
struct Plan<K> {
    set_width: Vec<(K, f64)>,
    /// (new glyph name, copy outline of K (None = blank), width)
    add: Vec<(String, Option<K>, f64)>,
    diffs: Vec<(u8, String)>,
}

/// `lookup(code)` -> (glyph key, glyph name, width in 1/1000 em) when the
/// program has a glyph for the code's name.
fn plan<K: Clone + PartialEq>(
    all: &BTreeSet<u8>,
    used: &BTreeSet<u8>,
    want: &dyn Fn(u8) -> f64,
    name_of: &dyn Fn(u8) -> Option<String>,
    lookup: &dyn Fn(u8) -> Option<(K, Option<f64>)>,
    exists: &dyn Fn(&str) -> bool,
) -> Plan<K> {
    let mut p = Plan {
        set_width: Vec::new(),
        add: Vec::new(),
        diffs: Vec::new(),
    };
    // group codes by glyph
    let mut groups: Vec<(K, Option<f64>, Vec<u8>)> = Vec::new();
    for &c in all {
        match lookup(c) {
            Some((k, w)) => match groups.iter_mut().find(|g| g.0 == k) {
                Some(g) => g.2.push(c),
                None => groups.push((k, w, vec![c])),
            },
            None if used.contains(&c) => {
                let nm = match name_of(c) {
                    Some(g)
                        if g != ".notdef"
                            && !exists(&g)
                            && !p.add.iter().any(|(a, _, _)| *a == g) =>
                    {
                        g
                    }
                    _ => {
                        let a = format!("g{c}");
                        p.diffs.push((c, a.clone()));
                        a
                    }
                };
                if !p.add.iter().any(|(a, _, _)| *a == nm) {
                    p.add.push((nm, None, want(c)));
                }
            }
            None => {}
        }
    }
    for (k, orig, codes) in groups {
        let Some(orig) = orig else { continue }; // width unreadable: leave
        let mismatched: Vec<u8> = codes
            .iter()
            .copied()
            .filter(|&c| (want(c) - orig).abs() > 1.0)
            .collect();
        if mismatched.is_empty() {
            continue;
        }
        let matching_used = codes
            .iter()
            .any(|&c| (want(c) - orig).abs() <= 1.0 && used.contains(&c));
        // keep the glyph's width if some used code relies on it; else retarget
        let target = if matching_used {
            orig
        } else {
            let first = mismatched
                .iter()
                .copied()
                .find(|c| used.contains(c))
                .unwrap_or(mismatched[0]);
            let t = want(first);
            p.set_width.push((k.clone(), t));
            t
        };
        for c in mismatched {
            if (want(c) - target).abs() <= 1.0 || !used.contains(&c) {
                continue;
            }
            let base = name_of(c).unwrap_or_else(|| format!("g{c}"));
            let alias = format!("{base}.w{c}");
            p.add.push((alias.clone(), Some(k.clone()), want(c)));
            p.diffs.push((c, alias));
        }
    }
    p
}

pub fn fix_embedded_simple(
    ctx: &mut Ctx,
    n: ObjNum,
    d: &Dict,
    fd: Option<&Dict>,
    codes: &BTreeSet<u8>,
) {
    let Some(fd) = fd else { return };
    let name = super::font_name(d);
    let (key, prog_obj) = if let Some(o) = fd.get("FontFile") {
        ("FontFile", o.clone())
    } else if let Some(o) = fd.get("FontFile3") {
        ("FontFile3", o.clone())
    } else {
        return;
    };
    let Some(Object::Stream(ps)) = Some(ctx.doc.resolve(&prog_obj).clone()) else {
        return;
    };
    let Some(raw) = filters::decode_full(&ps) else {
        return;
    };
    let flags = super::flags_of(Some(fd));
    let symbolic = flags & super::FLAG_SYMBOLIC != 0;
    let std = encoding::std14_name(&name);
    let widths_known = super::has_widths(ctx, d);
    let sub = ps.dict.name("Subtype").map(|s| s.to_vec());
    let mut all: BTreeSet<u8> = codes.clone();
    if let (Some(first), Some(w)) = (
        d.get("FirstChar")
            .map(|o| ctx.doc.resolve(o))
            .and_then(|o| o.as_i64()),
        d.get("Widths")
            .map(|o| ctx.doc.resolve(o))
            .and_then(|o| o.as_array()),
    ) {
        for i in 0..w.len() {
            let c = first + i as i64;
            if (0..256).contains(&c) {
                all.insert(c as u8);
            }
        }
    }
    let wtab: Vec<f64> = (0..=255u8)
        .map(|c| {
            if widths_known {
                super::pdf_width(ctx, d, Some(fd), c).unwrap_or(0.0)
            } else {
                0.0
            }
        })
        .collect();
    let want = |c: u8| wtab[c as usize];
    if key == "FontFile" {
        let len1 = ps
            .dict
            .get("Length1")
            .and_then(|o| o.as_i64())
            .map(|v| v as usize);
        let Some(t1) = Type1::parse(&raw, len1) else {
            ctx.warn(format!(
                "font {name}: embedded Type 1 program could not be parsed"
            ));
            return;
        };
        let enc = simple_encoding(&ctx.doc, d, t1.builtin.as_ref(), symbolic, std);
        let pl: Plan<String> = if widths_known {
            plan(
                &all,
                codes,
                &want,
                &|c| enc.get(c).map(|s| s.to_string()),
                &|c| {
                    enc.get(c)
                        .filter(|g| *g != ".notdef" && t1.has(g))
                        .map(|g| (g.to_string(), t1.width(g)))
                },
                &|g| t1.has(g),
            )
        } else {
            Plan::default()
        };
        let fdn = fd_num(ctx, n);
        if !pl.set_width.is_empty() || !pl.add.is_empty() {
            let widths: HashMap<String, f64> = pl.set_width.iter().cloned().collect();
            let (prog, l1, l2) = t1.rebuild(&widths, &pl.add);
            let mut s = Stream::default();
            filters::set_stream_data(&mut s, &prog, &[]);
            s.dict.set("Length1", l1 as i64);
            s.dict.set("Length2", l2 as i64);
            s.dict.set("Length3", (prog.len() - l1 - l2) as i64);
            let sn = ctx.doc.add(Object::Stream(s));
            super::set_key(ctx, fdn, "FontFile", Object::Ref(sn));
            if !pl.set_width.is_empty() || pl.add.iter().any(|a| a.1.is_some()) {
                ctx.fix("matched Type 1 glyph widths to the font dictionary");
            }
            if pl.add.iter().any(|a| a.1.is_none()) {
                ctx.fix("added blank glyphs for undefined codes");
            }
            add_differences(ctx, n, d, &pl.diffs);
        }
        if ctx.opts.part == 1 {
            let mut names: Vec<String> = t1
                .glyph_names()
                .into_iter()
                .filter(|g| *g != ".notdef")
                .map(|s| s.to_string())
                .collect();
            names.extend(pl.add.iter().map(|(a, _, _)| a.clone()));
            let cs: String = names.iter().map(|g| format!("/{g}")).collect();
            super::set_key(ctx, fdn, "CharSet", Object::String(cs.into_bytes()));
        } else if super::remove_key(ctx, fdn, "CharSet") {
            ctx.fix("removed CharSet");
        }
        return;
    }
    let cff_data = if sub.as_deref() == Some(b"OpenType") {
        match super::truetype::TtFont::parse(&raw)
            .and_then(|t| t.table(b"CFF ").map(|c| c.to_vec()))
        {
            Some(c) => c,
            None => return,
        }
    } else {
        raw.clone()
    };
    let Some(cf) = cff::Cff::parse(&cff_data) else {
        ctx.warn(format!(
            "font {name}: embedded CFF program could not be parsed"
        ));
        return;
    };
    if cf.is_cid() {
        return;
    }
    let builtin = cf.builtin_encoding();
    let enc = simple_encoding(&ctx.doc, d, builtin.as_ref(), symbolic, std);
    let pl: Plan<u16> = if widths_known {
        plan(
            &all,
            codes,
            &want,
            &|c| enc.get(c).map(|s| s.to_string()),
            &|c| {
                enc.get(c)
                    .filter(|g| *g != ".notdef")
                    .and_then(|g| cf.gid_by_name(g))
                    .filter(|&g| g != 0)
                    .map(|g| (g, cf.width(g)))
            },
            &|g| cf.gid_by_name(g).is_some(),
        )
    } else {
        Plan::default()
    };
    let fdn = fd_num(ctx, n);
    let mut pl = pl;
    if cf.has_supplements() && !d.has("Encoding") {
        // make the built-in encoding explicit: not every reader applies CFF
        // encoding supplements
        for &c in &all {
            if let Some(g) = enc.get(c)
                && !pl.diffs.iter().any(|(dc, _)| *dc == c)
            {
                pl.diffs.push((c, g.to_string()));
            }
        }
        pl.diffs.sort();
        ctx.fix("made CFF built-in encoding explicit");
        if pl.set_width.is_empty() && pl.add.is_empty() {
            add_differences(ctx, n, d, &pl.diffs);
        }
    }
    if !pl.set_width.is_empty()
        || !pl.add.is_empty()
        || (cf.needs_int_widths() && !codes.is_empty())
    {
        let widths: BTreeMap<u16, f64> = pl.set_width.iter().cloned().collect();
        let adds: Vec<(cff::NewGlyph, Option<u16>, f64)> = pl
            .add
            .iter()
            .map(|(nm, k, w)| (cff::NewGlyph::Name(nm.clone()), *k, *w))
            .collect();
        let rebuilt = cf.rebuild(&widths, &adds).and_then(|c| {
            if sub.as_deref() == Some(b"OpenType") {
                cff::rewrap_otf(&raw, &c).map(|o| (o, true))
            } else {
                Some((c, false))
            }
        });
        if let Some((newcff, is_otf)) = rebuilt {
            let mut s = Stream::default();
            filters::set_stream_data(&mut s, &newcff, &[]);
            s.dict.set(
                "Subtype",
                Object::name(if is_otf { "OpenType" } else { "Type1C" }),
            );
            let sn = ctx.doc.add(Object::Stream(s));
            super::set_key(ctx, fdn, "FontFile3", Object::Ref(sn));
            if !pl.set_width.is_empty() || pl.add.iter().any(|a| a.1.is_some()) {
                ctx.fix("matched CFF glyph widths to the font dictionary");
            }
            if pl.add.iter().any(|a| a.1.is_none()) {
                ctx.fix("added blank glyphs for undefined codes");
            }
            add_differences(ctx, n, d, &pl.diffs);
        } else {
            ctx.warn(format!("font {name}: could not rebuild CFF program"));
        }
    }
    if ctx.opts.part != 1 && super::remove_key(ctx, fdn, "CharSet") {
        ctx.fix("removed CharSet");
    }
}

/// Add Differences entries (code -> new glyph name) to a simple font.
fn add_differences(ctx: &mut Ctx, n: ObjNum, d: &Dict, diffs: &[(u8, String)]) {
    if diffs.is_empty() {
        return;
    }
    let enc = d.get("Encoding").map(|o| ctx.doc.resolve(o).clone());
    let mut ed = match enc {
        Some(Object::Dict(e)) => e,
        Some(Object::Name(nm)) => crate::dict! { "BaseEncoding" => Object::Name(nm) },
        _ => Dict::new(),
    };
    ed.set("Type", Object::name("Encoding"));
    let mut arr = ed
        .get("Differences")
        .map(|o| ctx.doc.resolve(o).clone())
        .and_then(|o| o.as_array().cloned())
        .unwrap_or_default();
    for (c, nm) in diffs {
        arr.push(Object::Int(*c as i64));
        arr.push(Object::Name(nm.as_bytes().to_vec()));
    }
    ed.set("Differences", Object::Array(arr));
    match d.get("Encoding") {
        Some(Object::Ref(r)) => {
            ctx.doc.objects.insert(*r, Object::Dict(ed));
        }
        _ => super::set_key(ctx, n, "Encoding", Object::Dict(ed)),
    }
}
