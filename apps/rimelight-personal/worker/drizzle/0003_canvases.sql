-- Canvases (Space CV.1 and CV-V, decisions 0045 and 0046), ported to Personal: one owner per install, so there are no
-- projects and no shares. Timestamps are epoch milliseconds. Asset bytes live in the PERSONAL_BLOB bucket under
-- space/canvases/{canvas_id}/assets/{sha256}.{ext} and space/canvases/{canvas_id}/thumbs/{sha256}-{px}.webp.
-- Deleting a canvas removes its rows here (items and assets cascade); the route removes its R2 objects.

CREATE TABLE canvases (
	id TEXT PRIMARY KEY NOT NULL,
	title TEXT NOT NULL DEFAULT 'Untitled canvas' CHECK (length(trim(title)) > 0),
	owner_id TEXT NOT NULL,
	created_by TEXT NOT NULL,
	seq INTEGER NOT NULL DEFAULT 0 CHECK (seq >= 0),
	created_at INTEGER NOT NULL,
	updated_at INTEGER NOT NULL,
	archived_at INTEGER
);
--> statement-breakpoint
CREATE INDEX canvases_owner_updated_idx ON canvases (owner_id, updated_at);
--> statement-breakpoint
CREATE TABLE canvas_items (
	canvas_id TEXT NOT NULL REFERENCES canvases (id) ON DELETE CASCADE,
	id TEXT NOT NULL,
	kind TEXT NOT NULL CHECK (kind IN ('Image', 'Text', 'Shape', 'Stroke', 'Frame', 'Video')),
	z TEXT NOT NULL,
	version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
	props TEXT NOT NULL DEFAULT '{}',
	deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0, 1)),
	created_by TEXT NOT NULL,
	created_at INTEGER NOT NULL,
	updated_by TEXT NOT NULL,
	updated_at INTEGER NOT NULL,
	PRIMARY KEY (canvas_id, id)
);
--> statement-breakpoint
CREATE INDEX canvas_items_live_idx ON canvas_items (canvas_id, z) WHERE deleted = 0;
--> statement-breakpoint
CREATE TABLE canvas_assets (
	id TEXT PRIMARY KEY NOT NULL,
	canvas_id TEXT NOT NULL REFERENCES canvases (id) ON DELETE CASCADE,
	sha256 TEXT NOT NULL CHECK (length(sha256) = 64),
	media TEXT NOT NULL DEFAULT 'Image' CHECK (media IN ('Image', 'Video')),
	mime TEXT NOT NULL,
	bytes INTEGER NOT NULL CHECK (bytes > 0),
	width INTEGER NOT NULL CHECK (width > 0),
	height INTEGER NOT NULL CHECK (height > 0),
	frame_count INTEGER NOT NULL DEFAULT 1 CHECK (frame_count >= 1),
	file_name TEXT NOT NULL DEFAULT '',
	source_url TEXT NOT NULL DEFAULT '',
	object_key TEXT NOT NULL,
	thumb_keys TEXT NOT NULL DEFAULT '{}',
	duration_ms INTEGER CHECK (duration_ms IS NULL OR duration_ms > 0),
	has_audio INTEGER NOT NULL DEFAULT 0 CHECK (has_audio IN (0, 1)),
	created_by TEXT NOT NULL,
	created_at INTEGER NOT NULL,
	CONSTRAINT canvas_assets_unique_hash UNIQUE (canvas_id, sha256),
	CONSTRAINT canvas_assets_mime_check CHECK (
		(media = 'Image' AND mime IN ('image/png', 'image/jpeg', 'image/webp', 'image/gif'))
		OR (media = 'Video' AND mime IN ('video/mp4', 'video/quicktime', 'video/webm', 'video/x-matroska'))
	),
	CONSTRAINT canvas_assets_bytes_check CHECK (
		bytes <= CASE WHEN media = 'Video' THEN 524288000 ELSE 52428800 END
	),
	CONSTRAINT canvas_assets_duration_check CHECK ((media = 'Video') = (duration_ms IS NOT NULL))
);
