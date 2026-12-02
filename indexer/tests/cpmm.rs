//! The decoder, on saved devnet transactions and on made-up ones for the cases devnet did not offer.

mod common;

use common::*;
use indexer::cpmm::{self, decode};
use indexer::model::Skip;
use indexer::model::{Ix, Kind};
use sha2::{Digest, Sha256};

fn discriminator(preimage: &str) -> [u8; 8] {
    Sha256::digest(preimage.as_bytes())[..8].try_into().unwrap()
}

#[test]
fn the_constants_are_the_hashes_anchor_derives() {
    assert_eq!(
        cpmm::SWAP_BASE_INPUT,
        discriminator("global:swap_base_input")
    );
    assert_eq!(
        cpmm::SWAP_BASE_OUTPUT,
        discriminator("global:swap_base_output")
    );
    assert_eq!(cpmm::INITIALIZE, discriminator("global:initialize"));
    assert_eq!(cpmm::INITIALIZE_V2, discriminator("global:initialize_v2"));
    assert_eq!(
        cpmm::INITIALIZE_WITH_PERMISSION,
        discriminator("global:initialize_with_permission")
    );
    assert_eq!(cpmm::SWAP_EVENT, discriminator("event:SwapEvent"));
}

/// What a token account held before and after, from the saved transaction's own balances.
fn balance_change(fixture: &serde_json::Value, account_index: u64) -> (String, i128) {
    let find = |list: &str| {
        fixture["meta"][list]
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

/// A real swap's row must agree with what the pool's two vaults gained and lost,
/// which the node reports separately from the program's event.
fn assert_swap_matches_vaults(name: &str, top: i32, inner: i32) {
    let json = fixture(name);
    let tx = fixture_tx(name);
    let decoded = decode(PROGRAM, &tx);
    assert_eq!(decoded.skipped, vec![], "{name}");
    assert_eq!(decoded.rows.len(), 1, "{name}");
    let row = &decoded.rows[0];
    assert_eq!(
        (row.kind, row.ix_index, row.inner_index),
        (Kind::Swap, top, inner)
    );
    assert_eq!(
        row.signature,
        json["transaction"]["signatures"][0].as_str().unwrap()
    );
    assert_eq!(row.slot, json["slot"].as_u64().unwrap());

    let ix = tx
        .instructions
        .iter()
        .find(|ix| ix.top as i32 == top && ix.inner.map_or(-1, |i| i as i32) == inner)
        .unwrap();
    assert_eq!(row.pool, tx.account(u32::from(ix.accounts[3])).unwrap());
    let (mint_in, gained) = balance_change(&json, u64::from(ix.accounts[6]));
    let (mint_out, lost) = balance_change(&json, u64::from(ix.accounts[7]));
    assert_eq!(
        (row.mint_a.as_str(), i128::from(row.amount_a)),
        (mint_in.as_str(), gained)
    );
    assert_eq!(
        (row.mint_b.as_str(), i128::from(row.amount_b)),
        (mint_out.as_str(), -lost)
    );
    assert!(row.amount_a > 0 && row.amount_b > 0);
}

#[test]
fn a_real_top_level_swap_becomes_one_row_that_matches_the_vaults() {
    assert_swap_matches_vaults("swap-base-input-top-level", 0, -1);
}

#[test]
fn a_real_swap_made_inside_another_program_is_found_with_its_inner_index() {
    assert_swap_matches_vaults("swap-base-input-inner", 2, 0);
}

#[test]
fn a_real_new_pool_becomes_one_row_with_its_mints_and_opening_amounts() {
    let json = fixture("initialize");
    let tx = fixture_tx("initialize");
    let decoded = decode(PROGRAM, &tx);
    assert_eq!(decoded.skipped, vec![]);
    assert_eq!(decoded.rows.len(), 1);
    let row = &decoded.rows[0];
    assert_eq!(row.kind, Kind::PoolCreated);
    let ix = tx
        .instructions
        .iter()
        .find(|ix| ix.top as i32 == row.ix_index && ix.inner.is_none())
        .unwrap();
    // The two vaults are accounts 11 and 12 of Initialize; the node reports what they received.
    let (mint_0, received_0) = balance_change(&json, u64::from(ix.accounts[10]));
    let (mint_1, received_1) = balance_change(&json, u64::from(ix.accounts[11]));
    assert_eq!(
        (row.mint_a.as_str(), i128::from(row.amount_a)),
        (mint_0.as_str(), received_0)
    );
    assert_eq!(
        (row.mint_b.as_str(), i128::from(row.amount_b)),
        (mint_1.as_str(), received_1)
    );
    assert_ne!(row.mint_a, row.mint_b);
}

#[test]
fn a_real_withdrawal_is_counted_as_an_instruction_not_indexed() {
    let decoded = decode(PROGRAM, &fixture_tx("withdraw"));
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::IxOther])
    );
}

#[test]
fn a_real_transaction_that_only_names_the_program_is_counted_and_gives_no_row() {
    let decoded = decode(PROGRAM, &fixture_tx("program-named-not-invoked"));
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::TxNotInvoked])
    );
}

// From here on the transactions are made up.

#[test]
fn a_failed_transaction_gives_no_row() {
    let mut failed = swap_tx("failed", 1, 10, 9);
    failed.failed = true;
    let decoded = decode(PROGRAM, &failed);
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::TxFailed])
    );
}

#[test]
fn an_exact_output_swap_is_read_the_same_way() {
    let made_up = tx(
        "exact-out",
        7,
        vec![swap_ix(0, None, cpmm::SWAP_BASE_OUTPUT, 4)],
        invoke_logs(&[data_log(&swap_event_bytes(4, 500, 499, 20, 21))]),
    );
    let decoded = decode(PROGRAM, &made_up);
    assert_eq!(decoded.skipped, vec![]);
    let row = &decoded.rows[0];
    assert_eq!(
        (row.kind, row.amount_a, row.amount_b),
        (Kind::Swap, 500, 499)
    );
    assert_eq!(
        (row.pool.clone(), row.mint_a.clone(), row.mint_b.clone()),
        (key(4), key(20), key(21))
    );
}

#[test]
fn two_swaps_in_one_transaction_take_their_events_in_order() {
    let made_up = tx(
        "two",
        7,
        vec![
            swap_ix(0, None, cpmm::SWAP_BASE_INPUT, 4),
            swap_ix(1, None, cpmm::SWAP_BASE_INPUT, 5),
        ],
        [
            invoke_logs(&[data_log(&swap_event_bytes(4, 10, 9, 20, 21))]),
            invoke_logs(&[data_log(&swap_event_bytes(5, 30, 29, 21, 20))]),
        ]
        .concat(),
    );
    let decoded = decode(PROGRAM, &made_up);
    assert_eq!(decoded.skipped, vec![]);
    let seen: Vec<_> = decoded
        .rows
        .iter()
        .map(|r| (r.ix_index, r.pool.clone(), r.amount_a, r.amount_b))
        .collect();
    assert_eq!(seen, vec![(0, key(4), 10, 9), (1, key(5), 30, 29)]);
}

#[test]
fn an_unknown_instruction_is_counted_and_the_swap_beside_it_still_becomes_a_row() {
    let unknown = Ix {
        top: 0,
        inner: None,
        program: 0,
        accounts: vec![1, 2],
        data: vec![9, 9, 9, 9, 9, 9, 9, 9, 1, 2, 3],
    };
    let made_up = tx(
        "unknown",
        7,
        vec![unknown, swap_ix(1, None, cpmm::SWAP_BASE_INPUT, 4)],
        [
            vec![
                format!("Program {PROGRAM} invoke [1]"),
                format!("Program {PROGRAM} success"),
            ],
            invoke_logs(&[data_log(&swap_event_bytes(4, 10, 9, 20, 21))]),
        ]
        .concat(),
    );
    let decoded = decode(PROGRAM, &made_up);
    assert_eq!(decoded.skipped, vec![Skip::IxUnknown]);
    assert_eq!(decoded.rows.len(), 1);
}

#[test]
fn malformed_data_is_counted_by_kind_and_never_becomes_a_row() {
    // An instruction shorter than a discriminator.
    let short = Ix {
        top: 0,
        inner: None,
        program: 0,
        accounts: vec![],
        data: vec![1, 2, 3],
    };
    assert_eq!(
        decode(PROGRAM, &tx("short", 1, vec![short], vec![])).skipped,
        vec![Skip::IxMalformed]
    );

    // A swap with too few accounts to name its pool.
    let mut few = swap_ix(0, None, cpmm::SWAP_BASE_INPUT, 4);
    few.accounts.truncate(2);
    let decoded = decode(
        PROGRAM,
        &tx(
            "few",
            1,
            vec![few],
            invoke_logs(&[data_log(&swap_event_bytes(4, 10, 9, 20, 21))]),
        ),
    );
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::IxMalformed, Skip::EventWithoutSwap])
    );

    // A swap whose event was cut short.
    let mut cut = swap_event_bytes(4, 10, 9, 20, 21);
    cut.truncate(60);
    let decoded = decode(
        PROGRAM,
        &tx(
            "cut",
            1,
            vec![swap_ix(0, None, cpmm::SWAP_BASE_INPUT, 4)],
            invoke_logs(&[data_log(&cut)]),
        ),
    );
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::EventMalformed])
    );

    // A swap whose event is not base64 at all.
    let decoded = decode(
        PROGRAM,
        &tx(
            "garbage",
            1,
            vec![swap_ix(0, None, cpmm::SWAP_BASE_INPUT, 4)],
            invoke_logs(&["Program data: !!!not base64!!!".to_owned()]),
        ),
    );
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::EventMalformed])
    );

    // A swap whose event names another pool: the amounts cannot be trusted to be this swap's.
    let decoded = decode(
        PROGRAM,
        &tx(
            "other-pool",
            1,
            vec![swap_ix(0, None, cpmm::SWAP_BASE_INPUT, 4)],
            invoke_logs(&[data_log(&swap_event_bytes(5, 10, 9, 20, 21))]),
        ),
    );
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::EventMalformed])
    );

    // A swap with no event.
    let decoded = decode(
        PROGRAM,
        &tx(
            "none",
            1,
            vec![swap_ix(0, None, cpmm::SWAP_BASE_INPUT, 4)],
            invoke_logs(&[]),
        ),
    );
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::SwapWithoutEvent])
    );
}

#[test]
fn a_truncated_log_is_counted() {
    let mut logs = invoke_logs(&[]);
    logs.push("Log truncated".to_owned());
    let decoded = decode(
        PROGRAM,
        &tx(
            "truncated",
            1,
            vec![swap_ix(0, None, cpmm::SWAP_BASE_INPUT, 4)],
            logs,
        ),
    );
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::LogTruncated, Skip::SwapWithoutEvent])
    );
}

#[test]
fn an_event_written_by_another_program_is_not_taken_for_this_programs() {
    // Another program logs the same bytes while it, not CPMM, is running.
    let impostor = "11111111111111111111111111111111";
    let logs = vec![
        format!("Program {impostor} invoke [1]"),
        data_log(&swap_event_bytes(4, 999_999, 1, 20, 21)),
        format!("Program {impostor} success"),
        format!("Program {PROGRAM} invoke [1]"),
        format!("Program {PROGRAM} success"),
    ];
    let decoded = decode(
        PROGRAM,
        &tx(
            "impostor",
            1,
            vec![swap_ix(0, None, cpmm::SWAP_BASE_INPUT, 4)],
            logs,
        ),
    );
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::SwapWithoutEvent])
    );
}

fn initialize_ix(discriminator: [u8; 8], accounts: Vec<u8>, extra: &[u8]) -> Ix {
    let mut data = discriminator.to_vec();
    data.extend(111u64.to_le_bytes());
    data.extend(222u64.to_le_bytes());
    data.extend(0u64.to_le_bytes());
    data.extend(extra);
    Ix {
        top: 0,
        inner: None,
        program: 0,
        accounts,
        data,
    }
}

#[test]
fn the_newer_ways_to_open_a_pool_are_read_from_their_own_account_positions() {
    // initialize_v2: same positions as initialize, one more argument.
    let v2 = initialize_ix(cpmm::INITIALIZE_V2, (1..=13).collect(), &[1, 2]);
    let row = &decode(PROGRAM, &tx("v2", 1, vec![v2], vec![])).rows[0];
    assert_eq!(
        (
            row.kind,
            row.pool.clone(),
            row.mint_a.clone(),
            row.mint_b.clone()
        ),
        (Kind::PoolCreated, key(4), key(5), key(6))
    );
    assert_eq!((row.amount_a, row.amount_b), (111, 222));

    // initialize_with_permission: the payer comes first, so everything is one place later.
    let permissioned = initialize_ix(cpmm::INITIALIZE_WITH_PERMISSION, (1..=13).collect(), &[0]);
    let row = &decode(PROGRAM, &tx("perm", 1, vec![permissioned], vec![])).rows[0];
    assert_eq!(
        (row.pool.clone(), row.mint_a.clone(), row.mint_b.clone()),
        (key(5), key(6), key(7))
    );

    // Too short to hold both amounts.
    let mut short = initialize_ix(cpmm::INITIALIZE, (1..=13).collect(), &[]);
    short.data.truncate(20);
    assert_eq!(
        decode(PROGRAM, &tx("short-init", 1, vec![short], vec![])).skipped,
        vec![Skip::IxMalformed]
    );
}

#[test]
fn the_mainnet_program_id_is_a_different_program_to_the_devnet_one() {
    // A devnet swap is not this program's when the indexer is pointed at mainnet's id.
    let decoded = decode(
        cpmm::MAINNET_PROGRAM_ID,
        &fixture_tx("swap-base-input-top-level"),
    );
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::TxNotInvoked])
    );
}
