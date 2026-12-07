import { decodeCursor } from "./cursor.ts";
import type { AuditQuery } from "./types.ts";

export const DEFAULT_AUDIT_LIMIT = 50;
export const MAX_AUDIT_LIMIT = 200;

const UUID = /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/;
const ISO_DATE_TIME = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[+-]\d{2}:?\d{2})$/;

export type AuditQueryParams = Record<string, string | undefined>;
export type ParseAuditQueryResult =
  | { ok: true; query: AuditQuery }
  | { ok: false; message: string };

/** A trimmed non-empty string, or undefined when absent or blank. */
function text(raw: string | undefined): string | undefined {
  const t = raw?.trim();
  return t ? t : undefined;
}

/** Parses an ISO 8601 date-time into canonical UTC form, or null. */
function isoInstant(raw: string): string | null {
  if (!ISO_DATE_TIME.test(raw)) return null;
  const time = Date.parse(raw);
  return Number.isNaN(time) ? null : new Date(time).toISOString();
}

/**
 * Parses audit query parameters. Filters are optional and trimmed; `actor` must be a UUID (stored lowercase);
 * `after` (inclusive) and `before` (exclusive) must be ISO 8601 date-times; `limit` is an integer 1..200 with a
 * default of 50; `cursor` must be a cursor produced by encodeCursor.
 */
export function parseAuditQuery(params: AuditQueryParams): ParseAuditQueryResult {
  const query: AuditQuery = { limit: DEFAULT_AUDIT_LIMIT };

  const area = text(params["area"]);
  if (area !== undefined) query.area = area;
  const action = text(params["action"]);
  if (action !== undefined) query.action = action;
  const scope = text(params["scope"]);
  if (scope !== undefined) query.scope = scope;
  const targetKind = text(params["targetKind"]);
  if (targetKind !== undefined) query.targetKind = targetKind;
  const targetId = text(params["targetId"]);
  if (targetId !== undefined) query.targetId = targetId;
  const q = text(params["q"]);
  if (q !== undefined) query.q = q;

  const actor = text(params["actor"]);
  if (actor !== undefined) {
    if (!UUID.test(actor)) return { ok: false, message: "actor must be a user id (UUID)." };
    query.actor = actor.toLowerCase();
  }

  const after = text(params["after"]);
  if (after !== undefined) {
    const iso = isoInstant(after);
    if (iso === null) return { ok: false, message: "after must be an ISO 8601 date-time." };
    query.after = iso;
  }

  const before = text(params["before"]);
  if (before !== undefined) {
    const iso = isoInstant(before);
    if (iso === null) return { ok: false, message: "before must be an ISO 8601 date-time." };
    query.before = iso;
  }

  const limit = text(params["limit"]);
  if (limit !== undefined) {
    const n = Number(limit);
    if (!/^\d+$/.test(limit) || !Number.isInteger(n) || n < 1 || n > MAX_AUDIT_LIMIT) {
      return { ok: false, message: `limit must be an integer from 1 to ${MAX_AUDIT_LIMIT}.` };
    }
    query.limit = n;
  }

  const cursor = text(params["cursor"]);
  if (cursor !== undefined) {
    const decoded = decodeCursor(cursor);
    if (decoded === null) return { ok: false, message: "cursor is not valid." };
    query.cursor = decoded;
  }

  return { ok: true, query };
}

/** The filter part of a query: everything except paging. Used for exports, stats and schedules. */
export function filterOf(q: AuditQuery): Omit<AuditQuery, "cursor" | "limit"> {
  const { cursor: _cursor, limit: _limit, ...filter } = q;
  return filter;
}
