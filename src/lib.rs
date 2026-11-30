//! Aspic: convert PDF files to PDF/A.

pub mod appearance;
pub mod content;
pub mod convert;
pub mod crypt;
pub mod document;
pub mod filters;
pub mod fonts;
pub mod icc;
pub mod lexer;
pub mod object;
pub mod writer;
pub mod xmp;

pub use convert::{Options, Report, convert};
pub use document::Document;
pub use object::{Dict, Object, Stream};
