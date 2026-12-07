-- The tamper-evident audit log (packages/audit). Every event links to the one before it by a hash chain: `seq` orders
-- the chain, `prev_hash` is the previous event's `hash`, and `hash` covers this row. Rows written before the chain have
-- no hash; the chain treats a NULL hash as the genesis value (64 zeros), and their seq follows (at, id) order.
-- The table is append-only: updates are refused, and deletes only run inside a purge (audit_control = 'on').
-- Timestamps are epoch milliseconds.

ALTER TABLE audit_events ADD COLUMN seq INTEGER;
--> statement-breakpoint
ALTER TABLE audit_events ADD COLUMN prev_hash TEXT;
--> statement-breakpoint
ALTER TABLE audit_events ADD COLUMN hash TEXT;
--> statement-breakpoint
ALTER TABLE audit_events ADD COLUMN ip TEXT;
--> statement-breakpoint
ALTER TABLE audit_events ADD COLUMN user_agent TEXT;
--> statement-breakpoint
ALTER TABLE audit_events ADD COLUMN request_id TEXT;
--> statement-breakpoint
WITH ranked AS (
	SELECT id, ROW_NUMBER() OVER (ORDER BY at, id) AS rn FROM audit_events
)
UPDATE audit_events SET seq = (SELECT rn FROM ranked WHERE ranked.id = audit_events.id);
--> statement-breakpoint
CREATE UNIQUE INDEX audit_events_seq_unique ON audit_events (seq);
--> statement-breakpoint
CREATE INDEX audit_events_actor_at_idx ON audit_events (actor_id, at);
--> statement-breakpoint
CREATE INDEX audit_events_target_at_idx ON audit_events (target_kind, target_id, at);
--> statement-breakpoint
CREATE INDEX audit_events_at_id_idx ON audit_events (at, id);
--> statement-breakpoint
CREATE TABLE audit_control (
	key TEXT PRIMARY KEY NOT NULL,
	value TEXT
);
--> statement-breakpoint
INSERT INTO audit_control (key, value) VALUES ('purge', 'off');
--> statement-breakpoint
CREATE TABLE audit_settings (
	id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
	value TEXT NOT NULL,
	updated_at INTEGER
);
--> statement-breakpoint
CREATE TRIGGER audit_events_no_update BEFORE UPDATE ON audit_events
BEGIN
	SELECT RAISE(ABORT, 'audit_events is append-only');
END;
--> statement-breakpoint
CREATE TRIGGER audit_events_no_delete BEFORE DELETE ON audit_events
WHEN (SELECT value FROM audit_control WHERE key = 'purge') IS NOT 'on'
BEGIN
	SELECT RAISE(ABORT, 'audit_events is append-only');
END;
