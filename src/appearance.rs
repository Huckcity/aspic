//! Appearance streams for annotations that have none.

use crate::document::Document;
use crate::object::Dict;

/// Content for an annotation appearance in a form whose BBox is
/// [0 0 w h], where `rect` is the annotation rectangle.
pub fn generate(_doc: &Document, _d: &Dict, _sub: &[u8], _rect: [f64; 4]) -> Vec<u8> {
    Vec::new()
}
