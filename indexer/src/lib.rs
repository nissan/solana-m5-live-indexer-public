//! Live DEX indexer (M5). M5-002: Raydium CPMM swaps and new pools from Yellowstone gRPC
//! into Postgres and onto a live feed, with replay after a dropped stream.
//!
//! The source and the decoder are separate parts on purpose: later outcomes add a second
//! source and a second program without touching each other.

pub mod cpmm;
pub mod damm_v2;
pub mod feed;
pub mod fixture;
pub mod model;
pub mod pipeline;
pub mod program;
pub mod store;
pub mod websocket;
pub mod yellowstone;
