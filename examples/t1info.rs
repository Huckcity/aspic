// Debug: widths of a Type 1 font program (FontFile stream object).
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = std::fs::read(&a[1]).unwrap();
    let doc = aspic::Document::load(&data).unwrap();
    let s = doc.get(a[2].parse().unwrap()).unwrap().as_stream().unwrap();
    let raw = aspic::filters::decode_full(s).unwrap();
    let l1 = s
        .dict
        .get("Length1")
        .and_then(|o| o.as_i64())
        .map(|v| v as usize);
    let t = aspic::fonts::type1::Type1::parse(&raw, l1).unwrap();
    println!(
        "glyphs {} lenIV {} scale {}",
        t.glyphs.len(),
        t.len_iv,
        t.scale
    );
    for g in &a[3..] {
        println!("{g}: {:?}", t.width(g));
    }
    for (n, cs) in t.glyphs.iter().take(3) {
        println!("{n} {:?}", &cs[..cs.len().min(12)]);
    }
}
