use sanctions_screen::matcher;
use sanctions_screen::parser;

use std::time::Instant;

fn main() -> eyre::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let sdn_path  = args.get(1).map(|s| s.as_str()).unwrap_or("/root/sanctions/SDN.XML");
    let threshold: f64   = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0.85);
    let top_k: usize     = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(5);

    eprintln!("SDN path:  {}", sdn_path);
    eprintln!("Threshold: {}", threshold);
    eprintln!("Top-k:     {}", top_k);
    eprintln!();

    eprintln!("Loading SDN list...");
    let entries = parser::parse_sdn(sdn_path)?;
    eprintln!("Loaded {} entries", entries.len());

    eprintln!("Building index...");
    let index = matcher::SdnIndex::build(entries);
    eprintln!("Index ready\n");

    let query_names: Vec<String> = if args.len() > 4 {
        args[4..].to_vec()
    } else {
        vec![
            "Osama Bin Laden".to_string(),
            "Vladimir Putin".to_string(),
            "Kim Jong Un".to_string(),
            "AEROCARIBBEAN AIRLINES".to_string(),
            "Mohamed Al Rashid".to_string(),
            "Jose Martinez".to_string(),
            "John Smith".to_string(),
        ]
    };

    use rayon::prelude::*;
    let query_results: Vec<(&str, std::time::Duration, Vec<matcher::ScreenResult>)> =
        query_names.par_iter().map(|name| {
            let start   = Instant::now();
            let results = matcher::screen(name, &index, threshold, top_k);
            let elapsed = start.elapsed();
            (name.as_str(), elapsed, results)
        }).collect();

    for (name, elapsed, results) in &query_results {
        println!("Query: \"{}\" ({:.2?}) — {} candidates",
            name, elapsed, results.len());
        if results.is_empty() {
            println!("  No matches above threshold");
        }
        for r in results.iter() {
            println!("  {:.4} | {} | {} | jw={:.3} tok={:.3} len={:.3} phon={:.3} | {:?}",
                r.score, r.matched_name, r.sdn_type,
                r.breakdown.jw, r.breakdown.token, r.breakdown.len, r.breakdown.phonetic,
                r.programs);
        }
        println!();
    }

    Ok(())
}
