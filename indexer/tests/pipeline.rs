//! The three scenarios of M5-002 against a scripted source and the real Postgres 16.
//! Needs `docker compose up -d --wait`; with no database these fail, they do not skip.

mod common;

use std::time::SystemTime;

use common::*;
use futures::StreamExt;
use indexer::model::{Ix, Kind, TxView};
use indexer::pipeline::Stream;
use indexer::pipeline::{
    End, Item, ItemStream, REPLAY_OVERLAP_SLOTS, Source, SourceError, run_connection,
};
use indexer::program::{Dex, Program};
use indexer::store::{Gap, Scope, Store};
use tokio::sync::broadcast;

/// A stand-in chain: transactions by slot, and a script of how far each connection gets
/// before it drops. Like the real source, a replay delivers everything from the slot asked for.
struct FakeSource {
    chain: Vec<TxView>,
    tip: u64,
    /// The oldest slot it can still replay.
    first_available: u64,
    /// For each connection in turn, the last slot it delivers before dropping.
    drops_after: Vec<u64>,
    /// What each `connect` was asked for.
    asked_from: Vec<Option<u64>>,
}

impl FakeSource {
    fn new(chain: Vec<TxView>, drops_after: Vec<u64>) -> Self {
        let tip = chain.iter().map(|tx| tx.slot).max().unwrap_or(0);
        Self {
            chain,
            tip,
            first_available: 0,
            drops_after,
            asked_from: Vec::new(),
        }
    }
}

impl Source for FakeSource {
    async fn connect(&mut self, from_slot: Option<u64>) -> Result<ItemStream, SourceError> {
        self.asked_from.push(from_slot);
        if from_slot.is_some_and(|from| from < self.first_available) {
            return Err(SourceError::ReplayUnavailable(
                "Operation was attempted past the valid range".to_owned(),
            ));
        }
        let until = self.drops_after.remove(0);
        // With no slot asked for, a new connection starts at the first transaction, as a first run would.
        let from = from_slot.unwrap_or(0);
        let mut items = Vec::new();
        let mut slots: Vec<u64> = self
            .chain
            .iter()
            .map(|tx| tx.slot)
            .filter(|slot| (from..=until).contains(slot))
            .collect();
        slots.sort_unstable();
        slots.dedup();
        for slot in slots {
            items.push(Ok(Item::BlockTime {
                slot,
                unix_seconds: 1_796_000_000 + slot as i64,
            }));
            for tx in self.chain.iter().filter(|tx| tx.slot == slot) {
                items.push(Ok(Item::Tx {
                    tx: tx.clone(),
                    received_at: SystemTime::now(),
                }));
            }
            items.push(Ok(Item::SlotConfirmed(slot)));
        }
        items.push(Err(SourceError::Disconnected(
            "the script dropped the stream".to_owned(),
        )));
        Ok(futures::stream::iter(items).boxed())
    }

    async fn first_available(&mut self) -> Result<u64, SourceError> {
        Ok(self.first_available)
    }

    async fn tip(&mut self) -> Result<u64, SourceError> {
        Ok(self.tip)
    }
}

async fn identities(store: &Store, scope: &Scope) -> Vec<(u64, String, i32, i32)> {
    let mut rows: Vec<_> = store
        .latest(scope, 500)
        .await
        .unwrap()
        .into_iter()
        .map(|r| {
            (
                r.row.slot,
                r.row.signature,
                r.row.ix_index,
                r.row.inner_index,
            )
        })
        .collect();
    rows.sort();
    rows
}

fn dropped(end: End) {
    assert!(
        matches!(end, End::Source(SourceError::Disconnected(_))),
        "{end}"
    );
}

#[tokio::test]
async fn s1_a_swap_that_lands_is_stored_with_every_column_and_sent_to_the_feed() {
    let (store, scope) = store("s1").await;
    let (feed, mut listener) = broadcast::channel(16);
    let sig = signature(&scope, 1);
    let mut source = FakeSource::new(vec![swap_tx(&sig, 100, 1_500_000, 42)], vec![100]);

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
        (1_500_000, 42, sig.clone(), 100)
    );
    assert!(
        !stored[0].backfilled,
        "a first run has no cursor, so nothing is a replay"
    );
    // The feed got the same row, at once.
    let sent = listener
        .try_recv()
        .expect("the row was not sent to the feed");
    assert_eq!(sent.row, *row);
    // The block's time is known, so the row has a latency.
    assert_eq!(stored[0].block_time, Some(1_796_000_100));
    assert!(stored[0].latency_ms.is_some());
    assert_eq!(store.cursor(&scope).await.unwrap(), Some(100));
}

#[tokio::test]
async fn s1_an_amount_larger_than_a_signed_64_bit_number_is_stored_exactly() {
    let (store, scope) = store("s1-big").await;
    let (feed, _) = broadcast::channel(16);
    let mut source = FakeSource::new(
        vec![swap_tx(&signature(&scope, 1), 5, u64::MAX, u64::MAX - 1)],
        vec![5],
    );
    dropped(run_connection(&mut source, &store, &single(&scope), &feed).await);
    let row = &store.latest(&scope, 1).await.unwrap()[0].row;
    assert_eq!((row.amount_a, row.amount_b), (u64::MAX, u64::MAX - 1));
}

#[tokio::test]
async fn s2_after_a_drop_the_gap_is_backfilled_and_nothing_is_stored_twice() {
    let (store, scope) = store("s2").await;
    let (feed, _) = broadcast::channel(64);
    // Slots 1000..=1010, one swap each, and two swaps in slot 1005.
    let mut chain: Vec<TxView> = (1000..=1010)
        .map(|slot| swap_tx(&signature(&scope, slot), slot, slot, 1))
        .collect();
    chain.push(swap_tx(&signature(&scope, 9_999), 1005, 7, 7));
    // The first connection sees slots up to 1003 and drops. The chain carries on to 1010 meanwhile.
    let mut source = FakeSource::new(chain.clone(), vec![1003, 1010]);

    dropped(run_connection(&mut source, &store, &single(&scope), &feed).await);
    assert_eq!(identities(&store, &scope).await.len(), 4);
    assert_eq!(store.cursor(&scope).await.unwrap(), Some(1003));

    dropped(run_connection(&mut source, &store, &single(&scope), &feed).await);

    // The second connection asked to replay from before the last stored slot.
    assert_eq!(
        source.asked_from,
        vec![None, Some(1003 - REPLAY_OVERLAP_SLOTS)]
    );
    // Every transaction of the chain is there exactly once: the gap 1004..=1010 was filled.
    let mut expected: Vec<_> = chain
        .iter()
        .map(|tx| (tx.slot, tx.signature.clone(), 0, -1))
        .collect();
    expected.sort();
    assert_eq!(identities(&store, &scope).await, expected);
    // The replay resent slots 1000..=1003; they were recognised, not stored again.
    let counters = store.counters(&scope).await.unwrap();
    assert_eq!(counters["rows_already_stored"], 4);
    assert_eq!(counters["rows_live"], 4);
    assert_eq!(counters["rows_backfilled"], 8);
    assert_eq!(store.cursor(&scope).await.unwrap(), Some(1010));
    assert_eq!(store.gaps(&scope).await.unwrap(), vec![]);
    // Rows that came by replay say so, and are left out of the latency figure.
    let stored = store.latest(&scope, 500).await.unwrap();
    assert!(stored.iter().all(|r| r.backfilled == (r.row.slot > 1003)));
    assert_eq!(store.latency(&scope, 5_000).await.unwrap().rows, 4);
}

#[tokio::test]
async fn s2_the_same_transaction_delivered_twice_is_stored_once() {
    let (store, scope) = store("s2-twice").await;
    let (feed, mut listener) = broadcast::channel(16);
    let tx = swap_tx(&signature(&scope, 1), 50, 10, 9);
    let mut source = FakeSource::new(vec![tx.clone(), tx], vec![50]);
    dropped(run_connection(&mut source, &store, &single(&scope), &feed).await);
    assert_eq!(identities(&store, &scope).await.len(), 1);
    assert_eq!(
        store.counters(&scope).await.unwrap()["rows_already_stored"],
        1
    );
    assert!(listener.try_recv().is_ok());
    assert!(
        listener.try_recv().is_err(),
        "the feed was sent the same row twice"
    );
}

#[tokio::test]
async fn s2_a_gap_too_old_to_replay_is_recorded_as_a_gap_and_the_service_resumes_after_it() {
    let (store, scope) = store("s2-too-old").await;
    let (feed, _) = broadcast::channel(16);
    let chain = vec![
        swap_tx(&signature(&scope, 1), 100, 1, 1),
        swap_tx(&signature(&scope, 2), 5_000, 2, 2),
        swap_tx(&signature(&scope, 3), 9_000, 3, 3),
    ];
    let mut source = FakeSource::new(chain, vec![100, 9_000]);
    dropped(run_connection(&mut source, &store, &single(&scope), &feed).await);

    // While it was away the source dropped everything before slot 8000, slot 5000's swap with it.
    source.first_available = 8_000;
    dropped(run_connection(&mut source, &store, &single(&scope), &feed).await);

    assert_eq!(
        source.asked_from,
        vec![None, Some(100 - REPLAY_OVERLAP_SLOTS), Some(8_000)]
    );
    let gaps = store.gaps(&scope).await.unwrap();
    assert_eq!(gaps.len(), 1);
    assert_eq!((gaps[0].from_slot, gaps[0].to_slot), (101, 7_999));
    assert!(
        gaps[0].reason.contains("past the valid range"),
        "{}",
        gaps[0].reason
    );
    // The lost swap is not there and is not invented; the one after the gap is.
    let slots: Vec<u64> = identities(&store, &scope)
        .await
        .into_iter()
        .map(|r| r.0)
        .collect();
    assert_eq!(slots, vec![100, 9_000]);
}

#[tokio::test]
async fn s2_a_replay_refused_for_a_slot_the_source_says_it_still_has_is_an_error_not_a_gap() {
    let (store, scope) = store("s2-refused").await;
    let (feed, _) = broadcast::channel(16);
    store.advance_cursor(&scope, 500).await.unwrap();
    struct Contradictory;
    impl Source for Contradictory {
        async fn connect(&mut self, _: Option<u64>) -> Result<ItemStream, SourceError> {
            Err(SourceError::ReplayUnavailable("no".to_owned()))
        }
        async fn first_available(&mut self) -> Result<u64, SourceError> {
            Ok(10)
        }
        async fn tip(&mut self) -> Result<u64, SourceError> {
            Ok(600)
        }
    }
    let end = run_connection(&mut Contradictory, &store, &single(&scope), &feed).await;
    assert!(
        matches!(end, End::Source(SourceError::ReplayUnavailable(_))),
        "{end}"
    );
    assert_eq!(store.gaps(&scope).await.unwrap(), Vec::<Gap>::new());
    assert_eq!(
        store.cursor(&scope).await.unwrap(),
        Some(500),
        "the cursor must not move when nothing was read"
    );
}

#[tokio::test]
async fn s3_unrecognised_and_malformed_data_is_counted_and_the_service_keeps_storing() {
    let (store, scope) = store("s3").await;
    let (feed, _) = broadcast::channel(16);
    let unknown = tx(
        &signature(&scope, 1),
        10,
        vec![Ix {
            top: 0,
            inner: None,
            program: 0,
            accounts: vec![1],
            data: vec![7; 12],
        }],
        vec![],
    );
    let mut cut = swap_event_bytes(4, 10, 9, 20, 21);
    cut.truncate(40);
    let malformed = tx(
        &signature(&scope, 2),
        11,
        vec![swap_ix(0, None, indexer::cpmm::SWAP_BASE_INPUT, 4)],
        invoke_logs(&[data_log(&cut)]),
    );
    let mut failed = swap_tx(&signature(&scope, 3), 12, 1, 1);
    failed.failed = true;
    let good = swap_tx(&signature(&scope, 4), 13, 77, 76);
    let mut source = FakeSource::new(vec![unknown, malformed, failed, good.clone()], vec![13]);

    dropped(run_connection(&mut source, &store, &single(&scope), &feed).await);

    // Only the good one is a row, and it came after the three bad ones.
    assert_eq!(
        identities(&store, &scope).await,
        vec![(13, good.signature, 0, -1)]
    );
    let counters = store.counters(&scope).await.unwrap();
    assert_eq!(counters["tx_seen"], 4);
    assert_eq!(counters["skipped_ix_unknown"], 1);
    assert_eq!(counters["skipped_event_malformed"], 1);
    assert_eq!(counters["skipped_tx_failed"], 1);
    assert_eq!(counters["rows_live"], 1);
    // The bad ones did not stall the cursor either.
    assert_eq!(store.cursor(&scope).await.unwrap(), Some(13));
}

#[tokio::test]
async fn the_cursor_never_moves_backwards() {
    let (store, scope) = store("cursor").await;
    store.advance_cursor(&scope, 900).await.unwrap();
    store.advance_cursor(&scope, 400).await.unwrap();
    assert_eq!(store.cursor(&scope).await.unwrap(), Some(900));
}

#[tokio::test]
async fn reaches_the_pinned_postgres_16() {
    let (store, _) = store("version").await;
    let version = store.server_version_num().await.unwrap();
    assert_eq!(version / 10_000, 16, "server_version_num was {version}");
}

fn damm_fixture(name: &str, slot: u64) -> TxView {
    let mut tx = fixture_tx(&format!("damm-v2/{name}"));
    tx.slot = slot;
    tx
}

/// M5-005-S1 and S3: both programs on one stream, into the same table and feed.
#[tokio::test]
async fn m5_005_a_second_programs_swaps_are_stored_beside_the_firsts_and_what_it_cannot_read_stops_neither()
 {
    let (store, scope) = store("two-programs").await;
    let (feed, mut listener) = broadcast::channel(16);
    let cpmm = Program {
        dex: Dex::RaydiumCpmm,
        id: PROGRAM.to_owned(),
    };
    let damm = Program {
        dex: Dex::MeteoraDammV2,
        id: indexer::damm_v2::PROGRAM_ID.to_owned(),
    };
    let stream = Stream::new(
        &scope.network,
        &scope.source,
        vec![cpmm.clone(), damm.clone()],
    );

    // An instruction of the second program that is in no interface file this indexer knows.
    let mut unknown = damm_fixture("devnet-swap2-top-level", 102);
    unknown.signature = signature(&scope, 102);
    for ix in &mut unknown.instructions {
        if unknown.accounts[ix.program as usize] == damm.id && ix.inner.is_none() {
            ix.data[..8].copy_from_slice(&[7; 8]);
        }
    }
    let mut failed = swap_tx(&signature(&scope, 104), 104, 5, 5);
    failed.failed = true;
    let mut neither = swap_tx(&signature(&scope, 105), 105, 5, 5);
    neither.accounts[0] = key(99);
    // A row is unique by signature across the whole table, so a rerun on the same database
    // needs the saved transaction under a signature of this run.
    let mut real = damm_fixture("devnet-swap2-top-level", 101);
    real.signature = signature(&scope, 101);
    let mut source = FakeSource::new(
        vec![
            swap_tx(&signature(&scope, 100), 100, 1_000, 10),
            real.clone(),
            unknown,
            swap_tx(&signature(&scope, 103), 103, 2_000, 20),
            failed,
            neither,
        ],
        vec![105],
    );

    dropped(run_connection(&mut source, &store, &stream, &feed).await);

    // Newest first: the first program's row after the unreadable one arrived all the same.
    let stored = store.latest(&stream.scope, 10).await.unwrap();
    let seen: Vec<(u64, &str)> = stored
        .iter()
        .map(|r| (r.row.slot, r.program.as_str()))
        .collect();
    assert_eq!(
        seen,
        vec![
            (103, cpmm.id.as_str()),
            (101, damm.id.as_str()),
            (100, cpmm.id.as_str())
        ]
    );
    let meteora = &stored[1];
    assert_eq!(meteora.row.signature, real.signature);
    assert_eq!(meteora.row.kind, Kind::Swap);
    for _ in 0..3 {
        listener.try_recv().unwrap();
    }
    assert!(listener.try_recv().is_err());

    // The stream counts whole transactions once; each program counts what is its own.
    let of_stream = store.counters(&stream.scope).await.unwrap();
    assert_eq!(of_stream["tx_seen"], 6);
    assert_eq!(of_stream["skipped_tx_failed"], 1);
    assert_eq!(of_stream["skipped_tx_not_invoked"], 1);
    let of_cpmm = store.counters(&stream.program_scope(&cpmm)).await.unwrap();
    assert_eq!(of_cpmm["rows_live"], 2);
    assert_eq!(of_cpmm.get("skipped_tx_not_invoked"), None);
    let of_damm = store.counters(&stream.program_scope(&damm)).await.unwrap();
    assert_eq!(of_damm["rows_live"], 1);
    assert_eq!(of_damm["skipped_ix_unknown"], 1);
    // The swap whose instruction was unreadable left its event with nothing to belong to.
    assert_eq!(of_damm["skipped_event_without_swap"], 1);
    assert_eq!(store.cursor(&stream.scope).await.unwrap(), Some(105));
}
