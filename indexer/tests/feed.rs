//! The feed's HTTP answers, against the real Postgres 16.

mod common;

use std::time::SystemTime;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use http_body_util::BodyExt;
use indexer::feed::{Feed, router};
use indexer::store::Gap;
use tokio::sync::broadcast;
use tower::ServiceExt;

async fn get(feed: &Feed, path: &str) -> (StatusCode, serde_json::Value) {
    let response = router(feed.clone(), None)
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn events_are_newest_first_with_amounts_as_text_and_the_limit_is_bounded() {
    let (store, scope) = store("feed-events").await;
    let (rows, _) = broadcast::channel(4);
    for n in 1..=3u64 {
        let tx = swap_tx(&signature(&scope, n), 100 + n, u64::MAX, n);
        let row = indexer::cpmm::decode(PROGRAM, &tx).rows.remove(0);
        store
            .insert(&scope, &row, false, SystemTime::now())
            .await
            .unwrap();
    }
    let feed = Feed {
        store,
        subscribed: single(&scope),
        rows,
    };

    let (status, body) = get(&feed, "/api/events").await;
    assert_eq!(status, StatusCode::OK);
    let slots: Vec<u64> = body
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["slot"].as_u64().unwrap())
        .collect();
    assert_eq!(slots, vec![103, 102, 101]);
    // A u64 does not survive as a JSON number in a browser, so amounts are text.
    assert_eq!(body[0]["amount_a"], "18446744073709551615");
    assert_eq!(body[0]["kind"], "swap");
    assert_eq!(body[0]["pool"], key(4));

    assert_eq!(
        get(&feed, "/api/events?limit=2")
            .await
            .1
            .as_array()
            .unwrap()
            .len(),
        2
    );
    // Zero, negative and huge limits are brought into range, not passed to the database.
    assert_eq!(
        get(&feed, "/api/events?limit=0")
            .await
            .1
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        get(&feed, "/api/events?limit=-5")
            .await
            .1
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        get(&feed, "/api/events?limit=99999999")
            .await
            .1
            .as_array()
            .unwrap()
            .len(),
        3
    );
    // Not a number at all is refused before the database is asked.
    assert_eq!(
        get(&feed, "/api/events?limit=1;DROP%20TABLE%20events")
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        get(&feed, "/api/events").await.1.as_array().unwrap().len(),
        3
    );
}

#[tokio::test]
async fn stats_report_the_cursor_the_counts_the_gaps_and_the_latency_against_the_target() {
    let (store, scope) = store("feed-stats").await;
    let (rows, _) = broadcast::channel(4);
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    // One row whose block was two seconds ago, one whose block was a minute ago.
    for (n, age) in [(1u64, 2i64), (2, 60)] {
        let tx = swap_tx(&signature(&scope, n), 200 + n, 5, 4);
        let row = indexer::cpmm::decode(PROGRAM, &tx).rows.remove(0);
        store
            .set_block_time(&scope, 200 + n, now - age)
            .await
            .unwrap();
        store
            .insert(&scope, &row, false, SystemTime::now())
            .await
            .unwrap();
    }
    store.advance_cursor(&scope, 202).await.unwrap();
    store.bump(&scope, "skipped_ix_unknown", 3).await.unwrap();
    store
        .record_gap(
            &scope,
            &Gap {
                from_slot: 10,
                to_slot: 20,
                reason: "test".to_owned(),
            },
        )
        .await
        .unwrap();
    let feed = Feed {
        store,
        subscribed: single(&scope),
        rows,
    };

    let (status, body) = get(&feed, "/api/stats").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["cursor"], 202);
    assert_eq!(body["scope"]["network"], scope.network);
    assert_eq!(body["counters"]["skipped_ix_unknown"], 3);
    assert_eq!(body["gaps"][0]["from_slot"], 10);
    assert_eq!(body["latency"]["target_ms"], 5_000);
    assert_eq!(body["latency"]["rows"], 2);
    // The two-second row is inside the target; the one-minute row is not.
    assert_eq!(body["latency"]["within_target"], 1);
    assert!(body["latency"]["max_ms"].as_i64().unwrap() >= 59_000);
}

#[tokio::test]
async fn one_scopes_rows_are_not_shown_under_another() {
    let (store, scope) = store("feed-scope").await;
    let (rows, _) = broadcast::channel(4);
    let row = indexer::cpmm::decode(PROGRAM, &swap_tx(&signature(&scope, 1), 1, 1, 1))
        .rows
        .remove(0);
    store
        .insert(&scope, &row, false, SystemTime::now())
        .await
        .unwrap();
    let mut other = scope.clone();
    other.source = "another-source".to_owned();
    let feed = Feed {
        store,
        subscribed: single(&other),
        rows,
    };
    assert_eq!(
        get(&feed, "/api/events").await.1.as_array().unwrap().len(),
        0
    );
}

#[tokio::test]
async fn with_two_programs_the_statistics_name_each_and_add_their_counts_up() {
    use indexer::pipeline::Stream;
    use indexer::program::Program;
    let (store, scope) = store("feed-two").await;
    let (rows, _) = broadcast::channel(4);
    let programs = vec![
        Program::named("raydium-cpmm", "devnet").unwrap(),
        Program::named("meteora-damm-v2", "devnet").unwrap(),
    ];
    let subscribed = Stream::new(&scope.network, &scope.source, programs.clone());
    store.bump(&subscribed.scope, "tx_seen", 9).await.unwrap();
    for (program, live) in programs.iter().zip([4, 2]) {
        let own = subscribed.program_scope(program);
        store.bump(&own, "rows_live", live).await.unwrap();
        let mut row = indexer::cpmm::decode(
            PROGRAM,
            &swap_tx(&signature(&own, 1), 50 + live as u64, 1, 1),
        )
        .rows
        .remove(0);
        row.signature = format!("{}-{live}", row.signature);
        store
            .insert(&own, &row, false, SystemTime::now())
            .await
            .unwrap();
    }
    let feed = Feed {
        store,
        subscribed,
        rows,
    };

    let (_, stats) = get(&feed, "/api/stats").await;
    assert_eq!(stats["counters"]["tx_seen"], 9);
    assert_eq!(stats["counters"]["rows_live"], 6);
    assert_eq!(stats["programs"][0]["label"], "Raydium CPMM");
    assert_eq!(stats["programs"][0]["counters"]["rows_live"], 4);
    assert_eq!(stats["programs"][1]["name"], "meteora-damm-v2");
    assert_eq!(stats["programs"][1]["id"], indexer::damm_v2::PROGRAM_ID);
    assert_eq!(stats["programs"][1]["counters"]["rows_live"], 2);

    // Each row says which program it came from.
    let (_, events) = get(&feed, "/api/events").await;
    let from: Vec<&str> = events
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["program"].as_str().unwrap())
        .collect();
    assert_eq!(from, vec![PROGRAM, indexer::damm_v2::PROGRAM_ID]);
}
