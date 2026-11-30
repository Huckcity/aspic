//! Tokeniser shared by the file parser and the content-stream parser.

use crate::object::{Dict, Object};

pub fn is_white(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'\x0c' | b'\0')
}
pub fn is_delim(b: u8) -> bool {
    matches!(
        b,
        b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%'
    )
}
pub fn is_regular(b: u8) -> bool {
    !is_white(b) && !is_delim(b)
}

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Int(i64),
    Real(f64),
    String(Vec<u8>),
    Name(Vec<u8>),
    ArrayStart,
    ArrayEnd,
    DictStart,
    DictEnd,
    BraceStart,
    BraceEnd,
    /// Bare keyword: true/false/null/obj/R/stream/operators...
    Keyword(Vec<u8>),
}

pub struct Lexer<'a> {
    pub data: &'a [u8],
    pub pos: usize,
}

impl<'a> Lexer<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Self {
        Lexer { data, pos }
    }

    pub fn eof(&self) -> bool {
        self.pos >= self.data.len()
    }

    pub fn skip_ws(&mut self) {
        while self.pos < self.data.len() {
            let b = self.data[self.pos];
            if is_white(b) {
                self.pos += 1;
            } else if b == b'%' {
                while self.pos < self.data.len() && !matches!(self.data[self.pos], b'\r' | b'\n') {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    pub fn peek_byte(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    /// Next token, or None at end of input.
    pub fn next(&mut self) -> Option<Token> {
        self.skip_ws();
        let b = *self.data.get(self.pos)?;
        match b {
            b'[' => {
                self.pos += 1;
                Some(Token::ArrayStart)
            }
            b']' => {
                self.pos += 1;
                Some(Token::ArrayEnd)
            }
            b'{' => {
                self.pos += 1;
                Some(Token::BraceStart)
            }
            b'}' => {
                self.pos += 1;
                Some(Token::BraceEnd)
            }
            b'<' => {
                if self.data.get(self.pos + 1) == Some(&b'<') {
                    self.pos += 2;
                    Some(Token::DictStart)
                } else {
                    self.pos += 1;
                    Some(Token::String(self.hex_string()))
                }
            }
            b'>' => {
                if self.data.get(self.pos + 1) == Some(&b'>') {
                    self.pos += 2;
                    Some(Token::DictEnd)
                } else {
                    // stray '>'; treat as keyword so callers can skip it
                    self.pos += 1;
                    Some(Token::Keyword(b">".to_vec()))
                }
            }
            b'(' => {
                self.pos += 1;
                Some(Token::String(self.literal_string()))
            }
            b'/' => {
                self.pos += 1;
                Some(Token::Name(self.name()))
            }
            b')' => {
                self.pos += 1;
                Some(Token::Keyword(b")".to_vec()))
            }
            _ => {
                let start = self.pos;
                while self.pos < self.data.len() && is_regular(self.data[self.pos]) {
                    self.pos += 1;
                }
                let word = &self.data[start..self.pos];
                if let Some(t) = parse_number(word) {
                    return Some(t);
                }
                Some(Token::Keyword(word.to_vec()))
            }
        }
    }

    fn hex_string(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut hi: Option<u8> = None;
        while self.pos < self.data.len() {
            let b = self.data[self.pos];
            self.pos += 1;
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

    fn literal_string(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut depth = 1;
        let d = self.data;
        while self.pos < d.len() {
            let b = d[self.pos];
            self.pos += 1;
            match b {
                b'(' => {
                    depth += 1;
                    out.push(b);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    out.push(b);
                }
                b'\\' => {
                    let Some(&e) = d.get(self.pos) else { break };
                    self.pos += 1;
                    match e {
                        b'n' => out.push(b'\n'),
                        b'r' => out.push(b'\r'),
                        b't' => out.push(b'\t'),
                        b'b' => out.push(8),
                        b'f' => out.push(12),
                        b'(' | b')' | b'\\' => out.push(e),
                        b'\r' => {
                            if d.get(self.pos) == Some(&b'\n') {
                                self.pos += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut v: u32 = (e - b'0') as u32;
                            for _ in 0..2 {
                                match d.get(self.pos) {
                                    Some(&c @ b'0'..=b'7') => {
                                        v = v * 8 + (c - b'0') as u32;
                                        self.pos += 1;
                                    }
                                    _ => break,
                                }
                            }
                            out.push((v & 0xff) as u8);
                        }
                        _ => out.push(e),
                    }
                }
                b'\r' => {
                    // EOL in a literal string is read as \n
                    if d.get(self.pos) == Some(&b'\n') {
                        self.pos += 1;
                    }
                    out.push(b'\n');
                }
                _ => out.push(b),
            }
        }
        out
    }

    fn name(&mut self) -> Vec<u8> {
        let mut out = Vec::new();
        let d = self.data;
        while self.pos < d.len() && is_regular(d[self.pos]) {
            let b = d[self.pos];
            if b == b'#' && self.pos + 2 < d.len() {
                let h = hexval(d[self.pos + 1]);
                let l = hexval(d[self.pos + 2]);
                if let (Some(h), Some(l)) = (h, l) {
                    out.push(h << 4 | l);
                    self.pos += 3;
                    continue;
                }
            }
            out.push(b);
            self.pos += 1;
        }
        out
    }
}

fn hexval(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn parse_number(w: &[u8]) -> Option<Token> {
    if w.is_empty() {
        return None;
    }
    let mut i = 0;
    let mut neg = false;
    // tolerate multiple signs like "--5" seen in broken files
    while i < w.len() && (w[i] == b'+' || w[i] == b'-') {
        if w[i] == b'-' {
            neg = !neg;
        }
        i += 1;
    }
    if i == w.len() {
        return None;
    }
    let rest = &w[i..];
    let mut dot = false;
    let mut digits = 0;
    for &c in rest {
        match c {
            b'0'..=b'9' => digits += 1,
            b'.' if !dot => dot = true,
            // a '-' inside a number (e.g. "0.00-1") ends it; treat as junk-tolerant
            _ => return None,
        }
    }
    if digits == 0 {
        return None;
    }
    if !dot {
        let mut v: i64 = 0;
        for &c in rest {
            v = v.saturating_mul(10).saturating_add((c - b'0') as i64);
        }
        Some(Token::Int(if neg { -v } else { v }))
    } else {
        let s = std::str::from_utf8(rest).ok()?;
        let s = if s.starts_with('.') {
            format!("0{s}")
        } else {
            s.to_string()
        };
        let s = if s.ends_with('.') { format!("{s}0") } else { s };
        let v: f64 = s.parse().ok()?;
        Some(Token::Real(if neg { -v } else { v }))
    }
}

/// Parse a direct object from a token stream (no indirect refs resolution;
/// `n g R` is recognised). Used by content streams and object streams.
pub struct ObjParser<'a> {
    pub lex: Lexer<'a>,
    peeked: Vec<Token>,
}

impl<'a> ObjParser<'a> {
    pub fn new(data: &'a [u8], pos: usize) -> Self {
        ObjParser {
            lex: Lexer::new(data, pos),
            peeked: Vec::new(),
        }
    }

    pub fn next_token(&mut self) -> Option<Token> {
        if let Some(t) = self.peeked.pop() {
            return Some(t);
        }
        self.lex.next()
    }

    pub fn push_back(&mut self, t: Token) {
        self.peeked.push(t);
    }

    /// Position of the lexer, only meaningful when nothing is peeked.
    pub fn pos(&self) -> usize {
        self.lex.pos
    }

    pub fn clear_peek(&mut self) -> bool {
        self.peeked.is_empty()
    }

    /// Parse one object starting with token `t`.
    pub fn object_from(&mut self, t: Token, depth: usize) -> Object {
        if depth > 200 {
            return Object::Null;
        }
        match t {
            Token::Int(i) => {
                // possible "n g R"
                let t2 = self.next_token();
                if let Some(Token::Int(g)) = t2 {
                    let t3 = self.next_token();
                    if let Some(Token::Keyword(ref k)) = t3
                        && k == b"R"
                        && i >= 0
                        && g >= 0
                    {
                        return Object::Ref(i.clamp(0, u32::MAX as i64) as u32);
                    }
                    if let Some(t3) = t3 {
                        self.push_back(t3);
                    }
                    self.push_back(Token::Int(g));
                } else if let Some(t2) = t2 {
                    self.push_back(t2);
                }
                Object::Int(i)
            }
            Token::Real(r) => Object::Real(r),
            Token::String(s) => Object::String(s),
            Token::Name(n) => Object::Name(n),
            Token::ArrayStart => {
                let mut arr = Vec::new();
                loop {
                    match self.next_token() {
                        None => break,
                        Some(Token::ArrayEnd) => break,
                        Some(Token::DictEnd) => break,
                        Some(Token::Keyword(k)) if is_terminal_kw(&k) => {
                            self.push_back(Token::Keyword(k));
                            break;
                        }
                        Some(t) => arr.push(self.object_from(t, depth + 1)),
                    }
                }
                Object::Array(arr)
            }
            Token::DictStart => {
                let mut d = Dict::new();
                loop {
                    match self.next_token() {
                        None => break,
                        Some(Token::DictEnd) => break,
                        Some(Token::Name(k)) => match self.next_token() {
                            None => break,
                            Some(Token::DictEnd) => {
                                d.set_raw(k, Object::Null);
                                break;
                            }
                            Some(Token::Keyword(kw)) if is_terminal_kw(&kw) => {
                                self.push_back(Token::Keyword(kw));
                                break;
                            }
                            Some(t) => {
                                let v = self.object_from(t, depth + 1);
                                if !v.is_null() {
                                    d.set_raw(k, v);
                                }
                            }
                        },
                        Some(Token::Keyword(kw)) if is_terminal_kw(&kw) => {
                            self.push_back(Token::Keyword(kw));
                            break;
                        }
                        Some(_) => {} // junk key; skip
                    }
                }
                Object::Dict(d)
            }
            Token::Keyword(k) => match k.as_slice() {
                b"true" => Object::Bool(true),
                b"false" => Object::Bool(false),
                _ => Object::Null,
            },
            _ => Object::Null,
        }
    }

    pub fn object(&mut self) -> Option<Object> {
        let t = self.next_token()?;
        Some(self.object_from(t, 0))
    }
}

fn is_terminal_kw(k: &[u8]) -> bool {
    matches!(
        k,
        b"endobj" | b"stream" | b"endstream" | b"obj" | b"xref" | b"trailer" | b"startxref"
    )
}
