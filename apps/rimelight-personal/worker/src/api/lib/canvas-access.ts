/**
 * Access rules and shared helpers for the canvas routes (Space CV.1, decision 0045, ported to Personal). Personal has
 * one owner per install, so every canvas is the owner's: there are no projects, shares or roles, and the owner always
 * has manage access. Pure helpers (cleanTitle, cleanFileName, percentDecode, json, iso) are kept as in Space.
 */
import type { Context } from "hono";
import { and, eq, sql } from "drizzle-orm";
import { db } from "#db";
import { canvases, type Canvas, type CanvasAsset } from "#db/schema";
import { DEFAULT_USER_QUOTA_BYTES } from "#api/lib/canvas-image";

/* ---------- env ---------- */

/** The bindings the canvas routes and the room use, typed here so the generated Env need not list them. */
export type CanvasEnv = {
  DB: D1Database;
  PERSONAL_BLOB: R2Bucket;
  CANVAS_ROOM: DurableObjectNamespace;
};

/**
 * The prefix of asset and live paths in responses, relative to the API base the clients hold (`.../api`, as
 * RIMELIGHT_API_BASE is set). Clients join these onto that base, as they do for every other personal route, so no
 * `/api` is repeated here. Empty: `/canvases/{id}/assets/{asset}` under the base is the real route.
 */
export const API_PREFIX = "";

/* ---------- responses ---------- */

export function json(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json; charset=utf-8", "Cache-Control": "no-store" },
  });
}

export const apiError = (status: number, error: string, message: string) =>
  json({ error, message }, status);
export const notFound = (message: string) => apiError(404, "not_found", message);
export const badRequest = (message: string) => apiError(400, "invalid_request", message);
export const serverError = () =>
  apiError(500, "server_error", "Something went wrong. Try again in a moment.");

export const NO_CANVAS = "There is no such canvas.";

/* ---------- parsing and naming ---------- */

export const UUID = /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/;

/** A path id: a UUID (lower-cased), or a 404 with the given message. */
export function uuidOr404(raw: string, message: string): string | Response {
  return UUID.test(raw) ? raw.toLowerCase() : notFound(message);
}

/** The JSON object in the request body. An empty body is {}; anything else that is not an object is null. */
export async function readBody(c: Context): Promise<Record<string, unknown> | null> {
  const text = await c.req.text().catch(() => null);
  if (text === null) return null;
  if (text.trim() === "") return {};
  try {
    const parsed: unknown = JSON.parse(text);
    return typeof parsed === "object" && parsed !== null && !Array.isArray(parsed)
      ? (parsed as Record<string, unknown>)
      : null;
  } catch {
    return null;
  }
}

/** A canvas title: missing gives "Untitled canvas"; text is trimmed and must be 1 to 200 characters. Else null. */
export function cleanTitle(raw: unknown): string | null {
  if (raw === undefined || raw === null) return "Untitled canvas";
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  const length = Array.from(trimmed).length;
  return length >= 1 && length <= 200 ? trimmed : null;
}

function hexValue(b: number): number | null {
  if (b >= 0x30 && b <= 0x39) return b - 0x30;
  if (b >= 0x61 && b <= 0x66) return b - 0x61 + 10;
  if (b >= 0x41 && b <= 0x46) return b - 0x41 + 10;
  return null;
}

/** The Worker's percent_decode (Space worker/src/lib.rs): `+` is a space, bad escapes pass through. */
export function percentDecode(input: string): string {
  const bytes = new TextEncoder().encode(input);
  const out: number[] = [];
  let i = 0;
  while (i < bytes.length) {
    const b = bytes[i] as number;
    if (b === 0x2b) {
      out.push(0x20);
      i += 1;
    } else if (b === 0x25 && i + 2 < bytes.length) {
      const high = hexValue(bytes[i + 1] as number);
      const low = hexValue(bytes[i + 2] as number);
      if (high !== null && low !== null) {
        out.push(high * 16 + low);
        i += 3;
      } else {
        out.push(0x25);
        i += 1;
      }
    } else {
      out.push(b);
      i += 1;
    }
  }
  return new TextDecoder().decode(new Uint8Array(out));
}

/**
 * A file name safe for a header and a download: ASCII letters, digits and ` .-_()`, with the path stripped. Anything
 * else becomes `_`. An empty name becomes `attachment`.
 */
export function cleanFileName(raw: string | undefined): string {
  const base = (raw ?? "").split(/[\\/]/).pop()?.trim() ?? "";
  const cleaned = Array.from(base)
    .slice(0, 255)
    .map((c) => (/^[A-Za-z0-9]$/.test(c) || " .-_()".includes(c) ? c : "_"))
    .join("")
    .replace(/^\.+|\.+$/g, "")
    .trim();
  return cleaned === "" ? "attachment" : cleaned;
}

/* ---------- canvas lookup ---------- */

/**
 * The owner's canvas. No row, or an archived canvas (unless includeArchived), is a 404. Personal canvases have no
 * other readers, so there is no access level to check.
 */
export async function loadCanvas(
  ownerId: string,
  rawId: string,
  opts: { includeArchived?: boolean } = {},
): Promise<Canvas | Response> {
  const id = uuidOr404(rawId, NO_CANVAS);
  if (typeof id !== "string") return id;
  const [row] = await db
    .select()
    .from(canvases)
    .where(and(eq(canvases.id, id), eq(canvases.ownerId, ownerId)))
    .limit(1);
  if (!row) return notFound(NO_CANVAS);
  if (row.archivedAt !== null && !opts.includeArchived) return notFound(NO_CANVAS);
  return row;
}

/* ---------- quota ---------- */

/** The bytes of the owner's assets (archived canvases included) and the owner's limit: 1 GB, fixed in code. */
export async function quotaUsage(ownerId: string): Promise<{ usage: number; limit: number }> {
  // Raw SQL: a SUM over a join. The join keeps the sum to the owner's canvases.
  const rows = await db.all<{ used: number }>(sql`SELECT COALESCE(SUM(a.bytes), 0) AS used
       FROM canvas_assets a JOIN canvases c ON c.id = a.canvas_id
       WHERE c.owner_id = ${ownerId}`);
  return { usage: Number(rows[0]?.used ?? 0), limit: DEFAULT_USER_QUOTA_BYTES };
}

/* ---------- views ---------- */

/** A timestamp as ISO 8601. Drizzle returns a Date for a timestamp_ms column. */
export function iso(value: Date | number | string): string {
  return value instanceof Date ? value.toISOString() : new Date(value).toISOString();
}

/** The public shape of a canvas. Personal canvases are always the owner's: home personal, no project, my_access manage. */
export function canvasView(c: Canvas) {
  return {
    id: c.id,
    title: c.title,
    home: "personal",
    owner_id: c.ownerId,
    project_key: null,
    created_by: c.createdBy,
    seq: c.seq,
    created_at: iso(c.createdAt),
    updated_at: iso(c.updatedAt),
    archived: c.archivedAt !== null,
    my_access: "manage",
  };
}

/** The public shape of a canvas asset, with its URL under the API prefix. */
export function assetView(canvasId: string, r: CanvasAsset) {
  return {
    id: r.id,
    sha256: r.sha256,
    mime: r.mime,
    bytes: Number(r.bytes),
    width: Number(r.width),
    height: Number(r.height),
    frame_count: Number(r.frameCount),
    file_name: r.fileName,
    source_url: r.sourceUrl,
    thumbs: Object.keys(r.thumbKeys ?? {})
      .map(Number)
      .sort((a, b) => a - b),
    url: `${API_PREFIX}/canvases/${canvasId}/assets/${r.id}`,
    created_at: iso(r.createdAt),
    media: r.media,
    duration_ms: r.durationMs === null || r.durationMs === undefined ? null : Number(r.durationMs),
    has_audio: r.hasAudio === true,
  };
}
