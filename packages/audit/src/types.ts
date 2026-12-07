/** Shared types for the audit log. Names and shapes are a contract: apps and tests code against them. */

export type AuditEventInput = {
  /** The user who acted, or null for system actions. */
  actorId: string | null;
  area: string;
  action: string;
  targetKind: string;
  targetId: string;
  scope?: string;
  detail?: Record<string, unknown>;
  ip?: string | null;
  userAgent?: string | null;
  requestId?: string | null;
};

export type AuditRecord = {
  id: string;
  /** ISO 8601 instant. */
  at: string;
  seq: number;
  actor: { id: string; name: string | null } | null;
  area: string;
  action: string;
  targetKind: string;
  targetId: string;
  scope: string | null;
  detail: Record<string, unknown>;
  ip: string | null;
  userAgent: string | null;
  requestId: string | null;
  prevHash: string;
  hash: string;
};

export type AuditQuery = {
  area?: string;
  action?: string;
  actor?: string;
  scope?: string;
  targetKind?: string;
  targetId?: string;
  /** Free text over action, targetId and detail. */
  q?: string;
  /** ISO 8601, inclusive. */
  after?: string;
  /** ISO 8601, exclusive. */
  before?: string;
  cursor?: { at: string; id: string };
  limit: number;
};

export type AlertRule = {
  id: string;
  name: string;
  enabled: boolean;
  area?: string;
  action?: string;
  actor?: string;
  threshold: { count: number; windowMinutes: number };
};

export type ExportFormat = "csv" | "jsonl" | "xlsx" | "pdf";

export type ExportSchedule = {
  id: string;
  name: string;
  enabled: boolean;
  format: ExportFormat;
  cadence: "daily" | "weekly" | "monthly";
  filter: Omit<AuditQuery, "cursor" | "limit">;
  driveId: string;
  folderId: string | null;
  lastRunAt: string | null;
};

export type AuditSettings = {
  /** Retention in days per area, or "*" for every area not listed. null keeps forever. */
  retention: Record<string, number | null>;
  logReads: boolean;
  alertRules: AlertRule[];
  schedules: ExportSchedule[];
};

export const DEFAULT_AUDIT_SETTINGS: AuditSettings = {
  retention: { "*": null },
  logReads: true,
  alertRules: [],
  schedules: [],
};

export type AuditStats = {
  byArea: { key: string; count: number }[];
  byActor: { key: string; name: string | null; count: number }[];
  byDay: { day: string; count: number }[];
};

export type AuditStore = {
  /**
   * Appends one event. The adapter must serialise the write (a transaction or single-writer lock), read the
   * last row's seq and hash (seq 0 and the genesis hash when the log is empty), call `chain` with them, and
   * persist the returned seq, prevHash and hash with the row.
   */
  append(
    e: AuditEventInput & { at: Date },
    chain: (
      prevHash: string,
      seq: number,
    ) => Promise<{ seq: number; prevHash: string; hash: string }>,
  ): Promise<AuditRecord>;
  /** Matching events ordered at DESC, id DESC; keyset on (at, id) < cursor. */
  list(q: AuditQuery): Promise<AuditRecord[]>;
  /** All matching events, paged internally. */
  stream(q: AuditQuery): AsyncIterable<AuditRecord>;
  /** Events with seq > fromSeq, ordered seq ASC, at most `limit`. */
  chain(fromSeq: number, limit: number): Promise<AuditRecord[]>;
  stats(q: AuditQuery): Promise<AuditStats>;
  count(q: AuditQuery): Promise<number>;
  getSettings(): Promise<AuditSettings>;
  putSettings(s: AuditSettings): Promise<void>;
  /** Privileged delete of events older than `olderThan` in `area` ("*" for all), bypassing append-only. */
  purge(area: string | "*", olderThan: Date): Promise<number>;
};

/** Records one event. Never throws. */
export type Recorder = (e: AuditEventInput) => Promise<void>;
