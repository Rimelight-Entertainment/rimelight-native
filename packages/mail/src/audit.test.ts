import { describe, expect, it, vi } from "vite-plus/test";
import { createMailApi } from "./api/index.ts";
import { handleEmail } from "./inbound/index.ts";
import { runScheduled, sendDraft } from "./outbound/index.ts";
import type { Draft, MailAuditEvent, MailEnv, MailHost } from "./types.ts";

// outbound loads cloudflare:email, which exists only in the Worker runtime. The EmailMessage here just keeps the envelope.
vi.mock("cloudflare:email", () => ({
  EmailMessage: class {
    constructor(
      readonly from: string,
      readonly to: string,
      readonly raw: string,
    ) {}
  },
}));

const BODY = "SECRET BODY TEXT that must never reach an audit event";
const FROM = { address: "a@example.test" };

const draft: Draft = {
  id: "draft-1",
  inboxId: "inbox-a",
  authorId: "user-1",
  from: FROM,
  to: [{ name: "Bee", address: "b@example.test" }],
  cc: [],
  bcc: [],
  subject: "Hello",
  htmlBody: `<p>${BODY}</p>`,
  textBody: BODY,
  references: [],
  attachments: [],
  updatedAt: 0,
};

/** A host that records every audit event. */
function makeHost(): MailHost & { events: MailAuditEvent[] } {
  const events: MailAuditEvent[] = [];
  return {
    events,
    resolveRecipient: async (address) => (address.endsWith(".test") ? ["inbox-a"] : []),
    sendAsAddresses: async () => [FROM],
    audit: async (e) => {
      events.push(e);
    },
  };
}

/** A fake InboxDO stub: every method the send and inbound paths call, with the results a fresh draft gives. */
function fakeStub(overrides: Record<string, unknown> = {}) {
  return {
    claimDraft: vi.fn(async () => ({ ok: true, draft, token: "tok", delivered: [], messageId: "<draft-1@example.test>" })),
    recordDelivered: vi.fn(async () => true),
    failDraftSend: vi.fn(async () => 1),
    finishDraftSend: vi.fn(async () => []),
    blobOwned: vi.fn(async () => true),
    storeSent: vi.fn(async (m: Record<string, unknown>) => ({ ...m, id: "sent-1", threadId: "t-sent" })),
    noteRecipients: vi.fn(async () => {}),
    dueScheduled: vi.fn(async () => [draft]),
    getDraft: vi.fn(async () => draft),
    updateMessages: vi.fn(async () => {}),
    storeInbound: vi.fn(async (input: Record<string, unknown>) => ({
      message: { ...input, id: "msg-1", threadId: "t-1" },
      duplicate: false,
    })),
    ...overrides,
  };
}

/** Bindings whose EMAIL.send fails with `sendError` when given one, and succeeds otherwise. */
function fakeEnv(stub: ReturnType<typeof fakeStub>, sendError?: Error) {
  const send = vi.fn(async () => {
    if (sendError) throw sendError;
  });
  const bucket = { put: vi.fn(async () => {}), get: vi.fn(async () => null), delete: vi.fn(async () => {}) };
  const env = {
    EMAIL: { send },
    SENDING_ENABLED: "true",
    INBOX: { idFromName: (name: string) => name, get: () => stub },
    MAIL_BLOB: bucket,
  };
  return env as unknown as MailEnv;
}

const MIME = [
  "From: Sender <sender@example.org>",
  "To: alias@example.test",
  "Subject: Quarterly numbers",
  "Message-ID: <inbound-1@example.org>",
  "Date: Mon, 07 Dec 2026 10:00:00 +0000",
  "MIME-Version: 1.0",
  "Content-Type: text/plain; charset=utf-8",
  "",
  BODY,
].join("\r\n");

function inboundMessage(to: string, raw = MIME) {
  return {
    from: "sender@example.org",
    to,
    raw: new Response(raw).body,
    rawSize: new TextEncoder().encode(raw).byteLength,
    setReject: vi.fn(),
  } as unknown as ForwardableEmailMessage;
}

/** The audit events with one action. */
const actions = (host: { events: MailAuditEvent[] }, action: string) => host.events.filter((e) => e.action === action);

/** The audit trail must never carry the message body. */
function expectNoBody(host: { events: MailAuditEvent[] }) {
  for (const e of host.events) expect(JSON.stringify(e)).not.toContain(BODY);
}

describe("send audit", () => {
  it("records queued and sent for a draft sent by a user, with the request's actor and ids", async () => {
    const host = makeHost();
    const stub = fakeStub();
    const env = fakeEnv(stub);
    const outcome = await sendDraft(env, host, "inbox-a", "draft-1", "user-1");
    expect(outcome.status).toBe("sent");

    const sent = actions(host, "mail.send.sent");
    expect(sent).toHaveLength(1);
    expect(sent[0]).toMatchObject({
      inboxId: "inbox-a",
      actorId: "user-1",
      targetKind: "draft",
      targetId: "draft-1",
      detail: { messageId: "<draft-1@example.test>", sentId: "sent-1", recipients: 1, attachmentCount: 0, bytes: 0 },
    });
    expectNoBody(host);
  });

  it("records a queued send with addresses, counts and the scheduled time, and no body", async () => {
    const host = makeHost();
    const stub = fakeStub();
    const env = fakeEnv(stub);
    // The API records the queued event from the stored draft before it sends.
    const app = createMailApi({
      host,
      listInboxes: async () => [],
      canAccess: async () => true,
      userKey: () => "user-1",
    });
    const res = await app.request(
      "http://mail.test/inboxes/inbox-a/send",
      {
        method: "POST",
        headers: { "Content-Type": "application/json", "cf-connecting-ip": "203.0.113.7", "cf-ray": "ray-1", "user-agent": "test-agent" },
        body: JSON.stringify({ draftId: "draft-1" }),
      },
      env,
    );
    expect(res.status).toBe(200);
    const queued = actions(host, "mail.send.queued");
    expect(queued).toHaveLength(1);
    expect(queued[0]).toMatchObject({
      inboxId: "inbox-a",
      actorId: "user-1",
      ip: "203.0.113.7",
      requestId: "ray-1",
      userAgent: "test-agent",
      detail: {
        from: "a@example.test",
        to: ["b@example.test"],
        cc: [],
        bcc: [],
        subject: "Hello",
        attachmentCount: 0,
        bytes: 0,
        scheduledFor: null,
      },
    });
    expectNoBody(host);
  });

  it("records send.failed and send.given_up when a permanent error ends the retries", async () => {
    const host = makeHost();
    const stub = fakeStub({ failDraftSend: vi.fn(async () => 3) });
    const env = fakeEnv(stub, Object.assign(new Error("recipient not allowed"), { code: "E_RECIPIENT_NOT_ALLOWED" }));
    const outcome = await sendDraft(env, host, "inbox-a", "draft-1", null);
    expect(outcome.status).toBe("partial");

    expect(actions(host, "mail.send.failed")).toHaveLength(1);
    expect(actions(host, "mail.send.given_up")).toHaveLength(1);
    expect(actions(host, "mail.send.sent")).toHaveLength(0);
    expectNoBody(host);
  });

  it("records rate_limited, not failed, for a rate limit", async () => {
    const host = makeHost();
    const stub = fakeStub({ failDraftSend: vi.fn(async () => 0) });
    const env = fakeEnv(stub, Object.assign(new Error("limit"), { code: "E_RATE_LIMIT_EXCEEDED" }));
    await sendDraft(env, host, "inbox-a", "draft-1", null);

    expect(actions(host, "mail.send.rate_limited")).toHaveLength(1);
    expect(actions(host, "mail.send.failed")).toHaveLength(0);
    expect(actions(host, "mail.send.given_up")).toHaveLength(0);
  });

  it("does not fail the send when the audit hook throws", async () => {
    const host = { ...makeHost(), audit: vi.fn(async () => Promise.reject(new Error("audit down"))) };
    const env = fakeEnv(fakeStub());
    const outcome = await sendDraft(env, host, "inbox-a", "draft-1", null);
    expect(outcome.status).toBe("sent");
    expect(host.audit).toHaveBeenCalled();
  });
});

describe("scheduled send audit", () => {
  it("records mail.send.sent as the draft's author for a scheduled draft that goes out", async () => {
    const host = makeHost();
    const env = fakeEnv(fakeStub());
    await runScheduled(env, host, ["inbox-a"], Date.now());

    const sent = actions(host, "mail.send.sent");
    expect(sent).toHaveLength(1);
    expect(sent[0]?.actorId).toBe("user-1");
    expect(sent[0]?.targetId).toBe("draft-1");
    expectNoBody(host);
  });

  it("records mail.send.failed for a scheduled draft that fails", async () => {
    const host = makeHost();
    const env = fakeEnv(fakeStub(), Object.assign(new Error("temporary"), { code: "E_INTERNAL_ERROR" }));
    await runScheduled(env, host, ["inbox-a"], Date.now());

    const failed = actions(host, "mail.send.failed");
    expect(failed).toHaveLength(1);
    expect(failed[0]).toMatchObject({ actorId: "user-1", detail: { attempt: 1 } });
    expect(actions(host, "mail.send.sent")).toHaveLength(0);
    expectNoBody(host);
  });
});

describe("inbound audit", () => {
  it("records mail.receive.stored with addresses, subject, size and spam, and no body", async () => {
    const host = makeHost();
    const env = fakeEnv(fakeStub());
    await handleEmail(inboundMessage("alias@example.test"), env, host);

    const stored = actions(host, "mail.receive.stored");
    expect(stored).toHaveLength(1);
    expect(stored[0]).toMatchObject({
      inboxId: "inbox-a",
      actorId: null,
      targetKind: "message",
      targetId: "msg-1",
      detail: {
        from: "sender@example.org",
        subject: "Quarterly numbers",
        size: new TextEncoder().encode(MIME).byteLength,
        spam: false,
      },
    });
    expectNoBody(host);
  });

  it("marks stored spam as spam", async () => {
    const host = makeHost();
    const stub = fakeStub({
      storeInbound: vi.fn(async (input: Record<string, unknown>) => ({
        message: { ...input, id: "msg-2", threadId: "t-2", folder: "spam" },
        duplicate: false,
      })),
    });
    await handleEmail(inboundMessage("alias@example.test"), fakeEnv(stub), host);
    expect(actions(host, "mail.receive.stored")[0]?.detail).toMatchObject({ spam: true });
  });

  it("records mail.receive.rejected for an unknown recipient and rejects the mail", async () => {
    const host = makeHost();
    const env = fakeEnv(fakeStub());
    const message = inboundMessage("nobody@elsewhere.invalid");
    await handleEmail(message, env, host);

    expect(message.setReject).toHaveBeenCalledWith("Unknown recipient");
    const rejected = actions(host, "mail.receive.rejected");
    expect(rejected).toHaveLength(1);
    expect(rejected[0]).toMatchObject({
      inboxId: "",
      actorId: null,
      targetKind: "inbox",
      targetId: "nobody@elsewhere.invalid",
      detail: { reason: "unknown_recipient", from: "sender@example.org" },
    });
    expectNoBody(host);
  });
});

describe("api mutation audit", () => {
  it("records one message.update per id, with the changes, and no body", async () => {
    const host = makeHost();
    const env = fakeEnv(fakeStub());
    const app = createMailApi({
      host,
      listInboxes: async () => [],
      canAccess: async () => true,
      userKey: () => "user-1",
    });
    const res = await app.request(
      "http://mail.test/inboxes/inbox-a/messages",
      {
        method: "PATCH",
        headers: { "Content-Type": "application/json", "cf-ray": "ray-9" },
        body: JSON.stringify({ ids: ["m1", "m2"], patch: { read: true } }),
      },
      env,
    );
    expect(res.status).toBe(200);
    const updates = actions(host, "mail.message.update");
    expect(updates.map((e) => e.targetId)).toEqual(["m1", "m2"]);
    expect(updates[0]).toMatchObject({ actorId: "user-1", requestId: "ray-9", detail: { changes: { read: true } } });
    expectNoBody(host);
  });
});
