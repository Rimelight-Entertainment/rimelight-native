import {
  isExportFormat,
  contentTypeFor,
  exportFilename,
  jsonlText,
  MAX_EXPORT_ROWS,
  toCsv,
  toJsonl,
  toXlsx,
  toPdf,
} from "./export.ts";
import { filterOf } from "./query.ts";
import type { AuditQuery, AuditRecord, AuditStore, ExportSchedule, Recorder } from "./types.ts";

export type DriveSink = (
  schedule: ExportSchedule,
  filename: string,
  contentType: string,
  bytes: Uint8Array,
) => Promise<void>;

export type JobsOptions = {
  store: AuditStore;
  record: Recorder;
  archive?: R2Bucket;
  driveSink?: DriveSink;
  now?: () => Date;
};

export type JobsSummary = {
  exports: { scheduleId: string; filename: string; count: number }[];
  skipped: { scheduleId: string; reason: string }[];
  retention: {
    area: string;
    olderThanDays: number;
    archived: number;
    purged: number;
    key: string | null;
  }[];
};

/** Collects an async iterable into an array. */
export async function collect<T>(items: AsyncIterable<T>): Promise<T[]> {
  const out: T[] = [];
  for await (const item of items) out.push(item);
  return out;
}

async function* fromArray<T>(items: readonly T[]): AsyncIterable<T> {
  for (const item of items) yield item;
}

/** Reads a byte stream to completion. */
export async function readAll(stream: ReadableStream<Uint8Array>): Promise<Uint8Array> {
  return new Uint8Array(await new Response(stream).arrayBuffer());
}

/** Gzip via the platform CompressionStream (Workers and Node 18+). */
export async function gzip(text: string): Promise<Uint8Array> {
  const stream = new Blob([text]).stream().pipeThrough(new CompressionStream("gzip"));
  return readAll(stream);
}

/**
 * Archives the events older than `olderThan` (in one area, or all for "*") as gzipped JSONL to R2, then purges them.
 * The archive is written first: if it fails, nothing is purged. Key: `audit/archive/<area>/<iso>.jsonl.gz`, using
 * `all` in place of "*".
 */
export async function archiveAndPurge(
  store: AuditStore,
  archive: R2Bucket,
  area: string | "*",
  olderThan: Date,
  now: Date,
): Promise<{ archived: number; key: string | null; purged: number }> {
  const query: AuditQuery = {
    ...(area === "*" ? {} : { area }),
    before: olderThan.toISOString(),
    limit: MAX_EXPORT_ROWS,
  };
  const records = await collect(store.stream(query));
  let key: string | null = null;
  if (records.length > 0) {
    key = `audit/archive/${area === "*" ? "all" : area}/${now.toISOString()}.jsonl.gz`;
    await archive.put(key, await gzip(jsonlText(records)), {
      httpMetadata: { contentType: "application/gzip" },
    });
  }
  const purged = await store.purge(area, olderThan);
  return { archived: records.length, key, purged };
}

const CADENCE_MS = { daily: 86_400_000, weekly: 7 * 86_400_000 } as const;

/** True when the schedule has never run, or its cadence has elapsed since lastRunAt. */
export function isDue(schedule: ExportSchedule, now: Date): boolean {
  if (schedule.lastRunAt === null) return true;
  const last = new Date(schedule.lastRunAt);
  if (schedule.cadence === "monthly") {
    const next = new Date(last.getTime());
    next.setUTCMonth(next.getUTCMonth() + 1);
    return now.getTime() >= next.getTime();
  }
  return now.getTime() >= last.getTime() + CADENCE_MS[schedule.cadence];
}

/**
 * Runs the cron work: due export schedules (filter window = since lastRunAt, up to now; uploaded through driveSink;
 * lastRunAt advanced), then retention per area (archive, then purge). Retention is skipped entirely when no archive
 * bucket is configured, because events are never purged without an archive.
 */
export async function runAuditJobs(opts: JobsOptions): Promise<JobsSummary> {
  const { store, record, archive, driveSink } = opts;
  const now = opts.now?.() ?? new Date();
  const nowIso = now.toISOString();
  const summary: JobsSummary = { exports: [], skipped: [], retention: [] };
  const settings = await store.getSettings();

  for (const schedule of settings.schedules) {
    if (!schedule.enabled || !isDue(schedule, now)) continue;
    if (!driveSink) {
      summary.skipped.push({ scheduleId: schedule.id, reason: "no drive sink configured" });
      continue;
    }
    try {
      const after = schedule.lastRunAt ?? schedule.filter.after;
      const query: AuditQuery = {
        ...filterOf({
          ...schedule.filter,
          before: nowIso,
          ...(after !== undefined ? { after } : {}),
        } as AuditQuery),
        limit: MAX_EXPORT_ROWS,
      };
      const count = await store.count(query);
      if (count > MAX_EXPORT_ROWS && (schedule.format === "xlsx" || schedule.format === "pdf")) {
        summary.skipped.push({
          scheduleId: schedule.id,
          reason: `${count} rows exceeds the ${MAX_EXPORT_ROWS} row limit`,
        });
        continue;
      }
      const records = await collect(store.stream(query));
      const bytes = await buildExport(schedule.format, records, query, nowIso);
      const filename = exportFilename(schedule.format, now);
      await driveSink(schedule, filename, contentTypeFor(schedule.format), bytes);

      // Re-read before writing so edits made meanwhile are not overwritten.
      const fresh = await store.getSettings();
      fresh.schedules = fresh.schedules.map((s) =>
        s.id === schedule.id ? { ...s, lastRunAt: nowIso } : s,
      );
      await store.putSettings(fresh);

      summary.exports.push({ scheduleId: schedule.id, filename, count: records.length });
      await record({
        actorId: null,
        area: "audit",
        action: "audit.export",
        targetKind: "export-schedule",
        targetId: schedule.id,
        detail: { scheduled: true, format: schedule.format, filename, count: records.length },
      });
    } catch (err) {
      console.error("audit scheduled export failed", schedule.id, err);
      summary.skipped.push({ scheduleId: schedule.id, reason: "export failed" });
    }
  }

  if (!archive) {
    if (Object.values(settings.retention).some((d) => d !== null)) {
      console.error("audit retention skipped: no archive bucket configured");
    }
    return summary;
  }

  const explicitAreas = Object.keys(settings.retention).filter((k) => k !== "*");
  const areaDays: [string, number][] = [];
  for (const area of explicitAreas) {
    const days = settings.retention[area];
    if (typeof days === "number") areaDays.push([area, days]);
  }
  const defaultDays = settings.retention["*"];
  if (typeof defaultDays === "number") {
    const stats = await store.stats({ limit: 1 });
    for (const { key } of stats.byArea) {
      if (!explicitAreas.includes(key)) areaDays.push([key, defaultDays]);
    }
  }

  for (const [area, days] of areaDays) {
    const olderThan = new Date(now.getTime() - days * 86_400_000);
    const result = await archiveAndPurge(store, archive, area, olderThan, now);
    summary.retention.push({ area, olderThanDays: days, ...result });
    await record({
      actorId: null,
      area: "audit",
      action: "audit.retention",
      targetKind: "retention",
      targetId: area,
      detail: {
        area,
        olderThanDays: days,
        archived: result.archived,
        purged: result.purged,
        key: result.key,
      },
    });
  }
  return summary;
}

/** Renders records for a scheduled export. Scheduled runs use the same formats as the API. */
async function buildExport(
  format: ExportSchedule["format"],
  records: AuditRecord[],
  query: AuditQuery,
  nowIso: string,
): Promise<Uint8Array> {
  if (!isExportFormat(format)) throw new Error(`unknown export format ${String(format)}`);
  switch (format) {
    case "csv":
      return readAll(toCsv(fromArray(records)));
    case "jsonl":
      return readAll(toJsonl(fromArray(records)));
    case "xlsx":
      return toXlsx(records);
    case "pdf":
      return toPdf(records, {
        title: "Rimelight audit log (scheduled export)",
        exportedBy: "scheduled export",
        exportedAt: nowIso,
        filter: filterOf(query),
        count: records.length,
      });
  }
}
