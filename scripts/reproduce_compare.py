#!/usr/bin/env python3
"""Compares what a reproduction run stored with the chain's own list. Called by reproduce.sh.

    reproduce_compare.py NETWORK ROWS.json STATS.json CURSOR_AT_STOP

The chain is read over HTTP RPC at $RPC_URL, which is not the stream the indexer read.
Prints one line per check, each beginning PASS or FAIL, and exits 1 if any failed.
"""
import base64
import json
import os
import sys
import time
import urllib.request

PROGRAM = {"devnet": "DRaycpLY18LhpbydsBWbVJtxpNv9oXPgjRSfpF2bWpYb", "mainnet": "CPMMoo8L3F4NbTegBCKVNunggL7H1ZpdTHKxQB5qKP1C"}
SWAP_EVENT = bytes([64, 198, 205, 232, 38, 8, 113, 226])
# Slots left out at each end of a connection, where a transaction can be in flight as it opens or closes.
EDGE = 40


def rpc(method, params):
    for _ in range(8):
        try:
            body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}).encode()
            request = urllib.request.Request(os.environ["RPC_URL"], body, {"content-type": "application/json"})
            answer = json.load(urllib.request.urlopen(request, timeout=30))
            if "result" in answer:
                return answer["result"]
        except Exception:  # noqa: BLE001 - any failure is retried; the text may hold the key
            pass
        time.sleep(2)
    raise SystemExit("FAIL the RPC did not answer; nothing was compared")


def swaps_in(transaction, program):
    """How many swap events the program itself wrote, read from the transaction's log."""
    stack, found = [], 0
    for line in (transaction.get("meta") or {}).get("logMessages") or []:
        if line.startswith("Program data: "):
            try:
                data = base64.b64decode(line[14:])
            except Exception:  # noqa: BLE001
                data = b""
            if stack and stack[-1] == program and data[:8] == SWAP_EVENT:
                found += 1
        elif line.startswith("Program ") and " invoke [" in line:
            stack.append(line.split()[1])
        elif line.startswith("Program ") and (line.endswith(" success") or " failed" in line):
            if stack:
                stack.pop()
    return found


def missed(program, successful, stored, ranges):
    """Successful signatures in the ranges with no stored row, each fetched: those holding a swap of the program."""
    absent = [s for s, slot in successful.items() if s not in stored and any(lo <= slot <= hi for lo, hi in ranges)]
    misses = unread = 0
    for signature in absent:
        transaction = rpc("getTransaction", [signature, {"encoding": "json", "maxSupportedTransactionVersion": 1, "commitment": "finalized"}])
        time.sleep(0.15)
        if not transaction:
            unread += 1
        elif swaps_in(transaction, program):
            misses += 1
            print("     missed:", signature)
    return len(absent), misses, unread


def main():
    network, rows_path, stats_path, cursor_at_stop = sys.argv[1], sys.argv[2], sys.argv[3], int(sys.argv[4])
    program = PROGRAM[network]
    rows = json.load(open(rows_path))
    stats = json.load(open(stats_path))
    failed = []

    def check(ok, text):
        print(("PASS " if ok else "FAIL ") + text)
        if not ok:
            failed.append(text)

    if not rows:
        check(False, "no rows were stored, so nothing was reproduced. Devnet is quiet: try a longer RUN_SECONDS")
        raise SystemExit(1)
    lo, hi = min(r["slot"] for r in rows), max(r["slot"] for r in rows)
    live = [r for r in rows if not r["backfilled"]]
    back = [r for r in rows if r["backfilled"]]
    stored = {r["signature"] for r in rows}
    print(f"     {len(rows)} rows stored in slots {lo} to {hi}: {len(live)} live, {len(back)} backfilled")

    # S1: within the latency target.
    latency = stats["latency"]
    check(latency["rows"] > 0 and latency["within_target"] == latency["rows"],
          f"S1 latency: {latency['within_target']} of {latency['rows']} live rows within {latency['target_ms'] / 1000:.0f}s of their block; "
          f"half within {(latency['p50_ms'] or 0) / 1000:.1f}s, slowest {(latency['max_ms'] or 0) / 1000:.1f}s")

    identities = [(r["signature"], r["ix_index"], r["inner_index"]) for r in rows]
    check(len(identities) == len(set(identities)), f"S2 no row twice: {len(identities)} rows, {len(set(identities))} distinct identities")

    # The chain's own list, newest first, back to the first stored slot.
    listed, before = [], None
    while True:
        options = {"limit": 1000, "commitment": "finalized"}
        if before:
            options["before"] = before
        page = rpc("getSignaturesForAddress", [program, options])
        if not page:
            break
        listed += page
        before = page[-1]["signature"]
        if page[-1]["slot"] < lo:
            break
        time.sleep(0.3)
    successful = {s["signature"]: s["slot"] for s in listed if s["err"] is None and lo <= s["slot"] <= hi}
    print(f"     the chain lists {len(successful)} successful signatures naming the program in those slots")
    check(all(s in successful for s in stored), f"nothing stored that the chain does not list: {len(stored - set(successful))} such")

    gaps = stats["gaps"]
    if network == "devnet":
        # Everything between the first and last stored slot must be there: the stop was replayed.
        absent, misses, unread = missed(program, successful, stored, [(lo, hi)])
        check(misses == 0 and unread == 0, f"S1 nothing missed: {absent} listed signatures have no row; each was read, {misses} hold a swap of the program, {unread} could not be read")
        down = [r for r in back if r["slot"] > cursor_at_stop]
        check(not gaps, f"S2 the stop was replayed in full: {len(gaps)} gaps recorded")
        print(f"     S2 rows from while it was down (after slot {cursor_at_stop}), marked backfilled: {len(down)}"
              + ("" if down else ". The program had no swap in those slots; a longer DOWN_SECONDS would show one"))
    else:
        check(len(gaps) >= 1, "S2 the stop is recorded as a gap: " + "; ".join(f"slots {g['from_slot']} to {g['to_slot']}" for g in gaps))
        check(not back, f"S2 no row is claimed for the gap: {len(back)} rows marked backfilled")
        # Compare only where a connection was open: outside the gaps, and not at the edges.
        cuts = sorted((g["from_slot"], g["to_slot"]) for g in gaps)
        ranges, start = [], lo + EDGE
        for gap_from, gap_to in cuts:
            if gap_from - EDGE > start:
                ranges.append((start, gap_from - EDGE))
            start = max(start, gap_to + EDGE)
        if hi - EDGE > start:
            ranges.append((start, hi - EDGE))
        absent, misses, unread = missed(program, successful, stored, ranges)
        spans = ", ".join(f"{a} to {b}" for a, b in ranges)
        check(misses == 0 and unread == 0 and bool(ranges), f"S1 nothing missed while connected (slots {spans}): {absent} listed signatures have no row; each was read, {misses} hold a swap of the program, {unread} could not be read")

    skipped = {name: n for name, n in stats["counters"].items() if name.startswith("skipped_")}
    print("     counted and skipped: " + (", ".join(f"{name[8:].replace('_', ' ')} {n}" for name, n in sorted(skipped.items())) or "nothing"))
    print("== " + ("every check held" if not failed else f"{len(failed)} check(s) failed"))
    raise SystemExit(1 if failed else 0)


if __name__ == "__main__":
    main()
