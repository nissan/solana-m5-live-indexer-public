//! The gRPC message is turned into the same thing the saved RPC transactions are.
//! No network: the message is built here from a saved transaction.

mod common;

use common::*;
use indexer::yellowstone::{Yellowstone, tx_view};
use yellowstone_grpc_proto::geyser::{
    CommitmentLevel, SubscribeUpdateTransaction, SubscribeUpdateTransactionInfo,
};
use yellowstone_grpc_proto::solana::storage::confirmed_block::{
    CompiledInstruction, InnerInstruction, InnerInstructions, Message, Transaction,
    TransactionStatusMeta,
};

fn b58(value: &serde_json::Value) -> Vec<u8> {
    bs58::decode(value.as_str().unwrap()).into_vec().unwrap()
}

fn bytes(value: &serde_json::Value) -> Vec<u8> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_u64().unwrap() as u8)
        .collect()
}

/// The stream's message for a saved transaction.
fn update(json: &serde_json::Value) -> SubscribeUpdateTransaction {
    let message = &json["transaction"]["message"];
    let meta = &json["meta"];
    SubscribeUpdateTransaction {
        slot: json["slot"].as_u64().unwrap(),
        transaction: Some(SubscribeUpdateTransactionInfo {
            signature: b58(&json["transaction"]["signatures"][0]),
            transaction: Some(Transaction {
                signatures: vec![b58(&json["transaction"]["signatures"][0])],
                message: Some(Message {
                    account_keys: message["accountKeys"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(b58)
                        .collect(),
                    instructions: message["instructions"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|ix| CompiledInstruction {
                            program_id_index: ix["programIdIndex"].as_u64().unwrap() as u32,
                            accounts: bytes(&ix["accounts"]),
                            data: b58(&ix["data"]),
                        })
                        .collect(),
                    ..Default::default()
                }),
            }),
            meta: Some(TransactionStatusMeta {
                inner_instructions: meta["innerInstructions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|group| InnerInstructions {
                        index: group["index"].as_u64().unwrap() as u32,
                        instructions: group["instructions"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|ix| InnerInstruction {
                                program_id_index: ix["programIdIndex"].as_u64().unwrap() as u32,
                                accounts: bytes(&ix["accounts"]),
                                data: b58(&ix["data"]),
                                stack_height: None,
                            })
                            .collect(),
                    })
                    .collect(),
                log_messages: meta["logMessages"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|l| l.as_str().unwrap().to_owned())
                    .collect(),
                // Addresses a versioned transaction loads from lookup tables come after the static keys.
                loaded_writable_addresses: meta["loadedAddresses"]["writable"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(b58)
                    .collect(),
                loaded_readonly_addresses: meta["loadedAddresses"]["readonly"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(b58)
                    .collect(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[test]
fn a_stream_message_reads_the_same_as_the_saved_transaction() {
    for name in [
        "swap-base-input-top-level",
        "swap-base-input-inner",
        "initialize",
        "withdraw",
    ] {
        assert_eq!(
            tx_view(update(&fixture(name))).unwrap(),
            fixture_tx(name),
            "{name}"
        );
    }
}

#[test]
fn a_message_with_no_transaction_in_it_is_dropped_not_guessed() {
    assert_eq!(tx_view(SubscribeUpdateTransaction::default()), None);
    let mut no_meta = update(&fixture("withdraw"));
    no_meta.transaction.as_mut().unwrap().meta = None;
    assert_eq!(tx_view(no_meta), None);
}

#[test]
fn the_subscription_asks_only_for_the_programs_confirmed_successful_transactions() {
    let source = Yellowstone::new(
        "https://example.invalid".to_owned(),
        "not-a-real-token".to_owned(),
        vec![PROGRAM.to_owned()],
    );
    let request = source.request(Some(1234));
    let filter = &request.transactions["program"];
    assert_eq!(filter.account_include, vec![PROGRAM.to_owned()]);
    assert_eq!((filter.vote, filter.failed), (Some(false), Some(false)));
    assert_eq!(request.commitment, Some(CommitmentLevel::Confirmed as i32));
    assert_eq!(request.from_slot, Some(1234));
    assert_eq!(source.request(None).from_slot, None);
    // Nothing else is subscribed to: no accounts, no whole blocks.
    assert!(request.accounts.is_empty() && request.blocks.is_empty() && request.entry.is_empty());
}
