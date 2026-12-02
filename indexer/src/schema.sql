-- Applied at every start; every statement is safe to repeat.
-- The lock makes two starts at once take turns: CREATE ... IF NOT EXISTS alone can still collide.
BEGIN;
SELECT pg_advisory_xact_lock(5005002);

CREATE TABLE IF NOT EXISTS events (
    id          BIGSERIAL PRIMARY KEY,
    network     TEXT        NOT NULL,
    source      TEXT        NOT NULL,
    program     TEXT        NOT NULL,
    kind        TEXT        NOT NULL CHECK (kind IN ('swap', 'pool_created')),
    pool        TEXT        NOT NULL,
    mint_a      TEXT        NOT NULL,
    mint_b      TEXT        NOT NULL,
    amount_a    NUMERIC(20, 0) NOT NULL,
    amount_b    NUMERIC(20, 0) NOT NULL,
    signature   TEXT        NOT NULL,
    slot        BIGINT      NOT NULL,
    ix_index    INTEGER     NOT NULL,
    inner_index INTEGER     NOT NULL,
    -- True when the row arrived by replay after a reconnect, not live.
    backfilled  BOOLEAN     NOT NULL,
    received_at TIMESTAMPTZ NOT NULL,
    stored_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
    -- A replay resends slots already stored. This is what keeps a row from being stored twice.
    UNIQUE (signature, ix_index, inner_index)
);
CREATE INDEX IF NOT EXISTS events_slot ON events (slot);

-- The last slot the source reported confirmed. A reconnect replays from a little before it.
CREATE TABLE IF NOT EXISTS cursors (
    network TEXT   NOT NULL,
    source  TEXT   NOT NULL,
    program TEXT   NOT NULL,
    slot    BIGINT NOT NULL,
    PRIMARY KEY (network, source, program)
);

-- Slots the source could no longer replay. Stated, not hidden.
CREATE TABLE IF NOT EXISTS gaps (
    id          BIGSERIAL PRIMARY KEY,
    network     TEXT        NOT NULL,
    source      TEXT        NOT NULL,
    program     TEXT        NOT NULL,
    from_slot   BIGINT      NOT NULL,
    to_slot     BIGINT      NOT NULL,
    reason      TEXT        NOT NULL,
    recorded_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- When each block was produced, to the second, for the latency figure.
CREATE TABLE IF NOT EXISTS block_times (
    network    TEXT        NOT NULL,
    slot       BIGINT      NOT NULL,
    block_time TIMESTAMPTZ NOT NULL,
    PRIMARY KEY (network, slot)
);

CREATE TABLE IF NOT EXISTS counters (
    network TEXT   NOT NULL,
    source  TEXT   NOT NULL,
    program TEXT   NOT NULL,
    name    TEXT   NOT NULL,
    n       BIGINT NOT NULL,
    PRIMARY KEY (network, source, program, name)
);

COMMIT;
