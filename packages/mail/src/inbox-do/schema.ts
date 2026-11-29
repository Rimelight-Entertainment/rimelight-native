/**
 * Versioned SQLite schema for InboxDO. Each entry is applied exactly once, in order.
 * Version N is `migrations[N - 1]`; applied versions are recorded in `_migrations`.
 * Never edit a shipped entry: append a new one instead.
 */
export const migrations: string[] = [
  // v1: core tables, FTS index and sync triggers.
  `
  CREATE TABLE messages (
    seq INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    inbox_id TEXT NOT NULL,
    thread_id TEXT NOT NULL,
    message_id TEXT NOT NULL,
    in_reply_to TEXT,
    references_json TEXT NOT NULL DEFAULT '[]',
    from_json TEXT NOT NULL,
    to_json TEXT NOT NULL DEFAULT '[]',
    cc_json TEXT NOT NULL DEFAULT '[]',
    bcc_json TEXT NOT NULL DEFAULT '[]',
    reply_to_json TEXT,
    subject TEXT NOT NULL DEFAULT '',
    snippet TEXT NOT NULL DEFAULT '',
    text_body TEXT,
    html_body TEXT,
    date INTEGER NOT NULL,
    received_at INTEGER NOT NULL,
    folder TEXT NOT NULL,
    labels_json TEXT NOT NULL DEFAULT '[]',
    read INTEGER NOT NULL DEFAULT 0,
    starred INTEGER NOT NULL DEFAULT 0,
    attachments_json TEXT NOT NULL DEFAULT '[]',
    raw_r2_key TEXT NOT NULL,
    auth_json TEXT,
    spam_reason TEXT,
    calendar INTEGER,
    delivered_to_json TEXT,
    from_text TEXT NOT NULL DEFAULT '',
    to_text TEXT NOT NULL DEFAULT '',
    body TEXT NOT NULL DEFAULT '',
    -- Parse state of inbound mail: 'pending' or 'failed' while parsing, NULL once parsed or for sent mail.
    processing TEXT,
    parse_attempts INTEGER NOT NULL DEFAULT 0,
    parse_next_at INTEGER,
    parse_error TEXT,
    -- Dedupe key of an inbound delivery: 'mid:<Message-ID>', or a header digest when there is no Message-ID.
    delivery_key TEXT,
    -- User keys to notify about this message, read from MailHost.watchers when it arrived.
    watcher_keys_json TEXT NOT NULL DEFAULT '[]',
    -- Attachment blob keys planned by the current parse attempt, released if the message is deleted.
    pending_blobs_json TEXT NOT NULL DEFAULT '[]',
    -- 1 until the "changed" event for a parse is sent.
    changed_pending INTEGER NOT NULL DEFAULT 0,
    -- 1 once the one-time "message" notification has been claimed.
    notified INTEGER NOT NULL DEFAULT 0
  );
  CREATE INDEX messages_thread ON messages(thread_id, date);
  CREATE INDEX messages_folder ON messages(folder, date);
  CREATE INDEX messages_message_id ON messages(message_id);
  CREATE INDEX messages_parse ON messages(processing, parse_next_at);
  CREATE INDEX messages_delivery ON messages(delivery_key);

  -- Blob written for an inbound delivery before its placeholder exists. A retry of the same delivery,
  -- or a sweep, deletes what is left over. Removed once the placeholder references the blob.
  CREATE TABLE blob_intents (
    r2_key TEXT PRIMARY KEY,
    delivery_key TEXT NOT NULL,
    created_at INTEGER NOT NULL
  );
  CREATE INDEX blob_intents_delivery ON blob_intents(delivery_key);

  CREATE TABLE threads (
    thread_id TEXT PRIMARY KEY,
    subject_norm TEXT NOT NULL,
    last_date INTEGER NOT NULL,
    count INTEGER NOT NULL DEFAULT 0
  );

  CREATE TABLE labels (
    name TEXT PRIMARY KEY,
    color TEXT NOT NULL
  );

  CREATE TABLE drafts (
    id TEXT PRIMARY KEY,
    inbox_id TEXT NOT NULL,
    from_json TEXT NOT NULL,
    to_json TEXT NOT NULL DEFAULT '[]',
    cc_json TEXT NOT NULL DEFAULT '[]',
    bcc_json TEXT NOT NULL DEFAULT '[]',
    subject TEXT NOT NULL DEFAULT '',
    html_body TEXT NOT NULL DEFAULT '',
    text_body TEXT NOT NULL DEFAULT '',
    in_reply_to TEXT,
    references_json TEXT NOT NULL DEFAULT '[]',
    attachments_json TEXT NOT NULL DEFAULT '[]',
    scheduled_at INTEGER,
    updated_at INTEGER NOT NULL,
    send_attempts INTEGER NOT NULL DEFAULT 0,
    send_error TEXT,
    lease_token TEXT,
    lease_until INTEGER,
    delivered_json TEXT NOT NULL DEFAULT '[]',
    send_message_id TEXT,
    -- Rate-limited sends: the cron skips the draft until next_attempt_at. Attempts are not counted.
    next_attempt_at INTEGER,
    rate_limit_hits INTEGER NOT NULL DEFAULT 0,
    rate_limited_since INTEGER
  );
  CREATE INDEX drafts_scheduled ON drafts(scheduled_at);

  -- Blobs uploaded through POST /attachments that no draft or message references yet.
  CREATE TABLE uploads (
    r2_key TEXT PRIMARY KEY,
    created_at INTEGER NOT NULL
  );

  -- Contacts per inbox. Suggestions (saved = 0) come from delivered sends only, never from received mail.
  CREATE TABLE contacts (
    address TEXT PRIMARY KEY,
    name TEXT,
    saved INTEGER NOT NULL DEFAULT 0,
    last_used INTEGER NOT NULL DEFAULT 0,
    use_count INTEGER NOT NULL DEFAULT 0
  );

  -- The last RSVP sent from this inbox for each invite (UID and RECURRENCE-ID).
  CREATE TABLE rsvps (
    uid TEXT NOT NULL,
    recurrence_key TEXT NOT NULL,
    status TEXT NOT NULL,
    attendee TEXT NOT NULL,
    sent_at INTEGER NOT NULL,
    PRIMARY KEY (uid, recurrence_key)
  );

  CREATE TABLE signature (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    html TEXT NOT NULL,
    text TEXT NOT NULL
  );

  CREATE TABLE blocklist (
    pattern TEXT PRIMARY KEY
  );

  CREATE VIRTUAL TABLE messages_fts USING fts5(subject, from_text, to_text, body);

  CREATE TRIGGER messages_fts_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts(rowid, subject, from_text, to_text, body)
    VALUES (new.seq, new.subject, new.from_text, new.to_text, new.body);
  END;
  CREATE TRIGGER messages_fts_au AFTER UPDATE ON messages BEGIN
    DELETE FROM messages_fts WHERE rowid = old.seq;
    INSERT INTO messages_fts(rowid, subject, from_text, to_text, body)
    VALUES (new.seq, new.subject, new.from_text, new.to_text, new.body);
  END;
  CREATE TRIGGER messages_fts_ad AFTER DELETE ON messages BEGIN
    DELETE FROM messages_fts WHERE rowid = old.seq;
  END;
  `,
];
