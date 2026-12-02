//! Meteora DAMM v2 (`cp-amm`): swaps and new pools out of one transaction.
//!
//! Discriminators, account positions and event layouts are from Meteora's published
//! interface file (MeteoraAg/damm-v2-sdk, `src/idl/cp_amm.json`, commit eab5e8a, program
//! version 0.2.5). The program id is the same on mainnet and devnet.
//!
//! Two things differ from Raydium CPMM, and both shape this file:
//!
//! - Events are not log lines. The program calls itself with the event as the instruction's
//!   data (Anchor's event CPI), so an event is an inner instruction of the program. Only the
//!   program can make that call, because it is signed by an address only the program can sign
//!   for; a successful one is therefore the program's own.
//! - The swap event has the pool, the direction and the amounts, and not the mints. The mints
//!   are accounts of the swap instruction. A source that delivers no instructions cannot read
//!   this program at all.

use crate::model::{Decoded, Ix, Kind, Row, Skip, TxView};

pub const PROGRAM_ID: &str = "cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG";

pub const SWAP: [u8; 8] = [248, 198, 158, 145, 225, 117, 135, 200];
pub const SWAP2: [u8; 8] = [65, 75, 63, 76, 235, 91, 91, 136];
pub const INITIALIZE_POOL: [u8; 8] = [95, 180, 10, 172, 84, 174, 232, 40];
pub const INITIALIZE_POOL_WITH_DYNAMIC_CONFIG: [u8; 8] = [149, 82, 72, 197, 253, 252, 68, 15];
pub const INITIALIZE_CUSTOMIZABLE_POOL: [u8; 8] = [20, 161, 241, 24, 189, 221, 180, 2];
/// What every event CPI's data begins with, before the event's own discriminator.
pub const EVENT_TAG: [u8; 8] = [228, 69, 165, 46, 81, 203, 154, 29];
pub const EVT_SWAP2: [u8; 8] = [189, 66, 51, 168, 38, 80, 117, 153];
pub const EVT_INITIALIZE_POOL: [u8; 8] = [228, 50, 246, 85, 203, 66, 134, 37];

/// Instructions of the program this indexer knows and does not index.
const OTHER_INSTRUCTIONS: [[u8; 8]; 34] = [
    [181, 157, 89, 67, 143, 182, 52, 72],     // add_liquidity
    [180, 38, 154, 17, 133, 33, 162, 211],    // claim_position_fee
    [235, 194, 54, 69, 65, 10, 236, 112],     // claim_protocol_fee2
    [149, 95, 181, 242, 94, 90, 158, 162],    // claim_reward
    [145, 9, 72, 157, 95, 125, 61, 85],       // close_config
    [171, 9, 213, 74, 120, 23, 3, 29],        // close_operator_account
    [123, 134, 81, 0, 49, 68, 98, 98],        // close_position
    [108, 146, 86, 110, 179, 254, 10, 104],   // close_token_badge
    [201, 207, 243, 114, 75, 111, 47, 189],   // create_config
    [81, 251, 122, 78, 66, 57, 208, 82],      // create_dynamic_config
    [221, 64, 246, 149, 240, 153, 229, 163],  // create_operator_account
    [48, 215, 197, 153, 96, 203, 180, 133],   // create_position
    [88, 206, 0, 91, 60, 175, 151, 118],      // create_token_badge
    [234, 95, 176, 185, 7, 42, 35, 159],      // dummy_ix
    [38, 30, 216, 81, 250, 177, 243, 254],    // fix_config_fee_params
    [132, 98, 81, 196, 44, 58, 120, 193],     // fix_pool_fee_params
    [166, 158, 69, 35, 81, 167, 200, 215],    // fix_pool_layout_version
    [188, 50, 249, 165, 93, 151, 38, 63],     // fund_reward
    [95, 135, 192, 196, 242, 129, 230, 68],   // initialize_reward
    [72, 19, 49, 204, 18, 122, 23, 90],       // lock_inner_position
    [227, 62, 2, 252, 247, 10, 171, 185],     // lock_position
    [165, 176, 125, 6, 231, 171, 186, 213],   // permanent_lock_position
    [9, 94, 216, 14, 116, 204, 247, 0],       // refresh_vesting
    [10, 51, 61, 35, 112, 105, 24, 85],       // remove_all_liquidity
    [80, 85, 209, 72, 24, 206, 177, 108],     // remove_liquidity
    [112, 87, 135, 223, 83, 204, 132, 53],    // set_pool_status
    [172, 241, 221, 138, 161, 29, 253, 42],   // split_position
    [221, 147, 228, 207, 140, 212, 17, 119],  // split_position2
    [175, 165, 56, 64, 0, 251, 89, 47],       // update_delegate_permission
    [118, 217, 203, 179, 60, 8, 70, 89],      // update_pool_fees
    [138, 174, 196, 169, 213, 235, 254, 107], // update_reward_duration
    [211, 28, 48, 32, 215, 160, 35, 23],      // update_reward_funder
    [121, 99, 224, 91, 178, 14, 22, 132],     // withdraw_dead_liquidity_reward
    [148, 206, 42, 195, 247, 49, 103, 8],     // withdraw_ineligible_reward
];

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

fn key_at(bytes: &[u8], at: usize) -> Option<String> {
    Some(bs58::encode(bytes.get(at..at + 32)?).into_string())
}

fn account(tx: &TxView, ix: &Ix, position: usize) -> Option<String> {
    tx.account(u32::from(*ix.accounts.get(position)?))
        .map(str::to_owned)
}

/// A swap or pool-creation instruction waiting for the event the program writes for it.
struct Waiting<'a> {
    ix: &'a Ix,
    kind: Kind,
    pool: String,
    mint_a: String,
    mint_b: String,
}

fn waiting<'a>(
    tx: &TxView,
    ix: &'a Ix,
    kind: Kind,
    pool_position: usize,
    mints_position: usize,
) -> Option<Waiting<'a>> {
    Some(Waiting {
        ix,
        kind,
        pool: account(tx, ix, pool_position)?,
        mint_a: account(tx, ix, mints_position)?,
        mint_b: account(tx, ix, mints_position + 1)?,
    })
}

fn row(tx: &TxView, waiting: Waiting<'_>, mints: (String, String), amounts: (u64, u64)) -> Row {
    Row {
        kind: waiting.kind,
        pool: waiting.pool,
        mint_a: mints.0,
        mint_b: mints.1,
        amount_a: amounts.0,
        amount_b: amounts.1,
        signature: tx.signature.clone(),
        slot: tx.slot,
        ix_index: waiting.ix.top as i32,
        inner_index: waiting.ix.inner.map_or(-1, |inner| inner as i32),
    }
}

/// `EvtSwap2`: what went in and what came out, in the pool's own terms. The event must name
/// the pool of the instruction it follows; the mints are that instruction's, never guessed.
fn swap_row(tx: &TxView, waiting: Waiting<'_>, event: &[u8]) -> Option<Row> {
    if key_at(event, 16)? != waiting.pool {
        return None;
    }
    // 0: token A in, token B out. 1: the other way.
    let mints = match *event.get(48)? {
        0 => (waiting.mint_a.clone(), waiting.mint_b.clone()),
        1 => (waiting.mint_b.clone(), waiting.mint_a.clone()),
        _ => return None,
    };
    // `included_fee_input_amount` and `output_amount` of the swap result.
    // The first is what the pool's vault received. The second is what the trader was paid; with
    // a referral the vault also pays the referral's fee, which is not in the row.
    let amounts = (u64_at(event, 68)?, u64_at(event, 92)?);
    Some(row(tx, waiting, mints, amounts))
}

/// `EvtInitializePool`: the pool and mints must be the instruction's; the opening amounts
/// come after the fee settings, whose optional part moves everything behind it.
fn pool_row(tx: &TxView, waiting: Waiting<'_>, event: &[u8]) -> Option<Row> {
    if key_at(event, 16)? != waiting.pool
        || key_at(event, 48)? != waiting.mint_a
        || key_at(event, 80)? != waiting.mint_b
    {
        return None;
    }
    // pool, two mints, creator, payer, alpha vault; then 27 bytes of base fee, a u16 and a
    // padding byte; then the option's tag.
    let after_option = match *event.get(238)? {
        0 => 239,
        1 => 239 + 32,
        _ => return None,
    };
    // Two u128 prices, two u8, two u128, one u64, two u8: 76 bytes, then the two amounts.
    let amounts = (
        u64_at(event, after_option + 76)?,
        u64_at(event, after_option + 84)?,
    );
    let mints = (waiting.mint_a.clone(), waiting.mint_b.clone());
    Some(row(tx, waiting, mints, amounts))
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
    let mut pending: Option<Waiting<'_>> = None;
    for ix in ours {
        let Some(discriminator) = ix.data.get(..8) else {
            out.skipped.push(Skip::IxMalformed);
            continue;
        };
        if discriminator == EVENT_TAG {
            let event = ix.data.get(8..16);
            let wanted = match pending.as_ref().map(|waiting| waiting.kind) {
                Some(Kind::Swap) => Some(EVT_SWAP2.as_slice()),
                Some(Kind::PoolCreated) => Some(EVT_INITIALIZE_POOL.as_slice()),
                None => None,
            };
            if event == Some(EVT_SWAP2.as_slice()) || event == Some(EVT_INITIALIZE_POOL.as_slice())
            {
                match pending.take() {
                    Some(waiting) if event == wanted => {
                        let read = match waiting.kind {
                            Kind::Swap => swap_row(tx, waiting, &ix.data),
                            Kind::PoolCreated => pool_row(tx, waiting, &ix.data),
                        };
                        match read {
                            Some(row) => out.rows.push(row),
                            None => out.skipped.push(Skip::EventMalformed),
                        }
                    }
                    // The right kind of event for no instruction, or for the wrong one.
                    Some(_) => out
                        .skipped
                        .extend([Skip::SwapWithoutEvent, Skip::EventWithoutSwap]),
                    None => out.skipped.push(Skip::EventWithoutSwap),
                }
            }
            // Any other event (a position created, a fee claimed) is not this indexer's.
            continue;
        }
        // A new instruction of the program: whatever was waiting never got its event.
        if pending.take().is_some() {
            out.skipped.push(Skip::SwapWithoutEvent);
        }
        let found = if discriminator == SWAP || discriminator == SWAP2 {
            // Both swaps: pool is account 2, the two mints accounts 7 and 8.
            Some(waiting(tx, ix, Kind::Swap, 1, 6))
        } else if discriminator == INITIALIZE_POOL {
            Some(waiting(tx, ix, Kind::PoolCreated, 6, 8))
        } else if discriminator == INITIALIZE_POOL_WITH_DYNAMIC_CONFIG {
            Some(waiting(tx, ix, Kind::PoolCreated, 7, 9))
        } else if discriminator == INITIALIZE_CUSTOMIZABLE_POOL {
            Some(waiting(tx, ix, Kind::PoolCreated, 5, 7))
        } else {
            None
        };
        match found {
            Some(Some(waiting)) => pending = Some(waiting),
            // A swap or pool creation without the accounts to say which pool and mints.
            Some(None) => out.skipped.push(Skip::IxMalformed),
            None if OTHER_INSTRUCTIONS
                .iter()
                .any(|known| known == discriminator) =>
            {
                out.skipped.push(Skip::IxOther)
            }
            None => out.skipped.push(Skip::IxUnknown),
        }
    }
    if pending.is_some() {
        out.skipped.push(Skip::SwapWithoutEvent);
    }
    out
}
