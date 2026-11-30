//! Serialising a document as a fresh PDF file: renumbered objects, a classic
//! cross-reference table, and syntax that satisfies ISO 19005 clause 6.1.

use crate::document::Document;
use crate::object::{Dict, ObjNum, Object};
use md5::{Digest, Md5};
use std::collections::{HashMap, VecDeque};

thread_local! {
    /// PDF/A-1 limits reals to +-32767.
    pub static REAL_LIMIT: std::cell::Cell<f64> = const { std::cell::Cell::new(3.4e38) };
}

pub fn write_real(out: &mut Vec<u8>, r: f64) {
    if !r.is_finite() || r.abs() < 1e-12 {
        out.push(b'0');
        return;
    }
    let lim = REAL_LIMIT.with(|c| c.get());
    let r = r.clamp(-lim, lim);
    if r == r.trunc() && r.abs() < 1e15 {
        out.extend_from_slice(format!("{}", r as i64).as_bytes());
        return;
    }
    // shortest representation that round-trips; at most 12 decimals
    let mut s = format!("{r}");
    if let Some(dot) = s.find('.')
        && s.len() - dot - 1 > 12
    {
        s = format!("{r:.12}");
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    if s == "-0" {
        s = "0".into();
    }
    out.extend_from_slice(s.as_bytes());
}

/// Names must be UTF-8 and at most 127 bytes in PDF/A: anything else is
/// replaced, consistently everywhere, by a name derived from its bytes.
pub fn safe_name(n: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    if n.len() <= 127 && std::str::from_utf8(n).is_ok() {
        return std::borrow::Cow::Borrowed(n);
    }
    let h = md5::Md5::digest(n);
    let hex: String = h.iter().take(6).map(|b| format!("{b:02X}")).collect();
    let prefix: String = n
        .iter()
        .take_while(|b| b.is_ascii_alphanumeric())
        .take(40)
        .map(|&b| b as char)
        .collect();
    std::borrow::Cow::Owned(format!("{prefix}N{hex}").into_bytes())
}

pub fn write_name(out: &mut Vec<u8>, n: &[u8]) {
    out.push(b'/');
    let n = safe_name(n);
    for &b in n.iter() {
        if b <= b' ' || b >= 0x7f || b == b'#' || crate::lexer::is_delim(b) {
            out.extend_from_slice(format!("#{b:02X}").as_bytes());
        } else {
            out.push(b);
        }
    }
}

pub fn write_string(out: &mut Vec<u8>, s: &[u8]) {
    let binary = s
        .iter()
        .filter(|&&b| !(0x20..0x7f).contains(&b) && !matches!(b, b'\n' | b'\r' | b'\t'))
        .count();
    if binary * 4 > s.len().max(1) {
        out.push(b'<');
        for &b in s {
            out.extend_from_slice(format!("{b:02X}").as_bytes());
        }
        out.push(b'>');
    } else {
        out.push(b'(');
        for &b in s {
            match b {
                b'(' | b')' | b'\\' => {
                    out.push(b'\\');
                    out.push(b);
                }
                b'\r' => out.extend_from_slice(b"\\r"),
                b'\n' => out.extend_from_slice(b"\\n"),
                0x20..=0x7e | b'\t' => out.push(b),
                _ => out.extend_from_slice(format!("\\{b:03o}").as_bytes()),
            }
        }
        out.push(b')');
    }
}

/// Serialise a direct object. `map` renumbers references; refs that are not
/// in the map are written as null.
pub fn write_obj(out: &mut Vec<u8>, o: &Object, map: Option<&HashMap<ObjNum, ObjNum>>) {
    match o {
        Object::Null => out.extend_from_slice(b"null"),
        Object::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Object::Int(i) => {
            let i = (*i).clamp(i32::MIN as i64 + 1, i32::MAX as i64);
            out.extend_from_slice(i.to_string().as_bytes())
        }
        Object::Real(r) => write_real(out, *r),
        Object::String(s) => write_string(out, s),
        Object::Name(n) => write_name(out, n),
        Object::Array(a) => {
            out.push(b'[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(b' ');
                }
                write_obj(out, x, map);
            }
            out.push(b']');
        }
        Object::Dict(d) => write_dict(out, d, map),
        Object::Stream(s) => write_dict(out, &s.dict, map),
        Object::Ref(r) => match map {
            Some(m) => match m.get(r) {
                Some(n) => out.extend_from_slice(format!("{n} 0 R").as_bytes()),
                None => out.extend_from_slice(b"null"),
            },
            None => out.extend_from_slice(format!("{r} 0 R").as_bytes()),
        },
    }
}

fn write_dict(out: &mut Vec<u8>, d: &Dict, map: Option<&HashMap<ObjNum, ObjNum>>) {
    out.extend_from_slice(b"<<");
    for (k, v) in d.iter() {
        if v.is_null() {
            continue;
        }
        if let (Object::Ref(r), Some(m)) = (v, map)
            && !m.contains_key(r)
        {
            continue;
        }
        write_name(out, k);
        out.push(b' ');
        write_obj(out, v, map);
    }
    out.extend_from_slice(b">>");
}

fn collect_refs(o: &Object, out: &mut Vec<ObjNum>) {
    match o {
        Object::Ref(r) => out.push(*r),
        Object::Array(a) => a.iter().for_each(|x| collect_refs(x, out)),
        Object::Dict(d) => d.0.iter().for_each(|(_, x)| collect_refs(x, out)),
        Object::Stream(s) => s.dict.0.iter().for_each(|(_, x)| collect_refs(x, out)),
        _ => {}
    }
}

/// Object numbers reachable from the trailer, in breadth-first order.
pub fn reachable(doc: &Document) -> Vec<ObjNum> {
    let mut order = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut q = VecDeque::new();
    let mut roots = Vec::new();
    for k in ["Root", "Info"] {
        if let Some(o) = doc.trailer.get(k) {
            collect_refs(o, &mut roots);
        }
    }
    for r in roots {
        if seen.insert(r) {
            q.push_back(r);
        }
    }
    while let Some(n) = q.pop_front() {
        let Some(o) = doc.objects.get(&n) else {
            continue;
        };
        order.push(n);
        let mut refs = Vec::new();
        collect_refs(o, &mut refs);
        for r in refs {
            if doc.objects.contains_key(&r) && seen.insert(r) {
                q.push_back(r);
            }
        }
    }
    order
}

/// Write the document. The trailer gets Root, Info (if present), Size and a
/// fresh ID.
pub fn write(doc: &Document, version: &str) -> Vec<u8> {
    let order = reachable(doc);
    let mut map = HashMap::new();
    for (i, n) in order.iter().enumerate() {
        map.insert(*n, (i + 1) as ObjNum);
    }
    let mut out = Vec::with_capacity(1 << 20);
    out.extend_from_slice(format!("%PDF-{version}\n").as_bytes());
    out.extend_from_slice(&[b'%', 0xE2, 0xE3, 0xCF, 0xD3, b'\n']);
    let mut offsets = Vec::with_capacity(order.len());
    let mut hasher = Md5::new();
    for n in &order {
        let o = &doc.objects[n];
        offsets.push(out.len());
        let new = map[n];
        out.extend_from_slice(format!("{new} 0 obj\n").as_bytes());
        match o {
            Object::Stream(s) => {
                let mut d = s.dict.clone();
                d.set("Length", s.data.len() as i64);
                write_dict(&mut out, &d, Some(&map));
                out.extend_from_slice(b"\nstream\n");
                out.extend_from_slice(&s.data);
                out.extend_from_slice(b"\nendstream");
                hasher.update(&s.data[..s.data.len().min(4096)]);
            }
            _ => write_obj(&mut out, o, Some(&map)),
        }
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref_pos = out.len();
    let size = order.len() + 1;
    out.extend_from_slice(format!("xref\n0 {size}\n").as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for off in &offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    hasher.update(out.len().to_le_bytes());
    let id = hasher.finalize().to_vec();
    let mut tr = Dict::new();
    tr.set("Size", size as i64);
    if let Some(r) = doc.trailer.get("Root") {
        tr.set("Root", r.clone());
    }
    if let Some(Object::Ref(r)) = doc.trailer.get("Info") {
        tr.set("Info", Object::Ref(*r));
    }
    let id0 = doc
        .trailer
        .get("ID")
        .and_then(|o| o.as_array())
        .and_then(|a| a.first())
        .and_then(|o| o.as_string())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_vec())
        .unwrap_or_else(|| id.clone());
    tr.set("ID", vec![Object::String(id0), Object::String(id)]);
    out.extend_from_slice(b"trailer\n");
    write_dict(&mut out, &tr, Some(&map));
    out.extend_from_slice(format!("\nstartxref\n{xref_pos}\n%%EOF\n").as_bytes());
    out
}
