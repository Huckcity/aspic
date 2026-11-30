//! Text strings, dates and the XMP metadata packet.

const PDFDOC_HIGH: [u32; 32] = [
    0x2022, 0x2020, 0x2021, 0x2026, 0x2014, 0x2013, 0x0192, 0x2044, 0x2039, 0x203A, 0x2212, 0x2030,
    0x201E, 0x201C, 0x201D, 0x2018, 0x2019, 0x201A, 0x2122, 0xFB01, 0xFB02, 0x0141, 0x0152, 0x0160,
    0x0178, 0x017D, 0x0131, 0x0142, 0x0153, 0x0161, 0x017E, 0xFFFD,
];
const PDFDOC_LOW: [u32; 8] = [
    0x02D8, 0x02C7, 0x02C6, 0x02D9, 0x02DD, 0x02DB, 0x02DA, 0x02DC,
];

/// Decode a PDF text string (UTF-16BE with BOM, UTF-8 with BOM, or PDFDocEncoding).
pub fn decode_text(s: &[u8]) -> String {
    if s.len() >= 2 && s[0] == 0xFE && s[1] == 0xFF {
        let units: Vec<u16> = s[2..]
            .chunks(2)
            .map(|c| u16::from_be_bytes([c[0], *c.get(1).unwrap_or(&0)]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if s.len() >= 2 && s[0] == 0xFF && s[1] == 0xFE {
        let units: Vec<u16> = s[2..]
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], *c.get(1).unwrap_or(&0)]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if s.len() >= 3 && s[..3] == [0xEF, 0xBB, 0xBF] {
        return String::from_utf8_lossy(&s[3..]).into_owned();
    }
    s.iter()
        .map(|&b| {
            let cp = match b {
                0x18..=0x1F => PDFDOC_LOW[(b - 0x18) as usize],
                0x80..=0x9F => PDFDOC_HIGH[(b - 0x80) as usize],
                0xA0 => 0x20AC,
                0xAD => 0xFFFD,
                _ => b as u32,
            };
            char::from_u32(cp).unwrap_or('\u{FFFD}')
        })
        .collect()
}

/// Encode as PDFDocEncoding when possible, else UTF-16BE with BOM.
pub fn encode_text(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    for ch in s.chars() {
        let c = ch as u32;
        let b = if (0x20..0x7f).contains(&c)
            || c == 9
            || c == 10
            || c == 13
            || (0xA1..=0xFF).contains(&c) && c != 0xAD
        {
            Some(c as u8)
        } else {
            PDFDOC_HIGH
                .iter()
                .position(|&x| x == c && x != 0xFFFD)
                .map(|i| 0x80 + i as u8)
                .or_else(|| {
                    if c == 0x20AC {
                        Some(0xA0)
                    } else {
                        PDFDOC_LOW
                            .iter()
                            .position(|&x| x == c)
                            .map(|i| 0x18 + i as u8)
                    }
                })
        };
        match b {
            Some(b) => out.push(b),
            None => {
                let mut u = vec![0xFE, 0xFF];
                for unit in s.encode_utf16() {
                    u.extend_from_slice(&unit.to_be_bytes());
                }
                return u;
            }
        }
    }
    out
}

/// Remove characters XML 1.0 cannot carry.
pub fn xml_clean(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            let c = c as u32;
            c == 9
                || c == 10
                || c == 13
                || (0x20..=0xD7FF).contains(&c)
                || (0xE000..=0xFFFD).contains(&c)
                || c >= 0x10000
        })
        .collect()
}

pub fn xml_escape(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            '\r' => o.push_str("&#13;"),
            _ => o.push(c),
        }
    }
    o
}

#[derive(Clone, Debug, PartialEq)]
pub struct PdfDate {
    pub y: u32,
    pub mo: u32,
    pub d: u32,
    pub h: u32,
    pub mi: u32,
    pub s: u32,
    /// offset in minutes; None = unknown (written as Z)
    pub tz: Option<i32>,
}

impl PdfDate {
    pub fn parse(s: &str) -> Option<PdfDate> {
        let s = s.trim();
        let s = s.strip_prefix("D:").unwrap_or(s);
        let b = s.as_bytes();
        let num = |from: usize, len: usize| -> Option<u32> {
            let part = b.get(from..from + len)?;
            if part.iter().all(|c| c.is_ascii_digit()) {
                std::str::from_utf8(part).ok()?.parse().ok()
            } else {
                None
            }
        };
        let y = num(0, 4)?;
        if !(1000..=9999).contains(&y) {
            return None;
        }
        let mut i = 4;
        let mut f = [1u32, 1, 0, 0, 0];
        for (k, slot) in f.iter_mut().enumerate() {
            match num(i, 2) {
                Some(v) => {
                    *slot = v;
                    i += 2;
                }
                None => {
                    let _ = k;
                    break;
                }
            }
        }
        let [mo, d, h, mi, sec] = f;
        if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || sec > 59 {
            return None;
        }
        let mut tz = None;
        match b.get(i) {
            Some(b'Z') => tz = Some(0),
            Some(&c @ (b'+' | b'-')) => {
                let hh = num(i + 1, 2).unwrap_or(0);
                let mut j = i + 3;
                if b.get(j) == Some(&b'\'') {
                    j += 1;
                }
                let mm = num(j, 2).unwrap_or(0);
                if hh <= 23 && mm <= 59 {
                    let off = (hh * 60 + mm) as i32;
                    tz = Some(if c == b'-' { -off } else { off });
                }
            }
            _ => {}
        }
        Some(PdfDate {
            y,
            mo,
            d,
            h,
            mi,
            s: sec,
            tz,
        })
    }

    pub fn to_pdf(&self) -> String {
        let tz = self.tz.unwrap_or(0);
        let sign = if tz < 0 { '-' } else { '+' };
        format!(
            "D:{:04}{:02}{:02}{:02}{:02}{:02}{}{:02}'{:02}'",
            self.y,
            self.mo,
            self.d,
            self.h,
            self.mi,
            self.s,
            sign,
            tz.abs() / 60,
            tz.abs() % 60
        )
    }

    pub fn to_xmp(&self) -> String {
        let tz = self.tz.unwrap_or(0);
        let sign = if tz < 0 { '-' } else { '+' };
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
            self.y,
            self.mo,
            self.d,
            self.h,
            self.mi,
            self.s,
            sign,
            tz.abs() / 60,
            tz.abs() % 60
        )
    }

    pub fn now() -> PdfDate {
        #[cfg(target_arch = "wasm32")]
        let secs = (crate::wasm::js_now() / 1000.0) as u64;
        #[cfg(not(target_arch = "wasm32"))]
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let days = (secs / 86400) as i64;
        let rem = secs % 86400;
        // civil from days (Howard Hinnant)
        let z = days + 719468;
        let era = z.div_euclid(146097);
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = if m <= 2 { y + 1 } else { y };
        PdfDate {
            y: y as u32,
            mo: m as u32,
            d: d as u32,
            h: (rem / 3600) as u32,
            mi: (rem % 3600 / 60) as u32,
            s: (rem % 60) as u32,
            tz: Some(0),
        }
    }
}

#[derive(Default, Clone, Debug)]
pub struct Meta {
    pub title: Option<String>,
    pub author: Option<String>,
    pub subject: Option<String>,
    pub keywords: Option<String>,
    pub creator: Option<String>,
    pub producer: Option<String>,
    pub created: Option<PdfDate>,
    pub modified: Option<PdfDate>,
    pub part: u8,
    pub conformance: char,
    /// Extra raw RDF properties (already namespaced), e.g. Factur-X.
    pub extra_namespaces: Vec<(String, String)>,
    pub extra_props: String,
    pub extension_schemas: String,
}

pub fn build_packet(m: &Meta) -> Vec<u8> {
    let mut s = String::new();
    s.push_str("<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n");
    s.push_str("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Aspic\">\n");
    s.push_str("<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n");
    s.push_str("<rdf:Description rdf:about=\"\"\n xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\"\n xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"\n xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\"");
    for (p, uri) in &m.extra_namespaces {
        s.push_str(&format!("\n xmlns:{p}=\"{uri}\""));
    }
    s.push_str(">\n");
    s.push_str(&format!("<pdfaid:part>{}</pdfaid:part>\n", m.part));
    s.push_str(&format!(
        "<pdfaid:conformance>{}</pdfaid:conformance>\n",
        m.conformance
    ));
    s.push_str("<dc:format>application/pdf</dc:format>\n");
    let e = |v: &str| xml_escape(&xml_clean(v));
    if let Some(t) = &m.title {
        s.push_str(&format!(
            "<dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:title>\n",
            e(t)
        ));
    }
    if let Some(a) = &m.author {
        s.push_str(&format!(
            "<dc:creator><rdf:Seq><rdf:li>{}</rdf:li></rdf:Seq></dc:creator>\n",
            e(a)
        ));
    }
    if let Some(d) = &m.subject {
        s.push_str(&format!(
            "<dc:description><rdf:Alt><rdf:li xml:lang=\"x-default\">{}</rdf:li></rdf:Alt></dc:description>\n",
            e(d)
        ));
    }
    if let Some(k) = &m.keywords {
        s.push_str(&format!("<pdf:Keywords>{}</pdf:Keywords>\n", e(k)));
    }
    if let Some(p) = &m.producer {
        s.push_str(&format!("<pdf:Producer>{}</pdf:Producer>\n", e(p)));
    }
    if let Some(c) = &m.creator {
        s.push_str(&format!("<xmp:CreatorTool>{}</xmp:CreatorTool>\n", e(c)));
    }
    if let Some(d) = &m.created {
        s.push_str(&format!(
            "<xmp:CreateDate>{}</xmp:CreateDate>\n",
            d.to_xmp()
        ));
    }
    if let Some(d) = &m.modified {
        s.push_str(&format!(
            "<xmp:ModifyDate>{}</xmp:ModifyDate>\n",
            d.to_xmp()
        ));
        s.push_str(&format!(
            "<xmp:MetadataDate>{}</xmp:MetadataDate>\n",
            d.to_xmp()
        ));
    }
    s.push_str(&m.extra_props);
    s.push_str("</rdf:Description>\n");
    s.push_str(&m.extension_schemas);
    s.push_str("</rdf:RDF>\n</x:xmpmeta>\n");
    // padding for in-place editing
    for _ in 0..20 {
        s.push_str("                                                                                                    \n");
    }
    s.push_str("<?xpacket end=\"w\"?>");
    s.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dates() {
        let d = PdfDate::parse("D:20060413101010-04'00'").unwrap();
        assert_eq!(d.to_xmp(), "2006-04-13T10:10:10-04:00");
        assert_eq!(d.to_pdf(), "D:20060413101010-04'00'");
        let d = PdfDate::parse("D:2001").unwrap();
        assert_eq!(d.to_xmp(), "2001-01-01T00:00:00+00:00");
        assert!(PdfDate::parse("garbage").is_none());
    }
    #[test]
    fn text() {
        assert_eq!(decode_text(b"\xfe\xff\x00A\x00B"), "AB");
        assert_eq!(
            decode_text(&encode_text("caf\u{e9} \u{2014}")),
            "caf\u{e9} \u{2014}"
        );
        assert_eq!(decode_text(&encode_text("\u{4e2d}")), "\u{4e2d}");
    }
}
