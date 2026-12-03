# Stream sources and DEX programs, as this deed ran them

For a builder starting their own Solana indexer. It compares the stream sources and the two programs this deed built against, and gives a decision tree for each choice. It is not a ranking of providers or DEXs: every run used one provider (Helius) and one free key, and lasted six to ten minutes. Where another provider is named, it is from that provider's own page and nothing of theirs was run.

**How to read a figure.** Every figure has a reference beside it, and the reference's first word says what kind of figure it is:

- **run:** measured in this deed. The link is to the saved page or output under `docs/evidence/`.
- **vendor:** read from the provider's or the program's own documentation on 1 December 2026, and not measured here. The link is to that page.

A cell that says **Not run** or **Not built** has no figure, and says why.

## Stream sources

| | Yellowstone gRPC, devnet | Yellowstone gRPC, mainnet | WebSocket log subscription, mainnet | Helius webhooks |
|---|---|---|---|---|
| Status in this deed | Built and run twice [run: M5-002] [run: M5-005] | **Not run.** The owner's free key was refused, "Unsupported plan type" [run: key probe], and no plan was bought (D-22) | Built and run once [run: M5-007] | **Not built.** It needs a public HTTPS address in front of the indexer, which was never set up; the owner dropped it (D-34) |
| What arrives | Whole transactions: instructions, inner instructions, accounts, logs, and each block's time [run: M5-002] | Not run. The same protocol [vendor: Helius streaming] | The log and the signature, nothing else. Block times asked for over RPC, 1 call per slot that had a row [run: M5-007] | Not built |
| Latency, block time to stored row | Half within 1.3 s, 95% within 1.8 s, slowest 2.1 s, over 80 live rows [run: M5-002]. Half within 1.2 s, slowest 1.9 s, over 53 live rows of two programs [run: M5-005] | Not run | Half within 1.1 s, 95% within 1.6 s, slowest 2.2 s, over 523 rows [run: M5-007] | Not built |
| After a stop | Down 120 s: all 16 transactions the chain had meanwhile were stored on return [run: M5-002]. Down 120 s with two programs: 10 rows backfilled, none missed [run: M5-005] | Not run. About 48 hours of replay [vendor: Helius replay] | Down 60 s: slots 476070814 to 476071132 recorded as a gap, 0 rows recovered. This source has no replay [run: M5-007] | Not built. No replay; an event is lost for good after 3 retries 1 second apart [vendor: Helius webhooks] |
| Missed, against the chain's own list | 0 of 98 successful signatures [run: M5-002]; 0 of 93 [run: M5-005] | Not run | 0 of 193 in the slots compared; the second half of the run was not compared [run: M5-007] | Not built |
| Stored twice | 0: 96 rows, 96 identities [run: M5-002] | Not run | 0: 166 rows, 166 identities in the slots compared [run: M5-007] | Not built. The same event may arrive more than once [vendor: Helius webhooks] |
| New pools | Yes, from the instruction's accounts. None was created during either run; shown on saved real transactions [run: M5-002] | Not run | No. A log has no accounts [run: M5-007] | Not built |
| Meteora DAMM v2 | Yes: 19 rows [run: M5-005] | Not run | No. Its events are inner instructions; the indexer refuses to start [run: M5-005] | Not built |
| Logs the node cut short | 0 seen in 10 minutes [run: M5-002]. Logs are cut at 10 KB unless a separate endpoint is used [vendor: Helius gRPC] | Not run | 4 in 6 minutes. A cut log is where a swap could hide, and this source cannot tell [run: M5-007] | Not built |
| Cost at the documented price | 0 dollars: the free key streamed devnet [run: key probe]. The plans page shows devnet gRPC from the Developer plan, 49 dollars a month [vendor: Helius plans]; the run and the page disagree | Not run. At Helius, 499 dollars a month, the Business plan [vendor: Helius plans]. Other providers sell a Yellowstone-compatible stream differently: QuickNode in a plan at 499 dollars a month [vendor: QuickNode pricing]; Alchemy at 75 dollars a terabyte with no monthly minimum [vendor: Alchemy gRPC]; Triton pay as you go from a 50 dollar deposit [vendor: Triton pricing]. None of these was used here, and how many bytes this indexer's stream delivers was not measured, so the page cannot say which is cheapest | 0 dollars: the free key subscribed [run: key probe]. The RPC calls for block times use credits; not measured against the meter [run: M5-007] | Not built. On every plan, 1 credit per event sent; the free plan has 1 million credits a month [vendor: Helius webhooks] |
| What had to be built | A source of 212 lines and 146 lines of tests [run: sizes] | Not run. The same source; only the endpoint and key differ | A source of 273 lines and 480 lines of tests, and a second way into the decoder that reads a log alone [run: sizes] | Not built |

What the two runs that were made say, side by side:

- **Latency is the same.** Both sources stored a row within about two seconds of its block. Block times are whole seconds, so the figures are good to about a second.
- **The difference is what happens when you are away.** gRPC brought back everything from two minutes down. The WebSocket recorded which slots it missed and brought back nothing.
- **And what you are given.** A log is enough for one of the two programs, and only for its swaps.
- **They were not run side by side.** gRPC ran on devnet and the WebSocket on mainnet, because that is what a free key allows. So no figure here compares the two on the same transactions. That was planned as M5-004, which was dropped.

## DEX programs

| | Raydium CPMM | Meteora DAMM v2 |
|---|---|---|
| Where a swap's amounts are | An event in the transaction log [run: M5-002] | An event passed as the data of an inner instruction the program makes to itself [run: M5-005] |
| What the swap event carries | Pool, both mints, both amounts [run: M5-002] | Pool, direction and amounts; 0 mints [run: M5-005] |
| Where the mints come from | The event | Accounts 7 and 8 of the swap instruction the event follows [run: M5-005] |
| Extra reads per row | 0 [run: M5-002] | 0 [run: M5-005] |
| Readable from a log alone | Yes, swaps only: 542 rows [run: M5-007] | No [run: M5-005] |
| Rows checked against the pool's vault balances | Saved real swaps and a pool creation, in the tests [run: M5-002] | 239 swap rows from 237 transactions: 19 from the live run, 220 from fetched transactions. 236 transactions equal the vaults exactly; 1 differs by a referral's fee the vault also paid [run: M5-005] |
| Lookalike events | Raydium's CLMM program writes an event that begins with the same 8 bytes. A real transaction with both is a fixture [run: M5-007] | None seen. Only the program can make the call that carries its event [run: M5-005] |
| Instructions that open a pool | 3 [run: M5-002] | 3, each with the pool and mints at different account positions [run: M5-005] |
| Instructions the decoder knows by name | 15 [run: sizes] | 39 [run: sizes] |
| Decoder size | 288 lines, 440 lines of tests [run: sizes] | 250 lines, 541 lines of tests [run: sizes] |
| Busy on mainnet, newest 1,000 signatures | 9.1 transactions a second, 40% failed [run: evaluation] | 29.4 transactions a second, 25% failed [run: evaluation] |
| On devnet, the same 10 minutes on one stream | 45 signatures; 44 of 45 successful ones were swaps [run: M5-005] | 58 signatures, 10 failed; 19 of 48 successful ones were swaps [run: M5-005] |
| Transactions that name the program and never run it | 36 of 193 successful on mainnet [run: M5-007] | 80 of 200 successful on mainnet [run: M5-005] |

What that says:

- **Neither needed an extra read.** The plan expected Meteora's missing mints to cost a lookup. They are in the instruction, so they cost a source that delivers instructions.
- **Meteora DAMM v2 ties you to a whole-transaction source.** Raydium CPMM's swaps can be had from the free WebSocket.
- **Both make you pay for traffic you discard**: failed transactions, and transactions that only name the program.
- The mainnet rates are from samples of seconds, not a day.

## Decision tree: which stream source

The source is [decision-trees/stream-source.mmd](decision-trees/stream-source.mmd).

```mermaid
flowchart TD
    Q1{"Which network do you index?"}
    Q1 -->|devnet| L1["Yellowstone gRPC on a free key. Whole transactions, replay after a drop. Run: 96 and 63 rows, none missed, every row missed while down backfilled"]
    Q1 -->|mainnet| Q2{"Is there money for a paid stream?"}
    Q2 -->|yes| L2["Yellowstone gRPC, paid for. Documented: 499 dollars a month in a plan at Helius or QuickNode, or by usage at Alchemy or Triton. Not run on mainnet here; what it did on devnet is under devnet"]
    Q2 -->|no| Q3{"Is everything you need in the transaction's log? Raydium CPMM swaps: yes. New pools, or Meteora DAMM v2: no"}
    Q3 -->|no| L3["Nothing this deed ran does this on mainnet for free. Run: the free key's mainnet gRPC was refused. Helius webhooks are on the free plan (documented) and were not built here"]
    Q3 -->|yes| Q4{"Can you accept losing what happens while you are disconnected?"}
    Q4 -->|yes| L4["The standard WebSocket log subscription on a free key. Run on mainnet: 542 swaps, slowest 2.2 seconds, one minute down recorded as a gap and not recovered"]
    Q4 -->|no| L5["The same WebSocket, plus a backfill over RPC of each recorded gap, which you must build. Run: the gap's slots are recorded. Not built here: the backfill"]
```

| Leaf | Choice | Rests on |
|---|---|---|
| L1 | Yellowstone gRPC, free key, devnet | Measured: [run: M5-002], [run: M5-005] |
| L2 | Yellowstone gRPC, paid for, mainnet | Documented only: [vendor: Helius plans], [vendor: Helius replay], and for the providers that charge by usage [vendor: Alchemy gRPC], [vendor: Triton pricing]. Not run on mainnet |
| L3 | No free choice among those run | The refusal is measured: [run: key probe]. Webhooks are documented only: [vendor: Helius webhooks] |
| L4 | WebSocket log subscription | Measured: [run: M5-007] |
| L5 | WebSocket log subscription plus your own backfill | The gap is measured: [run: M5-007]. The backfill was not built |

## Decision tree: which program

The source is [decision-trees/dex-program.mmd](decision-trees/dex-program.mmd).

```mermaid
flowchart TD
    P1{"What does your source deliver?"}
    P1 -->|logs only| M1["Raydium CPMM. Run: 542 mainnet swaps from logs alone, both mints on every row. Meteora DAMM v2 cannot be read from a log, and the indexer refuses to try"]
    P1 -->|whole transactions| P2{"You need the mints on every row. Where may they come from?"}
    P2 -->|the event alone| M2["Raydium CPMM. Its swap event carries both mints. Run: 140 rows over gRPC on devnet, none missed"]
    P2 -->|the instruction's accounts will do| P3{"Whose pools do you need?"}
    P3 -->|Meteora's| M3["Meteora DAMM v2. Mints are the swap instruction's accounts: on every row, with no extra read. Run: 19 rows live and 220 from fetched transactions, all agreeing with the vaults"]
    P3 -->|Raydium's, or either| M4["Raydium CPMM, the quieter of the two on mainnet. Run: 9.1 transactions a second against 29.4 in the samples taken"]
```

| Leaf | Choice | Rests on |
|---|---|---|
| M1 | Raydium CPMM | Measured: [run: M5-007], and the refusal in [run: M5-005] |
| M2 | Raydium CPMM | Measured: [run: M5-002], [run: M5-005] |
| M3 | Meteora DAMM v2 | Measured: [run: M5-005] |
| M4 | Raydium CPMM | Measured: [run: evaluation] |

## Three cases, followed through

| Case | Stream source | Program |
|---|---|---|
| No budget for a paid plan; mainnet; swaps are enough; a gap is acceptable | L4: the WebSocket log subscription | M1: Raydium CPMM, the only one a log can give |
| Cannot miss an event; mainnet; there is money for it | L2: gRPC, paid for. Documented, not run here | M2, M3 or M4, by whose pools are needed |
| Needs mints on every row; whole transactions; Meteora's pools | L1 on devnet, L2 on mainnet | M3: Meteora DAMM v2, mints from the instruction's accounts |

A fourth, because it is the awkward one: no budget, mainnet, and cannot miss an event. The tree ends at L5 if swaps from the log are enough and at L3 if they are not. This deed has no measured answer for it.

## Not run

| What | Why |
|---|---|
| Yellowstone gRPC on mainnet | The free key is refused there, and the owner chose not to pay 499 dollars for a month (D-22) |
| Helius webhooks, and so any comparison of two sources on the same slots | It needed a public HTTPS address that was never set up; dropped by the owner (D-34) |
| The WebSocket source on devnet, or gRPC and the WebSocket on the same network | Each source was run on the network the free key allows it |
| Meteora DAMM v2 from a mainnet stream | It needs whole transactions, and the only whole-transaction source here ran on devnet. Mainnet is covered by 200 fetched transactions |
| A drop the provider made, on any source | Each stop was the process being stopped |
| A stop longer than the provider's replay window | The longest was 120 seconds |
| Any provider but Helius, and any run longer than 10 minutes | Outside the day |
| The credit meter | Not read before or after any run |
| Any provider's usage-priced stream, and the bytes this indexer's stream delivers | No money was spent, and bytes were not counted. So the cost of a usage-priced stream for this indexer is unknown |

[run: M5-002]: evidence/M5-002.md
[run: M5-005]: evidence/M5-005.md
[run: M5-007]: evidence/M5-007.md
[run: key probe]: evidence/M5-002-helius-key-probe.txt
[run: evaluation]: evidence/M5-002-stream-and-dex-evaluation.md
[run: sizes]: evidence/M5-006-sizes.txt
[vendor: Helius plans]: https://www.helius.dev/docs/billing/plans
[vendor: Helius streaming]: https://www.helius.dev/docs/data-streaming
[vendor: Helius replay]: https://www.helius.dev/docs/laserstream/historical-replay
[vendor: Helius gRPC]: https://www.helius.dev/docs/laserstream/grpc
[vendor: Helius webhooks]: https://www.helius.dev/docs/faqs/webhooks
[vendor: QuickNode pricing]: https://www.quicknode.com/pricing
[vendor: Alchemy gRPC]: https://www.alchemy.com/solana-grpc
[vendor: Triton pricing]: https://triton.one/pricing
