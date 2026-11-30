//! Content streams: parse into operations and serialise back.

use crate::lexer::{ObjParser, Token, is_white};
use crate::object::{Dict, Object};
use crate::writer::write_obj;

#[derive(Clone, Debug, PartialEq)]
pub struct Op {
    pub op: Vec<u8>,
    pub args: Vec<Object>,
}

impl Op {
    pub fn new(op: &str, args: Vec<Object>) -> Op {
        Op {
            op: op.as_bytes().to_vec(),
            args,
        }
    }
    pub fn is(&self, s: &str) -> bool {
        self.op == s.as_bytes()
    }
    /// For inline images: (dict, data).
    pub fn inline_image(&self) -> Option<(&Dict, &[u8])> {
        if self.op != b"BI" {
            return None;
        }
        match (self.args.first(), self.args.get(1)) {
            (Some(Object::Dict(d)), Some(Object::String(s))) => Some((d, s)),
            _ => None,
        }
    }
}

/// Expand inline-image abbreviations to the full key names.
pub fn expand_inline_key(k: &[u8]) -> &[u8] {
    match k {
        b"BPC" => b"BitsPerComponent",
        b"CS" => b"ColorSpace",
        b"D" => b"Decode",
        b"DP" => b"DecodeParms",
        b"F" => b"Filter",
        b"H" => b"Height",
        b"IM" => b"ImageMask",
        b"I" => b"Interpolate",
        b"W" => b"Width",
        b"L" => b"Length",
        _ => k,
    }
}

pub fn expand_inline_value(v: &Object) -> Object {
    let f = |n: &[u8]| -> Object {
        match n {
            b"G" => Object::name("DeviceGray"),
            b"RGB" => Object::name("DeviceRGB"),
            b"CMYK" => Object::name("DeviceCMYK"),
            b"I" => Object::name("Indexed"),
            b"AHx" | b"A85" | b"LZW" | b"Fl" | b"RL" | b"CCF" | b"DCT" => {
                Object::Name(crate::filters::expand(n))
            }
            _ => Object::Name(n.to_vec()),
        }
    };
    match v {
        Object::Name(n) => f(n),
        Object::Array(a) => Object::Array(a.iter().map(expand_inline_value).collect()),
        o => o.clone(),
    }
}

fn inline_dict_full(d: &Dict) -> Dict {
    let mut out = Dict::new();
    for (k, v) in d.iter() {
        out.set_raw(expand_inline_key(k).to_vec(), expand_inline_value(v));
    }
    out
}

/// Bytes of an unfiltered inline image, if computable.
fn inline_len(d: &Dict) -> Option<usize> {
    let full = inline_dict_full(d);
    if full.has("Filter") {
        return None;
    }
    let w = full.get("Width")?.as_i64()? as usize;
    let h = full.get("Height")?.as_i64()? as usize;
    let mask = full
        .get("ImageMask")
        .and_then(|o| o.as_bool())
        .unwrap_or(false);
    let bpc = if mask {
        1
    } else {
        full.get("BitsPerComponent")
            .and_then(|o| o.as_i64())
            .unwrap_or(8) as usize
    };
    let comps = if mask {
        1
    } else {
        match full.get("ColorSpace") {
            Some(Object::Name(n)) => match n.as_slice() {
                b"DeviceGray" | b"CalGray" | b"Indexed" => 1,
                b"DeviceRGB" | b"CalRGB" | b"Lab" => 3,
                b"DeviceCMYK" => 4,
                _ => return None, // named resource: unknown here
            },
            Some(Object::Array(a)) if a.first().and_then(|o| o.as_name()) == Some(b"Indexed") => 1,
            _ => return None,
        }
    };
    Some((w * comps * bpc).div_ceil(8) * h)
}

pub fn parse(data: &[u8]) -> Vec<Op> {
    let mut ops = Vec::new();
    let mut p = ObjParser::new(data, 0);
    let mut args: Vec<Object> = Vec::new();
    loop {
        let Some(t) = p.next_token() else { break };
        match t {
            Token::Keyword(k) => {
                match k.as_slice() {
                    b"true" => {
                        args.push(Object::Bool(true));
                        continue;
                    }
                    b"false" => {
                        args.push(Object::Bool(false));
                        continue;
                    }
                    b"null" => {
                        args.push(Object::Null);
                        continue;
                    }
                    _ => {}
                }
                if k == b"BI" {
                    // inline image
                    let mut d = Dict::new();
                    loop {
                        match p.next_token() {
                            Some(Token::Name(n)) => {
                                if let Some(t) = p.next_token() {
                                    let v = p.object_from(t, 0);
                                    d.set_raw(n, v);
                                }
                            }
                            Some(Token::Keyword(k)) if k == b"ID" => break,
                            Some(_) => {}
                            None => break,
                        }
                    }
                    let mut pos = p.pos();
                    // single whitespace after ID
                    if pos < data.len() && is_white(data[pos]) {
                        pos += 1;
                    }
                    let (img, end) = match inline_len(&d) {
                        Some(n) if pos + n <= data.len() && ei_follows(data, pos + n) => {
                            (data[pos..pos + n].to_vec(), skip_ei(data, pos + n))
                        }
                        _ => find_ei(data, pos),
                    };
                    ops.push(Op {
                        op: b"BI".to_vec(),
                        args: vec![Object::Dict(d), Object::String(img)],
                    });
                    p = ObjParser::new(data, end);
                    args.clear();
                    continue;
                }
                ops.push(Op {
                    op: k,
                    args: std::mem::take(&mut args),
                });
            }
            Token::ArrayEnd | Token::DictEnd | Token::BraceStart | Token::BraceEnd => {}
            t => {
                let o = p.object_from(t, 0);
                args.push(o);
            }
        }
    }
    ops
}

fn ei_follows(data: &[u8], mut pos: usize) -> bool {
    while pos < data.len() && is_white(data[pos]) {
        pos += 1;
    }
    data[pos..].starts_with(b"EI")
        && data
            .get(pos + 2)
            .is_none_or(|&b| is_white(b) || crate::lexer::is_delim(b))
}

fn skip_ei(data: &[u8], mut pos: usize) -> usize {
    while pos < data.len() && is_white(data[pos]) {
        pos += 1;
    }
    (pos + 2).min(data.len())
}

/// Find "EI" ending an inline image: whitespace before, whitespace/EOF after,
/// and what follows must look like content (operators), not binary.
fn find_ei(data: &[u8], start: usize) -> (Vec<u8>, usize) {
    let mut i = start;
    while i + 1 < data.len() {
        if data[i] == b'E'
            && data[i + 1] == b'I'
            && i > start
            && is_white(data[i - 1])
            && data.get(i + 2).is_none_or(|&b| is_white(b))
        {
            // check the following bytes look like text
            let tail = &data[i + 2..(i + 2 + 32).min(data.len())];
            let printable = tail.iter().all(|&b| b.is_ascii_graphic() || is_white(b));
            if printable {
                let mut e = i - 1;
                // keep data bytes; drop the single whitespace before EI
                if e > start && data[e - 1] == b'\r' && data[e] == b'\n' {
                    e -= 1;
                }
                return (data[start..e.max(start)].to_vec(), i + 2);
            }
        }
        i += 1;
    }
    (data[start.min(data.len())..].to_vec(), data.len())
}

pub fn serialize(ops: &[Op]) -> Vec<u8> {
    let mut out = Vec::new();
    for op in ops {
        if let Some((d, img)) = op.inline_image() {
            out.extend_from_slice(b"BI");
            for (k, v) in d.iter() {
                out.push(b' ');
                crate::writer::write_name(&mut out, k);
                out.push(b' ');
                write_obj(&mut out, v, None);
            }
            out.extend_from_slice(b" ID ");
            out.extend_from_slice(img);
            out.extend_from_slice(b"\nEI\n");
            continue;
        }
        for a in &op.args {
            write_obj(&mut out, a, None);
            out.push(b' ');
        }
        out.extend_from_slice(&op.op);
        out.push(b'\n');
    }
    out
}

/// All operators defined by ISO 32000-1 (Annex A).
pub fn is_known_operator(op: &[u8]) -> bool {
    matches!(
        op,
        b"b" | b"B"
            | b"b*"
            | b"B*"
            | b"BDC"
            | b"BI"
            | b"BMC"
            | b"BT"
            | b"BX"
            | b"c"
            | b"cm"
            | b"CS"
            | b"cs"
            | b"d"
            | b"d0"
            | b"d1"
            | b"Do"
            | b"DP"
            | b"EI"
            | b"EMC"
            | b"ET"
            | b"EX"
            | b"f"
            | b"F"
            | b"f*"
            | b"G"
            | b"g"
            | b"gs"
            | b"h"
            | b"i"
            | b"ID"
            | b"j"
            | b"J"
            | b"K"
            | b"k"
            | b"l"
            | b"m"
            | b"M"
            | b"MP"
            | b"n"
            | b"q"
            | b"Q"
            | b"re"
            | b"RG"
            | b"rg"
            | b"ri"
            | b"s"
            | b"S"
            | b"SC"
            | b"sc"
            | b"SCN"
            | b"scn"
            | b"sh"
            | b"T*"
            | b"Tc"
            | b"Td"
            | b"TD"
            | b"Tf"
            | b"TJ"
            | b"Tj"
            | b"TL"
            | b"Tm"
            | b"Tr"
            | b"Ts"
            | b"Tw"
            | b"Tz"
            | b"v"
            | b"w"
            | b"W"
            | b"W*"
            | b"y"
            | b"'"
            | b"\""
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_ops() {
        let src = b"q 1 0 0 1 10 20 cm BT /F1 12 Tf (Hi \\(x\\)) Tj [(a) -20 (b)] TJ ET Q";
        let ops = parse(src);
        assert_eq!(ops.len(), 8);
        let again = parse(&serialize(&ops));
        assert_eq!(ops, again);
    }
    #[test]
    fn inline_image() {
        let src = b"q BI /W 2 /H 1 /BPC 8 /CS /G ID \x00\xffEI Q";
        let ops = parse(src);
        // computed length = 2 bytes; "EI" directly after data is allowed when length known
        let bi = ops.iter().find(|o| o.is("BI")).unwrap();
        let (_, data) = bi.inline_image().unwrap();
        assert_eq!(data, b"\x00\xff");
    }
}
