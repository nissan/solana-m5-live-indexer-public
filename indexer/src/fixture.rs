//! Reads a transaction in the shape the JSON RPC's `getTransaction` returns it (encoding
//! `json`). The saved fixtures under `tests/fixtures/` are in that shape, so the decoder is
//! tested on real transactions without a network.

use serde_json::Value;

use crate::model::{Ix, TxView};

fn instruction(value: &Value, top: u32, inner: Option<u32>) -> Option<Ix> {
    Some(Ix {
        top,
        inner,
        program: u32::try_from(value["programIdIndex"].as_u64()?).ok()?,
        accounts: value["accounts"]
            .as_array()?
            .iter()
            .map(|a| a.as_u64().and_then(|a| u8::try_from(a).ok()))
            .collect::<Option<_>>()?,
        data: bs58::decode(value["data"].as_str()?).into_vec().ok()?,
    })
}

pub fn tx_view(result: &Value) -> Option<TxView> {
    let message = &result["transaction"]["message"];
    let meta = &result["meta"];
    let strings = |value: &Value| -> Vec<String> {
        value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| s.as_str().map(str::to_owned))
            .collect()
    };
    let mut accounts = strings(&message["accountKeys"]);
    accounts.extend(strings(&meta["loadedAddresses"]["writable"]));
    accounts.extend(strings(&meta["loadedAddresses"]["readonly"]));

    let inner_groups = meta["innerInstructions"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut instructions = Vec::new();
    for (top, value) in message["instructions"].as_array()?.iter().enumerate() {
        let top = top as u32;
        instructions.push(instruction(value, top, None)?);
        for group in inner_groups
            .iter()
            .filter(|group| group["index"].as_u64() == Some(u64::from(top)))
        {
            for (inner, value) in group["instructions"].as_array()?.iter().enumerate() {
                instructions.push(instruction(value, top, Some(inner as u32))?);
            }
        }
    }
    Some(TxView {
        signature: result["transaction"]["signatures"][0].as_str()?.to_owned(),
        slot: result["slot"].as_u64()?,
        failed: !meta["err"].is_null(),
        accounts,
        instructions,
        logs: strings(&meta["logMessages"]),
    })
}
