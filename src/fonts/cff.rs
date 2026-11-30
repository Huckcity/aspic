//! CFF (Type 1C / CID-keyed) fonts.

use crate::convert::Ctx;
use crate::object::ObjNum;
use std::collections::BTreeSet;

pub fn fix_cid_cff(_ctx: &mut Ctx, _desc: ObjNum, _fdn: ObjNum, _cids: &BTreeSet<u32>, _width_of: &dyn Fn(u32) -> f64) {}
