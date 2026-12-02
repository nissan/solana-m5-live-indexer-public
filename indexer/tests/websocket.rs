//! M5-007: the log-only source. Real mainnet notifications saved in the repository, a scripted
//! stand-in for the socket, and the real Postgres 16. No network.

mod common;

use std::time::SystemTime;

use common::*;
use futures::StreamExt;
use indexer::cpmm::{self, decode, decode_logs};
use indexer::model::Kind;
use indexer::model::Skip;
use indexer::pipeline::{
    End, Item, ItemStream, REPLAY_OVERLAP_SLOTS, Source, SourceError, run_connection,
};
use indexer::websocket::{Parsed, SLOT_MARGIN, WebSocketLogs, parse, scrub};
use tokio::sync::broadcast;

const MAINNET: &str = cpmm::MAINNET_PROGRAM_ID;

fn saved(name: &str) -> String {
    let path = format!(
        "{}/tests/fixtures/mainnet-logs/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(path).unwrap()
}

fn notification(name: &str) -> (String, u64, bool, Vec<String>) {
    match parse(&saved(&format!("{name}.notification"))) {
        Parsed::Logs {
            signature,
            slot,
            failed,
            logs,
        } => (signature, slot, failed, logs),
        other => panic!("{name} did not parse as a log notification: {other:?}"),
    }
}

/// On real mainnet swaps, the log alone gives exactly the rows the whole transaction gives:
/// same pool, mints, amounts and the same instruction and inner indexes.
#[test]
fn a_real_notification_alone_gives_the_same_rows_as_the_whole_transaction() {
    for (name, rows) in [
        ("swap-top-level", 1),
        ("swap-inner", 1),
        ("two-swaps-beside-a-clmm-swap", 2),
    ] {
        let (signature, slot, failed, logs) = notification(name);
        let from_logs = decode_logs(MAINNET, &signature, slot, failed, &logs);
        let transaction: serde_json::Value =
            serde_json::from_str(&saved(&format!("{name}.transaction"))).unwrap();
        let from_transaction = decode(MAINNET, &indexer::fixture::tx_view(&transaction).unwrap());
        assert_eq!(from_logs.skipped, vec![], "{name}");
        assert_eq!(from_transaction.skipped, vec![], "{name}");
        assert_eq!(from_logs.rows.len(), rows, "{name}");
        assert_eq!(from_logs.rows, from_transaction.rows, "{name}");
        assert!(
            from_logs
                .rows
                .iter()
                .all(|row| row.kind == Kind::Swap && row.amount_a > 0 && row.amount_b > 0)
        );
    }
}

/// Found in the capture, not planned: Raydium's CLMM program writes an event with the same
/// eight leading bytes as CPMM's swap event and a different layout. One real transaction has
/// a CLMM swap and two CPMM swaps. Only the two written while CPMM itself ran are rows.
#[test]
fn a_real_event_with_the_same_leading_bytes_from_another_raydium_program_is_not_taken() {
    use base64::Engine;
    let (signature, slot, failed, logs) = notification("two-swaps-beside-a-clmm-swap");
    let lookalikes = logs
        .iter()
        .filter_map(|line| line.strip_prefix("Program data: "))
        .filter_map(|data| base64::engine::general_purpose::STANDARD.decode(data).ok())
        .filter(|bytes| bytes.starts_with(&cpmm::SWAP_EVENT))
        .count();
    assert_eq!(
        lookalikes, 3,
        "the log holds three events that begin like a CPMM swap event"
    );
    assert!(logs.iter().any(|line| {
        line.starts_with("Program CAMMCzo5YL8w4VFF8KVHrK22GGUsp5VTaW7grrKgrWqK invoke")
    }));
    assert_eq!(
        decode_logs(MAINNET, &signature, slot, failed, &logs)
            .rows
            .len(),
        2
    );
}

#[test]
fn real_notifications_with_nothing_to_store_are_counted_by_kind() {
    let (signature, slot, failed, logs) = notification("invoked-no-swap");
    let decoded = decode_logs(MAINNET, &signature, slot, failed, &logs);
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::NoSwapEvent])
    );

    let (signature, slot, failed, logs) = notification("named-not-invoked");
    let decoded = decode_logs(MAINNET, &signature, slot, failed, &logs);
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::TxNotInvoked])
    );
}

#[test]
fn a_real_slot_notification_and_a_refusal_are_read_for_what_they_are() {
    assert!(matches!(parse(&saved("slot.notification")), Parsed::Slot(slot) if slot > 400_000_000));
    // The words Helius used when it refused its filtered subscription on the free plan.
    let refusal = r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32600,"message":"transactionSubscribe is not available on the free plan"}}"#;
    assert_eq!(
        parse(refusal),
        Parsed::Refused("transactionSubscribe is not available on the free plan".to_owned())
    );
    assert_eq!(
        parse(r#"{"jsonrpc":"2.0","result":5715,"id":1}"#),
        Parsed::Other
    );
    assert_eq!(parse("not json at all"), Parsed::Other);
    assert_eq!(
        parse(r#"{"method":"logsNotification","params":{"result":{"value":{}}}}"#),
        Parsed::Other
    );
}

#[test]
fn a_slot_the_node_reports_moves_the_cursor_only_to_the_margin_behind_it() {
    use indexer::websocket::item_for;
    let now = SystemTime::now();
    // The node reports a slot when it first processes it; that slot's confirmed logs come later.
    assert!(
        matches!(item_for(Parsed::Slot(476_070_000), now), Some(Ok(Item::SlotConfirmed(slot))) if slot == 476_070_000 - SLOT_MARGIN)
    );
    assert!(matches!(
        item_for(Parsed::Slot(5), now),
        Some(Ok(Item::SlotConfirmed(0)))
    ));
    // A refused subscription ends the connection with the node's own words; it is not ignored.
    assert!(
        matches!(item_for(Parsed::Refused("not on this plan".to_owned()), now), Some(Err(SourceError::Disconnected(why))) if why.contains("not on this plan"))
    );
    assert!(item_for(Parsed::Other, now).is_none());
    let (signature, slot, failed, logs) = notification("swap-top-level");
    let expected = signature.clone();
    assert!(
        matches!(item_for(Parsed::Logs { signature, slot, failed, logs }, now), Some(Ok(Item::Logs { signature, .. })) if signature == expected)
    );
}

// From here on the notifications are made up.

fn swap_logs(events: &[Vec<u8>]) -> Vec<String> {
    let lines: Vec<String> = events.iter().map(|bytes| data_log(bytes)).collect();
    let mut logs = vec![format!("Program {MAINNET} invoke [1]")];
    logs.extend(lines);
    logs.push(format!("Program {MAINNET} success"));
    logs
}

#[test]
fn s3_failed_cut_short_and_malformed_notifications_are_counted_and_give_no_row() {
    let good = swap_event_bytes(4, 10, 9, 20, 21);
    // Failed: whatever its log says, nothing in it happened.
    let decoded = decode_logs(
        MAINNET,
        "failed",
        1,
        true,
        &swap_logs(std::slice::from_ref(&good)),
    );
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::TxFailed])
    );
    // The event cut short.
    let mut cut = good.clone();
    cut.truncate(50);
    let decoded = decode_logs(MAINNET, "cut", 1, false, &swap_logs(&[cut]));
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::EventMalformed])
    );
    // Not base64.
    let mut logs = swap_logs(&[]);
    logs.insert(1, "Program data: ***".to_owned());
    let decoded = decode_logs(MAINNET, "garbage", 1, false, &logs);
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::EventMalformed])
    );
    // The node cut the log: said, and not also called "no swap event".
    let mut logs = swap_logs(&[]);
    logs.push("Log truncated".to_owned());
    let decoded = decode_logs(MAINNET, "truncated", 1, false, &logs);
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::LogTruncated])
    );
    // A bad event beside a good one: the good one is still a row.
    let mut bad = good.clone();
    bad.truncate(20);
    let decoded = decode_logs(MAINNET, "mixed", 1, false, &swap_logs(&[bad, good]));
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (1, vec![Skip::EventMalformed])
    );
}

#[test]
fn an_event_logged_by_another_program_is_not_a_row() {
    let impostor = "11111111111111111111111111111111";
    let logs = vec![
        format!("Program {impostor} invoke [1]"),
        data_log(&swap_event_bytes(4, 999_999, 1, 20, 21)),
        // A program can log any text, but only behind the node's own "Program log: " prefix.
        format!("Program log: Program {MAINNET} invoke [2]"),
        data_log(&swap_event_bytes(4, 999_999, 1, 20, 21)),
        format!("Program {impostor} success"),
        format!("Program {MAINNET} invoke [1]"),
        format!("Program {MAINNET} success"),
    ];
    let decoded = decode_logs(MAINNET, "impostor", 1, false, &logs);
    assert_eq!(
        (decoded.rows.len(), decoded.skipped),
        (0, vec![Skip::NoSwapEvent])
    );
}

#[test]
fn the_key_is_taken_out_of_an_error_before_it_can_be_printed() {
    let key = "0f0f0f0f-aaaa-bbbb-cccc-121212121212";
    let error = format!("failed to connect to wss://mainnet.example/?api-key={key}: timed out");
    assert_eq!(
        scrub(&error, key),
        "failed to connect to wss://mainnet.example/?api-key=<key>: timed out"
    );
    assert_eq!(scrub("nothing secret", ""), "nothing secret");
}

#[test]
fn it_subscribes_to_the_programs_confirmed_logs_and_to_slots_and_to_nothing_else() {
    let source = WebSocketLogs::new(
        "wss://example.invalid",
        "https://example.invalid",
        "not-a-real-key".to_owned(),
        MAINNET.to_owned(),
    );
    let [logs, slots] = source.subscriptions();
    assert_eq!(logs["method"], "logsSubscribe");
    assert_eq!(logs["params"][0]["mentions"][0], MAINNET);
    assert_eq!(logs["params"][1]["commitment"], "confirmed");
    assert_eq!(slots["method"], "slotSubscribe");
}

/// A stand-in socket with no replay: each connection delivers the notifications of the slots
/// it is told to and then drops. Like the real one it reports slots held back by the margin.
struct NoReplay {
    /// (slot, signature, amount) for each swap on the stand-in chain.
    chain: Vec<(u64, String, u64)>,
    /// For each connection in turn, the slots it is connected for.
    connections: Vec<(u64, u64)>,
    opened: usize,
    pending: Option<(u64, ItemStream)>,
    asked_from: Vec<Option<u64>>,
}

impl NoReplay {
    fn open(&mut self) -> (u64, ItemStream) {
        let (first, last) = self.connections[self.opened];
        let slots = first..=last;
        self.opened += 1;
        let mut items = Vec::new();
        for slot in slots.clone() {
            items.push(Ok(Item::SlotConfirmed(slot.saturating_sub(SLOT_MARGIN))));
            for (_, signature, amount) in self.chain.iter().filter(|(s, _, _)| *s == slot) {
                items.push(Ok(Item::Logs {
                    signature: signature.clone(),
                    slot,
                    failed: false,
                    logs: swap_logs(&[swap_event_bytes(4, *amount, 1, 20, 21)]),
                    received_at: SystemTime::now(),
                }));
            }
        }
        items.push(Ok(Item::Count("block_time_unavailable")));
        items.push(Err(SourceError::Disconnected(
            "the script dropped the socket".to_owned(),
        )));
        (*slots.start(), futures::stream::iter(items).boxed())
    }
}

impl Source for NoReplay {
    async fn connect(&mut self, from_slot: Option<u64>) -> Result<ItemStream, SourceError> {
        self.asked_from.push(from_slot);
        match (from_slot, self.pending.take()) {
            (None, _) => Ok(self.open().1),
            (Some(from), Some((slot, stream))) if from == slot => Ok(stream),
            (Some(_), _) => Err(SourceError::ReplayUnavailable(
                "this source has no replay".to_owned(),
            )),
        }
    }

    async fn first_available(&mut self) -> Result<u64, SourceError> {
        let (slot, stream) = self.open();
        self.pending = Some((slot, stream));
        Ok(slot)
    }

    async fn tip(&mut self) -> Result<u64, SourceError> {
        Ok(0)
    }
}

fn dropped(end: End) {
    assert!(
        matches!(end, End::Source(SourceError::Disconnected(_))),
        "{end}"
    );
}

#[tokio::test]
async fn s1_a_swap_from_a_notification_is_stored_with_every_column_and_sent_to_the_feed() {
    let (store, mut scope) = store("ws-s1").await;
    scope.program = MAINNET.to_owned();
    let (feed, mut listener) = broadcast::channel(16);
    let signature = signature(&scope, 1);
    let mut source = NoReplay {
        chain: vec![(5_000, signature.clone(), 1_234)],
        connections: vec![(5_000, 5_000)],
        opened: 0,
        pending: None,
        asked_from: vec![],
    };

    dropped(run_connection(&mut source, &store, &single(&scope), &feed).await);

    let stored = store.latest(&scope, 10).await.unwrap();
    assert_eq!(stored.len(), 1);
    let row = &stored[0].row;
    assert_eq!(
        (
            row.kind,
            row.pool.clone(),
            row.mint_a.clone(),
            row.mint_b.clone()
        ),
        (Kind::Swap, key(4), key(20), key(21))
    );
    assert_eq!(
        (row.amount_a, row.amount_b, row.signature.clone(), row.slot),
        (1_234, 1, signature, 5_000)
    );
    assert!(!stored[0].backfilled);
    assert_eq!(
        listener
            .try_recv()
            .expect("the row was not sent to the feed")
            .row,
        *row
    );
    // A block time the source could not get is counted, and the row simply has no latency.
    assert_eq!(
        store.counters(&scope).await.unwrap()["block_time_unavailable"],
        1
    );
    assert_eq!(stored[0].latency_ms, None);
    // The cursor is held back by the margin, not put at the slot just reported.
    assert_eq!(
        store.cursor(&scope).await.unwrap(),
        Some(5_000 - SLOT_MARGIN)
    );
}

#[tokio::test]
async fn s2_after_a_drop_the_missed_slots_are_a_recorded_gap_and_no_row_is_claimed_or_doubled() {
    let (store, mut scope) = store("ws-s2").await;
    scope.program = MAINNET.to_owned();
    let (feed, _) = broadcast::channel(64);
    // One swap in each of slots 10000..=10300.
    let chain: Vec<_> = (10_000..=10_300u64)
        .map(|slot| (slot, signature(&scope, slot), slot))
        .collect();
    // Connected for 10000..=10100, then away, then back for 10200..=10300.
    let mut source = NoReplay {
        chain,
        connections: vec![(10_000, 10_100), (10_200, 10_300)],
        opened: 0,
        pending: None,
        asked_from: vec![],
    };

    dropped(run_connection(&mut source, &store, &single(&scope), &feed).await);
    assert_eq!(
        store.cursor(&scope).await.unwrap(),
        Some(10_100 - SLOT_MARGIN)
    );

    dropped(run_connection(&mut source, &store, &single(&scope), &feed).await);

    // It asked for a replay, was told there is none, and resumed from where the socket is now.
    assert_eq!(
        source.asked_from,
        vec![
            None,
            Some(10_100 - SLOT_MARGIN - REPLAY_OVERLAP_SLOTS),
            Some(10_200)
        ]
    );
    let slots: Vec<u64> = {
        let mut slots: Vec<u64> = store
            .latest(&scope, 500)
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.row.slot)
            .collect();
        slots.sort_unstable();
        slots
    };
    // Every slot it was connected for is stored once; no slot of the absence is.
    let expected: Vec<u64> = (10_000..=10_100).chain(10_200..=10_300).collect();
    assert_eq!(slots, expected);
    // The gap is stated, and it is wide enough: it starts the margin before the last slot seen,
    // because that slot's confirmed logs may not have arrived before the drop.
    let gaps = store.gaps(&scope).await.unwrap();
    assert_eq!(gaps.len(), 1);
    assert_eq!(
        (gaps[0].from_slot, gaps[0].to_slot),
        (10_100 - SLOT_MARGIN + 1, 10_199)
    );
    assert!(gaps[0].reason.contains("no replay"), "{}", gaps[0].reason);
    // Nothing is called backfilled: this source never gets anything back.
    assert!(
        store
            .latest(&scope, 500)
            .await
            .unwrap()
            .iter()
            .all(|r| !r.backfilled)
    );
    let counters = store.counters(&scope).await.unwrap();
    assert_eq!(
        (
            counters["rows_live"],
            counters.get("rows_backfilled"),
            counters["gaps_recorded"]
        ),
        (202, None, 1)
    );
}

#[tokio::test]
async fn s2_the_same_notification_twice_is_stored_once() {
    let (store, mut scope) = store("ws-s2-twice").await;
    scope.program = MAINNET.to_owned();
    let (feed, _) = broadcast::channel(16);
    let signature = signature(&scope, 1);
    let mut source = NoReplay {
        chain: vec![(700, signature.clone(), 5), (700, signature, 5)],
        connections: vec![(700, 700)],
        opened: 0,
        pending: None,
        asked_from: vec![],
    };
    dropped(run_connection(&mut source, &store, &single(&scope), &feed).await);
    assert_eq!(store.latest(&scope, 10).await.unwrap().len(), 1);
    assert_eq!(
        store.counters(&scope).await.unwrap()["rows_already_stored"],
        1
    );
}
