import { Hono, type Context, type MiddlewareHandler } from "hono";
import { z } from "zod";
import type { InboxDO } from "../inbox-do/index.ts";
import type { MailEventsDO } from "../events/index.ts";
import { parseMime } from "../inbound/parse.ts";
import { buildReply, buildRequest, CalendarError, parseInvite, type InviteAttendee, type ParsedInvite } from "../calendar/index.ts";
import {
  auditSafely,
  checkAttachmentRefs,
  deleteBlobs,
  type DeliveryResult,
  deliver,
  loadAttachments,
  OutboundError,
  type OutboundCode,
  recordSentOrWarn,
  sendDraft,
  sendingEnabled,
  type SendMailInput,
} from "../outbound/index.ts";
import type {
  Address,
  AttachmentMeta,
  Draft,
  InboxId,
  MailAuditEvent,
  MailEnv,
  MailEvent,
  MailHost,
  SystemFolder,
} from "../types.ts";
import { MAX_OUTBOUND_BYTES, SENDING_UNAVAILABLE } from "../types.ts";

export interface MailApiOptions {
  host: MailHost;
  /** The inboxes the current user may see. */
  listInboxes(c: MailContext): Promise<{ id: InboxId; address: Address; kind: string }[]>;
  /** Whether the current user may access an inbox. Every /inboxes/:id route checks this first. */
  canAccess(c: MailContext, inboxId: InboxId): Promise<boolean>;
  /** Stable key for the current user, used to address their MailEventsDO. */
  userKey(c: MailContext): string;
  /**
   * Optional. User keys, besides the acting user, that should hear about changes to an inbox
   * (other people who can open it). Without it only the acting user is notified.
   */
  /**
   * Optional. Staff directory search for the contacts list. Its results are merged after the stored
   * contacts, without duplicates. If it fails, only the stored contacts are returned.
   */
  directory?(inboxId: InboxId, query: string, limit: number): Promise<Address[]>;
  watchers?(inboxId: InboxId): Promise<string[]>;
}

export type MailContext = Context<{ Bindings: MailEnv }>;

/** A failure that becomes a JSON response with the given status. */
class ApiError extends Error {
  constructor(
    readonly status: 400 | 402 | 403 | 404 | 409 | 413 | 500 | 502 | 503,
    readonly body: Record<string, unknown>,
  ) {
    super(typeof body["error"] === "string" ? body["error"] : "error");
  }
}

const FOLDERS = ["inbox", "sent", "drafts", "scheduled", "archive", "spam", "trash"] as const satisfies readonly SystemFolder[];

const addressSchema = z.object({ name: z.string().optional(), address: z.string().min(1) });
const attachmentSchema = z.object({
  id: z.string(),
  filename: z.string(),
  mimeType: z.string(),
  size: z.number().int().nonnegative(),
  contentId: z.string().optional(),
  r2Key: z.string(),
});

const draftBodySchema = z.object({
  from: addressSchema,
  to: z.array(addressSchema).default([]),
  cc: z.array(addressSchema).default([]),
  bcc: z.array(addressSchema).default([]),
  subject: z.string().default(""),
  htmlBody: z.string().default(""),
  textBody: z.string().default(""),
  inReplyTo: z.string().optional(),
  references: z.array(z.string()).default([]),
  attachments: z.array(attachmentSchema).default([]),
  scheduledAt: z.number().optional(),
});

const calendarSchema = z.object({
  method: z.enum(["REQUEST", "REPLY", "CANCEL"]),
  ics: z.string(),
});

const sendInputSchema = z.object({
  from: addressSchema,
  to: z.array(addressSchema).min(1),
  cc: z.array(addressSchema).default([]),
  bcc: z.array(addressSchema).default([]),
  subject: z.string().default(""),
  htmlBody: z.string().default(""),
  textBody: z.string().default(""),
  inReplyTo: z.string().optional(),
  references: z.array(z.string()).default([]),
  attachments: z.array(attachmentSchema).default([]),
  calendar: calendarSchema.optional(),
});

const sendBodySchema = z.union([z.object({ draftId: z.string().min(1) }), sendInputSchema]);

const patchBodySchema = z.object({
  ids: z.array(z.string()).min(1),
  patch: z.object({
    read: z.boolean().optional(),
    starred: z.boolean().optional(),
    folder: z.enum(FOLDERS).optional(),
    addLabels: z.array(z.string()).optional(),
    removeLabels: z.array(z.string()).optional(),
  }),
});

const idsBodySchema = z.object({ ids: z.array(z.string()).min(1) });
const signatureSchema = z.object({ html: z.string(), text: z.string() });
const labelSchema = z.object({ name: z.string().min(1), color: z.string() });
const labelNameSchema = z.object({ name: z.string().min(1) });
const blockSchema = z.object({ pattern: z.string().min(1) });

const threadsQuerySchema = z.object({
  folder: z.enum(FOLDERS).optional(),
  label: z.string().optional(),
  limit: z.coerce.number().int().min(1).max(200).default(50),
  before: z.coerce.number().optional(),
});

const contactsQuerySchema = z.object({
  q: z.string().default(""),
  limit: z.coerce.number().int().min(1).max(100).default(20),
});
const contactSaveSchema = z.object({
  address: z.string().trim().min(3).max(320),
  name: z.string().max(200).default(""),
});
const contactDeleteSchema = z.object({ address: z.string().trim().min(3).max(320) });
const rsvpBodySchema = z.object({ status: z.enum(["ACCEPTED", "TENTATIVE", "DECLINED"]) });
const invitesBodySchema = z.object({
  from: addressSchema,
  to: z.array(addressSchema).min(1),
  summary: z.string().min(1).max(500),
  start: z.string(),
  end: z.string(),
  location: z.string().max(500).optional(),
  description: z.string().max(10000).optional(),
});

/** The text/calendar part of a stored message's raw MIME, or undefined. */
async function calendarText(env: MailEnv, rawR2Key: string): Promise<string | undefined> {
  const obj = await env.MAIL_BLOB.get(rawR2Key);
  if (!obj) return undefined;
  const parsed = await parseMime(await obj.arrayBuffer());
  const part = parsed.attachments.find((a) => a.mimeType.toLowerCase() === "text/calendar");
  return part ? new TextDecoder().decode(part.content) : undefined;
}

/**
 * What an audit event says about a send: addresses only (no names), the subject, and the attachment count and bytes.
 * Bodies and attachment contents never go in.
 */
function sendSummary(
  s: { from: Address; to: Address[]; cc: Address[]; bcc: Address[]; subject: string },
  attachmentCount: number,
  bytes: number,
): Record<string, unknown> {
  return {
    from: s.from.address,
    to: s.to.map((a) => a.address),
    cc: s.cc.map((a) => a.address),
    bcc: s.bcc.map((a) => a.address),
    subject: s.subject,
    attachmentCount,
    bytes,
  };
}

/** The invite attendee that is one of the inbox's send-as addresses, if any. */
function invitedAttendee(invite: ParsedInvite, sendAs: Address[]): InviteAttendee | undefined {
  const mine = new Set(sendAs.map((a) => a.address.toLowerCase()));
  return invite.attendees.find((a) => mine.has(a.address.toLowerCase()));
}

type InboxStub = DurableObjectStub<InboxDO>;
type EventsStub = DurableObjectStub<MailEventsDO>;

function inboxStub(env: MailEnv, inboxId: InboxId): InboxStub {
  return env.INBOX.get(env.INBOX.idFromName(inboxId)) as unknown as InboxStub;
}

function eventsStub(env: MailEnv, userKey: string): EventsStub | undefined {
  if (!env.MAIL_EVENTS) return undefined;
  return env.MAIL_EVENTS.get(env.MAIL_EVENTS.idFromName(userKey)) as unknown as EventsStub;
}

/** Parse a JSON body against a zod schema, or fail with 400. */
async function readBody<S extends z.ZodType>(c: MailContext, schema: S): Promise<z.output<S>> {
  const json: unknown = await c.req.json().catch(() => undefined);
  const parsed = schema.safeParse(json);
  if (!parsed.success) throw new ApiError(400, { error: "invalid_body", issues: parsed.error.issues });
  return parsed.data as z.output<S>;
}

function parseQuery<S extends z.ZodType>(c: MailContext, schema: S): z.output<S> {
  const parsed = schema.safeParse(c.req.query());
  if (!parsed.success) throw new ApiError(400, { error: "invalid_query", issues: parsed.error.issues });
  return parsed.data as z.output<S>;
}

/** HTTP status for each outbound failure code. */
function outboundStatus(code: OutboundCode): 400 | 402 | 403 | 409 | 413 | 502 {
  switch (code) {
    case SENDING_UNAVAILABLE:
      return 402;
    case "from_not_allowed":
      return 403;
    case "message_too_large":
      return 413;
    case "invalid_attachment":
    case "missing_attachment":
      return 400;
    case "lease_lost":
      return 409;
    case "too_many_recipients":
    case "subject_too_long":
    case "too_many_attachments":
      return 400;
    case "delivery_failed":
      return 502;
  }
}

const OUTBOUND_CODES: readonly string[] = [
  SENDING_UNAVAILABLE,
  "from_not_allowed",
  "message_too_large",
  "invalid_attachment",
  "missing_attachment",
  "delivery_failed",
  "lease_lost",
  "too_many_recipients",
  "subject_too_long",
  "too_many_attachments",
];

/** Response body for an outbound failure. Attachment errors name the attachment id. */
function outboundBody(err: OutboundError): Record<string, unknown> {
  return err.detail !== undefined ? { error: err.code, id: err.detail } : { error: err.code };
}

/** Content types that a browser would render as a document. Served as opaque bytes instead. */
const ACTIVE_TYPES = /^(text\/html|application\/xhtml\+xml|image\/svg\+xml|text\/xml|application\/xml)$/i;

/** A safe Content-Type for a stored mime type: active or malformed types become octet-stream. */
function downloadType(mimeType: string): string {
  const clean = mimeType.split(";")[0]!.trim();
  if (!/^[a-z0-9!#$&^_.+-]+\/[a-z0-9!#$&^_.+-]+$/i.test(clean) || ACTIVE_TYPES.test(clean)) {
    return "application/octet-stream";
  }
  return clean;
}

/**
 * Content-Disposition that always downloads. The ASCII fallback has no quotes, backslashes or
 * control characters, and the RFC 5987 value is percent-encoded, so no header can be injected.
 */
export function contentDisposition(filename: string): string {
  const ascii = filename.replace(/[^\x20-\x7e]/g, "_").replace(/["\\;]/g, "_").trim() || "download";
  const encoded = encodeURIComponent(filename).replace(
    /[!'()*]/g,
    (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`,
  );
  return `attachment; filename="${ascii}"; filename*=UTF-8''${encoded}`;
}

function downloadResponse(body: ReadableStream | ArrayBuffer, mimeType: string, filename: string, size: number): Response {
  return new Response(body, {
    headers: {
      "Content-Type": downloadType(mimeType),
      "Content-Disposition": contentDisposition(filename),
      "Content-Length": String(size),
      "X-Content-Type-Options": "nosniff",
    },
  });
}

export function createMailApi(opts: MailApiOptions): Hono<{ Bindings: MailEnv }> {
  const app = new Hono<{ Bindings: MailEnv }>();

  app.onError(async (c) => {
    const err: unknown = c.error;
    if (err instanceof ApiError) return c.json(err.body, err.status);
    if (err instanceof OutboundError) return c.json(outboundBody(err), outboundStatus(err.code));
    if (err instanceof CalendarError) return c.json({ error: err.code }, 400);
    console.error(err);
    return c.json({ error: "internal_error" }, 500);
  });

  /**
   * Publish a "changed" event after a write to an inbox: to the acting user and to every watcher.
   * Each publish is independent and its failure is logged, so the request itself never fails here.
   */
  async function publishChanged(c: MailContext, inboxId: InboxId): Promise<void> {
    const keys = new Set<string>([opts.userKey(c)]);
    const watchersOf = opts.watchers ?? opts.host.watchers?.bind(opts.host);
    if (watchersOf) {
      try {
        for (const key of await watchersOf(inboxId)) keys.add(key);
      } catch (err) {
        console.error("watchers_failed", inboxId, err);
      }
    }
    const event: MailEvent = { type: "changed", inboxId };
    await Promise.all(
      [...keys].map(async (key) => {
        try {
          await eventsStub(c.env, key)?.publish(event);
        } catch (err) {
          console.error("publish_changed_failed", key, err);
        }
      }),
    );
  }

  /** Records one audit event for a request, by the current user, with the request's ip, user agent and cf-ray. */
  function audit(
    c: MailContext,
    inboxId: InboxId,
    e: Pick<MailAuditEvent, "action" | "targetKind" | "targetId" | "detail">,
  ): Promise<void> {
    return auditSafely(opts.host, {
      ...e,
      inboxId,
      actorId: opts.userKey(c),
      ip: c.req.header("cf-connecting-ip") ?? null,
      userAgent: c.req.header("user-agent") ?? null,
      requestId: c.req.header("cf-ray") ?? null,
    });
  }

  // Every /inboxes/:id route passes through this access check first.
  const guard: MiddlewareHandler<{ Bindings: MailEnv }> = async (c, next) => {
    const inboxId = c.req.param("id") ?? "";
    if (!(await opts.canAccess(c, inboxId))) return c.json({ error: "forbidden" }, 403);
    return next();
  };
  app.use("/inboxes/:id", guard);
  app.use("/inboxes/:id/*", guard);

  // Each inbox also lists `sendAs`: every address it may send as, from MailHost.sendAsAddresses.
  app.get("/inboxes", async (c) => {
    const inboxes = await opts.listInboxes(c);
    const withSendAs = await Promise.all(
      inboxes.map(async (inbox) => ({ ...inbox, sendAs: await opts.host.sendAsAddresses(inbox.id) })),
    );
    return c.json({ inboxes: withSendAs });
  });

  app.get("/capabilities", (c) => c.json({ sending: sendingEnabled(c.env) }));

  // Threads

  app.get("/inboxes/:id/threads", async (c) => {
    const id = c.req.param("id");
    const q = parseQuery(c, threadsQuerySchema);
    const threads = await inboxStub(c.env, id).listThreads({
      folder: q.folder,
      label: q.label,
      limit: q.limit,
      before: q.before,
    });
    return c.json({ threads });
  });

  app.get("/inboxes/:id/threads/:threadId", async (c) => {
    const messages = await inboxStub(c.env, c.req.param("id")).getThread(c.req.param("threadId"));
    return c.json({ messages });
  });

  app.get("/inboxes/:id/search", async (c) => {
    const q = c.req.query("q") ?? "";
    const messages = await inboxStub(c.env, c.req.param("id")).search(q, 100);
    return c.json({ messages });
  });

  // Messages

  app.patch("/inboxes/:id/messages", async (c) => {
    const id = c.req.param("id");
    const body = await readBody(c, patchBodySchema);
    await inboxStub(c.env, id).updateMessages(body.ids, body.patch);
    for (const messageId of body.ids) {
      await audit(c, id, {
        action: "mail.message.update",
        targetKind: "message",
        targetId: messageId,
        detail: { changes: body.patch, batchSize: body.ids.length },
      });
    }
    await publishChanged(c, id);
    return c.json({ ok: true });
  });

  app.delete("/inboxes/:id/messages", async (c) => {
    const id = c.req.param("id");
    const body = await readBody(c, idsBodySchema);
    const keys = await inboxStub(c.env, id).deleteForever(body.ids);
    await deleteBlobs(c.env, keys);
    for (const messageId of body.ids) {
      await audit(c, id, {
        action: "mail.message.delete",
        targetKind: "message",
        targetId: messageId,
        detail: { permanent: true, batchSize: body.ids.length },
      });
    }
    await publishChanged(c, id);
    return c.json({ deleted: body.ids.length });
  });

  app.get("/inboxes/:id/messages/:msgId/raw", async (c) => {
    const msg = await inboxStub(c.env, c.req.param("id")).getMessage(c.req.param("msgId"));
    if (!msg) return c.json({ error: "not_found" }, 404);
    const obj = await c.env.MAIL_BLOB.get(msg.rawR2Key);
    if (!obj) return c.json({ error: "not_found" }, 404);
    return downloadResponse(obj.body, "message/rfc822", "message.eml", obj.size);
  });

  // The text/calendar part of a message, as raw ICS. 404 when the message has none.
  app.get("/inboxes/:id/messages/:msgId/calendar", async (c) => {
    const msg = await inboxStub(c.env, c.req.param("id")).getMessage(c.req.param("msgId"));
    if (!msg || !msg.calendar) return c.json({ error: "not_found" }, 404);
    const obj = await c.env.MAIL_BLOB.get(msg.rawR2Key);
    if (!obj) return c.json({ error: "not_found" }, 404);
    const parsed = await parseMime(await obj.arrayBuffer());
    const part = parsed.attachments.find((a) => a.mimeType.toLowerCase() === "text/calendar");
    if (!part) return c.json({ error: "not_found" }, 404);
    return new Response(part.content, {
      headers: {
        "Content-Type": "text/calendar; charset=utf-8",
        "Content-Disposition": contentDisposition("invite.ics"),
        "Content-Length": String(part.size),
        "X-Content-Type-Options": "nosniff",
      },
    });
  });

  // Attachments. The message is named with ?msg=<messageId>, since attachment meta lives on the message.

  app.get("/inboxes/:id/attachments/:attId", async (c) => {
    const msgId = c.req.query("msg");
    if (!msgId) throw new ApiError(400, { error: "missing_msg" });
    const msg = await inboxStub(c.env, c.req.param("id")).getMessage(msgId);
    const meta = msg?.attachments.find((a) => a.id === c.req.param("attId"));
    if (!meta) return c.json({ error: "not_found" }, 404);
    const obj = await c.env.MAIL_BLOB.get(meta.r2Key);
    if (!obj) return c.json({ error: "not_found" }, 404);
    return downloadResponse(obj.body, meta.mimeType, meta.filename, obj.size);
  });

  // Uploads a fresh attachment. It is owned by this inbox until a draft or message references it.
  app.post("/inboxes/:id/attachments", async (c) => {
    const id = c.req.param("id");
    const form = await c.req.parseBody();
    const file = form["file"];
    if (!(file instanceof File)) throw new ApiError(400, { error: "missing_file" });
    if (file.size > MAX_OUTBOUND_BYTES) throw new ApiError(413, { error: "file_too_large", limit: MAX_OUTBOUND_BYTES });
    const attId = crypto.randomUUID();
    const r2Key = `att/${id}/${attId}`;
    const content = new Uint8Array(await file.arrayBuffer());
    await c.env.MAIL_BLOB.put(r2Key, content, { httpMetadata: { contentType: file.type || "application/octet-stream" } });
    const meta: AttachmentMeta = {
      id: attId,
      filename: file.name,
      mimeType: file.type || "application/octet-stream",
      size: content.byteLength,
      r2Key,
    };
    await inboxStub(c.env, id).registerUpload(meta);
    await audit(c, id, {
      action: "mail.attachment.upload",
      targetKind: "attachment",
      targetId: attId,
      detail: { filename: meta.filename, mimeType: meta.mimeType, size: meta.size },
    });
    return c.json(meta, 201);
  });

  // Drafts

  app.get("/inboxes/:id/drafts", async (c) => {
    const drafts = await inboxStub(c.env, c.req.param("id")).listDrafts();
    return c.json({ drafts });
  });

  app.get("/inboxes/:id/drafts/:draftId", async (c) => {
    const draft = await inboxStub(c.env, c.req.param("id")).getDraft(c.req.param("draftId"));
    if (!draft) return c.json({ error: "not_found" }, 404);
    return c.json({ draft });
  });

  app.put("/inboxes/:id/drafts/:draftId", async (c) => {
    const id = c.req.param("id");
    const body = await readBody(c, draftBodySchema);
    const inbox = inboxStub(c.env, id);
    const draftId = c.req.param("draftId");
    // Autosave writes a draft many times, so only its creation and the moment it gets scheduled are audited.
    const previous = await inbox.getDraft(draftId);
    await checkAttachmentRefs(inbox, id, body.attachments);
    const draft: Omit<Draft, "updatedAt"> = { ...body, id: draftId, inboxId: id, authorId: opts.userKey(c) };
    const saved = await inbox.saveDraft(draft);
    const bytes = body.attachments.reduce((total, a) => total + a.size, 0);
    if (previous === null) {
      await audit(c, id, {
        action: "mail.draft.create",
        targetKind: "draft",
        targetId: draft.id,
        detail: { attachmentCount: body.attachments.length, bytes },
      });
    }
    if (body.scheduledAt !== undefined && previous?.scheduledAt !== body.scheduledAt) {
      await audit(c, id, {
        action: "mail.send.scheduled",
        targetKind: "draft",
        targetId: draft.id,
        detail: { ...sendSummary(body, body.attachments.length, bytes), scheduledFor: body.scheduledAt },
      });
    }
    await publishChanged(c, id);
    return c.json({ draft: saved });
  });

  app.delete("/inboxes/:id/drafts/:draftId", async (c) => {
    const id = c.req.param("id");
    const draftId = c.req.param("draftId");
    const keys = await inboxStub(c.env, id).deleteDraft(draftId);
    await deleteBlobs(c.env, keys);
    await audit(c, id, { action: "mail.draft.delete", targetKind: "draft", targetId: draftId, detail: {} });
    await publishChanged(c, id);
    return c.json({ ok: true });
  });

  // Sending. Failure codes map to statuses in onError.

  app.post("/inboxes/:id/send", async (c) => {
    const id = c.req.param("id");
    if (!sendingEnabled(c.env)) throw new ApiError(402, { error: SENDING_UNAVAILABLE });
    const body = await readBody(c, sendBodySchema);

    if ("draftId" in body) {
      const draft = await inboxStub(c.env, id).getDraft(body.draftId);
      await audit(c, id, {
        action: "mail.send.queued",
        targetKind: "draft",
        targetId: body.draftId,
        detail: draft
          ? {
              ...sendSummary(draft, draft.attachments.length, draft.attachments.reduce((t, a) => t + a.size, 0)),
              scheduledFor: draft.scheduledAt ?? null,
            }
          : {},
      });
      const outcome = await sendDraft(c.env, opts.host, id, body.draftId, opts.userKey(c));
      await publishChanged(c, id);
      switch (outcome.status) {
        case "sent":
          return c.json({ messageId: outcome.messageId, id: outcome.sentId, warning: outcome.warning });
        case "partial":
          return c.json(
            {
              error: "send_failed",
              draftId: body.draftId,
              delivered: outcome.delivered,
              failed: outcome.failed,
              attempts: outcome.attempts,
              exhausted: outcome.exhausted,
            },
            502,
          );
        case "failed": {
          const known = OUTBOUND_CODES.includes(outcome.error);
          const status = known ? outboundStatus(outcome.error as OutboundCode) : 502;
          return c.json({ error: known ? outcome.error : "send_failed", attempts: outcome.attempts }, status);
        }
        case "not_found":
          return c.json({ error: "draft_not_found" }, 404);
        case "exhausted":
          return c.json({ error: "send_retries_exhausted" }, 409);
        case "busy":
          return c.json({ error: "send_in_progress" }, 409);
      }
    }

    // Inline message: attachments are a stored message's or fresh uploads, never another inbox's.
    const { attachments: metas, ...fields } = body;
    const inbox = inboxStub(c.env, id);
    const input: SendMailInput = { ...fields, attachments: await loadAttachments(c.env, inbox, id, metas) };
    const bytes = input.attachments.reduce((total, a) => total + a.content.byteLength, 0);
    await audit(c, id, {
      action: "mail.send.queued",
      targetKind: "inbox",
      targetId: id,
      detail: { ...sendSummary(input, input.attachments.length, bytes), scheduledFor: null },
    });
    // Throws OutboundError for sender, size and availability problems, mapped in onError.
    let result: DeliveryResult;
    try {
      result = await deliver(c.env, opts.host, id, input);
    } catch (err) {
      const error = err instanceof OutboundError ? err.code : "send_failed";
      await audit(c, id, { action: "mail.send.failed", targetKind: "inbox", targetId: id, detail: { error, attempt: 1 } });
      throw err;
    }
    if (result.failed.length > 0) {
      await audit(c, id, {
        action: "mail.send.failed",
        targetKind: "inbox",
        targetId: id,
        detail: { error: "delivery_failed", failed: result.failed.map((f) => f.address), delivered: result.delivered.length, attempt: 1 },
      });
    } else {
      await audit(c, id, {
        action: "mail.send.sent",
        targetKind: "message",
        targetId: result.messageId,
        detail: { messageId: result.messageId, recipients: result.delivered.length, attachmentCount: input.attachments.length, bytes },
      });
    }
    const saved =
      result.delivered.length > 0 || result.failed.length === 0
        ? await recordSentOrWarn(c.env, id, input, result)
        : {};
    await publishChanged(c, id);
    if (result.failed.length > 0) {
      // Nothing is retried for an inline message, so the response lists who got it and who did not.
      return c.json(
        {
          error: "send_failed",
          messageId: result.messageId,
          id: saved.sentId,
          delivered: result.delivered,
          failed: result.failed,
        },
        502,
      );
    }
    return c.json({ messageId: result.messageId, id: saved.sentId, warning: saved.warning });
  });

  // Signature

  app.get("/inboxes/:id/signature", async (c) => {
    const sig = await inboxStub(c.env, c.req.param("id")).getSignature();
    return c.json({ signature: sig ?? { html: "", text: "" } });
  });

  app.put("/inboxes/:id/signature", async (c) => {
    const id = c.req.param("id");
    const body = await readBody(c, signatureSchema);
    await inboxStub(c.env, id).setSignature(body);
    await audit(c, id, {
      action: "mail.signature.update",
      targetKind: "inbox",
      targetId: id,
      detail: { htmlLength: body.html.length, textLength: body.text.length },
    });
    await publishChanged(c, id);
    return c.json({ ok: true });
  });

  // Labels

  app.get("/inboxes/:id/labels", async (c) => {
    const labels = await inboxStub(c.env, c.req.param("id")).listLabels();
    return c.json({ labels });
  });

  app.put("/inboxes/:id/labels", async (c) => {
    const id = c.req.param("id");
    const body = await readBody(c, labelSchema);
    await inboxStub(c.env, id).upsertLabel(body.name, body.color);
    await audit(c, id, { action: "mail.label.upsert", targetKind: "label", targetId: body.name, detail: { color: body.color } });
    await publishChanged(c, id);
    return c.json({ ok: true });
  });

  app.delete("/inboxes/:id/labels", async (c) => {
    const id = c.req.param("id");
    const body = await readBody(c, labelNameSchema);
    await inboxStub(c.env, id).deleteLabel(body.name);
    await audit(c, id, { action: "mail.label.delete", targetKind: "label", targetId: body.name, detail: {} });
    await publishChanged(c, id);
    return c.json({ ok: true });
  });

  // Blocklist

  app.get("/inboxes/:id/blocklist", async (c) => {
    const patterns = await inboxStub(c.env, c.req.param("id")).listBlocks();
    return c.json({ patterns });
  });

  app.post("/inboxes/:id/blocklist", async (c) => {
    const id = c.req.param("id");
    const body = await readBody(c, blockSchema);
    await inboxStub(c.env, id).addBlock(body.pattern);
    await audit(c, id, { action: "mail.blocklist.add", targetKind: "blocklist", targetId: body.pattern, detail: {} });
    await publishChanged(c, id);
    return c.json({ ok: true });
  });

  app.delete("/inboxes/:id/blocklist", async (c) => {
    const id = c.req.param("id");
    const body = await readBody(c, blockSchema);
    await inboxStub(c.env, id).removeBlock(body.pattern);
    await audit(c, id, { action: "mail.blocklist.remove", targetKind: "blocklist", targetId: body.pattern, detail: {} });
    await publishChanged(c, id);
    return c.json({ ok: true });
  });

  // Contacts. Suggestions come from delivered sends; saved contacts are added by hand here.

  app.get("/inboxes/:id/contacts", async (c) => {
    const id = c.req.param("id");
    const q = parseQuery(c, contactsQuerySchema);
    const stored = await inboxStub(c.env, id).listContacts(q.q, q.limit);
    const contacts: { address: string; name: string; saved: boolean }[] = stored.map((s) => ({ ...s }));
    if (opts.directory) {
      try {
        const found = await opts.directory(id, q.q, q.limit);
        const seen = new Set(contacts.map((x) => x.address.toLowerCase()));
        for (const a of found) {
          const key = a.address.toLowerCase();
          if (seen.has(key)) continue;
          seen.add(key);
          contacts.push({ address: a.address, name: a.name ?? "", saved: false });
        }
      } catch (err) {
        // The stored contacts are still returned when the directory is unavailable.
        console.error("directory_failed", id, err);
      }
    }
    return c.json({ contacts: contacts.slice(0, q.limit) });
  });

  app.put("/inboxes/:id/contacts", async (c) => {
    const id = c.req.param("id");
    const body = await readBody(c, contactSaveSchema);
    await inboxStub(c.env, id).saveContact(body.address, body.name, Date.now());
    const address = body.address.trim().toLowerCase();
    await audit(c, id, { action: "mail.contact.save", targetKind: "contact", targetId: address, detail: {} });
    await publishChanged(c, id);
    return c.json({ contact: { address, name: body.name, saved: true } });
  });

  app.delete("/inboxes/:id/contacts", async (c) => {
    const id = c.req.param("id");
    const body = await readBody(c, contactDeleteSchema);
    await inboxStub(c.env, id).deleteContact(body.address);
    await audit(c, id, {
      action: "mail.contact.delete",
      targetKind: "contact",
      targetId: body.address.trim().toLowerCase(),
      detail: {},
    });
    await publishChanged(c, id);
    return c.json({ ok: true });
  });

  // Calendar invites. Parsing is read-only. Replies are sent only when asked for by the user.

  app.get("/inboxes/:id/messages/:msgId/invite", async (c) => {
    const id = c.req.param("id");
    const inbox = inboxStub(c.env, id);
    const msg = await inbox.getMessage(c.req.param("msgId"));
    if (!msg || !msg.calendar) return c.json({ error: "not_found" }, 404);
    const ics = await calendarText(c.env, msg.rawR2Key);
    if (ics === undefined) return c.json({ error: "not_found" }, 404);
    const invite = parseInvite(ics);
    if (!invite) return c.json({ error: "invalid_invite" }, 422);
    const me = invitedAttendee(invite, await opts.host.sendAsAddresses(id));
    const myStatus = await inbox.getRsvpStatus(invite.uid, invite.recurrenceKey);
    return c.json({
      invite: { ...invite, myStatus, invitedViaSendAs: me !== undefined, attendee: me?.address ?? null },
    });
  });

  app.post("/inboxes/:id/messages/:msgId/rsvp", async (c) => {
    const id = c.req.param("id");
    if (!sendingEnabled(c.env)) throw new ApiError(402, { error: SENDING_UNAVAILABLE });
    const body = await readBody(c, rsvpBodySchema);
    const inbox = inboxStub(c.env, id);
    const msg = await inbox.getMessage(c.req.param("msgId"));
    if (!msg || !msg.calendar) return c.json({ error: "not_found" }, 404);
    const ics = await calendarText(c.env, msg.rawR2Key);
    if (ics === undefined) return c.json({ error: "not_found" }, 404);
    const invite = parseInvite(ics);
    if (!invite) return c.json({ error: "invalid_invite" }, 422);
    if (invite.method === "CANCEL") return c.json({ error: "cancel_not_replyable" }, 409);
    if (invite.method === "REPLY") return c.json({ error: "reply_not_replyable" }, 409);
    if (!invite.organizer) return c.json({ error: "missing_organizer" }, 422);
    const me = invitedAttendee(invite, await opts.host.sendAsAddresses(id));
    if (!me) return c.json({ error: "not_invited" }, 403);

    const organizer = invite.organizer;
    const input: SendMailInput = {
      from: { address: me.address },
      to: [{ address: organizer.address, ...(organizer.name ? { name: organizer.name } : {}) }],
      cc: [],
      bcc: [],
      subject: `RSVP ${body.status}: ${invite.summary ?? "Invitation"}`,
      htmlBody: "",
      textBody: `${body.status.toLowerCase()} the invitation: ${invite.summary ?? ""}`,
      references: [],
      attachments: [],
      calendar: { method: "REPLY", ics: buildReply(invite, me.address, body.status) },
    };
    // Throws OutboundError for sender, size and availability problems, mapped in onError.
    const result = await deliver(c.env, opts.host, id, input);
    if (result.failed.length > 0) {
      await audit(c, id, {
        action: "mail.send.failed",
        targetKind: "invite",
        targetId: invite.uid,
        detail: { error: "delivery_failed", failed: result.failed.map((f) => f.address), delivered: result.delivered.length, attempt: 1 },
      });
      return c.json({ error: "send_failed", delivered: result.delivered, failed: result.failed }, 502);
    }
    // The status is recorded only once the reply has been delivered.
    await inbox.recordRsvp(invite.uid, invite.recurrenceKey, body.status, me.address, Date.now());
    const saved = await recordSentOrWarn(c.env, id, input, result);
    await audit(c, id, {
      action: "mail.invite.rsvp",
      targetKind: "invite",
      targetId: invite.uid,
      detail: { status: body.status, messageId: result.messageId },
    });
    await publishChanged(c, id);
    return c.json({ status: body.status, messageId: result.messageId, id: saved.sentId, warning: saved.warning });
  });

  app.post("/inboxes/:id/invites", async (c) => {
    const id = c.req.param("id");
    if (!sendingEnabled(c.env)) throw new ApiError(402, { error: SENDING_UNAVAILABLE });
    const body = await readBody(c, invitesBodySchema);
    const start = new Date(body.start);
    const end = new Date(body.end);
    if (Number.isNaN(start.getTime()) || Number.isNaN(end.getTime()) || end <= start) {
      return c.json({ error: "invalid_dates" }, 400);
    }
    const domain = body.from.address.slice(body.from.address.lastIndexOf("@") + 1);
    const uid = `${crypto.randomUUID()}@${domain}`;
    // Throws CalendarError for bad addresses or counts, mapped in onError.
    const ics = buildRequest({
      summary: body.summary,
      start,
      end,
      location: body.location,
      description: body.description,
      organizer: body.from,
      attendees: body.to,
      uid,
    });
    const input: SendMailInput = {
      from: body.from,
      to: body.to,
      cc: [],
      bcc: [],
      subject: body.summary,
      htmlBody: "",
      textBody: `Invitation: ${body.summary}`,
      references: [],
      attachments: [],
      calendar: { method: "REQUEST", ics },
    };
    const result = await deliver(c.env, opts.host, id, input);
    if (result.failed.length > 0) {
      await audit(c, id, {
        action: "mail.send.failed",
        targetKind: "invite",
        targetId: uid,
        detail: { error: "delivery_failed", failed: result.failed.map((f) => f.address), delivered: result.delivered.length, attempt: 1 },
      });
      await publishChanged(c, id);
      return c.json({ error: "send_failed", uid, delivered: result.delivered, failed: result.failed }, 502);
    }
    const saved = await recordSentOrWarn(c.env, id, input, result);
    await audit(c, id, {
      action: "mail.invite.sent",
      targetKind: "invite",
      targetId: uid,
      detail: { ...sendSummary(input, 0, 0), messageId: result.messageId, method: "REQUEST" },
    });
    await publishChanged(c, id);
    return c.json({ uid, messageId: result.messageId, id: saved.sentId, warning: saved.warning });
  });

  // Live events. Upgrades to the user's MailEventsDO.

  app.get("/events", async (c) => {
    if (c.req.header("Upgrade") !== "websocket") return c.json({ error: "expected_websocket" }, 426);
    const stub = eventsStub(c.env, opts.userKey(c));
    if (!stub) return c.json({ error: "events_unavailable" }, 503);
    return stub.fetch(c.req.raw);
  });

  return app;
}
