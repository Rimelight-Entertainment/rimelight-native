-- The drive's D1 tables (Space's drive, ported to Personal; see packages/drive). Files and folders live in the DriveDO
-- and their bytes in R2, so only the roles, tags and audit log are here. Timestamps are epoch milliseconds.
-- The owner's built-in role and assignment are seeded by the app at the first drive request, not here.

CREATE TABLE roles (
	id TEXT PRIMARY KEY NOT NULL,
	name TEXT NOT NULL,
	permissions TEXT NOT NULL,
	built_in INTEGER NOT NULL DEFAULT 0 CHECK (built_in IN (0, 1))
);
--> statement-breakpoint
CREATE TABLE role_assignments (
	user_id TEXT NOT NULL,
	scope TEXT NOT NULL,
	role_id TEXT NOT NULL REFERENCES roles (id) ON DELETE CASCADE,
	PRIMARY KEY (user_id, scope, role_id)
);
--> statement-breakpoint
CREATE TABLE drive_tags (
	id TEXT PRIMARY KEY NOT NULL,
	name TEXT NOT NULL,
	color TEXT NOT NULL,
	sort INTEGER NOT NULL DEFAULT 0
);
--> statement-breakpoint
CREATE UNIQUE INDEX drive_tags_name_unique ON drive_tags (name);
--> statement-breakpoint
CREATE TABLE audit_events (
	id TEXT PRIMARY KEY NOT NULL,
	at INTEGER NOT NULL,
	actor_id TEXT,
	area TEXT NOT NULL,
	action TEXT NOT NULL,
	target_kind TEXT NOT NULL,
	target_id TEXT NOT NULL,
	scope TEXT,
	detail TEXT NOT NULL DEFAULT '{}'
);
--> statement-breakpoint
CREATE INDEX audit_events_area_at_idx ON audit_events (area, at);
