//! The PDF/A conversion pipeline.

use crate::content::{self, Op};
use crate::document::{Document, LoadError};
use crate::filters;
use crate::icc;
use crate::object::{Dict, ObjNum, Object, Stream};
use crate::xmp::{self, Meta, PdfDate};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug)]
pub struct Options {
    /// PDF/A part: 1, 2 or 3.
    pub part: u8,
    /// Conformance level: 'B' or 'U'.
    pub conformance: char,
    /// Extra directories searched for fonts that are not embedded.
    pub font_dirs: Vec<std::path::PathBuf>,
    /// Use the system font directories as well.
    pub system_fonts: bool,
    /// Producer string appended to the Producer entry.
    pub producer: String,
    /// Password for encrypted input (user or owner).
    pub password: String,
    /// Files to attach (PDF/A-3 only).
    pub attachments: Vec<crate::attach::Attachment>,
    /// Set when one attachment is a Factur-X / ZUGFeRD invoice.
    pub facturx: Option<crate::attach::FacturX>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            part: 2,
            conformance: 'B',
            font_dirs: Vec::new(),
            system_fonts: true,
            producer: format!("Aspic {}", env!("CARGO_PKG_VERSION")),
            password: String::new(),
            attachments: Vec::new(),
            facturx: None,
        }
    }
}

#[derive(Default, Debug, Clone)]
pub struct Report {
    pub fixes: BTreeMap<String, usize>,
    pub warnings: Vec<String>,
    pub pages: usize,
    pub was_encrypted: bool,
    pub repaired: bool,
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

impl Report {
    pub fn to_json(&self) -> String {
        let fixes: Vec<String> = self
            .fixes
            .iter()
            .map(|(k, v)| format!("{}: {v}", json_str(k)))
            .collect();
        let warns: Vec<String> = self.warnings.iter().map(|w| json_str(w)).collect();
        format!(
            "{{\"pages\": {}, \"encrypted\": {}, \"repaired\": {}, \"fixes\": {{{}}}, \"warnings\": [{}]}}",
            self.pages,
            self.was_encrypted,
            self.repaired,
            fixes.join(", "),
            warns.join(", ")
        )
    }
}

#[derive(Debug)]
pub enum ConvertError {
    Load(LoadError),
}

impl std::fmt::Display for ConvertError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConvertError::Load(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ConvertError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ConvertError::Load(e) => Some(e),
        }
    }
}

/// Colour model of the output intent.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum OutSpace {
    Rgb,
    Cmyk,
    Gray,
}

/// A content stream and the resources it runs with.
#[derive(Clone, Debug)]
pub struct ContentCtx {
    /// Object number of the stream (page contents may be several).
    pub streams: Vec<ObjNum>,
    pub resources: Option<Object>,
    pub kind: CtxKind,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CtxKind {
    Page,
    Form,
    Pattern,
    Type3,
    Annot,
}

pub struct Ctx {
    pub doc: Document,
    pub opts: Options,
    pub report: Report,
    pub out_space: OutSpace,
    pub icc_rgb: Option<ObjNum>,
    pub icc_cmyk: Option<ObjNum>,
    pub icc_gray: Option<ObjNum>,
    /// Device colour spaces seen anywhere.
    pub used_rgb: bool,
    pub used_cmyk: bool,
    /// Codes shown per font object (raw string bytes).
    pub font_usage: HashMap<ObjNum, HashSet<Vec<u8>>>,
    /// All resource dictionaries met while walking content (by object number
    /// or synthetic id for direct dicts that were made indirect).
    pub resource_dicts: Vec<ObjNum>,
    /// Font descriptors already owned by a font (shared ones get cloned).
    pub claimed_descriptors: HashSet<ObjNum>,
    /// Every content stream walked, with its resources.
    pub content_streams: Vec<(ObjNum, Option<Object>)>,
    /// Character codes to remove per font (they would show .notdef).
    pub drops: HashMap<ObjNum, crate::textfix::DropSet>,
    /// Unicode derived per font and code while rebuilding fonts.
    pub unicode_hints: HashMap<ObjNum, HashMap<u32, String>>,
}

impl Ctx {
    pub fn fix(&mut self, what: &str) {
        *self.report.fixes.entry(what.to_string()).or_insert(0) += 1;
    }
    pub fn warn(&mut self, w: String) {
        if !self.report.warnings.contains(&w) {
            self.report.warnings.push(w);
        }
    }
}

pub fn convert(input: &[u8], opts: &Options) -> Result<(Vec<u8>, Report), ConvertError> {
    crate::fonts::truetype::SINGLE_CMAP.with(|c| c.set(opts.part == 1));
    crate::writer::REAL_LIMIT.with(|c| c.set(if opts.part == 1 { 32767.0 } else { 3.4e38 }));
    let doc = Document::load_with_password(input, &opts.password).map_err(ConvertError::Load)?;
    let mut ctx = Ctx {
        report: Report {
            was_encrypted: doc.was_encrypted,
            repaired: doc.repaired,
            ..Default::default()
        },
        doc,
        opts: opts.clone(),
        out_space: OutSpace::Rgb,
        icc_rgb: None,
        icc_cmyk: None,
        icc_gray: None,
        used_rgb: false,
        used_cmyk: false,
        font_usage: HashMap::new(),
        resource_dicts: Vec::new(),
        claimed_descriptors: HashSet::new(),
        content_streams: Vec::new(),
        drops: HashMap::new(),
        unicode_hints: HashMap::new(),
    };
    for w in ctx.doc.warnings.clone() {
        ctx.warn(w);
    }
    if ctx.report.was_encrypted {
        ctx.fix("decrypted");
    }
    ctx.doc.normalize_page_tree();
    ctx.report.pages = ctx.doc.pages().len();
    make_resources_indirect(&mut ctx);
    fix_catalog(&mut ctx);
    fix_objects(&mut ctx);
    fix_pages_and_annots(&mut ctx);
    walk_content(&mut ctx);
    crate::fonts::fix_fonts(&mut ctx);
    crate::textfix::drop_codes(&mut ctx);
    fix_colour(&mut ctx);
    let atts = ctx.opts.attachments.clone();
    crate::attach::fix_embedded_files(&mut ctx, &atts);
    fix_metadata(&mut ctx);
    let version = if ctx.opts.part == 1 { "1.4" } else { "1.7" };
    let out = crate::writer::write(&ctx.doc, version);
    Ok((out, ctx.report))
}

/// Page and form resources that are direct dicts become indirect objects so
/// they can be shared and patched in one place.
fn make_resources_indirect(ctx: &mut Ctx) {
    let nums: Vec<ObjNum> = ctx.doc.objects.keys().copied().collect();
    for n in nums {
        let res = match ctx
            .doc
            .get(n)
            .and_then(|o| o.as_dict())
            .and_then(|d| d.get("Resources"))
        {
            Some(Object::Dict(r)) => r.clone(),
            _ => continue,
        };
        let r = ctx.doc.add(Object::Dict(res));
        if let Some(d) = ctx.doc.get_mut(n).and_then(|o| o.as_dict_mut()) {
            d.set("Resources", Object::Ref(r));
        }
    }
    // direct font dictionaries inside Font resource dicts become indirect
    let nums: Vec<ObjNum> = ctx.doc.objects.keys().copied().collect();
    for n in nums {
        let font_entry = ctx
            .doc
            .get(n)
            .and_then(|o| o.as_dict())
            .filter(|d| !d.has("Type") || d.has("Font"))
            .and_then(|d| d.get("Font"))
            .cloned();
        let (fnum, mut fd) = match font_entry {
            Some(Object::Ref(r)) => match ctx.doc.get(r).and_then(|o| o.as_dict()) {
                Some(d) => (Some(r), d.clone()),
                None => continue,
            },
            Some(Object::Dict(d)) => (None, d),
            _ => continue,
        };
        let mut changed = false;
        for i in 0..fd.0.len() {
            if let Object::Dict(f) = &fd.0[i].1
                && (f.has("Subtype") || f.has("BaseFont"))
            {
                let r = ctx.doc.add(Object::Dict(f.clone()));
                fd.0[i].1 = Object::Ref(r);
                changed = true;
            }
        }
        if changed {
            match fnum {
                Some(r) => {
                    ctx.doc.objects.insert(r, Object::Dict(fd));
                }
                None => {
                    if let Some(d) = ctx.doc.get_mut(n).and_then(|o| o.as_dict_mut()) {
                        d.set("Font", fd);
                    }
                }
            }
        }
    }
}

const FORBIDDEN_ACTIONS_2: &[&[u8]] = &[
    b"Launch",
    b"Sound",
    b"Movie",
    b"ResetForm",
    b"ImportData",
    b"Hide",
    b"SetOCGState",
    b"Rendition",
    b"Trans",
    b"GoTo3DView",
    b"JavaScript",
    b"RichMediaExecute",
];
const ALLOWED_ACTIONS: &[&[u8]] = &[
    b"GoTo",
    b"GoToR",
    b"GoToE",
    b"Thread",
    b"URI",
    b"Named",
    b"SubmitForm",
];

fn action_allowed(doc: &Document, a: &Object, part: u8) -> bool {
    let Some(d) = doc.resolve_dict(a) else {
        return true;
    };
    let Some(s) = d.name("S") else { return true };
    if FORBIDDEN_ACTIONS_2.contains(&s) {
        return false;
    }
    if !ALLOWED_ACTIONS.contains(&s) {
        return false;
    }
    if part == 1 && s == b"GoToE" {
        return false;
    }
    if s == b"Named" {
        let n = d.name("N").unwrap_or(b"");
        return matches!(n, b"NextPage" | b"PrevPage" | b"FirstPage" | b"LastPage");
    }
    true
}

/// Clean an action chain: returns None if the action itself must go; prunes
/// forbidden actions from Next.
fn clean_action(ctx: &mut Ctx, a: &Object) -> Option<Object> {
    if !action_allowed(&ctx.doc, a, ctx.opts.part) {
        ctx.fix("removed forbidden action");
        return None;
    }
    if let Object::Ref(r) = a {
        let next = ctx
            .doc
            .get(*r)
            .and_then(|o| o.as_dict())
            .and_then(|d| d.get("Next"))
            .cloned();
        if let Some(next) = next {
            let cleaned = match &next {
                Object::Array(arr) => {
                    let kept: Vec<Object> =
                        arr.iter().filter_map(|x| clean_action(ctx, x)).collect();
                    if kept.is_empty() {
                        None
                    } else {
                        Some(Object::Array(kept))
                    }
                }
                o => clean_action(ctx, o),
            };
            if let Some(d) = ctx.doc.get_mut(*r).and_then(|o| o.as_dict_mut()) {
                match cleaned {
                    Some(c) => d.set("Next", c),
                    None => {
                        d.remove("Next");
                    }
                }
            }
        }
    }
    Some(a.clone())
}

fn fix_catalog(ctx: &mut Ctx) {
    let part = ctx.opts.part;
    let cat_num = ctx.doc.catalog_num().unwrap();
    let mut cat = ctx.doc.catalog().clone();
    for k in [
        "AA",
        "NeedsRendering",
        "Version",
        "Requirements",
        "AlternatePresentations",
        "Threads",
    ] {
        if k == "Threads" {
            continue;
        }
        if cat.remove(k).is_some() {
            ctx.fix(&format!("removed catalog {k}"));
        }
    }
    if part == 1 && cat.remove("OCProperties").is_some() {
        ctx.fix("removed optional content (PDF/A-1)");
    }
    if let Some(oa) = cat.get("OpenAction").cloned() {
        let is_action = ctx.doc.resolve_dict(&oa).is_some_and(|d| d.has("S"));
        if is_action && clean_action(ctx, &oa).is_none() {
            cat.remove("OpenAction");
        }
    }
    // Names tree: drop JavaScript; handle embedded files
    if let Some(names_obj) = cat.get("Names").cloned()
        && let Some(mut names) = ctx.doc.resolve_dict(&names_obj).cloned()
    {
        if names.remove("JavaScript").is_some() {
            ctx.fix("removed document JavaScript");
        }
        if part != 3 && names.remove("EmbeddedFiles").is_some() {
            ctx.fix("removed embedded files (not allowed in this PDF/A part)");
            ctx.warn("embedded files were removed; use --part 3 to keep them".into());
        }
        for k in ["AlternatePresentations", "Renditions"] {
            if names.remove(k).is_some() {
                ctx.fix(&format!("removed Names {k}"));
            }
        }
        match names_obj {
            Object::Ref(r) => {
                ctx.doc.objects.insert(r, Object::Dict(names));
            }
            _ => cat.set("Names", names),
        }
    }
    if let Some(perms) = cat.get("Perms").cloned()
        && let Some(mut p) = ctx.doc.resolve_dict(&perms).cloned()
    {
        let before = p.len();
        p.0.retain(|(k, _)| k == b"DocMDP" || k == b"UR3");
        if p.len() != before {
            ctx.fix("pruned Perms");
        }
        if p.is_empty() {
            cat.remove("Perms");
        } else {
            cat.set("Perms", p);
        }
    }
    // Interactive form
    if let Some(af) = cat.get("AcroForm").cloned()
        && let Some(mut f) = ctx.doc.resolve_dict(&af).cloned()
    {
        if f.remove("XFA").is_some() {
            ctx.fix("removed XFA form");
        }
        if f.get("NeedAppearances").and_then(|o| o.as_bool()) == Some(true) {
            f.remove("NeedAppearances");
            ctx.fix("cleared NeedAppearances");
        } else {
            f.remove("NeedAppearances");
        }
        match af {
            Object::Ref(r) => {
                ctx.doc.objects.insert(r, Object::Dict(f));
            }
            _ => cat.set("AcroForm", f),
        }
    }
    ctx.doc.objects.insert(cat_num, Object::Dict(cat));
    fix_optional_content(ctx);
    fix_outlines(ctx);
}

fn fix_optional_content(ctx: &mut Ctx) {
    let Some(ocp_obj) = ctx.doc.catalog().get("OCProperties").cloned() else {
        return;
    };
    let Some(mut ocp) = ctx.doc.resolve_dict(&ocp_obj).cloned() else {
        return;
    };
    let ocgs: Vec<Object> = ocp
        .get("OCGs")
        .map(|o| ctx.doc.resolve(o).clone())
        .and_then(|o| o.as_array().cloned())
        .unwrap_or_default();
    // every OCG needs a Name
    for (i, g) in ocgs.iter().enumerate() {
        if let Object::Ref(r) = g
            && let Some(d) = ctx.doc.get_mut(*r).and_then(|o| o.as_dict_mut())
            && !matches!(d.get("Name"), Some(Object::String(_)))
        {
            d.set(
                "Name",
                Object::String(format!("Layer {}", i + 1).into_bytes()),
            );
        }
    }
    let mut names = HashSet::new();
    let mut fix_cfg = |cfg: &mut Dict, idx: usize, ctx: &mut Ctx| {
        let nm = match cfg.get("Name") {
            Some(Object::String(s)) if !s.is_empty() => s.clone(),
            _ => format!("Config {}", idx + 1).into_bytes(),
        };
        let mut nm2 = nm.clone();
        let mut k = 2;
        while !names.insert(nm2.clone()) {
            nm2 = [nm.clone(), format!(" {k}").into_bytes()].concat();
            k += 1;
        }
        if cfg.get("Name") != Some(&Object::String(nm2.clone())) {
            ctx.fix("named optional content configuration");
        }
        cfg.set("Name", Object::String(nm2));
        if cfg.remove("AS").is_some() {
            ctx.fix("removed optional content AS");
        }
        // Order must reference all OCGs
        let mut order: Vec<Object> = cfg
            .get("Order")
            .and_then(|o| o.as_array())
            .cloned()
            .unwrap_or_default();
        let mut present = HashSet::new();
        fn collect(o: &Object, set: &mut HashSet<ObjNum>) {
            match o {
                Object::Ref(r) => {
                    set.insert(*r);
                }
                Object::Array(a) => a.iter().for_each(|x| collect(x, set)),
                _ => {}
            }
        }
        for o in &order {
            collect(o, &mut present);
        }
        let mut added = false;
        for g in &ocgs {
            if let Object::Ref(r) = g
                && !present.contains(r)
            {
                order.push(g.clone());
                added = true;
            }
        }
        if added {
            ctx.fix("completed optional content Order");
        }
        cfg.set("Order", Object::Array(order));
    };
    let mut d = ocp
        .get("D")
        .map(|o| ctx.doc.resolve(o).clone())
        .and_then(|o| o.as_dict().cloned())
        .unwrap_or_default();
    fix_cfg(&mut d, 0, ctx);
    ocp.set("D", d);
    if let Some(cfgs) = ocp
        .get("Configs")
        .map(|o| ctx.doc.resolve(o).clone())
        .and_then(|o| o.as_array().cloned())
    {
        let mut out = Vec::new();
        for (i, c) in cfgs.iter().enumerate() {
            if let Some(mut cd) = ctx.doc.resolve_dict(c).cloned() {
                fix_cfg(&mut cd, i + 1, ctx);
                out.push(Object::Dict(cd));
            }
        }
        ocp.set("Configs", Object::Array(out));
    }
    match ocp_obj {
        Object::Ref(r) => {
            ctx.doc.objects.insert(r, Object::Dict(ocp));
        }
        _ => ctx.doc.catalog_mut().set("OCProperties", ocp),
    }
}

fn fix_outlines(ctx: &mut Ctx) {
    let Some(Object::Ref(root)) = ctx.doc.catalog().get("Outlines").cloned() else {
        return;
    };
    let mut stack = vec![root];
    let mut seen = HashSet::new();
    while let Some(n) = stack.pop() {
        if !seen.insert(n) || seen.len() > 100_000 {
            continue;
        }
        let Some(d) = ctx.doc.get(n).and_then(|o| o.as_dict()).cloned() else {
            continue;
        };
        if let Some(a) = d.get("A")
            && clean_action(ctx, a).is_none()
            && let Some(dm) = ctx.doc.get_mut(n).and_then(|o| o.as_dict_mut())
        {
            dm.remove("A");
        }
        for k in ["First", "Next"] {
            if let Some(Object::Ref(r)) = d.get(k) {
                stack.push(*r);
            }
        }
    }
}

const BLEND_MODES: &[&[u8]] = &[
    b"Normal",
    b"Compatible",
    b"Multiply",
    b"Screen",
    b"Overlay",
    b"Darken",
    b"Lighten",
    b"ColorDodge",
    b"ColorBurn",
    b"HardLight",
    b"SoftLight",
    b"Difference",
    b"Exclusion",
    b"Hue",
    b"Saturation",
    b"Color",
    b"Luminosity",
];

pub fn fix_extgstate(ctx: &mut Ctx, g: &mut Dict) {
    if g.remove("TR").is_some() {
        ctx.fix("removed transfer function");
    }
    if let Some(tr2) = g.get("TR2")
        && tr2.as_name() != Some(b"Default")
    {
        g.set("TR2", Object::name("Default"));
        ctx.fix("reset TR2");
    }
    if g.remove("HTP").is_some() {
        ctx.fix("removed HTP");
    }
    // Halftones only matter to print devices and carry several PDF/A
    // restrictions (types, names, transfer functions): drop them.
    if g.remove("HT").is_some() {
        ctx.fix("removed halftone");
    }
    if let Some(bm) = g.get("BM").cloned() {
        let ok = match &bm {
            Object::Name(n) => BLEND_MODES.contains(&n.as_slice()),
            Object::Array(a) => a
                .first()
                .and_then(|o| o.as_name())
                .is_some_and(|n| BLEND_MODES.contains(&n)),
            _ => false,
        };
        if !ok {
            g.set("BM", Object::name("Normal"));
            ctx.fix("fixed blend mode");
        } else if let Object::Array(a) = &bm {
            g.set("BM", a[0].clone());
        }
    }
    if let Some(ri) = g.get("RI")
        && !matches!(
            ri.as_name(),
            Some(b"RelativeColorimetric" | b"AbsoluteColorimetric" | b"Perceptual" | b"Saturation")
        )
    {
        g.set("RI", Object::name("RelativeColorimetric"));
        ctx.fix("fixed rendering intent");
    }
    if ctx.opts.part == 1 {
        if let Some(s) = g.get("SMask")
            && s.as_name() != Some(b"None")
        {
            g.set("SMask", Object::name("None"));
            ctx.fix("removed soft mask (PDF/A-1)");
        }
        for k in ["CA", "ca"] {
            if g.get(k).and_then(|o| o.as_f64()).is_some_and(|v| v != 1.0) {
                g.set(k, Object::Real(1.0));
                ctx.fix("removed constant alpha (PDF/A-1)");
            }
        }
        if g.get("BM")
            .and_then(|o| o.as_name())
            .is_some_and(|n| n != b"Normal" && n != b"Compatible")
        {
            g.set("BM", Object::name("Normal"));
            ctx.fix("removed blend mode (PDF/A-1)");
        }
    }
    // OPM 1 with overprint on ICCBased CMYK is restricted; normalise OPM
    if g.get("OPM").and_then(|o| o.as_i64()) == Some(1) {
        g.set("OPM", Object::Int(0));
        ctx.fix("set overprint mode 0");
    }
}

/// Object-level fixes that depend only on the object itself.
fn fix_objects(ctx: &mut Ctx) {
    let part = ctx.opts.part;
    let nums: Vec<ObjNum> = ctx.doc.objects.keys().copied().collect();
    for n in nums {
        let Some(mut obj) = ctx.doc.objects.remove(&n) else {
            continue;
        };
        if let Object::Stream(s) = &mut obj {
            // external stream data
            for k in ["F", "FFilter", "FDecodeParms"] {
                if s.dict.remove(k).is_some() {
                    ctx.fix("removed external stream reference");
                }
            }
            let fs = filters::filters(&s.dict);
            let raw_names: Vec<Vec<u8>> = match s.dict.get("Filter") {
                Some(Object::Name(n)) => vec![n.clone()],
                Some(Object::Array(a)) => a
                    .iter()
                    .filter_map(|o| o.as_name().map(|x| x.to_vec()))
                    .collect(),
                _ => vec![],
            };
            let abbreviated = raw_names != fs;
            let bad_filter = abbreviated
                || fs.iter().any(|f| f == b"LZWDecode" || f == b"Crypt")
                || (part == 1 && fs.iter().any(|f| f == b"JPXDecode"))
                || fs.iter().any(|f| !is_known_filter(f));
            if bad_filter {
                match filters::decode_stream(s) {
                    Ok(dec)
                        if !dec
                            .remaining
                            .iter()
                            .any(|(f, _)| f == b"JPXDecode" && part == 1) =>
                    {
                        let rem = dec.remaining.clone();
                        filters::set_stream_data(s, &dec.data, &rem);
                        ctx.fix("re-encoded LZW/Crypt stream as Flate");
                    }
                    _ => ctx.warn("a stream uses a filter that could not be re-encoded".into()),
                }
            }
            let sub = s.dict.name("Subtype").map(|x| x.to_vec());
            match sub.as_deref() {
                Some(b"Image") => {
                    let jpx_only = filters::filters(&s.dict) == [b"JPXDecode".to_vec()];
                    if jpx_only && let Some(nd) = crate::jpx::fix(&s.data) {
                        s.data = nd;
                        s.dict.set("Length", s.data.len() as i64);
                        ctx.fix("wrapped JPEG 2000 codestream in a JP2 header");
                    }
                    if s.dict.remove("Alternates").is_some() {
                        ctx.fix("removed image alternates");
                    }
                    if s.dict.remove("OPI").is_some() {
                        ctx.fix("removed OPI");
                    }
                    if s.dict.get("Interpolate").and_then(|o| o.as_bool()) == Some(true) {
                        ctx.fix("cleared image Interpolate");
                    }
                    s.dict.remove("Interpolate");
                    if let Some(i) = s.dict.get("Intent")
                        && !matches!(
                            i.as_name(),
                            Some(
                                b"RelativeColorimetric"
                                    | b"AbsoluteColorimetric"
                                    | b"Perceptual"
                                    | b"Saturation"
                            )
                        )
                    {
                        s.dict.remove("Intent");
                        ctx.fix("fixed image rendering intent");
                    }
                    if part == 1 && s.dict.has("SMask") {
                        s.dict.remove("SMask");
                        ctx.fix("removed image soft mask (PDF/A-1)");
                    }
                    if part == 1
                        && s.dict.get("BitsPerComponent").and_then(|o| o.as_i64()) == Some(16)
                    {
                        ctx.warn("16-bit image in PDF/A-1 output".into());
                    }
                }
                Some(b"PS") => {
                    // PostScript XObject: replace by an empty form
                    s.dict = crate::dict! { "Type" => Object::name("XObject"), "Subtype" => Object::name("Form"),
                    "BBox" => vec![Object::Int(0), Object::Int(0), Object::Int(0), Object::Int(0)] };
                    s.data.clear();
                    ctx.fix("removed PostScript XObject");
                }
                Some(b"Form") => {
                    for k in ["OPI", "Ref", "PS"] {
                        if s.dict.remove(k).is_some() {
                            ctx.fix("removed form OPI/Ref/PS");
                        }
                    }
                    if s.dict.name("Subtype2") == Some(b"PS") {
                        s.dict.remove("Subtype2");
                        ctx.fix("removed form Subtype2 PS");
                    }
                    if part == 1 && s.dict.remove("Group").is_some() {
                        ctx.fix("removed transparency group (PDF/A-1)");
                    }
                }
                _ => {}
            }
            // object-level metadata streams are optional; drop them unless
            // they are the catalog's
            if s.dict.is_type("Metadata") && !matches!(sub.as_deref(), Some(b"XML")) {
                s.dict.set("Subtype", Object::name("XML"));
            }
        }
        if let Some(d) = obj.as_dict_mut() {
            if d.is_type("ExtGState")
                || d.has("HTP")
                || d.has("TR2")
                || d.has("TR") && d.has("Type")
            {
                let mut g = d.clone();
                fix_extgstate(ctx, &mut g);
                *d = g;
            }
            // Object metadata (pages, images, forms): allowed, but must be
            // valid PDF/A XMP; we drop it.
            if !d.is_type("Catalog") && strip_metadata(d) {
                ctx.fix("removed object-level metadata");
            }
            if d.is_type("Catalog") {
                // keep
            }
            if d.has("Group")
                && let Some(Object::Dict(g)) = d.get("Group").cloned()
            {
                let _ = g;
            }
            // embedded file specs in non-part-3 files
            if part != 3 && d.is_type("Filespec") && d.remove("EF").is_some() {
                ctx.fix("removed embedded file stream");
            }
        }
        ctx.doc.objects.insert(n, obj);
    }
    // ExtGState resource dicts without /Type
    let res_list: Vec<ObjNum> = ctx
        .doc
        .objects
        .iter()
        .filter_map(|(k, o)| o.as_dict().filter(|d| d.has("ExtGState")).map(|_| *k))
        .collect();
    for n in res_list {
        let egs = ctx
            .doc
            .get(n)
            .and_then(|o| o.as_dict())
            .and_then(|d| d.get("ExtGState"))
            .cloned();
        let Some(egs) = egs else { continue };
        let egs_dict = ctx.doc.resolve(&egs).as_dict().cloned();
        let Some(mut egs_dict) = egs_dict else {
            continue;
        };
        let mut changed = false;
        for (_, v) in egs_dict.0.iter_mut() {
            match v {
                Object::Ref(r) => {
                    let r = *r;
                    if let Some(mut g) = ctx.doc.get(r).and_then(|o| o.as_dict()).cloned() {
                        let before = g.clone();
                        fix_extgstate(ctx, &mut g);
                        if g != before {
                            ctx.doc.objects.insert(r, Object::Dict(g));
                        }
                    }
                }
                Object::Dict(g) => {
                    let before = g.clone();
                    let mut g2 = g.clone();
                    fix_extgstate(ctx, &mut g2);
                    if g2 != before {
                        *g = g2;
                        changed = true;
                    }
                }
                _ => {}
            }
        }
        if changed {
            match egs {
                Object::Ref(r) => {
                    ctx.doc.objects.insert(r, Object::Dict(egs_dict));
                }
                _ => {
                    if let Some(d) = ctx.doc.get_mut(n).and_then(|o| o.as_dict_mut()) {
                        d.set("ExtGState", egs_dict);
                    }
                }
            }
        }
    }
}

/// Remove Metadata entries from a dict and any direct dicts inside it.
fn strip_metadata(d: &mut Dict) -> bool {
    let mut any = d.remove("Metadata").is_some();
    for (_, v) in d.0.iter_mut() {
        any |= strip_metadata_obj(v);
    }
    any
}

fn strip_metadata_obj(o: &mut Object) -> bool {
    match o {
        Object::Dict(d) => strip_metadata(d),
        Object::Stream(s) => strip_metadata(&mut s.dict),
        Object::Array(a) => a
            .iter_mut()
            .fold(false, |acc, x| strip_metadata_obj(x) || acc),
        _ => false,
    }
}

fn is_known_filter(f: &[u8]) -> bool {
    matches!(
        f,
        b"ASCIIHexDecode"
            | b"ASCII85Decode"
            | b"LZWDecode"
            | b"FlateDecode"
            | b"RunLengthDecode"
            | b"CCITTFaxDecode"
            | b"JBIG2Decode"
            | b"DCTDecode"
            | b"JPXDecode"
            | b"Crypt"
    )
}

const ANNOTS_ALLOWED: &[&[u8]] = &[
    b"Text",
    b"Link",
    b"FreeText",
    b"Line",
    b"Square",
    b"Circle",
    b"Polygon",
    b"PolyLine",
    b"Highlight",
    b"Underline",
    b"Squiggly",
    b"StrikeOut",
    b"Stamp",
    b"Caret",
    b"Ink",
    b"Popup",
    b"FileAttachment",
    b"Widget",
    b"PrinterMark",
    b"TrapNet",
    b"Watermark",
    b"Redact",
];
const ANNOTS_ALLOWED_1: &[&[u8]] = &[
    b"Text",
    b"Link",
    b"FreeText",
    b"Line",
    b"Square",
    b"Circle",
    b"Highlight",
    b"Underline",
    b"Squiggly",
    b"StrikeOut",
    b"Stamp",
    b"Ink",
    b"Popup",
    b"Widget",
    b"PrinterMark",
    b"TrapNet",
];

fn rect_of(doc: &Document, d: &Dict) -> Option<[f64; 4]> {
    let a = doc.dget(d, "Rect")?.as_array()?;
    if a.len() < 4 {
        return None;
    }
    let v: Vec<f64> = a
        .iter()
        .map(|o| doc.resolve(o).as_f64().unwrap_or(0.0))
        .collect();
    Some([
        v[0].min(v[2]),
        v[1].min(v[3]),
        v[0].max(v[2]),
        v[1].max(v[3]),
    ])
}

fn fix_pages_and_annots(ctx: &mut Ctx) {
    let part = ctx.opts.part;
    let pages = ctx.doc.pages();
    for p in pages {
        let Some(mut pd) = ctx.doc.get(p).and_then(|o| o.as_dict()).cloned() else {
            continue;
        };
        for k in ["AA", "PresSteps"] {
            if pd.remove(k).is_some() {
                ctx.fix(&format!("removed page {k}"));
            }
        }
        if part == 1 && pd.remove("Group").is_some() {
            ctx.fix("removed page transparency group (PDF/A-1)");
        }
        fix_page_boxes(ctx, &mut pd);
        let annots = pd.get("Annots").map(|o| ctx.doc.resolve(o).clone());
        if let Some(Object::Array(annots)) = annots {
            let mut kept = Vec::new();
            for a in annots {
                let (an, ad) = match &a {
                    Object::Ref(r) => match ctx.doc.get(*r).and_then(|o| o.as_dict()) {
                        Some(d) => (Some(*r), d.clone()),
                        None => continue,
                    },
                    Object::Dict(d) => (None, d.clone()),
                    _ => continue,
                };
                match fix_annot(ctx, ad) {
                    Some(nd) => match an {
                        Some(r) => {
                            ctx.doc.objects.insert(r, Object::Dict(nd));
                            kept.push(Object::Ref(r));
                        }
                        None => {
                            let r = ctx.doc.add(Object::Dict(nd));
                            kept.push(Object::Ref(r));
                        }
                    },
                    None => ctx.fix("removed annotation"),
                }
            }
            if kept.is_empty() {
                pd.remove("Annots");
            } else {
                pd.set("Annots", Object::Array(kept));
            }
        } else if pd.has("Annots") {
            pd.remove("Annots");
        }
        ctx.doc.objects.insert(p, Object::Dict(pd));
    }
    // Digital signatures cannot survive a rewrite: drop the signature values
    let nums: Vec<ObjNum> = ctx.doc.objects.keys().copied().collect();
    let mut sigs = 0;
    for n in nums {
        let is_sig_field = ctx
            .doc
            .get(n)
            .and_then(|o| o.as_dict())
            .is_some_and(|d| d.name("FT") == Some(b"Sig") && d.has("V"));
        if is_sig_field && let Some(d) = ctx.doc.get_mut(n).and_then(|o| o.as_dict_mut()) {
            d.remove("V");
            d.remove("Lock");
            d.remove("SV");
            sigs += 1;
        }
    }
    if sigs > 0 {
        ctx.fix("removed digital signature values (a converted file cannot keep them)");
        ctx.warn("the file was digitally signed; conversion invalidates signatures, so they were removed".into());
        if let Some(af) = ctx.doc.catalog().get("AcroForm").cloned() {
            if let Some(Object::Ref(r)) = Some(af) {
                if let Some(d) = ctx.doc.get_mut(r).and_then(|o| o.as_dict_mut()) {
                    d.remove("SigFlags");
                }
            } else if let Some(d) = ctx
                .doc
                .catalog_mut()
                .get_mut("AcroForm")
                .and_then(|o| o.as_dict_mut())
            {
                d.remove("SigFlags");
            }
        }
        ctx.doc.catalog_mut().remove("Perms");
    }
    // Form fields: no AA
    if let Some(af) = ctx.doc.catalog().get("AcroForm").cloned() {
        let fields = ctx
            .doc
            .resolve_dict(&af)
            .and_then(|d| d.get("Fields"))
            .map(|o| ctx.doc.resolve(o).clone());
        let mut stack: Vec<ObjNum> = match fields {
            Some(Object::Array(a)) => a.iter().filter_map(|o| o.as_ref()).collect(),
            _ => vec![],
        };
        let mut seen = HashSet::new();
        while let Some(n) = stack.pop() {
            if !seen.insert(n) {
                continue;
            }
            let Some(d) = ctx.doc.get_mut(n).and_then(|o| o.as_dict_mut()) else {
                continue;
            };
            let mut removed = false;
            if d.remove("AA").is_some() {
                removed = true;
            }
            let kids: Vec<ObjNum> = d
                .get("Kids")
                .and_then(|o| o.as_array())
                .map(|a| a.iter().filter_map(|o| o.as_ref()).collect())
                .unwrap_or_default();
            if removed {
                ctx.fix("removed form field AA");
            }
            stack.extend(kids);
        }
    }
}

fn fix_page_boxes(ctx: &mut Ctx, pd: &mut Dict) {
    // page boundaries must be within 3..14400 units (user units scale)
    for k in ["MediaBox", "CropBox", "BleedBox", "TrimBox", "ArtBox"] {
        let Some(b) = pd.get(k).map(|o| ctx.doc.resolve(o).clone()) else {
            continue;
        };
        let Some(a) = b.as_array() else {
            if k != "MediaBox" {
                pd.remove(k);
            }
            continue;
        };
        let v: Vec<f64> = a
            .iter()
            .map(|o| ctx.doc.resolve(o).as_f64().unwrap_or(0.0))
            .collect();
        if v.len() != 4 {
            if k != "MediaBox" {
                pd.remove(k);
                ctx.fix("removed malformed page box");
            }
            continue;
        }
        let (w, h) = ((v[2] - v[0]).abs(), (v[3] - v[1]).abs());
        if w < 3.0 || h < 3.0 || w > 1e6 || h > 1e6 {
            if k == "MediaBox" {
                pd.set(
                    k,
                    vec![
                        Object::Int(0),
                        Object::Int(0),
                        Object::Int(612),
                        Object::Int(792),
                    ],
                );
                ctx.fix("replaced degenerate MediaBox");
            } else {
                pd.remove(k);
                ctx.fix("removed degenerate page box");
            }
            continue;
        }
        if !matches!(b, Object::Array(_)) || a.iter().any(|o| matches!(o, Object::Ref(_))) {
            pd.set(k, v.iter().map(|&x| Object::Real(x)).collect::<Vec<_>>());
        }
    }
}

fn fix_annot(ctx: &mut Ctx, mut d: Dict) -> Option<Dict> {
    let part = ctx.opts.part;
    let sub = d.name("Subtype").map(|s| s.to_vec()).unwrap_or_default();
    let allowed = if part == 1 {
        ANNOTS_ALLOWED_1
    } else {
        ANNOTS_ALLOWED
    };
    if !allowed.contains(&sub.as_slice()) {
        return None;
    }
    if sub == b"FileAttachment" && part != 3 {
        return None;
    }
    let flags = d.get("F").and_then(|o| o.as_i64()).unwrap_or(0);
    // Hidden(2) or NoView(32): invisible on screen; drop
    if flags & 2 != 0 {
        return None;
    }
    if flags & 32 != 0 && flags & 4 == 0 {
        return None;
    }
    let mut nf = flags | 4; // Print
    nf &= !(1 | 2 | 32 | 256); // Invisible, Hidden, NoView, ToggleNoView
    if nf != flags {
        d.set("F", Object::Int(nf));
        ctx.fix("set annotation flags");
    }
    if let Some(a) = d.get("A").cloned()
        && clean_action(ctx, &a).is_none()
    {
        d.remove("A");
    }
    if d.remove("AA").is_some() {
        ctx.fix("removed annotation AA");
    }
    if part == 1
        && d.get("CA")
            .and_then(|o| o.as_f64())
            .is_some_and(|v| v != 1.0)
    {
        d.set("CA", Object::Real(1.0));
        ctx.fix("set annotation CA 1.0");
    }
    if sub == b"Widget" && d.remove("A").is_some() {
        ctx.fix("removed widget action");
    }
    // Appearance dictionary: only N
    let rect = rect_of(&ctx.doc, &d);
    let zero = rect.is_none_or(|r| r[2] - r[0] <= 0.0 || r[3] - r[1] <= 0.0);
    if let Some(ap) = d.get("AP").cloned() {
        if let Some(mut apd) = ctx.doc.resolve_dict(&ap).cloned() {
            let before = apd.len();
            apd.0.retain(|(k, _)| k == b"N");
            if apd.len() != before {
                ctx.fix("removed annotation D/R appearances");
            }
            // N must be a stream (or a dict of streams for buttons)
            let is_btn = sub == b"Widget"
                && (d.name("FT") == Some(b"Btn")
                    || field_type(&ctx.doc, &d) == Some(b"Btn".to_vec()));
            if is_btn
                && let Some(nref) = apd.get("N").cloned()
                && matches!(ctx.doc.resolve(&nref), Object::Stream(_))
            {
                // a button needs a state dictionary: wrap the stream
                let state = d
                    .name("AS")
                    .map(|x| x.to_vec())
                    .unwrap_or_else(|| b"On".to_vec());
                let mut sd = Dict::new();
                sd.set_raw(state.clone(), nref);
                apd.set("N", sd);
                d.set("AS", Object::Name(state));
                ctx.fix("wrapped button appearance in a state dictionary");
            }
            let n_ok = match apd.get("N").map(|o| ctx.doc.resolve(o)) {
                Some(Object::Stream(_)) => !is_btn,
                Some(Object::Dict(states)) => {
                    sub == b"Widget"
                        && (d.name("FT") == Some(b"Btn")
                            || field_type(&ctx.doc, &d) == Some(b"Btn".to_vec()))
                        && states
                            .iter()
                            .all(|(_, v)| matches!(ctx.doc.resolve(v), Object::Stream(_)))
                }
                _ => false,
            };
            if n_ok {
                d.set("AP", apd);
            } else {
                d.remove("AP");
                ctx.fix("removed invalid appearance");
            }
        } else {
            d.remove("AP");
        }
    }
    if !d.has("AP") && !zero && sub != b"Popup" && sub != b"Link" {
        // Generate an appearance
        let r = rect.unwrap();
        let mut ap = crate::appearance::build(&ctx.doc, &d, &sub, r);
        if ctx.opts.part == 1 {
            ap.resources = Dict::new(); // no transparency in PDF/A-1
            ap.content = String::from_utf8_lossy(&ap.content)
                .replace("/G0 gs\n", "")
                .into_bytes();
        }
        let data = ap.content;
        let mut s = Stream {
            dict: Dict::new(),
            data: Vec::new(),
        };
        s.dict.set("Type", Object::name("XObject"));
        s.dict.set("Subtype", Object::name("Form"));
        s.dict.set(
            "BBox",
            vec![
                Object::Real(0.0),
                Object::Real(0.0),
                Object::Real(r[2] - r[0]),
                Object::Real(r[3] - r[1]),
            ],
        );
        s.dict.set("Resources", ap.resources);
        filters::set_stream_data(&mut s, &data, &[]);
        let sn = ctx.doc.add(Object::Stream(s));
        let is_btn = sub == b"Widget"
            && (d.name("FT") == Some(b"Btn") || field_type(&ctx.doc, &d) == Some(b"Btn".to_vec()));
        if is_btn {
            let state = d
                .name("AS")
                .map(|x| x.to_vec())
                .unwrap_or_else(|| b"Off".to_vec());
            let mut sd = Dict::new();
            sd.set_raw(state.clone(), Object::Ref(sn));
            d.set("AP", crate::dict! { "N" => sd });
            d.set("AS", Object::Name(state));
        } else {
            d.set("AP", crate::dict! { "N" => Object::Ref(sn) });
        }
        ctx.fix("generated annotation appearance");
    }
    Some(d)
}

fn field_type(doc: &Document, d: &Dict) -> Option<Vec<u8>> {
    let mut cur = d.clone();
    for _ in 0..32 {
        if let Some(ft) = cur.name("FT") {
            return Some(ft.to_vec());
        }
        let p = cur.get("Parent")?.clone();
        cur = doc.resolve_dict(&p)?.clone();
    }
    None
}

// ---------------------------------------------------------------- content

fn resources_of(doc: &Document, o: &Object) -> Option<Dict> {
    doc.resolve_dict(o).cloned()
}

/// Walk every content stream reachable from pages and annotations, with the
/// resources it runs under; fix operators and inline images; record usage.
fn walk_content(ctx: &mut Ctx) {
    let pages = ctx.doc.pages();
    let mut visited: HashSet<ObjNum> = HashSet::new();
    for p in pages {
        let Some(pd) = ctx.doc.get(p).and_then(|o| o.as_dict()).cloned() else {
            continue;
        };
        let res = pd.get("Resources").cloned();
        let streams: Vec<ObjNum> = match pd
            .get("Contents")
            .map(|o| (o.clone(), ctx.doc.resolve(o).clone()))
        {
            Some((Object::Ref(r), Object::Stream(_))) => vec![r],
            Some((_, Object::Array(a))) => a
                .iter()
                .filter_map(|o| o.as_ref())
                .filter(|r| matches!(ctx.doc.get(*r), Some(Object::Stream(_))))
                .collect(),
            _ => vec![],
        };
        // A page's content may be split mid-token across streams: join them.
        if streams.len() > 1 {
            let mut joined = Vec::new();
            for s in &streams {
                if let Some(Object::Stream(st)) = ctx.doc.get(*s)
                    && let Some(d) = filters::decode_full(st)
                {
                    joined.extend_from_slice(&d);
                    joined.push(b'\n');
                }
            }
            let mut st = Stream::default();
            filters::set_stream_data(&mut st, &joined, &[]);
            let n = ctx.doc.add(Object::Stream(st));
            if let Some(d) = ctx.doc.get_mut(p).and_then(|o| o.as_dict_mut()) {
                d.set("Contents", Object::Ref(n));
            }
            walk_stream(ctx, n, res.clone(), CtxKind::Page, &mut visited, 0);
        } else if let Some(&s) = streams.first() {
            walk_stream(ctx, s, res.clone(), CtxKind::Page, &mut visited, 0);
        } else if pd.has("Contents")
            && let Some(d) = ctx.doc.get_mut(p).and_then(|o| o.as_dict_mut())
        {
            d.remove("Contents");
        }
        if let Some(r) = &res {
            walk_resources(ctx, r.clone(), &mut visited, 0);
        }
        // annotation appearances
        if let Some(Object::Array(annots)) = pd.get("Annots").map(|o| ctx.doc.resolve(o).clone()) {
            for a in annots {
                let Some(ad) = ctx.doc.resolve_dict(&a).cloned() else {
                    continue;
                };
                let Some(ap) = ad.get("AP").and_then(|o| ctx.doc.resolve_dict(o)).cloned() else {
                    continue;
                };
                for (_, v) in ap.iter() {
                    match v {
                        Object::Ref(r) if matches!(ctx.doc.get(*r), Some(Object::Stream(_))) => {
                            walk_form(ctx, *r, None, CtxKind::Annot, &mut visited, 0)
                        }
                        o => {
                            if let Some(states) = ctx.doc.resolve(o).as_dict().cloned() {
                                for (_, sv) in states.iter() {
                                    if let Object::Ref(r) = sv
                                        && matches!(ctx.doc.get(*r), Some(Object::Stream(_)))
                                    {
                                        walk_form(ctx, *r, None, CtxKind::Annot, &mut visited, 0);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn walk_form(
    ctx: &mut Ctx,
    n: ObjNum,
    parent_res: Option<Object>,
    kind: CtxKind,
    visited: &mut HashSet<ObjNum>,
    depth: usize,
) {
    if depth > 40 || visited.contains(&n) {
        return;
    }
    let Some(Object::Stream(s)) = ctx.doc.get(n) else {
        return;
    };
    let mut res = s.dict.get("Resources").cloned();
    if res.is_none() {
        if let Some(pr) = parent_res {
            // inherited resources (deprecated): make them explicit
            if let Some(Object::Stream(s)) = ctx.doc.get_mut(n) {
                s.dict.set("Resources", pr.clone());
            }
            ctx.fix("made inherited form resources explicit");
            res = Some(pr);
        } else if let Some(Object::Stream(s)) = ctx.doc.get_mut(n) {
            let r = Dict::new();
            s.dict.set("Resources", r.clone());
            res = Some(Object::Dict(r));
        }
    }
    if kind == CtxKind::Annot
        && let Some(Object::Stream(s)) = ctx.doc.get_mut(n)
    {
        if !s.dict.has("BBox") {
            s.dict.set(
                "BBox",
                vec![
                    Object::Int(0),
                    Object::Int(0),
                    Object::Int(1),
                    Object::Int(1),
                ],
            );
        }
        if !s.dict.has("Subtype") {
            s.dict.set("Subtype", Object::name("Form"));
        }
    }
    walk_stream(ctx, n, res.clone(), kind, visited, depth);
    if let Some(r) = res {
        walk_resources(ctx, r, visited, depth + 1);
    }
}

fn walk_resources(ctx: &mut Ctx, res: Object, visited: &mut HashSet<ObjNum>, depth: usize) {
    if depth > 40 {
        return;
    }
    if let Object::Ref(r) = res {
        if ctx.resource_dicts.contains(&r) {
            return; // already walked (resource graphs can be cyclic)
        }
        ctx.resource_dicts.push(r);
    } else if depth > 12 {
        return;
    }
    let Some(rd) = resources_of(&ctx.doc, &res) else {
        return;
    };
    if let Some(xo) = rd
        .get("XObject")
        .and_then(|o| ctx.doc.resolve_dict(o))
        .cloned()
    {
        for (_, v) in xo.iter() {
            if let Object::Ref(r) = v {
                let is_form = matches!(ctx.doc.get(*r), Some(Object::Stream(s)) if s.dict.name("Subtype") == Some(b"Form"));
                if is_form {
                    walk_form(
                        ctx,
                        *r,
                        Some(res.clone()),
                        CtxKind::Form,
                        visited,
                        depth + 1,
                    );
                }
            }
        }
    }
    if let Some(pat) = rd
        .get("Pattern")
        .and_then(|o| ctx.doc.resolve_dict(o))
        .cloned()
    {
        for (_, v) in pat.iter() {
            if let Object::Ref(r) = v {
                let tiling = matches!(ctx.doc.get(*r), Some(Object::Stream(s)) if s.dict.get("PatternType").and_then(|o| o.as_i64()) == Some(1));
                if tiling {
                    walk_form(
                        ctx,
                        *r,
                        Some(res.clone()),
                        CtxKind::Pattern,
                        visited,
                        depth + 1,
                    );
                }
            }
        }
    }
    if let Some(fonts) = rd
        .get("Font")
        .and_then(|o| ctx.doc.resolve_dict(o))
        .cloned()
    {
        for (_, v) in fonts.iter() {
            let Some(fd) = ctx.doc.resolve_dict(v).cloned() else {
                continue;
            };
            if fd.name("Subtype") != Some(b"Type3") {
                continue;
            }
            let fres = fd.get("Resources").cloned().unwrap_or(res.clone());
            if !fd.has("Resources") {
                // explicit resources for the glyph procedures: the parent's,
                // minus Type 3 fonts (which would make the graph cyclic)
                let mut own = resources_of(&ctx.doc, &res).unwrap_or_default();
                if let Some(fdict) = own
                    .get("Font")
                    .and_then(|o| ctx.doc.resolve_dict(o))
                    .cloned()
                {
                    let mut kept = Dict::new();
                    for (k, fv) in fdict.iter() {
                        let t3 = ctx
                            .doc
                            .resolve_dict(fv)
                            .is_some_and(|x| x.name("Subtype") == Some(b"Type3"));
                        if !t3 {
                            kept.set_raw(k.clone(), fv.clone());
                        }
                    }
                    own.set("Font", kept);
                }
                let rn = ctx.doc.add(Object::Dict(own));
                if let Object::Ref(fr) = v
                    && let Some(fdm) = ctx.doc.get_mut(*fr).and_then(|o| o.as_dict_mut())
                {
                    fdm.set("Resources", Object::Ref(rn));
                }
            }
            if let Some(cp) = fd
                .get("CharProcs")
                .and_then(|o| ctx.doc.resolve_dict(o))
                .cloned()
            {
                for (_, c) in cp.iter() {
                    if let Object::Ref(r) = c {
                        walk_stream(
                            ctx,
                            *r,
                            Some(fres.clone()),
                            CtxKind::Type3,
                            visited,
                            depth + 1,
                        );
                    }
                }
            }
            if fd.has("Resources") {
                walk_resources(ctx, fres, visited, depth + 1);
            }
        }
    }
    if let Some(gs) = rd
        .get("ExtGState")
        .and_then(|o| ctx.doc.resolve_dict(o))
        .cloned()
    {
        for (_, v) in gs.iter() {
            let Some(g) = ctx.doc.resolve_dict(v).cloned() else {
                continue;
            };
            if let Some(sm) = g
                .get("SMask")
                .and_then(|o| ctx.doc.resolve_dict(o))
                .cloned()
                && let Some(Object::Ref(gr)) = sm.get("G")
            {
                walk_form(
                    ctx,
                    *gr,
                    Some(res.clone()),
                    CtxKind::Form,
                    visited,
                    depth + 1,
                );
            }
        }
    }
}

/// Track which device colour spaces a name/array refers to.
fn note_cs(ctx: &mut Ctx, cs: &Object, res: Option<&Dict>) {
    let doc = &ctx.doc;
    let mut stack = vec![cs.clone()];
    let mut n = 0;
    while let Some(o) = stack.pop() {
        n += 1;
        if n > 64 {
            break;
        }
        match doc.resolve(&o) {
            Object::Name(nm) => match nm.as_slice() {
                b"DeviceRGB" | b"RGB" => ctx.used_rgb = true,
                b"DeviceCMYK" | b"CMYK" => ctx.used_cmyk = true,
                b"DeviceGray" | b"G" | b"Pattern" => {}
                other => {
                    if let Some(r) = res
                        && let Some(csd) = r.get("ColorSpace").and_then(|o| doc.resolve_dict(o))
                        && let Some(v) = csd.get(std::str::from_utf8(other).unwrap_or(""))
                    {
                        stack.push(v.clone());
                    }
                }
            },
            Object::Array(a) => {
                for x in a.iter().skip(1) {
                    if matches!(doc.resolve(x), Object::Name(_) | Object::Array(_)) {
                        stack.push(x.clone());
                    }
                }
            }
            _ => {}
        }
    }
}

fn walk_stream(
    ctx: &mut Ctx,
    n: ObjNum,
    res: Option<Object>,
    kind: CtxKind,
    visited: &mut HashSet<ObjNum>,
    _depth: usize,
) {
    if !visited.insert(n) {
        return;
    }
    ctx.content_streams.push((n, res.clone()));
    let Some(Object::Stream(s)) = ctx.doc.get(n) else {
        return;
    };
    let Some(data) = filters::decode_full(s) else {
        ctx.warn("a content stream could not be decoded".into());
        return;
    };
    let res_dict = res.as_ref().and_then(|r| resources_of(&ctx.doc, r));
    let ops = content::parse(&data);
    let mut out: Vec<Op> = Vec::with_capacity(ops.len());
    let mut changed = false;
    let mut bx = 0usize;
    let mut q_depth = 0usize;
    let mut cur_font: Option<ObjNum> = None;
    let rget = |doc: &Document, cat: &str, name: &[u8]| -> Option<Object> {
        let rd = res_dict.as_ref()?;
        let sub = rd.get(cat).and_then(|o| doc.resolve_dict(o))?;
        sub.get(std::str::from_utf8(name).ok()?).cloned()
    };
    let mut usage: Vec<(ObjNum, Vec<u8>)> = Vec::new();
    let mut cs_notes: Vec<Object> = Vec::new();
    let mut used_rgb = false;
    let mut used_cmyk = false;
    for mut op in ops {
        let name = op.op.clone();
        match name.as_slice() {
            b"BX" => bx += 1,
            b"EX" => bx = bx.saturating_sub(1),
            b"q" => {
                q_depth += 1;
                if q_depth > 28 && ctx.opts.part == 1 {
                    // nothing safe to do; recorded
                }
            }
            b"Q" => {
                if q_depth == 0 {
                    changed = true;
                    ctx.fix("removed unbalanced Q");
                    continue;
                }
                q_depth -= 1;
            }
            b"rg" | b"RG" => used_rgb = true,
            b"k" | b"K" => used_cmyk = true,
            b"cs" | b"CS" => {
                if let Some(a) = op.args.first() {
                    cs_notes.push(a.clone());
                }
            }
            b"Tf" => {
                cur_font = None;
                if let Some(Object::Name(fname)) = op.args.first() {
                    match rget(&ctx.doc, "Font", fname) {
                        Some(Object::Ref(r)) => cur_font = Some(r),
                        Some(Object::Dict(fd)) => {
                            // direct font dict: make it indirect
                            let r = ctx.doc.add(Object::Dict(fd));
                            if let Some(rd_ref) = res.as_ref().and_then(|o| o.as_ref()) {
                                let fname_s = String::from_utf8_lossy(fname).into_owned();
                                let font_obj = ctx
                                    .doc
                                    .get(rd_ref)
                                    .and_then(|o| o.as_dict())
                                    .and_then(|d| d.get("Font"))
                                    .cloned();
                                match font_obj {
                                    Some(Object::Ref(fr)) => {
                                        if let Some(fdict) =
                                            ctx.doc.get_mut(fr).and_then(|o| o.as_dict_mut())
                                        {
                                            fdict.set(&fname_s, Object::Ref(r));
                                        }
                                    }
                                    Some(Object::Dict(mut fdict)) => {
                                        fdict.set(&fname_s, Object::Ref(r));
                                        if let Some(rdm) =
                                            ctx.doc.get_mut(rd_ref).and_then(|o| o.as_dict_mut())
                                        {
                                            rdm.set("Font", fdict);
                                        }
                                    }
                                    _ => {}
                                }
                            }
                            cur_font = Some(r);
                        }
                        _ => {
                            ctx.warn(format!(
                                "font /{} used but not defined in resources",
                                String::from_utf8_lossy(fname)
                            ));
                        }
                    }
                }
            }
            b"Tj" | b"'" | b"\"" | b"TJ" => {
                if let Some(f) = cur_font {
                    for a in &op.args {
                        match a {
                            Object::String(s) => usage.push((f, s.clone())),
                            Object::Array(arr) => {
                                for x in arr {
                                    if let Object::String(s) = x {
                                        usage.push((f, s.clone()));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            b"gs" => {
                if let Some(Object::Name(gname)) = op.args.first()
                    && rget(&ctx.doc, "ExtGState", gname).is_none()
                {
                    changed = true;
                    ctx.fix("removed reference to undefined ExtGState");
                    continue;
                }
            }
            b"Do" => {
                if let Some(Object::Name(x)) = op.args.first()
                    && rget(&ctx.doc, "XObject", x).is_none()
                {
                    changed = true;
                    ctx.fix("removed reference to undefined XObject");
                    continue;
                }
            }
            b"sh" => {
                if let Some(Object::Name(x)) = op.args.first()
                    && rget(&ctx.doc, "Shading", x).is_none()
                {
                    changed = true;
                    ctx.fix("removed reference to undefined shading");
                    continue;
                }
            }
            b"ri" => {
                if !matches!(
                    op.args.first().and_then(|o| o.as_name()),
                    Some(
                        b"RelativeColorimetric"
                            | b"AbsoluteColorimetric"
                            | b"Perceptual"
                            | b"Saturation"
                    )
                ) {
                    op.args = vec![Object::name("RelativeColorimetric")];
                    changed = true;
                    ctx.fix("fixed rendering intent operator");
                }
            }
            b"BI" => {
                if let Some(new) = fix_inline_image(ctx, &op) {
                    op = new;
                    changed = true;
                }
                if let Some((d, _)) = op.inline_image()
                    && let Some(cs) = d.get("CS").or_else(|| d.get("ColorSpace"))
                {
                    cs_notes.push(cs.clone());
                }
            }
            b"d0" | b"d1" if kind != CtxKind::Type3 => {
                changed = true;
                continue;
            }
            _ => {}
        }
        if !content::is_known_operator(&name) && bx == 0 {
            changed = true;
            ctx.fix("removed undefined operator");
            continue;
        }
        out.push(op);
    }
    for (f, s) in usage {
        // a raw CR in a literal string reads as LF per the spec, but some
        // readers keep CR: carry both codes
        if s.contains(&b'\n') {
            let alt: Vec<u8> = s
                .iter()
                .map(|&b| if b == b'\n' { b'\r' } else { b })
                .collect();
            ctx.font_usage.entry(f).or_default().insert(alt);
        }
        ctx.font_usage.entry(f).or_default().insert(s);
    }
    if used_rgb {
        ctx.used_rgb = true;
    }
    if used_cmyk {
        ctx.used_cmyk = true;
    }
    for c in cs_notes {
        note_cs(ctx, &c, res_dict.as_ref());
    }
    // Always write content back in canonical syntax: odd hex strings,
    // comments glued to operators and out-of-range numbers are read
    // differently by different readers; our serialisation is unambiguous.
    let _ = changed;
    if let Some(Object::Stream(s)) = ctx.doc.get_mut(n) {
        let data = content::serialize(&out);
        filters::set_stream_data(s, &data, &[]);
    }
}

fn fix_inline_image(ctx: &mut Ctx, op: &Op) -> Option<Op> {
    let (d, data) = op.inline_image()?;
    let mut d = d.clone();
    let mut data = data.to_vec();
    let mut changed = false;
    for k in ["I", "Interpolate"] {
        if d.remove(k).is_some() {
            changed = true;
            ctx.fix("cleared inline image Interpolate");
        }
    }
    {
        let k = "Intent";
        if let Some(i) = d.get(k)
            && !matches!(
                i.as_name(),
                Some(
                    b"RelativeColorimetric"
                        | b"AbsoluteColorimetric"
                        | b"Perceptual"
                        | b"Saturation"
                )
            )
        {
            d.remove(k);
            changed = true;
        }
    }
    let fkey = if d.has("F") { "F" } else { "Filter" };
    let fl: Vec<Vec<u8>> = match d.get(fkey) {
        Some(Object::Name(n)) => vec![filters::expand(n)],
        Some(Object::Array(a)) => a
            .iter()
            .filter_map(|o| o.as_name())
            .map(filters::expand)
            .collect(),
        _ => vec![],
    };
    if fl.iter().any(|f| f == b"LZWDecode") {
        let pkey = if d.has("DP") { "DP" } else { "DecodeParms" };
        let parms = match d.get(pkey) {
            Some(Object::Dict(p)) => vec![Some(p.clone())],
            Some(Object::Array(a)) => a.iter().map(|o| o.as_dict().cloned()).collect(),
            _ => vec![],
        };
        let mut cur = data.clone();
        let mut rest: Vec<Object> = Vec::new();
        let mut ok = true;
        for (i, f) in fl.iter().enumerate() {
            if filters::is_image_filter(f) {
                rest.extend(fl[i..].iter().map(|x| Object::Name(x.clone())));
                break;
            }
            match filters::decode_one(f, &cur, parms.get(i).and_then(|p| p.as_ref())) {
                Ok(x) => cur = x,
                Err(_) => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            d.remove("F");
            d.remove("Filter");
            d.remove("DP");
            d.remove("DecodeParms");
            if rest.is_empty() {
                data = cur;
            } else {
                // keep image codec on top of the decoded data
                d.set(
                    "F",
                    if rest.len() == 1 {
                        rest.pop().unwrap()
                    } else {
                        Object::Array(rest)
                    },
                );
                data = cur;
            }
            changed = true;
            ctx.fix("decoded LZW inline image");
        }
    }
    if changed {
        Some(Op {
            op: b"BI".to_vec(),
            args: vec![Object::Dict(d), Object::String(data)],
        })
    } else {
        None
    }
}

// ----------------------------------------------------------------- colour

fn icc_stream(data: Vec<u8>, n: i64) -> Object {
    let mut s = Stream::default();
    s.dict.set("N", n);
    filters::set_stream_data(&mut s, &data, &[]);
    Object::Stream(s)
}

fn fix_colour(ctx: &mut Ctx) {
    fix_icc_profiles(ctx);
    unify_separations(ctx);
    // Scan objects for explicit device colour spaces (images, shadings, groups, cs arrays)
    for o in ctx.doc.objects.values() {
        let d = match o.as_dict() {
            Some(d) => d,
            None => continue,
        };
        for key in ["ColorSpace", "CS"] {
            if let Some(v) = d.get(key) {
                let v = ctx.doc.resolve(v);
                let mut stack = vec![v.clone()];
                let mut guard = 0;
                while let Some(x) = stack.pop() {
                    guard += 1;
                    if guard > 32 {
                        break;
                    }
                    match ctx.doc.resolve(&x) {
                        Object::Name(n) => match n.as_slice() {
                            b"DeviceRGB" => ctx.used_rgb = true,
                            b"DeviceCMYK" => ctx.used_cmyk = true,
                            _ => {}
                        },
                        Object::Array(a) => stack.extend(a.iter().skip(1).cloned()),
                        Object::Dict(cs) => {
                            // resource dict of colour spaces, or DeviceN attributes
                            for (k, y) in cs.iter() {
                                if k == b"Process" {
                                    if let Some(pc) =
                                        ctx.doc.resolve_dict(y).and_then(|p| p.get("ColorSpace"))
                                    {
                                        stack.push(pc.clone());
                                    }
                                } else {
                                    stack.push(y.clone());
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    // Existing output intent with a usable profile?
    let mut existing: Option<(ObjNum, icc::IccInfo)> = None;
    if let Some(ois) = ctx
        .doc
        .catalog()
        .get("OutputIntents")
        .map(|o| ctx.doc.resolve(o).clone())
        && let Some(arr) = ois.as_array()
    {
        for oi in arr {
            let Some(d) = ctx.doc.resolve_dict(oi) else {
                continue;
            };
            if let Some(Object::Ref(p)) = d.get("DestOutputProfile")
                && let Some(Object::Stream(s)) = ctx.doc.get(*p)
                && let Some(data) = filters::decode_full(s)
                && let Some(info) = icc::info(&data)
            {
                let class_ok = matches!(&info.class, b"prtr" | b"mntr");
                let ver_ok = if ctx.opts.part == 1 {
                    info.major < 4
                } else {
                    info.major <= 4
                };
                if class_ok
                    && ver_ok
                    && matches!(info.components, 1 | 3 | 4)
                    && &info.space != b"Lab "
                {
                    existing = Some((*p, info));
                    break;
                }
            }
        }
    }
    let (profile, space, info_str) = match existing {
        Some((p, info)) => {
            let sp = match info.components {
                4 => OutSpace::Cmyk,
                1 => OutSpace::Gray,
                _ => OutSpace::Rgb,
            };
            // make sure N matches
            if let Some(Object::Stream(s)) = ctx.doc.get_mut(p) {
                s.dict.set("N", info.components as i64);
            }
            (p, sp, "kept existing output intent profile")
        }
        None => {
            let p = ctx.doc.add(icc_stream(icc::srgb(), 3));
            (p, OutSpace::Rgb, "added sRGB output intent")
        }
    };
    ctx.fix(info_str);
    ctx.out_space = space;
    match space {
        OutSpace::Rgb => ctx.icc_rgb = Some(profile),
        OutSpace::Cmyk => ctx.icc_cmyk = Some(profile),
        OutSpace::Gray => ctx.icc_gray = Some(profile),
    }
    let mut oi = Dict::new();
    oi.set("Type", Object::name("OutputIntent"));
    oi.set("S", Object::name("GTS_PDFA1"));
    oi.set(
        "OutputConditionIdentifier",
        Object::string(match space {
            OutSpace::Rgb => "sRGB",
            OutSpace::Cmyk => "CMYK",
            OutSpace::Gray => "Gray",
        }),
    );
    oi.set(
        "Info",
        Object::string(match space {
            OutSpace::Rgb => "sRGB IEC61966-2.1",
            OutSpace::Cmyk => "CMYK",
            OutSpace::Gray => "Gray",
        }),
    );
    oi.set("DestOutputProfile", Object::Ref(profile));
    let oin = ctx.doc.add(Object::Dict(oi));
    ctx.doc
        .catalog_mut()
        .set("OutputIntents", vec![Object::Ref(oin)]);

    // Device spaces that don't match the output intent need Default spaces
    let need_rgb = ctx.used_rgb && space != OutSpace::Rgb;
    let need_cmyk = ctx.used_cmyk && space != OutSpace::Cmyk;
    let need_gray = false; // DeviceGray is fine with any output intent
    let _ = need_gray;
    if !need_rgb && !need_cmyk {
        return;
    }
    let mut defaults: Vec<(&str, &str, ObjNum)> = Vec::new();
    if need_rgb {
        let p = ctx.doc.add(icc_stream(icc::srgb(), 3));
        let cs = ctx.doc.add(Object::Array(vec![
            Object::name("ICCBased"),
            Object::Ref(p),
        ]));
        defaults.push(("DefaultRGB", "DeviceRGB", cs));
        ctx.fix("added DefaultRGB colour space");
    }
    if need_cmyk {
        let p = ctx.doc.add(icc_stream(icc::cmyk(), 4));
        let cs = ctx.doc.add(Object::Array(vec![
            Object::name("ICCBased"),
            Object::Ref(p),
        ]));
        defaults.push(("DefaultCMYK", "DeviceCMYK", cs));
        ctx.fix("added DefaultCMYK colour space");
    }
    // Put Default spaces into every resource dictionary
    let mut res_nums: Vec<ObjNum> = ctx.resource_dicts.clone();
    for (k, o) in ctx.doc.objects.iter() {
        if let Some(d) = o.as_dict() {
            if let Some(Object::Ref(r)) = d.get("Resources") {
                res_nums.push(*r);
            }
            let _ = k;
        }
    }
    res_nums.sort_unstable();
    res_nums.dedup();
    for r in res_nums {
        let cs_entry = ctx
            .doc
            .get(r)
            .and_then(|o| o.as_dict())
            .and_then(|d| d.get("ColorSpace"))
            .cloned();
        let mut csd = match &cs_entry {
            Some(o) => ctx.doc.resolve_dict(o).cloned().unwrap_or_default(),
            None => Dict::new(),
        };
        for (dname, _, cs) in &defaults {
            csd.set(dname, Object::Ref(*cs));
        }
        match cs_entry {
            Some(Object::Ref(cr)) => {
                ctx.doc.objects.insert(cr, Object::Dict(csd));
            }
            _ => {
                if let Some(d) = ctx.doc.get_mut(r).and_then(|o| o.as_dict_mut()) {
                    d.set("ColorSpace", csd);
                }
            }
        }
    }
    // Replace explicit device names in object colour spaces (images,
    // shadings, groups, Indexed bases, alternates) with the ICC space.
    let nums: Vec<ObjNum> = ctx.doc.objects.keys().copied().collect();
    for n in nums {
        let Some(mut o) = ctx.doc.objects.remove(&n) else {
            continue;
        };
        let mut replaced = 0;
        if let Some(d) = o.as_dict_mut() {
            let is_image = d.name("Subtype") == Some(b"Image");
            let is_group = d.name("S") == Some(b"Transparency");
            let is_shading = d.has("ShadingType");
            if is_image || is_group || is_shading {
                if let Some(cs) = d.get_mut("ColorSpace").or(None) {
                    replaced += replace_device(cs, &defaults);
                }
                if is_group && let Some(cs) = d.get_mut("CS") {
                    replaced += replace_device(cs, &defaults);
                }
            }
            if let Some(g) = d.get_mut("Group")
                && let Object::Dict(gd) = g
                && let Some(cs) = gd.get_mut("CS")
            {
                replaced += replace_device(cs, &defaults);
            }
        }
        if let Object::Array(a) = &mut o {
            // colour space arrays stored as objects: Indexed/Separation/DeviceN
            if a.first()
                .and_then(|x| x.as_name())
                .is_some_and(|nm| matches!(nm, b"Indexed" | b"Separation" | b"DeviceN" | b"I"))
            {
                for x in a.iter_mut().skip(1) {
                    replaced += replace_device(x, &defaults);
                }
            }
        }
        if let Some(d) = o.as_dict_mut() {
            if d.has("Components")
                && d.has("ColorSpace")
                && !d.has("Type")
                && let Some(cs) = d.get_mut("ColorSpace")
                && replace_device(cs, &defaults) > 0
            {
                replaced += 1;
            }
            if d.has("Process") || (d.has("Colorants") && !d.has("Type")) {
                let mut tmp = Object::Dict(d.clone());
                if replace_device(&mut tmp, &defaults) > 0 {
                    *d = tmp.as_dict().unwrap().clone();
                    replaced += 1;
                }
            }
        }
        // colour space resource dicts
        if let Some(d) = o.as_dict_mut() {
            let keys: Vec<Vec<u8>> = d.keys().cloned().collect();
            let looks_cs_dict = keys.iter().all(|k| !matches!(k.as_slice(), b"Type" | b"Subtype" | b"Filter"))
                && d.iter().any(|(_, v)| matches!(v, Object::Array(a) if a.first().and_then(|x| x.as_name()).is_some_and(|nm| matches!(nm, b"Indexed" | b"Separation" | b"DeviceN" | b"ICCBased" | b"CalRGB" | b"CalGray" | b"Lab" | b"Pattern"))));
            if looks_cs_dict {
                for (k, v) in d.0.iter_mut() {
                    if k.starts_with(b"Default") {
                        continue;
                    }
                    if let Object::Array(a) = v {
                        for x in a.iter_mut().skip(1) {
                            replaced += replace_device(x, &defaults);
                        }
                    }
                }
            }
        }
        if replaced > 0 {
            ctx.fix("replaced device colour space with ICC");
        }
        ctx.doc.objects.insert(n, o);
    }
}

fn replace_device(o: &mut Object, defaults: &[(&str, &str, ObjNum)]) -> usize {
    match o {
        Object::Name(n) => {
            for (_, dev, cs) in defaults {
                if n.as_slice() == dev.as_bytes() {
                    *o = Object::Ref(*cs);
                    return 1;
                }
            }
            0
        }
        Object::Array(a) => {
            let head = a.first().and_then(|x| x.as_name()).map(|x| x.to_vec());
            match head.as_deref() {
                Some(b"Indexed" | b"I" | b"Separation" | b"DeviceN" | b"Pattern") => a
                    .iter_mut()
                    .skip(1)
                    .map(|x| replace_device(x, defaults))
                    .sum(),
                _ => 0,
            }
        }
        Object::Dict(d) => {
            // DeviceN attributes: Process colour space and Colorants
            let mut n = 0;
            if let Some(Object::Dict(p)) = d.get_mut("Process")
                && let Some(cs) = p.get_mut("ColorSpace")
            {
                n += replace_device(cs, defaults);
            }
            if let Some(Object::Dict(c)) = d.get_mut("Colorants") {
                for (_, v) in c.0.iter_mut() {
                    n += replace_device(v, defaults);
                }
            }
            n
        }
        _ => 0,
    }
}

/// Visit every array inside an object (depth-first).
fn visit_arrays(o: &mut Object, f: &mut dyn FnMut(&mut Vec<Object>)) {
    match o {
        Object::Array(a) => {
            f(a);
            for x in a.iter_mut() {
                visit_arrays(x, f);
            }
        }
        Object::Dict(d) => d.0.iter_mut().for_each(|(_, v)| visit_arrays(v, f)),
        Object::Stream(s) => s.dict.0.iter_mut().for_each(|(_, v)| visit_arrays(v, f)),
        _ => {}
    }
}

/// Replace invalid embedded ICC profiles with generated ones of the same
/// number of components.
fn fix_icc_profiles(ctx: &mut Ctx) {
    let mut refs: Vec<ObjNum> = Vec::new();
    let nums: Vec<ObjNum> = ctx.doc.objects.keys().copied().collect();
    for n in &nums {
        let mut o = ctx.doc.objects.remove(n).unwrap();
        visit_arrays(&mut o, &mut |a| {
            if a.first().and_then(|x| x.as_name()) == Some(b"ICCBased")
                && let Some(Object::Ref(r)) = a.get(1)
            {
                refs.push(*r);
            }
        });
        ctx.doc.objects.insert(*n, o);
    }
    refs.sort_unstable();
    refs.dedup();
    for r in refs {
        let Some(Object::Stream(s)) = ctx.doc.get(r) else {
            continue;
        };
        let n = s.dict.get("N").and_then(|o| o.as_i64()).unwrap_or(0);
        let data = filters::decode_full(s);
        let info = data.as_deref().and_then(icc::info);
        let ok = info.as_ref().is_some_and(|i| {
            let ver_ok = if ctx.opts.part == 1 {
                i.major <= 2
            } else {
                (2..=4).contains(&i.major)
            };
            ver_ok
                && matches!(&i.class, b"scnr" | b"mntr" | b"prtr" | b"spac")
                && i.components > 0
                && (n == 0 || i.components as i64 == n)
        });
        if ok {
            if n == 0
                && let Some(Object::Stream(s)) = ctx.doc.get_mut(r)
            {
                s.dict.set("N", info.unwrap().components as i64);
            }
            continue;
        }
        let comps = if n > 0 {
            n
        } else {
            info.map(|i| i.components as i64).unwrap_or(3)
        };
        let prof = match comps {
            1 => icc::gray(),
            4 => icc::cmyk(),
            _ => icc::srgb(),
        };
        let mut ns = Stream::default();
        ns.dict
            .set("N", if matches!(comps, 1 | 4) { comps } else { 3 });
        filters::set_stream_data(&mut ns, &prof, &[]);
        ctx.doc.objects.insert(r, Object::Stream(ns));
        ctx.fix("replaced invalid ICC profile");
    }
}

/// All Separation colour spaces with the same colorant name must share the
/// alternate space and tint transform.
fn unify_separations(ctx: &mut Ctx) {
    let mut canon: std::collections::HashMap<Vec<u8>, (Object, Object)> =
        std::collections::HashMap::new();
    let nums: Vec<ObjNum> = ctx.doc.objects.keys().copied().collect();
    let mut changed = 0;
    // first pass: pick canonical alternate/tint per name, making them indirect
    let mut pending: Vec<(ObjNum, Object)> = Vec::new();
    for n in &nums {
        let mut o = ctx.doc.objects.remove(n).unwrap();
        let mut next_id = 0u32;
        visit_arrays(&mut o, &mut |a| {
            if a.len() >= 4
                && a[0].as_name() == Some(b"Separation")
                && let Some(name) = a[1].as_name().map(|x| x.to_vec())
            {
                match canon.get(&name) {
                    None => {
                        canon.insert(name, (a[2].clone(), a[3].clone()));
                    }
                    Some((alt, tint)) => {
                        if a[2] != *alt || a[3] != *tint {
                            a[2] = alt.clone();
                            a[3] = tint.clone();
                            changed += 1;
                        }
                    }
                }
            }
            let _ = &mut next_id;
        });
        pending.push((*n, o));
    }
    for (n, o) in pending {
        ctx.doc.objects.insert(n, o);
    }
    if changed > 0 {
        ctx.fix("unified Separation colour spaces with the same name");
    }
}

// --------------------------------------------------------------- metadata

fn fix_metadata(ctx: &mut Ctx) {
    let info_obj = ctx.doc.trailer.get("Info").cloned();
    let info = info_obj
        .as_ref()
        .and_then(|o| ctx.doc.resolve_dict(o))
        .cloned()
        .unwrap_or_default();
    let text = |k: &str| -> Option<String> {
        let s = info.get(k).map(|o| ctx.doc.resolve(o))?.as_string()?;
        let t = xmp::xml_clean(&xmp::decode_text(s))
            .trim_end_matches('\0')
            .to_string();
        if t.trim().is_empty() { None } else { Some(t) }
    };
    let date = |k: &str| -> Option<PdfDate> {
        let s = info.get(k).map(|o| ctx.doc.resolve(o))?.as_string()?;
        PdfDate::parse(&xmp::decode_text(s))
    };
    let producer = match text("Producer") {
        Some(p) if !p.contains("Aspic") => Some(format!("{p}; {}", ctx.opts.producer)),
        Some(p) => Some(p),
        None => Some(ctx.opts.producer.clone()),
    };
    let meta = Meta {
        title: text("Title"),
        author: text("Author"),
        subject: text("Subject"),
        keywords: text("Keywords"),
        creator: text("Creator"),
        producer,
        created: date("CreationDate"),
        modified: Some(PdfDate::now()),
        part: ctx.opts.part,
        conformance: ctx.opts.conformance,
        ..Default::default()
    };
    let mut meta = meta;
    if let (Some(fx), 3) = (&ctx.opts.facturx, ctx.opts.part) {
        let (ns, props, schema) = crate::attach::facturx_xmp(fx);
        meta.extra_namespaces = ns;
        meta.extra_props = props;
        meta.extension_schemas = schema;
    }
    // Rebuild Info to match the XMP exactly
    let mut ni = Dict::new();
    for (k, v) in info.iter() {
        let ks = String::from_utf8_lossy(k).into_owned();
        if matches!(
            ks.as_str(),
            "Title"
                | "Author"
                | "Subject"
                | "Keywords"
                | "Creator"
                | "Producer"
                | "CreationDate"
                | "ModDate"
                | "Trapped"
        ) {
            continue;
        }
        let v = ctx.doc.resolve(v).clone();
        if matches!(v, Object::String(_)) {
            ni.set_raw(k.clone(), v);
        }
    }
    let put = |ni: &mut Dict, k: &str, v: &Option<String>| {
        if let Some(v) = v {
            ni.set(k, Object::String(xmp::encode_text(v)));
        }
    };
    put(&mut ni, "Title", &meta.title);
    put(&mut ni, "Author", &meta.author);
    put(&mut ni, "Subject", &meta.subject);
    put(&mut ni, "Keywords", &meta.keywords);
    put(&mut ni, "Creator", &meta.creator);
    put(&mut ni, "Producer", &meta.producer);
    if let Some(d) = &meta.created {
        ni.set("CreationDate", Object::String(d.to_pdf().into_bytes()));
    }
    if let Some(d) = &meta.modified {
        ni.set("ModDate", Object::String(d.to_pdf().into_bytes()));
    }
    match info_obj {
        Some(Object::Ref(r)) if ctx.doc.objects.contains_key(&r) => {
            ctx.doc.objects.insert(r, Object::Dict(ni));
        }
        _ => {
            let r = ctx.doc.add(Object::Dict(ni));
            ctx.doc.trailer.set("Info", Object::Ref(r));
        }
    }
    let packet = xmp::build_packet(&meta);
    let mut s = Stream::default();
    s.dict.set("Type", Object::name("Metadata"));
    s.dict.set("Subtype", Object::name("XML"));
    s.dict.set("Length", packet.len() as i64);
    s.data = packet;
    let m = ctx.doc.add(Object::Stream(s));
    ctx.doc.catalog_mut().set("Metadata", Object::Ref(m));
    ctx.fix("wrote XMP metadata");
}
