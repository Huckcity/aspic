//! TrueType reading and the canonical rebuild used for PDF/A.
//!
//! The rebuild keeps every original glyph and appends one composite glyph per
//! character code that points at the original outline, with the advance width
//! the PDF asks for. The cmap then maps codes straight to those glyphs, so the
//! font program, the font dictionary and every viewer agree on both the glyph
//! and the width of each code.

use std::collections::{BTreeMap, HashMap};

pub fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*d.get(o)?, *d.get(o + 1)?]))
}
pub fn i16_at(d: &[u8], o: usize) -> Option<i16> {
    u16_at(d, o).map(|v| v as i16)
}
pub fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_be_bytes([
        *d.get(o)?,
        *d.get(o + 1)?,
        *d.get(o + 2)?,
        *d.get(o + 3)?,
    ]))
}

#[derive(Clone)]
pub struct TtFont<'a> {
    pub data: &'a [u8],
    pub tables: BTreeMap<[u8; 4], (usize, usize)>,
    pub upem: u16,
    pub num_glyphs: u16,
    pub long_loca: bool,
    pub num_hmetrics: u16,
}

#[derive(Clone, Debug)]
pub struct CmapSub {
    pub platform: u16,
    pub encoding: u16,
    pub map: HashMap<u32, u16>,
}

impl<'a> TtFont<'a> {
    pub fn parse(data: &'a [u8]) -> Option<TtFont<'a>> {
        let mut base = 0usize;
        if data.get(..4)? == b"ttcf" {
            base = u32_at(data, 12)? as usize;
        }
        let ver = u32_at(data, base)?;
        if ver != 0x0001_0000 && ver != 0x7472_7565 && ver != 0x4F54_544F {
            return None;
        }
        let n = u16_at(data, base + 4)? as usize;
        let mut tables = BTreeMap::new();
        for i in 0..n {
            let r = base + 12 + i * 16;
            let mut tag = [0u8; 4];
            tag.copy_from_slice(data.get(r..r + 4)?);
            let off = u32_at(data, r + 8)? as usize;
            let len = u32_at(data, r + 12)? as usize;
            if off <= data.len() {
                let len = len.min(data.len() - off);
                tables.insert(tag, (off, len));
            }
        }
        let mut f = TtFont {
            data,
            tables,
            upem: 1000,
            num_glyphs: 0,
            long_loca: false,
            num_hmetrics: 0,
        };
        let head = f.table(b"head")?;
        f.upem = u16_at(head, 18)
            .filter(|&u| (16..=16384).contains(&u))
            .unwrap_or(1000);
        f.long_loca = i16_at(head, 50).unwrap_or(0) != 0;
        f.num_glyphs = f.table(b"maxp").and_then(|m| u16_at(m, 4)).unwrap_or(0);
        f.num_hmetrics = f.table(b"hhea").and_then(|h| u16_at(h, 34)).unwrap_or(0);
        if f.num_glyphs == 0 {
            // derive from loca
            if let Some(l) = f.table(b"loca") {
                let per = if f.long_loca { 4 } else { 2 };
                f.num_glyphs = (l.len() / per).saturating_sub(1).min(65535) as u16;
            }
        }
        Some(f)
    }

    pub fn table(&self, tag: &[u8; 4]) -> Option<&'a [u8]> {
        let (o, l) = *self.tables.get(tag)?;
        self.data.get(o..o + l)
    }

    pub fn has_glyf(&self) -> bool {
        self.tables.contains_key(b"glyf") && self.tables.contains_key(b"loca")
    }

    /// Raw glyph data (may be empty for blank glyphs).
    pub fn glyph(&self, gid: u16) -> Option<&'a [u8]> {
        if gid >= self.num_glyphs {
            return None;
        }
        let loca = self.table(b"loca")?;
        let glyf = self.table(b"glyf")?;
        let (a, b) = if self.long_loca {
            (
                u32_at(loca, gid as usize * 4)? as usize,
                u32_at(loca, gid as usize * 4 + 4)? as usize,
            )
        } else {
            (
                u16_at(loca, gid as usize * 2)? as usize * 2,
                u16_at(loca, gid as usize * 2 + 2)? as usize * 2,
            )
        };
        if b < a || a > glyf.len() {
            return Some(&[]);
        }
        glyf.get(a..b.min(glyf.len()))
    }

    pub fn advance(&self, gid: u16) -> u16 {
        let Some(h) = self.table(b"hmtx") else {
            return 0;
        };
        let n = self.num_hmetrics.max(1);
        let i = gid.min(n - 1) as usize;
        u16_at(h, i * 4).unwrap_or(0)
    }

    pub fn lsb(&self, gid: u16) -> i16 {
        let Some(h) = self.table(b"hmtx") else {
            return 0;
        };
        let n = self.num_hmetrics.max(1) as usize;
        if (gid as usize) < n {
            i16_at(h, gid as usize * 4 + 2).unwrap_or(0)
        } else {
            i16_at(h, n * 4 + (gid as usize - n) * 2).unwrap_or(0)
        }
    }

    /// Width in 1/1000 em.
    pub fn width1000(&self, gid: u16) -> f64 {
        self.advance(gid) as f64 * 1000.0 / self.upem as f64
    }

    pub fn cmaps(&self) -> Vec<CmapSub> {
        let mut out = Vec::new();
        let Some(c) = self.table(b"cmap") else {
            return out;
        };
        let n = u16_at(c, 2).unwrap_or(0) as usize;
        for i in 0..n {
            let r = 4 + i * 8;
            let (Some(p), Some(e), Some(off)) = (u16_at(c, r), u16_at(c, r + 2), u32_at(c, r + 4))
            else {
                break;
            };
            if let Some(map) = parse_cmap_sub(c, off as usize) {
                out.push(CmapSub {
                    platform: p,
                    encoding: e,
                    map,
                });
            }
        }
        out
    }

    /// Glyph names from 'post' format 2.
    pub fn post_names(&self) -> HashMap<String, u16> {
        let mut out = HashMap::new();
        let Some(p) = self.table(b"post") else {
            return out;
        };
        if u32_at(p, 0) != Some(0x0002_0000) {
            return out;
        }
        let n = u16_at(p, 32).unwrap_or(0) as usize;
        let mut extra: Vec<String> = Vec::new();
        let mut off = 34 + n * 2;
        while off < p.len() {
            let l = p[off] as usize;
            off += 1;
            if off + l > p.len() {
                break;
            }
            extra.push(String::from_utf8_lossy(&p[off..off + l]).into_owned());
            off += l;
        }
        for g in 0..n {
            let Some(idx) = u16_at(p, 34 + g * 2) else {
                break;
            };
            let name = if (idx as usize) < 258 {
                MAC_GLYPHS.get(idx as usize).map(|s| s.to_string())
            } else {
                extra.get(idx as usize - 258).cloned()
            };
            if let Some(nm) = name {
                out.entry(nm).or_insert(g as u16);
            }
        }
        out
    }

    /// Components of a composite glyph.
    pub fn components(&self, gid: u16) -> Vec<u16> {
        let Some(g) = self.glyph(gid) else {
            return vec![];
        };
        composite_components(g)
            .into_iter()
            .map(|(_, c)| c)
            .collect()
    }
}

/// Offsets of glyph-index fields in a composite glyph, with the index values.
pub fn composite_components(g: &[u8]) -> Vec<(usize, u16)> {
    let mut out = Vec::new();
    if g.len() < 10 || i16_at(g, 0).unwrap_or(0) >= 0 {
        return out;
    }
    let mut o = 10;
    loop {
        let (Some(flags), Some(gi)) = (u16_at(g, o), u16_at(g, o + 2)) else {
            break;
        };
        out.push((o + 2, gi));
        o += 4;
        o += if flags & 1 != 0 { 4 } else { 2 };
        if flags & 0x08 != 0 {
            o += 2;
        } else if flags & 0x40 != 0 {
            o += 4;
        } else if flags & 0x80 != 0 {
            o += 8;
        }
        if flags & 0x20 == 0 {
            break;
        }
    }
    out
}

fn parse_cmap_sub(c: &[u8], off: usize) -> Option<HashMap<u32, u16>> {
    let fmt = u16_at(c, off)?;
    let mut m = HashMap::new();
    match fmt {
        0 => {
            for i in 0..256 {
                let g = *c.get(off + 6 + i)? as u16;
                if g != 0 {
                    m.insert(i as u32, g);
                }
            }
        }
        4 => {
            let segx2 = u16_at(c, off + 6)? as usize;
            let ends = off + 14;
            let starts = ends + segx2 + 2;
            let deltas = starts + segx2;
            let ranges = deltas + segx2;
            for s in 0..segx2 / 2 {
                let end = u16_at(c, ends + s * 2)? as u32;
                let start = u16_at(c, starts + s * 2)? as u32;
                let delta = u16_at(c, deltas + s * 2)?;
                let ro = u16_at(c, ranges + s * 2)? as usize;
                if start > end {
                    continue;
                }
                for code in start..=end.min(0xFFFE) {
                    let g = if ro == 0 {
                        (code as u16).wrapping_add(delta)
                    } else {
                        let addr = ranges + s * 2 + ro + (code - start) as usize * 2;
                        match u16_at(c, addr) {
                            Some(0) | None => 0,
                            Some(g) => g.wrapping_add(delta),
                        }
                    };
                    if g != 0 {
                        m.insert(code, g);
                    }
                }
            }
        }
        6 => {
            let first = u16_at(c, off + 6)? as u32;
            let count = u16_at(c, off + 8)? as u32;
            for i in 0..count {
                let g = u16_at(c, off + 10 + i as usize * 2)?;
                if g != 0 {
                    m.insert(first + i, g);
                }
            }
        }
        12 => {
            let n = u32_at(c, off + 12)? as usize;
            for i in 0..n.min(100_000) {
                let r = off + 16 + i * 12;
                let s = u32_at(c, r)?;
                let e = u32_at(c, r + 4)?;
                let g = u32_at(c, r + 8)?;
                if e < s || e - s > 0x10000 {
                    continue;
                }
                for code in s..=e {
                    let gg = g + (code - s);
                    if gg != 0 && gg < 65536 {
                        m.insert(code, gg as u16);
                    }
                }
            }
        }
        _ => return None,
    }
    Some(m)
}

// --------------------------------------------------------------- building

fn checksum(d: &[u8]) -> u32 {
    let mut s: u32 = 0;
    for ch in d.chunks(4) {
        let mut b = [0u8; 4];
        b[..ch.len()].copy_from_slice(ch);
        s = s.wrapping_add(u32::from_be_bytes(b));
    }
    s
}

pub fn assemble(mut tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    tables.sort_by_key(|a| a.0);
    let n = tables.len();
    let mut es = 0;
    while (1 << (es + 1)) <= n {
        es += 1;
    }
    let sr = (1 << es) * 16;
    let mut out = Vec::new();
    out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
    out.extend_from_slice(&(n as u16).to_be_bytes());
    out.extend_from_slice(&(sr as u16).to_be_bytes());
    out.extend_from_slice(&(es as u16).to_be_bytes());
    out.extend_from_slice(&((n * 16 - sr) as u16).to_be_bytes());
    let mut off = 12 + n * 16;
    let mut head_pos = None;
    let mut body = Vec::new();
    for (tag, data) in &tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum(data).to_be_bytes());
        out.extend_from_slice(&(off as u32).to_be_bytes());
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        if tag == b"head" {
            head_pos = Some(off);
        }
        body.extend_from_slice(data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        off = 12 + n * 16 + body.len();
    }
    out.extend_from_slice(&body);
    if let Some(hp) = head_pos
        && hp + 12 <= out.len()
    {
        out[hp + 8..hp + 12].copy_from_slice(&[0, 0, 0, 0]);
        let adj = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out[hp + 8..hp + 12].copy_from_slice(&adj.to_be_bytes());
    }
    out
}

/// One glyph of the output font.
pub struct OutGlyph {
    pub data: Vec<u8>,
    pub advance: u16,
    pub lsb: i16,
}

fn composite_to(gid: u16, src: &[u8]) -> Vec<u8> {
    let mut g = Vec::with_capacity(20);
    g.extend_from_slice(&(-1i16).to_be_bytes());
    // bbox from source glyph header
    if src.len() >= 10 {
        g.extend_from_slice(&src[2..10]);
    } else {
        g.extend_from_slice(&[0; 8]);
    }
    g.extend_from_slice(&(0x0001u16 | 0x0002).to_be_bytes()); // words, xy values
    g.extend_from_slice(&gid.to_be_bytes());
    g.extend_from_slice(&0i16.to_be_bytes());
    g.extend_from_slice(&0i16.to_be_bytes());
    g
}

/// Code (or CID) to glyph request for the rebuild.
#[derive(Clone, Debug)]
pub struct Want {
    pub key: u32,
    /// Glyph in the source font, None = blank glyph.
    pub gid: Option<u16>,
    /// Advance in 1/1000 em.
    pub width: f64,
}

pub struct Rebuilt {
    pub font: Vec<u8>,
    /// key -> new gid
    pub map: Vec<(u32, u16)>,
}

thread_local! {
    /// PDF/A-1 allows exactly one cmap subtable in symbolic TrueType fonts.
    pub static SINGLE_CMAP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Build the output font. With `subset`, only glyphs reachable from `wants`
/// are kept (renumbered); otherwise all original glyphs keep their ids.
/// `cmap_mode`: Some(true) = symbolic (3,0)+(1,0) cmap on key; Some(false) =
/// none (CID fonts use CIDToGIDMap).
pub fn rebuild(src: &TtFont, wants: &[Want], subset: bool, symbolic_cmap: bool) -> Option<Rebuilt> {
    if !src.has_glyf() {
        return None;
    }
    let upem = src.upem as f64;
    // which source glyphs to keep
    let mut keep: Vec<u16> = vec![0];
    let mut newid: HashMap<u16, u16> = HashMap::new();
    newid.insert(0, 0);
    if subset {
        let mut stack: Vec<u16> = wants.iter().filter_map(|w| w.gid).collect();
        while let Some(g) = stack.pop() {
            if g >= src.num_glyphs || newid.contains_key(&g) {
                continue;
            }
            newid.insert(g, keep.len() as u16);
            keep.push(g);
            for c in src.components(g) {
                stack.push(c);
            }
        }
    } else {
        keep = (0..src.num_glyphs).collect();
        newid = keep.iter().map(|&g| (g, g)).collect();
    }
    let mut glyphs: Vec<OutGlyph> = Vec::with_capacity(keep.len() + wants.len());
    for &g in &keep {
        let mut data = src.glyph(g).unwrap_or(&[]).to_vec();
        if subset {
            for (pos, c) in composite_components(&data.clone()) {
                let nc = newid.get(&c).copied().unwrap_or(0);
                data[pos..pos + 2].copy_from_slice(&nc.to_be_bytes());
            }
        }
        glyphs.push(OutGlyph {
            data,
            advance: src.advance(g),
            lsb: src.lsb(g),
        });
    }
    if glyphs.len() + wants.len() > 65535 {
        return None;
    }
    let mut map = Vec::with_capacity(wants.len());
    for w in wants {
        let adv = (w.width * upem / 1000.0).round().clamp(0.0, 65535.0) as u16;
        let new = glyphs.len() as u16;
        match w.gid.and_then(|g| newid.get(&g).copied()) {
            Some(ng) => {
                let srcg = src.glyph(keep[ng as usize]).unwrap_or(&[]);
                if srcg.is_empty() {
                    glyphs.push(OutGlyph {
                        data: Vec::new(),
                        advance: adv,
                        lsb: 0,
                    });
                } else {
                    glyphs.push(OutGlyph {
                        data: composite_to(ng, srcg),
                        advance: adv,
                        lsb: src.lsb(keep[ng as usize]),
                    });
                }
            }
            None => glyphs.push(OutGlyph {
                data: Vec::new(),
                advance: adv,
                lsb: 0,
            }),
        }
        map.push((w.key, new));
    }
    // glyf + loca (long)
    let mut glyf = Vec::new();
    let mut loca = Vec::with_capacity((glyphs.len() + 1) * 4);
    for g in &glyphs {
        loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
        glyf.extend_from_slice(&g.data);
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
    }
    loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
    let mut hmtx = Vec::with_capacity(glyphs.len() * 4);
    let mut max_adv = 0u16;
    for g in &glyphs {
        hmtx.extend_from_slice(&g.advance.to_be_bytes());
        hmtx.extend_from_slice(&g.lsb.to_be_bytes());
        max_adv = max_adv.max(g.advance);
    }
    let ng = glyphs.len() as u16;
    let mut head = src.table(b"head")?.to_vec();
    if head.len() < 54 {
        return None;
    }
    head[50..52].copy_from_slice(&1i16.to_be_bytes());
    let mut hhea = src
        .table(b"hhea")
        .map(|h| h.to_vec())
        .unwrap_or_else(|| default_hhea(src));
    if hhea.len() < 36 {
        hhea = default_hhea(src);
    }
    hhea[10..12].copy_from_slice(&max_adv.to_be_bytes());
    hhea[34..36].copy_from_slice(&ng.to_be_bytes());
    let mut maxp = src.table(b"maxp").map(|m| m.to_vec()).unwrap_or_default();
    if maxp.len() < 32 {
        let mut m = vec![0u8; 32];
        m[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        m[14..16].copy_from_slice(&2u16.to_be_bytes()); // maxZones
        maxp = m;
    }
    maxp[4..6].copy_from_slice(&ng.to_be_bytes());
    let max_pts = u16_at(&maxp, 6).unwrap_or(0);
    let max_ctr = u16_at(&maxp, 8).unwrap_or(0);
    let mcp = u16_at(&maxp, 10).unwrap_or(0).max(max_pts);
    let mcc = u16_at(&maxp, 12).unwrap_or(0).max(max_ctr);
    maxp[10..12].copy_from_slice(&mcp.to_be_bytes());
    maxp[12..14].copy_from_slice(&mcc.to_be_bytes());
    let mce = u16_at(&maxp, 28).unwrap_or(0).max(1);
    let mcd = (u16_at(&maxp, 30).unwrap_or(0) + 1).min(16);
    maxp[28..30].copy_from_slice(&mce.to_be_bytes());
    maxp[30..32].copy_from_slice(&mcd.to_be_bytes());
    let mut post = vec![0u8; 32];
    post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());
    if let Some(p) = src.table(b"post")
        && p.len() >= 16
    {
        post[4..16].copy_from_slice(&p[4..16]); // italic angle, underline
    }
    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"maxp", maxp),
        (*b"loca", loca),
        (*b"glyf", glyf),
        (*b"hmtx", hmtx),
        (*b"post", post),
    ];
    for t in [b"cvt ", b"fpgm", b"prep", b"gasp", b"OS/2", b"name"] {
        if let Some(d) = src.table(t) {
            tables.push((*t, d.to_vec()));
        }
    }
    if !tables.iter().any(|(t, _)| t == b"name") {
        tables.push((*b"name", minimal_name()));
    }
    if symbolic_cmap {
        tables.push((*b"cmap", symbolic_cmap_table(&map)));
    } else {
        // CID fonts: cmap not used by PDF, but a valid one keeps validators happy
        tables.push((*b"cmap", symbolic_cmap_table(&[])));
    }
    Some(Rebuilt {
        font: assemble(tables),
        map,
    })
}

fn default_hhea(src: &TtFont) -> Vec<u8> {
    let mut h = vec![0u8; 36];
    h[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    let up = src.upem as i16;
    h[4..6].copy_from_slice(&((up as f64 * 0.8) as i16).to_be_bytes());
    h[6..8].copy_from_slice(&((-(up as f64) * 0.2) as i16).to_be_bytes());
    h[18..20].copy_from_slice(&1i16.to_be_bytes()); // caretSlopeRise
    h
}

fn minimal_name() -> Vec<u8> {
    let s: Vec<u8> = "Aspic"
        .encode_utf16()
        .flat_map(|u| u.to_be_bytes())
        .collect();
    let mut t = Vec::new();
    t.extend_from_slice(&0u16.to_be_bytes());
    t.extend_from_slice(&1u16.to_be_bytes());
    t.extend_from_slice(&18u16.to_be_bytes());
    for v in [3u16, 1, 0x409, 1, s.len() as u16, 0] {
        t.extend_from_slice(&v.to_be_bytes());
    }
    t.extend_from_slice(&s);
    t
}

/// (3,0) format 4 on 0xF000+code plus (1,0) format 6 on code.
fn symbolic_cmap_table(map: &[(u32, u16)]) -> Vec<u8> {
    let mut m: BTreeMap<u16, u16> = BTreeMap::new();
    for &(k, g) in map {
        if k < 256 {
            m.insert(k as u16, g);
        }
    }
    // format 4 with one segment per contiguous run, idRangeOffset glyph array
    let codes: Vec<u16> = m.keys().copied().collect();
    let mut segs: Vec<(u16, u16)> = Vec::new();
    for &c in &codes {
        let cc = 0xF000 + c;
        match segs.last_mut() {
            Some((_, e)) if *e + 1 == cc => *e = cc,
            _ => segs.push((cc, cc)),
        }
    }
    segs.push((0xFFFF, 0xFFFF));
    let nseg = segs.len();
    let mut f4 = Vec::new();
    let mut glyph_arr: Vec<u16> = Vec::new();
    let mut ends = Vec::new();
    let mut starts = Vec::new();
    let mut deltas = Vec::new();
    let mut ros = Vec::new();
    for (i, &(s, e)) in segs.iter().enumerate() {
        ends.push(e);
        starts.push(s);
        if s == 0xFFFF {
            deltas.push(1u16);
            ros.push(0u16);
        } else {
            deltas.push(0u16);
            // offset from this idRangeOffset entry to glyph_arr position
            let ro = ((nseg - i) + glyph_arr.len()) * 2;
            ros.push(ro as u16);
            for c in s..=e {
                glyph_arr.push(m[&(c - 0xF000)]);
            }
        }
    }
    let len = 16 + nseg * 8 + glyph_arr.len() * 2;
    let mut es = 0;
    while (1 << (es + 1)) <= nseg {
        es += 1;
    }
    let sr = (1 << es) * 2;
    for v in [
        4u16,
        len as u16,
        0,
        (nseg * 2) as u16,
        sr as u16,
        es as u16,
        (nseg * 2 - sr) as u16,
    ] {
        f4.extend_from_slice(&v.to_be_bytes());
    }
    for v in &ends {
        f4.extend_from_slice(&v.to_be_bytes());
    }
    f4.extend_from_slice(&0u16.to_be_bytes());
    for v in starts
        .iter()
        .chain(deltas.iter())
        .chain(ros.iter())
        .chain(glyph_arr.iter())
    {
        f4.extend_from_slice(&v.to_be_bytes());
    }
    // format 6 for (1,0)
    let mut f6 = Vec::new();
    let first = codes.first().copied().unwrap_or(0);
    let last = codes.last().copied().unwrap_or(0);
    let count = if codes.is_empty() {
        0
    } else {
        last - first + 1
    };
    for v in [6u16, (10 + count as usize * 2) as u16, 0, first, count] {
        f6.extend_from_slice(&v.to_be_bytes());
    }
    for c in first..first + count {
        f6.extend_from_slice(&m.get(&c).copied().unwrap_or(0).to_be_bytes());
    }
    let mut t = Vec::new();
    if SINGLE_CMAP.with(|c| c.get()) {
        t.extend_from_slice(&0u16.to_be_bytes());
        t.extend_from_slice(&1u16.to_be_bytes());
        t.extend_from_slice(&3u16.to_be_bytes());
        t.extend_from_slice(&0u16.to_be_bytes());
        t.extend_from_slice(&12u32.to_be_bytes());
        t.extend_from_slice(&f4);
        return t;
    }
    t.extend_from_slice(&0u16.to_be_bytes());
    t.extend_from_slice(&2u16.to_be_bytes());
    let off1 = 4 + 16;
    let off2 = off1 + f6.len();
    for (p, e, o) in [(1u16, 0u16, off1), (3, 0, off2)] {
        t.extend_from_slice(&p.to_be_bytes());
        t.extend_from_slice(&e.to_be_bytes());
        t.extend_from_slice(&(o as u32).to_be_bytes());
    }
    t.extend_from_slice(&f6);
    t.extend_from_slice(&f4);
    t
}

pub static MAC_GLYPHS: [&str; 258] = [
    ".notdef",
    ".null",
    "nonmarkingreturn",
    "space",
    "exclam",
    "quotedbl",
    "numbersign",
    "dollar",
    "percent",
    "ampersand",
    "quotesingle",
    "parenleft",
    "parenright",
    "asterisk",
    "plus",
    "comma",
    "hyphen",
    "period",
    "slash",
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "colon",
    "semicolon",
    "less",
    "equal",
    "greater",
    "question",
    "at",
    "A",
    "B",
    "C",
    "D",
    "E",
    "F",
    "G",
    "H",
    "I",
    "J",
    "K",
    "L",
    "M",
    "N",
    "O",
    "P",
    "Q",
    "R",
    "S",
    "T",
    "U",
    "V",
    "W",
    "X",
    "Y",
    "Z",
    "bracketleft",
    "backslash",
    "bracketright",
    "asciicircum",
    "underscore",
    "grave",
    "a",
    "b",
    "c",
    "d",
    "e",
    "f",
    "g",
    "h",
    "i",
    "j",
    "k",
    "l",
    "m",
    "n",
    "o",
    "p",
    "q",
    "r",
    "s",
    "t",
    "u",
    "v",
    "w",
    "x",
    "y",
    "z",
    "braceleft",
    "bar",
    "braceright",
    "asciitilde",
    "Adieresis",
    "Aring",
    "Ccedilla",
    "Eacute",
    "Ntilde",
    "Odieresis",
    "Udieresis",
    "aacute",
    "agrave",
    "acircumflex",
    "adieresis",
    "atilde",
    "aring",
    "ccedilla",
    "eacute",
    "egrave",
    "ecircumflex",
    "edieresis",
    "iacute",
    "igrave",
    "icircumflex",
    "idieresis",
    "ntilde",
    "oacute",
    "ograve",
    "ocircumflex",
    "odieresis",
    "otilde",
    "uacute",
    "ugrave",
    "ucircumflex",
    "udieresis",
    "dagger",
    "degree",
    "cent",
    "sterling",
    "section",
    "bullet",
    "paragraph",
    "germandbls",
    "registered",
    "copyright",
    "trademark",
    "acute",
    "dieresis",
    "notequal",
    "AE",
    "Oslash",
    "infinity",
    "plusminus",
    "lessequal",
    "greaterequal",
    "yen",
    "mu",
    "partialdiff",
    "summation",
    "product",
    "pi",
    "integral",
    "ordfeminine",
    "ordmasculine",
    "Omega",
    "ae",
    "oslash",
    "questiondown",
    "exclamdown",
    "logicalnot",
    "radical",
    "florin",
    "approxequal",
    "Delta",
    "guillemotleft",
    "guillemotright",
    "ellipsis",
    "nonbreakingspace",
    "Agrave",
    "Atilde",
    "Otilde",
    "OE",
    "oe",
    "endash",
    "emdash",
    "quotedblleft",
    "quotedblright",
    "quoteleft",
    "quoteright",
    "divide",
    "lozenge",
    "ydieresis",
    "Ydieresis",
    "fraction",
    "currency",
    "guilsinglleft",
    "guilsinglright",
    "fi",
    "fl",
    "daggerdbl",
    "periodcentered",
    "quotesinglbase",
    "quotedblbase",
    "perthousand",
    "Acircumflex",
    "Ecircumflex",
    "Aacute",
    "Edieresis",
    "Egrave",
    "Iacute",
    "Icircumflex",
    "Idieresis",
    "Igrave",
    "Oacute",
    "Ocircumflex",
    "apple",
    "Ograve",
    "Uacute",
    "Ucircumflex",
    "Ugrave",
    "dotlessi",
    "circumflex",
    "tilde",
    "macron",
    "breve",
    "dotaccent",
    "ring",
    "cedilla",
    "hungarumlaut",
    "ogonek",
    "caron",
    "Lslash",
    "lslash",
    "Scaron",
    "scaron",
    "Zcaron",
    "zcaron",
    "brokenbar",
    "Eth",
    "eth",
    "Yacute",
    "yacute",
    "Thorn",
    "thorn",
    "minus",
    "multiply",
    "onesuperior",
    "twosuperior",
    "threesuperior",
    "onehalf",
    "onequarter",
    "threequarters",
    "franc",
    "Gbreve",
    "gbreve",
    "Idotaccent",
    "Scedilla",
    "scedilla",
    "Cacute",
    "cacute",
    "Ccaron",
    "ccaron",
    "dcroat",
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rebuild_liberation() {
        let data = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fonts/LiberationSans-Regular.ttf"
        ))
        .unwrap();
        let f = TtFont::parse(&data).unwrap();
        let cm = f.cmaps();
        let uni = cm
            .iter()
            .find(|c| c.platform == 3 && c.encoding == 1)
            .unwrap();
        let ga = uni.map[&0x41];
        let wants = vec![
            Want {
                key: 65,
                gid: Some(ga),
                width: 667.0,
            },
            Want {
                key: 66,
                gid: None,
                width: 500.0,
            },
        ];
        let r = rebuild(&f, &wants, true, true).unwrap();
        let g = TtFont::parse(&r.font).unwrap();
        let c30 = g
            .cmaps()
            .into_iter()
            .find(|c| c.platform == 3 && c.encoding == 0)
            .unwrap();
        let na = c30.map[&0xF041];
        assert_eq!(g.width1000(na).round(), 667.0);
        let nb = c30.map[&0xF042];
        assert_eq!(g.width1000(nb).round(), 500.0);
        assert!(g.glyph(nb).unwrap().is_empty());
    }
}
