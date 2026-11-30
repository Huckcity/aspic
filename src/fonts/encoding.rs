//! Simple-font encodings and glyph names.

use super::data;
use crate::document::Document;
use crate::object::{Dict, Object};

pub fn base_encoding(name: &[u8]) -> Option<&'static [&'static str; 256]> {
    match name {
        b"StandardEncoding" => Some(&data::STANDARD_ENCODING),
        b"WinAnsiEncoding" => Some(&data::WIN_ANSI_ENCODING),
        b"MacRomanEncoding" => Some(&data::MAC_ROMAN_ENCODING),
        b"MacExpertEncoding" => Some(&data::MAC_EXPERT_ENCODING),
        b"SymbolSetEncoding" => Some(&data::SYMBOL_SET_ENCODING),
        b"ZapfDingbatsEncoding" => Some(&data::ZAPF_DINGBATS_ENCODING),
        _ => None,
    }
}

/// Unicode for a glyph name (AGL, uniXXXX, uXXXX[XX], with suffixes).
pub fn glyph_unicode(name: &str) -> Option<u32> {
    let base = name.split('.').next().unwrap_or(name);
    let base = base.split('_').next().unwrap_or(base);
    if let Ok(i) = data::AGL.binary_search_by(|(k, _)| k.cmp(&base)) {
        return Some(data::AGL[i].1);
    }
    if let Some(h) = base.strip_prefix("uni")
        && h.len() >= 4
        && let Ok(v) = u32::from_str_radix(&h[..4], 16)
    {
        return Some(v);
    }
    if let Some(h) = base.strip_prefix('u')
        && (4..=6).contains(&h.len())
        && let Ok(v) = u32::from_str_radix(h, 16)
    {
        return Some(v);
    }
    // gXX / cidXX / aXX style names carry no meaning
    None
}

pub fn is_agl_name(name: &str) -> bool {
    data::AGL.binary_search_by(|(k, _)| k.cmp(&name)).is_ok()
}

/// Name for the code in a simple font's encoding, following the PDF rules
/// (Differences over BaseEncoding over the font's built-in encoding).
pub struct SimpleEncoding {
    pub names: [Option<String>; 256],
    /// Codes that came from Differences.
    pub has_differences: bool,
    pub base: Option<Vec<u8>>,
}

impl SimpleEncoding {
    pub fn get(&self, code: u8) -> Option<&str> {
        self.names[code as usize].as_deref()
    }
}

/// Build the effective encoding. `builtin` is the font program's own
/// encoding (Type 1 / CFF), used when there is no base encoding.
pub fn simple_encoding(
    doc: &Document,
    font: &Dict,
    builtin: Option<&[Option<String>; 256]>,
    symbolic: bool,
    std_name: Option<&str>,
) -> SimpleEncoding {
    let mut names: [Option<String>; 256] = std::array::from_fn(|_| None);
    let enc = font.get("Encoding").map(|o| doc.resolve(o).clone());
    let mut base_name: Option<Vec<u8>> = None;
    let mut diffs: Option<Vec<Object>> = None;
    match &enc {
        Some(Object::Name(n)) => base_name = Some(n.clone()),
        Some(Object::Dict(d)) => {
            base_name = d.name("BaseEncoding").map(|n| n.to_vec());
            diffs = d
                .get("Differences")
                .map(|o| doc.resolve(o))
                .and_then(|o| o.as_array())
                .cloned();
        }
        _ => {}
    }
    let base_table = base_name.as_deref().and_then(base_encoding);
    if let Some(t) = base_table {
        for i in 0..256 {
            if !t[i].is_empty() {
                names[i] = Some(t[i].to_string());
            }
        }
    } else if let Some(b) = builtin {
        names = b.clone();
    } else {
        let t = match std_name {
            Some("Symbol") => &data::SYMBOL_SET_ENCODING,
            Some("ZapfDingbats") => &data::ZAPF_DINGBATS_ENCODING,
            _ if symbolic => &data::STANDARD_ENCODING,
            _ => &data::STANDARD_ENCODING,
        };
        for i in 0..256 {
            if !t[i].is_empty() {
                names[i] = Some(t[i].to_string());
            }
        }
    }
    let mut has_differences = false;
    if let Some(d) = diffs {
        let mut code: i64 = 0;
        for o in d {
            match doc.resolve(&o) {
                Object::Int(i) => code = *i,
                Object::Real(r) => code = *r as i64,
                Object::Name(n) => {
                    if (0..256).contains(&code) {
                        names[code as usize] = Some(String::from_utf8_lossy(n).into_owned());
                        has_differences = true;
                    }
                    code += 1;
                }
                _ => {}
            }
        }
    }
    SimpleEncoding {
        names,
        has_differences,
        base: base_name,
    }
}

/// Standard-14 base name for a font name, if it is one (or an alias).
pub fn std14_name(base: &str) -> Option<&'static str> {
    let b = strip_subset(base);
    let n: String = b.chars().filter(|c| !c.is_whitespace()).collect();
    Some(match n.as_str() {
        "Courier" | "CourierNew" | "CourierNewPSMT" => "Courier",
        "Courier-Bold" | "CourierNew,Bold" | "CourierNew-Bold" | "CourierNewPS-BoldMT" => {
            "Courier-Bold"
        }
        "Courier-Oblique" | "CourierNew,Italic" | "CourierNew-Italic" | "CourierNewPS-ItalicMT" => {
            "Courier-Oblique"
        }
        "Courier-BoldOblique"
        | "CourierNew,BoldItalic"
        | "CourierNew-BoldItalic"
        | "CourierNewPS-BoldItalicMT" => "Courier-BoldOblique",
        "Helvetica" | "Arial" | "ArialMT" => "Helvetica",
        "Helvetica-Bold" | "Arial,Bold" | "Arial-Bold" | "Arial-BoldMT" => "Helvetica-Bold",
        "Helvetica-Oblique" | "Arial,Italic" | "Arial-Italic" | "Arial-ItalicMT" => {
            "Helvetica-Oblique"
        }
        "Helvetica-BoldOblique"
        | "Arial,BoldItalic"
        | "Arial-BoldItalic"
        | "Arial-BoldItalicMT" => "Helvetica-BoldOblique",
        "Times-Roman" | "TimesNewRoman" | "TimesNewRomanPSMT" | "Times" => "Times-Roman",
        "Times-Bold" | "TimesNewRoman,Bold" | "TimesNewRoman-Bold" | "TimesNewRomanPS-BoldMT" => {
            "Times-Bold"
        }
        "Times-Italic"
        | "TimesNewRoman,Italic"
        | "TimesNewRoman-Italic"
        | "TimesNewRomanPS-ItalicMT" => "Times-Italic",
        "Times-BoldItalic"
        | "TimesNewRoman,BoldItalic"
        | "TimesNewRoman-BoldItalic"
        | "TimesNewRomanPS-BoldItalicMT" => "Times-BoldItalic",
        "Symbol" | "Symbol,Bold" | "Symbol,Italic" | "SymbolMT" => "Symbol",
        "ZapfDingbats" | "Dingbats" => "ZapfDingbats",
        _ => return None,
    })
}

pub fn strip_subset(name: &str) -> &str {
    let b = name.as_bytes();
    if b.len() > 7 && b[6] == b'+' && b[..6].iter().all(|c| c.is_ascii_uppercase()) {
        &name[7..]
    } else {
        name
    }
}

pub fn std14(name: &str) -> Option<&'static data::Std14> {
    data::STD14.iter().find(|s| s.name == name)
}

pub fn std14_width(m: &data::Std14, glyph: &str) -> Option<u16> {
    m.widths
        .binary_search_by(|(k, _)| k.cmp(&glyph))
        .ok()
        .map(|i| m.widths[i].1)
}

/// Mac OS Roman code for a glyph name (for (1,0) cmap lookups).
pub fn mac_roman_code(name: &str) -> Option<u8> {
    data::MAC_ROMAN_ENCODING
        .iter()
        .position(|&n| n == name)
        .map(|i| i as u8)
}
