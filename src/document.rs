//! Loading a PDF file into memory: xref tables and streams, object streams,
//! incremental updates, decryption, and reconstruction of broken files.

use crate::crypt::Decryptor;
use crate::filters;
use crate::lexer::{Lexer, ObjParser, Token, is_white};
use crate::object::{Dict, ObjNum, Object, Stream};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Copy, Debug)]
enum Entry {
    Offset(usize, #[allow(dead_code)] u16),
    Compressed(u32, u32),
}

#[derive(Default)]
pub struct Document {
    pub objects: BTreeMap<ObjNum, Object>,
    pub trailer: Dict,
    pub version: String,
    pub warnings: Vec<String>,
    pub was_encrypted: bool,
    pub repaired: bool,
    /// Next free object number (above every number defined or referenced).
    pub next_num: ObjNum,
}

#[derive(Debug)]
pub enum LoadError {
    NotPdf,
    NoCatalog,
    Encrypted(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::NotPdf => write!(f, "not a PDF file"),
            LoadError::NoCatalog => write!(f, "no document catalog found"),
            LoadError::Encrypted(s) => {
                write!(f, "encrypted with a password or unsupported handler: {s}")
            }
        }
    }
}

impl std::error::Error for LoadError {}

struct Loader<'a> {
    data: &'a [u8],
    base: usize,
    xref: HashMap<u32, Entry>,
    trailer: Dict,
    warnings: Vec<String>,
}

fn find(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if from >= hay.len() || needle.is_empty() {
        return None;
    }
    hay[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + from)
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

impl<'a> Loader<'a> {
    fn parse_xref_chain(&mut self, mut off: usize) -> bool {
        let mut seen = HashSet::new();
        let mut first = true;
        let mut ok = false;
        while seen.insert(off) {
            let pos = off + self.base;
            let t = match self.try_xref_at(pos) {
                Some(t) => t,
                None => {
                    // offsets are sometimes relative to file start despite a junk prefix
                    if self.base > 0 {
                        match self.try_xref_at(off) {
                            Some(t) => t,
                            None => break,
                        }
                    } else {
                        // look for a nearby "xref" keyword (off-by-some offsets)
                        let lo = pos.saturating_sub(64);
                        match find(self.data, b"xref", lo)
                            .filter(|&p| p < pos + 64)
                            .and_then(|p| self.try_xref_at(p))
                        {
                            Some(t) => t,
                            None => break,
                        }
                    }
                }
            };
            ok = true;
            if first {
                self.trailer = t.clone();
                first = false;
            } else {
                for (k, v) in t.iter() {
                    if !self.trailer.has(std::str::from_utf8(k).unwrap_or(""))
                        && k != b"Prev"
                        && k != b"XRefStm"
                    {
                        self.trailer.set_raw(k.clone(), v.clone());
                    }
                }
            }
            if let Some(xs) = t.get("XRefStm").and_then(|o| o.as_i64())
                && xs > 0
            {
                let _ = self.try_xref_at(xs as usize + self.base);
            }
            match t.get("Prev").and_then(|o| o.as_i64()) {
                Some(p) if p > 0 && (p as usize) < self.data.len() => off = p as usize,
                _ => break,
            }
        }
        ok
    }

    /// Parse an xref section (table or stream) at `pos`, merge entries that
    /// are not yet known, and return its trailer dictionary.
    fn try_xref_at(&mut self, pos: usize) -> Option<Dict> {
        if pos >= self.data.len() {
            return None;
        }
        let mut lex = Lexer::new(self.data, pos);
        lex.skip_ws();
        let start = lex.pos;
        if self.data[start..].starts_with(b"xref") {
            lex.pos = start + 4;
            let mut entries: Vec<(u32, Entry, bool)> = Vec::new();
            loop {
                let save = lex.pos;
                match lex.next() {
                    Some(Token::Int(first)) => {
                        let Some(Token::Int(count)) = lex.next() else {
                            return None;
                        };
                        if first < 0 || !(0..=10_000_000).contains(&count) {
                            return None;
                        }
                        let mut num = first as u32;
                        for _ in 0..count {
                            let o = lex.next();
                            let g = lex.next();
                            let k = lex.next();
                            let (Some(Token::Int(o)), Some(Token::Int(g)), Some(Token::Keyword(k))) =
                                (o, g, k)
                            else {
                                return None;
                            };
                            let used = k == b"n";
                            entries.push((
                                num,
                                Entry::Offset(o.max(0) as usize, g.clamp(0, 65535) as u16),
                                used,
                            ));
                            num += 1;
                        }
                    }
                    Some(Token::Keyword(k)) if k == b"trailer" => break,
                    _ => {
                        lex.pos = save;
                        // missing "trailer" keyword: look for it
                        let p = find(self.data, b"trailer", save)?;
                        lex.pos = p + 7;
                        break;
                    }
                }
            }
            let mut p = ObjParser::new(self.data, lex.pos);
            let trailer = match p.object() {
                Some(Object::Dict(d)) => d,
                _ => return None,
            };
            // Fix files whose first subsection starts at 1 instead of 0
            // (the classic off-by-one), detected when entry 0 is "in use".
            for (num, e, used) in entries {
                if used {
                    if let Entry::Offset(o, _) = e
                        && o == 0
                    {
                        continue;
                    }
                    self.xref.entry(num).or_insert(e);
                } else {
                    // free entries still shadow older sections
                    self.xref.entry(num).or_insert(Entry::Offset(0, 65535));
                }
            }
            return Some(trailer);
        }
        // xref stream
        let (_, _, obj, _) = self.parse_indirect_at(start)?;
        let Object::Stream(s) = obj else { return None };
        if !s.dict.is_type("XRef") {
            return None;
        }
        let data = filters::decode_full(&s)?;
        let w: Vec<usize> = s
            .dict
            .get("W")?
            .as_array()?
            .iter()
            .map(|o| o.as_i64().unwrap_or(0).clamp(0, 8) as usize)
            .collect();
        if w.len() < 3 {
            return None;
        }
        let size = s.dict.get("Size").and_then(|o| o.as_i64()).unwrap_or(0);
        let index: Vec<i64> = match s.dict.get("Index").and_then(|o| o.as_array()) {
            Some(a) => a.iter().filter_map(|o| o.as_i64()).collect(),
            None => vec![0, size],
        };
        let rec = w[0] + w[1] + w[2];
        if rec == 0 {
            return None;
        }
        let mut pos = 0;
        let read = |d: &[u8], p: usize, n: usize| -> u64 {
            let mut v = 0u64;
            for i in 0..n {
                v = (v << 8) | *d.get(p + i).unwrap_or(&0) as u64;
            }
            v
        };
        for pair in index.chunks(2) {
            if pair.len() < 2 {
                break;
            }
            let (first, count) = (pair[0].max(0) as u32, pair[1].clamp(0, 10_000_000) as u32);
            for i in 0..count {
                if pos + rec > data.len() {
                    break;
                }
                let t = if w[0] == 0 { 1 } else { read(&data, pos, w[0]) };
                let f2 = read(&data, pos + w[0], w[1]);
                let f3 = read(&data, pos + w[0] + w[1], w[2]);
                pos += rec;
                let num = first + i;
                match t {
                    0 => {
                        self.xref.entry(num).or_insert(Entry::Offset(0, 65535));
                    }
                    1 => {
                        if f2 > 0 {
                            self.xref
                                .entry(num)
                                .or_insert(Entry::Offset(f2 as usize, f3 as u16));
                        }
                    }
                    2 => {
                        self.xref
                            .entry(num)
                            .or_insert(Entry::Compressed(f2 as u32, f3 as u32));
                    }
                    _ => {}
                }
            }
        }
        Some(s.dict)
    }

    /// Parse "n g obj ... endobj" at `pos`.
    fn parse_indirect_at(&self, pos: usize) -> Option<(u32, u16, Object, usize)> {
        let mut p = ObjParser::new(self.data, pos);
        let Some(Token::Int(num)) = p.next_token() else {
            return None;
        };
        let Some(Token::Int(gn)) = p.next_token() else {
            return None;
        };
        match p.next_token() {
            Some(Token::Keyword(k)) if k == b"obj" => {}
            _ => return None,
        }
        if num < 0 || num > u32::MAX as i64 {
            return None;
        }
        let t = p.next_token();
        let obj = match t {
            Some(Token::Keyword(k)) if k == b"endobj" => Object::Null,
            Some(t) => p.object_from(t, 0),
            None => Object::Null,
        };
        // stream?
        let after = p.next_token();
        if let (Some(Token::Keyword(k)), Object::Dict(d)) = (&after, &obj)
            && k == b"stream"
            && p.clear_peek()
        {
            let mut sp = p.pos();
            // skip EOL after "stream"
            if self.data.get(sp) == Some(&b'\r') {
                sp += 1;
            }
            if self.data.get(sp) == Some(&b'\n') {
                sp += 1;
            }
            let len = self.stream_length(d);
            let data = self.stream_data(sp, len);
            let end = sp + data.len();
            return Some((
                num as u32,
                gn.clamp(0, 65535) as u16,
                Object::Stream(Stream {
                    dict: d.clone(),
                    data,
                }),
                end,
            ));
        }
        Some((num as u32, gn.clamp(0, 65535) as u16, obj, p.pos()))
    }

    fn stream_length(&self, d: &Dict) -> Option<usize> {
        match d.get("Length")? {
            Object::Int(i) if *i >= 0 => Some(*i as usize),
            Object::Ref(r) => {
                let e = self.xref.get(r)?;
                if let Entry::Offset(off, _) = e {
                    let mut p = ObjParser::new(self.data, off + self.base);
                    let _ = p.next_token();
                    let _ = p.next_token();
                    let _ = p.next_token();
                    if let Some(Token::Int(i)) = p.next_token()
                        && i >= 0
                    {
                        return Some(i as usize);
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn stream_data(&self, start: usize, len: Option<usize>) -> Vec<u8> {
        let d = self.data;
        if let Some(len) = len {
            let end = start.saturating_add(len);
            if end <= d.len() {
                let mut q = end;
                while q < d.len() && is_white(d[q]) {
                    q += 1;
                }
                if d[q..].starts_with(b"endstream") {
                    return d[start..end].to_vec();
                }
            }
        }
        // Length missing or wrong: search for endstream
        let end = find(d, b"endstream", start).unwrap_or(d.len());
        let mut e = end;
        if e > start && d[e - 1] == b'\n' {
            e -= 1;
        }
        if e > start && d[e - 1] == b'\r' {
            e -= 1;
        }
        // Some writers forget the EOL; also guard against "endobj" before endstream
        if let Some(eo) = find(&d[..end], b"endobj", start)
            && eo < e
        {
            e = eo;
        }
        d[start..e.max(start)].to_vec()
    }

    /// Scan the whole file for "n g obj" headers. Later definitions win.
    fn scan_objects(&self) -> BTreeMap<u32, usize> {
        let d = self.data;
        let mut map = BTreeMap::new();
        let mut i = 0;
        while let Some(p) = find(d, b"obj", i) {
            i = p + 3;
            // must be a keyword: followed by non-regular char
            if d.get(p + 3).is_some_and(|&b| crate::lexer::is_regular(b)) {
                continue;
            }
            if p > 0 && d[p - 1] == b'd' {
                continue; // endobj
            }
            // walk back: ws, digits (gn), ws, digits (num)
            let mut q = p;
            let mut ws = 0;
            while q > 0 && is_white(d[q - 1]) {
                q -= 1;
                ws += 1;
            }
            if ws == 0 {
                continue;
            }
            let ge = q;
            while q > 0 && d[q - 1].is_ascii_digit() {
                q -= 1;
            }
            if q == ge {
                continue;
            }
            let mut ws2 = 0;
            while q > 0 && is_white(d[q - 1]) {
                q -= 1;
                ws2 += 1;
            }
            if ws2 == 0 {
                continue;
            }
            let ne = q;
            while q > 0 && d[q - 1].is_ascii_digit() {
                q -= 1;
            }
            if q == ne || ne - q > 10 {
                continue;
            }
            if let Ok(n) = std::str::from_utf8(&d[q..ne]).unwrap_or("x").parse::<u32>() {
                map.insert(n, q);
            }
        }
        map
    }
}

impl Document {
    pub fn load(data: &[u8]) -> Result<Document, LoadError> {
        Self::load_with_password(data, "")
    }

    /// Load, decrypting with `password` (user or owner) when needed.
    pub fn load_with_password(data: &[u8], password: &str) -> Result<Document, LoadError> {
        let head = &data[..data.len().min(1024)];
        let base = find(head, b"%PDF-", 0).ok_or(LoadError::NotPdf)?;
        let version = {
            let v = &data[base + 5..(base + 8).min(data.len())];
            String::from_utf8_lossy(v).trim().to_string()
        };
        let mut ld = Loader {
            data,
            base,
            xref: HashMap::new(),
            trailer: Dict::new(),
            warnings: Vec::new(),
        };
        let mut repaired = false;
        let tail_from = data.len().saturating_sub(4096);
        let sx = rfind(&data[tail_from..], b"startxref").map(|p| p + tail_from);
        let mut xref_ok = false;
        if let Some(sx) = sx {
            let mut lex = Lexer::new(data, sx + 9);
            if let Some(Token::Int(off)) = lex.next()
                && off >= 0
            {
                xref_ok = ld.parse_xref_chain(off as usize);
            }
        }
        // Load objects
        let mut objects: BTreeMap<u32, (u16, Object)> = BTreeMap::new();
        let mut compressed: Vec<(u32, u32, u32)> = Vec::new();
        let mut bad = 0usize;
        let entries: Vec<(u32, Entry)> = ld.xref.iter().map(|(k, v)| (*k, *v)).collect();
        for (num, e) in &entries {
            match *e {
                Entry::Offset(0, _) => {}
                Entry::Offset(off, _) => match ld.parse_indirect_at(off + base) {
                    Some((n, g, o, _)) if n == *num => {
                        objects.insert(n, (g, o));
                    }
                    _ => bad += 1,
                },
                Entry::Compressed(stm, idx) => compressed.push((*num, stm, idx)),
            }
        }
        let need_scan = !xref_ok || bad > 0 || !ld.trailer.has("Root");
        if need_scan {
            repaired = true;
            ld.warnings.push(format!(
                "cross-reference damaged ({bad} bad entries); rebuilt by scanning"
            ));
            let scanned = ld.scan_objects();
            for (num, pos) in scanned {
                let known_good = objects.contains_key(&num) && xref_ok;
                if known_good {
                    continue;
                }
                if let Some((n, g, o, _)) = ld.parse_indirect_at(pos)
                    && n == num
                {
                    objects.insert(n, (g, o));
                }
            }
            if !ld.trailer.has("Root") {
                // find trailers in the file
                let mut i = 0;
                while let Some(p) = find(data, b"trailer", i) {
                    i = p + 7;
                    let mut op = ObjParser::new(data, p + 7);
                    if let Some(Object::Dict(d)) = op.object() {
                        for (k, v) in d.iter() {
                            ld.trailer.set_raw(k.clone(), v.clone());
                        }
                    }
                }
                // xref streams carry trailer keys
                for (_, o) in objects.values() {
                    if let Object::Stream(s) = o
                        && s.dict.is_type("XRef")
                    {
                        for k in ["Root", "Info", "ID", "Encrypt"] {
                            if !ld.trailer.has(k)
                                && let Some(v) = s.dict.get(k)
                            {
                                ld.trailer.set(k, v.clone());
                            }
                        }
                    }
                }
            }
            // Root still missing or pointing to a non-catalog? find a catalog
            let root_ok = ld
                .trailer
                .get("Root")
                .and_then(|o| o.as_ref())
                .and_then(|r| objects.get(&r))
                .is_some_and(|(_, o)| o.as_dict().is_some_and(|d| d.has("Pages")));
            if !root_ok
                && let Some((n, _)) = objects.iter().rev().find(|(_, (_, o))| {
                    o.as_dict()
                        .is_some_and(|d| d.is_type("Catalog") && d.has("Pages"))
                })
            {
                ld.trailer.set("Root", Object::Ref(*n));
            }
        }

        // Decryption setup
        let mut decryptor = None;
        let mut was_encrypted = false;
        let enc_ref = ld.trailer.get("Encrypt").and_then(|o| o.as_ref());
        if let Some(enc_obj) = ld.trailer.get("Encrypt").cloned() {
            let enc = match enc_obj {
                Object::Ref(r) => objects.get(&r).and_then(|(_, o)| o.as_dict()).cloned(),
                Object::Dict(d) => Some(d),
                _ => None,
            };
            if let Some(enc) = enc {
                let id0 = ld
                    .trailer
                    .get("ID")
                    .and_then(|o| o.as_array())
                    .and_then(|a| a.first())
                    .and_then(|o| o.as_string())
                    .unwrap_or(b"")
                    .to_vec();
                let r = enc.get("R").and_then(|o| o.as_i64()).unwrap_or(2);
                let pw: Vec<u8> = if r >= 5 {
                    // SASLprep, the common cases: drop soft hyphens
                    password
                        .chars()
                        .filter(|&c| c != '\u{ad}')
                        .map(|c| match c {
                            '\u{aa}' => 'a',
                            '\u{ba}' => 'o',
                            c => c,
                        })
                        .collect::<String>()
                        .into_bytes()
                } else {
                    password
                        .chars()
                        .map(|c| if (c as u32) < 256 { c as u8 } else { b'?' })
                        .collect()
                };
                match Decryptor::new(&enc, &id0, &pw) {
                    Some(d) => {
                        decryptor = Some(d);
                        was_encrypted = true;
                    }
                    None => {
                        return Err(LoadError::Encrypted(format!(
                            "{} V{} R{}",
                            enc.name("Filter")
                                .map(|n| String::from_utf8_lossy(n).into_owned())
                                .unwrap_or_default(),
                            enc.get("V").and_then(|o| o.as_i64()).unwrap_or(0),
                            r
                        )));
                    }
                }
            }
        }
        if let Some(dec) = &decryptor {
            for (num, (gn, obj)) in objects.iter_mut() {
                if Some(*num) == enc_ref {
                    continue;
                }
                if let Object::Stream(s) = obj {
                    if s.dict.is_type("XRef") {
                        continue;
                    }
                    let is_meta = s.dict.is_type("Metadata");
                    if !(is_meta && !dec.encrypt_metadata) {
                        // Crypt filter with Identity name means not encrypted
                        let identity = filters::filters(&s.dict)
                            .first()
                            .is_some_and(|f| f == b"Crypt");
                        if !identity {
                            s.data = dec.decrypt_stream(*num, *gn, &s.data);
                        }
                    }
                }
                dec.decrypt_strings(*num, *gn, obj);
            }
        }

        // Object streams
        let mut objstm_cache: HashMap<u32, Vec<(u32, Object)>> = HashMap::new();
        let mut stm_nums: Vec<u32> = compressed.iter().map(|c| c.1).collect();
        if need_scan {
            // also unpack every object stream we found by scanning
            for (n, (_, o)) in objects.iter() {
                if let Object::Stream(s) = o
                    && s.dict.is_type("ObjStm")
                {
                    stm_nums.push(*n);
                }
            }
        }
        stm_nums.sort_unstable();
        stm_nums.dedup();
        for stm in stm_nums {
            let Some((_, Object::Stream(s))) = objects.get(&stm) else {
                continue;
            };
            let Some(dec) = filters::decode_full(s) else {
                continue;
            };
            let n = s
                .dict
                .get("N")
                .and_then(|o| o.as_i64())
                .unwrap_or(0)
                .clamp(0, 1_000_000) as usize;
            let first = s
                .dict
                .get("First")
                .and_then(|o| o.as_i64())
                .unwrap_or(0)
                .max(0) as usize;
            let mut lex = Lexer::new(&dec, 0);
            let mut hdr = Vec::with_capacity(n);
            for _ in 0..n {
                match (lex.next(), lex.next()) {
                    (Some(Token::Int(num)), Some(Token::Int(off))) => {
                        hdr.push((num.max(0) as u32, off.max(0) as usize))
                    }
                    _ => break,
                }
            }
            let mut list = Vec::new();
            for (num, off) in hdr {
                let mut p = ObjParser::new(&dec, first + off);
                if let Some(o) = p.object() {
                    list.push((num, o));
                }
            }
            objstm_cache.insert(stm, list);
        }
        for (num, stm, idx) in &compressed {
            if objects.contains_key(num) && need_scan {
                continue;
            }
            if let Some(list) = objstm_cache.get(stm) {
                let found = list
                    .get(*idx as usize)
                    .filter(|(n, _)| n == num)
                    .or_else(|| list.iter().find(|(n, _)| n == num));
                if let Some((_, o)) = found {
                    objects.insert(*num, (0, o.clone()));
                }
            }
        }
        if need_scan {
            for list in objstm_cache.values() {
                for (n, o) in list {
                    objects.entry(*n).or_insert((0, o.clone()));
                }
            }
        }

        // objects the xref promised but that never loaded: scan for them
        let mut missing: Vec<u32> = entries
            .iter()
            .filter(|(n, e)| !matches!(e, Entry::Offset(0, _)) && !objects.contains_key(n))
            .map(|(n, _)| *n)
            .collect();
        // also anything referenced but absent (damaged or partial xref)
        {
            fn refs(o: &Object, out: &mut Vec<u32>) {
                match o {
                    Object::Ref(r) => out.push(*r),
                    Object::Array(a) => a.iter().for_each(|x| refs(x, out)),
                    Object::Dict(d) => d.0.iter().for_each(|(_, x)| refs(x, out)),
                    Object::Stream(s) => s.dict.0.iter().for_each(|(_, x)| refs(x, out)),
                    _ => {}
                }
            }
            let mut all = Vec::new();
            for (_, o) in objects.values() {
                refs(o, &mut all);
            }
            for (_, v) in ld.trailer.iter() {
                refs(v, &mut all);
            }
            all.sort_unstable();
            all.dedup();
            let dangling: Vec<u32> = all
                .into_iter()
                .filter(|r| !objects.contains_key(r) && Some(*r) != enc_ref)
                .collect();
            if !dangling.is_empty() && !need_scan {
                let scanned = ld.scan_objects();
                missing.extend(dangling.into_iter().filter(|r| scanned.contains_key(r)));
            }
        }
        if !missing.is_empty() {
            if !repaired {
                ld.warnings.push(format!(
                    "{} objects missing from the cross-reference; recovered by scanning",
                    missing.len()
                ));
            }
            repaired = true;
            let scanned = ld.scan_objects();
            for n in missing {
                if let Some(&pos) = scanned.get(&n)
                    && let Some((num, g, o, _)) = ld.parse_indirect_at(pos)
                    && num == n
                {
                    let mut o = o;
                    if let Some(dec) = &decryptor {
                        if let Object::Stream(s) = &mut o {
                            s.data = dec.decrypt_stream(num, g, &s.data);
                        }
                        dec.decrypt_strings(num, g, &mut o);
                    }
                    objects.insert(n, (g, o));
                }
            }
        }
        let mut doc = Document {
            objects: objects.into_iter().map(|(k, (_, o))| (k, o)).collect(),
            trailer: ld.trailer,
            version,
            warnings: ld.warnings,
            was_encrypted,
            repaired,
            next_num: 0,
        };
        fn max_ref(o: &Object, m: &mut ObjNum) {
            match o {
                Object::Ref(r) => *m = (*m).max(*r),
                Object::Array(a) => a.iter().for_each(|x| max_ref(x, m)),
                Object::Dict(d) => d.0.iter().for_each(|(_, x)| max_ref(x, m)),
                Object::Stream(s) => s.dict.0.iter().for_each(|(_, x)| max_ref(x, m)),
                _ => {}
            }
        }
        let mut m = doc.objects.keys().next_back().copied().unwrap_or(0);
        for o in doc.objects.values() {
            max_ref(o, &mut m);
        }
        for (_, v) in doc.trailer.iter() {
            max_ref(v, &mut m);
        }
        doc.next_num = m.saturating_add(1);
        doc.trailer.remove("Encrypt");
        if let Some(r) = enc_ref {
            doc.objects.remove(&r);
        }
        if doc.catalog_num().is_none() {
            return Err(LoadError::NoCatalog);
        }
        Ok(doc)
    }

    pub fn catalog_num(&self) -> Option<ObjNum> {
        let r = self.trailer.get("Root")?.as_ref()?;
        self.objects.get(&r)?.as_dict()?;
        Some(r)
    }

    pub fn get(&self, n: ObjNum) -> Option<&Object> {
        self.objects.get(&n)
    }

    pub fn get_mut(&mut self, n: ObjNum) -> Option<&mut Object> {
        self.objects.get_mut(&n)
    }

    /// Follow references.
    pub fn resolve<'b>(&'b self, o: &'b Object) -> &'b Object {
        let mut cur = o;
        for _ in 0..32 {
            match cur {
                Object::Ref(r) => match self.objects.get(r) {
                    Some(x) => cur = x,
                    None => return &Object::Null,
                },
                _ => return cur,
            }
        }
        &Object::Null
    }

    pub fn resolve_dict<'b>(&'b self, o: &'b Object) -> Option<&'b Dict> {
        self.resolve(o).as_dict()
    }

    /// Dict entry resolved through references.
    pub fn dget<'b>(&'b self, d: &'b Dict, key: &str) -> Option<&'b Object> {
        d.get(key).map(|o| self.resolve(o)).filter(|o| !o.is_null())
    }

    pub fn add(&mut self, o: impl Into<Object>) -> ObjNum {
        let n = self
            .next_num
            .max(self.objects.keys().next_back().copied().unwrap_or(0) + 1);
        self.next_num = n + 1;
        self.objects.insert(n, o.into());
        n
    }

    pub fn catalog(&self) -> &Dict {
        self.catalog_num()
            .and_then(|n| self.objects.get(&n))
            .and_then(|o| o.as_dict())
            .unwrap()
    }

    pub fn catalog_mut(&mut self) -> &mut Dict {
        let n = self.catalog_num().unwrap();
        self.objects.get_mut(&n).unwrap().as_dict_mut().unwrap()
    }

    /// Object numbers of all pages in order. Pages stored as direct dicts in
    /// Kids are moved into indirect objects first.
    pub fn pages(&self) -> Vec<ObjNum> {
        let mut out = Vec::new();
        let Some(root) = self.catalog().get("Pages").and_then(|o| o.as_ref()) else {
            return out;
        };
        let mut seen = HashSet::new();
        self.walk_pages(root, &mut out, &mut seen, 0);
        out
    }

    fn walk_pages(
        &self,
        n: ObjNum,
        out: &mut Vec<ObjNum>,
        seen: &mut HashSet<ObjNum>,
        depth: usize,
    ) {
        if depth > 64 || !seen.insert(n) {
            return;
        }
        let Some(d) = self.get(n).and_then(|o| o.as_dict()) else {
            return;
        };
        let kids = d.get("Kids").map(|k| self.resolve(k));
        let is_pages = d.is_type("Pages")
            || (!d.is_type("Page") && kids.is_some_and(|k| k.as_array().is_some()));
        if is_pages {
            if let Some(Object::Array(kids)) = kids {
                for k in kids {
                    if let Object::Ref(r) = k {
                        self.walk_pages(*r, out, seen, depth + 1);
                    }
                }
            }
        } else {
            out.push(n);
        }
    }

    /// Make the page tree flat-safe: move direct page dicts into indirect
    /// objects and push inherited attributes down to every page.
    pub fn normalize_page_tree(&mut self) {
        let Some(root) = self.catalog().get("Pages").cloned() else {
            return;
        };
        let root = match root {
            Object::Ref(r) => r,
            Object::Dict(d) => {
                let r = self.add(Object::Dict(d));
                self.catalog_mut().set("Pages", Object::Ref(r));
                r
            }
            _ => return,
        };
        let mut seen = HashSet::new();
        let mut pages: Vec<(ObjNum, Dict)> = Vec::new();
        self.collect_pages(root, Dict::new(), &mut pages, &mut seen, 0);
        if pages.is_empty() {
            // no page found through the tree: look for page objects directly
            let cands: Vec<ObjNum> = self
                .objects
                .iter()
                .filter(|(_, o)| o.as_dict().is_some_and(|d| d.is_type("Page")))
                .map(|(k, _)| *k)
                .collect();
            for c in cands {
                pages.push((c, Dict::new()));
            }
            if pages.is_empty() {
                // nothing usable: keep the file valid with one blank page
                let p = self.add(Object::Dict(Dict::new()));
                pages.push((p, Dict::new()));
                self.warnings
                    .push("no readable pages; wrote a blank page".into());
            }
        }
        // the root itself may be a page (catalog pointing straight at it)
        let root = if pages.iter().any(|(n, _)| *n == root) {
            let r = self.add(Object::Dict(Dict::new()));
            self.catalog_mut().set("Pages", Object::Ref(r));
            r
        } else {
            root
        };
        // Rebuild a flat page tree under the root
        let mut kids = Vec::new();
        for (n, inherited) in &pages {
            let Some(Object::Dict(pd)) = self.objects.get(n).cloned() else {
                continue;
            };
            let mut pd = pd;
            for key in ["Resources", "MediaBox", "CropBox", "Rotate"] {
                if !pd.has(key)
                    && let Some(v) = inherited.get(key)
                {
                    pd.set(key, v.clone());
                }
            }
            if !pd.has("MediaBox") {
                pd.set(
                    "MediaBox",
                    vec![
                        Object::Int(0),
                        Object::Int(0),
                        Object::Int(612),
                        Object::Int(792),
                    ],
                );
            }
            if !pd.has("Resources") {
                pd.set("Resources", Dict::new());
            }
            pd.set("Type", Object::name("Page"));
            pd.set("Parent", Object::Ref(root));
            self.objects.insert(*n, Object::Dict(pd));
            kids.push(Object::Ref(*n));
        }
        let mut rd = Dict::new();
        rd.set("Type", Object::name("Pages"));
        rd.set("Count", kids.len() as i64);
        rd.set("Kids", Object::Array(kids));
        self.objects.insert(root, Object::Dict(rd));
    }

    fn collect_pages(
        &mut self,
        n: ObjNum,
        inherited: Dict,
        out: &mut Vec<(ObjNum, Dict)>,
        seen: &mut HashSet<ObjNum>,
        depth: usize,
    ) {
        if depth > 64 || !seen.insert(n) {
            return;
        }
        let Some(d) = self.get(n).and_then(|o| o.as_dict()).cloned() else {
            return;
        };
        let kids = d.get("Kids").map(|k| self.resolve(k).clone());
        let is_pages = d.is_type("Pages")
            || (!d.is_type("Page") && kids.as_ref().is_some_and(|k| k.as_array().is_some()));
        if is_pages {
            let mut inh = inherited;
            for key in ["Resources", "MediaBox", "CropBox", "Rotate"] {
                if let Some(v) = d.get(key) {
                    inh.set(key, v.clone());
                }
            }
            if let Some(Object::Array(kids)) = kids {
                for k in kids {
                    match k {
                        Object::Ref(r) => self.collect_pages(r, inh.clone(), out, seen, depth + 1),
                        Object::Dict(kd) => {
                            let r = self.add(Object::Dict(kd));
                            self.collect_pages(r, inh.clone(), out, seen, depth + 1);
                        }
                        _ => {}
                    }
                }
            }
        } else if d.has("Contents") || d.is_type("Page") || d.has("MediaBox") || d.has("Resources")
        {
            out.push((n, inherited));
        }
    }
}
