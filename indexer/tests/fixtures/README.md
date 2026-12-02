# Saved transactions

Real Raydium CPMM transactions from **devnet**, saved so the decoder is tested without a
network. Each file is the `result` of `getTransaction` (encoding `json`, finalized) from the
public devnet RPC, captured on 1 December 2026. Nothing here is a secret: these are public
transactions by strangers. Refresh by hand; never in CI.

| File | Signature | Slot |
|---|---|---|
| `swap-base-input-top-level.json` | `2hf6oNdr2mihv8MVbUMjSg9xZm4MJhjHDQz6ZmEB2iUKn6kdWos2FVJB87iSig5aYVC3QALhNHLpJqvgtX12KRDB` | 528137821 |
| `swap-base-input-inner.json` | `4hZCSRCaP6KLSi8LZowuFTPxYK6YbD9ajZf4CwXYZ3HwZWVHrT3B9iFk1uYfhL7bNCdTkpTjFoeTxfK1oNuSWF21` | 528135876 |
| `initialize.json` | `536HUQQgp2syZYQDH7Sfso97SkucpUTSPKDfCQUE1R2dDzQxqEHsyBREoZtekEaEcELjA8X548Rj8XP8vmUWH456` | 528132892 |
| `withdraw.json` | `4NZV5HxgDfaXsm8ttuiDcYWZsSw36CsaW2kX2A4F6P5Tt2PpRoR4UcBxHv48gFYNHjQh51rqa5ztWuzQyabUh69D` | 528132900 |
| `program-named-not-invoked.json` | `5ECnN64h2rQhhdC24ENMmUmzcagaTSfcyujq2yzVhHvzChNUqwXZjYFgCHnjGxkK7DX5GBcU29a12stb5CyqYrod` | 528136468 |

No `swap_base_output`, `initialize_v2` or `initialize_with_permission` transaction was found
in the sample; those are tested with transactions built in the tests and labelled as made up.

## Mainnet log notifications (`mainnet-logs/`)

Real `logsNotification` messages for Raydium CPMM on **mainnet**, captured on 1 December 2026
from the public mainnet WebSocket, with no key, exactly as the node sent them. Beside each
`.notification.json` is the same transaction's `getTransaction` result (`.transaction.json`)
where the public RPC returned one, so a test can check that reading the log alone gives the same
rows as reading the whole transaction. `slot.notification.json` is one `slotNotification`.

| File | Signature | Slot |
|---|---|---|
| `swap-top-level` | `23U2KgeSqEWQxSkd7fqDQ634ENqiE6xF5NdJZUKakZ6Tq4Ax5j1qAKemjErnQB2Bfn3yE4WpyCWsHGmTcpL1dNnZ` | 476067916 |
| `swap-inner` | `5akh9fgmaHNzJXAzZYM4XjcM3Ju4CNvx6twLunUfmHCpPFy1pYN3ipNiHeoYXjbhLUGvVpz9abWJGXifYvHnQbTu` | 476067911 |
| `two-swaps-beside-a-clmm-swap` | `4X2GXHSdrt7fatrdQsqhMu7xzUn1z6sGatzZMtj6MgHUhe7fFYN4Uw2ooJprmgD9AeuLWQyzMgyYYymxQF5G6V9L` | 476067912 |
| `invoked-no-swap` | `5zdM28EEMgUSGZFvNysp9cg24br15ppgWFYbX6qN1XxgVaaHbg7ojMmBSs4ta8z8gqtCvpfg7chAA8vpQN3dVUor` | 476067989 |
| `named-not-invoked` | `645euPQ1YvvhM7E8g1YkT12DquMAh4tT5rUt3yrz3LeENNbHrJKNv7PdGjQ4YoWMBxY4k3bUUodY98dpyo8QGTWm` | 476067899 |

The `named-not-invoked` transaction could not be fetched from the public RPC, so it has no
`.transaction.json`. No failed transaction's notification arrived in the twenty seconds
captured; that case is tested with a made-up one.

`two-swaps-beside-a-clmm-swap` holds three events that begin with the same eight bytes: two
from CPMM and one from Raydium's CLMM program, which uses the same event name and a different
layout. It is why an event is read only while the program being indexed is the one running.

## Meteora DAMM v2 (`damm-v2/`)

Real `cp-amm` transactions, each the `result` of `getTransaction` (encoding `json`, finalized,
`maxSupportedTransactionVersion` 1) from the public RPC of the network in the file's name,
captured on 1 December 2026. The program has one address on both networks. No pool was
created on devnet in the first thousand signatures read, so one pool creation is from mainnet;
a later sample of devnet had one, made from inside another program, and it is here too.

| File | Signature | Slot |
|---|---|---|
| `devnet-claim-position-fee` | `4KpPcLH2hpDzVNKTnaeETEvN1DggCaHoW9V2mCnAnABSaGEwiTNVymGsYD36oLuuU93HnouDPdeughfyVhsP1VoH` | 528227310 |
| `devnet-initialize-pool-with-dynamic-config-inner` | `4qRCftcgbyCiTmjT32SKv5Kh3wttXpALPKYPVx69No9ZA88c3M8znbKYK2QXpHfCe5arAx9MnYScwxvFs7wQgFwF` | 528221331 |
| `devnet-swap-inner` | `3DMEJY9LhGfDWF1S4XSFPk6wcM2PXSB1VYkqUxZD6uzdW56VaCB6qZahG9JNqtWsijBG7eFFVwNsQorH6aFAGsW5` | 528228823 |
| `devnet-swap-top-level` | `5BUq67gwp5Eb5gVWVFUWEgqL92bEvAfyVk3DobfQGBDSt1n5kgz5FHe7aDj7PDoEqs3psFu6aieBUVyTAsxsaDas` | 528228956 |
| `devnet-swap2-top-level` | `2kdHYDix1c6a8udWaXvnAuZbAGgN29sNsAvbKyjCR42bu7gtQr2K9d8UHtCJFw7B56QBxETSvNCUJkWMPZwxxNnW` | 528229207 |
| `mainnet-initialize-pool-with-dynamic-config` | `58wDKQWnNYUDWt6Umzd54Qn9iWVeqS45AY6Mk1cS7bn5QAupSPXQtutETVJdeW8o1qBv1N1LCTjiTP1Aw2wfMHFb` | 476084818 |
| `mainnet-swap2-with-referral` | `52FoFdpPBtHaKDEhCPwXBxSJLhyHHexDf8ZAA2awdxxTQXu6s4EPnU6Z4zDjvje4bPQeF8tEQyYhfzvtkoyx59DX` | 476088435 |

Both pool creations are `initialize_pool_with_dynamic_config`. `initialize_pool` and
`initialize_customizable_pool` did not turn up; they are tested with
made-up transactions.
