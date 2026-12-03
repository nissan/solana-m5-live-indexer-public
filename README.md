# Live DEX indexer on Solana

A Rust service that reads swaps and new pools from two Solana exchanges as they happen, stores them in Postgres, and shows them on a page in the browser. It only reads: it holds no keypair and sends nothing to the network.

This is Deed #10 of The Solana Deeds, a series of one-day learning builds. It has a [write-up](https://reddi.tech/blog/solana-m5-live-indexer) and a [demo](https://youtu.be/SdaLkOMeZWs), about six and a half minutes.

## What it does

- **Two kinds of stream, one indexer.**
  - *Yellowstone gRPC* delivers whole transactions and can replay from a slot. After a stop, the indexer asks for a replay from just before the last slot it stored, and stores what it missed once.
  - *The standard WebSocket log subscription* delivers only each transaction's log and cannot replay. After a stop, the indexer records the slots it was away as a gap and shows it. It invents nothing for them.
- **Two programs.** Raydium CPMM, whose swap event is in the log, and Meteora DAMM v2, whose event is an inner instruction and whose mints are the swap instruction's accounts. Both can run on one gRPC stream. The log subscription can read Raydium's swaps only; asked for Meteora, the indexer refuses to start and says why.
- **Nothing is guessed.** A failed transaction, an instruction it does not index, a swap with no event, an event cut short or naming another pool: each is counted by kind and skipped, and the service keeps running.
- **A live page**: newest rows first, the program each came from, latency against a five-second target, rows backfilled after a reconnect, and any gap.

## What was measured

Short runs on 1 and 2 December 2026 with one provider's free key (Helius). Each run was compared afterwards with the chain's own list of the program's transactions.

| | gRPC, devnet | WebSocket logs, mainnet |
|---|---|---|
| Rows in the run | 44 | 645 |
| Slowest row, block time to stored | 2.3 s | 2.1 s |
| After one minute stopped | replayed: 5 rows from that minute, no gap | a gap recorded, nothing recovered |
| Missed, of what the chain lists | 0 | 0 while connected |
| Stored twice | 0 | 0 |

Those are from [`docs/evidence/M5-003-clean-machine.txt`](docs/evidence/M5-003-clean-machine.txt), run in a new Ubuntu container. [`docs/COMPARISON.md`](docs/COMPARISON.md) has the full comparison of the sources and the two programs, with a decision tree for each choice. Every figure there is marked as measured here or read from the vendor, with a link.

Not built: a webhook source. Not run: gRPC on mainnet, which a free key is refused; and the two sources on the same network, so nothing compares them on the same transactions.

## Run it

You need git, curl, a C compiler and linker (`build-essential` on Ubuntu), [rustup](https://rustup.rs), Docker with Compose, and [mise](https://mise.jdx.dev) with its shims on your `PATH`. The reproduction script also needs Python 3.

### 1. Build and test, with no key

```sh
docker compose up -d --wait   # Postgres 16.16 on 127.0.0.1:54329
cargo test --locked           # 56 tests on saved real transactions from devnet and mainnet
mise trust && mise install    # Node 22.23.5 and pnpm 12.25.1
(cd web && pnpm install --frozen-lockfile && pnpm run ci)   # the page: typecheck, build, 10 tests
```

### 2. Reproduce both runs, with a free Helius key

Each command runs the indexer, stops it, leaves it down, runs it again, and compares what was stored with the chain. It prints PASS or FAIL for each check.

```sh
GRPC_X_TOKEN=...   scripts/reproduce.sh devnet
docker compose down -v
HELIUS_API_KEY=... scripts/reproduce.sh mainnet
```

Devnet is quiet, so a short run stores few rows; `RUN_SECONDS` and `DOWN_SECONDS` lengthen it.

### 3. Watch it

```sh
GRPC_X_TOKEN=... cargo run --locked                                          # devnet, gRPC
PROGRAMS=raydium-cpmm,meteora-damm-v2 GRPC_X_TOKEN=... cargo run --locked    # both programs
SOURCE=websocket-logs HELIUS_API_KEY=... cargo run --locked                  # mainnet, logs
# then open http://127.0.0.1:8787
```

The feed listens on loopback and has no sign-in. `docker compose down -v` deletes what was stored.

## What is here

| Path | What it is |
|---|---|
| `indexer/src/` | The sources (`yellowstone.rs`, `websocket.rs`), the decoders (`cpmm.rs`, `damm_v2.rs`), the pipeline, the store and the feed |
| `indexer/tests/` | The tests, and under `fixtures/` the saved real transactions they run on, each with its signature |
| `web/` | The page, built with React and UI SDK |
| `scripts/reproduce.sh`, `scripts/reproduce_compare.py` | The reproduction |
| `scripts/clean-machine.sh` | Runs all of the above in a new Ubuntu 24.04 container |
| `scripts/secret-scan.sh`, `.gitleaks.toml` | The secret scan the private repository runs on every commit |
| `docs/COMPARISON.md`, `docs/decision-trees/` | The comparison and its two decision trees |
| `docs/evidence/` | The saved output of every run the comparison cites, and a page for each part of the build saying what was and was not shown |
| `tests/test_comparison.py` | Holds the comparison page to its own rules: `python3 -m unittest tests.test_comparison` |

## Reading the evidence pages

This is a snapshot of commit `8bf47ba37a1a6573fd7a9ba6d8cf9eac2a3dfe33` of a private repository, which holds the plan, the build journal and the issue discussion. The evidence pages were written there and are published as they are, so they point at things that are not here:

- **`M5-002`, `M5-003` and so on** are the outcomes the build was planned as: 002 the first indexer, 003 this reviewer's proof, 005 Meteora, 006 the comparison, 007 the WebSocket source. `M5-004`, a webhook source, was dropped and never built.
- **`D-20`, `D-22` and so on** are numbered decisions of the owner's, kept in the private repository. The two that matter here: the free key does not stream mainnet gRPC, and no paid plan was bought to measure it.
- **`#34`, "pull request 38"** and the like are pull requests and issues in the private repository.
- **"The owner's key"** is a free Helius key, read from a password manager for each run and never written anywhere. The saved outputs have it replaced by `<key>`.

## Limits

- Runs of six to ten minutes, on two days, with one provider's free key. Each stop was the process being stopped; no drop made by the provider was seen.
- gRPC was run on devnet only.
- The WebSocket source sees swaps only and cannot replay. A log the node cuts short can hide a swap.
- Two of each program's three ways to open a pool, and Raydium's `swap_base_output`, are tested on made-up transactions only: none turned up.
- Latency is good to about a second. Block times are whole seconds.

MIT licence.
