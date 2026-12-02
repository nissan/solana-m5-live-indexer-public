#!/usr/bin/env bash
# Reproduces the core outcome's first two scenarios against a live network, read only.
#
#   GRPC_X_TOKEN=...   scripts/reproduce.sh devnet    # M5-002: Yellowstone gRPC, replay after a stop
#   HELIUS_API_KEY=... scripts/reproduce.sh mainnet   # M5-007: WebSocket logs, a recorded gap after a stop
#
# It runs the indexer, stops it, leaves it down, runs it again, and then compares what was
# stored with the chain's own list of the program's transactions, read over HTTP RPC.
# Nothing is signed or sent. The key is never printed. Exit status 0 means every check held.
#
# RUN_SECONDS (default 120) and DOWN_SECONDS (default 60) set the lengths.
# It needs an empty database: `docker compose down -v` first if you have run the indexer before.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

network="${1:-}"
case "$network" in
  devnet)  source_name=yellowstone-grpc; key_variable=GRPC_X_TOKEN;   rpc_default=https://api.devnet.solana.com ;;
  mainnet) source_name=websocket-logs;   key_variable=HELIUS_API_KEY; rpc_default= ;;
  *) echo "usage: scripts/reproduce.sh devnet|mainnet" >&2; exit 2 ;;
esac
key="${!key_variable:-}"
if [ -z "$key" ]; then
  echo "reproduce: set $key_variable to a provider key first. A free Helius key works for both networks." >&2
  exit 2
fi
# Mainnet's public RPC refuses most requests for whole transactions, so the comparison uses the provider's.
export RPC_URL="${RPC_URL:-${rpc_default:-https://mainnet.helius-rpc.com/?api-key=$key}}"
run_seconds="${RUN_SECONDS:-120}"
down_seconds="${DOWN_SECONDS:-60}"
export FEED_ADDR="${FEED_ADDR:-127.0.0.1:8787}"
unset DATABASE_URL
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

scrub() { sed -u "s/$key/<key>/g"; }
sql() { docker compose exec -T postgres psql -U indexer -d indexer -At -c "$1"; }
now() { date -u +%H:%M:%SZ; }

echo "== reproduce on $network from $source_name, commit $(git rev-parse --short HEAD), $(date -u +%F)"
docker compose up -d --wait >/dev/null 2>&1
cargo build --locked --quiet
echo "   Postgres is up and the indexer is built"

run() { # label
  echo "== $1: indexer running for ${run_seconds}s from $(now)"
  env "SOURCE=$source_name" "$key_variable=$key" timeout --signal=INT "$run_seconds" target/debug/indexer 2>&1 | scrub | sed 's/^/   /' || true
  echo "   stopped at $(now)"
}

# The schema is made at the first start, so the emptiness check comes after a start with no key.
timeout --signal=INT 3 env -u GRPC_X_TOKEN -u HELIUS_API_KEY "SOURCE=$source_name" target/debug/indexer >/dev/null 2>&1 || true
already="$(sql "SELECT count(*) FROM events WHERE network = '$network' AND source = '$source_name'")"
if [ "$already" != 0 ]; then
  echo "reproduce: the database already holds $already rows for $network from $source_name. Run 'docker compose down -v' and start again." >&2
  exit 2
fi

run "run 1"
cursor_at_stop="$(sql "SELECT COALESCE(max(slot), 0) FROM cursors WHERE network = '$network' AND source = '$source_name'")"
echo "== down for ${down_seconds}s; last confirmed slot stored: $cursor_at_stop"
sleep "$down_seconds"
run "run 2"

# With no key the indexer subscribes to nothing and serves what is stored: that is how the figures are read.
env -u GRPC_X_TOKEN -u HELIUS_API_KEY "SOURCE=$source_name" timeout --signal=INT 6 target/debug/indexer >/dev/null 2>&1 &
sleep 3
curl -sf "http://$FEED_ADDR/api/stats" > "$work/stats.json"
wait || true
sql "SELECT COALESCE(json_agg(json_build_object('signature', signature, 'slot', slot, 'ix_index', ix_index, 'inner_index', inner_index, 'kind', kind, 'backfilled', backfilled)), '[]') FROM events WHERE network = '$network' AND source = '$source_name'" > "$work/rows.json"

echo "== compared with the chain"
python3 scripts/reproduce_compare.py "$network" "$work/rows.json" "$work/stats.json" "$cursor_at_stop" 2>&1 | scrub
