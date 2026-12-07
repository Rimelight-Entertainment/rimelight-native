import { eq, sql, type SQL } from "drizzle-orm";
import { env as workerEnv } from "cloudflare:workers";
import {
  auditMiddleware,
  createRecorder,
  runAuditJobs,
  type AuditEventInput,
  type AuditQuery,
  type AuditRecord,
  type AuditStore,
  type ExportSchedule,
} from "@rimelight/audit";
import { auditApi } from "@rimelight/audit/api";
import { formatDriveId, type DriveEnv } from "@rimelight/drive";
import { db } from "#db";
import { auditEvents, auditSettings, userSettings } from "#db/schema";
import { ownerId } from "#api/lib/owner";
import { DRIVE_LIMITS } from "./limits.ts";

/**
 * The Personal audit log. The shared module (packages/audit) owns the hash chain, the queries, the exports, the alerts
 * and the retention; this file is Personal's side of it: the D1 store, the owner's name for actor rows, the archive
 * bucket and the drive the exports are saved to. Personal has one owner, so every actor is the owner.
 */

/** The hash that the first event of the chain links to. A legacy row (no hash) is treated the same way. */
const GENESIS = "0".repeat(64);

/** The settings a fresh instance has. Every area is kept forever, reads are logged, and no alert or schedule is set. */
const DEFAULT_SETTINGS = { retention: { "*": null }, logReads: true, alertRules: [], schedules: [] };

type Settings = Awaited<ReturnType<AuditStore["getSettings"]>>;

/** One row of the joined audit query, in the column names of the table. */
type Row = {
  id: string;
  at: number;
  seq: number;
  actor_id: string | null;
  actor_name: string | null;
  area: string;
  action: string;
  target_kind: string;
  target_id: string;
  scope: string | null;
  detail: string;
  ip: string | null;
  user_agent: string | null;
  request_id: string | null;
  prev_hash: string | null;
  hash: string | null;
};

const SELECT_ROWS = sql`SELECT e.id, e.at, e.seq, e.actor_id, u.display_name AS actor_name, e.area, e.action,
  e.target_kind, e.target_id, e.scope, e.detail, e.ip, e.user_agent, e.request_id, e.prev_hash, e.hash
  FROM audit_events e LEFT JOIN user_settings u ON u.user_id = e.actor_id`;

/** A date or an ISO string, as epoch milliseconds (the table stores milliseconds). */
const ms = (v: Date | string | number): number => (v instanceof Date ? v.getTime() : new Date(v).getTime());

/** Escapes LIKE wildcards so a search for "50%" matches that text and nothing wider. */
const likeOf = (text: string) => `%${text.replace(/[\\%_]/g, (ch) => `\\${ch}`)}%`;

function filtersOf(q: Partial<AuditQuery>): SQL[] {
  const parts: SQL[] = [];
  if (q.area) parts.push(sql`e.area = ${q.area}`);
  if (q.action) parts.push(sql`e.action = ${q.action}`);
  if (q.actor) parts.push(sql`e.actor_id = ${q.actor}`);
  if (q.scope) parts.push(sql`e.scope = ${q.scope}`);
  if (q.targetKind) parts.push(sql`e.target_kind = ${q.targetKind}`);
  if (q.targetId) parts.push(sql`e.target_id = ${q.targetId}`);
  if (q.q) {
    const pattern = likeOf(q.q);
    parts.push(
      sql`(e.action LIKE ${pattern} ESCAPE '\\' OR e.target_id LIKE ${pattern} ESCAPE '\\' OR e.detail LIKE ${pattern} ESCAPE '\\')`,
    );
  }
  if (q.after) parts.push(sql`e.at >= ${ms(q.after as Date | string)}`);
  if (q.before) parts.push(sql`e.at < ${ms(q.before as Date | string)}`);
  return parts;
}

function whereOf(parts: SQL[]): SQL {
  return parts.length > 0 ? sql` WHERE ${sql.join(parts, sql` AND `)}` : sql``;
}

function toRecord(r: Row): AuditRecord {
  return {
    id: r.id,
    at: new Date(r.at).toISOString(),
    seq: r.seq,
    actor: r.actor_id ? { id: r.actor_id, name: r.actor_name } : null,
    area: r.area,
    action: r.action,
    targetKind: r.target_kind,
    targetId: r.target_id,
    scope: r.scope,
    detail: JSON.parse(r.detail) as Record<string, unknown>,
    ip: r.ip,
    userAgent: r.user_agent,
    requestId: r.request_id,
    prevHash: r.prev_hash,
    hash: r.hash,
  } as AuditRecord;
}

const isSeqConflict = (err: unknown) => /UNIQUE constraint failed: audit_events\.seq/.test(String((err as Error)?.message));

/** Reads one page, newest first, keyset on (at, id). */
async function listRows(q: AuditQuery): Promise<AuditRecord[]> {
  const parts = filtersOf(q);
  if (q.cursor) {
    const at = ms(q.cursor.at as Date | string);
    parts.push(sql`(e.at < ${at} OR (e.at = ${at} AND e.id < ${q.cursor.id}))`);
  }
  const rows = await db.all<Row>(
    sql`${SELECT_ROWS}${whereOf(parts)} ORDER BY e.at DESC, e.id DESC LIMIT ${q.limit ?? 50}`,
  );
  return rows.map(toRecord);
}

/** The D1 store the shared module reads and writes through. Writes append one row, linked to the row before it. */
export const auditStore: AuditStore = {
  async append(e: AuditEventInput & { at: Date }, chain) {
    // D1 runs one writer per request, but a concurrent request can take the same seq: the unique index refuses the
    // second insert, and that request starts again from the new last row.
    for (let attempt = 0; ; attempt++) {
      const [last] = await db.all<{ seq: number; hash: string | null }>(
        sql`SELECT seq, hash FROM audit_events ORDER BY seq DESC LIMIT 1`,
      );
      const link = await chain(last?.hash ?? GENESIS, last?.seq ?? 0);
      const id = crypto.randomUUID();
      try {
        await db.insert(auditEvents).values({
          id,
          at: e.at,
          seq: link.seq,
          actorId: e.actorId,
          area: e.area,
          action: e.action,
          targetKind: e.targetKind,
          targetId: e.targetId,
          scope: e.scope ?? null,
          detail: e.detail ?? {},
          ip: e.ip ?? null,
          userAgent: e.userAgent ?? null,
          requestId: e.requestId ?? null,
          prevHash: link.prevHash,
          hash: link.hash,
        });
      } catch (err) {
        if (!isSeqConflict(err) || attempt >= 2) throw err;
        continue;
      }
      const [row] = await db.all<Row>(sql`${SELECT_ROWS} WHERE e.id = ${id}`);
      if (!row) throw new Error("audit event missing right after its insert");
      return toRecord(row);
    }
  },

  list: (q) => listRows(q),

  async *stream(q) {
    // Pages of 500, keyset on the last row, so a long export never holds the whole log in memory.
    let cursor = q.cursor;
    for (;;) {
      const page = await listRows({ ...q, cursor, limit: 500 });
      for (const r of page) yield r;
      if (page.length < 500) return;
      const last = page[page.length - 1]!;
      cursor = { at: last.at, id: last.id };
    }
  },

  async chain(fromSeq, limit) {
    const rows = await db.all<Row>(
      sql`${SELECT_ROWS} WHERE e.seq > ${fromSeq} ORDER BY e.seq ASC LIMIT ${limit}`,
    );
    return rows.map(toRecord);
  },

  async stats(q) {
    const parts = filtersOf(q);
    const where = whereOf(parts);
    const byArea = await db.all<{ key: string; count: number }>(
      sql`SELECT e.area AS key, COUNT(*) AS count FROM audit_events e${where} GROUP BY e.area ORDER BY count DESC`,
    );
    const actorWhere = whereOf([...parts, sql`e.actor_id IS NOT NULL`]);
    const byActor = await db.all<{ key: string; name: string | null; count: number }>(
      sql`SELECT e.actor_id AS key, u.display_name AS name, COUNT(*) AS count FROM audit_events e
        LEFT JOIN user_settings u ON u.user_id = e.actor_id${actorWhere} GROUP BY e.actor_id ORDER BY count DESC`,
    );
    const byDay = await db.all<{ day: string; count: number }>(
      sql`SELECT date(e.at / 1000, 'unixepoch') AS day, COUNT(*) AS count FROM audit_events e${where}
        GROUP BY day ORDER BY day`,
    );
    return { byArea, byActor, byDay };
  },

  async count(q) {
    const [row] = await db.all<{ n: number }>(sql`SELECT COUNT(*) AS n FROM audit_events e${whereOf(filtersOf(q))}`);
    return Number(row?.n ?? 0);
  },

  async getSettings() {
    const [row] = await db.select().from(auditSettings).where(eq(auditSettings.id, 1)).limit(1);
    return { ...DEFAULT_SETTINGS, ...(row?.value ?? {}) } as Settings;
  },

  async putSettings(s) {
    const value = s as unknown as Record<string, unknown>;
    await db
      .insert(auditSettings)
      .values({ id: 1, value, updatedAt: new Date() })
      .onConflictDoUpdate({ target: auditSettings.id, set: { value, updatedAt: new Date() } });
  },

  /**
   * Deletes the events of one area (or of "*") older than the instant. The delete trigger refuses every other delete,
   * so the purge flag is set, the delete runs and the flag is cleared, all in one batch: a failure rolls all of it back.
   */
  async purge(area, olderThan) {
    const before = ms(olderThan as Date | string);
    const scoped = area === "*" ? sql`` : sql` AND area = ${area}`;
    const [, deleted] = await db.batch([
      db.run(sql`INSERT INTO audit_control (key, value) VALUES ('purge', 'on')
        ON CONFLICT (key) DO UPDATE SET value = 'on'`),
      db.run(sql`DELETE FROM audit_events WHERE at < ${before}${scoped}`),
      db.run(sql`UPDATE audit_control SET value = 'off' WHERE key = 'purge'`),
    ]);
    return Number((deleted as unknown as { meta?: { changes?: number } }).meta?.changes ?? 0);
  },
};

/** The owner's display name, from the settings row. Null until the owner has set one. */
async function ownerName(): Promise<string | null> {
  const [row] = await db
    .select({ displayName: userSettings.displayName })
    .from(userSettings)
    .where(eq(userSettings.userId, ownerId()))
    .limit(1);
  return row?.displayName ?? null;
}

/** Records one event. Never throws: the shared recorder logs a failed write and returns. */
export const record = createRecorder(auditStore);

/** The owner is the only actor: a request that reaches Personal's routes is the owner's (Access has checked it). */
const actorOrNull = (): string | null => {
  try {
    return ownerId();
  } catch {
    return null;
  }
};

/**
 * Records every request of one area: the middleware the routers use. `area` is the area name the log shows (finances,
 * notes, mail, ...).
 */
export const auditArea = (area: string) => auditMiddleware({ record, area, actor: () => actorOrNull() });

/* ---------- archive and drive sink ---------- */

/** The R2 bucket the audit exports are archived to: the drive's bucket, the one Personal already has. */
const archiveBucket = () => (workerEnv as unknown as DriveEnv).DRIVE_BUCKET;

/**
 * Saves a scheduled audit export into the owner's drive, in the schedule's folder (null is the root). Small files go in
 * one PUT; a file larger than a part is uploaded part by part and completed, the same way the drive's own uploads go.
 * Personal has one drive, so a schedule naming any other drive is refused rather than written somewhere unexpected.
 */
async function driveSink(schedule: ExportSchedule, filename: string, contentType: string, bytes: Uint8Array): Promise<void> {
  const ownerDrive = formatDriveId("user", ownerId());
  if (schedule.driveId !== ownerDrive) throw new Error(`audit export schedule ${schedule.id} names a drive other than the owner's`);
  const bindings = workerEnv as unknown as DriveEnv;
  const stub = bindings.DRIVE_DO.get(bindings.DRIVE_DO.idFromName(ownerDrive));
  const limits = {
    quotaBytes: DRIVE_LIMITS.quotaBytes("user"),
    maxFileBytes: DRIVE_LIMITS.maxFileBytes,
    partBytes: DRIVE_LIMITS.partBytes,
  };
  const size = bytes.byteLength;
  const folderId = schedule.folderId;
  let reserved = await stub.beginUpload({ folderId, name: filename, size, mime: contentType }, ownerId(), limits);
  if (!reserved.ok && reserved.error === "name_taken") {
    reserved = await stub.beginUpload({ folderId, name: reserved.suggestion, size, mime: contentType }, ownerId(), limits);
  }
  if (!reserved.ok) throw new Error(`audit export could not be reserved in the drive (${filename}): ${reserved.error}`);
  const fileId = reserved.file.id;
  const copy = (from: number, to: number) => bytes.slice(from, to).buffer;
  if (reserved.uploadId === null) {
    const put = await stub.putSingle(fileId, copy(0, size), size);
    if (!put.ok) throw new Error(`audit export could not be stored in the drive (${filename})`);
    return;
  }
  const partBytes = reserved.partBytes;
  for (let n = 1, from = 0; from < size; n++, from += partBytes) {
    const to = Math.min(from + partBytes, size);
    const part = await stub.uploadPart(fileId, n, copy(from, to), to - from);
    if (!part.ok) throw new Error(`audit export part ${n} could not be stored (${filename})`);
  }
  const done = await stub.completeUpload(fileId);
  if (!done.ok) throw new Error(`audit export could not be completed (${filename})`);
}

/* ---------- the routes and the jobs ---------- */

/** The gate of the audit routes: the owner, with the name the log shows. /api already checked the Access identity. */
const gate = async () => ({ actorId: ownerId(), name: await ownerName() });

/** The audit API, mounted at /api/admin (GET /audit, /audit/export, /audit/verify, /audit/stats, ...). */
export function personalAuditApi() {
  return auditApi({ store: auditStore, record, gate, archive: archiveBucket(), driveSink });
}

/** Runs the audit jobs (retention, archive, scheduled exports and alerts). Called from the worker's scheduled handler. */
export function runPersonalAuditJobs(): Promise<unknown> {
  return runAuditJobs({ store: auditStore, record, archive: archiveBucket(), driveSink });
}

