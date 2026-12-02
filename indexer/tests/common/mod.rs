#![allow(dead_code)]
//! Shared by the test files. Transactions built here are made up; the real ones are in `fixtures/`.

use base64::Engine;
use indexer::cpmm;
use indexer::model::{Ix, TxView};
use indexer::pipeline::Stream;
use indexer::program::{Dex, Program};
use indexer::store::{Scope, Store, database_url};

pub const PROGRAM: &str = cpmm::DEVNET_PROGRAM_ID;

pub fn fixture(name: &str) -> serde_json::Value {
    let path = format!("{}/tests/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

pub fn fixture_tx(name: &str) -> TxView {
    indexer::fixture::tx_view(&fixture(name)).unwrap()
}

/// A base58 key that is `byte` thirty-two times.
pub fn key(byte: u8) -> String {
    bs58::encode([byte; 32]).into_string()
}

pub fn swap_event_bytes(
    pool: u8,
    amount_in: u64,
    amount_out: u64,
    mint_in: u8,
    mint_out: u8,
) -> Vec<u8> {
    let mut bytes = cpmm::SWAP_EVENT.to_vec();
    bytes.extend([pool; 32]);
    bytes.extend(1u64.to_le_bytes()); // input_vault_before
    bytes.extend(2u64.to_le_bytes()); // output_vault_before
    bytes.extend(amount_in.to_le_bytes());
    bytes.extend(amount_out.to_le_bytes());
    bytes.extend(0u64.to_le_bytes()); // input_transfer_fee
    bytes.extend(0u64.to_le_bytes()); // output_transfer_fee
    bytes.push(1); // base_input
    bytes.extend([mint_in; 32]);
    bytes.extend([mint_out; 32]);
    bytes.extend(3u64.to_le_bytes()); // trade_fee
    bytes.extend(0u64.to_le_bytes()); // creator_fee
    bytes.push(0); // creator_fee_on_input
    bytes
}

pub fn data_log(bytes: &[u8]) -> String {
    format!(
        "Program data: {}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

/// Accounts of a made-up transaction: index 0 is the program, 1..=13 are `key(1)`..`key(13)`.
pub fn accounts() -> Vec<String> {
    std::iter::once(PROGRAM.to_owned())
        .chain((1..=13).map(key))
        .collect()
}

/// A swap instruction whose pool (account 4 of the instruction) is `key(pool)`.
pub fn swap_ix(top: u32, inner: Option<u32>, discriminator: [u8; 8], pool: u8) -> Ix {
    let mut data = discriminator.to_vec();
    data.extend(1_000u64.to_le_bytes());
    data.extend(1u64.to_le_bytes());
    Ix {
        top,
        inner,
        program: 0,
        accounts: vec![1, 2, 3, pool, 5, 6, 7, 8, 9, 10, 11, 12, 13],
        data,
    }
}

pub fn invoke_logs(event_lines: &[String]) -> Vec<String> {
    let mut logs = vec![
        format!("Program {PROGRAM} invoke [1]"),
        "Program log: Instruction: SwapBaseInput".to_owned(),
    ];
    logs.extend(event_lines.iter().cloned());
    logs.push(format!("Program {PROGRAM} success"));
    logs
}

pub fn tx(signature: &str, slot: u64, instructions: Vec<Ix>, logs: Vec<String>) -> TxView {
    TxView {
        signature: signature.to_owned(),
        slot,
        failed: false,
        accounts: accounts(),
        instructions,
        logs,
    }
}

/// One good swap: pool `key(4)`, `amount_in` of `key(20)` for `amount_out` of `key(21)`.
pub fn swap_tx(signature: &str, slot: u64, amount_in: u64, amount_out: u64) -> TxView {
    tx(
        signature,
        slot,
        vec![swap_ix(0, None, cpmm::SWAP_BASE_INPUT, 4)],
        invoke_logs(&[data_log(&swap_event_bytes(
            4, amount_in, amount_out, 20, 21,
        ))]),
    )
}

/// The compose database, migrated, and a scope no other test uses.
pub async fn store(test: &str) -> (Store, Scope) {
    let store = Store::connect(&database_url())
        .await
        .expect("Postgres from compose.yaml is not reachable; run `docker compose up -d --wait`");
    store.migrate().await.unwrap();
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    (
        store,
        Scope {
            network: format!("test-{test}-{unique}"),
            source: "fake".to_owned(),
            program: PROGRAM.to_owned(),
        },
    )
}

/// A signature no other test or run has used.
pub fn signature(scope: &Scope, n: u64) -> String {
    format!("{}-{n}", scope.network)
}

/// A stream of one program, Raydium CPMM at the scope's address. With one program the
/// stream's scope is the program's own.
pub fn single(scope: &Scope) -> Stream {
    Stream {
        scope: scope.clone(),
        programs: vec![Program {
            dex: Dex::RaydiumCpmm,
            id: scope.program.clone(),
        }],
    }
}
