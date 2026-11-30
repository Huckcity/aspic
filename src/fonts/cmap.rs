//! CMaps: reading embedded CMaps and ToUnicode maps, writing ToUnicode.

use crate::lexer::{Lexer, Token};
use std::collections::HashMap;

#[derive(Default, Clone, Debug)]
pub struct CMap {
    /// codespace ranges: (bytes, low, high)
    pub codespace: Vec<(usize, u32, u32)>,
    /// code -> CID ranges: (bytes, low, high, first cid)
    pub cid_ranges: Vec<(usize, u32, u32, u32)>,
    /// code -> unicode text
    pub bf: HashMap<u32, String>,
    pub wmode: i64,
    pub identity: bool,
}

fn be(b: &[u8]) -> u32 {
    b.iter().take(4).fold(0u32, |a, &x| (a << 8) | x as u32)
}

fn utf16be(b: &[u8]) -> String {
    let u: Vec<u16> = b
        .chunks(2)
        .map(|c| {
            if c.len() == 2 {
                u16::from_be_bytes([c[0], c[1]])
            } else {
                c[0] as u16
            }
        })
        .collect();
    String::from_utf16_lossy(&u)
}

impl CMap {
    pub fn identity() -> CMap {
        CMap {
            codespace: vec![(2, 0, 0xFFFF)],
            cid_ranges: vec![(2, 0, 0xFFFF, 0)],
            identity: true,
            ..Default::default()
        }
    }

    pub fn parse(data: &[u8]) -> CMap {
        let mut c = CMap::default();
        let mut lex = Lexer::new(data, 0);
        let mut stack: Vec<Token> = Vec::new();
        while let Some(t) = lex.next() {
            match &t {
                Token::Keyword(k) => {
                    match k.as_slice() {
                        b"begincodespacerange"
                        | b"begincidrange"
                        | b"begincidchar"
                        | b"beginbfchar"
                        | b"beginbfrange" => {
                            let kind = k.clone();
                            let mut items: Vec<Token> = Vec::new();
                            let mut depth = 0;
                            loop {
                                let Some(x) = lex.next() else { break };
                                match &x {
                                    Token::Keyword(e) if e.starts_with(b"end") && depth == 0 => {
                                        break;
                                    }
                                    Token::ArrayStart => {
                                        depth += 1;
                                        items.push(x);
                                    }
                                    Token::ArrayEnd => {
                                        depth -= 1;
                                        items.push(x);
                                    }
                                    _ => items.push(x),
                                }
                            }
                            c.apply(&kind, &items);
                        }
                        b"def" => {
                            if stack.len() >= 2
                                && let (Token::Name(n), Token::Int(v)) =
                                    (&stack[stack.len() - 2], &stack[stack.len() - 1])
                                && n == b"WMode"
                            {
                                c.wmode = *v;
                            }
                        }
                        b"usecmap" => {
                            if let Some(Token::Name(n)) = stack.last()
                                && n.starts_with(b"Identity")
                            {
                                let id = CMap::identity();
                                c.codespace.extend(id.codespace);
                                c.cid_ranges.extend(id.cid_ranges);
                            }
                        }
                        _ => {}
                    }
                    stack.clear();
                }
                _ => {
                    stack.push(t);
                    if stack.len() > 8 {
                        stack.remove(0);
                    }
                }
            }
        }
        c
    }

    fn apply(&mut self, kind: &[u8], items: &[Token]) {
        let s = |t: &Token| -> Option<Vec<u8>> {
            match t {
                Token::String(s) => Some(s.clone()),
                _ => None,
            }
        };
        match kind {
            b"begincodespacerange" => {
                for p in items.chunks(2) {
                    if let (Some(lo), Some(hi)) = (p.first().and_then(s), p.get(1).and_then(s))
                        && !lo.is_empty()
                        && lo.len() <= 4
                    {
                        self.codespace.push((lo.len(), be(&lo), be(&hi)));
                    }
                }
            }
            b"begincidrange" => {
                for p in items.chunks(3) {
                    if let (Some(lo), Some(hi), Some(Token::Int(cid))) =
                        (p.first().and_then(s), p.get(1).and_then(s), p.get(2))
                        && !lo.is_empty()
                        && lo.len() <= 4
                    {
                        self.cid_ranges
                            .push((lo.len(), be(&lo), be(&hi), (*cid).max(0) as u32));
                    }
                }
            }
            b"begincidchar" => {
                for p in items.chunks(2) {
                    if let (Some(lo), Some(Token::Int(cid))) = (p.first().and_then(s), p.get(1))
                        && !lo.is_empty()
                        && lo.len() <= 4
                    {
                        self.cid_ranges
                            .push((lo.len(), be(&lo), be(&lo), (*cid).max(0) as u32));
                    }
                }
            }
            b"beginbfchar" => {
                for p in items.chunks(2) {
                    if let (Some(lo), Some(dst)) = (p.first().and_then(s), p.get(1)) {
                        let txt = match dst {
                            Token::String(d) => utf16be(d),
                            Token::Name(n) => {
                                super::encoding::glyph_unicode(&String::from_utf8_lossy(n))
                                    .and_then(char::from_u32)
                                    .map(|c| c.to_string())
                                    .unwrap_or_default()
                            }
                            _ => continue,
                        };
                        self.bf.insert(be(&lo), txt);
                    }
                }
            }
            b"beginbfrange" => {
                let mut i = 0;
                while i + 2 < items.len() {
                    let (Some(lo), Some(hi)) = (s(&items[i]), s(&items[i + 1])) else {
                        i += 1;
                        continue;
                    };
                    let (lo, hi) = (be(&lo), be(&hi));
                    match &items[i + 2] {
                        Token::String(d) => {
                            if hi >= lo && hi - lo < 65536 {
                                let mut base: Vec<u16> = d
                                    .chunks(2)
                                    .map(|c| {
                                        if c.len() == 2 {
                                            u16::from_be_bytes([c[0], c[1]])
                                        } else {
                                            c[0] as u16
                                        }
                                    })
                                    .collect();
                                for code in lo..=hi {
                                    self.bf.insert(code, String::from_utf16_lossy(&base));
                                    if let Some(l) = base.last_mut() {
                                        *l = l.wrapping_add(1);
                                    }
                                }
                            }
                            i += 3;
                        }
                        Token::ArrayStart => {
                            let mut j = i + 3;
                            let mut code = lo;
                            while j < items.len() && items[j] != Token::ArrayEnd {
                                if let Token::String(d) = &items[j] {
                                    self.bf.insert(code, utf16be(d));
                                }
                                code += 1;
                                j += 1;
                            }
                            i = j + 1;
                        }
                        _ => i += 3,
                    }
                }
            }
            _ => {}
        }
    }

    /// Split a string into (code, nbytes) using the codespace ranges.
    pub fn codes(&self, s: &[u8]) -> Vec<(u32, usize)> {
        let mut out = Vec::new();
        let mut i = 0;
        let cs: &[(usize, u32, u32)] = if self.codespace.is_empty() {
            &[(2, 0, 0xFFFF)]
        } else {
            &self.codespace
        };
        while i < s.len() {
            let mut matched = None;
            for n in 1..=4usize {
                if i + n > s.len() {
                    break;
                }
                let v = be(&s[i..i + n]);
                if cs.iter().any(|&(b, lo, hi)| b == n && v >= lo && v <= hi) {
                    matched = Some((v, n));
                    break;
                }
            }
            let (v, n) = matched.unwrap_or_else(|| {
                let n = cs.iter().map(|c| c.0).min().unwrap_or(1).min(s.len() - i);
                (be(&s[i..i + n]), n)
            });
            out.push((v, n));
            i += n;
        }
        out
    }

    pub fn cid(&self, code: u32, n: usize) -> Option<u32> {
        if self.identity {
            return Some(code);
        }
        for &(b, lo, hi, cid) in self.cid_ranges.iter().rev() {
            if b == n && code >= lo && code <= hi {
                return Some(cid + (code - lo));
            }
        }
        None
    }
}

/// Write a ToUnicode CMap.
pub fn write_tounicode(entries: &[(u32, usize, String)]) -> Vec<u8> {
    let nbytes = entries.iter().map(|e| e.1).max().unwrap_or(1).max(1);
    let mut s = String::new();
    s.push_str("/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n");
    s.push_str("/CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n");
    s.push_str("/CMapName /Adobe-Identity-UCS def\n/CMapType 2 def\n");
    let mut lens: Vec<usize> = entries.iter().map(|e| e.1.max(1)).collect();
    lens.sort_unstable();
    lens.dedup();
    if lens.is_empty() {
        lens.push(nbytes);
    }
    s.push_str(&format!("{} begincodespacerange\n", lens.len()));
    for l in &lens {
        s.push_str(&format!("<{}> <{}>\n", "00".repeat(*l), "FF".repeat(*l)));
    }
    s.push_str("endcodespacerange\n");
    let list: Vec<&(u32, usize, String)> = entries.iter().filter(|e| !e.2.is_empty()).collect();
    for chunk in list.chunks(100) {
        s.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (code, nb, txt) in chunk {
            let hex: String = txt.encode_utf16().map(|u| format!("{u:04X}")).collect();
            s.push_str(&format!("<{:0w$X}> <{hex}>\n", code, w = nb.max(&1) * 2));
        }
        s.push_str("endbfchar\n");
    }
    s.push_str("endcmap\nCMapName currentdict /CMap defineresource pop\nend\nend\n");
    s.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tounicode_roundtrip() {
        let w = write_tounicode(&[(0x41, 1, "A".into()), (0x42, 1, "\u{e9}".into())]);
        let c = CMap::parse(&w);
        assert_eq!(c.bf[&0x41], "A");
        assert_eq!(c.bf[&0x42], "\u{e9}");
    }
    #[test]
    fn ranges() {
        let src = b"1 begincodespacerange <00> <FF> endcodespacerange 1 beginbfrange <20> <22> <0041> endbfrange";
        let c = CMap::parse(src);
        assert_eq!(c.bf[&0x22], "C");
        assert_eq!(c.codes(b"ab"), vec![(0x61, 1), (0x62, 1)]);
    }
}
