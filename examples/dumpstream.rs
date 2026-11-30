// Debug: write the decoded data of a stream object to a file.
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let data = std::fs::read(&a[1]).unwrap();
    let doc = aspic::Document::load(&data).unwrap();
    let s = doc.get(a[2].parse().unwrap()).unwrap().as_stream().unwrap();
    std::fs::write(&a[3], aspic::filters::decode_full(s).unwrap()).unwrap();
}
