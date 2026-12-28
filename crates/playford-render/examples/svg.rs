//! Writes a PTF file as SVG: `cargo run -p playford-render --example svg -- in.ptf out.svg`.
fn main() {
    let mut args = std::env::args().skip(1);
    let (input, output) = (args.next().expect("input"), args.next().expect("output"));
    let text = std::fs::read_to_string(&input).expect("readable");
    let doc = playford_io::ptf::load(&text).unwrap_or_else(|e| panic!("{e:?}"));
    let font = playford_render::Font::bravura();
    let d = playford_render::layout(doc.score(), &font);
    std::fs::write(&output, playford_render::svg(&d, &font, 10.0)).expect("writable");
}
