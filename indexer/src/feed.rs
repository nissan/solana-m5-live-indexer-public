//! The feed's HTTP side: recent rows, counts, and a live stream of new rows.
//! Read only. Bound to loopback unless `FEED_ADDR` says otherwise.

use std::convert::Infallible;
use std::path::PathBuf;

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::routing::get;
use axum::{Json, Router};
use futures::Stream;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;

use std::collections::BTreeMap;

use crate::pipeline::Stream as Subscribed;
use crate::store::{Gap, Latency, Scope, Store, StoredRow};

pub const LATENCY_TARGET_MS: i64 = 5_000;
const MAX_ROWS: i64 = 500;

#[derive(Clone)]
pub struct Feed {
    pub store: Store,
    pub subscribed: Subscribed,
    pub rows: broadcast::Sender<StoredRow>,
}

#[derive(Deserialize)]
struct EventsQuery {
    limit: Option<i64>,
}

#[derive(Serialize)]
struct ProgramStats {
    id: String,
    name: &'static str,
    label: &'static str,
    counters: BTreeMap<String, i64>,
}

#[derive(Serialize)]
struct Stats {
    /// The network and source; `program` is every program's address joined.
    scope: Scope,
    programs: Vec<ProgramStats>,
    cursor: Option<u64>,
    /// The stream's counts and every program's, added up.
    counters: BTreeMap<String, i64>,
    gaps: Vec<Gap>,
    latency: Latency,
}

fn unavailable(error: sqlx::Error) -> (StatusCode, String) {
    // The database's own message stays in the service's log, not in a response.
    eprintln!("feed: database error: {error}");
    (
        StatusCode::SERVICE_UNAVAILABLE,
        "the database did not answer".to_owned(),
    )
}

async fn events(
    State(feed): State<Feed>,
    Query(query): Query<EventsQuery>,
) -> Result<Json<Vec<StoredRow>>, (StatusCode, String)> {
    let limit = query.limit.unwrap_or(100).clamp(1, MAX_ROWS);
    feed.store
        .latest(&feed.subscribed.scope, limit)
        .await
        .map(Json)
        .map_err(unavailable)
}

async fn stats(State(feed): State<Feed>) -> Result<Json<Stats>, (StatusCode, String)> {
    let scope = &feed.subscribed.scope;
    let build = async {
        let mut counters = feed.store.counters(scope).await?;
        let mut programs = Vec::new();
        for program in &feed.subscribed.programs {
            let program_scope = feed.subscribed.program_scope(program);
            let own = feed.store.counters(&program_scope).await?;
            // With one program the stream's scope is the program's: the same counts, not twice.
            if program_scope != *scope {
                for (name, n) in &own {
                    *counters.entry(name.clone()).or_default() += n;
                }
            }
            programs.push(ProgramStats {
                id: program.id.clone(),
                name: program.name(),
                label: program.label(),
                counters: own,
            });
        }
        Ok::<_, sqlx::Error>(Stats {
            cursor: feed.store.cursor(scope).await?,
            counters,
            programs,
            gaps: feed.store.gaps(scope).await?,
            latency: feed.store.latency(scope, LATENCY_TARGET_MS).await?,
            scope: scope.clone(),
        })
    };
    build.await.map(Json).map_err(unavailable)
}

async fn stream(State(feed): State<Feed>) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let receiver = feed.rows.subscribe();
    let rows = futures::stream::unfold(receiver, |mut receiver| async move {
        let event = match receiver.recv().await {
            Ok(row) => Event::default()
                .event("row")
                .json_data(&row)
                .unwrap_or_else(|_| Event::default().comment("unserialisable row")),
            // A slow page missed some rows; it can read them back from /api/events.
            Err(broadcast::error::RecvError::Lagged(missed)) => {
                Event::default().event("lagged").data(missed.to_string())
            }
            Err(broadcast::error::RecvError::Closed) => return None,
        };
        Some((Ok(event), receiver))
    });
    Sse::new(rows).keep_alive(KeepAlive::default())
}

pub fn router(feed: Feed, page: Option<PathBuf>) -> Router {
    let api = Router::new()
        .route("/api/events", get(events))
        .route("/api/stats", get(stats))
        .route("/api/stream", get(stream))
        .with_state(feed);
    match page {
        Some(dir) => api.fallback_service(tower_http::services::ServeDir::new(dir)),
        None => api,
    }
}
