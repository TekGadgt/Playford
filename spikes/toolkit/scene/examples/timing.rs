use std::time::Instant;
fn main() {
    let bars: usize = std::env::args().nth(1).and_then(|b| b.parse().ok()).unwrap_or(200);
    let t = Instant::now();
    let text = scene::test_score_ptf(bars);
    let doc = scene::load(&text);
    let load = t.elapsed();
    let t = Instant::now();
    let g = scene::Glyphs::load();
    let glyphs = t.elapsed();
    let t = Instant::now();
    let s = scene::Scene::layout(doc.score(), &g);
    let layout = t.elapsed();
    let t = Instant::now();
    let m = scene::tessellate(&s, &g);
    let tess = t.elapsed();
    println!("{bars} bars: load {load:?}, glyphs {glyphs:?}, layout {layout:?}, tessellate {tess:?} ({} triangles)", m.indices.len() / 3);
}
