//! PDF/A level U: every character code shown must map to Unicode. Existing
//! ToUnicode maps are completed from glyph names and hints gathered while
//! fonts were rebuilt; codes with no knowable meaning map to the Private Use
//! Area (as Word does for symbol fonts), and the report says so.

use super::cmap::{self, CMap};
use super::encoding::{glyph_unicode, simple_encoding};
use crate::convert::Ctx;
use crate::filters;
use crate::object::{ObjNum, Object, Stream};
use std::collections::BTreeMap;

fn usable(t: &str) -> bool {
    !t.is_empty() && !t.chars().any(|c| matches!(c as u32, 0 | 0xFEFF | 0xFFFE))
}

pub fn complete(ctx: &mut Ctx) {
    let fonts: Vec<ObjNum> = ctx.font_usage.keys().copied().collect();
    let mut pua_total = 0usize;
    for n in fonts {
        let Some(d) = ctx.doc.get(n).and_then(|o| o.as_dict()).cloned() else {
            continue;
        };
        let used = ctx.font_usage.get(&n).cloned().unwrap_or_default();
        let sub = d.name("Subtype").unwrap_or(b"").to_vec();
        let existing: Option<CMap> = d
            .get("ToUnicode")
            .map(|o| ctx.doc.resolve(o).clone())
            .and_then(|o| o.as_stream().and_then(filters::decode_full))
            .map(|b| CMap::parse(&b));
        let hints = ctx.unicode_hints.get(&n).cloned().unwrap_or_default();
        // (code, nbytes) -> text
        let mut map: BTreeMap<(u32, usize), String> = BTreeMap::new();
        let mut pua = 0;
        if sub == b"Type0" {
            let cm = match d.get("Encoding").map(|o| ctx.doc.resolve(o).clone()) {
                Some(Object::Stream(s)) => filters::decode_full(&s)
                    .map(|b| CMap::parse(&b))
                    .unwrap_or_else(CMap::identity),
                _ => CMap::identity(),
            };
            for s in &used {
                for (code, nb) in cm.codes(s) {
                    if map.contains_key(&(code, nb)) {
                        continue;
                    }
                    let t = existing
                        .as_ref()
                        .and_then(|e| e.bf.get(&code).cloned())
                        .filter(|t| usable(t))
                        .or_else(|| hints.get(&code).cloned().filter(|t| usable(t)));
                    let t = match t {
                        Some(t) => t,
                        None => {
                            pua += 1;
                            let cid = cm.cid(code, nb).unwrap_or(code);
                            char::from_u32(0xF0000 + (cid & 0xFFFF))
                                .unwrap()
                                .to_string()
                        }
                    };
                    map.insert((code, nb), t);
                }
            }
            // keep every existing mapping too
            if let Some(e) = &existing {
                let nb = cm.codespace.first().map(|c| c.0).unwrap_or(2);
                for (c, t) in &e.bf {
                    map.entry((*c, nb)).or_insert_with(|| t.clone());
                }
            }
        } else {
            let fd = d
                .get("FontDescriptor")
                .and_then(|o| ctx.doc.resolve_dict(o))
                .cloned();
            let symbolic = fd
                .as_ref()
                .and_then(|f| f.get("Flags"))
                .and_then(|o| o.as_i64())
                .unwrap_or(0)
                & 4
                != 0;
            let name = super::font_name(&d);
            let std = super::encoding::std14_name(&name);
            let enc = simple_encoding(&ctx.doc, &d, None, symbolic, std);
            let mut codes: Vec<u8> = used.iter().flat_map(|s| s.iter().copied()).collect();
            codes.sort_unstable();
            codes.dedup();
            for c in codes {
                let t = existing
                    .as_ref()
                    .and_then(|e| e.bf.get(&(c as u32)).cloned())
                    .filter(|t| usable(t))
                    .or_else(|| hints.get(&(c as u32)).cloned().filter(|t| usable(t)))
                    .or_else(|| {
                        enc.get(c)
                            .and_then(glyph_unicode)
                            .and_then(char::from_u32)
                            .map(|ch| ch.to_string())
                            .filter(|t| usable(t))
                    });
                let t = match t {
                    Some(t) => t,
                    None => {
                        pua += 1;
                        char::from_u32(0xF000 + c as u32).unwrap().to_string()
                    }
                };
                map.insert((c as u32, 1), t);
            }
            if let Some(e) = &existing {
                for (c, t) in &e.bf {
                    if *c < 256 {
                        map.entry((*c, 1)).or_insert_with(|| t.clone());
                    }
                }
            }
        }
        if map.is_empty() {
            continue;
        }
        let complete_already = existing
            .as_ref()
            .is_some_and(|e| map.iter().all(|((c, _), t)| e.bf.get(c) == Some(t)));
        if complete_already {
            continue;
        }
        let entries: Vec<(u32, usize, String)> =
            map.into_iter().map(|((c, n), t)| (c, n, t)).collect();
        let data = cmap::write_tounicode(&entries);
        let mut s = Stream::default();
        filters::set_stream_data(&mut s, &data, &[]);
        let sn = ctx.doc.add(Object::Stream(s));
        if let Some(dm) = ctx.doc.get_mut(n).and_then(|o| o.as_dict_mut()) {
            dm.set("ToUnicode", Object::Ref(sn));
        }
        ctx.fix("completed ToUnicode map");
        if pua > 0 {
            pua_total += pua;
            ctx.warn(format!("font {}: {pua} characters have no known Unicode meaning; mapped to the Private Use Area", super::font_name(&d)));
        }
    }
    if pua_total > 0 {
        ctx.fix("characters mapped to the Private Use Area");
    }
}
