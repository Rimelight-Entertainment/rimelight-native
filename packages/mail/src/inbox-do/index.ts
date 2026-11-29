import { DurableObject } from "cloudflare:workers";
import type {
  Address,
  AttachmentMeta,
  AuthVerdict,
  Draft,
  DraftClaim,
  FaultPoint,
  MailEnv,
  Signature,
  StoredMessage,
  SystemFolder,
  ThreadSummary,
} from "../types.ts";
import {
  InjectedCutoff,
  MAX_PARSE_ATTEMPTS,
  MAX_SEND_ATTEMPTS,
  PARSE_BACKOFF_MS,
  RATE_LIMIT_BASE_BACKOFF_MS,
  RATE_LIMIT_MAX_AGE_MS,
  RATE_LIMIT_MAX_BACKOFF_MS,
} from "../types.ts";
import { makeSnippet, parseMime } from "../inbound/parse.ts";
import { notifyChanged } from "../events/index.ts";
import { deleteBlobs } from "../outbound/index.ts";
import { migrations } from "./schema.ts";
import { normalizeSubject, pickThreadId } from "./threading.ts";

/** Everything the inbound path knows about a new message before its bodies are parsed. */
export interface PlaceholderInput extends Omit<StoredMessage, "id" | "threadId" | "folder" | "processing"> {
  /** Dedupe key of the delivery: "mid:<Message-ID>", or a header digest when there is no Message-ID. */
  deliveryKey: string;
  /** User keys to notify about this message, from MailHost.watchers when it arrived. */
  watcherKeys: string[];
}

export interface PlaceholderResult {
  message: StoredMessage;
  /** True when this inbox already had the delivery. The envelope address was added to that message. */
  duplicate: boolean;
  /** Blob keys nothing references. The caller deletes them, then calls forgetBlobs with the same keys. */
  staleKeys: string[];
}

/** The bodies and attachments a parse run writes to the message. */
interface ParsedBodies {
  textBody: string | undefined;
  htmlBody: string | undefined;
  snippet: string;
  to: Address[];
  cc: Address[];
  bcc: Address[];
  replyTo: Address[] | undefined;
  attachments: AttachmentMeta[];
  calendar: boolean;
}

type FaultAction = "throw" | "delete" | "patch";

function unique(keys: string[]): string[] {
  return [...new Set(keys)];
}

type Row = Record<string, SqlStorageValue>;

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
    processing: (r["processing"] as "pending" | "failed" | null) ?? undefined,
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
    processing: m.processing ?? null,
    from_text: addressText([m.from]),
    to_text: addressText(m.to),
    body: searchBody(m),
  };
}

function toDraft(r: Row): Draft {
  return {
    id: r["id"] as string,
    inboxId: r["inbox_id"] as string,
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

export class InboxDO extends DurableObject<MailEnv> {
  private readonly sql: SqlStorage;
  /** Test-only faults, armed through testArmFault. Empty in production. */
  private readonly faults = new Map<FaultPoint, { action: FaultAction; times: number }>();

  constructor(ctx: DurableObjectState, env: MailEnv) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    void ctx.blockConcurrencyWhile(async () => applyMigrations(ctx.storage));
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

  // ---------------------------------------------------------------------------------------------
  // Inbound delivery. handleEmail calls these, in this order: recordInboundDuplicate for each inbox,
  // reserveBlob before each raw write, storePlaceholder for each new inbox, claimNotify before onStored.
  // ---------------------------------------------------------------------------------------------

  private inboundByDelivery(deliveryKey: string): StoredMessage | null {
    const row = this.all(`SELECT * FROM messages WHERE delivery_key = ? AND folder != 'sent' LIMIT 1`, deliveryKey)[0];
    return row ? toMessage(row) : null;
  }

  private intentKeys(deliveryKey: string): string[] {
    return this.all(`SELECT r2_key FROM blob_intents WHERE delivery_key = ?`, deliveryKey).map((r) => r["r2_key"] as string);
  }

  /**
   * The first step for an inbox. If it already holds the delivery, records the envelope address and
   * returns that message, so the caller writes no copy. Returns null when the delivery is new here.
   */
  async recordInboundDuplicate(deliveryKey: string, address: string): Promise<StoredMessage | null> {
    const existing = this.inboundByDelivery(deliveryKey);
    if (!existing) return null;
    const message = this.addDeliveredTo(existing.id, [address]) ?? existing;
    await this.scheduleNext();
    return message;
  }

  /** Records that a blob is about to be written for a delivery. Leftovers from a cut-short run are cleaned up later. */
  reserveBlob(r2Key: string, deliveryKey: string): void {
    this.sql.exec(
      `INSERT OR REPLACE INTO blob_intents (r2_key, delivery_key, created_at) VALUES (?, ?, ?)`,
      r2Key,
      deliveryKey,
      Date.now(),
    );
  }

  /** Forgets blob intents, after the caller has deleted those blobs from R2. */
  forgetBlobs(r2Keys: string[]): void {
    this.ctx.storage.transactionSync(() => {
      for (const key of r2Keys) this.sql.exec(`DELETE FROM blob_intents WHERE r2_key = ?`, key);
    });
  }

  /**
   * Stores the placeholder of a new inbound message in one transaction, and makes sure the parse alarm
   * is set before it returns. When the inbox already holds the delivery, records the envelope address
   * instead and returns the existing message. Either way, the blobs nothing references come back in
   * staleKeys, including this call's own raw copy when it was not needed.
   */
  async storePlaceholder(input: PlaceholderInput): Promise<PlaceholderResult> {
    const { deliveryKey, watcherKeys, ...fields } = input;
    const existing = this.inboundByDelivery(deliveryKey);
    if (existing) {
      const message = this.addDeliveredTo(existing.id, fields.deliveredTo) ?? existing;
      const others = this.intentKeys(deliveryKey).filter((k) => k !== existing.rawR2Key);
      await this.scheduleNext();
      return { message, duplicate: true, staleKeys: unique([fields.rawR2Key, ...others]) };
    }

    const spamReason = this.isBlocked(fields.from.address) ? "blocklist" : fields.spamReason;
    const folder: SystemFolder = spamReason ? "spam" : "inbox";
    const threadId = pickThreadId(
      { inReplyTo: fields.inReplyTo, references: fields.references },
      (messageId) => this.all<{ thread_id: string }>(`SELECT thread_id FROM messages WHERE message_id = ? LIMIT 1`, messageId)[0]?.["thread_id"],
    );
    const message: StoredMessage = {
      ...fields,
      id: crypto.randomUUID(),
      threadId,
      folder,
      spamReason,
      processing: "pending",
    };

    this.ctx.storage.transactionSync(() => {
      this.touchThread(threadId, message.subject, message.date);
      const cols = {
        ...fromMessage(message),
        delivery_key: deliveryKey,
        watcher_keys_json: toJson(watcherKeys),
        parse_attempts: 0,
        parse_next_at: Date.now(),
        notified: 0,
      };
      const names = Object.keys(cols);
      this.sql.exec(`INSERT INTO messages (${names.join(", ")}) VALUES (${names.map(() => "?").join(", ")})`, ...Object.values(cols));
      // The placeholder now references its raw copy, so the intent for it is done.
      this.sql.exec(`DELETE FROM blob_intents WHERE r2_key = ?`, fields.rawR2Key);
    });
    await this.scheduleNext();
    return { message, duplicate: false, staleKeys: this.intentKeys(deliveryKey) };
  }

  /** Claims the one-time "message" notification. True for exactly one caller, so a retry never notifies twice. */
  claimNotify(id: string): boolean {
    const cursor = this.sql.exec(`UPDATE messages SET notified = 1 WHERE id = ? AND notified = 0`, id);
    return cursor.rowsWritten > 0;
  }

  // ---------------------------------------------------------------------------------------------
  // Parse alarm. One message per run. Each run saves its attempt and retry time before any parse work,
  // so a run that dies (even on a CPU cutoff) leaves a retry scheduled. Events are flushed from a stored flag.
  // ---------------------------------------------------------------------------------------------

  override async alarm(): Promise<void> {
    await this.flushChanged();
    const due = this.nextDueParse(Date.now());
    if (due !== null) await this.parseOne(due);
    await this.flushChanged();
    await this.scheduleNext();
  }

  /** Sets the alarm for the next due parse, or for now when a "changed" event is waiting. Clears it when there is no work. */
  private async scheduleNext(): Promise<void> {
    const now = Date.now();
    const pending = this.all(`SELECT MIN(COALESCE(parse_next_at, 0)) AS t FROM messages WHERE processing = 'pending'`)[0]?.["t"];
    const changed = this.all(`SELECT 1 AS hit FROM messages WHERE changed_pending = 1 LIMIT 1`).length > 0;
    let at: number | null = typeof pending === "number" ? pending : null;
    if (changed) at = now;
    if (at === null) {
      await this.ctx.storage.deleteAlarm();
      return;
    }
    await this.ctx.storage.setAlarm(Math.max(at, now));
  }

  /** The pending message due soonest. A message that used up its attempts is marked failed and not returned. */
  private nextDueParse(now: number): string | null {
    const row = this.all(
      `SELECT id, parse_attempts FROM messages
       WHERE processing = 'pending' AND COALESCE(parse_next_at, 0) <= ?
       ORDER BY COALESCE(parse_next_at, 0) ASC, received_at ASC
       LIMIT 1`,
      now,
    )[0];
    if (!row) return null;
    const id = row["id"] as string;
    if ((row["parse_attempts"] as number) >= MAX_PARSE_ATTEMPTS) {
      this.markFailed(id, "parse_attempts_exhausted");
      return null;
    }
    return id;
  }

  private markFailed(id: string, error: string): void {
    this.sql.exec(
      `UPDATE messages SET processing = 'failed', parse_next_at = NULL, parse_error = ? WHERE id = ? AND processing = 'pending'`,
      error,
      id,
    );
  }

  /** Counts this attempt and sets its retry time, in one transaction. Null when the message is no longer pending. */
  private saveAttempt(id: string): number | null {
    return this.ctx.storage.transactionSync((): number | null => {
      const row = this.all(`SELECT parse_attempts FROM messages WHERE id = ? AND processing = 'pending'`, id)[0];
      if (!row) return null;
      const attempts = (row["parse_attempts"] as number) + 1;
      const retryAt = Date.now() + (PARSE_BACKOFF_MS[attempts - 1] ?? 0);
      this.sql.exec(`UPDATE messages SET parse_attempts = ?, parse_next_at = ?, parse_error = NULL WHERE id = ?`, attempts, retryAt, id);
      return attempts;
    });
  }

  /**
   * Parses one message: reads the raw copy, plans and writes its attachments under keys fixed by the
   * message id (a retry overwrites them), then updates the message in one transaction. If the message
   * was deleted meanwhile, nothing is restored and the attachments written here are removed.
   */
  private async parseOne(id: string): Promise<void> {
    const attempts = this.saveAttempt(id);
    if (attempts === null) return;
    await this.scheduleNext();
    await this.hit("after_attempt_saved", id);

    const written: string[] = [];
    try {
      const row = this.all(`SELECT inbox_id, raw_r2_key FROM messages WHERE id = ?`, id)[0];
      if (!row) return;
      const inboxId = row["inbox_id"] as string;
      const obj = await this.env.MAIL_BLOB.get(row["raw_r2_key"] as string);
      if (!obj) throw new Error("raw_missing");
      const parsed = await parseMime(await obj.arrayBuffer());

      const attachments: AttachmentMeta[] = parsed.attachments.map((att, index) => ({
        id: `${id}-${index}`,
        filename: att.filename,
        mimeType: att.mimeType,
        size: att.size,
        contentId: att.contentId,
        r2Key: `att/${inboxId}/${id}-${index}`,
      }));
      if (!this.planBlobs(id, attachments.map((a) => a.r2Key))) return;
      for (const [index, att] of parsed.attachments.entries()) {
        const meta = attachments[index]!;
        await this.env.MAIL_BLOB.put(meta.r2Key, att.content, { httpMetadata: { contentType: att.mimeType } });
        written.push(meta.r2Key);
        if (index === 0) await this.hit("during_attachment_writes", id);
      }

      await this.hit("before_final_tx", id);
      const outcome = this.finishParse(id, {
        textBody: parsed.text,
        htmlBody: parsed.html,
        snippet: makeSnippet(parsed.text, parsed.html),
        to: parsed.to,
        cc: parsed.cc,
        bcc: parsed.bcc,
        replyTo: parsed.replyTo,
        attachments,
        calendar: parsed.calendar,
      });
      if (outcome === "gone") {
        await deleteBlobs(this.env, written);
        return;
      }
      await this.scheduleNext();
      await this.hit("after_final_tx", id);
    } catch (err) {
      if (err instanceof InjectedCutoff) throw err;
      console.error("parse_failed", id, err);
      this.recordParseError(id, err);
    }
  }

  /** Records the attempt's planned blob keys, so a delete can release them. False when the message is gone. */
  private planBlobs(id: string, keys: string[]): boolean {
    const cursor = this.sql.exec(`UPDATE messages SET pending_blobs_json = ? WHERE id = ?`, toJson(keys), id);
    return cursor.rowsWritten > 0;
  }

  /**
   * The final step of a parse. Only parse fields are written: read, starred, folder, labels, deliveredTo
   * and the threading stay as they are now. Returns "gone" when the message was deleted during parsing.
   */
  private finishParse(id: string, parsed: ParsedBodies): "ok" | "gone" {
    return this.ctx.storage.transactionSync((): "ok" | "gone" => {
      const row = this.all(`SELECT * FROM messages WHERE id = ?`, id)[0];
      if (!row) return "gone";
      const current = toMessage(row);
      const body = searchBody({ ...current, textBody: parsed.textBody, htmlBody: parsed.htmlBody });
      this.sql.exec(
        `UPDATE messages SET text_body = ?, html_body = ?, body = ?, snippet = ?,
           to_json = ?, cc_json = ?, bcc_json = ?, reply_to_json = ?, to_text = ?,
           attachments_json = ?, calendar = ?,
           processing = NULL, parse_next_at = NULL, parse_error = NULL,
           pending_blobs_json = '[]', changed_pending = 1
         WHERE id = ?`,
        parsed.textBody ?? null,
        parsed.htmlBody ?? null,
        body,
        parsed.snippet,
        toJson(parsed.to),
        toJson(parsed.cc),
        toJson(parsed.bcc),
        parsed.replyTo ? toJson(parsed.replyTo) : null,
        addressText(parsed.to),
        toJson(parsed.attachments),
        parsed.calendar ? 1 : 0,
        id,
      );
      return "ok";
    });
  }

  /** Counts a failed attempt. Only a pending message is touched, so a parsed one is never marked failed. */
  private recordParseError(id: string, err: unknown): void {
    const error = (err instanceof Error ? err.message : "parse_failed").slice(0, 200);
    this.ctx.storage.transactionSync(() => {
      const row = this.all(`SELECT parse_attempts FROM messages WHERE id = ? AND processing = 'pending'`, id)[0];
      if (!row) return;
      this.sql.exec(`UPDATE messages SET parse_error = ? WHERE id = ?`, error, id);
      if ((row["parse_attempts"] as number) >= MAX_PARSE_ATTEMPTS) this.markFailed(id, error);
    });
  }

  /** Sends the "changed" events for parsed messages that have not been announced yet. */
  private async flushChanged(): Promise<void> {
    const rows = this.all(`SELECT id, inbox_id, watcher_keys_json FROM messages WHERE changed_pending = 1`);
    if (rows.length === 0) return;
    const keys = new Set<string>();
    for (const row of rows) for (const key of parseJson<string[]>(row["watcher_keys_json"], [])) keys.add(key);
    await notifyChanged(this.env, [...keys], rows[0]!["inbox_id"] as string);
    // Cleared only for the rows announced above, so a parse that finished during the send is not lost.
    const ids = rows.map((r) => r["id"] as string);
    this.sql.exec(`UPDATE messages SET changed_pending = 0 WHERE id IN (${ids.map(() => "?").join(", ")})`, ...ids);
  }

  /** Runs a test fault if one is armed at this point. Each fault is armed by a test only. */
  private async hit(point: FaultPoint, id: string): Promise<void> {
    const fault = this.faults.get(point);
    if (!fault) return;
    fault.times -= 1;
    if (fault.times <= 0) this.faults.delete(point);
    if (fault.action === "throw") throw new InjectedCutoff(point);
    if (fault.action === "delete") await deleteBlobs(this.env, this.deleteForever([id]));
    else this.updateMessages([id], { read: true, starred: true, folder: "archive", addLabels: ["kept"] });
  }

  private requireTestHooks(): void {
    if (this.env.MAIL_TEST_HOOKS !== "1") throw new Error("test hooks are disabled");
  }

  /**
   * Test only. Arms a fault at a parse point: "throw" cuts the run short, "delete" deletes the message
   * during the run, "patch" changes its read, starred, folder and labels. Refused without MAIL_TEST_HOOKS.
   */
  testArmFault(point: FaultPoint, action: FaultAction, times = 1): void {
    this.requireTestHooks();
    this.faults.set(point, { action, times });
  }

  /** Test only. Makes every pending message due now, so a test does not wait out a backoff. */
  async testMakeDue(): Promise<void> {
    this.requireTestHooks();
    this.sql.exec(`UPDATE messages SET parse_next_at = 0 WHERE processing = 'pending'`);
    await this.scheduleNext();
  }

  /**
   * Retries a failed message once. Safe to call twice: a message already pending is left as it is.
   * Returns "missing", "not_failed" (already parsed), "pending" (no change) or "requeued".
   */
  async requeueParse(id: string): Promise<"missing" | "not_failed" | "pending" | "requeued"> {
    const result = this.ctx.storage.transactionSync((): "missing" | "not_failed" | "pending" | "requeued" => {
      const row = this.all(`SELECT processing FROM messages WHERE id = ?`, id)[0];
      if (!row) return "missing";
      const processing = row["processing"] as string | null;
      if (processing === "pending") return "pending";
      if (processing === null) return "not_failed";
      this.sql.exec(
        `UPDATE messages SET processing = 'pending', parse_attempts = 0, parse_next_at = ?, parse_error = NULL WHERE id = ?`,
        Date.now(),
        id,
      );
      return "requeued";
    });
    await this.scheduleNext();
    return result;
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
        const row = this.all<{ thread_id: string; raw_r2_key: string; attachments_json: string; pending_blobs_json: string }>(
          `SELECT thread_id, raw_r2_key, attachments_json, pending_blobs_json FROM messages WHERE id = ?`,
          id,
        )[0];
        if (!row) continue;
        // Blobs a parse run planned or wrote but has not yet attached are released too.
        candidates.push(row["raw_r2_key"], ...keysOf(row["attachments_json"]), ...parseJson<string[]>(row["pending_blobs_json"], []));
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
      `INSERT INTO drafts (id, inbox_id, from_json, to_json, cc_json, bcc_json, subject, html_body, text_body,
                           in_reply_to, references_json, attachments_json, scheduled_at, updated_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
       ON CONFLICT(id) DO UPDATE SET
         inbox_id = excluded.inbox_id, from_json = excluded.from_json, to_json = excluded.to_json,
         cc_json = excluded.cc_json,
         bcc_json = excluded.bcc_json, subject = excluded.subject, html_body = excluded.html_body,
         text_body = excluded.text_body, in_reply_to = excluded.in_reply_to,
         references_json = excluded.references_json, attachments_json = excluded.attachments_json,
         scheduled_at = excluded.scheduled_at, updated_at = excluded.updated_at`,
      draft.id,
      draft.inboxId,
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
    return this.ctx.storage.transactionSync(() => {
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
