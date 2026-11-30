//! Appearance streams for annotations that have none. PDF/A requires every
//! visible annotation to carry its own appearance, so a viewer never has to
//! improvise one. Geometry comes from the annotation dictionary itself.

use crate::document::Document;
use crate::lexer_fmt as f;
use crate::object::{Dict, Object};

pub struct Appearance {
    pub content: Vec<u8>,
    pub resources: Dict,
}

fn nums(doc: &Document, o: Option<&Object>) -> Vec<f64> {
    o.map(|o| doc.resolve(o))
        .and_then(|o| o.as_array())
        .map(|a| a.iter().filter_map(|x| doc.resolve(x).as_f64()).collect())
        .unwrap_or_default()
}

fn colour_op(c: &[f64], stroke: bool) -> String {
    let (g, rgb, k) = if stroke {
        ("G", "RG", "K")
    } else {
        ("g", "rg", "k")
    };
    match c.len() {
        1 => format!("{} {g}", f(c[0])),
        3 => format!("{} {} {} {rgb}", f(c[0]), f(c[1]), f(c[2])),
        4 => format!("{} {} {} {} {k}", f(c[0]), f(c[1]), f(c[2]), f(c[3])),
        _ => String::new(),
    }
}

fn border_width(doc: &Document, d: &Dict) -> f64 {
    if let Some(bs) = d.get("BS").and_then(|o| doc.resolve_dict(o))
        && let Some(w) = bs.get("W").and_then(|o| doc.resolve(o).as_f64())
    {
        return w;
    }
    let b = nums(doc, d.get("Border"));
    if b.len() >= 3 {
        return b[2];
    }
    1.0
}

fn ellipse(x0: f64, y0: f64, x1: f64, y1: f64) -> String {
    let (cx, cy) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    let (rx, ry) = ((x1 - x0) / 2.0, (y1 - y0) / 2.0);
    let k = 0.552_284_75;
    format!(
        "{} {} m {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c {} {} {} {} {} {} c h",
        f(cx + rx),
        f(cy),
        f(cx + rx),
        f(cy + k * ry),
        f(cx + k * rx),
        f(cy + ry),
        f(cx),
        f(cy + ry),
        f(cx - k * rx),
        f(cy + ry),
        f(cx - rx),
        f(cy + k * ry),
        f(cx - rx),
        f(cy),
        f(cx - rx),
        f(cy - k * ry),
        f(cx - k * rx),
        f(cy - ry),
        f(cx),
        f(cy - ry),
        f(cx + k * rx),
        f(cy - ry),
        f(cx + rx),
        f(cy - k * ry),
        f(cx + rx),
        f(cy)
    )
}

/// Content for an annotation appearance in a form whose BBox is
/// [0 0 w h], where `rect` is the annotation rectangle.
pub fn generate(doc: &Document, d: &Dict, sub: &[u8], rect: [f64; 4]) -> Vec<u8> {
    build(doc, d, sub, rect).content
}

pub fn build(doc: &Document, d: &Dict, sub: &[u8], rect: [f64; 4]) -> Appearance {
    let (ox, oy) = (rect[0], rect[1]);
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    let c = nums(doc, d.get("C"));
    let ic = nums(doc, d.get("IC"));
    let bw = border_width(doc, d);
    let ca = d
        .get("CA")
        .and_then(|o| doc.resolve(o).as_f64())
        .unwrap_or(1.0);
    let mut s = String::new();
    let mut res = Dict::new();
    let mut gs = Dict::new();
    if ca < 1.0 {
        gs.set("CA", Object::Real(ca));
        gs.set("ca", Object::Real(ca));
    }
    let pt = |x: f64, y: f64| format!("{} {}", f(x - ox), f(y - oy));
    match sub {
        b"Square" | b"Circle" => {
            let rd = nums(doc, d.get("RD"));
            let (l, b, r, t) = if rd.len() == 4 {
                (rd[0], rd[3], rd[2], rd[1])
            } else {
                (0.0, 0.0, 0.0, 0.0)
            };
            let (x0, y0, x1, y1) = (
                l + bw / 2.0,
                b + bw / 2.0,
                w - r - bw / 2.0,
                h - t - bw / 2.0,
            );
            if x1 > x0 && y1 > y0 {
                let path = if sub == b"Square" {
                    format!("{} {} {} {} re", f(x0), f(y0), f(x1 - x0), f(y1 - y0))
                } else {
                    ellipse(x0, y0, x1, y1)
                };
                let fill = !ic.is_empty();
                let stroke = !c.is_empty() && bw > 0.0;
                if fill || stroke {
                    s.push_str(&format!("{} w\n", f(bw)));
                    if fill {
                        s.push_str(&colour_op(&ic, false));
                        s.push('\n');
                    }
                    if stroke {
                        s.push_str(&colour_op(&c, true));
                        s.push('\n');
                    }
                    s.push_str(&path);
                    s.push_str(match (fill, stroke) {
                        (true, true) => " B\n",
                        (true, false) => " f\n",
                        _ => " S\n",
                    });
                }
            }
        }
        b"Line" => {
            let l = nums(doc, d.get("L"));
            if l.len() == 4 && !c.is_empty() {
                s.push_str(&format!(
                    "{} w 1 J\n{}\n{} m {} l S\n",
                    f(bw),
                    colour_op(&c, true),
                    pt(l[0], l[1]),
                    pt(l[2], l[3])
                ));
            }
        }
        b"PolyLine" | b"Polygon" => {
            let v = nums(doc, d.get("Vertices"));
            if v.len() >= 4 {
                let mut p = format!("{} m", pt(v[0], v[1]));
                for xy in v[2..].chunks(2) {
                    if xy.len() == 2 {
                        p.push_str(&format!(" {} l", pt(xy[0], xy[1])));
                    }
                }
                let fill = sub == b"Polygon" && !ic.is_empty();
                s.push_str(&format!("{} w 1 j\n", f(bw)));
                if fill {
                    s.push_str(&colour_op(&ic, false));
                    s.push('\n');
                }
                if !c.is_empty() {
                    s.push_str(&colour_op(&c, true));
                    s.push('\n');
                }
                if sub == b"Polygon" {
                    p.push_str(" h");
                }
                s.push_str(&p);
                s.push_str(if fill && !c.is_empty() {
                    " B\n"
                } else if fill {
                    " f\n"
                } else {
                    " S\n"
                });
            }
        }
        b"Ink" => {
            if let Some(Object::Array(lists)) = d.get("InkList").map(|o| doc.resolve(o).clone())
                && !c.is_empty()
            {
                s.push_str(&format!("{} w 1 J 1 j\n{}\n", f(bw), colour_op(&c, true)));
                for l in lists {
                    let v = nums(doc, Some(&l));
                    if v.len() >= 2 {
                        s.push_str(&format!("{} m", pt(v[0], v[1])));
                        if v.len() == 2 {
                            s.push_str(&format!(" {} l", pt(v[0], v[1])));
                        }
                        for xy in v[2..].chunks(2) {
                            if xy.len() == 2 {
                                s.push_str(&format!(" {} l", pt(xy[0], xy[1])));
                            }
                        }
                        s.push_str(" S\n");
                    }
                }
            }
        }
        b"Highlight" | b"Underline" | b"StrikeOut" | b"Squiggly" => {
            let q = nums(doc, d.get("QuadPoints"));
            let col = if c.is_empty() {
                vec![1.0, 1.0, 0.0]
            } else {
                c.clone()
            };
            if sub == b"Highlight" {
                gs.set("BM", Object::name("Multiply"));
                s.push_str(&colour_op(&col, false));
                s.push('\n');
            } else {
                s.push_str(&colour_op(&col, true));
                s.push('\n');
            }
            for quad in q.chunks(8) {
                if quad.len() < 8 {
                    break;
                }
                // x1y1 x2y2 = top edge, x3y3 x4y4 = bottom edge
                let (tl, tr, bl, br) = (
                    (quad[0], quad[1]),
                    (quad[2], quad[3]),
                    (quad[4], quad[5]),
                    (quad[6], quad[7]),
                );
                let qh = ((tl.1 - bl.1).powi(2) + (tl.0 - bl.0).powi(2)).sqrt();
                match sub {
                    b"Highlight" => s.push_str(&format!(
                        "{} m {} l {} l {} l h f\n",
                        pt(bl.0, bl.1),
                        pt(br.0, br.1),
                        pt(tr.0, tr.1),
                        pt(tl.0, tl.1)
                    )),
                    b"Underline" => {
                        let lw = (qh / 16.0).max(0.5);
                        let off = lw;
                        s.push_str(&format!(
                            "{} w {} m {} l S\n",
                            f(lw),
                            pt(bl.0, bl.1 + off),
                            pt(br.0, br.1 + off)
                        ));
                    }
                    b"StrikeOut" => {
                        let lw = (qh / 16.0).max(0.5);
                        let my =
                            |a: (f64, f64), b: (f64, f64)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
                        let (l, r) = (my(tl, bl), my(tr, br));
                        s.push_str(&format!(
                            "{} w {} m {} l S\n",
                            f(lw),
                            pt(l.0, l.1),
                            pt(r.0, r.1)
                        ));
                    }
                    _ => {
                        let lw = (qh / 24.0).max(0.5);
                        let step = (qh / 6.0).max(1.0);
                        let mut x = bl.0;
                        let mut up = true;
                        s.push_str(&format!("{} w {} m", f(lw), pt(bl.0, bl.1 + step / 2.0)));
                        while x < br.0 {
                            x += step;
                            let y = bl.1 + if up { step } else { 0.0 };
                            s.push_str(&format!(" {} l", pt(x.min(br.0), y)));
                            up = !up;
                        }
                        s.push_str(" S\n");
                    }
                }
            }
        }
        b"Text" => {
            // a sticky-note icon scaled into the rectangle
            let col = if c.is_empty() {
                vec![1.0, 0.82, 0.0]
            } else {
                c.clone()
            };
            let sz = w.min(h);
            let k = sz / 20.0;
            s.push_str(&format!(
                "{}\n0 G {} w\n{} {} {} {} re B\n",
                colour_op(&col, false),
                f(0.6 * k),
                f(1.0 * k),
                f(h - 19.0 * k),
                f(18.0 * k),
                f(18.0 * k)
            ));
            for i in 0..4 {
                let y = h - (6.0 + 3.5 * i as f64) * k;
                s.push_str(&format!(
                    "{} {} m {} {} l S\n",
                    f(4.0 * k),
                    f(y),
                    f(16.0 * k),
                    f(y)
                ));
            }
        }
        b"Caret" => {
            let col = if c.is_empty() { vec![0.0] } else { c.clone() };
            s.push_str(&format!(
                "{}\n0 0 m {} {} l {} 0 l h f\n",
                colour_op(&col, false),
                f(w / 2.0),
                f(h),
                f(w)
            ));
        }
        _ => {
            // Stamp, FreeText border etc.: a border in the annotation colour
            if !c.is_empty() && bw > 0.0 && w > bw && h > bw {
                s.push_str(&format!(
                    "{} w {}\n{} {} {} {} re S\n",
                    f(bw),
                    colour_op(&c, true),
                    f(bw / 2.0),
                    f(bw / 2.0),
                    f(w - bw),
                    f(h - bw)
                ));
            }
        }
    }
    let mut content = String::new();
    if !gs.is_empty() {
        res.set("ExtGState", crate::dict! { "G0" => Object::Dict(gs) });
        content.push_str("/G0 gs\n");
    }
    content.push_str(&s);
    Appearance {
        content: content.into_bytes(),
        resources: res,
    }
}
