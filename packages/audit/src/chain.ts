import type { AuditRecord, AuditStore } from "./types.ts";

export const GENESIS_HASH = "0".repeat(64);

/** The hashed fields of an event. `at` is the ISO string stored with the row. */
export type ChainFields = {
  seq: number;
  at: string;
  actorId: string | null;
  area: string;
  action: string;
  targetKind: string;
  targetId: string;
  scope: string | null;
  detail: Record<string, unknown>;
  ip: string | null;
  userAgent: string | null;
  requestId: string | null;
};

/** Sorts object keys recursively so the same content always serialises the same way (jsonb may reorder keys). */
function sortKeys(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(sortKeys);
  if (value !== null && typeof value === "object") {
    const out: Record<string, unknown> = {};
    for (const key of Object.keys(value).sort()) {
      const v = (value as Record<string, unknown>)[key];
      if (v !== undefined) out[key] = sortKeys(v);
    }
    return out;
  }
  return value;
}

/** Deterministic JSON of the hashed fields: keys sorted, undefined dropped, nulls kept. */
export function canonical(fields: ChainFields): string {
  return JSON.stringify(
    sortKeys({
      seq: fields.seq,
      at: fields.at,
      actorId: fields.actorId ?? null,
      area: fields.area,
      action: fields.action,
      targetKind: fields.targetKind,
      targetId: fields.targetId,
      scope: fields.scope ?? null,
      detail: fields.detail ?? {},
      ip: fields.ip ?? null,
      userAgent: fields.userAgent ?? null,
      requestId: fields.requestId ?? null,
    }),
  );
}

function toHex(buffer: ArrayBuffer): string {
  return Array.from(new Uint8Array(buffer), (b) => b.toString(16).padStart(2, "0")).join("");
}

/** SHA-256 hex of prevHash followed by the canonical form of the event. */
export async function hashEvent(prevHash: string, fields: ChainFields): Promise<string> {
  const data = new TextEncoder().encode(prevHash + canonical(fields));
  return toHex(await crypto.subtle.digest("SHA-256", data));
}

export type VerifyResult = { ok: boolean; checked: number; firstBadSeq: number | null };

/**
 * Walks the whole chain in seq order. For each event it checks that prevHash is the previous event's hash, that seq
 * is contiguous, and that the stored hash matches a recomputation over the stored fields. A changed, removed or
 * reordered event shows up as the first bad seq.
 *
 * Purge deletes a prefix of the log (events older than a cutoff). The first retained event therefore anchors the
 * walk: when its seq is above 1 its stored prevHash is trusted, and the purge itself is audited (audit.purge) and
 * archived beforehand. Everything after the anchor is verified.
 */
export async function verifyChain(
  store: AuditStore,
  opts: { batch?: number } = {},
): Promise<VerifyResult> {
  const batch = opts.batch ?? 500;
  let prevHash: string | null = null;
  let prevSeq = 0;
  let checked = 0;
  for (;;) {
    const rows: AuditRecord[] = await store.chain(prevSeq, batch);
    if (rows.length === 0) break;
    for (const r of rows) {
      if (prevHash === null) {
        // Anchor: the log starts at genesis (seq 1, zero prevHash) or after a purge (any higher seq).
        if (r.seq === 1 && r.prevHash !== GENESIS_HASH)
          return { ok: false, checked, firstBadSeq: 1 };
        prevHash = r.prevHash;
        prevSeq = r.seq - 1;
      }
      const expectedSeq = prevSeq + 1;
      if (r.seq !== expectedSeq || r.prevHash !== prevHash) {
        return { ok: false, checked, firstBadSeq: expectedSeq };
      }
      const hash = await hashEvent(prevHash, {
        seq: r.seq,
        at: r.at,
        actorId: r.actor?.id ?? null,
        area: r.area,
        action: r.action,
        targetKind: r.targetKind,
        targetId: r.targetId,
        scope: r.scope,
        detail: r.detail,
        ip: r.ip,
        userAgent: r.userAgent,
        requestId: r.requestId,
      });
      if (hash !== r.hash) return { ok: false, checked, firstBadSeq: r.seq };
      prevHash = r.hash;
      prevSeq = r.seq;
      checked += 1;
    }
    if (rows.length < batch) break;
  }
  return { ok: true, checked, firstBadSeq: null };
}
