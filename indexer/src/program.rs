//! The programs this indexer can read, and which source can read each.

use crate::model::{Decoded, TxView};
use crate::{cpmm, damm_v2};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dex {
    RaydiumCpmm,
    MeteoraDammV2,
}

/// One program on one network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    pub dex: Dex,
    pub id: String,
}

impl Program {
    /// By the name used in `PROGRAMS`, on `devnet` or `mainnet`.
    pub fn named(name: &str, network: &str) -> Result<Self, String> {
        let (dex, id) = match (name, network) {
            ("raydium-cpmm", "mainnet") => (Dex::RaydiumCpmm, cpmm::MAINNET_PROGRAM_ID),
            ("raydium-cpmm", "devnet") => (Dex::RaydiumCpmm, cpmm::DEVNET_PROGRAM_ID),
            ("meteora-damm-v2", "mainnet" | "devnet") => (Dex::MeteoraDammV2, damm_v2::PROGRAM_ID),
            ("raydium-cpmm" | "meteora-damm-v2", other) => {
                return Err(format!("no address is known for {name} on {other:?}"));
            }
            (other, _) => {
                return Err(format!(
                    "{other:?} is not a program this indexer reads; it reads raydium-cpmm and meteora-damm-v2"
                ));
            }
        };
        Ok(Self {
            dex,
            id: id.to_owned(),
        })
    }

    pub fn name(&self) -> &'static str {
        match self.dex {
            Dex::RaydiumCpmm => "raydium-cpmm",
            Dex::MeteoraDammV2 => "meteora-damm-v2",
        }
    }

    pub fn label(&self) -> &'static str {
        match self.dex {
            Dex::RaydiumCpmm => "Raydium CPMM",
            Dex::MeteoraDammV2 => "Meteora DAMM v2",
        }
    }

    pub fn decode(&self, tx: &TxView) -> Decoded {
        match self.dex {
            Dex::RaydiumCpmm => cpmm::decode(&self.id, tx),
            Dex::MeteoraDammV2 => damm_v2::decode(&self.id, tx),
        }
    }

    /// From a log alone. `None` if the program cannot be read that way.
    pub fn decode_logs(
        &self,
        signature: &str,
        slot: u64,
        failed: bool,
        logs: &[String],
    ) -> Option<Decoded> {
        match self.dex {
            Dex::RaydiumCpmm => Some(cpmm::decode_logs(&self.id, signature, slot, failed, logs)),
            // Its events are inner instructions, which a log does not carry.
            Dex::MeteoraDammV2 => None,
        }
    }

    pub fn readable_from_logs(&self) -> bool {
        matches!(self.dex, Dex::RaydiumCpmm)
    }
}
