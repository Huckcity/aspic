//! WebAssembly entry points for the browser app.

use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = Date, js_name = now)]
    fn date_now() -> f64;
}

pub fn js_now() -> f64 {
    date_now()
}

#[wasm_bindgen]
pub struct Converted {
    pdf: Vec<u8>,
    report: String,
}

#[wasm_bindgen]
impl Converted {
    #[wasm_bindgen(getter)]
    pub fn pdf(&self) -> Vec<u8> {
        self.pdf.clone()
    }
    #[wasm_bindgen(getter)]
    pub fn report(&self) -> String {
        self.report.clone()
    }
}

/// Convert `data` to PDF/A. `level` is "b" or "u". `invoice` is an optional
/// Factur-X / ZUGFeRD XML to embed (forces part 3).
#[wasm_bindgen]
pub fn convert(
    data: &[u8],
    part: u8,
    level: &str,
    password: &str,
    invoice: Option<Vec<u8>>,
) -> Result<Converted, JsValue> {
    let mut opts = crate::Options {
        part: part.clamp(1, 3),
        system_fonts: false,
        password: password.to_string(),
        ..Default::default()
    };
    opts.conformance = if level.eq_ignore_ascii_case("u") && opts.part != 1 {
        'U'
    } else {
        'B'
    };
    if let Some(xml) = invoice {
        let level = crate::attach::facturx_level(&xml).ok_or_else(|| {
            JsValue::from_str("The XML file is not a Factur-X / ZUGFeRD invoice.")
        })?;
        let name = if level == "XRECHNUNG" {
            "xrechnung.xml"
        } else {
            "factur-x.xml"
        }
        .to_string();
        let rel = if level == "MINIMUM" || level == "BASIC WL" {
            "Data"
        } else {
            "Alternative"
        };
        opts.attachments.push(crate::attach::Attachment {
            name: name.clone(),
            data: xml,
            mime: "text/xml".into(),
            relationship: rel.into(),
            description: "Factur-X/ZUGFeRD invoice".into(),
        });
        opts.facturx = Some(crate::attach::FacturX {
            level,
            file_name: name,
        });
        opts.part = 3;
    }
    match crate::convert(data, &opts) {
        Ok((pdf, rep)) => Ok(Converted {
            pdf,
            report: rep.to_json(),
        }),
        Err(e) => Err(JsValue::from_str(&e.to_string())),
    }
}

#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
