//! Yellowstone gRPC as a [`Source`]. Read only: it subscribes and never sends a transaction.

use std::collections::HashMap;
use std::time::{Duration, SystemTime};

use futures::{SinkExt, StreamExt};
use yellowstone_grpc_client::{ClientTlsConfig, GeyserGrpcClient, GeyserGrpcClientError};
use yellowstone_grpc_proto::geyser::subscribe_update::UpdateOneof;
use yellowstone_grpc_proto::geyser::{
    CommitmentLevel, SlotStatus, SubscribeRequest, SubscribeRequestFilterBlocksMeta,
    SubscribeRequestFilterSlots, SubscribeRequestFilterTransactions, SubscribeRequestPing,
    SubscribeUpdateTransaction,
};
use yellowstone_grpc_proto::tonic::Code;

use crate::model::{Ix, TxView};
use crate::pipeline::{Item, ItemStream, Source, SourceError};

pub struct Yellowstone {
    endpoint: String,
    /// The provider key. Sent as the `x-token` header and never printed.
    x_token: String,
    program_ids: Vec<String>,
}

fn disconnected(error: impl std::fmt::Display) -> SourceError {
    SourceError::Disconnected(error.to_string())
}

/// One stream message's transaction as the decoder wants it. `None` if the message is incomplete.
pub fn tx_view(update: SubscribeUpdateTransaction) -> Option<TxView> {
    let info = update.transaction?;
    let meta = info.meta?;
    let message = info.transaction?.message?;
    let key = |bytes: &Vec<u8>| bs58::encode(bytes).into_string();
    let mut accounts: Vec<String> = message.account_keys.iter().map(key).collect();
    accounts.extend(meta.loaded_writable_addresses.iter().map(key));
    accounts.extend(meta.loaded_readonly_addresses.iter().map(key));

    let mut instructions = Vec::new();
    for (top, ix) in message.instructions.into_iter().enumerate() {
        let top = top as u32;
        instructions.push(Ix {
            top,
            inner: None,
            program: ix.program_id_index,
            accounts: ix.accounts,
            data: ix.data,
        });
        for group in meta
            .inner_instructions
            .iter()
            .filter(|group| group.index == top)
        {
            for (inner, ix) in group.instructions.iter().enumerate() {
                instructions.push(Ix {
                    top,
                    inner: Some(inner as u32),
                    program: ix.program_id_index,
                    accounts: ix.accounts.clone(),
                    data: ix.data.clone(),
                });
            }
        }
    }
    Some(TxView {
        signature: bs58::encode(&info.signature).into_string(),
        slot: update.slot,
        failed: meta.err.is_some(),
        accounts,
        instructions,
        logs: meta.log_messages,
    })
}

impl Yellowstone {
    pub fn new(endpoint: String, x_token: String, program_ids: Vec<String>) -> Self {
        Self {
            endpoint,
            x_token,
            program_ids,
        }
    }

    async fn client(&self) -> Result<GeyserGrpcClient, SourceError> {
        GeyserGrpcClient::build_from_shared(self.endpoint.clone())
            .and_then(|builder| builder.x_token(Some(self.x_token.clone())))
            .and_then(|builder| builder.tls_config(ClientTlsConfig::new().with_native_roots()))
            .map_err(disconnected)?
            .connect_timeout(Duration::from_secs(15))
            .connect()
            .await
            .map_err(disconnected)
    }

    pub fn request(&self, from_slot: Option<u64>) -> SubscribeRequest {
        SubscribeRequest {
            transactions: HashMap::from([(
                "program".to_owned(),
                SubscribeRequestFilterTransactions {
                    vote: Some(false),
                    failed: Some(false),
                    account_include: self.program_ids.clone(),
                    ..Default::default()
                },
            )]),
            slots: HashMap::from([(
                "slots".to_owned(),
                SubscribeRequestFilterSlots {
                    filter_by_commitment: Some(true),
                    ..Default::default()
                },
            )]),
            blocks_meta: HashMap::from([(
                "blocks".to_owned(),
                SubscribeRequestFilterBlocksMeta::default(),
            )]),
            commitment: Some(CommitmentLevel::Confirmed as i32),
            from_slot,
            ..Default::default()
        }
    }
}

impl Source for Yellowstone {
    async fn connect(&mut self, from_slot: Option<u64>) -> Result<ItemStream, SourceError> {
        let mut client = self.client().await?;
        let (sink, stream) = client
            .subscribe_with_request(Some(self.request(from_slot)))
            .await
            .map_err(|error| match error {
                GeyserGrpcClientError::TonicStatus(status) if status.code() == Code::OutOfRange => {
                    SourceError::ReplayUnavailable(status.message().to_owned())
                }
                other => disconnected(other),
            })?;
        let items = stream.filter_map(move |message| {
            let reply = match &message {
                Ok(update) => matches!(update.update_oneof, Some(UpdateOneof::Ping(_))),
                Err(_) => false,
            };
            let mut sink = sink.clone();
            async move {
                if reply {
                    // A ping-only request keeps the stream open through the provider's load balancer
                    // and leaves the filters as they are.
                    let ping = SubscribeRequest {
                        ping: Some(SubscribeRequestPing { id: 1 }),
                        ..Default::default()
                    };
                    if let Err(error) = sink.send(ping).await {
                        return Some(Err(disconnected(error)));
                    }
                }
                match message {
                    Err(status) if status.code() == Code::OutOfRange => Some(Err(
                        SourceError::ReplayUnavailable(status.message().to_owned()),
                    )),
                    Err(status) => Some(Err(disconnected(format!(
                        "{:?}: {}",
                        status.code(),
                        status.message()
                    )))),
                    Ok(update) => match update.update_oneof? {
                        UpdateOneof::Transaction(tx) => tx_view(tx).map(|tx| {
                            Ok(Item::Tx {
                                tx,
                                received_at: SystemTime::now(),
                            })
                        }),
                        UpdateOneof::Slot(slot)
                            if slot.status == SlotStatus::SlotConfirmed as i32 =>
                        {
                            Some(Ok(Item::SlotConfirmed(slot.slot)))
                        }
                        UpdateOneof::BlockMeta(block) => block.block_time.map(|time| {
                            Ok(Item::BlockTime {
                                slot: block.slot,
                                unix_seconds: time.timestamp,
                            })
                        }),
                        _ => None,
                    },
                }
            }
        });
        // A slot too old to replay may be refused on the call above or on the first message. Look before handing the stream on.
        let mut items = Box::pin(items).peekable();
        if let Some(Err(SourceError::ReplayUnavailable(why))) =
            std::pin::Pin::new(&mut items).peek().await
        {
            return Err(SourceError::ReplayUnavailable(why.clone()));
        }
        Ok(items.boxed())
    }

    async fn first_available(&mut self) -> Result<u64, SourceError> {
        let mut client = self.client().await?;
        let info = client.subscribe_replay_info().await.map_err(disconnected)?;
        info.first_available
            .ok_or_else(|| disconnected("the source did not say which slot it can replay from"))
    }

    async fn tip(&mut self) -> Result<u64, SourceError> {
        let mut client = self.client().await?;
        let slot = client
            .get_slot(Some(CommitmentLevel::Confirmed))
            .await
            .map_err(disconnected)?;
        Ok(slot.slot)
    }
}
