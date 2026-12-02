// What the indexer's feed serves. Amounts are text: a u64 does not fit a JavaScript number.
export type FeedRow = {
  id: number;
  /** The address of the program the row came from. */
  program: string;
  kind: "swap" | "pool_created";
  pool: string;
  mint_a: string;
  mint_b: string;
  amount_a: string;
  amount_b: string;
  signature: string;
  slot: number;
  ix_index: number;
  inner_index: number;
  /** True when the row came by replay after a reconnect, not live. */
  backfilled: boolean;
  block_time: number | null;
  latency_ms: number | null;
};

export type Stats = {
  scope: { network: string; source: string; program: string };
  /** The programs read on this stream, each with the counts that are its own. */
  programs: { id: string; name: string; label: string; counters: Record<string, number> }[];
  cursor: number | null;
  counters: Record<string, number>;
  gaps: { from_slot: number; to_slot: number; reason: string }[];
  latency: { rows: number; p50_ms: number | null; p95_ms: number | null; max_ms: number | null; within_target: number; target_ms: number };
};

export type Api = {
  events(): Promise<FeedRow[]>;
  stats(): Promise<Stats>;
  /** Calls `onRow` for each new row and `onLive` when the connection opens or drops. Returns how to stop. */
  subscribe(onRow: (row: FeedRow) => void, onLive: (live: boolean) => void): () => void;
};

async function getJson<T>(path: string): Promise<T> {
  const response = await fetch(path);
  if (!response.ok) throw new Error(`${path} answered ${response.status}`);
  return (await response.json()) as T;
}

export const httpApi: Api = {
  events: () => getJson<FeedRow[]>("/api/events?limit=200"),
  stats: () => getJson<Stats>("/api/stats"),
  subscribe(onRow, onLive) {
    // The browser reconnects an EventSource by itself; rows missed meanwhile are read back by the page.
    const source = new EventSource("/api/stream");
    source.onopen = () => onLive(true);
    source.onerror = () => onLive(false);
    source.addEventListener("row", (event) => onRow(JSON.parse((event as MessageEvent<string>).data) as FeedRow));
    return () => source.close();
  },
};
