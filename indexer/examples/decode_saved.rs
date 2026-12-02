//! Decodes saved `getTransaction` results with the Meteora DAMM v2 decoder and prints one
//! JSON line per file: the rows and what was skipped. For checking the decoder against a
//! wider sample of the chain than the fixtures, with no key.
//!
//! `cargo run --example decode_saved -- DIR`

use indexer::damm_v2;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = std::env::args().nth(1).ok_or("usage: decode_saved DIR")?;
    let mut paths: Vec<_> = std::fs::read_dir(dir)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    paths.sort();
    for path in paths {
        let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
        let tx = indexer::fixture::tx_view(&json).ok_or("not a getTransaction result")?;
        let decoded = damm_v2::decode(damm_v2::PROGRAM_ID, &tx);
        let rows: Vec<_> = decoded
            .rows
            .iter()
            .map(|row| {
                serde_json::json!({
                    "kind": row.kind.as_str(), "pool": row.pool, "mint_a": row.mint_a, "mint_b": row.mint_b,
                    "amount_a": row.amount_a.to_string(), "amount_b": row.amount_b.to_string(),
                    "ix_index": row.ix_index, "inner_index": row.inner_index,
                })
            })
            .collect();
        let skipped: Vec<_> = decoded.skipped.iter().map(|skip| skip.counter()).collect();
        println!(
            "{}",
            serde_json::json!({"signature": tx.signature, "slot": tx.slot, "rows": rows, "skipped": skipped})
        );
    }
    Ok(())
}
