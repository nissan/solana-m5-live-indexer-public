//! Raydium CPMM: swaps and new pools out of one transaction.
//!
//! Discriminators and account positions are from Raydium's published interface file
//! (raydium-io/raydium-idl, `raydium_cpmm/raydium_cp_swap.json`, commit e7e0c96) and, for
//! `initialize_v2`, from Raydium's instruction reference, which is newer than that file.
//! A swap instruction's arguments are limits; the amounts that moved are in the `SwapEvent`
//! the program writes to the transaction log.

use base64::Engine;

use crate::model::{Decoded, Ix, Kind, Row, Skip, TxView};

pub const MAINNET_PROGRAM_ID: &str = "CPMMoo8L3F4NbTegBCKVNunggL7H1ZpdTHKxQB5qKP1C";
pub const DEVNET_PROGRAM_ID: &str = "DRaycpLY18LhpbydsBWbVJtxpNv9oXPgjRSfpF2bWpYb";

pub const SWAP_BASE_INPUT: [u8; 8] = [143, 190, 90, 218, 196, 30, 51, 222];
pub const SWAP_BASE_OUTPUT: [u8; 8] = [55, 217, 98, 86, 163, 74, 180, 173];
pub const INITIALIZE: [u8; 8] = [175, 175, 109, 31, 13, 152, 155, 237];
pub const INITIALIZE_V2: [u8; 8] = [67, 153, 175, 39, 218, 16, 38, 32];
pub const INITIALIZE_WITH_PERMISSION: [u8; 8] = [63, 55, 254, 65, 49, 178, 89, 121];
pub const SWAP_EVENT: [u8; 8] = [64, 198, 205, 232, 38, 8, 113, 226];

/// Instructions of the program this indexer knows and does not index.
const OTHER_INSTRUCTIONS: [[u8; 8]; 10] = [
    [242, 35, 198, 137, 82, 225, 242, 182],  // deposit
    [183, 18, 70, 156, 148, 109, 161, 34],   // withdraw
    [20, 22, 86, 123, 198, 28, 219, 132],    // collect_creator_fee
    [167, 138, 78, 149, 223, 194, 6, 126],   // collect_fund_fee
    [136, 136, 252, 221, 194, 66, 126, 89],  // collect_protocol_fee
    [137, 52, 237, 212, 215, 117, 108, 104], // create_amm_config
    [49, 60, 174, 136, 154, 28, 116, 200],   // update_amm_config
    [130, 87, 108, 6, 46, 224, 117, 123],    // update_pool_status
    [135, 136, 2, 216, 137, 169, 181, 202],  // create_permission_pda
    [156, 84, 32, 118, 69, 135, 70, 123],    // close_permission_pda
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct SwapEvent {
    pool: String,
    input_amount: u64,
    output_amount: u64,
    input_mint: String,
    output_mint: String,
}

/// pool 32, six u64, one bool, two mints 32 each; the fee fields after them are not read.
const SWAP_EVENT_MIN_LEN: usize = 8 + 32 + 6 * 8 + 1 + 32 + 32;

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

fn key_at(bytes: &[u8], at: usize) -> Option<String> {
    Some(bs58::encode(bytes.get(at..at + 32)?).into_string())
}

fn parse_swap_event(bytes: &[u8]) -> Option<SwapEvent> {
    if bytes.len() < SWAP_EVENT_MIN_LEN {
        return None;
    }
    Some(SwapEvent {
        pool: key_at(bytes, 8)?,
        input_amount: u64_at(bytes, 56)?,
        output_amount: u64_at(bytes, 64)?,
        input_mint: key_at(bytes, 89)?,
        output_mint: key_at(bytes, 121)?,
    })
}

/// One swap event as found in the log, with the instruction that wrote it.
struct Logged {
    /// Index of the top-level instruction running when it was written.
    top: i32,
    /// Position among that instruction's inner instructions, or -1 for the top-level one itself.
    inner: i32,
    /// `None` if the bytes could not be read as a swap event.
    event: Option<SwapEvent>,
}

struct LogWalk {
    events: Vec<Logged>,
    /// The node cut the log short, so events may be missing.
    truncated: bool,
    /// The program was invoked at least once.
    invoked: bool,
}

/// The program's swap events in the order it wrote them. A `Program data:` line counts only
/// while the program itself is the one running. Every invocation is logged, so counting
/// `invoke [1]` lines gives the top-level instruction's index and counting deeper ones
/// gives the inner index: the same identity the instruction list gives.
fn walk_log(program_id: &str, logs: &[String]) -> LogWalk {
    let mut stack: Vec<(&str, i32)> = Vec::new();
    let mut walk = LogWalk {
        events: Vec::new(),
        truncated: false,
        invoked: false,
    };
    let (mut top, mut next_inner) = (-1, 0);
    for line in logs {
        if line == "Log truncated" {
            walk.truncated = true;
        } else if let Some(rest) = line.strip_prefix("Program data: ") {
            if let Some(&(running, inner)) = stack.last()
                && running == program_id
            {
                let event = match base64::engine::general_purpose::STANDARD.decode(rest) {
                    Ok(bytes) if bytes.starts_with(&SWAP_EVENT) => parse_swap_event(&bytes),
                    Ok(_) => continue,
                    Err(_) => None,
                };
                walk.events.push(Logged { top, inner, event });
            }
        } else if let Some(rest) = line.strip_prefix("Program ") {
            let mut words = rest.split(' ');
            match (words.next(), words.next(), words.next()) {
                (Some(id), Some("invoke"), Some(depth)) => {
                    let inner = if depth == "[1]" {
                        top += 1;
                        next_inner = 0;
                        -1
                    } else {
                        next_inner += 1;
                        next_inner - 1
                    };
                    walk.invoked |= id == program_id;
                    stack.push((id, inner));
                }
                (Some(_), Some("success"), _) | (Some(_), Some("failed:"), _) => {
                    stack.pop();
                }
                _ => {}
            }
        }
    }
    walk
}

fn account(tx: &TxView, ix: &Ix, position: usize) -> Option<String> {
    tx.account(u32::from(*ix.accounts.get(position)?))
        .map(str::to_owned)
}

fn row(
    tx: &TxView,
    ix: &Ix,
    kind: Kind,
    pool: String,
    mints: (String, String),
    amounts: (u64, u64),
) -> Row {
    Row {
        kind,
        pool,
        mint_a: mints.0,
        mint_b: mints.1,
        amount_a: amounts.0,
        amount_b: amounts.1,
        signature: tx.signature.clone(),
        slot: tx.slot,
        ix_index: ix.top as i32,
        inner_index: ix.inner.map_or(-1, |inner| inner as i32),
    }
}

/// A new pool: the pool and its two mints are accounts, the opening amounts are arguments.
fn pool_created(tx: &TxView, ix: &Ix, pool_position: usize) -> Option<Row> {
    let pool = account(tx, ix, pool_position)?;
    let mints = (
        account(tx, ix, pool_position + 1)?,
        account(tx, ix, pool_position + 2)?,
    );
    let amounts = (u64_at(&ix.data, 8)?, u64_at(&ix.data, 16)?);
    Some(row(tx, ix, Kind::PoolCreated, pool, mints, amounts))
}

pub fn decode(program_id: &str, tx: &TxView) -> Decoded {
    let mut out = Decoded::default();
    if tx.failed {
        out.skipped.push(Skip::TxFailed);
        return out;
    }
    let ours: Vec<&Ix> = tx
        .instructions
        .iter()
        .filter(|ix| tx.account(ix.program) == Some(program_id))
        .collect();
    if ours.is_empty() {
        out.skipped.push(Skip::TxNotInvoked);
        return out;
    }
    let walk = walk_log(program_id, &tx.logs);
    if walk.truncated {
        out.skipped.push(Skip::LogTruncated);
    }
    let mut events = walk.events.into_iter().map(|logged| logged.event);
    for ix in ours {
        let Some(discriminator) = ix.data.get(..8) else {
            out.skipped.push(Skip::IxMalformed);
            continue;
        };
        if discriminator == SWAP_BASE_INPUT || discriminator == SWAP_BASE_OUTPUT {
            // Account 4 of both swap instructions is the pool.
            let Some(pool) = account(tx, ix, 3) else {
                out.skipped.push(Skip::IxMalformed);
                continue;
            };
            match events.next() {
                None => out.skipped.push(Skip::SwapWithoutEvent),
                Some(Some(event)) if event.pool == pool => out.rows.push(row(
                    tx,
                    ix,
                    Kind::Swap,
                    pool,
                    (event.input_mint, event.output_mint),
                    (event.input_amount, event.output_amount),
                )),
                Some(_) => out.skipped.push(Skip::EventMalformed),
            }
        } else if discriminator == INITIALIZE || discriminator == INITIALIZE_V2 {
            match pool_created(tx, ix, 3) {
                Some(row) => out.rows.push(row),
                None => out.skipped.push(Skip::IxMalformed),
            }
        } else if discriminator == INITIALIZE_WITH_PERMISSION {
            // One more account, the payer, comes first.
            match pool_created(tx, ix, 4) {
                Some(row) => out.rows.push(row),
                None => out.skipped.push(Skip::IxMalformed),
            }
        } else if OTHER_INSTRUCTIONS
            .iter()
            .any(|known| known == discriminator)
        {
            out.skipped.push(Skip::IxOther);
        } else {
            out.skipped.push(Skip::IxUnknown);
        }
    }
    out.skipped.extend(events.map(|_| Skip::EventWithoutSwap));
    out
}

/// The same swaps from the log alone, for a source that delivers no instructions or accounts.
/// The pool, mints and amounts are the event's own; there is no instruction to check the pool
/// against. A new pool cannot be read this way: its mints are accounts, and a log has none.
pub fn decode_logs(
    program_id: &str,
    signature: &str,
    slot: u64,
    failed: bool,
    logs: &[String],
) -> Decoded {
    let mut out = Decoded::default();
    if failed {
        out.skipped.push(Skip::TxFailed);
        return out;
    }
    let walk = walk_log(program_id, logs);
    if !walk.invoked {
        out.skipped.push(Skip::TxNotInvoked);
        return out;
    }
    if walk.truncated {
        out.skipped.push(Skip::LogTruncated);
    }
    if walk.events.is_empty() && !walk.truncated {
        out.skipped.push(Skip::NoSwapEvent);
    }
    for logged in walk.events {
        match logged.event {
            None => out.skipped.push(Skip::EventMalformed),
            Some(event) => out.rows.push(Row {
                kind: Kind::Swap,
                pool: event.pool,
                mint_a: event.input_mint,
                mint_b: event.output_mint,
                amount_a: event.input_amount,
                amount_b: event.output_amount,
                signature: signature.to_owned(),
                slot,
                ix_index: logged.top,
                inner_index: logged.inner,
            }),
        }
    }
    out
}
