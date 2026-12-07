import { hashEvent } from "./chain.ts";
import type { AuditEventInput, AuditRecord, AuditStore } from "./types.ts";

/**
 * Appends one event through the store with the hash chain: the store serialises the write and calls back with the
 * last seq and hash, and this computes the next seq and hash over the event's fields.
 */
export async function appendAuditEvent(
  store: AuditStore,
  input: AuditEventInput,
  at: Date,
): Promise<AuditRecord> {
  const event = {
    ...input,
    at,
    detail: input.detail ?? {},
    ip: input.ip ?? null,
    userAgent: input.userAgent ?? null,
    requestId: input.requestId ?? null,
  };
  return store.append(event, async (prevHash, lastSeq) => {
    const seq = lastSeq + 1;
    const hash = await hashEvent(prevHash, {
      seq,
      at: at.toISOString(),
      actorId: input.actorId ?? null,
      area: input.area,
      action: input.action,
      targetKind: input.targetKind,
      targetId: input.targetId,
      scope: input.scope ?? null,
      detail: event.detail,
      ip: event.ip,
      userAgent: event.userAgent,
      requestId: event.requestId,
    });
    return { seq, prevHash, hash };
  });
}
