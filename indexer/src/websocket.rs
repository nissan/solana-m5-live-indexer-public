//! The standard Solana WebSocket log subscription as a [`Source`]. Read only.
//!
//! It is what a free provider key allows on mainnet, and it is poorer than the gRPC stream in
//! three ways this module does not hide: a notification is a log with no instructions or
//! accounts, so only what the program's events say can be stored; there is no replay, so what
//! is missed while disconnected stays missed and is recorded as a gap; and there is no block
//! time, so it is fetched over RPC for the latency figure.

use std::collections::HashSet;
use std::time::{Duration, SystemTime};

use futures::channel::mpsc;
use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::Message;

use crate::pipeline::{Item, ItemStream, Source, SourceError};

/// The slot subscription reports a slot when the node first processes it; its confirmed logs
/// come a little later. The cursor is held this many slots back, so that after a drop the
/// recorded gap also covers the slots whose logs were still on their way.
pub const SLOT_MARGIN: u64 = 32;

/// What one text frame from the socket means to this indexer.
#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    Logs {
        signature: String,
        slot: u64,
        failed: bool,
        logs: Vec<String>,
    },
    Slot(u64),
    /// A reply to a subscribe request, or anything else: nothing to store.
    Other,
    /// The node refused a request.
    Refused(String),
}

pub fn parse(text: &str) -> Parsed {
    let Ok(message) = serde_json::from_str::<Value>(text) else {
        return Parsed::Other;
    };
    if let Some(error) = message.get("error") {
        return Parsed::Refused(error["message"].as_str().unwrap_or("no message").to_owned());
    }
    let result = &message["params"]["result"];
    match message["method"].as_str() {
        Some("slotNotification") => result["slot"].as_u64().map_or(Parsed::Other, Parsed::Slot),
        Some("logsNotification") => {
            let value = &result["value"];
            match (
                value["signature"].as_str(),
                result["context"]["slot"].as_u64(),
                value["logs"].as_array(),
            ) {
                (Some(signature), Some(slot), Some(logs)) => Parsed::Logs {
                    signature: signature.to_owned(),
                    slot,
                    failed: !value["err"].is_null(),
                    logs: logs
                        .iter()
                        .filter_map(|line| line.as_str().map(str::to_owned))
                        .collect(),
                },
                _ => Parsed::Other,
            }
        }
        _ => Parsed::Other,
    }
}

pub struct WebSocketLogs {
    /// Both addresses carry the provider key as a query parameter. Neither is ever printed.
    ws_url: String,
    rpc_url: String,
    key: String,
    program_id: String,
    http: reqwest::Client,
    /// A connection already opened to learn the current slot, kept so its messages are not lost.
    /// Behind a mutex only so the source can be shared across an await; nothing contends for it.
    pending: std::sync::Mutex<Option<(u64, ItemStream)>>,
}

impl WebSocketLogs {
    pub fn new(ws_host: &str, rpc_host: &str, key: String, program_id: String) -> Self {
        // The HTTP client refuses to be built before a TLS provider is chosen. Choosing twice is harmless.
        let _ = rustls::crypto::ring::default_provider().install_default();
        Self {
            ws_url: format!("{ws_host}/?api-key={key}"),
            rpc_url: format!("{rpc_host}/?api-key={key}"),
            key,
            program_id,
            http: reqwest::Client::new(),
            pending: std::sync::Mutex::new(None),
        }
    }

    /// An error's text with the key taken out: a library may quote the address it failed on.
    fn disconnected(&self, error: impl std::fmt::Display) -> SourceError {
        SourceError::Disconnected(scrub(&error.to_string(), &self.key))
    }

    pub fn subscriptions(&self) -> [Value; 2] {
        [
            json!({"jsonrpc": "2.0", "id": 1, "method": "logsSubscribe",
                   "params": [{"mentions": [self.program_id]}, {"commitment": "confirmed"}]}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "slotSubscribe"}),
        ]
    }

    async fn open(&self) -> Result<ItemStream, SourceError> {
        let (socket, _) = tokio::time::timeout(
            Duration::from_secs(15),
            tokio_tungstenite::connect_async(&self.ws_url),
        )
        .await
        .map_err(|_| self.disconnected("the socket did not open in 15 seconds"))?
        .map_err(|error| self.disconnected(error))?;
        let (mut sink, frames) = socket.split();
        // Logs first, so nothing confirmed after the first slot notification can be missed.
        for request in self.subscriptions() {
            sink.send(Message::text(request.to_string()))
                .await
                .map_err(|error| self.disconnected(error))?;
        }
        let (times, time_items) = mpsc::unbounded();
        let (http, rpc_url, key) = (self.http.clone(), self.rpc_url.clone(), self.key.clone());
        let mut asked: HashSet<u64> = HashSet::new();
        let socket_items = frames.filter_map(move |frame| {
            // Holding the write half keeps the connection open and lets the library answer pings.
            let _ = &sink;
            let item = match frame {
                Err(error) => Some(Err(SourceError::Disconnected(scrub(
                    &error.to_string(),
                    &key,
                )))),
                Ok(Message::Close(_)) => Some(Err(SourceError::Disconnected(
                    "the node closed the socket".to_owned(),
                ))),
                Ok(Message::Text(text)) => {
                    let parsed = parse(text.as_str());
                    if let Parsed::Logs { slot, .. } = &parsed
                        && asked.insert(*slot)
                    {
                        tokio::spawn(block_time(
                            http.clone(),
                            rpc_url.clone(),
                            *slot,
                            times.clone(),
                        ));
                    }
                    item_for(parsed, SystemTime::now())
                }
                Ok(_) => None,
            };
            async move { item }
        });
        Ok(futures::stream::select(socket_items, time_items.map(Ok)).boxed())
    }
}

/// What the pipeline is given for one message from the socket.
pub fn item_for(parsed: Parsed, received_at: SystemTime) -> Option<Result<Item, SourceError>> {
    match parsed {
        Parsed::Logs {
            signature,
            slot,
            failed,
            logs,
        } => Some(Ok(Item::Logs {
            signature,
            slot,
            failed,
            logs,
            received_at,
        })),
        // Held back by the margin: see [`SLOT_MARGIN`].
        Parsed::Slot(slot) => Some(Ok(Item::SlotConfirmed(slot.saturating_sub(SLOT_MARGIN)))),
        Parsed::Refused(why) => Some(Err(SourceError::Disconnected(format!(
            "the node refused a subscription: {why}"
        )))),
        Parsed::Other => None,
    }
}

pub fn scrub(text: &str, key: &str) -> String {
    if key.is_empty() {
        text.to_owned()
    } else {
        text.replace(key, "<key>")
    }
}

/// Asks the RPC when a slot's block was produced. A confirmed block's time can lag its logs,
/// so it asks a few times. A slot whose time never comes is counted, and its rows have no latency.
async fn block_time(
    http: reqwest::Client,
    rpc_url: String,
    slot: u64,
    out: mpsc::UnboundedSender<Item>,
) {
    for attempt in 0..4u64 {
        tokio::time::sleep(Duration::from_millis(500 + 1500 * attempt)).await;
        let request =
            json!({"jsonrpc": "2.0", "id": 1, "method": "getBlockTime", "params": [slot]});
        let answer = async {
            http.post(&rpc_url)
                .json(&request)
                .timeout(Duration::from_secs(10))
                .send()
                .await?
                .json::<Value>()
                .await
        };
        if let Ok(body) = answer.await
            && let Some(unix_seconds) = body["result"].as_i64()
        {
            let _ = out.unbounded_send(Item::BlockTime { slot, unix_seconds });
            return;
        }
    }
    let _ = out.unbounded_send(Item::Count("block_time_unavailable"));
}

impl Source for WebSocketLogs {
    async fn connect(&mut self, from_slot: Option<u64>) -> Result<ItemStream, SourceError> {
        let pending = self
            .pending
            .lock()
            .expect("the pending connection's lock")
            .take();
        match (from_slot, pending) {
            (None, _) => self.open().await,
            // The pipeline is resuming from the slot this source just told it is the earliest it has.
            (Some(from), Some((slot, stream))) if from == slot => Ok(stream),
            (Some(_), _) => Err(SourceError::ReplayUnavailable(
                "this source has no replay".to_owned(),
            )),
        }
    }

    /// The earliest slot this source can give is the one it is at now. Opens the connection to
    /// find out and keeps it, with anything that arrived meanwhile, for the `connect` that follows.
    async fn first_available(&mut self) -> Result<u64, SourceError> {
        let mut stream = self.open().await?;
        let mut early = Vec::new();
        let wait = tokio::time::sleep(Duration::from_secs(30));
        tokio::pin!(wait);
        loop {
            tokio::select! {
                _ = &mut wait => return Err(SourceError::Disconnected("no slot was reported in 30 seconds".to_owned())),
                item = stream.next() => match item {
                    None => return Err(SourceError::Disconnected("the stream ended".to_owned())),
                    Some(Err(error)) => return Err(error),
                    // The slot as the node reported it: the margin was taken off for the cursor, put it back.
                    Some(Ok(Item::SlotConfirmed(held_back))) => {
                        let slot = held_back + SLOT_MARGIN;
                        let resumed = futures::stream::iter(early.into_iter().map(Ok)).chain(stream).boxed();
                        *self.pending.lock().expect("the pending connection's lock") = Some((slot, resumed));
                        return Ok(slot);
                    }
                    Some(Ok(other)) => early.push(other),
                },
            }
        }
    }

    /// There is no replay, so no row is ever a replayed one.
    async fn tip(&mut self) -> Result<u64, SourceError> {
        Ok(0)
    }
}
