//! Aspic: convert PDF files to PDF/A.

pub mod appearance;
pub mod attach;
pub mod content;
pub mod convert;
pub mod crypt;
pub mod document;
pub mod filters;
pub mod fonts;
pub mod icc;
pub mod jpx;
pub mod lexer;
pub mod object;
pub mod textfix;
pub mod writer;
#[cfg(target_arch = "wasm32")]
pub mod wasm;
pub mod xmp;

pub use convert::{Options, Report, convert};
pub use document::Document;
pub use object::{Dict, Object, Stream};

/// Format a number the way it is written in PDF syntax.
pub fn lexer_fmt(v: f64) -> String {
    let mut out = Vec::new();
    writer::write_real(&mut out, v);
    String::from_utf8(out).unwrap_or_default()
}
