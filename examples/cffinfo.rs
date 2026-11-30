// Debug: widths of a CFF font program inside a PDF FontFile3 stream object.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = std::fs::read(&a[1]).unwrap();
    let doc = aspic::Document::load(&data).unwrap();
    let n: u32 = a[2].parse().unwrap();
    let s = doc.get(n).unwrap().as_stream().unwrap();
    let raw = aspic::filters::decode_full(s).unwrap();
    let c = aspic::fonts::cff::Cff::parse(&raw).unwrap();
    let enc = c.builtin_encoding();
    for code in a[3..].iter().map(|x| x.parse::<usize>().unwrap()) {
        let name = enc.as_ref().and_then(|e| e[code].clone());
        let gid = name.as_deref().and_then(|nm| c.gid_by_name(nm));
        println!(
            "code {code} name {:?} gid {:?} width {:?} scale {}",
            name,
            gid,
            gid.and_then(|g| c.width(g)),
            c.scale(0)
        );
    }
}
