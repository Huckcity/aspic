//! Aspic: convert PDF files to PDF/A.

#![allow(
    clippy::while_let_loop,
    clippy::manual_filter,
    clippy::unnecessary_fold,
    clippy::explicit_counter_loop,
    clippy::needless_range_loop,
    clippy::should_implement_trait,
    clippy::filter_map_bool_then
)]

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
#[cfg(target_arch = "wasm32")]
pub mod wasm;
pub mod writer;
pub mod xmp;

pub use convert::{ConvertError, Options, Report, convert};
pub use document::Document;
pub use object::{Dict, Object, Stream};

/// Format a number the way it is written in PDF syntax.
pub fn lexer_fmt(v: f64) -> String {
    let mut out = Vec::new();
    writer::write_real(&mut out, v);
    String::from_utf8(out).unwrap_or_default()
}
