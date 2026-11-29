import type { FaultPoint, InboxId, MailEnv, MailHost, StoredMessage } from "../types.ts";
import type { PlaceholderInput, PlaceholderResult } from "../inbox-do/index.ts";
import { deleteBlobs } from "../outbound/index.ts";
import { parseAuthResults, spamVerdict } from "./auth.ts";
import { type DeliveryHead, readDeliveryHead } from "./parse.ts";

/** RPC surface of the inbox Durable Object used by the inbound handler. */
interface InboxStub {
  recordInboundDuplicate(deliveryKey: string, address: string): Promise<StoredMessage | null>;
  reserveBlob(r2Key: string, deliveryKey: string): Promise<void>;
  storePlaceholder(input: PlaceholderInput): Promise<PlaceholderResult>;
  forgetBlobs(r2Keys: string[]): Promise<void>;
  claimNotify(id: string): Promise<boolean>;
}

/**
 * Test hook. Called at each inbound point; a test throws from it to cut the run short. The email
 * handler never passes one, so production code cannot trigger it.
 */
export type InboundFault = (point: FaultPoint) => void;

function inboxStub(env: MailEnv, inboxId: InboxId): InboxStub {
  return env.INBOX.get(env.INBOX.idFromName(inboxId)) as unknown as InboxStub;
}

/**
 * Handles an incoming email. Before the mail is accepted, only cheap work runs: the recipients are
 * resolved, the headers are read (bounded), the raw message is streamed to R2 once per new inbox, and
 * each inbox gets a placeholder that the parse alarm completes later. Nothing is parsed here.
 *
 * The mail is accepted only after every inbox holds a placeholder. Any failure before that is rethrown,
 * so the sender's server retries. A retry is safe: an inbox that already holds the delivery only
 * records the envelope address, and the blobs of an earlier cut-short run are removed.
 *
 * A notification is sent once per message, from the placeholder. A failure there is logged, never thrown.
 */
export async function handleEmail(
  message: ForwardableEmailMessage,
  env: MailEnv,
  host: MailHost,
  fault?: InboundFault,
): Promise<void> {
  const inboxIds = await host.resolveRecipient(message.to);
  if (inboxIds.length === 0) {
    message.setReject("Unknown recipient");
    return;
  }

  const envelope = message.to.trim().toLowerCase();
  const head = readDeliveryHead(message.headers);
  const deliveryKey = head.messageId ? `mid:${head.messageId}` : await identityKey(envelope, message.rawSize, head);
  const auth = parseAuthResults(head.authResults);

  // 1. Inboxes that already hold this delivery only record the envelope address.
  const fresh: InboxId[] = [];
  for (const inboxId of inboxIds) {
    const stub = inboxStub(env, inboxId);
    const existing = await stub.recordInboundDuplicate(deliveryKey, envelope);
    if (existing) await announce(host, stub, inboxId, existing);
    else fresh.push(inboxId);
  }
  if (fresh.length === 0) return;

  // 2. Raw copies. The first is streamed from the message; each other inbox gets a streamed copy of it.
  //    Every copy is reserved first, so a cut-short run leaves a record that the retry can clean up.
  const rawKeys = new Map<InboxId, string>();
  let source: string | null = null;
  for (const inboxId of fresh) {
    const key = `raw/${inboxId}/${crypto.randomUUID()}.eml`;
    await inboxStub(env, inboxId).reserveBlob(key, deliveryKey);
    if (source === null) {
      await putStream(env, key, message.raw, message.rawSize);
      source = key;
    } else {
      await copyObject(env, source, key);
    }
    rawKeys.set(inboxId, key);
  }
  fault?.("after_raw_put");

  // 3. Placeholders, one per new inbox. Each raw copy is either referenced by its placeholder, or deleted.
  let placed = false;
  for (const inboxId of fresh) {
    const stub = inboxStub(env, inboxId);
    const rawR2Key = rawKeys.get(inboxId)!;
    const result = await stub.storePlaceholder({
      ...placeholderFields(head, envelope, spamVerdict(auth), rawR2Key, inboxId),
      deliveryKey,
      watcherKeys: await watchersOf(host, inboxId),
    });
    if (result.staleKeys.length > 0) {
      await deleteBlobs(env, result.staleKeys);
      await stub.forgetBlobs(result.staleKeys);
    }
    if (!result.duplicate && !placed) {
      placed = true;
      fault?.("after_first_placeholder");
    }
    await announce(host, stub, inboxId, result.message);
  }
}

/** Sends the one-time notification for a message, unless it is spam or was already announced. Never throws. */
async function announce(host: MailHost, stub: InboxStub, inboxId: InboxId, message: StoredMessage): Promise<void> {
  if (message.folder === "spam") return;
  try {
    if (!(await stub.claimNotify(message.id))) return;
    await host.onStored?.(inboxId, message);
  } catch (err) {
    console.error("on_stored_failed", inboxId, err);
  }
}

async function watchersOf(host: MailHost, inboxId: InboxId): Promise<string[]> {
  try {
    return [...new Set((await host.watchers?.(inboxId)) ?? [])];
  } catch (err) {
    console.error("watchers_failed", inboxId, err);
    return [];
  }
}

/** The placeholder fields that come from the headers and the envelope. Bodies, attachments and calendar come later. */
function placeholderFields(
  head: DeliveryHead,
  envelope: string,
  spamReason: string | undefined,
  rawR2Key: string,
  inboxId: InboxId,
): Omit<PlaceholderInput, "deliveryKey" | "watcherKeys"> {
  return {
    inboxId,
    messageId: head.messageId,
    inReplyTo: head.inReplyTo,
    references: head.references,
    from: head.from,
    to: head.to,
    cc: head.cc,
    bcc: [],
    subject: head.subject,
    snippet: "",
    date: head.date ?? Date.now(),
    receivedAt: Date.now(),
    labels: [],
    read: false,
    starred: false,
    attachments: [],
    rawR2Key,
    auth: parseAuthResults(head.authResults),
    spamReason,
    deliveredTo: [envelope],
  };
}

/**
 * Dedupe key for a message with no Message-ID: a digest of the envelope, the raw size and the raw
 * From, To, Subject and Date values. A retry of the same delivery gives the same key. Two different
 * messages with the same envelope, size and those four header values share a key and are kept once.
 */
async function identityKey(envelope: string, rawSize: number, head: DeliveryHead): Promise<string> {
  const bytes = new TextEncoder().encode(`${envelope}\n${rawSize}\n${head.identity}`);
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return `sx:${Array.from(digest, (b) => b.toString(16).padStart(2, "0")).join("")}`;
}

/**
 * Streams a body into R2 with a known length, so it is never buffered. If the put fails, the body
 * is aborted, so the pipe does not stall. A source error (such as a size mismatch) rejects the call.
 */
async function putStream(env: MailEnv, key: string, body: ReadableStream, size: number): Promise<void> {
  const fixed = new FixedLengthStream(size);
  const abort = new AbortController();
  const piped = body.pipeTo(fixed.writable, { signal: abort.signal });
  piped.catch(() => {});
  try {
    await env.MAIL_BLOB.put(key, fixed.readable, { httpMetadata: { contentType: "message/rfc822" } });
  } catch (err) {
    abort.abort(err);
    throw err;
  }
  await piped;
}

/** Copies a raw object to a new key by streaming it through R2, without buffering it. */
async function copyObject(env: MailEnv, fromKey: string, toKey: string): Promise<void> {
  const source = await env.MAIL_BLOB.get(fromKey);
  if (!source) throw new Error("raw_source_missing");
  await putStream(env, toKey, source.body, source.size);
}
