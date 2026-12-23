//! Quick quality check of receipt item placement with a real model:
//! `cargo run -p budget-ai --features llm --release --example place -- models/Qwen3.5-2B-Q4_K_M.gguf`
fn main() {
    let path = std::env::args().nth(1).expect("model path");
    let mut m = budget_ai::llama::LlamaText::load(std::path::Path::new(&path), "host", 6).expect("load");
    for (shop, items) in [
        ("ZXQ TRADING", vec!["Dishwashing liquid 500ml", "AA battery 4s", "Kojic soap 135g", "Notebook 80lvs"]),
        ("ROSITA STORE", vec!["Chicharon baboy", "Sardinas 155g", "Load SMART 50", "XJ-4471"]),
        ("JM GEN MDSE", vec!["USB cable type C", "Bangus 1kg", "Paracetamol 500mg", "Medyas 3 pairs", "Shell Advance oil 1L", "Safeguard white"]),
        ("DELA CRUZ", vec!["Walis tambo", "Piattos cheese", "Itlog 1 tray", "ITEM 00231"]),
    ] {
        let t = std::time::Instant::now();
        let out = budget_ai::receipt::place(&mut m, shop, &items);
        println!("{shop} {} ms", t.elapsed().as_millis());
        for (i, o) in items.iter().zip(out) {
            println!("  {i} -> {o:?}");
        }
    }
}
