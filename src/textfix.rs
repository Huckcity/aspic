//! Removing character codes that would render .notdef, keeping every other
//! glyph exactly where it was: the removed glyph's advance is put back as a
//! TJ adjustment.

use crate::content::{self, Op};
use crate::convert::Ctx;
use crate::filters;
use crate::object::{ObjNum, Object};
use std::collections::{HashMap, HashSet};

/// Codes to remove for one font.
#[derive(Default, Clone, Debug)]
pub struct DropSet {
    /// (code value, byte length) -> width in 1/1000 em
    pub codes: HashMap<(u32, usize), f64>,
    /// splits a string into codes (codespace); None = single byte
    pub cmap: Option<crate::fonts::cmap::CMap>,
}

#[derive(Clone)]
struct TState {
    font: Option<ObjNum>,
    size: f64,
    tc: f64,
    tw: f64,
    tz: f64,
}

pub fn drop_codes(ctx: &mut Ctx) {
    if ctx.drops.is_empty() {
        return;
    }
    let streams = ctx.content_streams.clone();
    let mut done: HashSet<ObjNum> = HashSet::new();
    for (sn, res) in streams {
        if !done.insert(sn) {
            continue;
        }
        let Some(Object::Stream(s)) = ctx.doc.get(sn) else {
            continue;
        };
        let Some(data) = filters::decode_full(s) else {
            continue;
        };
        // font name -> object number in these resources
        let fonts: HashMap<Vec<u8>, ObjNum> = res
            .as_ref()
            .and_then(|r| ctx.doc.resolve_dict(r))
            .and_then(|r| r.get("Font"))
            .and_then(|f| ctx.doc.resolve_dict(f))
            .map(|f| {
                f.iter()
                    .filter_map(|(k, v)| v.as_ref().map(|r| (k.clone(), r)))
                    .collect()
            })
            .unwrap_or_default();
        if !fonts.values().any(|f| ctx.drops.contains_key(f)) {
            continue;
        }
        let ops = content::parse(&data);
        let mut out: Vec<Op> = Vec::with_capacity(ops.len());
        let mut st = TState {
            font: None,
            size: 0.0,
            tc: 0.0,
            tw: 0.0,
            tz: 1.0,
        };
        let mut stack: Vec<TState> = Vec::new();
        let mut removed = 0usize;
        for op in ops {
            match op.op.as_slice() {
                b"q" => stack.push(st.clone()),
                b"Q" => {
                    if let Some(s) = stack.pop() {
                        st = s;
                    }
                }
                b"Tf" => {
                    st.font = op
                        .args
                        .first()
                        .and_then(|o| o.as_name())
                        .and_then(|n| fonts.get(n).copied());
                    st.size = op.args.get(1).and_then(|o| o.as_f64()).unwrap_or(0.0);
                }
                b"Tc" => st.tc = op.args.first().and_then(|o| o.as_f64()).unwrap_or(0.0),
                b"Tw" => st.tw = op.args.first().and_then(|o| o.as_f64()).unwrap_or(0.0),
                b"Tz" => st.tz = op.args.first().and_then(|o| o.as_f64()).unwrap_or(100.0) / 100.0,
                _ => {}
            }
            let show = matches!(op.op.as_slice(), b"Tj" | b"TJ" | b"'" | b"\"");
            let drop = st.font.and_then(|f| ctx.drops.get(&f));
            let (Some(ds), true) = (drop, show) else {
                out.push(op);
                continue;
            };
            // normalise to TJ, applying ' and " side effects first
            let arr: Vec<Object> = match op.op.as_slice() {
                b"TJ" => op
                    .args
                    .first()
                    .and_then(|o| o.as_array())
                    .cloned()
                    .unwrap_or_default(),
                b"Tj" => op.args.first().cloned().into_iter().collect(),
                b"'" => {
                    out.push(Op::new("T*", vec![]));
                    op.args.first().cloned().into_iter().collect()
                }
                _ => {
                    // aw ac string "
                    if let (Some(aw), Some(ac)) = (op.args.first(), op.args.get(1)) {
                        st.tw = aw.as_f64().unwrap_or(0.0);
                        st.tc = ac.as_f64().unwrap_or(0.0);
                        out.push(Op::new("Tw", vec![aw.clone()]));
                        out.push(Op::new("Tc", vec![ac.clone()]));
                    }
                    out.push(Op::new("T*", vec![]));
                    op.args.get(2).cloned().into_iter().collect()
                }
            };
            let mut new_arr: Vec<Object> = Vec::new();
            let mut changed = false;
            for item in arr {
                let Object::String(s) = item else {
                    new_arr.push(item);
                    continue;
                };
                let codes: Vec<(u32, usize)> = match &ds.cmap {
                    Some(c) => c.codes(&s),
                    None => s.iter().map(|&b| (b as u32, 1)).collect(),
                };
                let mut cur: Vec<u8> = Vec::new();
                let mut pos = 0;
                for (code, n) in codes {
                    let bytes = &s[pos..pos + n];
                    pos += n;
                    if let Some(&w) = ds.codes.get(&(code, n)) {
                        changed = true;
                        removed += 1;
                        if !cur.is_empty() {
                            new_arr.push(Object::String(std::mem::take(&mut cur)));
                        }
                        if st.size != 0.0 {
                            let tw = if n == 1 && code == 32 { st.tw } else { 0.0 };
                            let adj = -(w + (st.tc + tw) * 1000.0 / st.size);
                            if adj != 0.0 {
                                new_arr.push(Object::Real(adj));
                            }
                        }
                    } else {
                        cur.extend_from_slice(bytes);
                    }
                }
                if !cur.is_empty() {
                    new_arr.push(Object::String(cur));
                }
            }
            if !changed && op.op != b"'" && op.op != b"\"" {
                out.push(op);
                continue;
            }
            // merge adjacent numbers
            let mut merged: Vec<Object> = Vec::new();
            for x in new_arr {
                if let (Some(Object::Real(a)), Some(b)) = (merged.last_mut(), x.as_f64())
                    && !matches!(x, Object::String(_))
                {
                    *a += b;
                    continue;
                }
                merged.push(match x {
                    Object::Int(i) => Object::Real(i as f64),
                    o => o,
                });
            }
            out.push(Op::new("TJ", vec![Object::Array(merged)]));
        }
        if removed > 0 {
            let bytes = content::serialize(&out);
            if let Some(Object::Stream(s)) = ctx.doc.get_mut(sn) {
                filters::set_stream_data(s, &bytes, &[]);
            }
            ctx.fix("removed characters that would show .notdef");
        }
    }
}
