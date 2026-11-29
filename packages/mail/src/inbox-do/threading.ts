/** Pure threading helpers. No storage or runtime dependencies. */

const PREFIX = /^\s*(?:re|fwd?|fw|aw|sv)\s*:\s*/i;

/** Strip repeated Re:/Fwd:/Fw:/AW:/SV: prefixes (case-insensitive) and trim. */
export function normalizeSubject(subject: string): string {
  let s = subject;
  let prev: string;
  do {
    prev = s;
    s = s.replace(PREFIX, "");
  } while (s !== prev);
  return s.trim();
}

/**
 * Pick the thread for an incoming message. If inReplyTo or any reference matches a
 * stored messageId, reuse that message's thread. Otherwise start a new thread.
 * Subjects are never used for grouping.
 */
export function pickThreadId(
  msg: { inReplyTo?: string | undefined; references: string[] },
  lookup: (messageId: string) => string | undefined,
): string {
  // Most recent references first: they are the closest ancestors in the chain.
  const candidates = [...msg.references].reverse();
  if (msg.inReplyTo) candidates.unshift(msg.inReplyTo);
  for (const candidate of candidates) {
    const threadId = lookup(candidate);
    if (threadId !== undefined) return threadId;
  }
  return crypto.randomUUID();
}
