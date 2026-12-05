/**
 * Versioned SQLite schema for DriveDO. Each entry is applied exactly once, in order.
 * Version N is `migrations[N - 1]`; applied versions are recorded in `_migrations`.
 * Never edit a shipped entry: append a new one instead.
 */
export const migrations: string[] = [
  // v1: meta, folders, files, tags, references and open multipart uploads.
  `
  -- driveId and trashRetentionDays, written by init().
  CREATE TABLE meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
  );

  -- parent_id NULL is the root. trashed_via is the id of the folder whose trashing took this row along (NULL when trashed directly).
  CREATE TABLE folders (
    id TEXT PRIMARY KEY,
    parent_id TEXT,
    name TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    created_by TEXT NOT NULL,
    trashed_at INTEGER,
    trashed_by TEXT,
    trashed_via TEXT
  );
  CREATE UNIQUE INDEX folders_name ON folders (COALESCE(parent_id, ''), name) WHERE trashed_at IS NULL;
  CREATE INDEX folders_parent ON folders (parent_id);

  CREATE TABLE files (
    id TEXT PRIMARY KEY,
    folder_id TEXT,
    name TEXT NOT NULL,
    mime TEXT NOT NULL,
    size INTEGER NOT NULL,
    r2_key TEXT NOT NULL,
    has_thumb INTEGER NOT NULL DEFAULT 0,
    width INTEGER,
    height INTEGER,
    duration_ms INTEGER,
    public INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    created_by TEXT NOT NULL,
    updated_at INTEGER NOT NULL,
    trashed_at INTEGER,
    trashed_by TEXT,
    trashed_via TEXT,
    upload_state TEXT NOT NULL DEFAULT 'pending' CHECK (upload_state IN ('pending', 'ready'))
  );
  CREATE UNIQUE INDEX files_name ON files (COALESCE(folder_id, ''), name) WHERE trashed_at IS NULL;
  CREATE INDEX files_folder ON files (folder_id);

  CREATE TABLE file_tags (
    file_id TEXT NOT NULL,
    tag_id TEXT NOT NULL,
    PRIMARY KEY (file_id, tag_id)
  );
  CREATE INDEX file_tags_tag ON file_tags (tag_id);

  CREATE TABLE refs (
    file_id TEXT NOT NULL,
    source_kind TEXT NOT NULL,
    source_id TEXT NOT NULL,
    source_title TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (file_id, source_kind, source_id)
  );

  -- Open R2 multipart uploads. parts_json holds [{n, etag}] for the parts received so far.
  CREATE TABLE uploads (
    file_id TEXT PRIMARY KEY,
    r2_upload_id TEXT NOT NULL,
    part_bytes INTEGER NOT NULL,
    total_parts INTEGER NOT NULL,
    parts_json TEXT NOT NULL DEFAULT '[]',
    created_at INTEGER NOT NULL
  );
  `,
];
