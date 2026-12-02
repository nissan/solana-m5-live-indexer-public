//! What every source hands the decoder, and what the decoder hands the store.
//! Nothing here knows about gRPC, a DEX or Postgres.

use serde::Serialize;

/// One instruction as it ran, top-level or inner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ix {
    /// Index of the top-level instruction this ran in.
    pub top: u32,
    /// Position among that instruction's inner instructions; `None` for the top-level one itself.
    pub inner: Option<u32>,
    /// Index into [`TxView::accounts`] of the program invoked.
    pub program: u32,
    /// Indexes into [`TxView::accounts`].
    pub accounts: Vec<u8>,
    pub data: Vec<u8>,
}

/// A confirmed transaction, reduced to what decoding needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TxView {
    pub signature: String,
    pub slot: u64,
    pub failed: bool,
    /// Static keys followed by the addresses loaded from lookup tables, as base58.
    pub accounts: Vec<String>,
    /// In execution order: each top-level instruction, then its inner instructions.
    pub instructions: Vec<Ix>,
    pub logs: Vec<String>,
}

impl TxView {
    pub fn account(&self, index: u32) -> Option<&str> {
        self.accounts.get(index as usize).map(String::as_str)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Swap,
    PoolCreated,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Swap => "swap",
            Kind::PoolCreated => "pool_created",
        }
    }
}

/// One stored event. For a swap, `a` is what went in and `b` what came out.
/// For a new pool, `a` and `b` are its two tokens and the amounts it was opened with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub kind: Kind,
    pub pool: String,
    pub mint_a: String,
    pub mint_b: String,
    /// As text in JSON: a u64 does not fit a JavaScript number.
    #[serde(serialize_with = "as_text")]
    pub amount_a: u64,
    #[serde(serialize_with = "as_text")]
    pub amount_b: u64,
    pub signature: String,
    pub slot: u64,
    /// Top-level instruction index, and the inner index or -1. With the signature, the row's identity.
    pub ix_index: i32,
    pub inner_index: i32,
}

fn as_text<S: serde::Serializer>(value: &u64, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(value)
}

/// Why something was not turned into a row. Each is counted; none stops the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Skip {
    /// The transaction failed, so nothing in it happened.
    TxFailed,
    /// The transaction names the program but never invokes it.
    TxNotInvoked,
    /// The log was cut short by the node, so events may be missing.
    LogTruncated,
    /// An instruction of the program this indexer knows and does not index.
    IxOther,
    /// An instruction whose first eight bytes this indexer does not know.
    IxUnknown,
    /// A known instruction too short, or missing accounts, to read.
    IxMalformed,
    /// A swap instruction with no swap event to take its amounts from.
    SwapWithoutEvent,
    /// A swap event too short to read, or naming a different pool than its instruction.
    EventMalformed,
    /// A swap event with no swap instruction before it.
    EventWithoutSwap,
    /// Read from the log alone: the program ran and wrote no swap event (a deposit, a new pool).
    NoSwapEvent,
}

impl Skip {
    pub fn counter(self) -> &'static str {
        match self {
            Skip::TxFailed => "skipped_tx_failed",
            Skip::TxNotInvoked => "skipped_tx_not_invoked",
            Skip::LogTruncated => "skipped_log_truncated",
            Skip::IxOther => "skipped_ix_other",
            Skip::IxUnknown => "skipped_ix_unknown",
            Skip::IxMalformed => "skipped_ix_malformed",
            Skip::SwapWithoutEvent => "skipped_swap_without_event",
            Skip::EventMalformed => "skipped_event_malformed",
            Skip::EventWithoutSwap => "skipped_event_without_swap",
            Skip::NoSwapEvent => "skipped_no_swap_event",
        }
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Decoded {
    pub rows: Vec<Row>,
    pub skipped: Vec<Skip>,
}
