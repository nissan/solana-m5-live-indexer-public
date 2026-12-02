//! M5-005: the Meteora DAMM v2 decoder, on saved real transactions and on made-up ones for
//! the cases that did not turn up.

mod common;

use common::*;
use indexer::damm_v2::{self, decode};
use indexer::model::{Ix, Kind, Skip, TxView};
use sha2::{Digest, Sha256};

const PROGRAM_ID: &str = damm_v2::PROGRAM_ID;

fn saved(name: &str) -> serde_json::Value {
    let path = format!(
        "{}/tests/fixtures/damm-v2/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn saved_tx(name: &str) -> TxView {
    indexer::fixture::tx_view(&saved(name)).unwrap()
}

fn hash8(preimage: &str) -> [u8; 8] {
    Sha256::digest(preimage.as_bytes())[..8].try_into().unwrap()
}

#[test]
fn the_constants_are_the_hashes_anchor_derives() {
    assert_eq!(damm_v2::SWAP, hash8("global:swap"));
    assert_eq!(damm_v2::SWAP2, hash8("global:swap2"));
    assert_eq!(damm_v2::INITIALIZE_POOL, hash8("global:initialize_pool"));
    assert_eq!(
        damm_v2::INITIALIZE_POOL_WITH_DYNAMIC_CONFIG,
        hash8("global:initialize_pool_with_dynamic_config")
    );
    assert_eq!(
        damm_v2::INITIALIZE_CUSTOMIZABLE_POOL,
        hash8("global:initialize_customizable_pool")
    );
    assert_eq!(damm_v2::EVT_SWAP2, hash8("event:EvtSwap2"));
    assert_eq!(
        damm_v2::EVT_INITIALIZE_POOL,
        hash8("event:EvtInitializePool")
    );
    // Anchor's event-CPI tag is the hash's first eight bytes read as a little-endian number.
    let mut tag = hash8("anchor:event");
    tag.reverse();
    assert_eq!(damm_v2::EVENT_TAG, tag);
}

/// What a token account held before and after, from the saved transaction's own balances.
fn balance_change(json: &serde_json::Value, account_index: u64) -> (String, i128) {
    let find = |list: &str| {
        json["meta"][list]
            .as_array()
            .unwrap()
            .iter()
            .find(|b| b["accountIndex"].as_u64() == Some(account_index))
            .cloned()
    };
    let amount = |b: &Option<serde_json::Value>| {
        b.as_ref().map_or(0, |b| {
            b["uiTokenAmount"]["amount"]
                .as_str()
                .unwrap()
                .parse::<i128>()
                .unwrap()
        })
    };
    let (before, after) = (find("preTokenBalances"), find("postTokenBalances"));
    let mint = after.as_ref().or(before.as_ref()).unwrap()["mint"]
        .as_str()
        .unwrap()
        .to_owned();
    (mint, amount(&after) - amount(&before))
}

/// A real swap's row must agree with what the pool's two vaults gained and lost, which the
/// node reports separately from the program's event. The vaults are accounts 5 and 6.
fn assert_swap_matches_vaults(name: &str, top: i32, inner: i32) {
    let json = saved(name);
    let tx = saved_tx(name);
    let decoded = decode(PROGRAM_ID, &tx);
    assert_eq!(decoded.skipped, vec![], "{name}");
    assert_eq!(decoded.rows.len(), 1, "{name}");
    let row = &decoded.rows[0];
    assert_eq!(
        (row.kind, row.ix_index, row.inner_index),
        (Kind::Swap, top, inner),
        "{name}"
    );
    let ix = tx
        .instructions
        .iter()
        .find(|ix| ix.top as i32 == top && ix.inner.map_or(-1, |i| i as i32) == inner)
        .unwrap();
    assert_eq!(row.pool, tx.account(u32::from(ix.accounts[1])).unwrap());
    let vaults = [
        balance_change(&json, u64::from(ix.accounts[4])),
        balance_change(&json, u64::from(ix.accounts[5])),
    ];
    // One vault gained what went in, the other lost what came out.
    let gained = vaults.iter().find(|(_, change)| *change > 0).unwrap();
    let lost = vaults.iter().find(|(_, change)| *change < 0).unwrap();
    assert_eq!(
        (row.mint_a.as_str(), i128::from(row.amount_a)),
        (gained.0.as_str(), gained.1),
        "{name}"
    );
    assert_eq!(
        (row.mint_b.as_str(), i128::from(row.amount_b)),
        (lost.0.as_str(), -lost.1),
        "{name}"
    );
}

#[test]
fn real_swaps_become_rows_that_match_the_vaults_in_either_direction() {
    // `swap2`, token A in.
    assert_swap_matches_vaults("devnet-swap2-top-level", 0, -1);
    // The older `swap`, token A in.
    assert_swap_matches_vaults("devnet-swap-top-level", 3, -1);
    // Made inside another program, token B in.
    assert_swap_matches_vaults("devnet-swap-inner", 0, 7);
}

/// Found by checking 200 mainnet transactions against their vaults: this was the one that
/// did not add up. The vault paid the trader and, separately, a referral's fee of 147.
#[test]
fn a_real_swap_with_a_referral_reports_what_the_trader_got_not_what_the_vault_lost() {
    let name = "mainnet-swap2-with-referral";
    let (json, tx) = (saved(name), saved_tx(name));
    let decoded = decode(PROGRAM_ID, &tx);
    assert_eq!((decoded.rows.len(), &decoded.skipped), (1, &vec![]));
    let row = &decoded.rows[0];
    let ix = tx
        .instructions
        .iter()
        .find(|ix| {
            ix.top as i32 == row.ix_index && ix.inner.map_or(-1, |i| i as i32) == row.inner_index
        })
        .unwrap();
    let (mint_in, gained) = balance_change(&json, u64::from(ix.accounts[4]));
    let (mint_out, lost) = balance_change(&json, u64::from(ix.accounts[5]));
    assert_eq!(
        (row.mint_a.as_str(), i128::from(row.amount_a)),
        (mint_in.as_str(), gained)
    );
    assert_eq!(row.mint_b, mint_out);
    assert_eq!(i128::from(row.amount_b) + 147, -lost);
}

#[test]
fn real_new_pools_become_one_row_each_with_their_mints_and_opening_amounts() {
    // One made directly on mainnet, one made from inside another program on devnet.
    for name in [
        "mainnet-initialize-pool-with-dynamic-config",
        "devnet-initialize-pool-with-dynamic-config-inner",
    ] {
        assert_new_pool_matches_vaults(name);
    }
}

fn assert_new_pool_matches_vaults(name: &str) {
    let json = saved(name);
    let tx = saved_tx(name);
    let decoded = decode(PROGRAM_ID, &tx);
    let pools: Vec<_> = decoded
        .rows
        .iter()
        .filter(|row| row.kind == Kind::PoolCreated)
        .collect();
    assert_eq!(pools.len(), 1, "skipped: {:?}", decoded.skipped);
    let row = pools[0];
    let ix = tx
        .instructions
        .iter()
        .find(|ix| {
            ix.top as i32 == row.ix_index && ix.inner.map_or(-1, |i| i as i32) == row.inner_index
        })
        .unwrap();
    assert_eq!(ix.data[..8], damm_v2::INITIALIZE_POOL_WITH_DYNAMIC_CONFIG);
    // Pool is account 8, the mints 10 and 11, the vaults 12 and 13.
    assert_eq!(row.pool, tx.account(u32::from(ix.accounts[7])).unwrap());
    let (mint_a, received_a) = balance_change(&json, u64::from(ix.accounts[11]));
    let (mint_b, received_b) = balance_change(&json, u64::from(ix.accounts[12]));
    assert_eq!(
        (row.mint_a.as_str(), i128::from(row.amount_a)),
        (mint_a.as_str(), received_a)
    );
    assert_eq!(
        (row.mint_b.as_str(), i128::from(row.amount_b)),
        (mint_b.as_str(), received_b)
    );
    assert_ne!(row.mint_a, row.mint_b);
}

#[test]
fn a_real_fee_claim_is_counted_as_an_instruction_not_indexed() {
    let decoded = decode(PROGRAM_ID, &saved_tx("devnet-claim-position-fee"));
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::IxOther])
    );
}

#[test]
fn a_raydium_transaction_is_not_this_programs() {
    let decoded = decode(PROGRAM_ID, &fixture_tx("swap-base-input-top-level"));
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::TxNotInvoked])
    );
}

// From here on the transactions are made up. Account 0 is the program; 1..=20 are key(1)..key(20).

fn accounts() -> Vec<String> {
    std::iter::once(PROGRAM_ID.to_owned())
        .chain((1..=20).map(key))
        .collect()
}

fn made_up(instructions: Vec<Ix>) -> TxView {
    TxView {
        signature: "made-up".to_owned(),
        slot: 9,
        failed: false,
        accounts: accounts(),
        instructions,
        logs: vec![],
    }
}

/// A swap whose pool is `key(2)` and whose mints are `key(7)` and `key(8)`.
fn swap_ix(top: u32, discriminator: [u8; 8]) -> Ix {
    let mut data = discriminator.to_vec();
    data.extend(100u64.to_le_bytes());
    data.extend(1u64.to_le_bytes());
    Ix {
        top,
        inner: None,
        program: 0,
        accounts: (1..=14).collect(),
        data,
    }
}

fn swap_event(
    top: u32,
    inner: u32,
    pool: u8,
    direction: u8,
    amount_in: u64,
    amount_out: u64,
) -> Ix {
    let mut data = damm_v2::EVENT_TAG.to_vec();
    data.extend(damm_v2::EVT_SWAP2);
    data.extend([pool; 32]);
    data.extend([direction, 0, 0]); // trade_direction, collect_fee_mode, has_referral
    data.extend(100u64.to_le_bytes()); // params.amount_0
    data.extend(1u64.to_le_bytes()); // params.amount_1
    data.push(0); // params.swap_mode
    data.extend(amount_in.to_le_bytes()); // included_fee_input_amount
    data.extend(amount_in.to_le_bytes()); // excluded_fee_input_amount
    data.extend(0u64.to_le_bytes()); // amount_left
    data.extend(amount_out.to_le_bytes()); // output_amount
    data.extend([0u8; 96]); // the rest of the result and the event
    Ix {
        top,
        inner: Some(inner),
        program: 0,
        accounts: vec![9],
        data,
    }
}

#[test]
fn the_direction_says_which_mint_went_in() {
    let a_in = decode(
        PROGRAM_ID,
        &made_up(vec![
            swap_ix(0, damm_v2::SWAP2),
            swap_event(0, 2, 2, 0, 500, 40),
        ]),
    );
    assert_eq!(a_in.skipped, vec![]);
    let row = &a_in.rows[0];
    assert_eq!(
        (
            row.pool.clone(),
            row.mint_a.clone(),
            row.mint_b.clone(),
            row.amount_a,
            row.amount_b
        ),
        (key(2), key(7), key(8), 500, 40)
    );
    let b_in = decode(
        PROGRAM_ID,
        &made_up(vec![
            swap_ix(0, damm_v2::SWAP),
            swap_event(0, 2, 2, 1, 500, 40),
        ]),
    );
    let row = &b_in.rows[0];
    assert_eq!(
        (
            row.mint_a.clone(),
            row.mint_b.clone(),
            row.amount_a,
            row.amount_b
        ),
        (key(8), key(7), 500, 40)
    );
}

/// M5-005-S2 as reworded: the event has no mints, so they are the instruction's or nothing.
#[test]
fn s2_a_swap_whose_event_or_instruction_cannot_be_trusted_is_counted_and_never_stored_with_guessed_mints()
 {
    // The event names another pool than the instruction it follows.
    let decoded = decode(
        PROGRAM_ID,
        &made_up(vec![
            swap_ix(0, damm_v2::SWAP2),
            swap_event(0, 2, 3, 0, 500, 40),
        ]),
    );
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::EventMalformed])
    );
    // The instruction is missing the accounts that would be its mints.
    let mut short = swap_ix(0, damm_v2::SWAP2);
    short.accounts.truncate(6);
    let decoded = decode(
        PROGRAM_ID,
        &made_up(vec![short, swap_event(0, 2, 2, 0, 500, 40)]),
    );
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::IxMalformed, Skip::EventWithoutSwap])
    );
    // A direction that is neither of the two.
    let decoded = decode(
        PROGRAM_ID,
        &made_up(vec![
            swap_ix(0, damm_v2::SWAP2),
            swap_event(0, 2, 2, 7, 500, 40),
        ]),
    );
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::EventMalformed])
    );
    // The event cut short.
    let mut cut = swap_event(0, 2, 2, 0, 500, 40);
    cut.data.truncate(70);
    let decoded = decode(PROGRAM_ID, &made_up(vec![swap_ix(0, damm_v2::SWAP2), cut]));
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::EventMalformed])
    );
    // No event at all, and an event with no swap before it.
    let decoded = decode(PROGRAM_ID, &made_up(vec![swap_ix(0, damm_v2::SWAP2)]));
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::SwapWithoutEvent])
    );
    let decoded = decode(PROGRAM_ID, &made_up(vec![swap_event(0, 2, 2, 0, 500, 40)]));
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::EventWithoutSwap])
    );
}

#[test]
fn two_swaps_take_their_own_events_and_an_event_does_not_carry_over() {
    // The first swap has no event; the second's event must not be given to the first.
    let tx = made_up(vec![
        swap_ix(0, damm_v2::SWAP2),
        swap_ix(1, damm_v2::SWAP2),
        swap_event(1, 2, 2, 0, 9, 8),
    ]);
    let decoded = decode(PROGRAM_ID, &tx);
    assert_eq!(decoded.skipped, vec![Skip::SwapWithoutEvent]);
    assert_eq!(
        (
            decoded.rows.len(),
            decoded.rows[0].ix_index,
            decoded.rows[0].amount_a
        ),
        (1, 1, 9)
    );
}

#[test]
fn s3_an_unknown_instruction_or_event_is_counted_or_passed_over_and_the_swap_beside_it_is_still_a_row()
 {
    let unknown = Ix {
        top: 0,
        inner: None,
        program: 0,
        accounts: vec![1],
        data: vec![7; 16],
    };
    let mut other_event = swap_event(1, 1, 2, 0, 1, 1);
    other_event.data[8..16].copy_from_slice(&[9; 8]);
    let short = Ix {
        top: 2,
        inner: None,
        program: 0,
        accounts: vec![],
        data: vec![1, 2],
    };
    let tx = made_up(vec![
        unknown,
        swap_ix(1, damm_v2::SWAP2),
        other_event,
        swap_event(1, 2, 2, 0, 500, 40),
        short,
    ]);
    let decoded = decode(PROGRAM_ID, &tx);
    assert_eq!(decoded.skipped, vec![Skip::IxUnknown, Skip::IxMalformed]);
    assert_eq!((decoded.rows.len(), decoded.rows[0].amount_a), (1, 500));
}

#[test]
fn a_failed_transaction_gives_no_row() {
    let mut tx = made_up(vec![
        swap_ix(0, damm_v2::SWAP2),
        swap_event(0, 2, 2, 0, 500, 40),
    ]);
    tx.failed = true;
    let decoded = decode(PROGRAM_ID, &tx);
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::TxFailed])
    );
}

fn pool_event(
    top: u32,
    inner: u32,
    pool: u8,
    mints: (u8, u8),
    dynamic_fee: bool,
    amounts: (u64, u64),
) -> Ix {
    let mut data = damm_v2::EVENT_TAG.to_vec();
    data.extend(damm_v2::EVT_INITIALIZE_POOL);
    data.extend([pool; 32]);
    data.extend([mints.0; 32]);
    data.extend([mints.1; 32]);
    data.extend([0u8; 96]); // creator, payer, alpha vault
    data.extend([0u8; 30]); // base fee, compounding fee, padding
    data.push(u8::from(dynamic_fee));
    if dynamic_fee {
        data.extend([0u8; 32]);
    }
    data.extend([0u8; 76]); // prices, activation, liquidity, flags
    data.extend(amounts.0.to_le_bytes());
    data.extend(amounts.1.to_le_bytes());
    data.extend([0u8; 17]); // total amounts, pool type
    Ix {
        top,
        inner: Some(inner),
        program: 0,
        accounts: vec![9],
        data,
    }
}

fn pool_ix(discriminator: [u8; 8]) -> Ix {
    let mut data = discriminator.to_vec();
    data.extend([0u8; 40]);
    Ix {
        top: 0,
        inner: None,
        program: 0,
        accounts: (1..=20).collect(),
        data,
    }
}

#[test]
fn each_way_of_opening_a_pool_is_read_from_its_own_account_positions() {
    // (instruction, pool, mint A, mint B) by account position, counted from 1.
    for (discriminator, pool, mints) in [
        (damm_v2::INITIALIZE_POOL, 7, (9, 10)),
        (damm_v2::INITIALIZE_POOL_WITH_DYNAMIC_CONFIG, 8, (10, 11)),
        (damm_v2::INITIALIZE_CUSTOMIZABLE_POOL, 6, (8, 9)),
    ] {
        for dynamic_fee in [false, true] {
            let tx = made_up(vec![
                pool_ix(discriminator),
                pool_event(0, 3, pool, mints, dynamic_fee, (111, 222)),
            ]);
            let decoded = decode(PROGRAM_ID, &tx);
            assert_eq!(decoded.skipped, vec![]);
            let row = &decoded.rows[0];
            assert_eq!(
                (
                    row.kind,
                    row.pool.clone(),
                    row.mint_a.clone(),
                    row.mint_b.clone()
                ),
                (Kind::PoolCreated, key(pool), key(mints.0), key(mints.1))
            );
            assert_eq!(
                (row.amount_a, row.amount_b),
                (111, 222),
                "dynamic fee {dynamic_fee}"
            );
        }
    }
    // An event whose mints are not the instruction's is not believed.
    let tx = made_up(vec![
        pool_ix(damm_v2::INITIALIZE_POOL),
        pool_event(0, 3, 7, (9, 11), false, (1, 2)),
    ]);
    let decoded = decode(PROGRAM_ID, &tx);
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::EventMalformed])
    );
    // A swap event after a pool creation belongs to neither.
    let tx = made_up(vec![
        pool_ix(damm_v2::INITIALIZE_POOL),
        swap_event(0, 3, 7, 0, 1, 1),
    ]);
    let decoded = decode(PROGRAM_ID, &tx);
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::SwapWithoutEvent, Skip::EventWithoutSwap])
    );
}
