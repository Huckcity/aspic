//! Embedded Type 1 and CFF simple fonts.

use crate::convert::Ctx;
use crate::object::{Dict, ObjNum};
use std::collections::BTreeSet;

pub fn fix_embedded_simple(ctx: &mut Ctx, n: ObjNum, d: &Dict, _fd: Option<&Dict>, _codes: &BTreeSet<u8>) {
    let _ = d;
    if ctx.opts.part != 1 {
        let fdn = super::descriptor_num(ctx, n);
        if super::remove_key(ctx, fdn, "CharSet") {
            ctx.fix("removed CharSet");
        }
    }
}
