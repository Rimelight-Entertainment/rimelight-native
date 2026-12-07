import { EmailMessage } from "cloudflare:email";
import type {
  Address,
  AttachmentMeta,
  Draft,
  DraftClaim,
  InboxId,
  MailAuditEvent,
  MailEnv,
  MailHost,
  StoredMessage,
} from "../types.ts";
import {
  MAX_ATTACHMENT_BYTES,
  MAX_ATTACHMENTS,
  MAX_OUTBOUND_BYTES,
  MAX_RECIPIENTS,
  MAX_SEND_ATTEMPTS,
  MAX_SUBJECT_LENGTH,
  SEND_LEASE_MS,
  SENDING_UNAVAILABLE,
} from "./../types.ts";
import { buildMime, type BuildMimeInput, type MimeAttachment } from "./mime.ts";

export type SendMailInput = Omit<BuildMimeInput, "domain">;

/** Records an audit event. A failure is logged and never fails the mail action it describes. */
export async function auditSafely(host: MailHost, e: MailAuditEvent): Promise<void> {
  try {
    await host.audit(e);
  } catch (err) {
    console.error("audit_failed", e.action, err);
  }
}

/** Failure codes that the API maps to HTTP statuses. */
export type OutboundCode =
  | typeof SENDING_UNAVAILABLE
  | "from_not_allowed"
  | "message_too_large"
  | "invalid_attachment"
  | "missing_attachment"
  | "delivery_failed"
  | "lease_lost"
  | "too_many_recipients"
  | "subject_too_long"
  | "too_many_attachments";

export class OutboundError extends Error {
  /** `detail` names the attachment id for attachment errors. */
  constructor(
    readonly code: OutboundCode,
    readonly detail?: string,
  ) {
    super(code);
  }
}

export interface DeliveryFailure {
  address: string;
  error: string;
}

export interface DeliveryResult {
  messageId: string;
  raw: string;
  /** Recipient keys (lowercase addresses) that were delivered by this call. */
  delivered: string[];
  failed: DeliveryFailure[];
}

/** How a failed send attempt is counted. A rate-limited attempt is not counted; it waits for its retry time. */
export interface FailOptions {
  permanent?: boolean | undefined;
  rateLimited?: boolean | undefined;
}

export interface DeliveryOptions {
  /** Recipient keys that already received this message. They are not sent to again. */
  skip?: ReadonlySet<string>;
  /** Called after each delivery. Returning false stops the send with `lease_lost`. */
  onDelivered?: (recipientKey: string) => Promise<boolean>;
}

/** RPC surface of InboxDO used by the send path. */
export interface OutboundStub {
  dueScheduled(now: number): Promise<Draft[]>;
  claimDraft(id: string, leaseMs: number): Promise<DraftClaim>;
  recordDelivered(id: string, token: string, recipientKey: string): Promise<boolean>;
  failDraftSend(id: string, token: string, error: string, opts?: FailOptions): Promise<number | null>;
  finishDraftSend(id: string, token: string): Promise<string[] | null>;
  blobOwned(r2Key: string): Promise<boolean>;
  storeSent(msg: Omit<StoredMessage, "threadId" | "id">): Promise<StoredMessage>;
  noteRecipients(list: Address[], now: number): Promise<void>;
}

export function sendingEnabled(env: MailEnv): boolean {
  return Boolean(env.EMAIL) && env.SENDING_ENABLED === "true";
}

/** Blob keys of one inbox all start with this prefix. */
export function ownedKey(inboxId: InboxId, key: string): boolean {
  return key.startsWith(`att/${inboxId}/`);
}

function inboxStub(env: MailEnv, inboxId: InboxId): OutboundStub {
  return env.INBOX.get(env.INBOX.idFromName(inboxId)) as unknown as OutboundStub;
}

function errorText(err: unknown): string {
  return err instanceof Error ? err.message.slice(0, 200) : "unknown_error";
}

/** Unique recipients across to, cc and bcc, keyed by lowercase address. */
function recipients(input: SendMailInput): [string, string][] {
  const seen = new Map<string, string>();
  for (const r of [...input.to, ...input.cc, ...input.bcc]) {
    const key = r.address.toLowerCase();
    if (!seen.has(key)) seen.set(key, r.address);
  }
  return [...seen.entries()];
}

/**
 * Sends one message to every recipient, one envelope per call, since the raw-MIME EmailMessage
 * takes a single envelope recipient. Each recipient is tried independently: a failure is recorded
 * and the others are still sent. The raw MIME is built once, so all calls carry the same Message-ID.
 */
export async function deliver(
  env: MailEnv,
  host: MailHost,
  inboxId: InboxId,
  input: SendMailInput,
  opts: DeliveryOptions = {},
): Promise<DeliveryResult> {
  if (!sendingEnabled(env) || !env.EMAIL) throw new OutboundError(SENDING_UNAVAILABLE);

  const fromAddress = input.from.address;
  const fromLower = fromAddress.toLowerCase();
  const permitted = host.allowsSendAs
    ? await host.allowsSendAs(inboxId, fromAddress)
    : (await host.sendAsAddresses(inboxId)).some((a: Address) => a.address.toLowerCase() === fromLower);
  if (!permitted) throw new OutboundError("from_not_allowed");

  const at = fromAddress.lastIndexOf("@");
  if (at < 0) throw new OutboundError("from_not_allowed");
  const domain = fromAddress.slice(at + 1);

  // Every limit is checked here, before the first send, so a message over a limit is never partly sent.
  checkLimits(input);
  const { raw, messageId } = buildMime({ ...input, domain });
  // The MIME is ASCII (base64 bodies and encoded words), so string length is the byte length.
  if (raw.length > MAX_OUTBOUND_BYTES) throw new OutboundError("message_too_large");
  // The raw EmailMessage form needs From and Message-ID headers.
  if (!/^From: /m.test(raw) || !/^Message-ID: /m.test(raw)) throw new OutboundError("delivery_failed");

  const delivered: string[] = [];
  const failed: DeliveryFailure[] = [];
  for (const [key, address] of recipients(input)) {
    if (opts.skip?.has(key)) continue;
    try {
      await env.EMAIL.send(new EmailMessage(fromAddress, address, raw));
    } catch (err) {
      failed.push({ address, error: sendErrorCode(err) });
      continue;
    }
    delivered.push(key);
    if (opts.onDelivered && !(await opts.onDelivered(key))) throw new OutboundError("lease_lost");
  }
  if (delivered.length > 0) {
    // Only delivered recipients become suggestions. A failure here must not fail the send.
    try {
      await inboxStub(env, inboxId).noteRecipients(deliveredAddresses(input, delivered), Date.now());
    } catch (err) {
      console.error("note_recipients_failed", err);
    }
  }
  return { messageId, raw, delivered, failed };
}

/** Sends to every recipient. Throws `delivery_failed` when any recipient was not reached. */
export async function sendMail(
  env: MailEnv,
  host: MailHost,
  inboxId: InboxId,
  input: SendMailInput,
): Promise<{ messageId: string; raw: string }> {
  const result = await deliver(env, host, inboxId, input);
  if (result.failed.length > 0) throw new OutboundError("delivery_failed");
  return { messageId: result.messageId, raw: result.raw };
}

/** Deletes blobs, ignoring individual failures. */
export async function deleteBlobs(env: MailEnv, keys: string[]): Promise<void> {
  await Promise.allSettled(keys.map((key) => env.MAIL_BLOB.delete(key)));
}

/**
 * Checks that every attachment reference belongs to this inbox: an upload, or an attachment of one
 * of its messages or drafts. Used when a draft is saved, when it is sent, and for /send.
 */
export async function checkAttachmentRefs(
  stub: Pick<OutboundStub, "blobOwned">,
  inboxId: InboxId,
  metas: AttachmentMeta[],
): Promise<void> {
  if (metas.length > MAX_ATTACHMENTS) throw new OutboundError("too_many_attachments");
  if (metas.reduce((total, a) => total + a.size, 0) > MAX_ATTACHMENT_BYTES) {
    throw new OutboundError("message_too_large");
  }
  for (const a of metas) {
    if (!ownedKey(inboxId, a.r2Key) || !(await stub.blobOwned(a.r2Key))) {
      throw new OutboundError("invalid_attachment", a.id);
    }
  }
}

/** Checks the references, then loads the attachment bytes for sending. */
export async function loadAttachments(
  env: MailEnv,
  stub: Pick<OutboundStub, "blobOwned">,
  inboxId: InboxId,
  metas: AttachmentMeta[],
): Promise<MimeAttachment[]> {
  await checkAttachmentRefs(stub, inboxId, metas);
  return Promise.all(
    metas.map(async (a) => {
      const obj = await env.MAIL_BLOB.get(a.r2Key);
      if (!obj) throw new OutboundError("missing_attachment", a.id);
      return {
        filename: a.filename,
        mimeType: a.mimeType,
        content: new Uint8Array(await obj.arrayBuffer()),
        contentId: a.contentId,
      };
    }),
  );
}

/**
 * Records a message that was just sent: stores the raw MIME and attachment bytes
 * in MAIL_BLOB, then saves the message to the inbox's "sent" folder.
 */
export async function recordSent(
  env: MailEnv,
  inboxId: InboxId,
  input: SendMailInput,
  result: { messageId: string; raw: string },
): Promise<StoredMessage> {
  const now = Date.now();
  const rawR2Key = `raw/${inboxId}/${crypto.randomUUID()}.eml`;
  await env.MAIL_BLOB.put(rawR2Key, result.raw, { httpMetadata: { contentType: "message/rfc822" } });

  const attachments: AttachmentMeta[] = await Promise.all(
    input.attachments.map(async (a) => {
      const id = crypto.randomUUID();
      const r2Key = `att/${inboxId}/${id}`;
      await env.MAIL_BLOB.put(r2Key, a.content, { httpMetadata: { contentType: a.mimeType } });
      return {
        id,
        filename: a.filename,
        mimeType: a.mimeType,
        size: a.content.byteLength,
        contentId: a.contentId,
        r2Key,
      };
    }),
  );

  return inboxStub(env, inboxId).storeSent({
    inboxId,
    messageId: result.messageId,
    inReplyTo: input.inReplyTo,
    references: input.references,
    from: input.from,
    to: input.to,
    cc: input.cc,
    bcc: input.bcc,
    subject: input.subject,
    snippet: input.textBody.slice(0, 160),
    textBody: input.textBody,
    htmlBody: input.htmlBody,
    date: now,
    receivedAt: now,
    folder: "sent",
    labels: [],
    read: true,
    starred: false,
    attachments,
    rawR2Key,
    calendar: input.calendar ? true : undefined,
  });
}

/** Saves the Sent copy. A failure is logged and reported as a warning, since the mail has gone out. */
export async function recordSentOrWarn(
  env: MailEnv,
  inboxId: InboxId,
  input: SendMailInput,
  result: { messageId: string; raw: string },
): Promise<{ sentId?: string; warning?: string | undefined }> {
  try {
    const sent = await recordSent(env, inboxId, input, result);
    return { sentId: sent.id };
  } catch (err) {
    console.error("record_sent_failed", err);
    return { warning: "saved_to_sent_failed" };
  }
}

export type DraftSendOutcome =
  | { status: "sent"; messageId: string; sentId?: string | undefined; warning?: string | undefined }
  | {
      status: "partial";
      messageId: string;
      delivered: string[];
      failed: DeliveryFailure[];
      attempts: number;
      exhausted: boolean;
    }
  | { status: "failed"; error: string; attempts: number | null }
  | { status: "not_found" | "exhausted" | "busy" };

/**
 * Sends a stored draft once. The draft's send lease is taken atomically first, so overlapping
 * callers cannot both send it. Recipients that already received it are skipped on retry.
 *
 * Outcomes:
 * - sent: every recipient was reached. The draft is deleted, which is the sent marker.
 * - partial: some recipients were not reached. The draft is kept with `sendError` and retried
 *   later. After MAX_SEND_ATTEMPTS failures it is never retried, and the Sent copy records what went out.
 * - failed: a non-delivery problem (bad attachment, sender not allowed). Counted as an attempt.
 *
 * Each outcome is audited: mail.send.sent, mail.send.failed, mail.send.rate_limited (not counted) and
 * mail.send.given_up (retries used up). `actorId` is the user who asked for the send: the caller, or the draft's
 * author for a scheduled send (null for a draft saved before authorId existed).
 */
export async function sendDraft(
  env: MailEnv,
  host: MailHost,
  inboxId: InboxId,
  draftId: string,
  actorId: string | null = null,
): Promise<DraftSendOutcome> {
  if (!sendingEnabled(env)) throw new OutboundError(SENDING_UNAVAILABLE);
  const stub = inboxStub(env, inboxId);

  const claim = await stub.claimDraft(draftId, SEND_LEASE_MS);
  if (!claim.ok) return { status: claim.reason };
  const { draft, token } = claim;

  const audit = (action: string, detail: Record<string, unknown>) =>
    auditSafely(host, { inboxId, actorId, action, targetKind: "draft", targetId: draft.id, detail });
  // `attempts` is the count the store returned, or null when this call no longer holds the lease.
  const recordFailure = async (error: string, attempts: number | null, rateLimited: boolean): Promise<void> => {
    const detail = { error, attempt: attempts };
    await audit(rateLimited ? "mail.send.rate_limited" : "mail.send.failed", detail);
    if (attempts !== null && attempts >= MAX_SEND_ATTEMPTS) await audit("mail.send.given_up", detail);
  };

  const fail = async (error: string): Promise<DraftSendOutcome> => {
    const rateLimited = isRateLimitError(error);
    const attempts = await stub.failDraftSend(draft.id, token, error, {
      permanent: isPermanentFailure(error),
      rateLimited,
    });
    await recordFailure(error, attempts, rateLimited);
    return { status: "failed", error, attempts };
  };

  let attachments: MimeAttachment[];
  try {
    attachments = await loadAttachments(env, stub, inboxId, draft.attachments);
  } catch (err) {
    return fail(errorCode(err));
  }

  const input: SendMailInput = {
    from: draft.from,
    to: draft.to,
    cc: draft.cc,
    bcc: draft.bcc,
    subject: draft.subject,
    htmlBody: draft.htmlBody,
    textBody: draft.textBody,
    inReplyTo: draft.inReplyTo,
    references: draft.references,
    attachments,
    messageId: claim.messageId,
  };

  let result: DeliveryResult;
  try {
    result = await deliver(env, host, inboxId, input, {
      skip: new Set(claim.delivered),
      onDelivered: (key) => stub.recordDelivered(draft.id, token, key),
    });
  } catch (err) {
    return fail(errorCode(err));
  }

  if (result.failed.length > 0) {
    const error = `delivery_failed: ${result.failed.map((f) => `${f.address} ${f.error}`).join(", ")}`.slice(0, 500);
    const permanent = result.failed.every((f) => isPermanentSendError(f.error));
    const rateLimited = result.failed.every((f) => isRateLimitError(f.error));
    const counted = await stub.failDraftSend(draft.id, token, error, { permanent, rateLimited });
    const attempts = counted ?? 0;
    const exhausted = attempts >= MAX_SEND_ATTEMPTS;
    const delivered = [...claim.delivered, ...result.delivered];
    await recordFailure(error, counted, rateLimited);
    if (exhausted && result.delivered.length + claim.delivered.length > 0) {
      // Retries are used up but some recipients have the mail: keep a Sent copy of it.
      await recordSentOrWarn(env, inboxId, input, result);
    }
    return { status: "partial", messageId: result.messageId, delivered, failed: result.failed, attempts, exhausted };
  }

  const orphans = await stub.finishDraftSend(draft.id, token);
  if (orphans) await deleteBlobs(env, orphans);
  const saved = await recordSentOrWarn(env, inboxId, input, result);
  const warning = orphans === null ? "draft_lease_lost" : saved.warning;
  await audit("mail.send.sent", {
    messageId: result.messageId,
    sentId: saved.sentId ?? null,
    recipients: claim.delivered.length + result.delivered.length,
    attachmentCount: attachments.length,
    bytes: attachments.reduce((total, a) => total + a.content.byteLength, 0),
  });
  return { status: "sent", messageId: result.messageId, sentId: saved.sentId, warning };
}

function errorCode(err: unknown): string {
  return err instanceof OutboundError ? err.code : errorText(err);
}

/**
 * Sends every scheduled draft whose time has come, from the draft's own sender. Each draft is
 * claimed first, so overlapping runs skip drafts another run is sending. A failure on one draft
 * is logged and does not stop the rest.
 */
export async function runScheduled(env: MailEnv, host: MailHost, inboxIds: InboxId[], now: number): Promise<void> {
  if (!sendingEnabled(env)) return;

  for (const inboxId of inboxIds) {
    let due: Draft[];
    try {
      due = await inboxStub(env, inboxId).dueScheduled(now);
    } catch {
      continue;
    }
    for (const draft of due) {
      try {
        // The scheduler has no user of its own: the send is recorded as the user who scheduled the draft.
        await sendDraft(env, host, inboxId, draft.id, draft.authorId);
      } catch (err) {
        console.error("scheduled_send_failed", draft.id, err);
      }
    }
  }
}

/** The addresses for delivered recipient keys, keeping the name each was sent with. */
function deliveredAddresses(input: SendMailInput, keys: string[]): Address[] {
  const wanted = new Set(keys);
  const out: Address[] = [];
  const seen = new Set<string>();
  for (const r of [...input.to, ...input.cc, ...input.bcc]) {
    const key = r.address.toLowerCase();
    if (wanted.has(key) && !seen.has(key)) {
      seen.add(key);
      out.push({ address: r.address, name: r.name });
    }
  }
  return out;
}

/** Send-binding error codes that fail the same way on every retry. Retrying them wastes attempts. */
const PERMANENT_SEND_ERRORS: ReadonlySet<string> = new Set([
  "E_RECIPIENT_PLAN_RESTRICTED",
  "E_RECIPIENT_NOT_ALLOWED",
  "E_TOO_MANY_RECIPIENTS",
  "E_CONTENT_TOO_LARGE",
  "E_SENDER_DOMAIN_NOT_CONFIGURED",
  "E_SENDER_NOT_VERIFIED",
  "E_RECIPIENT_SUPPRESSED",
]);

/** Whether a recorded send error code will fail the same way when the send is retried. */
export function isPermanentSendError(code: string): boolean {
  return PERMANENT_SEND_ERRORS.has(code);
}

/**
 * The code of a failed send: the E_ code the binding reports (on `code` or in the message), else the
 * message. Rate-limit codes (E_RATE_LIMIT_EXCEEDED, E_DAILY_LIMIT_EXCEEDED) come through unchanged,
 * so the caller can retry them later.
 */
export function sendErrorCode(err: unknown): string {
  const named = (err as { code?: unknown } | null)?.code;
  if (typeof named === "string" && /^E_[A-Z_]+$/.test(named)) return named;
  const match = /E_[A-Z_]+/.exec(err instanceof Error ? err.message : "");
  return match ? match[0] : errorText(err);
}

/** Send limit errors. They pass on their own, so a retry later can succeed and they do not count as attempts. */
const RATE_LIMIT_ERRORS: ReadonlySet<string> = new Set(["E_RATE_LIMIT_EXCEEDED", "E_DAILY_LIMIT_EXCEEDED"]);

export function isRateLimitError(code: string): boolean {
  return RATE_LIMIT_ERRORS.has(code);
}

/**
 * Checks the Cloudflare limits that can be known before sending: recipients (after de-duplication),
 * subject length, attachment count and raw attachment bytes. Throws OutboundError on the first failure.
 * It runs before the first send, so a message over a limit is never partly sent.
 */
export function checkLimits(input: SendMailInput): void {
  if (recipients(input).length > MAX_RECIPIENTS) throw new OutboundError("too_many_recipients");
  if (input.subject.length > MAX_SUBJECT_LENGTH) throw new OutboundError("subject_too_long");
  if (input.attachments.length > MAX_ATTACHMENTS) throw new OutboundError("too_many_attachments");
  const attachmentBytes = input.attachments.reduce((total, a) => total + a.content.byteLength, 0);
  if (attachmentBytes > MAX_ATTACHMENT_BYTES) throw new OutboundError("message_too_large");
}

/** Failure codes for a draft that will fail the same way on every retry (send errors or local checks). */
export function isPermanentFailure(code: string): boolean {
  return (
    isPermanentSendError(code) ||
    ["too_many_recipients", "subject_too_long", "too_many_attachments", "message_too_large", "invalid_attachment", "missing_attachment", "from_not_allowed"].includes(code)
  );
}
