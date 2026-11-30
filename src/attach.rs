//! Embedded files for PDF/A-3: existing attachments are made compliant
//! (AFRelationship, MIME subtype, AF arrays) and new ones can be added,
//! including a Factur-X / ZUGFeRD invoice with its XMP extension schema.

use crate::convert::Ctx;
use crate::filters;
use crate::object::{Dict, ObjNum, Object, Stream};
use crate::xmp::PdfDate;

#[derive(Clone, Debug)]
pub struct Attachment {
    pub name: String,
    pub data: Vec<u8>,
    pub mime: String,
    /// Source, Data, Alternative, Supplement, Unspecified
    pub relationship: String,
    pub description: String,
}

/// Factur-X / ZUGFeRD profile found in the invoice XML.
#[derive(Clone, Debug)]
pub struct FacturX {
    pub level: String,
    pub file_name: String,
}

pub fn mime_for(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "xml" => "text/xml",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "json" => "application/json",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "tif" | "tiff" => "image/tiff",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "zip" => "application/zip",
        "html" | "htm" => "text/html",
        "eml" => "message/rfc822",
        _ => "application/octet-stream",
    }
}

/// Detect the Factur-X / ZUGFeRD / XRechnung conformance level from the
/// guideline URN in a Cross Industry Invoice.
pub fn facturx_level(xml: &[u8]) -> Option<String> {
    let s = String::from_utf8_lossy(xml);
    if !s.contains("CrossIndustryInvoice") {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    let lvl = if lower.contains("xrechnung") {
        "XRECHNUNG"
    } else if lower.contains("urn:factur-x.eu:1p0:minimum")
        || lower.contains("zugferd.de:2p0:minimum")
    {
        "MINIMUM"
    } else if lower.contains("urn:factur-x.eu:1p0:basicwl")
        || lower.contains("zugferd.de:2p0:basicwl")
    {
        "BASIC WL"
    } else if lower.contains("1p0:basic") || lower.contains("zugferd.de:2p0:basic") {
        "BASIC"
    } else if lower.contains("1p0:extended") || lower.contains("zugferd.de:2p0:extended") {
        "EXTENDED"
    } else {
        "EN 16931"
    };
    Some(lvl.to_string())
}

fn file_spec(ctx: &mut Ctx, a: &Attachment) -> ObjNum {
    let mut ef = Stream::default();
    filters::set_stream_data(&mut ef, &a.data, &[]);
    ef.dict.set("Type", Object::name("EmbeddedFile"));
    ef.dict
        .set("Subtype", Object::Name(a.mime.as_bytes().to_vec()));
    let now = PdfDate::now().to_pdf();
    ef.dict.set("Params", crate::dict! { "Size" => a.data.len() as i64, "ModDate" => Object::String(now.into_bytes()) });
    let efn = ctx.doc.add(Object::Stream(ef));
    let mut fs = Dict::new();
    fs.set("Type", Object::name("Filespec"));
    fs.set("F", Object::String(crate::xmp::encode_text(&a.name)));
    fs.set("UF", Object::String(crate::xmp::encode_text(&a.name)));
    fs.set(
        "Desc",
        Object::String(crate::xmp::encode_text(&a.description)),
    );
    fs.set(
        "AFRelationship",
        Object::Name(a.relationship.as_bytes().to_vec()),
    );
    fs.set(
        "EF",
        crate::dict! { "F" => Object::Ref(efn), "UF" => Object::Ref(efn) },
    );
    ctx.doc.add(Object::Dict(fs))
}

/// Make existing embedded files PDF/A-3 compliant and add new ones.
pub fn fix_embedded_files(ctx: &mut Ctx, new: &[Attachment]) {
    if ctx.opts.part != 3 {
        return;
    }
    let mut specs: Vec<ObjNum> = Vec::new();
    // existing file specifications with embedded files
    let nums: Vec<ObjNum> = ctx.doc.objects.keys().copied().collect();
    for n in nums {
        let Some(d) = ctx.doc.get(n).and_then(|o| o.as_dict()).cloned() else {
            continue;
        };
        if !(d.is_type("Filespec") || d.has("EF")) || !d.has("EF") {
            continue;
        }
        let mut d = d;
        let name = d
            .get("UF")
            .or_else(|| d.get("F"))
            .and_then(|o| ctx.doc.resolve(o).as_string())
            .map(crate::xmp::decode_text)
            .unwrap_or_else(|| format!("attachment-{n}"));
        if !d.has("F") {
            d.set("F", Object::String(crate::xmp::encode_text(&name)));
        }
        if !d.has("UF") {
            d.set("UF", Object::String(crate::xmp::encode_text(&name)));
        }
        if !d.has("AFRelationship") {
            d.set("AFRelationship", Object::name("Unspecified"));
        }
        d.set("Type", Object::name("Filespec"));
        // embedded file streams need a MIME subtype
        if let Some(ef) = d.get("EF").and_then(|o| ctx.doc.resolve_dict(o)).cloned() {
            for (_, v) in ef.iter() {
                if let Object::Ref(r) = v
                    && let Some(Object::Stream(s)) = ctx.doc.get_mut(*r)
                {
                    if s.dict.name("Subtype").is_none() {
                        s.dict
                            .set("Subtype", Object::Name(mime_for(&name).as_bytes().to_vec()));
                    }
                    s.dict.set("Type", Object::name("EmbeddedFile"));
                }
            }
        }
        ctx.doc.objects.insert(n, Object::Dict(d));
        specs.push(n);
        ctx.fix("made embedded file PDF/A-3 compliant");
    }
    for a in new {
        let n = file_spec(ctx, a);
        specs.push(n);
        // add to the EmbeddedFiles name tree
        let names_obj = ctx.doc.catalog().get("Names").cloned();
        let mut names = names_obj
            .as_ref()
            .and_then(|o| ctx.doc.resolve_dict(o))
            .cloned()
            .unwrap_or_default();
        let mut tree = names
            .get("EmbeddedFiles")
            .and_then(|o| ctx.doc.resolve_dict(o))
            .cloned()
            .unwrap_or_default();
        let mut arr = tree
            .get("Names")
            .and_then(|o| ctx.doc.resolve(o).as_array().cloned())
            .unwrap_or_default();
        if tree.has("Kids") {
            // keep it simple: flatten into a single leaf
            let mut stack: Vec<Object> = tree
                .get("Kids")
                .and_then(|o| ctx.doc.resolve(o).as_array().cloned())
                .unwrap_or_default();
            while let Some(k) = stack.pop() {
                if let Some(kd) = ctx.doc.resolve_dict(&k) {
                    if let Some(a2) = kd.get("Names").and_then(|o| ctx.doc.resolve(o).as_array()) {
                        arr.extend(a2.iter().cloned());
                    }
                    if let Some(k2) = kd.get("Kids").and_then(|o| ctx.doc.resolve(o).as_array()) {
                        stack.extend(k2.iter().cloned());
                    }
                }
            }
            tree.remove("Kids");
        }
        arr.push(Object::String(crate::xmp::encode_text(&a.name)));
        arr.push(Object::Ref(n));
        // name trees must be sorted by key
        let mut pairs: Vec<(Vec<u8>, Object)> = arr
            .chunks(2)
            .filter(|c| c.len() == 2)
            .filter_map(|c| Some((c[0].as_string()?.to_vec(), c[1].clone())))
            .collect();
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
        let flat: Vec<Object> = pairs
            .into_iter()
            .flat_map(|(k, v)| [Object::String(k), v])
            .collect();
        tree.set("Names", Object::Array(flat));
        tree.remove("Limits");
        names.set("EmbeddedFiles", tree);
        match names_obj {
            Some(Object::Ref(r)) => {
                ctx.doc.objects.insert(r, Object::Dict(names));
            }
            _ => ctx.doc.catalog_mut().set("Names", names),
        }
        ctx.fix("attached file");
    }
    if !specs.is_empty() {
        let mut af = ctx
            .doc
            .catalog()
            .get("AF")
            .and_then(|o| ctx.doc.resolve(o).as_array().cloned())
            .unwrap_or_default();
        for s in specs {
            if !af.contains(&Object::Ref(s)) {
                af.push(Object::Ref(s));
            }
        }
        ctx.doc.catalog_mut().set("AF", Object::Array(af));
    }
}

/// XMP pieces for Factur-X.
pub fn facturx_xmp(fx: &FacturX) -> (Vec<(String, String)>, String, String) {
    let ns = vec![(
        "fx".to_string(),
        "urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#".to_string(),
    )];
    let props = format!(
        "<fx:DocumentType>INVOICE</fx:DocumentType>\n<fx:DocumentFileName>{}</fx:DocumentFileName>\n<fx:Version>1.0</fx:Version>\n<fx:ConformanceLevel>{}</fx:ConformanceLevel>\n",
        crate::xmp::xml_escape(&fx.file_name),
        crate::xmp::xml_escape(&fx.level)
    );
    let prop = |name: &str, desc: &str| {
        format!(
            "<rdf:li rdf:parseType=\"Resource\"><pdfaProperty:name>{name}</pdfaProperty:name><pdfaProperty:valueType>Text</pdfaProperty:valueType><pdfaProperty:category>external</pdfaProperty:category><pdfaProperty:description>{desc}</pdfaProperty:description></rdf:li>\n"
        )
    };
    let schema = format!(
        "<rdf:Description rdf:about=\"\" xmlns:pdfaExtension=\"http://www.aiim.org/pdfa/ns/extension/\" xmlns:pdfaSchema=\"http://www.aiim.org/pdfa/ns/schema#\" xmlns:pdfaProperty=\"http://www.aiim.org/pdfa/ns/property#\">\n<pdfaExtension:schemas><rdf:Bag><rdf:li rdf:parseType=\"Resource\">\n<pdfaSchema:schema>Factur-X PDFA Extension Schema</pdfaSchema:schema>\n<pdfaSchema:namespaceURI>urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#</pdfaSchema:namespaceURI>\n<pdfaSchema:prefix>fx</pdfaSchema:prefix>\n<pdfaSchema:property><rdf:Seq>\n{}{}{}{}</rdf:Seq></pdfaSchema:property>\n</rdf:li></rdf:Bag></pdfaExtension:schemas>\n</rdf:Description>\n",
        prop("DocumentFileName", "The name of the embedded XML document"),
        prop(
            "DocumentType",
            "The type of the hybrid document in capital letters, e.g. INVOICE or ORDER"
        ),
        prop(
            "Version",
            "The actual version of the standard applying to the embedded XML document"
        ),
        prop(
            "ConformanceLevel",
            "The conformance level of the embedded XML document"
        )
    );
    (ns, props, schema)
}
