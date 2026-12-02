# M5-002: which stream source, and which DEX program, should the indexer use?

Evaluated on 1 December 2026 by the directing Claude session, at the owner's instruction. Asked at kickoff to choose between Yellowstone gRPC and Helius webhooks, and between the Raydium and Meteora programs, he chose for each: "Evaluate both first and bring you a one-page recommendation" and "Builder proposes one with evidence before M5-002". Neither a stream client nor a decoder is used anywhere in this repository today. This page says what each option offers, what was run and what was not. It proposes; it decides nothing.

Every statement below is one of three kinds, and says which: **run** (done here, output in [the probe file](M5-002-evaluation-probe.txt)), **documented** (a vendor's page or source says it, linked), or **inferred** (the builder's reasoning from the other two).

## Recommendation

**Stream: Yellowstone gRPC, yes, on an endpoint the owner already has or chooses to pay for. Helius webhooks, no.** Scenario S2 asks that a dropped stream is backfilled from the last stored slot with nothing stored twice. Yellowstone has that as one field, `from_slot` (run: it is in the pinned protocol file and a request with it type-checks beside this repository's pins). Webhooks have no replay at all, lose an event for good after three retries one second apart, and need a public HTTPS address (documented). The catch is money: on Helius, gRPC on mainnet starts at the Business plan, 499 US dollars a month (documented). That is the owner's decision and nothing was signed up for.

**Program: Raydium CPMM.** Its swap event carries the pool, both mints and both real amounts in one record, so a swap row needs no second lookup (documented, read from the program's source). Its pool-creation instructions list the pool and both mints as accounts (documented). It was the quietest of the five programs measured, about 9 transactions a second (run), which matters for cost and for a feed a person can read.

Nothing was read from a stream, because no provider key is in this session. No live transaction was decoded. Both are in "Not tried".

## What was run

Mainnet, read only, through the public RPC `api.mainnet-beta.solana.com`. No key, nothing signed, nothing sent.

| Step | Result |
|---|---|
| Install `yellowstone-grpc-client` 17.0.0 and `yellowstone-grpc-proto` 14.0.1 beside Rust 1.100.1, sqlx 0.9.1, tokio 1.54.1 | Resolved first time. Lock file went from 137 to 272 entries; build folder 1.3 GB. One tokio, one prost, one tonic. Second copies of four small crates (hashbrown, foldhash, syn, prettyplease). |
| Type-check a transaction filter for one program with `from_slot` set, and name the client's builder | Passed: one test, built in 17 seconds. Source in [the probe test](M5-002-evaluation-probe.rs.txt). |
| Read the protocol file the crate ships | `from_slot`, `account_include`, a `failed` switch, and on each transaction its signature, its index in the block and its full metadata. A call that returns the earliest slot still replayable. |
| Read how busy each program is: newest 1,000 finalized signatures naming it | See the table under "The programs". |
| Read one transaction back to look for its events | **Failed**: the public RPC returned an empty result for the signature three seconds after listing it. Not retried. |
| Connect to a stream | **Not possible**: no provider key in this session. |

## What each stream source is

**Yellowstone gRPC** is an open protocol and a validator plugin maintained by Triton One ([repository](https://github.com/rpcpool/yellowstone-grpc)). It is not one service: a provider runs it and sells access.

- Documented, [Helius](https://www.helius.dev/docs/data-streaming): its "LaserStream gRPC" speaks the same protocol, "so any Yellowstone client works". Mainnet needs the Business plan or higher; the [plans page](https://www.helius.dev/docs/billing/plans) puts Business at 499 dollars a month and shows the Developer plan (49 dollars) as devnet only. Replay covers about 48 hours; a `from_slot` older than about 20 minutes returns finalized data only ([replay page](https://www.helius.dev/docs/laserstream/historical-replay)). Log messages are cut to 10 KB unless a separate endpoint is used ([quickstart](https://www.helius.dev/docs/laserstream/grpc)).
- Documented, [Triton](https://docs.triton.one/solana/real-time-streaming/dragon-s-mouth-grpc): replay from a recent slot "within the server's replay window", and for "a pipeline that cannot miss a block (indexing…)" it points to a second product, Fumarole, with at-least-once delivery and four days of backfill. Triton's prices were not read.
- Documented, same Triton page: since the Alpenglow upgrade on 21 October 2026, confirmed and finalized updates arrive together.

**Helius webhooks** are HTTP posts from Helius to an address you run ([FAQ](https://www.helius.dev/docs/faqs/webhooks), all documented):

- Available on every plan, the free one included. One credit per event sent, whether or not the endpoint accepted it. The free plan has 1 million credits a month, Developer 10 million.
- The address "must be publicly reachable over HTTPS"; localhost is refused.
- The endpoint must answer within one second. Failed deliveries are retried up to three times, one second apart; after that "the event is permanently lost". The same event may arrive more than once.
- No replay: the streaming overview marks webhooks "❌" for it.
- Raw webhooks include failed transactions; enhanced ones do not.

## How each fits M5-002

| Scenario | Yellowstone gRPC | Helius webhooks |
|---|---|---|
| S1: a swap is in Postgres and on the feed within the latency target | Documented: pushed as the validator processes it. Not measured here. | Documented: sent "immediately after" confirmation. Not measured here. Needs a public address in front of the indexer, which the scaffold does not have. |
| S2: after a drop, the gap since the last stored slot is backfilled, nothing twice | Run: `from_slot` exists and type-checks. Documented: 48 hours of replay on Helius. Inferred: replay resends the last slot, so the table still needs a unique key on signature and instruction index; the message carries the signature and the whole instruction list, so both can be derived. | Documented: no replay, and an outage longer than about three seconds loses events for good. Inferred: the gap would have to be rebuilt by paging the program's history over RPC, a second ingestion path to write and test inside the one-day box. |
| S3: unrecognised or malformed data is counted and skipped | No difference: this is the decoder's job on either source. | Same. |

Cost, inferred from the documented prices and the run's volumes: a webhook on all of Raydium CPMM's successful transactions (about 5.4 a second in the sample) is about 470,000 events a day, so the free plan's month of credits lasts about two days and the Developer plan's about three weeks. A demo of a few hours fits the free plan; a service left running does not.

One thing outside the question as asked, because it bears on the cost: Helius also lists a WebSocket stream on the free plan (standard subscriptions) and on Developer (its filtered transaction subscription), with no replay (documented). The stack line names only gRPC and webhooks, so it was not evaluated.

## The programs

Run, on 1 December 2026 at about 00:35 UTC: the newest 1,000 finalized signatures naming each program. The windows are short (5 to 110 seconds), so these are a snapshot, not a daily average. The count includes failed transactions and every transaction that merely names the program.

| Program | Program ID (from the vendor's documentation) | Transactions a second | Failed in sample |
|---|---|---|---|
| Raydium AMM v4 | `675kPX9MHTjS2zt1qfr1NYHuzeLXfQM9H24wFSUt1Mp8` | 13.7 | 14% |
| **Raydium CPMM** | `CPMMoo8L3F4NbTegBCKVNunggL7H1ZpdTHKxQB5qKP1C` | 9.1 | 40% |
| Raydium CLMM | `CAMMCzo5YL8w4VFF8KVHrK22GGUsp5VTaW7grrKgrWqK` | 27.8 | 29% |
| Meteora DAMM v2 | `cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG` | 29.4 | 25% |
| Meteora DLMM | `LBUZKhRxPF3XUpBCjp4YzTKgLccjZhTSDM9YuVaPwxo` | 200 | 48% |

Documented, per program:

- **Raydium AMM v4.** Not an Anchor program and has no published interface file; layouts are hand-maintained in Raydium's SDK. Kept for existing pools; new pools are steered to CPMM and CLMM ([addresses](https://docs.raydium.io/reference/program-addresses), [interface files](https://docs.raydium.io/sdk-api/anchor-idl)).
- **Raydium CPMM.** Anchor, public source, interface file published. Swaps are `SwapBaseInput` and `SwapBaseOutput`; their arguments are limits, not the amounts that moved ([instructions](https://docs.raydium.io/products/cpmm/instructions)). The real amounts are in `SwapEvent`, which the swap handler emits to the transaction log: pool, input and output amount, input and output mint, fees ([source](https://github.com/raydium-io/raydium-cp-swap/blob/master/programs/cp-swap/src/states/events.rs), read at `master` today). Pools are created by `Initialize`, `InitializeV2` (added 30 October 2026) and `InitializeWithPermission`, each listing the pool as account 4 and the two mints as accounts 5 and 6. Raydium's stated policy is that existing instruction discriminators never change.
- **Raydium CLMM.** Anchor, public source, interface file published. Its events were not read.
- **Meteora DAMM v2.** Anchor. Events go out as inner instructions, not log lines. `EvtSwap2` has the pool, the direction and the real amounts but not the mints; `EvtInitializePool` has the pool and both mints and is emitted by all three pool-creation instructions ([events](https://docs.meteora.ag/developer-guides/damm-v2/program/events)).
- **Meteora DLMM.** Anchor, events as inner instructions. `Swap2Evt` has the pair and amounts but not the mints; `LbPairCreate` has the pair and both mints ([events](https://docs.meteora.ag/developer-guides/dlmm/program/events)).

Why CPMM, inferred:

- A swap row (pool, mints, amounts, signature, slot) comes from one event. On either Meteora program the mints are not in the swap event, so a swap in a pool created before the indexer started needs an account read over RPC, and a cache: more to build, and a second thing that can fail.
- It is the quietest, at roughly a twentieth of DLMM. Less data to pay for and a feed that does not scroll past faster than it can be read.
- AMM v4 is quieter than three of the others but has no interface file, and Raydium discourages it for new pools, so "new pools" would be a thin part of the feed.

What counts against CPMM, and is not hidden:

- Its event is a log line, and Helius cuts logs at 10 KB by default (documented). Inferred: in a large routed transaction the event could be cut off. The decoder must count that case under S3, and a run must show how often it happens.
- Three pool-creation instructions to recognise, one of them a month old.
- Inferred, not checked: many swaps arrive inside another program's transaction (an aggregator's). The log event is still there, but the instruction index for the unique key has to come from the inner instructions.

Decoder crates exist on crates.io for all five programs (`carbon-*-decoder` 2.0.0, published 5 September 2026; run: listed, not installed). Inferred from the dates: they predate CPMM's `InitializeV2`. Whether to use one or write the two decoders by hand from the interface file is the builder's call inside M5-002 and was not evaluated.

## Not tried

- Connecting to any stream, on any provider. No key was available.
- Latency. S1's "stated latency target" is not stated anywhere in the plan, and nothing was measured.
- Replay in practice: whether `from_slot` resends the boundary slot, and how far back a given provider really goes.
- Decoding a live CPMM transaction, and how often the 10 KB log limit cuts its event.
- Creating a webhook, or receiving one.
- Triton's prices and plans, and any Yellowstone provider other than Helius and Triton.
- Helius's own Rust client (`helius-laserstream` 2.0.0): listed, not installed.
- The decoder crates: listed, not installed.
- Raydium CLMM's events and Meteora DAMM v1, DLMM Pro and the bonding-curve program: not read.
- Volume over a day. The samples are seconds long.
- Documentation research by a delegate. Two were started and both turned out to be on another provider's model; they stopped before reading anything, and this page is the directing session's own reading throughout.

## What the owner decides

1. **The stream source.** Recommended: Yellowstone gRPC. This turns on a fact only he has: does he hold a key that gives mainnet gRPC (Helius Business or higher, or another Yellowstone provider)? If not, it is a spend of 499 dollars a month on Helius, or a different provider's price that has not been read, and that is his to approve or refuse.
2. **If he will not pay for gRPC:** whether to build on webhooks with an RPC backfill and a public address (more work than the day allows, in the builder's estimate), or to add the WebSocket stream to the stack line and have it evaluated.
3. **The program.** Recommended: Raydium CPMM.
4. **The latency target** S1 refers to. Nothing in the plan states one. The builder proposes "within five seconds of the transaction being confirmed, measured on a run and reported", to be set once a stream has been read.
