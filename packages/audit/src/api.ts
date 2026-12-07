import { Hono, type Context } from "hono";
import { z } from "zod";
import { verifyChain } from "./chain.ts";
import { parseAuditQuery, filterOf } from "./query.ts";
import { nextCursor } from "./cursor.ts";
import {
  contentTypeFor,
  exportFilename,
  isExportFormat,
  MAX_EXPORT_ROWS,
  toCsv,
  toJsonl,
  toPdf,
  toXlsx,
} from "./export.ts";
import { archiveAndPurge, collect, type DriveSink } from "./jobs.ts";
import type { AuditQuery, AuditSettings, AuditStore, Recorder } from "./types.ts";

export type AuditActor = { actorId: string | null; name?: string | null };

export type AuditApiOptions = {
  store: AuditStore;
  record: Recorder;
  /** Authorises the request. Returns the acting user, or a Response to send instead (401/403). */
  gate: (c: Context) => Promise<AuditActor | Response>;
  archive?: R2Bucket;
  driveSink?: DriveSink;
};

const filterSchema = z.object({
  area: z.string().min(1).optional(),
  action: z.string().min(1).optional(),
  actor: z.string().min(1).optional(),
  scope: z.string().min(1).optional(),
  targetKind: z.string().min(1).optional(),
  targetId: z.string().min(1).optional(),
  q: z.string().min(1).optional(),
  after: z.iso.datetime({ offset: true }).optional(),
  before: z.iso.datetime({ offset: true }).optional(),
});

const alertRuleSchema = z.object({
  id: z.string().min(1),
  name: z.string().min(1).max(200),
  enabled: z.boolean(),
  area: z.string().min(1).optional(),
  action: z.string().min(1).optional(),
  actor: z.string().min(1).optional(),
  threshold: z.object({
    count: z.number().int().min(1).max(1_000_000),
    windowMinutes: z
      .number()
      .int()
      .min(1)
      .max(60 * 24 * 31),
  }),
});

const scheduleSchema = z.object({
  id: z.string().min(1),
  name: z.string().min(1).max(200),
  enabled: z.boolean(),
  format: z.enum(["csv", "jsonl", "xlsx", "pdf"]),
  cadence: z.enum(["daily", "weekly", "monthly"]),
  filter: filterSchema,
  driveId: z.string().min(1),
  folderId: z.string().min(1).nullable(),
  lastRunAt: z.iso.datetime({ offset: true }).nullable(),
});

export const settingsSchema = z.object({
  retention: z.record(z.string().min(1), z.number().int().min(1).max(36_500).nullable()),
  logReads: z.boolean(),
  alertRules: z.array(alertRuleSchema),
  schedules: z.array(scheduleSchema),
});

const purgeSchema = z.object({
  area: z.string().min(1),
  olderThanDays: z.number().int().min(1).max(36_500),
});

type Env = { Variables: { actor: AuditActor } };

function fail(status: number, error: string, message: string): Response {
  return new Response(JSON.stringify({ error, message }), {
    status,
    headers: { "content-type": "application/json" },
  });
}

/** Drops undefined members (zod leaves them on optional keys); the result is plain JSON. */
function plain<T>(value: unknown): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

/** Filters plus the limit that a full (unpaged) read uses. */
function everything(q: AuditQuery): AuditQuery {
  return { ...filterOf(q), limit: MAX_EXPORT_ROWS };
}

/**
 * The audit HTTP API, mounted by each app under its admin prefix (Space `/v1/admin`, Personal `/api/admin`).
 * Every route passes through `gate` first. Reads that expose the log are themselves audited.
 */
export function auditApi(opts: AuditApiOptions): Hono<Env> {
  const { store, record, archive } = opts;
  const app = new Hono<Env>();

  app.use("*", async (c, next) => {
    const who = await opts.gate(c);
    if (who instanceof Response) return who;
    c.set("actor", who);
    return next();
  });

  const audit = (
    actorId: string | null,
    action: string,
    targetKind: string,
    targetId: string,
    detail: Record<string, unknown>,
  ) => record({ actorId, area: "audit", action, targetKind, targetId, detail });

  // GET /audit: one page of events, newest first. The view is audited on the first page only.
  app.get("/audit", async (c) => {
    const parsed = parseAuditQuery(c.req.query());
    if (!parsed.ok) return fail(400, "bad_request", parsed.message);
    const query = parsed.query;
    const events = await store.list(query);
    if (query.cursor === undefined) {
      await audit(c.get("actor").actorId, "audit.view", "audit", "log", {
        filter: filterOf(query),
      });
    }
    const next = nextCursor(
      events.map((e) => ({ at: e.at, id: e.id })),
      query.limit,
    );
    return c.json({ events, next });
  });

  // GET /audit/export?format=csv|jsonl|xlsx|pdf&...filters
  app.get("/audit/export", async (c) => {
    const format = c.req.query("format") ?? "";
    if (!isExportFormat(format)) {
      return fail(400, "bad_request", "format must be one of csv, jsonl, xlsx, pdf.");
    }
    const parsed = parseAuditQuery(c.req.query());
    if (!parsed.ok) return fail(400, "bad_request", parsed.message);
    const now = new Date();
    // The export is a snapshot as of `now`. The audit.export event written below is stamped at or after `now`, so
    // the exclusive upper bound keeps it out of its own file.
    const nowIso = now.toISOString();
    const filter = filterOf(parsed.query);
    const bounded = filter.before !== undefined && filter.before < nowIso ? filter.before : nowIso;
    const query = everything({ ...filter, before: bounded, limit: MAX_EXPORT_ROWS });
    const count = await store.count(query);
    if (count > MAX_EXPORT_ROWS && (format === "xlsx" || format === "pdf")) {
      return fail(
        413,
        "too_large",
        `${format} exports are limited to ${MAX_EXPORT_ROWS} rows (matched ${count}). Use csv or jsonl, or narrow the filter.`,
      );
    }
    const who = c.get("actor");
    await audit(who.actorId, "audit.export", "audit", format, { format, filter, count });

    let body: BodyInit;
    if (format === "csv") body = toCsv(store.stream(query));
    else if (format === "jsonl") body = toJsonl(store.stream(query));
    else if (format === "xlsx") body = new Uint8Array(toXlsx(await collect(store.stream(query))));
    else {
      body = new Uint8Array(
        await toPdf(await collect(store.stream(query)), {
          title: "Rimelight audit log",
          exportedBy: who.name ?? who.actorId ?? "unknown",
          exportedAt: now.toISOString(),
          filter,
          count,
        }),
      );
    }
    return new Response(body, {
      headers: {
        "content-type": contentTypeFor(format),
        "content-disposition": `attachment; filename="${exportFilename(format, now)}"`,
        "cache-control": "no-store",
      },
    });
  });

  // GET /audit/verify: walks the hash chain.
  app.get("/audit/verify", async (c) => {
    const result = await verifyChain(store);
    await audit(c.get("actor").actorId, "audit.verify", "audit", "chain", {
      ok: result.ok,
      checked: result.checked,
      firstBadSeq: result.firstBadSeq,
    });
    return c.json(result);
  });

  // GET /audit/stats?...filters
  app.get("/audit/stats", async (c) => {
    const parsed = parseAuditQuery(c.req.query());
    if (!parsed.ok) return fail(400, "bad_request", parsed.message);
    return c.json(await store.stats(everything(parsed.query)));
  });

  // GET /audit/alerts: alert.fired events, same paging as /audit.
  app.get("/audit/alerts", async (c) => {
    const parsed = parseAuditQuery(c.req.query());
    if (!parsed.ok) return fail(400, "bad_request", parsed.message);
    const query: AuditQuery = { ...parsed.query, area: "audit", action: "alert.fired" };
    const events = await store.list(query);
    return c.json({
      events,
      next: nextCursor(
        events.map((e) => ({ at: e.at, id: e.id })),
        query.limit,
      ),
    });
  });

  app.get("/audit/settings", async (c) => c.json(await store.getSettings()));

  app.put("/audit/settings", async (c) => {
    let body: unknown;
    try {
      body = await c.req.json();
    } catch {
      return fail(400, "bad_request", "Body must be JSON.");
    }
    const parsed = settingsSchema.safeParse(body);
    if (!parsed.success) {
      return fail(
        400,
        "bad_request",
        parsed.error.issues.map((i) => `${i.path.join(".")}: ${i.message}`).join("; "),
      );
    }
    const after = plain<AuditSettings>(parsed.data);
    const before = await store.getSettings();
    await store.putSettings(after);
    await audit(c.get("actor").actorId, "audit.settings.update", "settings", "audit", {
      before,
      after,
    });
    return c.json(after);
  });

  // POST /audit/purge {area, olderThanDays}: archive to R2, then purge.
  app.post("/audit/purge", async (c) => {
    if (!archive) {
      return fail(
        400,
        "no_archive",
        "No archive bucket is configured, so events cannot be purged.",
      );
    }
    let body: unknown;
    try {
      body = await c.req.json();
    } catch {
      return fail(400, "bad_request", "Body must be JSON.");
    }
    const parsed = purgeSchema.safeParse(body);
    if (!parsed.success) {
      return fail(400, "bad_request", parsed.error.issues.map((i) => i.message).join("; "));
    }
    const { area, olderThanDays } = parsed.data;
    const now = new Date();
    const olderThan = new Date(now.getTime() - olderThanDays * 86_400_000);
    const result = await archiveAndPurge(store, archive, area, olderThan, now);
    await audit(c.get("actor").actorId, "audit.purge", "audit", area, {
      area,
      olderThanDays,
      cutoff: olderThan.toISOString(),
      archived: result.archived,
      purged: result.purged,
      key: result.key,
    });
    return c.json({ ...result, area, cutoff: olderThan.toISOString() });
  });

  return app;
}
