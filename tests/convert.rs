//! End-to-end conversions of synthetic PDFs that exercise each repair.
//! CI needs no corpus: every input is generated here.

use aspic::{Document, Object, Options};

/// Build a PDF from object bodies (1-based), catalog is object 1.
fn pdf(objs: &[&[u8]]) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offs = Vec::new();
    for (i, o) in objs.iter().enumerate() {
        offs.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
        out.extend_from_slice(o);
        out.extend_from_slice(b"\nendobj\n");
    }
    let x = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).as_bytes());
    for o in offs {
        out.extend_from_slice(format!("{o:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{x}\n%%EOF\n",
            objs.len() + 1
        )
        .as_bytes(),
    );
    out
}

fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut v = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    v.extend_from_slice(data);
    v.extend_from_slice(b"\nendstream");
    v
}

fn simple_doc(content: &[u8], resources: &str, extra_page: &str) -> Vec<u8> {
    let c = stream("", content);
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 200] /Contents 4 0 R /Resources {resources} {extra_page} >>"
    );
    pdf(&[
        b"<< /Type /Catalog /Pages 2 0 R >>",
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        page.as_bytes(),
        &c,
    ])
}

fn convert(input: &[u8], opts: &Options) -> Document {
    let (out, _rep) = aspic::convert(input, opts).expect("conversion failed");
    Document::load(&out).expect("output does not parse")
}

fn find(doc: &Document, pred: impl Fn(&aspic::Dict) -> bool) -> Vec<&aspic::Dict> {
    doc.objects
        .values()
        .filter_map(|o| o.as_dict())
        .filter(|d| pred(d))
        .collect()
}

#[test]
fn standard_font_gets_embedded_with_matching_widths() {
    let input = simple_doc(
        b"BT /F1 24 Tf 20 100 Td (Hello archive) Tj ET",
        "<< /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >>",
        "",
    );
    let doc = convert(&input, &Options::default());
    let fonts = find(&doc, |d| {
        d.is_type("Font") && d.name("BaseFont") == Some(b"Helvetica")
    });
    assert_eq!(fonts.len(), 1);
    let f = fonts[0];
    assert_eq!(f.name("Subtype"), Some(&b"TrueType"[..]));
    let fd = doc.resolve_dict(f.get("FontDescriptor").unwrap()).unwrap();
    assert!(fd.has("FontFile2"), "font program embedded");
    // Helvetica 'H' is 722 units wide in the standard metrics
    let first = f.get("FirstChar").unwrap().as_i64().unwrap();
    let widths = doc.resolve(f.get("Widths").unwrap()).as_array().unwrap();
    assert_eq!(widths[(b'H' as i64 - first) as usize].as_f64(), Some(722.0));
    assert!(f.has("ToUnicode"));
}

#[test]
fn catalog_gets_pdfa_metadata_and_output_intent() {
    let input = simple_doc(b"0 0 1 rg 10 10 100 100 re f", "<< >>", "");
    let doc = convert(&input, &Options::default());
    let cat = doc.catalog();
    let ois = doc
        .resolve(cat.get("OutputIntents").unwrap())
        .as_array()
        .unwrap();
    let oi = doc.resolve_dict(&ois[0]).unwrap();
    assert_eq!(oi.name("S"), Some(&b"GTS_PDFA1"[..]));
    let meta = doc
        .resolve(cat.get("Metadata").unwrap())
        .as_stream()
        .unwrap();
    let xml = String::from_utf8_lossy(&meta.data);
    assert!(xml.contains("<pdfaid:part>2</pdfaid:part>"));
    assert!(xml.contains("<pdfaid:conformance>B</pdfaid:conformance>"));
}

#[test]
fn cmyk_content_gets_default_cmyk_space() {
    let input = simple_doc(b"0 0 0 1 k 10 10 100 100 re f", "<< >>", "");
    let doc = convert(&input, &Options::default());
    let page = doc.get(doc.pages()[0]).unwrap().as_dict().unwrap();
    let res = doc.resolve_dict(page.get("Resources").unwrap()).unwrap();
    let cs = doc.resolve_dict(res.get("ColorSpace").unwrap()).unwrap();
    assert!(cs.has("DefaultCMYK"));
}

#[test]
fn javascript_and_forbidden_actions_are_removed() {
    let page_extra = "/AA << /O << /S /JavaScript /JS (app.alert(1)) >> >>";
    let mut input = simple_doc(b"", "<< >>", page_extra);
    // catalog OpenAction JavaScript
    let s = String::from_utf8_lossy(&input).replace(
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Catalog /Pages 2 0 R /OpenAction << /S /JavaScript /JS (x) >> >>",
    );
    input = s.into_bytes();
    // fix the xref offsets by regenerating via load+write is not needed: the loader repairs
    let doc = convert(&input, &Options::default());
    assert!(!doc.catalog().has("OpenAction"));
    let page = doc.get(doc.pages()[0]).unwrap().as_dict().unwrap();
    assert!(!page.has("AA"));
}

#[test]
fn annotation_without_appearance_gets_one() {
    let annot = "/Annots [<< /Type /Annot /Subtype /Square /Rect [10 10 110 60] /C [1 0 0] /Border [0 0 2] >>]";
    let input = simple_doc(b"", "<< >>", annot);
    let doc = convert(&input, &Options::default());
    let a = find(&doc, |d| d.name("Subtype") == Some(b"Square"));
    let ap = doc.resolve_dict(a[0].get("AP").unwrap()).unwrap();
    let n = doc.resolve(ap.get("N").unwrap()).as_stream().unwrap();
    let data = aspic::filters::decode_full(n).unwrap();
    let ops: Vec<String> = aspic::content::parse(&data)
        .iter()
        .map(|o| String::from_utf8_lossy(&o.op).into_owned())
        .collect();
    assert!(
        ops.contains(&"re".to_string()) && ops.contains(&"S".to_string()),
        "{ops:?}"
    );
    assert_eq!(
        a[0].get("F").unwrap().as_i64().unwrap() & 4,
        4,
        "print flag set"
    );
}

#[test]
fn broken_xref_is_rebuilt() {
    let mut input = simple_doc(
        b"BT /F1 12 Tf (x) Tj ET",
        "<< /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Courier >> >> >>",
        "",
    );
    // corrupt startxref
    let n = input.len();
    let tail = String::from_utf8_lossy(&input[n - 40..]).replace("startxref\n", "startxref\n9");
    input.truncate(n - 40);
    input.extend_from_slice(tail.as_bytes());
    let (out, rep) = aspic::convert(&input, &Options::default()).unwrap();
    assert!(rep.repaired);
    assert_eq!(Document::load(&out).unwrap().pages().len(), 1);
}

#[test]
fn part1_has_no_transparency_and_single_cmap() {
    let gs = "<< /ExtGState << /G0 << /Type /ExtGState /CA 0.5 /ca 0.5 /BM /Multiply >> >> /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >> >> >>";
    let input = simple_doc(b"/G0 gs BT /F1 12 Tf (abc) Tj ET", gs, "");
    let opts = Options {
        part: 1,
        ..Default::default()
    };
    let (out, _) = aspic::convert(&input, &opts).unwrap();
    assert!(out.starts_with(b"%PDF-1.4"));
    let doc = Document::load(&out).unwrap();
    for g in find(&doc, |d| d.is_type("ExtGState")) {
        assert_eq!(g.get("ca").and_then(|o| o.as_f64()), Some(1.0));
        assert_eq!(g.name("BM"), Some(&b"Normal"[..]));
    }
    let f = find(&doc, |d| d.is_type("Font"))[0];
    let fd = doc.resolve_dict(f.get("FontDescriptor").unwrap()).unwrap();
    let ff = doc
        .resolve(fd.get("FontFile2").unwrap())
        .as_stream()
        .unwrap();
    let prog = aspic::filters::decode_full(ff).unwrap();
    let tt = aspic::fonts::truetype::TtFont::parse(&prog).unwrap();
    assert_eq!(tt.cmaps().len(), 1);
}

#[test]
fn facturx_invoice_is_embedded_in_part3() {
    let xml = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/factur-x.xml"
    ))
    .unwrap();
    let level = aspic::attach::facturx_level(&xml).unwrap();
    assert_eq!(level, "EN 16931");
    let opts = Options {
        part: 3,
        attachments: vec![aspic::attach::Attachment {
            name: "factur-x.xml".into(),
            data: xml,
            mime: "text/xml".into(),
            relationship: "Alternative".into(),
            description: "invoice".into(),
        }],
        facturx: Some(aspic::attach::FacturX {
            level,
            file_name: "factur-x.xml".into(),
        }),
        ..Default::default()
    };
    let doc = convert(&simple_doc(b"", "<< >>", ""), &opts);
    let af = doc
        .resolve(doc.catalog().get("AF").unwrap())
        .as_array()
        .unwrap();
    let fs = doc.resolve_dict(&af[0]).unwrap();
    assert_eq!(fs.name("AFRelationship"), Some(&b"Alternative"[..]));
    let meta = doc
        .resolve(doc.catalog().get("Metadata").unwrap())
        .as_stream()
        .unwrap();
    let x = String::from_utf8_lossy(&meta.data);
    assert!(x.contains("<fx:ConformanceLevel>EN 16931</fx:ConformanceLevel>"));
    assert!(x.contains("<pdfaid:part>3</pdfaid:part>"));
}

#[test]
fn level_u_maps_every_code_to_unicode() {
    let input = simple_doc(
        b"BT /F1 12 Tf (\\001\\002) Tj ET",
        "<< /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Wingdings >> >> >>",
        "",
    );
    let opts = Options {
        conformance: 'U',
        ..Default::default()
    };
    let doc = convert(&input, &opts);
    let f = find(&doc, |d| d.is_type("Font"))[0];
    let tu = doc
        .resolve(f.get("ToUnicode").unwrap())
        .as_stream()
        .unwrap();
    let cm = aspic::fonts::cmap::CMap::parse(&aspic::filters::decode_full(tu).unwrap());
    assert!(cm.bf.contains_key(&1) && cm.bf.contains_key(&2));
}

#[test]
fn output_object_is_null_free_and_reloads() {
    let input = simple_doc(b"q 1 0 0 1 0 0 cm Q", "<< >>", "");
    let (out, _) = aspic::convert(&input, &Options::default()).unwrap();
    let doc = Document::load(&out).unwrap();
    assert!(doc.objects.values().all(|o| !matches!(o, Object::Null)));
    assert!(!doc.repaired, "Aspic's own output parses without repair");
}

#[test]
fn convert_error_is_a_std_error() {
    // `?` into Box<dyn Error> needs ConvertError: std::error::Error (#5).
    fn run(input: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let (pdf, _) = aspic::convert(input, &Options::default())?;
        Ok(pdf)
    }
    let err = run(b"plain text, not a PDF").unwrap_err();
    assert_eq!(err.to_string(), "not a PDF file");
    let inner = err.source().expect("the load error is the source");
    assert_eq!(inner.to_string(), "not a PDF file");
    let typed = err
        .downcast_ref::<aspic::ConvertError>()
        .expect("downcasts to ConvertError");
    assert!(matches!(typed, aspic::ConvertError::Load(_)));
}
