//! Stream filters: decoding of the general-purpose filters and Flate encoding.

use crate::object::{Dict, Object, Stream};
use flate2::{Compress, Compression, Decompress, FlushCompress, FlushDecompress, Status};

#[derive(Debug)]
pub enum DecodeError {
    /// The filter is an image codec we pass through untouched.
    ImageFilter(Vec<u8>),
    Unsupported(Vec<u8>),
}

/// Filter names in a stream dict, with abbreviations expanded.
pub fn filters(d: &Dict) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    match d.get("Filter") {
        Some(Object::Name(n)) => out.push(expand(n)),
        Some(Object::Array(a)) => {
            for o in a {
                if let Object::Name(n) = o {
                    out.push(expand(n));
                }
            }
        }
        _ => {}
    }
    out
}

pub fn decode_parms(d: &Dict, i: usize) -> Option<Dict> {
    let p = d.get("DecodeParms")?;
    match p {
        Object::Dict(pd) if i == 0 => Some(pd.clone()),
        Object::Array(a) => a.get(i).and_then(|o| o.as_dict()).cloned(),
        _ => None,
    }
}

pub fn expand(n: &[u8]) -> Vec<u8> {
    match n {
        b"AHx" => b"ASCIIHexDecode".to_vec(),
        b"A85" => b"ASCII85Decode".to_vec(),
        b"LZW" => b"LZWDecode".to_vec(),
        b"Fl" => b"FlateDecode".to_vec(),
        b"RL" => b"RunLengthDecode".to_vec(),
        b"CCF" => b"CCITTFaxDecode".to_vec(),
        b"DCT" => b"DCTDecode".to_vec(),
        _ => n.to_vec(),
    }
}

pub fn is_image_filter(n: &[u8]) -> bool {
    matches!(
        n,
        b"DCTDecode" | b"JPXDecode" | b"JBIG2Decode" | b"CCITTFaxDecode"
    )
}

/// Decode one general filter.
pub fn decode_one(name: &[u8], data: &[u8], parms: Option<&Dict>) -> Result<Vec<u8>, DecodeError> {
    let out = match name {
        b"FlateDecode" => inflate(data),
        b"LZWDecode" => {
            let early = parms
                .and_then(|p| p.get("EarlyChange"))
                .and_then(|o| o.as_i64())
                .unwrap_or(1);
            lzw_decode(data, early != 0)
        }
        b"ASCIIHexDecode" => ascii_hex(data),
        b"ASCII85Decode" => ascii85(data),
        b"RunLengthDecode" => run_length(data),
        b"Crypt" => data.to_vec(),
        b"BrotliDecode" => {
            use std::io::Read;
            let mut out = Vec::new();
            let mut d = brotli_decompressor::Decompressor::new(data, 4096);
            let _ = d.read_to_end(&mut out);
            out
        }
        n if is_image_filter(n) => return Err(DecodeError::ImageFilter(n.to_vec())),
        n => return Err(DecodeError::Unsupported(n.to_vec())),
    };
    if matches!(name, b"FlateDecode" | b"LZWDecode" | b"BrotliDecode")
        && let Some(p) = parms
    {
        return Ok(unpredict(out, p));
    }
    Ok(out)
}

/// Fully decode a stream's general-purpose filters. Stops at the first image
/// filter and returns the remaining (image) filters with their parms.
pub struct Decoded {
    pub data: Vec<u8>,
    /// Filters not applied (image codecs), in order, with decode parms.
    pub remaining: Vec<(Vec<u8>, Option<Dict>)>,
}

pub fn decode_stream(s: &Stream) -> Result<Decoded, DecodeError> {
    let fs = filters(&s.dict);
    let mut data = s.data.clone();
    for (i, f) in fs.iter().enumerate() {
        let parms = decode_parms(&s.dict, i);
        match decode_one(f, &data, parms.as_ref()) {
            Ok(d) => data = d,
            Err(DecodeError::ImageFilter(_)) => {
                let remaining = fs[i..]
                    .iter()
                    .enumerate()
                    .map(|(j, f)| (f.clone(), decode_parms(&s.dict, i + j)))
                    .collect();
                return Ok(Decoded { data, remaining });
            }
            Err(e) => return Err(e),
        }
    }
    Ok(Decoded {
        data,
        remaining: Vec::new(),
    })
}

/// Decoded bytes when the stream has only general filters.
pub fn decode_full(s: &Stream) -> Option<Vec<u8>> {
    match decode_stream(s) {
        Ok(d) if d.remaining.is_empty() => Some(d.data),
        _ => None,
    }
}

/// Replace a stream's data with `data`, Flate-encoded, keeping any image
/// filters that follow.
pub fn set_stream_data(s: &mut Stream, data: &[u8], remaining: &[(Vec<u8>, Option<Dict>)]) {
    let compressed = deflate(data);
    let use_flate = compressed.len() < data.len() || !remaining.is_empty() || data.len() > 64;
    let mut fl: Vec<Object> = Vec::new();
    let mut dp: Vec<Object> = Vec::new();
    if use_flate {
        fl.push(Object::name("FlateDecode"));
        dp.push(Object::Null);
    }
    for (f, p) in remaining {
        fl.push(Object::Name(f.clone()));
        dp.push(p.clone().map(Object::Dict).unwrap_or(Object::Null));
    }
    s.dict.remove("Filter");
    s.dict.remove("DecodeParms");
    s.dict.remove("FFilter");
    s.dict.remove("FDecodeParms");
    if fl.len() == 1 {
        s.dict.set("Filter", fl.pop().unwrap());
        if let Some(Object::Dict(p)) = dp.pop() {
            s.dict.set("DecodeParms", p);
        }
    } else if fl.len() > 1 {
        s.dict.set("Filter", Object::Array(fl));
        if dp.iter().any(|o| !o.is_null()) {
            s.dict.set("DecodeParms", Object::Array(dp));
        }
    }
    s.data = if use_flate { compressed } else { data.to_vec() };
    s.dict.set("Length", s.data.len() as i64);
}

pub fn inflate(data: &[u8]) -> Vec<u8> {
    // Try zlib, then raw deflate; keep whatever decoded before an error.
    let a = inflate_with(data, true);
    if a.1 {
        return a.0;
    }
    let b = inflate_with(data, false);
    if b.1 || b.0.len() > a.0.len() {
        b.0
    } else {
        a.0
    }
}

fn inflate_with(data: &[u8], zlib: bool) -> (Vec<u8>, bool) {
    let mut d = Decompress::new(zlib);
    let mut out: Vec<u8> = Vec::with_capacity(data.len() * 3 + 64);
    let mut ok = false;
    loop {
        if out.capacity() - out.len() < 32 * 1024 {
            out.reserve(out.capacity().max(64 * 1024));
        }
        let in_before = d.total_in();
        let out_before = d.total_out();
        let input = &data[(d.total_in() as usize).min(data.len())..];
        let res = d.decompress_vec(input, &mut out, FlushDecompress::None);
        match res {
            Ok(Status::StreamEnd) => {
                ok = true;
                break;
            }
            Ok(_) => {
                if d.total_in() == in_before && d.total_out() == out_before {
                    // no progress: input exhausted (truncated stream)
                    ok = d.total_in() as usize >= data.len();
                    break;
                }
            }
            Err(_) => break,
        }
        if out.len() > 1 << 31 {
            break;
        }
    }
    (out, ok)
}

pub fn deflate(data: &[u8]) -> Vec<u8> {
    let mut c = Compress::new(Compression::new(6), true);
    let mut out = Vec::with_capacity(data.len() / 2 + 64);
    loop {
        if out.capacity() - out.len() < 1024 {
            out.reserve(out.capacity().max(4096));
        }
        let input = &data[(c.total_in() as usize).min(data.len())..];
        match c.compress_vec(input, &mut out, FlushCompress::Finish) {
            Ok(Status::StreamEnd) => break,
            Ok(_) => {}
            Err(_) => break,
        }
    }
    out
}

fn lzw_decode(data: &[u8], early: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let mut table: Vec<Vec<u8>> = (0..256u32).map(|i| vec![i as u8]).collect();
    table.push(Vec::new()); // 256 clear
    table.push(Vec::new()); // 257 eod
    let mut code_len = 9u32;
    let mut bitbuf: u32 = 0;
    let mut bits = 0u32;
    let mut prev: Option<Vec<u8>> = None;
    let early = if early { 1 } else { 0 };
    for &b in data {
        bitbuf = (bitbuf << 8) | b as u32;
        bits += 8;
        while bits >= code_len {
            let code = (bitbuf >> (bits - code_len)) & ((1 << code_len) - 1);
            bits -= code_len;
            bitbuf &= (1u32 << bits).wrapping_sub(1);
            if code == 256 {
                table.truncate(258);
                code_len = 9;
                prev = None;
                continue;
            }
            if code == 257 {
                return out;
            }
            let entry = if (code as usize) < table.len() {
                table[code as usize].clone()
            } else if let Some(p) = &prev {
                let mut e = p.clone();
                e.push(p[0]);
                e
            } else {
                return out;
            };
            out.extend_from_slice(&entry);
            if let Some(p) = prev
                && table.len() < 4096
            {
                let mut ne = p;
                ne.push(entry[0]);
                table.push(ne);
            }
            let next = table.len() as u32 + early;
            code_len = if next >= 2048 {
                12
            } else if next >= 1024 {
                11
            } else if next >= 512 {
                10
            } else {
                9
            };
            prev = Some(entry);
        }
    }
    out
}

fn ascii_hex(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut hi: Option<u8> = None;
    for &b in data {
        if b == b'>' {
            break;
        }
        let v = match b {
            b'0'..=b'9' => b - b'0',
            b'a'..=b'f' => b - b'a' + 10,
            b'A'..=b'F' => b - b'A' + 10,
            _ => continue,
        };
        match hi {
            None => hi = Some(v),
            Some(h) => {
                out.push(h << 4 | v);
                hi = None;
            }
        }
    }
    if let Some(h) = hi {
        out.push(h << 4);
    }
    out
}

fn ascii85(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut tuple: u64 = 0;
    let mut n = 0;
    let mut i = 0;
    // skip optional <~
    if data.starts_with(b"<~") {
        i = 2;
    }
    while i < data.len() {
        let b = data[i];
        i += 1;
        if b == b'~' {
            break;
        }
        if b == b'z' && n == 0 {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        if !(b'!'..=b'u').contains(&b) {
            continue;
        }
        tuple = tuple * 85 + (b - b'!') as u64;
        n += 1;
        if n == 5 {
            let t = tuple as u32;
            out.extend_from_slice(&t.to_be_bytes());
            tuple = 0;
            n = 0;
        }
    }
    if n > 1 {
        for _ in n..5 {
            tuple = tuple * 85 + 84;
        }
        let t = (tuple as u32).to_be_bytes();
        out.extend_from_slice(&t[..n - 1]);
    }
    out
}

fn run_length(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < data.len() {
        let l = data[i];
        i += 1;
        if l == 128 {
            break;
        } else if l < 128 {
            let n = l as usize + 1;
            let end = (i + n).min(data.len());
            out.extend_from_slice(&data[i..end]);
            i = end;
        } else if i < data.len() {
            let n = 257 - l as usize;
            out.extend(std::iter::repeat_n(data[i], n));
            i += 1;
        }
    }
    out
}

fn unpredict(data: Vec<u8>, p: &Dict) -> Vec<u8> {
    let pred = p.get("Predictor").and_then(|o| o.as_i64()).unwrap_or(1);
    if pred <= 1 {
        return data;
    }
    let colors = p
        .get("Colors")
        .and_then(|o| o.as_i64())
        .unwrap_or(1)
        .clamp(1, 32) as usize;
    let bpc = p
        .get("BitsPerComponent")
        .and_then(|o| o.as_i64())
        .unwrap_or(8)
        .clamp(1, 16) as usize;
    let columns = p
        .get("Columns")
        .and_then(|o| o.as_i64())
        .unwrap_or(1)
        .clamp(1, 1 << 20) as usize;
    let bpp = (colors * bpc).div_ceil(8);
    let row_len = (colors * bpc * columns).div_ceil(8);
    if pred == 2 {
        // TIFF predictor (8-bit only handled exactly)
        let mut out = data;
        if bpc == 8 {
            for row in out.chunks_mut(row_len) {
                for i in bpp..row.len() {
                    row[i] = row[i].wrapping_add(row[i - bpp]);
                }
            }
        } else if bpc == 16 {
            for row in out.chunks_mut(row_len) {
                let mut i = 2 * colors;
                while i + 1 < row.len() {
                    let prev = u16::from_be_bytes([row[i - 2 * colors], row[i - 2 * colors + 1]]);
                    let cur = u16::from_be_bytes([row[i], row[i + 1]]).wrapping_add(prev);
                    row[i..i + 2].copy_from_slice(&cur.to_be_bytes());
                    i += 2;
                }
            }
        }
        return out;
    }
    // PNG predictors
    let mut out = Vec::with_capacity(data.len());
    let mut prev = vec![0u8; row_len];
    let mut i = 0;
    while i < data.len() {
        let ft = data[i];
        i += 1;
        let end = (i + row_len).min(data.len());
        let mut row = data[i..end].to_vec();
        row.resize(row_len, 0);
        i = end;
        match ft {
            1 => {
                for x in bpp..row_len {
                    row[x] = row[x].wrapping_add(row[x - bpp]);
                }
            }
            2 => {
                for x in 0..row_len {
                    row[x] = row[x].wrapping_add(prev[x]);
                }
            }
            3 => {
                for x in 0..row_len {
                    let left = if x >= bpp { row[x - bpp] as u16 } else { 0 };
                    row[x] = row[x].wrapping_add(((left + prev[x] as u16) / 2) as u8);
                }
            }
            4 => {
                for x in 0..row_len {
                    let a = if x >= bpp { row[x - bpp] as i16 } else { 0 };
                    let b = prev[x] as i16;
                    let c = if x >= bpp { prev[x - bpp] as i16 } else { 0 };
                    let pp = a + b - c;
                    let (pa, pb, pc) = ((pp - a).abs(), (pp - b).abs(), (pp - c).abs());
                    let pr = if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    };
                    row[x] = row[x].wrapping_add(pr as u8);
                }
            }
            _ => {}
        }
        out.extend_from_slice(&row);
        prev = row;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flate_roundtrip() {
        let d = b"hello hello hello hello world".repeat(50);
        assert_eq!(inflate(&deflate(&d)), d);
    }
    #[test]
    fn a85() {
        assert_eq!(ascii85(b"87cURD]i,\"Ebo80~>"), b"Hello World!");
    }
    #[test]
    fn rle() {
        assert_eq!(
            run_length(&[2, b'a', b'b', b'c', 254, b'x', 128]),
            b"abcxxx"
        );
    }
}
