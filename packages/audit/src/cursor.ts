/**
 * Keyset cursors for audit pages. A cursor encodes the (at, id) of the last event on a page, so events that share
 * an `at` instant are never skipped or repeated: the id breaks the tie.
 */

export type AuditCursor = { at: string; id: string };

/** base64url of `${at}|${id}`. */
export function encodeCursor(c: AuditCursor): string {
  const bytes = new TextEncoder().encode(`${c.at}|${c.id}`);
  let binary = "";
  for (const b of bytes) binary += String.fromCharCode(b);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** Inverse of encodeCursor; null when the value is not a well-formed cursor. */
export function decodeCursor(raw: string): AuditCursor | null {
  if (!/^[A-Za-z0-9_-]+$/.test(raw)) return null;
  const b64 = raw.replace(/-/g, "+").replace(/_/g, "/");
  const padded = b64 + "=".repeat((4 - (b64.length % 4)) % 4);
  let text: string;
  try {
    const binary = atob(padded);
    const bytes = Uint8Array.from(binary, (ch) => ch.charCodeAt(0));
    text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: false }).decode(bytes);
  } catch {
    return null;
  }
  const sep = text.indexOf("|");
  if (sep <= 0 || sep === text.length - 1) return null;
  const at = text.slice(0, sep);
  const id = text.slice(sep + 1);
  if (Number.isNaN(Date.parse(at))) return null;
  return { at, id };
}

/**
 * The `next` cursor for a page: the (at, id) of its last event when the page is full, so a further page may exist;
 * null when the page is short (end of the log).
 */
export function nextCursor(
  events: ReadonlyArray<{ at: string; id: string }>,
  limit: number,
): string | null {
  if (events.length === 0 || events.length < limit) return null;
  const last = events[events.length - 1]!;
  return encodeCursor({ at: last.at, id: last.id });
}
