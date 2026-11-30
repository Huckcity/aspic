//! Font repair and embedding (ISO 19005-2 clause 6.2.11).

pub mod cff;
pub mod cmap;
pub mod data;
pub mod encoding;
pub mod subst;
pub mod tounicode;
pub mod truetype;
pub mod type1;

use crate::convert::Ctx;
use crate::filters;
use crate::object::{Dict, ObjNum, Object, Stream};
use cmap::CMap;
use encoding::{SimpleEncoding, glyph_unicode, simple_encoding, std14, std14_name, std14_width};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use subst::{Family, FontProgram};
use truetype::{TtFont, Want};

const FLAG_FIXED: i64 = 1;
const FLAG_SERIF: i64 = 2;
const FLAG_SYMBOLIC: i64 = 4;
const FLAG_ITALIC: i64 = 64;
const FLAG_NONSYMBOLIC: i64 = 32;
const FLAG_FORCEBOLD: i64 = 1 << 18;

pub fn fix_fonts(ctx: &mut Ctx) {
    let mut fonts: Vec<ObjNum> = Vec::new();
    for (n, o) in ctx.doc.objects.iter() {
        if let Some(d) = o.as_dict() {
            let st = d.name("Subtype").unwrap_or(b"");
            let is_font = d.is_type("Font")
                || (matches!(
                    st,
                    b"Type1" | b"TrueType" | b"Type3" | b"Type0" | b"MMType1"
                ) && (d.has("BaseFont") || d.has("FontDescriptor") || d.has("CharProcs")));
            if is_font && !matches!(st, b"CIDFontType0" | b"CIDFontType2") {
                fonts.push(*n);
            }
        }
    }
    unshare(ctx, &fonts);
    for n in fonts {
        // required keys
        if let Some(d) = ctx.doc.get(n).and_then(|o| o.as_dict()).cloned() {
            if !d.is_type("Font") {
                set_key(ctx, n, "Type", Object::name("Font"));
            }
            if d.name("Subtype") != Some(b"Type3") && d.name("BaseFont").is_none() {
                let fname = resolve_dict_owned(ctx, d.get("FontDescriptor"))
                    .and_then(|f| f.name("FontName").map(|x| x.to_vec()))
                    .unwrap_or_else(|| format!("Font{n}").into_bytes());
                set_key(ctx, n, "BaseFont", Object::Name(fname));
            }
        }
        let Some(d) = ctx.doc.get(n).and_then(|o| o.as_dict()).cloned() else {
            continue;
        };
        let used: BTreeSet<Vec<u8>> = ctx
            .font_usage
            .get(&n)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        match d.name("Subtype").unwrap_or(b"") {
            b"Type3" => fix_type3(ctx, n, d, &used),
            b"Type0" => fix_type0(ctx, n, d, &used),
            _ => fix_simple(ctx, n, d, &used),
        }
    }
    if ctx.opts.part == 1 {
        finalize_part1(ctx);
    }
    if ctx.opts.conformance == 'U' && ctx.opts.part != 1 {
        tounicode::complete(ctx);
    }
}

/// Fonts that share a descriptor or a descendant font get their own copies,
/// so each can be rebuilt independently.
fn unshare(ctx: &mut Ctx, fonts: &[ObjNum]) {
    let mut seen_desc: HashSet<ObjNum> = HashSet::new();
    let mut seen_fd: HashSet<ObjNum> = HashSet::new();
    for &n in fonts {
        let Some(d) = ctx.doc.get(n).and_then(|o| o.as_dict()).cloned() else {
            continue;
        };
        let mut targets = vec![n];
        if d.name("Subtype") == Some(b"Type0")
            && let Some(Object::Array(a)) =
                d.get("DescendantFonts").map(|o| ctx.doc.resolve(o).clone())
            && let Some(Object::Ref(r)) = a.first()
        {
            let r = *r;
            if !seen_desc.insert(r) {
                if let Some(copy) = ctx.doc.get(r).cloned() {
                    let c = ctx.doc.add(copy);
                    set_key(
                        ctx,
                        n,
                        "DescendantFonts",
                        Object::Array(vec![Object::Ref(c)]),
                    );
                    targets.push(c);
                }
            } else {
                targets.push(r);
            }
        }
        for t in targets {
            let fd = ctx
                .doc
                .get(t)
                .and_then(|o| o.as_dict())
                .and_then(|x| x.get("FontDescriptor"))
                .cloned();
            if let Some(Object::Ref(r)) = fd
                && !seen_fd.insert(r)
                && let Some(copy) = ctx.doc.get(r).cloned()
            {
                let c = ctx.doc.add(copy);
                set_key(ctx, t, "FontDescriptor", Object::Ref(c));
            }
        }
    }
}

fn resolve_dict_owned(ctx: &Ctx, o: Option<&Object>) -> Option<Dict> {
    o.and_then(|o| ctx.doc.resolve_dict(o)).cloned()
}

fn stream_bytes(ctx: &Ctx, o: Option<&Object>) -> Option<Vec<u8>> {
    let o = ctx.doc.resolve(o?);
    filters::decode_full(o.as_stream()?)
}

/// Make the FontDescriptor an indirect object and return its number.
fn descriptor_num(ctx: &mut Ctx, font: ObjNum) -> ObjNum {
    let fd = ctx
        .doc
        .get(font)
        .and_then(|o| o.as_dict())
        .and_then(|d| d.get("FontDescriptor"))
        .cloned();
    match fd {
        Some(Object::Ref(r)) if ctx.doc.get(r).and_then(|o| o.as_dict()).is_some() => {
            ctx.claimed_descriptors.insert(r);
            r
        }
        Some(Object::Dict(d)) => {
            let r = ctx.doc.add(Object::Dict(d));
            ctx.claimed_descriptors.insert(r);
            set_key(ctx, font, "FontDescriptor", Object::Ref(r));
            r
        }
        _ => {
            let r = ctx.doc.add(Object::Dict(
                crate::dict! { "Type" => Object::name("FontDescriptor") },
            ));
            set_key(ctx, font, "FontDescriptor", Object::Ref(r));
            r
        }
    }
}

fn set_key(ctx: &mut Ctx, n: ObjNum, k: &str, v: Object) {
    if let Some(d) = ctx.doc.get_mut(n).and_then(|o| o.as_dict_mut()) {
        d.set(k, v);
    }
}

fn remove_key(ctx: &mut Ctx, n: ObjNum, k: &str) -> bool {
    ctx.doc
        .get_mut(n)
        .and_then(|o| o.as_dict_mut())
        .and_then(|d| d.remove(k))
        .is_some()
}

fn font_name(d: &Dict) -> String {
    d.name("BaseFont")
        .map(|n| String::from_utf8_lossy(n).into_owned())
        .unwrap_or_else(|| "Unnamed".into())
}

fn flags_of(fd: Option<&Dict>) -> i64 {
    fd.and_then(|d| d.get("Flags"))
        .and_then(|o| o.as_i64())
        .unwrap_or(0)
}

/// Widths array lookup.
fn pdf_width(ctx: &Ctx, d: &Dict, fd: Option<&Dict>, code: u8) -> Option<f64> {
    let first = d
        .get("FirstChar")
        .map(|o| ctx.doc.resolve(o))
        .and_then(|o| o.as_i64())?;
    let w = d
        .get("Widths")
        .map(|o| ctx.doc.resolve(o))
        .and_then(|o| o.as_array())?;
    let i = code as i64 - first;
    if i >= 0 && (i as usize) < w.len() {
        return ctx.doc.resolve(&w[i as usize]).as_f64();
    }
    fd.and_then(|f| f.get("MissingWidth"))
        .and_then(|o| ctx.doc.resolve(o).as_f64())
        .or(Some(0.0))
}

fn has_widths(ctx: &Ctx, d: &Dict) -> bool {
    d.get("Widths")
        .map(|o| ctx.doc.resolve(o))
        .and_then(|o| o.as_array())
        .is_some_and(|a| !a.is_empty())
        && d.has("FirstChar")
}

fn pick_family(name: &str, flags: i64) -> (Family, bool, bool) {
    let lname = name.to_ascii_lowercase();
    let bold = ["bold", "black", "heavy", "semibold", "demi"]
        .iter()
        .any(|k| lname.contains(k))
        || flags & FLAG_FORCEBOLD != 0;
    let italic = lname.contains("italic") || lname.contains("oblique") || flags & FLAG_ITALIC != 0;
    let fam = if lname.contains("symbol") {
        Family::Symbol
    } else if lname.contains("dingbat") || lname.contains("wingding") || lname.contains("webding") {
        Family::Dingbats
    } else if flags & FLAG_FIXED != 0
        || ["courier", "mono", "consol", "typewriter", "lucidaconsole"]
            .iter()
            .any(|k| lname.contains(k))
    {
        Family::Mono
    } else if flags & FLAG_SERIF != 0
        || [
            "times", "roman", "serif", "georgia", "garamond", "book", "century", "cambria",
            "palatino", "minion", "bodoni",
        ]
        .iter()
        .any(|k| lname.contains(k))
            && !lname.contains("sans")
    {
        Family::Serif
    } else {
        Family::Sans
    };
    (fam, bold, italic)
}

fn substitute(ctx: &Ctx, name: &str, flags: i64) -> Option<FontProgram> {
    if let Some(p) = subst::find_named(name, &ctx.opts.font_dirs, ctx.opts.system_fonts)
        && p.tt().is_some_and(|t| t.has_glyf())
    {
        return Some(p);
    }
    let (fam, bold, italic) = match std14_name(name) {
        Some(s) => {
            let b = s.contains("Bold");
            let i = s.contains("Oblique") || s.contains("Italic");
            let f = if s.starts_with("Courier") {
                Family::Mono
            } else if s.starts_with("Times") {
                Family::Serif
            } else if s == "Symbol" {
                Family::Symbol
            } else if s == "ZapfDingbats" {
                Family::Dingbats
            } else {
                Family::Sans
            };
            (f, b, i)
        }
        None => pick_family(name, flags),
    };
    subst::bundled(fam, bold, italic)
}

fn unicode_cmap(tt: &TtFont) -> Option<std::collections::HashMap<u32, u16>> {
    let cm = tt.cmaps();
    cm.iter()
        .find(|c| c.platform == 3 && c.encoding == 10)
        .or_else(|| cm.iter().find(|c| c.platform == 3 && c.encoding == 1))
        .or_else(|| cm.iter().find(|c| c.platform == 0))
        .map(|c| c.map.clone())
}

/// Codes used with a simple font.
fn simple_codes(used: &BTreeSet<Vec<u8>>) -> BTreeSet<u8> {
    used.iter().flat_map(|s| s.iter().copied()).collect()
}

fn existing_tounicode(ctx: &Ctx, d: &Dict) -> Option<CMap> {
    let data = stream_bytes(ctx, d.get("ToUnicode"))?;
    Some(CMap::parse(&data))
}

// --------------------------------------------------------------- simple

fn fix_simple(ctx: &mut Ctx, n: ObjNum, d: Dict, used: &BTreeSet<Vec<u8>>) {
    let fd = resolve_dict_owned(ctx, d.get("FontDescriptor"));
    let name = font_name(&d);
    let codes = simple_codes(used);
    let ff2 = fd
        .as_ref()
        .and_then(|f| stream_bytes(ctx, f.get("FontFile2")));
    let ff1 = fd.as_ref().map(|f| f.has("FontFile")).unwrap_or(false);
    let ff3 = fd.as_ref().map(|f| f.has("FontFile3")).unwrap_or(false);
    if let Some(prog) = ff2 {
        if TtFont::parse(&prog).is_some_and(|t| t.has_glyf()) {
            rebuild_truetype(ctx, n, &d, fd.as_ref(), &prog, &codes, &name, false);
            return;
        }
        ctx.warn(format!(
            "font {name}: embedded TrueType program unusable, substituted"
        ));
    } else if ff1 || ff3 {
        // Type 1 / CFF embedded programs
        type1::fix_embedded_simple(ctx, n, &d, fd.as_ref(), &codes);
        return;
    }
    // not embedded: substitute
    let flags = flags_of(fd.as_ref());
    let Some(prog) = substitute(ctx, &name, flags) else {
        ctx.warn(format!(
            "font {name}: not embedded and no substitute available"
        ));
        return;
    };
    let data = prog.data.clone();
    rebuild_truetype(ctx, n, &d, fd.as_ref(), &data, &codes, &name, true);
    ctx.fix("embedded missing font (substitute)");
    ctx.report.warnings.retain(|_| true);
    let w = format!(
        "font {name} was not embedded; embedded {} in its place",
        prog.origin
    );
    ctx.warn(w);
}

/// Glyph for a code in an embedded TrueType program (viewer resolution rules).
fn tt_glyph(
    tt: &TtFont,
    cms: &[truetype::CmapSub],
    post: &std::collections::HashMap<String, u16>,
    enc: &SimpleEncoding,
    symbolic: bool,
    has_enc: bool,
    code: u8,
) -> Option<u16> {
    let get = |p: u16, e: u16| cms.iter().find(|c| c.platform == p && c.encoding == e);
    let valid = |g: u16| g != 0 && g < tt.num_glyphs;
    let c31 = get(3, 1).or_else(|| get(3, 10));
    let c30 = get(3, 0);
    let c10 = get(1, 0);
    let name = enc.get(code);
    // "g123" / "glyph123" / "gid123": glyph index written as a name
    if let Some(nm) = name {
        let digits = nm
            .strip_prefix("glyph")
            .or_else(|| nm.strip_prefix("gid"))
            .or_else(|| nm.strip_prefix('g'));
        if let Some(dg) = digits
            && !dg.is_empty()
            && dg.bytes().all(|b| b.is_ascii_digit())
            && post.get(nm).is_none()
            && let Ok(g) = dg.parse::<u16>()
            && valid(g)
        {
            return Some(g);
        }
    }
    if !symbolic || (has_enc && c31.is_some() && c30.is_none()) {
        if let (Some(c), Some(nm)) = (c31, name)
            && let Some(u) = glyph_unicode(nm)
            && let Some(&g) = c.map.get(&u)
            && valid(g)
        {
            return Some(g);
        }
        if let (Some(c), Some(nm)) = (c10, name)
            && let Some(mc) = encoding::mac_roman_code(nm)
            && let Some(&g) = c.map.get(&(mc as u32))
            && valid(g)
        {
            return Some(g);
        }
        if let Some(nm) = name
            && let Some(&g) = post.get(nm)
            && valid(g)
        {
            return Some(g);
        }
    }
    if let Some(c) = c30 {
        for base in [0u32, 0xF000, 0xF100, 0xF200] {
            if let Some(&g) = c.map.get(&(base + code as u32))
                && valid(g)
            {
                return Some(g);
            }
        }
    }
    if let Some(c) = c10
        && let Some(&g) = c.map.get(&(code as u32))
        && valid(g)
    {
        return Some(g);
    }
    if let Some(c) = c31 {
        // symbolic font without (3,0): try unicode via name, then code
        if let Some(u) = name.and_then(glyph_unicode)
            && let Some(&g) = c.map.get(&u)
            && valid(g)
        {
            return Some(g);
        }
        if let Some(&g) = c.map.get(&(code as u32))
            && valid(g)
        {
            return Some(g);
        }
    }
    if let Some(c) = cms.first()
        && let Some(&g) = c.map.get(&(code as u32))
        && valid(g)
    {
        return Some(g);
    }
    if let Some(nm) = name
        && let Some(&g) = post.get(nm)
        && valid(g)
    {
        return Some(g);
    }
    if cms.is_empty() && valid(code as u16) {
        return Some(code as u16);
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn rebuild_truetype(
    ctx: &mut Ctx,
    n: ObjNum,
    d: &Dict,
    fd: Option<&Dict>,
    prog: &[u8],
    codes: &BTreeSet<u8>,
    name: &str,
    substituted: bool,
) {
    let Some(tt) = TtFont::parse(prog) else {
        return;
    };
    let flags = flags_of(fd);
    let symbolic = flags & FLAG_SYMBOLIC != 0 && flags & FLAG_NONSYMBOLIC == 0;
    let std = std14_name(name);
    let std_metrics = std.and_then(std14);
    let builtin: Option<[Option<String>; 256]> = None;
    let enc = simple_encoding(&ctx.doc, d, builtin.as_ref(), symbolic, std);
    let has_enc = d.has("Encoding");
    let tounicode = existing_tounicode(ctx, d);
    let cms = tt.cmaps();
    let post = tt.post_names();
    let ucmap = if substituted { unicode_cmap(&tt) } else { None };
    let widths_known = has_widths(ctx, d);
    // codes to carry: used codes plus every code in the Widths range
    let mut all: BTreeSet<u8> = codes.clone();
    if let (Some(first), Some(w)) = (
        d.get("FirstChar")
            .map(|o| ctx.doc.resolve(o))
            .and_then(|o| o.as_i64()),
        d.get("Widths")
            .map(|o| ctx.doc.resolve(o))
            .and_then(|o| o.as_array()),
    ) {
        for i in 0..w.len() {
            let c = first + i as i64;
            if (0..256).contains(&c) {
                all.insert(c as u8);
            }
        }
    }
    // reverse Unicode cmap of the source program: glyph -> character
    let rev: std::collections::HashMap<u16, u32> = {
        let mut m = std::collections::HashMap::new();
        if let Some(c) = cms
            .iter()
            .find(|c| c.platform == 3 && (c.encoding == 1 || c.encoding == 10))
        {
            for (&u, &g) in &c.map {
                m.entry(g)
                    .and_modify(|x: &mut u32| *x = (*x).min(u))
                    .or_insert(u);
            }
        }
        m
    };
    let mut wants = Vec::new();
    let mut uni: Vec<(u32, usize, String)> = Vec::new();
    let mut missing = 0;
    for &c in &all {
        let text: Option<String> = tounicode
            .as_ref()
            .and_then(|t| t.bf.get(&(c as u32)).cloned())
            .or_else(|| {
                enc.get(c)
                    .and_then(glyph_unicode)
                    .and_then(char::from_u32)
                    .map(|ch| ch.to_string())
            });
        let gid = if substituted {
            let u = text
                .as_ref()
                .and_then(|t| t.chars().next())
                .map(|ch| ch as u32)
                .or_else(|| {
                    if std == Some("Symbol") || std == Some("ZapfDingbats") {
                        None
                    } else if symbolic && !has_enc {
                        Some(c as u32)
                    } else {
                        None
                    }
                });
            u.and_then(|u| ucmap.as_ref().and_then(|m| m.get(&u).copied()))
                .filter(|&g| g != 0)
        } else {
            tt_glyph(&tt, &cms, &post, &enc, symbolic, has_enc, c)
        };
        if gid.is_none() && codes.contains(&c) {
            missing += 1;
        }
        let width = if widths_known {
            pdf_width(ctx, d, fd, c).unwrap_or(0.0)
        } else if let (Some(m), Some(nm)) = (std_metrics, enc.get(c)) {
            std14_width(m, nm).map(|w| w as f64).unwrap_or(0.0)
        } else if let Some(g) = gid {
            tt.width1000(g)
        } else {
            fd.and_then(|f| f.get("MissingWidth"))
                .and_then(|o| ctx.doc.resolve(o).as_f64())
                .unwrap_or(0.0)
        };
        let text = text.or_else(|| {
            gid.and_then(|g| rev.get(&g))
                .and_then(|&u| char::from_u32(u))
                .map(|ch| ch.to_string())
        });
        if let Some(t) = &text {
            uni.push((c as u32, 1, t.clone()));
            ctx.unicode_hints
                .entry(n)
                .or_default()
                .insert(c as u32, t.clone());
        }
        wants.push(Want {
            key: c as u32,
            gid,
            width,
        });
    }
    if missing > 0 {
        ctx.fix("mapped missing glyphs to blank glyphs");
    }
    let Some(rb) = truetype::rebuild(&tt, &wants, substituted, true) else {
        ctx.warn(format!("font {name}: could not rebuild TrueType program"));
        return;
    };
    // font dictionary
    let fdn = descriptor_num(ctx, n);
    let (first, last) = match (wants.first(), wants.last()) {
        (Some(a), Some(b)) => (a.key as i64, b.key as i64),
        _ => (32, 32),
    };
    let mut warr = Vec::new();
    for c in first..=last {
        let w = wants
            .iter()
            .find(|x| x.key == c as u32)
            .map(|x| x.width)
            .unwrap_or(0.0);
        warr.push(if w.fract() == 0.0 {
            Object::Int(w as i64)
        } else {
            Object::Real(w)
        });
    }
    let mut s = Stream::default();
    filters::set_stream_data(&mut s, &rb.font, &[]);
    s.dict.set("Length1", rb.font.len() as i64);
    let ffn = ctx.doc.add(Object::Stream(s));
    let had_tounicode = d.has("ToUnicode");
    {
        let fdict = ctx.doc.get_mut(n).and_then(|o| o.as_dict_mut()).unwrap();
        fdict.set("Subtype", Object::name("TrueType"));
        fdict.set("FirstChar", first);
        fdict.set("LastChar", last);
        fdict.set("Widths", Object::Array(warr));
        fdict.remove("Encoding");
        if !fdict.has("BaseFont") {
            fdict.set("BaseFont", Object::Name(name.as_bytes().to_vec()));
        }
    }
    if !had_tounicode && !uni.is_empty() {
        let tu = cmap::write_tounicode(&uni);
        let mut ts = Stream::default();
        filters::set_stream_data(&mut ts, &tu, &[]);
        let tn = ctx.doc.add(Object::Stream(ts));
        set_key(ctx, n, "ToUnicode", Object::Ref(tn));
    }
    let base = font_name(ctx.doc.get(n).and_then(|o| o.as_dict()).unwrap());
    let upem = tt.upem as f64;
    let head = tt.table(b"head").unwrap_or(&[]);
    let sc = |v: i16| (v as f64 * 1000.0 / upem).round() as i64;
    let bbox: Vec<Object> = (0..4)
        .map(|i| Object::Int(sc(truetype::i16_at(head, 36 + i * 2).unwrap_or(0))))
        .collect();
    let os2 = tt.table(b"OS/2");
    let hhea = tt.table(b"hhea");
    let ascent = os2
        .and_then(|t| truetype::i16_at(t, 68))
        .or_else(|| hhea.and_then(|h| truetype::i16_at(h, 4)))
        .map(sc)
        .unwrap_or(800);
    let descent = os2
        .and_then(|t| truetype::i16_at(t, 70))
        .or_else(|| hhea.and_then(|h| truetype::i16_at(h, 6)))
        .map(sc)
        .unwrap_or(-200);
    let cap = os2
        .filter(|t| t.len() >= 90)
        .and_then(|t| truetype::i16_at(t, 88))
        .map(sc)
        .unwrap_or(700);
    let italic_angle = tt
        .table(b"post")
        .and_then(|p| truetype::u32_at(p, 4))
        .map(|v| (v as i32) as f64 / 65536.0)
        .unwrap_or(0.0);
    let fdd = ctx.doc.get_mut(fdn).and_then(|o| o.as_dict_mut()).unwrap();
    fdd.set("Type", Object::name("FontDescriptor"));
    fdd.set("FontName", Object::Name(base.into_bytes()));
    let mut fl = fdd.get("Flags").and_then(|o| o.as_i64()).unwrap_or(0);
    fl = (fl | FLAG_SYMBOLIC) & !FLAG_NONSYMBOLIC;
    fdd.set("Flags", fl);
    if substituted || !fdd.has("FontBBox") {
        fdd.set("FontBBox", Object::Array(bbox));
    }
    for (k, v) in [("Ascent", ascent), ("Descent", descent), ("CapHeight", cap)] {
        if substituted || !fdd.has(k) {
            fdd.set(k, v);
        }
    }
    if !fdd.has("ItalicAngle") {
        fdd.set("ItalicAngle", Object::Real(italic_angle));
    }
    if !fdd.has("StemV") {
        fdd.set("StemV", 80);
    }
    fdd.remove("FontFile");
    fdd.remove("FontFile3");
    fdd.remove("CharSet");
    fdd.set("FontFile2", Object::Ref(ffn));
    if !substituted {
        ctx.fix("normalised embedded TrueType font");
    }
}

// --------------------------------------------------------------- Type 3

fn fix_type3(ctx: &mut Ctx, n: ObjNum, d: Dict, used: &BTreeSet<Vec<u8>>) {
    let codes = simple_codes(used);
    let enc = resolve_dict_owned(ctx, d.get("Encoding")).unwrap_or_default();
    let mut names: [Option<Vec<u8>>; 256] = std::array::from_fn(|_| None);
    if let Some(diffs) = enc
        .get("Differences")
        .map(|o| ctx.doc.resolve(o).clone())
        .and_then(|o| o.as_array().cloned())
    {
        let mut code = 0i64;
        for o in diffs {
            match ctx.doc.resolve(&o) {
                Object::Int(i) => code = *i,
                Object::Name(nm) => {
                    if (0..256).contains(&code) {
                        names[code as usize] = Some(nm.clone());
                    }
                    code += 1;
                }
                _ => {}
            }
        }
    }
    let cp_obj = d.get("CharProcs").cloned();
    let mut cp = resolve_dict_owned(ctx, cp_obj.as_ref()).unwrap_or_default();
    let mut new_diffs: Vec<(u8, Vec<u8>)> = Vec::new();
    let mut changed = false;
    for c in codes {
        let nm = names[c as usize].clone();
        let present = nm
            .as_ref()
            .is_some_and(|nm| cp.get(std::str::from_utf8(nm).unwrap_or("")).is_some());
        if present {
            continue;
        }
        let nm = nm.unwrap_or_else(|| format!("g{c}").into_bytes());
        if names[c as usize].is_none() {
            new_diffs.push((c, nm.clone()));
        }
        let w = pdf_width(ctx, &d, None, c).unwrap_or(0.0);
        let mut s = Stream::default();
        let body = format!("{} 0 d0\n", crate::lexer_fmt(w));
        filters::set_stream_data(&mut s, body.as_bytes(), &[]);
        let sn = ctx.doc.add(Object::Stream(s));
        cp.set_raw(nm, Object::Ref(sn));
        changed = true;
    }
    if !changed {
        return;
    }
    ctx.fix("added blank Type 3 glyphs for undefined codes");
    match cp_obj {
        Some(Object::Ref(r)) => {
            ctx.doc.objects.insert(r, Object::Dict(cp));
        }
        _ => set_key(ctx, n, "CharProcs", Object::Dict(cp)),
    }
    if !new_diffs.is_empty() {
        let mut enc2 = enc.clone();
        let mut diffs = enc2
            .get("Differences")
            .map(|o| ctx.doc.resolve(o).clone())
            .and_then(|o| o.as_array().cloned())
            .unwrap_or_default();
        for (c, nm) in new_diffs {
            diffs.push(Object::Int(c as i64));
            diffs.push(Object::Name(nm));
        }
        enc2.set("Differences", Object::Array(diffs));
        enc2.set("Type", Object::name("Encoding"));
        match d.get("Encoding") {
            Some(Object::Ref(r)) => {
                ctx.doc.objects.insert(*r, Object::Dict(enc2));
            }
            _ => set_key(ctx, n, "Encoding", Object::Dict(enc2)),
        }
    }
}

// --------------------------------------------------------------- Type 0

fn cid_widths(ctx: &Ctx, desc: &Dict) -> (f64, BTreeMap<u32, f64>) {
    let dw = desc
        .get("DW")
        .and_then(|o| ctx.doc.resolve(o).as_f64())
        .unwrap_or(1000.0);
    let mut m = BTreeMap::new();
    if let Some(Object::Array(w)) = desc.get("W").map(|o| ctx.doc.resolve(o).clone()) {
        let mut i = 0;
        while i < w.len() {
            let first = ctx.doc.resolve(&w[i]).as_i64().unwrap_or(0);
            match w.get(i + 1).map(|o| ctx.doc.resolve(o).clone()) {
                Some(Object::Array(list)) => {
                    for (k, x) in list.iter().enumerate() {
                        if let Some(v) = ctx.doc.resolve(x).as_f64() {
                            m.insert((first + k as i64).max(0) as u32, v);
                        }
                    }
                    i += 2;
                }
                Some(o) => {
                    let last = o.as_i64().unwrap_or(first);
                    let v = w
                        .get(i + 2)
                        .and_then(|x| ctx.doc.resolve(x).as_f64())
                        .unwrap_or(dw);
                    if last >= first && last - first < 70000 {
                        for c in first..=last {
                            m.insert(c.max(0) as u32, v);
                        }
                    }
                    i += 3;
                }
                None => break,
            }
        }
    }
    (dw, m)
}

fn fix_type0(ctx: &mut Ctx, n: ObjNum, d: Dict, used: &BTreeSet<Vec<u8>>) {
    let name = font_name(&d);
    let desc_obj = d
        .get("DescendantFonts")
        .map(|o| ctx.doc.resolve(o).clone())
        .and_then(|o| o.as_array().and_then(|a| a.first().cloned()));
    let desc_num = match desc_obj {
        Some(Object::Ref(r)) => r,
        Some(Object::Dict(dd)) => {
            let r = ctx.doc.add(Object::Dict(dd));
            set_key(
                ctx,
                n,
                "DescendantFonts",
                Object::Array(vec![Object::Ref(r)]),
            );
            r
        }
        _ => {
            ctx.warn(format!("font {name}: Type 0 font without descendant"));
            return;
        }
    };
    if !matches!(
        ctx.doc
            .get(n)
            .and_then(|o| o.as_dict())
            .and_then(|x| x.get("DescendantFonts")),
        Some(Object::Array(_))
    ) {
        set_key(
            ctx,
            n,
            "DescendantFonts",
            Object::Array(vec![Object::Ref(desc_num)]),
        );
    }
    let Some(desc) = ctx.doc.get(desc_num).and_then(|o| o.as_dict()).cloned() else {
        return;
    };
    // CMap
    let cmap = match d.get("Encoding").map(|o| ctx.doc.resolve(o).clone()) {
        Some(Object::Name(nm)) if nm.starts_with(b"Identity") => CMap::identity(),
        Some(Object::Stream(s)) => filters::decode_full(&s)
            .map(|b| CMap::parse(&b))
            .unwrap_or_else(CMap::identity),
        Some(Object::Name(_)) => {
            // predefined CMap other than Identity: codes are split, CIDs unknown
            let mut c = CMap::identity();
            c.identity = false;
            c.cid_ranges.clear();
            c
        }
        _ => CMap::identity(),
    };
    let mut cids: BTreeSet<u32> = BTreeSet::new();
    let mut cid_text: BTreeMap<u32, String> = BTreeMap::new();
    let tounicode = existing_tounicode(ctx, &d);
    let (dw0, wmap0) = cid_widths(ctx, &desc);
    let mut drop = crate::textfix::DropSet {
        codes: Default::default(),
        cmap: Some(cmap.clone()),
    };
    for s in used {
        for (code, nb) in cmap.codes(s) {
            if cmap.cid(code, nb) == Some(0) {
                // CID 0 is .notdef by definition: the character must go
                drop.codes
                    .insert((code, nb), wmap0.get(&0).copied().unwrap_or(dw0));
                continue;
            }
            if let Some(cid) = cmap.cid(code, nb) {
                cids.insert(cid);
                if let Some(t) = tounicode.as_ref().and_then(|t| t.bf.get(&code)) {
                    cid_text.insert(cid, t.clone());
                }
            }
        }
    }
    if !drop.codes.is_empty() {
        ctx.drops.insert(n, drop);
    }
    // CIDSystemInfo must agree with the CMap (unless Identity)
    let cmap_ro: Option<(Vec<u8>, Vec<u8>)> =
        match d.get("Encoding").map(|o| ctx.doc.resolve(o).clone()) {
            Some(Object::Stream(s)) => s
                .dict
                .get("CIDSystemInfo")
                .and_then(|o| ctx.doc.resolve_dict(o))
                .and_then(|c| {
                    Some((
                        c.get("Registry")?.as_string()?.to_vec(),
                        c.get("Ordering")?.as_string()?.to_vec(),
                    ))
                }),
            Some(Object::Name(nm)) if !nm.starts_with(b"Identity") => {
                let s = String::from_utf8_lossy(&nm).into_owned();
                let ord = if s.starts_with("UniJIS")
                    || s.contains("RKSJ")
                    || s.starts_with("90")
                    || s.starts_with("83pv")
                    || s.starts_with("Add")
                    || s.starts_with("EUC")
                    || s.starts_with("Ext")
                    || s == "H"
                    || s == "V"
                {
                    "Japan1"
                } else if s.starts_with("UniGB") || s.starts_with("GB") {
                    "GB1"
                } else if s.starts_with("UniCNS")
                    || s.starts_with("B5")
                    || s.starts_with("ETen")
                    || s.starts_with("HKscs")
                    || s.starts_with("CNS")
                {
                    "CNS1"
                } else if s.starts_with("UniKS") || s.starts_with("KSC") {
                    "Korea1"
                } else {
                    ""
                };
                if ord.is_empty() {
                    None
                } else {
                    Some((b"Adobe".to_vec(), ord.as_bytes().to_vec()))
                }
            }
            _ => None,
        };
    if let Some((reg, ord)) = cmap_ro {
        let cur = desc
            .get("CIDSystemInfo")
            .and_then(|o| ctx.doc.resolve_dict(o))
            .cloned()
            .unwrap_or_default();
        let same = cur.get("Registry").and_then(|o| o.as_string()) == Some(&reg[..])
            && cur.get("Ordering").and_then(|o| o.as_string()) == Some(&ord[..]);
        if !same {
            let sup = cur.get("Supplement").and_then(|o| o.as_i64()).unwrap_or(0);
            set_key(
                ctx,
                desc_num,
                "CIDSystemInfo",
                Object::Dict(
                    crate::dict! { "Registry" => Object::String(reg), "Ordering" => Object::String(ord), "Supplement" => sup },
                ),
            );
            ctx.fix("matched CIDSystemInfo to the CMap");
        }
    }
    let fdn = descriptor_num(ctx, desc_num);
    if ctx.opts.part != 1 && remove_key(ctx, fdn, "CIDSet") {
        ctx.fix("removed CIDSet");
    }
    let fd = ctx
        .doc
        .get(fdn)
        .and_then(|o| o.as_dict())
        .cloned()
        .unwrap_or_default();
    let sub = desc.name("Subtype").unwrap_or(b"").to_vec();
    let (dw, wmap) = cid_widths(ctx, &desc);
    let width_of = |cid: u32| wmap.get(&cid).copied().unwrap_or(dw);
    if sub == b"CIDFontType2" {
        if !desc.has("CIDToGIDMap") {
            set_key(ctx, desc_num, "CIDToGIDMap", Object::name("Identity"));
            ctx.fix("added CIDToGIDMap Identity");
        }
        let c2g: Option<Vec<u8>> = match desc.get("CIDToGIDMap").map(|o| ctx.doc.resolve(o).clone())
        {
            Some(Object::Stream(s)) => filters::decode_full(&s),
            _ => None,
        };
        let gid_of = |cid: u32| -> u16 {
            match &c2g {
                Some(m) => truetype::u16_at(m, cid as usize * 2).unwrap_or(0),
                None => cid.min(65535) as u16,
            }
        };
        let prog = stream_bytes(ctx, fd.get("FontFile2"));
        let parsed = prog
            .as_deref()
            .and_then(TtFont::parse)
            .filter(|t| t.has_glyf());
        if let Some(tt) = parsed {
            // check widths and missing glyphs for used CIDs
            let mut bad = false;
            for &cid in &cids {
                let g = gid_of(cid);
                if g == 0 || g >= tt.num_glyphs || (tt.width1000(g) - width_of(cid)).abs() > 1.0 {
                    bad = true;
                    break;
                }
            }
            if !bad {
                return;
            }
            let wants: Vec<Want> = cids
                .iter()
                .map(|&cid| {
                    let g = gid_of(cid);
                    Want {
                        key: cid,
                        gid: if g != 0 && g < tt.num_glyphs {
                            Some(g)
                        } else {
                            None
                        },
                        width: width_of(cid),
                    }
                })
                .collect();
            let Some(rb) = truetype::rebuild(&tt, &wants, false, false) else {
                return;
            };
            let maxcid = cids.iter().copied().max().unwrap_or(0).max(match &c2g {
                Some(m) => (m.len() / 2) as u32,
                None => tt.num_glyphs as u32,
            });
            let mut map = Vec::with_capacity((maxcid as usize + 1) * 2);
            for cid in 0..=maxcid {
                map.extend_from_slice(
                    &gid_of(cid)
                        .min(tt.num_glyphs.saturating_sub(1))
                        .to_be_bytes(),
                );
            }
            for (cid, g) in &rb.map {
                let i = *cid as usize * 2;
                if i + 2 <= map.len() {
                    map[i..i + 2].copy_from_slice(&g.to_be_bytes());
                }
            }
            write_cid_font(ctx, desc_num, fdn, &rb.font, &map, &name);
            ctx.fix("normalised embedded CID TrueType font");
        } else {
            embed_cid_substitute(ctx, n, desc_num, fdn, &name, &cids, &cid_text, &width_of);
        }
    } else if sub == b"CIDFontType0" {
        if fd.has("FontFile3") {
            cff::fix_cid_cff(ctx, desc_num, fdn, &cids, &width_of);
        } else if fd.has("FontFile2") || fd.has("FontFile") {
            // mislabelled: leave
        } else {
            embed_cid_substitute(ctx, n, desc_num, fdn, &name, &cids, &cid_text, &width_of);
        }
    }
}

fn write_cid_font(
    ctx: &mut Ctx,
    desc_num: ObjNum,
    fdn: ObjNum,
    font: &[u8],
    map: &[u8],
    name: &str,
) {
    let mut s = Stream::default();
    filters::set_stream_data(&mut s, font, &[]);
    s.dict.set("Length1", font.len() as i64);
    let ffn = ctx.doc.add(Object::Stream(s));
    let mut ms = Stream::default();
    filters::set_stream_data(&mut ms, map, &[]);
    let mn = ctx.doc.add(Object::Stream(ms));
    set_key(ctx, desc_num, "Subtype", Object::name("CIDFontType2"));
    set_key(ctx, desc_num, "CIDToGIDMap", Object::Ref(mn));
    if let Some(fdd) = ctx.doc.get_mut(fdn).and_then(|o| o.as_dict_mut()) {
        fdd.set("Type", Object::name("FontDescriptor"));
        if !fdd.has("FontName") {
            fdd.set("FontName", Object::Name(name.as_bytes().to_vec()));
        }
        fdd.remove("FontFile");
        fdd.remove("FontFile3");
        fdd.remove("CIDSet");
        fdd.set("FontFile2", Object::Ref(ffn));
        for (k, v) in [
            ("Flags", 4i64),
            ("ItalicAngle", 0),
            ("Ascent", 800),
            ("Descent", -200),
            ("CapHeight", 700),
            ("StemV", 80),
        ] {
            if !fdd.has(k) {
                fdd.set(k, v);
            }
        }
        if !fdd.has("FontBBox") {
            fdd.set(
                "FontBBox",
                vec![
                    Object::Int(0),
                    Object::Int(-200),
                    Object::Int(1000),
                    Object::Int(800),
                ],
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn embed_cid_substitute(
    ctx: &mut Ctx,
    _font: ObjNum,
    desc_num: ObjNum,
    fdn: ObjNum,
    name: &str,
    cids: &BTreeSet<u32>,
    cid_text: &BTreeMap<u32, String>,
    width_of: &dyn Fn(u32) -> f64,
) {
    let fd = ctx
        .doc
        .get(fdn)
        .and_then(|o| o.as_dict())
        .cloned()
        .unwrap_or_default();
    let flags = flags_of(Some(&fd));
    let Some(prog) = substitute(ctx, name, flags) else {
        ctx.warn(format!(
            "font {name}: CID font not embedded and no substitute"
        ));
        return;
    };
    let Some(tt) = prog.tt() else { return };
    let ucm = unicode_cmap(&tt).unwrap_or_default();
    let mut missing = 0;
    let wants: Vec<Want> = cids
        .iter()
        .map(|&cid| {
            let g = cid_text
                .get(&cid)
                .and_then(|t| t.chars().next())
                .and_then(|ch| ucm.get(&(ch as u32)).copied());
            if g.is_none() {
                missing += 1;
            }
            Want {
                key: cid,
                gid: g,
                width: width_of(cid),
            }
        })
        .collect();
    if missing > 0 && cid_text.is_empty() {
        ctx.warn(format!(
            "font {name}: CID font not embedded and has no ToUnicode map; glyphs left blank"
        ));
    }
    let Some(rb) = truetype::rebuild(&tt, &wants, true, false) else {
        return;
    };
    let maxcid = cids.iter().copied().max().unwrap_or(0);
    let mut map = vec![0u8; (maxcid as usize + 1) * 2];
    for (cid, g) in &rb.map {
        let i = *cid as usize * 2;
        map[i..i + 2].copy_from_slice(&g.to_be_bytes());
    }
    write_cid_font(ctx, desc_num, fdn, &rb.font, &map, name);
    ctx.fix("embedded missing CID font (substitute)");
    ctx.warn(format!(
        "font {name} was not embedded; embedded {} in its place",
        prog.origin
    ));
}

/// Used by Type1/CFF code paths: does any used code fall outside the glyph set?
pub fn used_set(used: &BTreeSet<Vec<u8>>) -> HashSet<u8> {
    used.iter().flat_map(|s| s.iter().copied()).collect()
}

/// PDF/A-1 needs CharSet (Type 1 subsets) and CIDSet (CID subsets) that
/// describe the final font programs exactly.
fn finalize_part1(ctx: &mut Ctx) {
    let fonts: Vec<ObjNum> = ctx
        .doc
        .objects
        .iter()
        .filter(|(_, o)| {
            o.as_dict()
                .is_some_and(|d| d.is_type("Font") && d.has("FontDescriptor"))
        })
        .map(|(k, _)| *k)
        .collect();
    for n in fonts {
        let Some(d) = ctx.doc.get(n).and_then(|o| o.as_dict()).cloned() else {
            continue;
        };
        let Some(Object::Ref(fdn)) = d.get("FontDescriptor").cloned() else {
            continue;
        };
        let Some(fd) = ctx.doc.get(fdn).and_then(|o| o.as_dict()).cloned() else {
            continue;
        };
        let sub = d.name("Subtype").unwrap_or(b"").to_vec();
        match sub.as_slice() {
            b"Type1" | b"MMType1" => {
                let names: Option<Vec<String>> =
                    if let Some(p) = stream_bytes(ctx, fd.get("FontFile")) {
                        let l1 = fd
                            .get("FontFile")
                            .and_then(|o| ctx.doc.resolve(o).as_stream())
                            .and_then(|s| s.dict.get("Length1"))
                            .and_then(|o| o.as_i64())
                            .map(|v| v as usize);
                        type1::Type1::parse(&p, l1)
                            .map(|t| t.glyph_names().into_iter().map(|s| s.to_string()).collect())
                    } else if let Some(p) = stream_bytes(ctx, fd.get("FontFile3")) {
                        cff::Cff::parse(&p).filter(|c| !c.is_cid()).map(|c| {
                            (0..c.charset.len())
                                .map(|g| c.sid_name(c.charset[g]))
                                .collect()
                        })
                    } else {
                        None
                    };
                if let Some(names) = names {
                    let cs: String = names
                        .iter()
                        .filter(|g| *g != ".notdef")
                        .map(|g| format!("/{g}"))
                        .collect();
                    set_key(ctx, fdn, "CharSet", Object::String(cs.into_bytes()));
                }
            }
            b"CIDFontType2" | b"CIDFontType0" => {
                let mut present: Vec<u32> = Vec::new();
                if sub == b"CIDFontType2" {
                    if let Some(tt) = stream_bytes(ctx, fd.get("FontFile2"))
                        .as_deref()
                        .and_then(TtFont::parse)
                        .map(|t| t.num_glyphs)
                    {
                        match d.get("CIDToGIDMap").map(|o| ctx.doc.resolve(o).clone()) {
                            Some(Object::Stream(s)) => {
                                if let Some(m) = filters::decode_full(&s) {
                                    for (cid, ch) in m.chunks(2).enumerate() {
                                        if ch.len() == 2
                                            && (u16::from_be_bytes([ch[0], ch[1]]) < tt)
                                            && (cid == 0 || u16::from_be_bytes([ch[0], ch[1]]) != 0)
                                        {
                                            present.push(cid as u32);
                                        }
                                    }
                                }
                            }
                            _ => present.extend(0..tt as u32),
                        }
                    }
                } else if let Some(p) = stream_bytes(ctx, fd.get("FontFile3")) {
                    let data = if fd
                        .get("FontFile3")
                        .and_then(|o| ctx.doc.resolve(o).as_stream())
                        .and_then(|s| s.dict.name("Subtype"))
                        == Some(b"OpenType")
                    {
                        TtFont::parse(&p)
                            .and_then(|t| t.table(b"CFF ").map(|c| c.to_vec()))
                            .unwrap_or_default()
                    } else {
                        p
                    };
                    if let Some(c) = cff::Cff::parse(&data) {
                        if c.is_cid() {
                            present.push(0);
                            present.extend(c.charset.iter().skip(1).map(|&x| x as u32));
                        } else {
                            present.extend(0..c.charstrings.len() as u32);
                        }
                    }
                }
                if present.is_empty() {
                    continue;
                }
                let max = *present.iter().max().unwrap() as usize;
                let mut bits = vec![0u8; max / 8 + 1];
                for c in present {
                    bits[c as usize / 8] |= 0x80 >> (c % 8);
                }
                let mut s = Stream::default();
                filters::set_stream_data(&mut s, &bits, &[]);
                let sn = ctx.doc.add(Object::Stream(s));
                set_key(ctx, fdn, "CIDSet", Object::Ref(sn));
            }
            _ => {}
        }
    }
}
