// @vitest-environment jsdom
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test } from "vitest";
import { App } from "./App.tsx";
import type { Api, FeedRow, Stats } from "./api.ts";

afterEach(cleanup);

const row = (id: number, slot: number, more: Partial<FeedRow> = {}): FeedRow => ({
  id,
  program: "DRaycpLY18LhpbydsBWbVJtxpNv9oXPgjRSfpF2bWpYb",
  kind: "swap",
  pool: "PoolPoolPoolPoolPoolPoolPoolPoolPoolPoolPool",
  mint_a: "MintAaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  mint_b: "MintBbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
  amount_a: "18446744073709551615",
  amount_b: "42",
  signature: `Signature${id}xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx`,
  slot,
  ix_index: 0,
  inner_index: -1,
  backfilled: false,
  block_time: 1_796_000_000,
  latency_ms: 1200,
  ...more,
});

const stats = (more: Partial<Stats> = {}): Stats => ({
  scope: { network: "devnet", source: "yellowstone-grpc", program: "DRaycpLY18LhpbydsBWbVJtxpNv9oXPgjRSfpF2bWpYb" },
  programs: [{ id: "DRaycpLY18LhpbydsBWbVJtxpNv9oXPgjRSfpF2bWpYb", name: "raydium-cpmm", label: "Raydium CPMM", counters: { rows_live: 4, rows_backfilled: 8 } }],
  cursor: 1010,
  counters: { rows_live: 4, rows_backfilled: 8, rows_already_stored: 4, skipped_ix_unknown: 2, skipped_event_malformed: 1, tx_seen: 15 },
  gaps: [],
  latency: { rows: 4, p50_ms: 1200, p95_ms: 2400, max_ms: 2500, within_target: 4, target_ms: 5000 },
  ...more,
});

/** A stand-in for the indexer that the test can push rows and connection changes through. */
function fakeApi(initial: FeedRow[], overrides: Partial<Api> = {}) {
  let onRow: (row: FeedRow) => void = () => {};
  let onLive: (live: boolean) => void = () => {};
  const calls = { events: 0, stopped: false };
  let stored = initial;
  const api: Api = {
    events: async () => (calls.events++, stored),
    stats: async () => stats(),
    subscribe: (row, live) => {
      onRow = row;
      onLive = live;
      return () => void (calls.stopped = true);
    },
    ...overrides,
  };
  return { api, calls, push: (r: FeedRow) => act(() => onRow(r)), connection: (live: boolean) => act(() => onLive(live)), store: (rows: FeedRow[]) => void (stored = rows) };
}

const slots = () => screen.getAllByTestId("row").map((tr) => within(tr).getAllByRole("cell")[2]!.textContent);

test("S1: stored rows are shown newest first with pool, mints, amounts, signature and slot", async () => {
  const { api } = fakeApi([row(1, 100), row(2, 102), row(3, 101, { kind: "pool_created" })]);
  render(<App api={api} />);
  await waitFor(() => expect(slots()).toEqual(["102", "101", "100"]));
  const cells = within(screen.getAllByTestId("row")[0]!).getAllByRole("cell");
  expect(cells[1]!.textContent).toBe("Swap");
  expect(cells[3]!.getAttribute("title")).toBe("PoolPoolPoolPoolPoolPoolPoolPoolPoolPoolPool");
  // The full amount, not a rounded JavaScript number.
  expect(cells[4]!.textContent).toBe("18446744073709551615 of Mint…aaaa");
  expect(cells[4]!.getAttribute("title")).toBe("MintAaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
  expect(cells[5]!.textContent).toBe("42 of Mint…bbbb");
  const link = within(cells[6]!).getByRole("link");
  expect(link.getAttribute("href")).toBe("https://explorer.solana.com/tx/Signature2xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx?cluster=devnet");
  expect(within(screen.getAllByTestId("row")[1]!).getAllByRole("cell")[1]!.textContent).toBe("New pool");
  expect(screen.getByTestId("scope").textContent).toContain("Raydium CPMM on devnet, from yellowstone-grpc");
});

test("S1: a row the indexer stores appears at the top without a reload, and only once", async () => {
  const { api, push, connection } = fakeApi([row(1, 100)]);
  render(<App api={api} />);
  await waitFor(() => expect(slots()).toEqual(["100"]));
  await connection(true);
  expect(screen.getByTestId("connection").textContent).toContain("Live");
  await push(row(2, 105));
  expect(slots()).toEqual(["105", "100"]);
  // The stream and a read-back can both deliver the same row.
  await push(row(2, 105));
  expect(slots()).toEqual(["105", "100"]);
});

test("S1: latency is shown against the target, and a late row says so", async () => {
  const { api } = fakeApi([row(1, 100, { latency_ms: 1200 }), row(2, 101, { latency_ms: 7300 }), row(3, 102, { latency_ms: null, block_time: null })]);
  render(<App api={api} />);
  await waitFor(() => expect(screen.getAllByTestId("latency").map((l) => l.textContent)).toEqual(["not known yet", "7.3s (over target)", "1.2s"]));
  expect(screen.getByTestId("latency-summary").textContent).toBe("4 of 4 within 5.0s; half within 1.2s, 95% within 2.4s");
});

test("S1: a row shown before its block time was known gets its latency without a reload", async () => {
  const { api, push, store } = fakeApi([]);
  render(<App api={api} statsEveryMs={20} />);
  await screen.findByTestId("empty");
  // The stream delivers the row first; the source learns the block's time a moment later.
  await push(row(1, 100, { latency_ms: null, block_time: null }));
  expect(screen.getAllByTestId("latency").map((l) => l.textContent)).toEqual(["not known yet"]);
  store([row(1, 100, { latency_ms: 1100 })]);
  await waitFor(() => expect(screen.getAllByTestId("latency").map((l) => l.textContent)).toEqual(["1.1s"]));
  expect(slots()).toEqual(["100"]);
});

test("S2: after the live connection drops and returns, rows stored meanwhile are read back", async () => {
  const { api, connection, store, calls } = fakeApi([row(1, 100)]);
  render(<App api={api} />);
  await waitFor(() => expect(slots()).toEqual(["100"]));
  await connection(false);
  expect(screen.getByTestId("connection").textContent).toContain("dropped");
  // The indexer backfilled two rows while this page was cut off.
  store([row(1, 100), row(2, 101, { backfilled: true }), row(3, 102, { backfilled: true })]);
  const before = calls.events;
  await connection(true);
  await waitFor(() => expect(slots()).toEqual(["102", "101", "100"]));
  expect(calls.events).toBe(before + 1);
  // Backfilled rows say so and show no latency figure.
  expect(screen.getAllByTestId("latency").map((l) => l.textContent)).toEqual(["backfilled", "backfilled", "1.2s"]);
  expect(screen.getByTestId("rows-backfilled").textContent).toBe("8");
  expect(screen.getByTestId("rows-already").textContent).toBe("4");
});

test("S2: slots the indexer could not get back are stated, not hidden", async () => {
  const { api } = fakeApi([], { stats: async () => stats({ gaps: [{ from_slot: 101, to_slot: 7999, reason: "older than the source can replay" }] }) });
  render(<App api={api} />);
  const gaps = await screen.findByTestId("gaps");
  expect(gaps.getAttribute("role")).toBe("alert");
  expect(gaps.textContent).toContain("101 to 7999: older than the source can replay");
  expect(screen.getByTestId("empty").textContent).toBe("No swaps or new pools stored yet.");
});

test("S3: what was counted and skipped is shown by kind", async () => {
  const { api } = fakeApi([]);
  render(<App api={api} />);
  await waitFor(() => expect(screen.getByTestId("skipped").textContent).toBe("3 (ix unknown: 2, event malformed: 1)"));
  expect(screen.queryByTestId("gaps")).toBeNull();
});

test("when the indexer does not answer, the page says so and keeps what it has", async () => {
  let fail = false;
  const { api } = fakeApi([row(1, 100)], {
    stats: async () => {
      if (fail) throw new Error("/api/stats answered 503");
      return stats();
    },
  });
  render(<App api={api} statsEveryMs={20} />);
  await waitFor(() => expect(slots()).toEqual(["100"]));
  expect(screen.queryByRole("alert")).toBeNull();
  fail = true;
  expect((await screen.findByRole("alert")).textContent).toBe("The indexer did not answer: /api/stats answered 503");
  expect(slots()).toEqual(["100"]);
  fail = false;
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
});

test("leaving the page stops the subscription", async () => {
  const { api, calls } = fakeApi([]);
  const { unmount } = render(<App api={api} />);
  await screen.findByTestId("empty");
  unmount();
  expect(calls.stopped).toBe(true);
});

test("M5-005: rows of two programs share the table, each marked with its program", async () => {
  const meteora = "cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG";
  const both = stats({
    programs: [
      { id: "DRaycpLY18LhpbydsBWbVJtxpNv9oXPgjRSfpF2bWpYb", name: "raydium-cpmm", label: "Raydium CPMM", counters: { rows_live: 3 } },
      { id: meteora, name: "meteora-damm-v2", label: "Meteora DAMM v2", counters: { rows_live: 1, rows_backfilled: 2 } },
    ],
  });
  const { api } = fakeApi([row(1, 100), row(2, 101, { program: meteora }), row(3, 102, { program: "SomeOtherProgramxxxxxxxxxxxxxxxxxxxxxxxxxxxx" })], { stats: async () => both });
  render(<App api={api} />);
  const program = () => screen.getAllByTestId("row").map((tr) => within(tr).getAllByRole("cell")[0]!.textContent);
  // A program the statistics do not name is shown by its address, not given another's name.
  await waitFor(() => expect(program()).toEqual(["Some…xxxx", "Meteora DAMM v2", "Raydium CPMM"]));
  expect(within(screen.getAllByTestId("row")[1]!).getAllByRole("cell")[0]!.getAttribute("title")).toBe(meteora);
  const scope = screen.getByTestId("scope").textContent;
  expect(scope).toContain("Raydium CPMM and Meteora DAMM v2 on devnet, from yellowstone-grpc");
  expect(scope).toContain("Meteora DAMM v2: cpamdpZCGKUy5JxQXB4dcpGPiikHawvSWAd6mEn1sGG, 1 live and 2 backfilled rows.");
});
