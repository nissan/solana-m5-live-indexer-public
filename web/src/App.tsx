import { Separator } from "@ui-sdk/react/separator";
import { useCallback, useEffect, useState } from "react";
import type { Api, FeedRow, Stats } from "./api.ts";

const MAX_ROWS = 200;

const short = (address: string) => (address.length > 12 ? `${address.slice(0, 4)}…${address.slice(-4)}` : address);
const message = (error: unknown) => (error instanceof Error ? error.message : String(error));
const seconds = (ms: number) => `${(ms / 1000).toFixed(1)}s`;

/** Newest first, one entry per id, capped. */
function merge(current: FeedRow[], incoming: FeedRow[]): FeedRow[] {
  const byId = new Map<number, FeedRow>();
  for (const row of [...incoming, ...current]) if (!byId.has(row.id)) byId.set(row.id, row);
  return [...byId.values()].sort((a, b) => b.slot - a.slot || b.id - a.id).slice(0, MAX_ROWS);
}

function explorer(signature: string, network: string) {
  const cluster = network === "mainnet" ? "" : `?cluster=${encodeURIComponent(network)}`;
  return `https://explorer.solana.com/tx/${encodeURIComponent(signature)}${cluster}`;
}

function Latency({ row, targetMs }: { row: FeedRow; targetMs: number }) {
  if (row.backfilled) return <span data-testid="latency">backfilled</span>;
  if (row.latency_ms === null) return <span data-testid="latency">not known yet</span>;
  const late = row.latency_ms > targetMs;
  return (
    <span data-testid="latency" data-late={late}>
      {seconds(row.latency_ms)}
      {late ? " (over target)" : ""}
    </span>
  );
}

export function App({ api, statsEveryMs = 5000 }: { api: Api; statsEveryMs?: number }) {
  const [rows, setRows] = useState<FeedRow[]>([]);
  const [stats, setStats] = useState<Stats | null>(null);
  const [live, setLive] = useState<boolean | null>(null);
  const [error, setError] = useState<string | null>(null);

  const readStats = useCallback(async () => {
    try {
      setStats(await api.stats());
      setError(null);
    } catch (problem) {
      setError(message(problem));
    }
  }, [api]);

  const readRows = useCallback(async () => {
    try {
      const read = await api.events();
      setRows((current) => merge(current, read));
    } catch (problem) {
      setError(message(problem));
    }
  }, [api]);

  useEffect(() => {
    void readRows();
    void readStats();
    const stop = api.subscribe(
      (row) => setRows((current) => merge(current, [row])),
      (isLive) => {
        setLive(isLive);
        // Rows stored while the page was cut off did not reach it. Read them back.
        if (isLive) void readRows();
      },
    );
    // The counts change, and so do rows already shown: a row's latency is unknown until its block's time is.
    const timer = setInterval(() => {
      void readStats();
      void readRows();
    }, statsEveryMs);
    return () => {
      stop();
      clearInterval(timer);
    };
  }, [api, readRows, readStats, statsEveryMs]);

  const network = stats?.scope.network ?? "";
  const labels = new Map((stats?.programs ?? []).map((program) => [program.id, program.label]));
  const counters = stats?.counters ?? {};
  const skipped = Object.entries(counters).filter(([name]) => name.startsWith("skipped_"));
  const skippedTotal = skipped.reduce((sum, [, n]) => sum + n, 0);
  const target = stats?.latency.target_ms ?? 5000;

  return (
    <main>
      <h1>Live DEX indexer</h1>
      {stats ? (
        <p data-testid="scope">
          {stats.programs.map((program) => program.label).join(" and ")} on {stats.scope.network}, from {stats.scope.source}.{" "}
          {stats.programs.map((program) => (
            <span key={program.id}>
              {program.label}: <code>{program.id}</code>, {program.counters.rows_live ?? 0} live and {program.counters.rows_backfilled ?? 0} backfilled rows.{" "}
            </span>
          ))}
        </p>
      ) : null}
      <p role="status" data-testid="connection">
        {live === null ? "Connecting to the feed…" : live ? "Live: new rows appear as they are stored." : "The live connection dropped. Reconnecting; rows shown may be behind."}
      </p>
      {error ? (
        <p role="alert">The indexer did not answer: {error}</p>
      ) : null}
      <Separator />
      {stats ? (
        <section aria-label="Counts">
          <dl>
            <dt>Last confirmed slot seen</dt>
            <dd data-testid="cursor">{stats.cursor ?? "none yet"}</dd>
            <dt>Rows stored live</dt>
            <dd data-testid="rows-live">{counters.rows_live ?? 0}</dd>
            <dt>Rows backfilled after a reconnect</dt>
            <dd data-testid="rows-backfilled">{counters.rows_backfilled ?? 0}</dd>
            <dt>Replayed rows already stored, not stored again</dt>
            <dd data-testid="rows-already">{counters.rows_already_stored ?? 0}</dd>
            <dt>Counted and skipped</dt>
            <dd data-testid="skipped">
              {skippedTotal}
              {skipped.length > 0 ? ` (${skipped.map(([name, n]) => `${name.replace("skipped_", "").replaceAll("_", " ")}: ${n}`).join(", ")})` : ""}
            </dd>
            <dt>Latency, block time to stored, live rows only</dt>
            <dd data-testid="latency-summary">
              {stats.latency.rows === 0 || stats.latency.p50_ms === null || stats.latency.p95_ms === null
                ? "no live rows measured yet"
                : `${stats.latency.within_target} of ${stats.latency.rows} within ${seconds(target)}; half within ${seconds(stats.latency.p50_ms)}, 95% within ${seconds(stats.latency.p95_ms)}`}
            </dd>
          </dl>
          {stats.gaps.length > 0 ? (
            <div role="alert" data-testid="gaps">
              <p>Slots this indexer could not get back. Rows in them are missing:</p>
              <ul>
                {stats.gaps.map((gap) => (
                  <li key={`${gap.from_slot}-${gap.to_slot}`}>
                    {gap.from_slot} to {gap.to_slot}: {gap.reason}
                  </li>
                ))}
              </ul>
            </div>
          ) : null}
        </section>
      ) : null}
      <Separator />
      {rows.length === 0 ? (
        <p data-testid="empty">No swaps or new pools stored yet.</p>
      ) : (
        <table>
          <caption>Newest first. For a swap, "in" went into the pool and "out" came out. For a new pool, they are its two tokens and opening amounts.</caption>
          <thead>
            <tr>
              <th scope="col">Program</th>
              <th scope="col">Kind</th>
              <th scope="col">Slot</th>
              <th scope="col">Pool</th>
              <th scope="col">In</th>
              <th scope="col">Out</th>
              <th scope="col">Transaction</th>
              <th scope="col">Latency</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.id} data-testid="row">
                <td title={row.program}>{labels.get(row.program) ?? short(row.program)}</td>
                <td>{row.kind === "swap" ? "Swap" : "New pool"}</td>
                <td>{row.slot}</td>
                <td title={row.pool}>{short(row.pool)}</td>
                <td title={row.mint_a}>
                  {row.amount_a} of {short(row.mint_a)}
                </td>
                <td title={row.mint_b}>
                  {row.amount_b} of {short(row.mint_b)}
                </td>
                <td>
                  <a href={explorer(row.signature, network)} title={row.signature} rel="noreferrer" target="_blank">
                    {short(row.signature)}
                  </a>
                </td>
                <td>
                  <Latency row={row} targetMs={target} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </main>
  );
}
