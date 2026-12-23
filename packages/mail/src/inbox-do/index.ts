import { DurableObject } from "cloudflare:workers";
import type {
  Address,
  AttachmentMeta,
  AuthVerdict,
  Draft,
  DraftClaim,
  InboxId,
  MailEnv,
  Signature,
  StoredMessage,
  SystemFolder,
  ThreadSummary,
} from "../types.ts";
import {
  MAX_SEND_ATTEMPTS,
  RATE_LIMIT_BASE_BACKOFF_MS,
  RATE_LIMIT_MAX_AGE_MS,
  RATE_LIMIT_MAX_BACKOFF_MS,
} from "../types.ts";
import { migrations } from "./schema.ts";
import { normalizeSubject, pickThreadId } from "./threading.ts";

type Row = Record<string, SqlStorageValue>;

/** A scheduled draft that could not be sent is tried again after this long. */
const SEND_RETRY_MS = 5 * 60_000;

/** Apply pending migrations in order. Each migration and its version record commit together. */
function applyMigrations(storage: DurableObjectStorage): void {
  const sql = storage.sql;
  sql.exec(`CREATE TABLE IF NOT EXISTS _migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL)`);
  const current = sql.exec<{ v: number | null }>(`SELECT MAX(version) AS v FROM _migrations`).toArray()[0];
  const applied = current?.v ?? 0;
  migrations.forEach((statement, index) => {
    const version = index + 1;
    if (version <= applied) return;
    storage.transactionSync(() => {
      sql.exec(statement);
      sql.exec(`INSERT INTO _migrations (version, applied_at) VALUES (?, ?)`, version, Date.now());
    });
  });
}

const toJson = (value: unknown): string => JSON.stringify(value);

function parseJson<T>(value: SqlStorageValue | undefined, fallback: T): T {
  return typeof value === "string" ? (JSON.parse(value) as T) : fallback;
}

function addressText(list: Address[]): string {
  return list.map((a) => `${a.name ?? ""} ${a.address}`).join(" ");
}

function searchBody(msg: StoredMessage): string {
  return msg.textBody ?? (msg.htmlBody ?? "").replace(/<[^>]+>/g, " ");
}

function normalizePattern(pattern: string): string {
  return pattern.trim().toLowerCase();
}

function toMessage(r: Row): StoredMessage {
  return {
    id: r["id"] as string,
    inboxId: r["inbox_id"] as string,
    threadId: r["thread_id"] as string,
    messageId: r["message_id"] as string,
    inReplyTo: (r["in_reply_to"] as string | null) ?? undefined,
    references: parseJson<string[]>(r["references_json"], []),
    from: parseJson<Address>(r["from_json"], { address: "" }),
    to: parseJson<Address[]>(r["to_json"], []),
    cc: parseJson<Address[]>(r["cc_json"], []),
    bcc: parseJson<Address[]>(r["bcc_json"], []),
    replyTo: r["reply_to_json"] === null ? undefined : parseJson<Address[]>(r["reply_to_json"], []),
    subject: r["subject"] as string,
    snippet: r["snippet"] as string,
    textBody: (r["text_body"] as string | null) ?? undefined,
    htmlBody: (r["html_body"] as string | null) ?? undefined,
    date: r["date"] as number,
    receivedAt: r["received_at"] as number,
    folder: r["folder"] as SystemFolder,
    labels: parseJson<string[]>(r["labels_json"], []),
    read: r["read"] === 1,
    starred: r["starred"] === 1,
    attachments: parseJson<AttachmentMeta[]>(r["attachments_json"], []),
    rawR2Key: r["raw_r2_key"] as string,
    auth: r["auth_json"] === null ? undefined : parseJson<AuthVerdict>(r["auth_json"], { spf: "none", dkim: "none", dmarc: "none" }),
    spamReason: (r["spam_reason"] as string | null) ?? undefined,
    calendar: r["calendar"] === null ? undefined : r["calendar"] === 1,
    deliveredTo: r["delivered_to_json"] === null ? undefined : parseJson<string[]>(r["delivered_to_json"], []),
  };
}

/** Column values for an INSERT into messages. Derived search columns are computed here. */
function fromMessage(m: StoredMessage): Row {
  return {
    id: m.id,
    inbox_id: m.inboxId,
    thread_id: m.threadId,
    message_id: m.messageId,
    in_reply_to: m.inReplyTo ?? null,
    references_json: toJson(m.references),
    from_json: toJson(m.from),
    to_json: toJson(m.to),
    cc_json: toJson(m.cc),
    bcc_json: toJson(m.bcc),
    reply_to_json: m.replyTo ? toJson(m.replyTo) : null,
    subject: m.subject,
    snippet: m.snippet,
    text_body: m.textBody ?? null,
    html_body: m.htmlBody ?? null,
    date: m.date,
    received_at: m.receivedAt,
    folder: m.folder,
    labels_json: toJson(m.labels),
    read: m.read ? 1 : 0,
    starred: m.starred ? 1 : 0,
    attachments_json: toJson(m.attachments),
    raw_r2_key: m.rawR2Key,
    auth_json: m.auth ? toJson(m.auth) : null,
    spam_reason: m.spamReason ?? null,
    calendar: m.calendar === undefined ? null : m.calendar ? 1 : 0,
    delivered_to_json: m.deliveredTo ? toJson(m.deliveredTo) : null,
    from_text: addressText([m.from]),
    to_text: addressText(m.to),
    body: searchBody(m),
  };
}

function toDraft(r: Row): Draft {
  return {
    id: r["id"] as string,
    inboxId: r["inbox_id"] as string,
    authorId: (r["author_id"] as string | null) ?? null,
    from: JSON.parse(r["from_json"] as string) as Address,
    to: parseJson<Address[]>(r["to_json"], []),
    cc: parseJson<Address[]>(r["cc_json"], []),
    bcc: parseJson<Address[]>(r["bcc_json"], []),
    subject: r["subject"] as string,
    htmlBody: r["html_body"] as string,
    textBody: r["text_body"] as string,
    inReplyTo: (r["in_reply_to"] as string | null) ?? undefined,
    references: parseJson<string[]>(r["references_json"], []),
    attachments: parseJson<AttachmentMeta[]>(r["attachments_json"], []),
    scheduledAt: (r["scheduled_at"] as number | null) ?? undefined,
    updatedAt: r["updated_at"] as number,
    sendError: (r["send_error"] as string | null) ?? undefined,
  };
}

/** Attachment blob keys referenced by a JSON attachments list. */
function keysOf(attachmentsJson: string): string[] {
  return parseJson<AttachmentMeta[]>(attachmentsJson, []).map((a) => a.r2Key);
}

/**
 * One inbox. A scheduled draft is sent by the object's alarm, set for the draft's time, so nothing polls. Each app
 * exports a subclass named `InboxDO` that sends with its own MailHost.
 */
export abstract class InboxDO extends DurableObject<MailEnv> {
  private readonly sql: SqlStorage;
  constructor(ctx: DurableObjectState, env: MailEnv) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    void ctx.blockConcurrencyWhile(async () => {
      applyMigrations(ctx.storage);
      // A draft scheduled before this object set alarms gets its alarm the first time the object wakes.
      if ((await ctx.storage.getAlarm()) === null) this.armScheduled(0);
    });
  }

  /** Sends this inbox's due drafts: `runScheduled(env, host, [inboxId], now)`. */
  protected abstract sendDueDrafts(inboxId: InboxId, now: number): Promise<void>;

  override async alarm(): Promise<void> {
    const now = Date.now();
    const [first] = this.dueScheduled(now);
    if (first) await this.sendDueDrafts(first.inboxId, now);
    // What is still due (sending is off, or the send failed) waits, so the alarm does not spin.
    this.armScheduled(SEND_RETRY_MS);
  }

  /** Sets the alarm for the next scheduled draft, at least `minDelayMs` from now. */
  private armScheduled(minDelayMs: number): void {
    const next = this.all<{ at: number | null }>(
      `SELECT MIN(MAX(scheduled_at, COALESCE(next_attempt_at, 0), COALESCE(lease_until, 0))) AS at FROM drafts
       WHERE scheduled_at IS NOT NULL AND send_attempts < ?`,
      MAX_SEND_ATTEMPTS,
    )[0]?.at;
    if (next === null || next === undefined) return;
    void this.ctx.storage.setAlarm(Math.max(next, Date.now() + minDelayMs));
  }

  private all<T extends Row = Row>(query: string, ...args: SqlStorageValue[]): T[] {
    return this.sql.exec<T>(query, ...args).toArray();
  }

  private isBlocked(address: string): boolean {
    const addr = address.trim().toLowerCase();
    const at = addr.indexOf("@");
    const domain = at === -1 ? "" : addr.slice(at);
    return this.all<{ pattern: string }>(`SELECT pattern FROM blocklist WHERE pattern = ? OR pattern = ?`, addr, domain).length > 0;
  }

  private touchThread(threadId: string, subject: string, date: number): void {
    this.sql.exec(
      `INSERT INTO threads (thread_id, subject_norm, last_date, count) VALUES (?, ?, ?, 1)
       ON CONFLICT(thread_id) DO UPDATE SET count = count + 1, last_date = MAX(last_date, excluded.last_date)`,
      threadId,
      normalizeSubject(subject),
      date,
    );
  }

  /** Recompute a thread's count and last date from its messages, or remove it when empty. */
  private refreshThread(threadId: string): void {
    const stats = this.all<{ count: number; last: number | null }>(
      `SELECT COUNT(*) AS count, MAX(date) AS last FROM messages WHERE thread_id = ?`,
      threadId,
    )[0];
    if (!stats || stats.count === 0) {
      this.sql.exec(`DELETE FROM threads WHERE thread_id = ?`, threadId);
      return;
    }
    this.sql.exec(`UPDATE threads SET count = ?, last_date = ? WHERE thread_id = ?`, stats.count, stats.last, threadId);
  }

  private summary(threadId: string): ThreadSummary {
    const msgs = this.all(`SELECT * FROM messages WHERE thread_id = ? ORDER BY date DESC`, threadId).map(toMessage);
    const latest = msgs[0];
    if (!latest) throw new Error("thread has no messages");
    const thread = this.all<{ subject_norm: string }>(`SELECT subject_norm FROM threads WHERE thread_id = ?`, threadId)[0];
    const participants = new Map<string, Address>();
    for (const m of msgs) {
      for (const a of [m.from, ...m.to]) {
        const key = a.address.toLowerCase();
        if (!participants.has(key)) participants.set(key, a);
      }
    }
    return {
      threadId,
      subject: thread?.subject_norm ?? latest.subject,
      participants: [...participants.values()],
      lastDate: latest.date,
      count: msgs.length,
      unread: msgs.filter((m) => !m.read).length,
      snippet: latest.snippet,
      folder: latest.folder,
      labels: latest.labels,
    };
  }

  /** Whether an inbound (non-sent) message with this Message-ID is already stored. Empty IDs never match. */
  hasMessageId(messageId: string): boolean {
    return messageId !== "" && this.inboundByMessageId(messageId) !== null;
  }

  private inboundByMessageId(messageId: string): StoredMessage | null {
    const row = this.all(`SELECT * FROM messages WHERE message_id = ? AND folder != 'sent' LIMIT 1`, messageId)[0];
    return row ? toMessage(row) : null;
  }

  /**
   * Store an inbound message, assigning its id and thread. Blocklisted senders go to spam.
   * A Message-ID already stored for this inbox is not stored again: the existing message is
   * returned with `duplicate: true`, so the caller can drop the blobs it just wrote.
   */
  storeInbound(input: Omit<StoredMessage, "threadId" | "id">): { message: StoredMessage; duplicate: boolean } {
    const existing = input.messageId === "" ? null : this.inboundByMessageId(input.messageId);
    if (existing) return { message: this.addDeliveredTo(existing.id, input.deliveredTo) ?? existing, duplicate: true };
    const msg: StoredMessage = this.isBlocked(input.from.address)
      ? { ...input, id: crypto.randomUUID(), threadId: "", folder: "spam", spamReason: "blocklist" }
      : { ...input, id: crypto.randomUUID(), threadId: "" };
    return { message: this.insertMessage(msg), duplicate: false };
  }

  /** Store an inbound message. See storeInbound; this returns only the message. */
  storeMessage(input: Omit<StoredMessage, "threadId" | "id">): StoredMessage {
    return this.storeInbound(input).message;
  }

  /** Adds envelope recipients to a stored message, without repeats. Returns the updated message. */
  private addDeliveredTo(id: string, addresses: string[] | undefined): StoredMessage | null {
    const row = this.all(`SELECT * FROM messages WHERE id = ?`, id)[0];
    if (!row) return null;
    const current = toMessage(row);
    const merged = [...new Set([...(current.deliveredTo ?? []), ...(addresses ?? [])])];
    this.sql.exec(`UPDATE messages SET delivered_to_json = ? WHERE id = ?`, toJson(merged), id);
    return { ...current, deliveredTo: merged };
  }

  /** Store a message the user sent. Forced into "sent" and read; the blocklist does not apply. */
  storeSent(msg: Omit<StoredMessage, "threadId" | "id">): StoredMessage {
    return this.insertMessage({ ...msg, id: crypto.randomUUID(), threadId: "", folder: "sent", read: true });
  }

  /** Assigns the thread, then inserts the message and updates its thread. */
  private insertMessage(msg: StoredMessage): StoredMessage {
    const threadId = pickThreadId(
      { inReplyTo: msg.inReplyTo, references: msg.references },
      (messageId) => this.all<{ thread_id: string }>(`SELECT thread_id FROM messages WHERE message_id = ? LIMIT 1`, messageId)[0]?.thread_id,
    );
    const stored: StoredMessage = { ...msg, threadId };

    this.ctx.storage.transactionSync(() => {
      this.touchThread(threadId, stored.subject, stored.date);
      const row = fromMessage(stored);
      const cols = Object.keys(row);
      this.sql.exec(
        `INSERT INTO messages (${cols.join(", ")}) VALUES (${cols.map(() => "?").join(", ")})`,
        ...Object.values(row),
      );
    });
    return stored;
  }

  /** One summary per thread, newest first. `before` pages on the thread's last date. */
  listThreads(opts: { folder?: SystemFolder | undefined; label?: string | undefined; limit: number; before?: number | undefined }): ThreadSummary[] {
    const where: string[] = [];
    const args: SqlStorageValue[] = [];
    if (opts.folder) {
      where.push("folder = ?");
      args.push(opts.folder);
    }
    if (opts.label) {
      where.push("EXISTS (SELECT 1 FROM json_each(messages.labels_json) WHERE value = ?)");
      args.push(opts.label);
    }
    const matching = where.length ? `SELECT thread_id FROM messages WHERE ${where.join(" AND ")}` : `SELECT thread_id FROM messages`;
    const heads = this.all<{ thread_id: string }>(
      `SELECT t.thread_id FROM threads t
       WHERE t.thread_id IN (${matching})
         AND (? IS NULL OR t.last_date < ?)
       ORDER BY t.last_date DESC
       LIMIT ?`,
      ...args,
      opts.before ?? null,
      opts.before ?? null,
      opts.limit,
    );
    return heads.map((h) => this.summary(h.thread_id));
  }

  getMessage(id: string): StoredMessage | null {
    const row = this.all(`SELECT * FROM messages WHERE id = ?`, id)[0];
    return row ? toMessage(row) : null;
  }

  /** All messages in a thread, oldest first. */
  getThread(threadId: string): StoredMessage[] {
    return this.all(`SELECT * FROM messages WHERE thread_id = ? ORDER BY date ASC`, threadId).map(toMessage);
  }

  /** Full-text search. Each whitespace-separated token is quoted, so FTS operators are not interpreted. */
  search(query: string, limit: number): StoredMessage[] {
    const tokens = query
      .split(/\s+/)
      .map((t) => t.replace(/"/g, ""))
      .filter((t) => t.length > 0)
      .map((t) => `"${t}"`);
    if (tokens.length === 0) return [];
    return this.all(
      `SELECT m.* FROM messages_fts
       JOIN messages m ON m.seq = messages_fts.rowid
       WHERE messages_fts MATCH ?
       ORDER BY messages_fts.rank
       LIMIT ?`,
      tokens.join(" "),
      limit,
    ).map(toMessage);
  }

  updateMessages(
    ids: string[],
    patch: { read?: boolean | undefined; starred?: boolean | undefined; folder?: SystemFolder | undefined; addLabels?: string[] | undefined; removeLabels?: string[] | undefined },
  ): void {
    this.ctx.storage.transactionSync(() => {
      for (const id of ids) {
        const sets: string[] = [];
        const args: SqlStorageValue[] = [];
        if (patch.read !== undefined) {
          sets.push("read = ?");
          args.push(patch.read ? 1 : 0);
        }
        if (patch.starred !== undefined) {
          sets.push("starred = ?");
          args.push(patch.starred ? 1 : 0);
        }
        if (patch.folder !== undefined) {
          sets.push("folder = ?");
          args.push(patch.folder);
        }
        if (patch.addLabels || patch.removeLabels) {
          const row = this.all<{ labels_json: string }>(`SELECT labels_json FROM messages WHERE id = ?`, id)[0];
          if (!row) continue;
          const labels = new Set(parseJson<string[]>(row["labels_json"], []));
          for (const l of patch.addLabels ?? []) labels.add(l);
          for (const l of patch.removeLabels ?? []) labels.delete(l);
          sets.push("labels_json = ?");
          args.push(toJson([...labels]));
        }
        if (sets.length === 0) continue;
        this.sql.exec(`UPDATE messages SET ${sets.join(", ")} WHERE id = ?`, ...args, id);
      }
    });
  }

  /**
   * Delete messages permanently. Returns the R2 keys (raw message and attachments) that nothing
   * else references any more. The caller deletes those blobs; shared blobs are kept.
   */
  deleteForever(ids: string[]): string[] {
    return this.ctx.storage.transactionSync(() => {
      const candidates: string[] = [];
      for (const id of ids) {
        const row = this.all<{ thread_id: string; raw_r2_key: string; attachments_json: string }>(
          `SELECT thread_id, raw_r2_key, attachments_json FROM messages WHERE id = ?`,
          id,
        )[0];
        if (!row) continue;
        // Blobs a parse run planned or wrote but has not yet attached are released too.
        candidates.push(row["raw_r2_key"], ...keysOf(row["attachments_json"]));
        this.sql.exec(`DELETE FROM messages WHERE id = ?`, id);
        this.refreshThread(row["thread_id"]);
      }
      return this.releaseKeys(candidates);
    });
  }

  /**
   * Of the given blob keys, drop the ones nothing references any more (from messages or drafts)
   * and return them for deletion. Upload records for those keys are removed too.
   */
  private releaseKeys(keys: string[]): string[] {
    const orphans: string[] = [];
    for (const key of new Set(keys)) {
      const inMessages = this.all(
        `SELECT 1 AS hit FROM messages WHERE raw_r2_key = ?
           OR EXISTS (SELECT 1 FROM json_each(messages.attachments_json) WHERE json_extract(value, '$.r2Key') = ?)
         LIMIT 1`,
        key,
        key,
      );
      const inDrafts = this.all(
        `SELECT 1 AS hit FROM drafts
           WHERE EXISTS (SELECT 1 FROM json_each(drafts.attachments_json) WHERE json_extract(value, '$.r2Key') = ?)
         LIMIT 1`,
        key,
      );
      if (inMessages.length > 0 || inDrafts.length > 0) continue;
      this.sql.exec(`DELETE FROM uploads WHERE r2_key = ?`, key);
      orphans.push(key);
    }
    return orphans;
  }

  /** Record a blob uploaded through the API. It is owned by this inbox until nothing references it. */
  registerUpload(meta: AttachmentMeta): void {
    this.sql.exec(`INSERT OR IGNORE INTO uploads (r2_key, created_at) VALUES (?, ?)`, meta.r2Key, Date.now());
  }

  /** Whether a blob key belongs to this inbox: an upload, or an attachment of a stored message or draft. */
  blobOwned(r2Key: string): boolean {
    const upload = this.all(`SELECT 1 AS hit FROM uploads WHERE r2_key = ?`, r2Key);
    if (upload.length > 0) return true;
    const message = this.all(
      `SELECT 1 AS hit FROM messages
         WHERE EXISTS (SELECT 1 FROM json_each(messages.attachments_json) WHERE json_extract(value, '$.r2Key') = ?)
       LIMIT 1`,
      r2Key,
    );
    if (message.length > 0) return true;
    const draft = this.all(
      `SELECT 1 AS hit FROM drafts
         WHERE EXISTS (SELECT 1 FROM json_each(drafts.attachments_json) WHERE json_extract(value, '$.r2Key') = ?)
       LIMIT 1`,
      r2Key,
    );
    return draft.length > 0;
  }

  saveDraft(d: Omit<Draft, "updatedAt">): Draft {
    const draft: Draft = { ...d, updatedAt: Date.now() };
    this.sql.exec(
      `INSERT INTO drafts (id, inbox_id, author_id, from_json, to_json, cc_json, bcc_json, subject, html_body, text_body,
                           in_reply_to, references_json, attachments_json, scheduled_at, updated_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
       ON CONFLICT(id) DO UPDATE SET
         inbox_id = excluded.inbox_id, author_id = excluded.author_id, from_json = excluded.from_json,
         to_json = excluded.to_json, cc_json = excluded.cc_json,
         bcc_json = excluded.bcc_json, subject = excluded.subject, html_body = excluded.html_body,
         text_body = excluded.text_body, in_reply_to = excluded.in_reply_to,
         references_json = excluded.references_json, attachments_json = excluded.attachments_json,
         scheduled_at = excluded.scheduled_at, updated_at = excluded.updated_at`,
      draft.id,
      draft.inboxId,
      draft.authorId,
      toJson(draft.from),
      toJson(draft.to),
      toJson(draft.cc),
      toJson(draft.bcc),
      draft.subject,
      draft.htmlBody,
      draft.textBody,
      draft.inReplyTo ?? null,
      toJson(draft.references),
      toJson(draft.attachments),
      draft.scheduledAt ?? null,
      draft.updatedAt,
    );
    this.armScheduled(0);
    return draft;
  }

  getDraft(id: string): Draft | null {
    const row = this.all(`SELECT * FROM drafts WHERE id = ?`, id)[0];
    return row ? toDraft(row) : null;
  }

  listDrafts(): Draft[] {
    return this.all(`SELECT * FROM drafts ORDER BY updated_at DESC`).map(toDraft);
  }

  /** Delete a draft. Returns the blob keys that nothing else references, for the caller to delete. */
  deleteDraft(id: string): string[] {
    return this.ctx.storage.transactionSync(() => {
      const row = this.all<{ attachments_json: string }>(`SELECT attachments_json FROM drafts WHERE id = ?`, id)[0];
      if (!row) return [];
      this.sql.exec(`DELETE FROM drafts WHERE id = ?`, id);
      return this.releaseKeys(keysOf(row["attachments_json"]));
    });
  }

  /**
   * Drafts whose scheduled time has passed, earliest first. Drafts that have used up their send
   * attempts are left out; they stay for the user to see the error and delete.
   */
  dueScheduled(now: number): Draft[] {
    return this.all(
      `SELECT * FROM drafts
       WHERE scheduled_at IS NOT NULL AND scheduled_at <= ? AND send_attempts < ?
         AND (next_attempt_at IS NULL OR next_attempt_at <= ?)
       ORDER BY scheduled_at ASC`,
      now,
      MAX_SEND_ATTEMPTS,
      now,
    ).map(toDraft);
  }

  /**
   * Atomically take the send lease on a draft. Only one caller holds a live lease, so overlapping
   * scheduled runs and an immediate send cannot send the same draft at once. Returns the
   * recipients already delivered by earlier attempts, which must not be sent to again.
   */
  claimDraft(id: string, leaseMs: number): DraftClaim {
    return this.ctx.storage.transactionSync((): DraftClaim => {
      const row = this.all(`SELECT * FROM drafts WHERE id = ?`, id)[0];
      if (!row) return { ok: false, reason: "not_found" };
      if ((row["send_attempts"] as number) >= MAX_SEND_ATTEMPTS) return { ok: false, reason: "exhausted" };
      const leaseUntil = row["lease_until"] as number | null;
      if (row["lease_token"] !== null && leaseUntil !== null && leaseUntil > Date.now()) {
        return { ok: false, reason: "busy" };
      }
      const token = crypto.randomUUID();
      this.sql.exec(`UPDATE drafts SET lease_token = ?, lease_until = ? WHERE id = ?`, token, Date.now() + leaseMs, id);
      // The Message-ID is made once, on the first claim, so every retry sends the same message ID.
      let messageId = row["send_message_id"] as string | null;
      if (!messageId) {
        const from = parseJson<Address>(row["from_json"], { address: "" }).address;
        const domain = from.slice(from.lastIndexOf("@") + 1);
        messageId = `<${crypto.randomUUID()}@${domain}>`;
        this.sql.exec(`UPDATE drafts SET send_message_id = ? WHERE id = ?`, messageId, id);
      }
      return {
        ok: true,
        draft: toDraft(row),
        token,
        delivered: parseJson<string[]>(row["delivered_json"], []),
        messageId,
      };
    });
  }

  /** Persist that one recipient received the message. False when this caller no longer holds the lease. */
  recordDelivered(id: string, token: string, recipientKey: string): boolean {
    return this.ctx.storage.transactionSync(() => {
      const row = this.all(`SELECT lease_token, delivered_json FROM drafts WHERE id = ?`, id)[0];
      if (!row || row["lease_token"] !== token) return false;
      const delivered = parseJson<string[]>(row["delivered_json"], []);
      if (!delivered.includes(recipientKey)) delivered.push(recipientKey);
      this.sql.exec(`UPDATE drafts SET delivered_json = ? WHERE id = ?`, toJson(delivered), id);
      return true;
    });
  }

  /**
   * Release the lease after a failed attempt and count it. Returns the new attempt count, or null
   * when this caller no longer holds the lease.
   */
  failDraftSend(
    id: string,
    token: string,
    error: string,
    opts: { permanent?: boolean | undefined; rateLimited?: boolean | undefined } = {},
  ): number | null {
    const failed = this.ctx.storage.transactionSync(() => {
      const row = this.all(
        `SELECT lease_token, send_attempts, rate_limit_hits, rate_limited_since FROM drafts WHERE id = ?`,
        id,
      )[0];
      if (!row || row["lease_token"] !== token) return null;
      const now = Date.now();
      if (opts.rateLimited && !opts.permanent) {
        // A rate limit is not the draft's fault: it is not counted, and the cron waits until next_attempt_at.
        // Limits that last longer than RATE_LIMIT_MAX_AGE_MS from the first one give up the draft.
        const since = (row["rate_limited_since"] as number | null) ?? now;
        const hits = (row["rate_limit_hits"] as number) + 1;
        const expired = now - since >= RATE_LIMIT_MAX_AGE_MS;
        const attempts = expired ? MAX_SEND_ATTEMPTS : (row["send_attempts"] as number);
        const backoff = Math.min(RATE_LIMIT_MAX_BACKOFF_MS, RATE_LIMIT_BASE_BACKOFF_MS * 2 ** (hits - 1));
        this.sql.exec(
          `UPDATE drafts SET send_attempts = ?, send_error = ?, rate_limit_hits = ?, rate_limited_since = ?,
             next_attempt_at = ?, lease_token = NULL, lease_until = NULL
           WHERE id = ?`,
          attempts,
          expired ? `${error}; rate limit retries expired` : error,
          hits,
          since,
          expired ? null : now + backoff,
          id,
        );
        return attempts;
      }
      const attempts = opts.permanent ? MAX_SEND_ATTEMPTS : (row["send_attempts"] as number) + 1;
      this.sql.exec(
        `UPDATE drafts SET send_attempts = ?, send_error = ?, next_attempt_at = NULL, lease_token = NULL, lease_until = NULL WHERE id = ?`,
        attempts,
        error,
        id,
      );
      return attempts;
    });
    this.armScheduled(SEND_RETRY_MS);
    return failed;
  }

  /**
   * Conclude a successful send while holding the lease. Deleting the draft is the sent marker:
   * once it is gone, no later run can send it again, even if the process dies before the Sent copy
   * is saved. Returns the blob keys that became unreferenced, or null when the lease was lost.
   */
  finishDraftSend(id: string, token: string): string[] | null {
    return this.ctx.storage.transactionSync(() => {
      const row = this.all<{ lease_token: string | null; attachments_json: string }>(
        `SELECT lease_token, attachments_json FROM drafts WHERE id = ?`,
        id,
      )[0];
      if (!row || row["lease_token"] !== token) return null;
      this.sql.exec(`DELETE FROM drafts WHERE id = ?`, id);
      return this.releaseKeys(keysOf(row["attachments_json"]));
    });
  }

  getSignature(): Signature | null {
    const row = this.all<{ html: string; text: string }>(`SELECT html, text FROM signature WHERE id = 1`)[0];
    return row ? { html: row["html"], text: row["text"] } : null;
  }

  setSignature(sig: Signature): void {
    this.sql.exec(
      `INSERT INTO signature (id, html, text) VALUES (1, ?, ?)
       ON CONFLICT(id) DO UPDATE SET html = excluded.html, text = excluded.text`,
      sig.html,
      sig.text,
    );
  }

  listLabels(): { name: string; color: string }[] {
    return this.all<{ name: string; color: string }>(`SELECT name, color FROM labels ORDER BY name`);
  }

  upsertLabel(name: string, color: string): void {
    this.sql.exec(
      `INSERT INTO labels (name, color) VALUES (?, ?) ON CONFLICT(name) DO UPDATE SET color = excluded.color`,
      name,
      color,
    );
  }

  /** Delete a label and remove it from every message that carries it. */
  deleteLabel(name: string): void {
    this.sql.exec(`DELETE FROM labels WHERE name = ?`, name);
    const ids = this.all<{ id: string }>(
      `SELECT id FROM messages WHERE EXISTS (SELECT 1 FROM json_each(messages.labels_json) WHERE value = ?)`,
      name,
    ).map((r) => r["id"]);
    if (ids.length > 0) this.updateMessages(ids, { removeLabels: [name] });
  }

  /**
   * Records delivered recipients as unsaved suggestions. Called only after a successful delivery,
   * never for received mail. A saved name is kept; a suggestion gets a name when it has none.
   */
  noteRecipients(list: Address[], now: number): void {
    this.ctx.storage.transactionSync(() => {
      for (const a of list) {
        const key = a.address.trim().toLowerCase();
        if (!key) continue;
        this.sql.exec(
          `INSERT INTO contacts (address, name, saved, last_used, use_count) VALUES (?, ?, 0, ?, 1)
           ON CONFLICT(address) DO UPDATE SET
             last_used = excluded.last_used,
             use_count = contacts.use_count + 1,
             name = CASE WHEN contacts.name IS NULL OR contacts.name = '' THEN excluded.name ELSE contacts.name END`,
          key,
          a.name ?? null,
          now,
        );
      }
    });
  }

  /**
   * Contacts whose address or name contains `query` (case-insensitive; % and _ are literal).
   * Saved contacts come first, then the most used suggestions.
   */
  listContacts(query: string, limit: number): { address: string; name: string; saved: boolean }[] {
    const backslash = String.fromCharCode(92);
    const escaped = query
      .trim()
      .toLowerCase()
      .split(backslash)
      .join(backslash + backslash)
      .split("%")
      .join(backslash + "%")
      .split("_")
      .join(backslash + "_");
    const pattern = `%${escaped}%`;
    return this.all<{ address: string; name: string | null; saved: number }>(
      `SELECT address, name, saved FROM contacts
       WHERE address LIKE ? ESCAPE '${backslash}' OR name LIKE ? ESCAPE '${backslash}'
       ORDER BY saved DESC, use_count DESC, last_used DESC, address ASC
       LIMIT ?`,
      pattern,
      pattern,
      limit,
    ).map((r) => ({ address: r["address"] as string, name: (r["name"] as string | null) ?? "", saved: r["saved"] === 1 }));
  }

  /** Saves a contact by hand. */
  saveContact(address: string, name: string, now: number): void {
    this.sql.exec(
      `INSERT INTO contacts (address, name, saved, last_used, use_count) VALUES (?, ?, 1, ?, 0)
       ON CONFLICT(address) DO UPDATE SET name = excluded.name, saved = 1`,
      address.trim().toLowerCase(),
      name,
      now,
    );
  }

  deleteContact(address: string): void {
    this.sql.exec(`DELETE FROM contacts WHERE address = ?`, address.trim().toLowerCase());
  }

  /** Status of the last RSVP sent from this inbox for an invite occurrence, or null. */
  getRsvpStatus(uid: string, recurrenceKey: string): string | null {
    const row = this.all(`SELECT status FROM rsvps WHERE uid = ? AND recurrence_key = ?`, uid, recurrenceKey)[0];
    return row ? (row["status"] as string) : null;
  }

  /** Records an RSVP after its reply was sent. */
  recordRsvp(uid: string, recurrenceKey: string, status: string, attendee: string, now: number): void {
    this.sql.exec(
      `INSERT INTO rsvps (uid, recurrence_key, status, attendee, sent_at) VALUES (?, ?, ?, ?, ?)
       ON CONFLICT(uid, recurrence_key) DO UPDATE SET status = excluded.status, attendee = excluded.attendee, sent_at = excluded.sent_at`,
      uid,
      recurrenceKey,
      status,
      attendee,
      now,
    );
  }

  /** Block an exact address, or a whole domain with "@domain". */
  addBlock(pattern: string): void {
    this.sql.exec(`INSERT OR IGNORE INTO blocklist (pattern) VALUES (?)`, normalizePattern(pattern));
  }

  removeBlock(pattern: string): void {
    this.sql.exec(`DELETE FROM blocklist WHERE pattern = ?`, normalizePattern(pattern));
  }

  listBlocks(): string[] {
    return this.all<{ pattern: string }>(`SELECT pattern FROM blocklist ORDER BY pattern`).map((r) => r["pattern"]);
  }
}
