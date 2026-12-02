//! One connection's life: resume from the stored cursor, decode, store, repeat until the
//! stream ends. The caller reconnects.

use std::time::SystemTime;

use futures::StreamExt;
use futures::stream::BoxStream;
use tokio::sync::broadcast;

use crate::model::{Decoded, Skip, TxView};
use crate::program::Program;
use crate::store::{Gap, Scope, Store, StoredRow};

/// A replay starts this many slots before the cursor. The unique key makes the overlap free,
/// and it covers a slot whose transactions were still arriving when the stream dropped.
pub const REPLAY_OVERLAP_SLOTS: u64 = 32;

#[derive(Debug)]
pub enum Item {
    Tx {
        tx: TxView,
        received_at: SystemTime,
    },
    /// A transaction's log and nothing else, from a source that has no more to give.
    Logs {
        signature: String,
        slot: u64,
        failed: bool,
        logs: Vec<String>,
        received_at: SystemTime,
    },
    /// Something the source wants counted, such as a block time it could not get.
    Count(&'static str),
    /// The source says every transaction of this slot has been delivered.
    SlotConfirmed(u64),
    BlockTime {
        slot: u64,
        unix_seconds: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceError {
    /// The slot asked for is older than the source can replay.
    ReplayUnavailable(String),
    Disconnected(String),
}

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SourceError::ReplayUnavailable(why) => write!(f, "replay unavailable: {why}"),
            SourceError::Disconnected(why) => write!(f, "disconnected: {why}"),
        }
    }
}

pub type ItemStream = BoxStream<'static, Result<Item, SourceError>>;

/// A stream of confirmed transactions for one program that can start from a past slot.
pub trait Source {
    fn connect(
        &mut self,
        from_slot: Option<u64>,
    ) -> impl Future<Output = Result<ItemStream, SourceError>> + Send;
    /// The earliest slot the source can still replay.
    fn first_available(&mut self) -> impl Future<Output = Result<u64, SourceError>> + Send;
    /// The newest confirmed slot, read before a replay so replayed rows can be told from live ones.
    fn tip(&mut self) -> impl Future<Output = Result<u64, SourceError>> + Send;
}

/// Why a connection's run ended. Either way the caller may try again.
#[derive(Debug)]
pub enum End {
    Source(SourceError),
    Store(sqlx::Error),
}

impl From<SourceError> for End {
    fn from(error: SourceError) -> Self {
        End::Source(error)
    }
}

impl From<sqlx::Error> for End {
    fn from(error: sqlx::Error) -> Self {
        End::Store(error)
    }
}

impl std::fmt::Display for End {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            End::Source(error) => write!(f, "source: {error}"),
            End::Store(error) => write!(f, "store: {error}"),
        }
    }
}

/// One subscription and the programs read from it. The cursor, the gaps and the counts of
/// whole transactions belong to the stream; rows and the counts of what was skipped inside a
/// program belong to that program. With one program the two are the same scope.
#[derive(Debug, Clone)]
pub struct Stream {
    pub scope: Scope,
    pub programs: Vec<Program>,
}

impl Stream {
    pub fn new(network: &str, source: &str, programs: Vec<Program>) -> Self {
        let ids: Vec<&str> = programs.iter().map(|program| program.id.as_str()).collect();
        Self {
            scope: Scope {
                network: network.to_owned(),
                source: source.to_owned(),
                // A different set of programs is a different stream, with its own cursor.
                program: ids.join("+"),
            },
            programs,
        }
    }

    pub fn program_scope(&self, program: &Program) -> Scope {
        Scope {
            program: program.id.clone(),
            ..self.scope.clone()
        }
    }
}

fn is_only(decoded: &Decoded, skip: Skip) -> bool {
    decoded.rows.is_empty() && decoded.skipped == [skip]
}

/// Stores what each program made of one transaction. `decoded` is in the order of the
/// stream's programs that could read it.
async fn store_decoded(
    store: &Store,
    stream: &Stream,
    feed: &broadcast::Sender<StoredRow>,
    decoded: Vec<(&Program, Decoded)>,
    backfilled: bool,
    received_at: SystemTime,
) -> sqlx::Result<()> {
    store.bump(&stream.scope, "tx_seen", 1).await?;
    // A failed transaction, or one that invokes none of the programs, is one thing to count,
    // not one per program.
    for whole in [Skip::TxFailed, Skip::TxNotInvoked] {
        if decoded.iter().all(|(_, decoded)| is_only(decoded, whole)) {
            return store.bump(&stream.scope, whole.counter(), 1).await;
        }
    }
    for (program, decoded) in decoded {
        // The transaction was for another of the stream's programs.
        if is_only(&decoded, Skip::TxNotInvoked) {
            continue;
        }
        let scope = stream.program_scope(program);
        for skip in &decoded.skipped {
            store.bump(&scope, skip.counter(), 1).await?;
        }
        for row in &decoded.rows {
            match store.insert(&scope, row, backfilled, received_at).await? {
                Some(stored) => {
                    let name = if backfilled {
                        "rows_backfilled"
                    } else {
                        "rows_live"
                    };
                    store.bump(&scope, name, 1).await?;
                    // Nobody listening is not an error.
                    let _ = feed.send(stored);
                }
                None => store.bump(&scope, "rows_already_stored", 1).await?,
            }
        }
    }
    Ok(())
}

/// Runs one connection until its stream ends. Always returns the reason.
pub async fn run_connection<S: Source>(
    source: &mut S,
    store: &Store,
    stream: &Stream,
    feed: &broadcast::Sender<StoredRow>,
) -> End {
    match run(source, store, stream, feed).await {
        Ok(never) => match never {},
        Err(end) => end,
    }
}

async fn run<S: Source>(
    source: &mut S,
    store: &Store,
    stream: &Stream,
    feed: &broadcast::Sender<StoredRow>,
) -> Result<std::convert::Infallible, End> {
    let scope = &stream.scope;
    let cursor = store.cursor(scope).await?;
    // Slots at or below this arrive by replay; anything above it is live.
    let mut replay_until = 0;
    let mut items = match cursor {
        None => source.connect(None).await?,
        Some(cursor) => {
            replay_until = source.tip().await?;
            let from = cursor.saturating_sub(REPLAY_OVERLAP_SLOTS);
            match source.connect(Some(from)).await {
                Ok(items) => items,
                Err(SourceError::ReplayUnavailable(why)) => {
                    // Too long away. Say which slots are lost and carry on from the oldest still held.
                    let first = source.first_available().await?;
                    if first <= cursor {
                        return Err(End::Source(SourceError::ReplayUnavailable(why)));
                    }
                    if first > cursor + 1 {
                        let gap = Gap {
                            from_slot: cursor + 1,
                            to_slot: first - 1,
                            reason: format!("older than the source can replay: {why}"),
                        };
                        store.record_gap(scope, &gap).await?;
                        store.bump(scope, "gaps_recorded", 1).await?;
                    }
                    let items = source.connect(Some(first)).await?;
                    store.advance_cursor(scope, first).await?;
                    items
                }
                Err(other) => return Err(End::Source(other)),
            }
        }
    };
    store.bump(scope, "connections", 1).await?;
    loop {
        match items.next().await {
            None => {
                return Err(End::Source(SourceError::Disconnected(
                    "the stream ended".to_owned(),
                )));
            }
            Some(Err(error)) => return Err(End::Source(error)),
            Some(Ok(Item::Tx { tx, received_at })) => {
                let decoded = stream
                    .programs
                    .iter()
                    .map(|program| (program, program.decode(&tx)))
                    .collect();
                store_decoded(
                    store,
                    stream,
                    feed,
                    decoded,
                    tx.slot <= replay_until,
                    received_at,
                )
                .await?;
            }
            Some(Ok(Item::Logs {
                signature,
                slot,
                failed,
                logs,
                received_at,
            })) => {
                // Only the programs that can be read from a log alone.
                let decoded = stream
                    .programs
                    .iter()
                    .filter_map(|program| {
                        Some((
                            program,
                            program.decode_logs(&signature, slot, failed, &logs)?,
                        ))
                    })
                    .collect();
                store_decoded(
                    store,
                    stream,
                    feed,
                    decoded,
                    slot <= replay_until,
                    received_at,
                )
                .await?;
            }
            Some(Ok(Item::Count(name))) => store.bump(scope, name, 1).await?,
            Some(Ok(Item::SlotConfirmed(slot))) => store.advance_cursor(scope, slot).await?,
            Some(Ok(Item::BlockTime { slot, unix_seconds })) => {
                store.set_block_time(scope, slot, unix_seconds).await?
            }
        }
    }
}
