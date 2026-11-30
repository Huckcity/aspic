// Debug helper: print an object (and decoded stream prefix) from a PDF.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = std::fs::read(&a[1]).unwrap();
    let doc = aspic::Document::load(&data).unwrap();
    for n in a[2..].iter().map(|s| s.parse::<u32>().unwrap()) {
        match doc.get(n) {
            Some(aspic::Object::Stream(s)) => {
                println!("{n}: {:?}", s.dict);
                if let Some(d) = aspic::filters::decode_full(s) {
                    let show = &d[..d.len().min(600)];
                    if show.iter().all(|b| b.is_ascii()) {
                        println!("{}", String::from_utf8_lossy(show));
                    } else {
                        println!("[{} bytes binary]", d.len());
                    }
                }
            }
            Some(o) => println!("{n}: {o:?}"),
            None => println!("{n}: missing"),
        }
    }
}
