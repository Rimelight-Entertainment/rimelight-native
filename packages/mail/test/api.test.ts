import { env } from "cloudflare:workers";
import { EmailMessage } from "cloudflare:email";
import { describe, expect, it } from "vitest";
import { contentDisposition, createMailApi } from "../src/api/index.ts";
import { handleEmail } from "../src/inbound/index.ts";
import type { InboxDO } from "../src/inbox-do/index.ts";
import { runScheduled } from "../src/outbound/index.ts";
import type { Address, AttachmentMeta, MailEnv, MailHost, StoredMessage } from "../src/types.ts";

const bindings = env as unknown as MailEnv;

const FROM: Address = { address: "a@example.test" };

const host: MailHost = {
  resolveRecipient: async (address) => (address.endsWith(".test") ? ["inbox-a"] : []),
  sendAsAddresses: async () => [FROM],
};

const app = createMailApi({
  host,
  listInboxes: async () => [{ id: "inbox-a", address: { address: "a@example.test" }, kind: "personal" }],
  canAccess: async (_c, inboxId) => inboxId === "inbox-a",
  userKey: () => "user-1",
});

function request(path: string, init?: RequestInit) {
  return app.request(`http://mail.test${path}`, init, bindings);
}

function inbox(name: string) {
  return env.INBOX.get(env.INBOX.idFromName(name)) as unknown as DurableObjectStub<InboxDO>;
}

const ME: Address = { address: "me@example.test" };

describe("mail api", () => {
  it("rejects inboxes the user cannot access", async () => {
    const res = await request("/inboxes/inbox-b/threads");
    expect(res.status).toBe(403);
  });

  it("lists threads for an accessible inbox", async () => {
    const stub = inbox("inbox-a");
    const msg: Omit<StoredMessage, "threadId" | "id"> = {
      inboxId: "inbox-a",
      messageId: "<api-1@example.test>",
      references: [],
      from: { address: "alice@example.test", name: "Alice" },
      to: [ME],
      cc: [],
      bcc: [],
      subject: "Hello from the API",
      snippet: "hi",
      textBody: "hi",
      date: 1000,
      receivedAt: 1000,
      folder: "inbox",
      labels: [],
      read: false,
      starred: false,
      attachments: [],
      rawR2Key: "raw/api-1.eml",
    };
    await stub.storeMessage(msg);

    const res = await request("/inboxes/inbox-a/threads");
    expect(res.status).toBe(200);
    const body = (await res.json()) as { threads: unknown[] };
    expect(body.threads).toHaveLength(1);
  });

  it("returns 402 for send when sending is disabled", async () => {
    const res = await request("/inboxes/inbox-a/send", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ draftId: "missing" }),
    });
    expect(res.status).toBe(402);
    expect(await res.json()).toEqual({ error: "sending_unavailable" });
  });
});

// ---------------------------------------------------------------------------
// Fixtures for the features below. Each test uses its own tokens so that
// shared inboxes do not interfere between tests.
// ---------------------------------------------------------------------------

const OTHER_BLOB_OWNER_APP = createMailApi({
  host,
  listInboxes: async () => [{ id: "inbox-b", address: { address: "b@example.test" }, kind: "personal" }],
  canAccess: async (_c, inboxId) => inboxId === "inbox-b",
  userKey: () => "user-2",
});


interface SentMail {
  to: string;
  from: string;
  raw: string;
}

/** A fake EMAIL binding. Recipients in `failFor` are rejected. Each successful send is recorded. */
function fakeEmail(failFor: string[] = []) {
  const sent: SentMail[] = [];
  const binding = {
    send: async (msg: EmailMessage) => {
      if (failFor.includes(msg.to)) throw new Error(`rejected ${msg.to}`);
      sent.push({ to: msg.to, from: msg.from, raw: await new Response(msg.raw).text() });
      return { messageId: crypto.randomUUID() };
    },
  };
  return { sent, binding: binding as unknown as MailEnv["EMAIL"] };
}

function sendingEnv(email: ReturnType<typeof fakeEmail>): MailEnv {
  return { ...bindings, EMAIL: email.binding, SENDING_ENABLED: "true" };
}

/** A raw inbound message. Passing null for the Message-ID leaves it out. */
function plainMail(messageId: string | null, subject: string): string {
  const lines = [
    "From: Alice <alice@example.org>",
    "To: a@example.test",
    `Subject: ${subject}`,
    "Date: Mon, 02 Mar 2026 10:00:00 +0000",
  ];
  if (messageId !== null) lines.push(`Message-ID: ${messageId}`);
  lines.push("Content-Type: text/plain; charset=utf-8", "", "Plain body.");
  return lines.join("\r\n");
}

function attachmentMail(messageId: string, subject: string): string {
  return [
    "From: Alice <alice@example.org>",
    "To: a@example.test",
    `Subject: ${subject}`,
    `Message-ID: ${messageId}`,
    "Date: Tue, 03 Mar 2026 09:30:00 +0000",
    'Content-Type: multipart/mixed; boundary="BOUNDARY"',
    "",
    "--BOUNDARY",
    "Content-Type: text/plain; charset=utf-8",
    "",
    "See attached.",
    "--BOUNDARY",
    'Content-Type: text/plain; name="note.txt"',
    'Content-Disposition: attachment; filename="note.txt"',
    "Content-Transfer-Encoding: base64",
    "",
    "aGVsbG8=",
    "--BOUNDARY--",
    "",
  ].join("\r\n");
}

function calendarMail(messageId: string, subject: string): string {
  return [
    "From: organizer@example.org",
    "To: a@example.test",
    `Subject: ${subject}`,
    `Message-ID: ${messageId}`,
    "Date: Wed, 04 Mar 2026 14:00:00 +0000",
    'Content-Type: multipart/alternative; boundary="ALT"',
    "",
    "--ALT",
    "Content-Type: text/plain; charset=utf-8",
    "",
    "You are invited.",
    "--ALT",
    "Content-Type: text/calendar; charset=utf-8; method=REQUEST",
    "",
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "BEGIN:VEVENT",
    "SUMMARY:Standup",
    "END:VEVENT",
    "END:VCALENDAR",
    "--ALT--",
    "",
  ].join("\r\n");
}

/** Runs an inbound message through handleEmail, as the email handler does. */
async function ingest(raw: string, to = "a@example.test"): Promise<void> {
  const bytes = new TextEncoder().encode(raw);
  const message = {
    raw: new ReadableStream({
      start(controller) {
        controller.enqueue(bytes);
        controller.close();
      },
    }),
    to,
    headers: new Headers(),
    setReject() {},
  } as unknown as ForwardableEmailMessage;
  await handleEmail(message, bindings, host);
}

function apiCall(target: typeof app, mailEnv: MailEnv, path: string, init?: RequestInit) {
  return target.request(`http://mail.test${path}`, init, mailEnv);
}

function jsonInit(method: string, body: unknown): RequestInit {
  return { method, headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) };
}

function uploadForm(name: string, type: string, content: string): RequestInit {
  const form = new FormData();
  form.append("file", new File([content], name, { type }));
  return { method: "POST", body: form };
}

/** The stored message whose subject contains the token, in the given inbox. */
async function findBySubject(inboxId: string, token: string): Promise<StoredMessage | undefined> {
  const hits = await inbox(inboxId).search(token, 10);
  return hits[0];
}

describe("inbound duplicates", () => {
  it("stores a redelivered Message-ID once", async () => {
    const token = "dupmail7f3a";
    const raw = plainMail("<dup-7f3a@example.org>", token);
    await ingest(raw);
    await ingest(raw);
    expect(await inbox("inbox-a").search(token, 10)).toHaveLength(1);
  });

  it("does not treat messages without a Message-ID as duplicates", async () => {
    const token = "nomsgid9c21";
    await ingest(plainMail(null, token));
    await ingest(plainMail(null, token));
    expect(await inbox("inbox-a").search(token, 10)).toHaveLength(2);
  });
});

describe("sending", () => {
  it("saves a successful send to Sent", async () => {
    const token = "sentcopy4d10";
    const email = fakeEmail();
    const res = await apiCall(
      app,
      sendingEnv(email),
      "/inboxes/inbox-a/send",
      jsonInit("POST", {
        from: FROM,
        to: [{ address: "bob@example.test" }],
        subject: token,
        textBody: "hello bob",
      }),
    );
    expect(res.status).toBe(200);
    const body = (await res.json()) as { messageId: string; id: string; warning?: string };
    expect(body.id).toBeTruthy();
    expect(body.warning).toBeUndefined();
    expect(email.sent.map((s) => s.to)).toEqual(["bob@example.test"]);

    const saved = await findBySubject("inbox-a", token);
    expect(saved?.folder).toBe("sent");
    expect(saved?.messageId).toBe(body.messageId);
  });

  it("after a partial failure, retries only the recipients that were not reached", async () => {
    const draftId = "draft-partial-1";
    await apiCall(
      app,
      bindings,
      `/inboxes/inbox-a/drafts/${draftId}`,
      jsonInit("PUT", {
        from: FROM,
        to: [{ address: "bob@example.test" }, { address: "carol@example.test" }],
        subject: "partial",
        textBody: "hi",
      }),
    );

    const first = fakeEmail(["carol@example.test"]);
    const failed = await apiCall(app, sendingEnv(first), "/inboxes/inbox-a/send", jsonInit("POST", { draftId }));
    expect(failed.status).toBe(502);
    const failedBody = (await failed.json()) as { delivered: string[]; failed: { address: string }[] };
    expect(failedBody.delivered).toEqual(["bob@example.test"]);
    expect(failedBody.failed.map((f) => f.address)).toEqual(["carol@example.test"]);

    const kept = (await (await apiCall(app, bindings, `/inboxes/inbox-a/drafts/${draftId}`)).json()) as {
      draft: { sendError?: string };
    };
    expect(kept.draft.sendError).toContain("carol@example.test");

    const second = fakeEmail();
    const retry = await apiCall(app, sendingEnv(second), "/inboxes/inbox-a/send", jsonInit("POST", { draftId }));
    expect(retry.status).toBe(200);
    expect(second.sent.map((s) => s.to)).toEqual(["carol@example.test"]);

    const gone = await apiCall(app, bindings, `/inboxes/inbox-a/drafts/${draftId}`);
    expect(gone.status).toBe(404);
  });

  it("sends a scheduled draft once when two runScheduled calls overlap", async () => {
    const draftId = "draft-overlap-1";
    await apiCall(
      app,
      bindings,
      `/inboxes/inbox-a/drafts/${draftId}`,
      jsonInit("PUT", {
        from: FROM,
        to: [{ address: "sched-bob@example.test" }],
        subject: "scheduled",
        textBody: "later",
        scheduledAt: Date.now() - 1000,
      }),
    );

    const email = fakeEmail();
    const mailEnv = sendingEnv(email);
    await Promise.all([
      runScheduled(mailEnv, host, ["inbox-a"], Date.now()),
      runScheduled(mailEnv, host, ["inbox-a"], Date.now()),
    ]);

    expect(email.sent.filter((s) => s.to === "sched-bob@example.test")).toHaveLength(1);
    const gone = await apiCall(app, bindings, `/inboxes/inbox-a/drafts/${draftId}`);
    expect(gone.status).toBe(404);
  });

  it("rejects a draft or message attachment from another inbox", async () => {
    const upload = await apiCall(OTHER_BLOB_OWNER_APP, bindings, "/inboxes/inbox-b/attachments", uploadForm("secret.txt", "text/plain", "private"));
    expect(upload.status).toBe(201);
    const foreign = (await upload.json()) as AttachmentMeta;
    expect(foreign.r2Key.startsWith("att/inbox-b/")).toBe(true);

    const draft = await apiCall(
      app,
      bindings,
      "/inboxes/inbox-a/drafts/draft-foreign-1",
      jsonInit("PUT", { from: FROM, to: [], attachments: [foreign] }),
    );
    expect(draft.status).toBe(400);
    expect(await draft.json()).toEqual({ error: "invalid_attachment", id: foreign.id });

    const email = fakeEmail();
    const send = await apiCall(
      app,
      sendingEnv(email),
      "/inboxes/inbox-a/send",
      jsonInit("POST", { from: FROM, to: [{ address: "bob@example.test" }], attachments: [foreign] }),
    );
    expect(send.status).toBe(400);
    expect(email.sent).toHaveLength(0);
  });

  it("rejects an attachment reference that no message or upload of this inbox owns", async () => {
    const forged: AttachmentMeta = {
      id: "forged",
      filename: "x.txt",
      mimeType: "text/plain",
      size: 1,
      r2Key: "att/inbox-a/never-stored",
    };
    const res = await apiCall(
      app,
      sendingEnv(fakeEmail()),
      "/inboxes/inbox-a/send",
      jsonInit("POST", { from: FROM, to: [{ address: "bob@example.test" }], attachments: [forged] }),
    );
    expect(res.status).toBe(400);
  });

  it("uploads an attachment and sends it", async () => {
    const up = await apiCall(app, bindings, "/inboxes/inbox-a/attachments", uploadForm("note-up.txt", "text/plain", "hi there"));
    expect(up.status).toBe(201);
    const meta = (await up.json()) as AttachmentMeta;

    const draftId = "draft-upload-1";
    await apiCall(
      app,
      bindings,
      `/inboxes/inbox-a/drafts/${draftId}`,
      jsonInit("PUT", { from: FROM, to: [{ address: "bob@example.test" }], attachments: [meta] }),
    );
    const email = fakeEmail();
    const res = await apiCall(app, sendingEnv(email), "/inboxes/inbox-a/send", jsonInit("POST", { draftId }));
    expect(res.status).toBe(200);
    expect(email.sent[0].raw).toContain('filename="note-up.txt"');
    expect(email.sent[0].raw).toContain("aGkgdGhlcmU=");
  });

  it("forwards an attachment of a stored message", async () => {
    const token = "fwdatt5b88";
    await ingest(attachmentMail("<fwd-5b88@example.org>", token));
    const msg = await findBySubject("inbox-a", token);
    const meta = msg!.attachments[0]!;

    const email = fakeEmail();
    const res = await apiCall(
      app,
      sendingEnv(email),
      "/inboxes/inbox-a/send",
      jsonInit("POST", { from: FROM, to: [{ address: "bob@example.test" }], attachments: [meta] }),
    );
    expect(res.status).toBe(200);
    expect(email.sent[0].raw).toContain("aGVsbG8=");
  });

  it("refuses attachments larger than the outbound limit with 413", async () => {
    const res = await apiCall(
      app,
      sendingEnv(fakeEmail()),
      "/inboxes/inbox-a/send",
      jsonInit("POST", {
        from: FROM,
        to: [{ address: "bob@example.test" }],
        attachments: [
          { id: "big", filename: "big.bin", mimeType: "application/octet-stream", size: 26 * 1024 * 1024, r2Key: "att/inbox-a/big" },
        ],
      }),
    );
    expect(res.status).toBe(413);
  });

  it("sends an inline calendar part from /send", async () => {
    const email = fakeEmail();
    const res = await apiCall(
      app,
      sendingEnv(email),
      "/inboxes/inbox-a/send",
      jsonInit("POST", {
        from: FROM,
        to: [{ address: "bob@example.test" }],
        subject: "invite",
        textBody: "see invite",
        calendar: { method: "REQUEST", ics: "BEGIN:VCALENDAR\r\nEND:VCALENDAR\r\n" },
      }),
    );
    expect(res.status).toBe(200);
    expect(email.sent[0].raw).toContain("Content-Type: text/calendar; method=REQUEST");
  });
});

describe("attachments and downloads", () => {
  it("downloads a stored attachment as an attachment with nosniff", async () => {
    const token = "dlatt0e6d";
    await ingest(attachmentMail("<dl-0e6d@example.org>", token));
    const msg = await findBySubject("inbox-a", token);
    const meta = msg!.attachments[0]!;

    const res = await apiCall(app, bindings, `/inboxes/inbox-a/attachments/${meta.id}?msg=${msg!.id}`);
    expect(res.status).toBe(200);
    expect(await res.text()).toBe("hello");
    expect(res.headers.get("Content-Disposition")).toMatch(/^attachment; filename="note\.txt"/);
    expect(res.headers.get("X-Content-Type-Options")).toBe("nosniff");
  });

  it("serves an HTML or SVG attachment as opaque octet-stream download, never as markup", async () => {
    const token = "htmlatt7e21";
    const payload = btoa("<script>alert(1)</script>");
    const raw = [
      "From: Alice <alice@example.org>",
      "To: a@example.test",
      `Subject: ${token}`,
      "Message-ID: <html-7e21@example.org>",
      "Date: Tue, 03 Mar 2026 09:30:00 +0000",
      'Content-Type: multipart/mixed; boundary="B"',
      "",
      "--B",
      "Content-Type: text/plain; charset=utf-8",
      "",
      "Body.",
      "--B",
      'Content-Type: text/html; name="page.html"',
      'Content-Disposition: attachment; filename="page.html"',
      "Content-Transfer-Encoding: base64",
      "",
      payload,
      "--B--",
      "",
    ].join("\r\n");
    await ingest(raw);
    const msg = await findBySubject("inbox-a", token);
    const meta = msg!.attachments[0]!;

    const res = await apiCall(app, bindings, `/inboxes/inbox-a/attachments/${meta.id}?msg=${msg!.id}`);
    expect(res.status).toBe(200);
    expect(res.headers.get("Content-Type")).toBe("application/octet-stream");
    expect(res.headers.get("Content-Disposition")).toMatch(/^attachment;/);
    expect(res.headers.get("X-Content-Type-Options")).toBe("nosniff");
    expect(await res.text()).toBe("<script>alert(1)</script>");
  });

  it("lists each inbox with the addresses it may send as", async () => {
    const res = await request("/inboxes");
    expect(res.status).toBe(200);
    const body = (await res.json()) as { inboxes: { id: string; address: Address; kind: string; sendAs: Address[] }[] };
    expect(body.inboxes[0]).toEqual({
      id: "inbox-a",
      address: { address: "a@example.test" },
      kind: "personal",
      sendAs: [{ address: "a@example.test" }],
    });
  });

  it("keeps a blob that a draft still references when its message is deleted", async () => {
    const token = "keepblob2a94";
    await ingest(attachmentMail("<keep-2a94@example.org>", token));
    const msg = await findBySubject("inbox-a", token);
    const meta = msg!.attachments[0]!;

    await apiCall(
      app,
      bindings,
      "/inboxes/inbox-a/drafts/draft-keep-1",
      jsonInit("PUT", { from: FROM, to: [], attachments: [meta] }),
    );
    await apiCall(app, bindings, "/inboxes/inbox-a/messages", jsonInit("DELETE", { ids: [msg!.id] }));
    expect(await env.MAIL_BLOB.get(meta.r2Key)).not.toBeNull();

    await apiCall(app, bindings, "/inboxes/inbox-a/drafts/draft-keep-1", { method: "DELETE" });
    expect(await env.MAIL_BLOB.get(meta.r2Key)).toBeNull();
  });

  it("exports the text/calendar part of a message as ICS", async () => {
    const token = "invite8c0f";
    await ingest(calendarMail("<cal-8c0f@example.org>", token));
    const msg = await findBySubject("inbox-a", token);
    expect(msg?.calendar).toBe(true);

    const res = await apiCall(app, bindings, `/inboxes/inbox-a/messages/${msg!.id}/calendar`);
    expect(res.status).toBe(200);
    expect(res.headers.get("Content-Type")).toBe("text/calendar; charset=utf-8");
    expect(res.headers.get("X-Content-Type-Options")).toBe("nosniff");
    expect(await res.text()).toContain("SUMMARY:Standup");
  });

  it("returns 404 for the calendar of a message without one", async () => {
    const token = "nocal1f77";
    await ingest(plainMail("<nocal-1f77@example.org>", token));
    const msg = await findBySubject("inbox-a", token);
    const res = await apiCall(app, bindings, `/inboxes/inbox-a/messages/${msg!.id}/calendar`);
    expect(res.status).toBe(404);
  });

  it("builds a Content-Disposition that cannot inject headers", () => {
    const header = contentDisposition('evil"\r\nSet-Cookie: x=1.txt');
    expect(header).not.toMatch(/[\r\n]/);
    expect(header.startsWith("attachment;")).toBe(true);
  });
});

describe("live events", () => {
  function listen(userKey: string) {
    const stub = bindings.MAIL_EVENTS!.get(bindings.MAIL_EVENTS!.idFromName(userKey)) as unknown as DurableObjectStub;
    return stub.fetch("http://events.test/", { headers: { Upgrade: "websocket" } }).then((res) => {
      const ws = res.webSocket!;
      ws.accept();
      const queue: string[] = [];
      let wake: ((message: string) => void) | undefined;
      ws.addEventListener("message", (e) => {
        const text = String(e.data);
        if (wake) {
          const resolve = wake;
          wake = undefined;
          resolve(text);
        } else {
          queue.push(text);
        }
      });
      return {
        next: () => (queue.length > 0 ? Promise.resolve(queue.shift()!) : new Promise<string>((r) => (wake = r))),
        pending: () => queue.length,
        close: () => ws.close(1000, "done"),
      };
    });
  }

  it("upgrades /events to a WebSocket that receives a published event", async () => {
    const res = await apiCall(app, bindings, "/events", { headers: { Upgrade: "websocket" } });
    expect(res.status).toBe(101);
    const ws = res.webSocket!;
    ws.accept();
    const received = new Promise<string>((resolve) => ws.addEventListener("message", (e) => resolve(String(e.data))));

    const stub = bindings.MAIL_EVENTS!.get(bindings.MAIL_EVENTS!.idFromName("user-1")) as unknown as DurableObjectStub<{
      publish(event: unknown): Promise<void>;
    }>;
    await stub.publish({ type: "changed", inboxId: "inbox-a" });
    expect(JSON.parse(await received)).toEqual({ type: "changed", inboxId: "inbox-a" });
    ws.close(1000, "done");
  });

  it("notifies the acting user and each watcher exactly once", async () => {
    const watched = createMailApi({
      host,
      listInboxes: async () => [],
      canAccess: async (_c, inboxId) => inboxId === "inbox-a",
      userKey: () => "watch-actor",
      watchers: async () => ["watch-second", "watch-actor"],
    });
    const actor = await listen("watch-actor");
    const second = await listen("watch-second");
    const third = await listen("watch-third-not-watching");

    const res = await apiCall(watched, bindings, "/inboxes/inbox-a/messages", jsonInit("PATCH", { ids: ["none"], patch: { read: true } }));
    expect(res.status).toBe(200);

    expect(JSON.parse(await actor.next())).toEqual({ type: "changed", inboxId: "inbox-a" });
    expect(JSON.parse(await second.next())).toEqual({ type: "changed", inboxId: "inbox-a" });
    await new Promise((r) => setTimeout(r, 50));
    expect(actor.pending()).toBe(0);
    expect(second.pending()).toBe(0);
    expect(third.pending()).toBe(0);
    actor.close();
    second.close();
    third.close();
  });

  it("still succeeds and notifies the actor when a watcher lookup fails", async () => {
    const broken = createMailApi({
      host,
      listInboxes: async () => [],
      canAccess: async (_c, inboxId) => inboxId === "inbox-a",
      userKey: () => "broken-actor",
      watchers: async () => {
        throw new Error("lookup down");
      },
    });
    const actor = await listen("broken-actor");
    const res = await apiCall(broken, bindings, "/inboxes/inbox-a/messages", jsonInit("PATCH", { ids: ["none"], patch: { read: true } }));
    expect(res.status).toBe(200);
    expect(JSON.parse(await actor.next())).toEqual({ type: "changed", inboxId: "inbox-a" });
    actor.close();
  });
});

// ---------------------------------------------------------------------------
// Contacts, calendar invites, RSVPs, the Sent warning path and Message-ID reuse.
// ---------------------------------------------------------------------------

function inviteMail(messageId: string, subject: string, attendee: string): string {
  return [
    "From: Olivia <org@example.org>",
    `To: ${attendee}`,
    `Subject: ${subject}`,
    `Message-ID: ${messageId}`,
    "Date: Wed, 04 Mar 2026 14:00:00 +0000",
    'Content-Type: multipart/alternative; boundary="ALT"',
    "",
    "--ALT",
    "Content-Type: text/plain; charset=utf-8",
    "",
    "Please come.",
    "--ALT",
    "Content-Type: text/calendar; charset=utf-8; method=REQUEST",
    "",
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    "METHOD:REQUEST",
    "BEGIN:VEVENT",
    `UID:${messageId}`,
    "SEQUENCE:1",
    "DTSTART;TZID=America/New_York:20260308T033000",
    "DTEND;TZID=America/New_York:20260308T040000",
    "SUMMARY:Review",
    "ORGANIZER;CN=Olivia:mailto:org@example.org",
    `ATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:${attendee}`,
    "END:VEVENT",
    "END:VCALENDAR",
    "--ALT--",
    "",
  ].join("\r\n");
}

describe("contacts", () => {
  it("suggests recipients after a delivered send, but never from received mail", async () => {
    const token = "suggest3a7f";
    const email = fakeEmail();
    const sent = await apiCall(
      app,
      sendingEnv(email),
      "/inboxes/inbox-a/send",
      jsonInit("POST", { from: FROM, to: [{ address: `Bob-${token}@example.test`, name: "Bob" }], subject: token, textBody: "hi" }),
    );
    expect(sent.status).toBe(200);
    await ingest(plainMail("<from-carl-3a7f@example.org>", `${token}-received`));

    const res = await apiCall(app, bindings, `/inboxes/inbox-a/contacts?q=${token}`);
    const body = (await res.json()) as { contacts: { address: string; name: string; saved: boolean }[] };
    expect(body.contacts).toEqual([{ address: `bob-${token}@example.test`, name: "Bob", saved: false }]);

    const none = (await (await apiCall(app, bindings, "/inboxes/inbox-a/contacts?q=alice@example.org")).json()) as {
      contacts: unknown[];
    };
    expect(none.contacts).toEqual([]);
  });

  it("saves and deletes contacts, and lists saved ones first", async () => {
    const put = await apiCall(app, bindings, "/inboxes/inbox-a/contacts", jsonInit("PUT", { address: "Pat@Example.test", name: "Pat" }));
    expect(put.status).toBe(200);
    expect(await put.json()).toEqual({ contact: { address: "pat@example.test", name: "Pat", saved: true } });

    const listed = (await (await apiCall(app, bindings, "/inboxes/inbox-a/contacts?q=pat@example")).json()) as {
      contacts: { address: string; saved: boolean }[];
    };
    expect(listed.contacts[0]).toEqual({ address: "pat@example.test", name: "Pat", saved: true });

    const del = await apiCall(app, bindings, "/inboxes/inbox-a/contacts", jsonInit("DELETE", { address: "pat@example.test" }));
    expect(del.status).toBe(200);
    const after = (await (await apiCall(app, bindings, "/inboxes/inbox-a/contacts?q=pat@example")).json()) as { contacts: unknown[] };
    expect(after.contacts).toEqual([]);
  });

  it("escapes LIKE wildcards in the search", async () => {
    await apiCall(app, bindings, "/inboxes/inbox-a/contacts", jsonInit("PUT", { address: "wild_card@example.test", name: "" }));
    await apiCall(app, bindings, "/inboxes/inbox-a/contacts", jsonInit("PUT", { address: "wildXcard@example.test", name: "" }));
    const underscore = (await (await apiCall(app, bindings, "/inboxes/inbox-a/contacts?q=wild_card")).json()) as {
      contacts: { address: string }[];
    };
    expect(underscore.contacts.map((c) => c.address)).toEqual(["wild_card@example.test"]);

    const percent = (await (await apiCall(app, bindings, "/inboxes/inbox-a/contacts?q=%25")).json()) as { contacts: unknown[] };
    expect(percent.contacts).toEqual([]);
  });

  it("merges directory results without duplicates", async () => {
    const dirApp = createMailApi({
      host,
      listInboxes: async () => [],
      canAccess: async (_c, inboxId) => inboxId === "inbox-a",
      userKey: () => "user-1",
      directory: async () => [
        { address: "pat@example.test", name: "Pat from staff" },
        { address: "staff@example.test", name: "Staff" },
      ],
    });
    const body = (await (await apiCall(dirApp, bindings, "/inboxes/inbox-a/contacts?q=staff")).json()) as {
      contacts: { address: string; saved: boolean }[];
    };
    const addresses = body.contacts.map((c) => c.address);
    expect(new Set(addresses).size).toBe(addresses.length);
    expect(addresses).toContain("staff@example.test");
    expect(body.contacts.find((c) => c.address === "pat@example.test")?.saved).toBe(false);
  });

  it("still returns stored contacts when the directory fails", async () => {
    await apiCall(app, bindings, "/inboxes/inbox-a/contacts", jsonInit("PUT", { address: "stored-dir@example.test", name: "Stored" }));
    const failing = createMailApi({
      host,
      listInboxes: async () => [],
      canAccess: async (_c, inboxId) => inboxId === "inbox-a",
      userKey: () => "user-1",
      directory: async () => {
        throw new Error("directory down");
      },
    });
    const res = await apiCall(failing, bindings, "/inboxes/inbox-a/contacts?q=stored-dir");
    expect(res.status).toBe(200);
    const body = (await res.json()) as { contacts: { address: string }[] };
    expect(body.contacts.map((c) => c.address)).toEqual(["stored-dir@example.test"]);
  });
});

/** The decoded text/calendar part of a raw message (its body is base64 in the MIME). */
function calendarPart(raw: string): string {
  const start = raw.indexOf("Content-Type: text/calendar");
  const body = raw.slice(raw.indexOf("\r\n\r\n", start) + 4);
  const lines: string[] = [];
  for (const line of body.split("\r\n")) {
    if (line.startsWith("--")) break;
    if (line.length > 0) lines.push(line);
  }
  return new TextDecoder().decode(Uint8Array.from(atob(lines.join("")), (c) => c.charCodeAt(0)));
}

describe("calendar invites", () => {
  it("returns the parsed invite with myStatus and the send-as match", async () => {
    const token = "invview9d1";
    await ingest(inviteMail("<invite-view-9d1@example.org>", token, "a@example.test"));
    const msg = await findBySubject("inbox-a", token);
    const res = await apiCall(app, bindings, `/inboxes/inbox-a/messages/${msg!.id}/invite`);
    expect(res.status).toBe(200);
    const { invite } = (await res.json()) as {
      invite: { uid: string; summary: string; myStatus: string | null; invitedViaSendAs: boolean; attendee: string | null; start: unknown };
    };
    expect(invite.uid).toBe("<invite-view-9d1@example.org>");
    expect(invite.summary).toBe("Review");
    expect(invite.myStatus).toBeNull();
    expect(invite.invitedViaSendAs).toBe(true);
    expect(invite.attendee).toBe("a@example.test");
    expect(invite.start).toMatchObject({ kind: "tzid", tzid: "America/New_York", utc: "2026-03-08T07:30:00.000Z" });
  });

  it("refuses an RSVP when sending is off, with 402", async () => {
    const token = "rsvpoff4c66";
    await ingest(inviteMail("<rsvp-off-4c66@example.org>", token, "a@example.test"));
    const msg = await findBySubject("inbox-a", token);
    const res = await apiCall(app, bindings, `/inboxes/inbox-a/messages/${msg!.id}/rsvp`, jsonInit("POST", { status: "ACCEPTED" }));
    expect(res.status).toBe(402);
    expect(await res.json()).toEqual({ error: "sending_unavailable" });
  });

  it("refuses an RSVP from an inbox that was not invited, with 403", async () => {
    const token = "rsvpnot8e02";
    await ingest(inviteMail("<rsvp-not-8e02@example.org>", token, "someone-else@example.test"));
    const msg = await findBySubject("inbox-a", token);
    const email = fakeEmail();
    const res = await apiCall(app, sendingEnv(email), `/inboxes/inbox-a/messages/${msg!.id}/rsvp`, jsonInit("POST", { status: "ACCEPTED" }));
    expect(res.status).toBe(403);
    expect(await res.json()).toEqual({ error: "not_invited" });
    expect(email.sent).toHaveLength(0);
  });

  it("sends an RSVP only to the organizer, records it, and reports it as myStatus", async () => {
    const token = "rsvpok0b5a";
    await ingest(inviteMail("<rsvp-ok-0b5a@example.org>", token, "a@example.test"));
    const msg = await findBySubject("inbox-a", token);
    const email = fakeEmail();
    const res = await apiCall(app, sendingEnv(email), `/inboxes/inbox-a/messages/${msg!.id}/rsvp`, jsonInit("POST", { status: "DECLINED" }));
    expect(res.status).toBe(200);
    expect(email.sent.map((s) => s.to)).toEqual(["org@example.org"]);
    expect(email.sent[0].from).toBe("a@example.test");
    expect(calendarPart(email.sent[0].raw)).toContain("METHOD:REPLY");
    expect(calendarPart(email.sent[0].raw)).toContain("PARTSTAT=DECLINED");

    const view = (await (await apiCall(app, bindings, `/inboxes/inbox-a/messages/${msg!.id}/invite`)).json()) as {
      invite: { myStatus: string };
    };
    expect(view.invite.myStatus).toBe("DECLINED");
  });

  it("sends an invite with a REQUEST and validates its dates", async () => {
    const email = fakeEmail();
    const bad = await apiCall(
      app,
      sendingEnv(email),
      "/inboxes/inbox-a/invites",
      jsonInit("POST", { from: FROM, to: [{ address: "guest@example.test" }], summary: "x", start: "2026-06-01T10:00:00Z", end: "2026-06-01T09:00:00Z" }),
    );
    expect(bad.status).toBe(400);
    expect(email.sent).toHaveLength(0);

    const ok = await apiCall(
      app,
      sendingEnv(email),
      "/inboxes/inbox-a/invites",
      jsonInit("POST", { from: FROM, to: [{ address: "guest@example.test" }], summary: "Launch", start: "2026-06-01T09:00:00Z", end: "2026-06-01T10:00:00Z", location: "Hall" }),
    );
    expect(ok.status).toBe(200);
    const body = (await ok.json()) as { uid: string; messageId: string };
    expect(body.uid).toMatch(/@example\.test$/);
    expect(calendarPart(email.sent[0].raw)).toContain("METHOD:REQUEST");
    expect(calendarPart(email.sent[0].raw)).toContain("DTSTART:20260601T090000Z");
  });
});

describe("send warnings and retries", () => {
  it("returns success with a warning when the mail went out but saving to Sent failed", async () => {
    const email = fakeEmail();
    const failingStore = {
      get: (key: string) => bindings.MAIL_BLOB.get(key),
      delete: (key: string) => bindings.MAIL_BLOB.delete(key),
      put: async () => {
        throw new Error("r2 unavailable");
      },
    } as unknown as MailEnv["MAIL_BLOB"];
    const res = await apiCall(
      app,
      { ...sendingEnv(email), MAIL_BLOB: failingStore },
      "/inboxes/inbox-a/send",
      jsonInit("POST", { from: FROM, to: [{ address: "warn@example.test" }], subject: "warn", textBody: "hi" }),
    );
    expect(res.status).toBe(200);
    const body = (await res.json()) as { messageId: string; warning?: string; id?: string };
    expect(body.warning).toBe("saved_to_sent_failed");
    expect(body.id).toBeUndefined();
    expect(body.messageId).toBeTruthy();
    expect(email.sent.map((s) => s.to)).toEqual(["warn@example.test"]);
  });

  it("keeps the same Message-ID on every attempt of a retried draft", async () => {
    const draftId = "draft-msgid-1";
    await apiCall(
      app,
      bindings,
      `/inboxes/inbox-a/drafts/${draftId}`,
      jsonInit("PUT", { from: FROM, to: [{ address: "first@example.test" }, { address: "second@example.test" }], subject: "same", textBody: "hi" }),
    );
    const first = fakeEmail(["second@example.test"]);
    const partial = await apiCall(app, sendingEnv(first), "/inboxes/inbox-a/send", jsonInit("POST", { draftId }));
    expect(partial.status).toBe(502);
    const second = fakeEmail();
    const retry = await apiCall(app, sendingEnv(second), "/inboxes/inbox-a/send", jsonInit("POST", { draftId }));
    expect(retry.status).toBe(200);

    const idOf = (raw: string) => raw.match(/^Message-ID: (.+)$/m)?.[1];
    expect(idOf(first.sent[0].raw)).toBeTruthy();
    expect(idOf(second.sent[0].raw)).toBe(idOf(first.sent[0].raw));
  });
});

// ---------------------------------------------------------------------------
// deliveredTo, RSVP error paths 409 and 422.
// ---------------------------------------------------------------------------

function methodMail(messageId: string, subject: string, method: string | null, organizer: boolean, attendee: string): string {
  const lines = [
    "BEGIN:VCALENDAR",
    "VERSION:2.0",
    ...(method ? [`METHOD:${method}`] : []),
    "BEGIN:VEVENT",
    `UID:${messageId}`,
    "SEQUENCE:0",
    "DTSTART:20260601T090000Z",
    "DTEND:20260601T100000Z",
    `SUMMARY:${subject}`,
    ...(organizer ? ["ORGANIZER:mailto:org@example.org"] : []),
    `ATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:${attendee}`,
    "END:VEVENT",
    "END:VCALENDAR",
  ];
  return [
    "From: Olivia <org@example.org>",
    `To: ${attendee}`,
    `Subject: ${subject}`,
    `Message-ID: ${messageId}`,
    "Date: Wed, 04 Mar 2026 14:00:00 +0000",
    'Content-Type: multipart/alternative; boundary="ALT"',
    "",
    "--ALT",
    "Content-Type: text/plain; charset=utf-8",
    "",
    "Body.",
    "--ALT",
    `Content-Type: text/calendar; charset=utf-8; method=${method ?? "REQUEST"}`,
    "",
    ...lines,
    "--ALT--",
    "",
  ].join("\r\n");
}

describe("deliveredTo", () => {
  it("keeps one copy of a message sent to two addresses, records both, and notifies once", async () => {
    const token = "twoaddr5e10";
    const raw = plainMail("<two-addr-5e10@example.org>", token);
    const notified: string[] = [];
    const countingHost: MailHost = {
      ...host,
      onStored: async (inboxId) => {
        notified.push(inboxId);
      },
    };
    const deliver = (to: string) => {
      const bytes = new TextEncoder().encode(raw);
      const message = {
        raw: new ReadableStream({
          start(controller) {
            controller.enqueue(bytes);
            controller.close();
          },
        }),
        to,
        headers: new Headers(),
        setReject() {},
      } as unknown as ForwardableEmailMessage;
      return handleEmail(message, bindings, countingHost);
    };
    // Two copies arrive at the same time, for an alias and the catch-all address.
    await Promise.all([deliver("Alias-5e10@example.test"), deliver("catchall-5e10@example.test")]);
    await deliver("alias-5e10@example.test");

    const hits = await inbox("inbox-a").search(token, 10);
    expect(hits).toHaveLength(1);
    expect(hits[0]!.deliveredTo?.slice().sort()).toEqual(["alias-5e10@example.test", "catchall-5e10@example.test"]);
    expect(notified).toHaveLength(1);
  });

  it("leaves deliveredTo unset on sent mail and returns it from the thread route", async () => {
    const token = "thread7c3d";
    await ingest(plainMail("<thread-7c3d@example.org>", token), "thread-7c3d@example.test");
    const inbound = await findBySubject("inbox-a", token);
    expect(inbound!.deliveredTo).toEqual(["thread-7c3d@example.test"]);

    const thread = (await (await apiCall(app, bindings, `/inboxes/inbox-a/threads/${inbound!.threadId}`)).json()) as {
      messages: { deliveredTo?: string[] }[];
    };
    expect(thread.messages[0]!.deliveredTo).toEqual(["thread-7c3d@example.test"]);

    const email = fakeEmail();
    await apiCall(app, sendingEnv(email), "/inboxes/inbox-a/send", jsonInit("POST", { from: FROM, to: [{ address: "bob@example.test" }], subject: "sentdeliv", textBody: "x" }));
    const sent = await findBySubject("inbox-a", "sentdeliv");
    expect(sent!.folder).toBe("sent");
    expect(sent!.deliveredTo).toBeUndefined();
  });
});

describe("RSVP error paths", () => {
  it("refuses to RSVP to a CANCEL with 409 cancel_not_replyable", async () => {
    const token = "rsvpcancel1";
    await ingest(methodMail("<rsvp-cancel-1@example.org>", token, "CANCEL", true, "a@example.test"));
    const msg = await findBySubject("inbox-a", token);
    const res = await apiCall(app, sendingEnv(fakeEmail()), `/inboxes/inbox-a/messages/${msg!.id}/rsvp`, jsonInit("POST", { status: "ACCEPTED" }));
    expect(res.status).toBe(409);
    expect(await res.json()).toEqual({ error: "cancel_not_replyable" });
  });

  it("refuses to RSVP to a REPLY with 409 reply_not_replyable", async () => {
    const token = "rsvpreply2";
    await ingest(methodMail("<rsvp-reply-2@example.org>", token, "REPLY", true, "a@example.test"));
    const msg = await findBySubject("inbox-a", token);
    const res = await apiCall(app, sendingEnv(fakeEmail()), `/inboxes/inbox-a/messages/${msg!.id}/rsvp`, jsonInit("POST", { status: "ACCEPTED" }));
    expect(res.status).toBe(409);
    expect(await res.json()).toEqual({ error: "reply_not_replyable" });
  });

  it("refuses an invite with no organizer with 422 missing_organizer", async () => {
    const token = "rsvpnoorg3";
    await ingest(methodMail("<rsvp-noorg-3@example.org>", token, "REQUEST", false, "a@example.test"));
    const msg = await findBySubject("inbox-a", token);
    const res = await apiCall(app, sendingEnv(fakeEmail()), `/inboxes/inbox-a/messages/${msg!.id}/rsvp`, jsonInit("POST", { status: "ACCEPTED" }));
    expect(res.status).toBe(422);
    expect(await res.json()).toEqual({ error: "missing_organizer" });
  });

  it("refuses an unparseable invite with 422 invalid_invite", async () => {
    const token = "rsvpbad4f4";
    const raw = [
      "From: Olivia <org@example.org>",
      "To: a@example.test",
      `Subject: ${token}`,
      "Message-ID: <rsvp-bad-4f4@example.org>",
      "Date: Wed, 04 Mar 2026 14:00:00 +0000",
      'Content-Type: multipart/alternative; boundary="ALT"',
      "",
      "--ALT",
      "Content-Type: text/calendar; charset=utf-8; method=REQUEST",
      "",
      "BEGIN:VCALENDAR",
      "BEGIN:VEVENT",
      "SUMMARY:no uid here",
      "END:VEVENT",
      "END:VCALENDAR",
      "--ALT--",
      "",
    ].join("\r\n");
    await ingest(raw);
    const msg = await findBySubject("inbox-a", token);
    const res = await apiCall(app, sendingEnv(fakeEmail()), `/inboxes/inbox-a/messages/${msg!.id}/rsvp`, jsonInit("POST", { status: "ACCEPTED" }));
    expect(res.status).toBe(422);
    expect(await res.json()).toEqual({ error: "invalid_invite" });
  });
});

// ---------------------------------------------------------------------------
// Outbound limits, send error classification, and inbound timing.
// ---------------------------------------------------------------------------

/** A fake EMAIL binding that rejects the first `times` sends with an E_ code. */
function codedEmail(code: string, times = Number.POSITIVE_INFINITY) {
  const sent: SentMail[] = [];
  let failures = 0;
  const binding = {
    send: async (msg: EmailMessage) => {
      if (failures < times) {
        failures++;
        throw Object.assign(new Error(`${code}: refused`), { code });
      }
      sent.push({ to: msg.to, from: msg.from, raw: await new Response(msg.raw).text() });
      return { messageId: crypto.randomUUID() };
    },
  };
  return { sent, binding: binding as unknown as MailEnv["EMAIL"] };
}

function codedSendingEnv(email: ReturnType<typeof codedEmail>): MailEnv {
  return { ...bindings, EMAIL: email.binding, SENDING_ENABLED: "true" };
}

describe("outbound limits", () => {
  it("refuses more than 50 recipients before any send", async () => {
    const email = fakeEmail();
    const to = Array.from({ length: 51 }, (_, i) => ({ address: `many${i}@example.test` }));
    const res = await apiCall(app, sendingEnv(email), "/inboxes/inbox-a/send", jsonInit("POST", { from: FROM, to, subject: "x", textBody: "x" }));
    expect(res.status).toBe(400);
    expect(await res.json()).toEqual({ error: "too_many_recipients" });
    expect(email.sent).toHaveLength(0);
  });

  it("counts repeated recipients once", async () => {
    const email = fakeEmail();
    const to = Array.from({ length: 60 }, (_, i) => ({ address: `dup${i % 5}@example.test` }));
    const res = await apiCall(app, sendingEnv(email), "/inboxes/inbox-a/send", jsonInit("POST", { from: FROM, to, subject: "dedupe", textBody: "x" }));
    expect(res.status).toBe(200);
    expect(email.sent).toHaveLength(5);
  });

  it("refuses a subject over 998 characters before any send", async () => {
    const email = fakeEmail();
    const res = await apiCall(app, sendingEnv(email), "/inboxes/inbox-a/send", jsonInit("POST", { from: FROM, to: [{ address: "s@example.test" }], subject: "s".repeat(999), textBody: "x" }));
    expect(res.status).toBe(400);
    expect(await res.json()).toEqual({ error: "subject_too_long" });
    expect(email.sent).toHaveLength(0);
  });

  it("refuses more than 32 attachments before looking any of them up", async () => {
    const email = fakeEmail();
    const attachments = Array.from({ length: 33 }, (_, i) => ({ id: `a${i}`, filename: "f.txt", mimeType: "text/plain", size: 1, r2Key: `att/inbox-a/missing-${i}` }));
    const res = await apiCall(app, sendingEnv(email), "/inboxes/inbox-a/send", jsonInit("POST", { from: FROM, to: [{ address: "t@example.test" }], attachments }));
    expect(res.status).toBe(400);
    expect(await res.json()).toEqual({ error: "too_many_attachments" });
    expect(email.sent).toHaveLength(0);
  });

  it("fails a draft at once on a permanent send error, and never retries it", async () => {
    const draftId = "draft-permanent-1";
    await apiCall(app, bindings, `/inboxes/inbox-a/drafts/${draftId}`, jsonInit("PUT", { from: FROM, to: [{ address: "blocked@example.test" }], subject: "p", textBody: "x" }));
    const first = codedEmail("E_RECIPIENT_NOT_ALLOWED");
    const failed = await apiCall(app, codedSendingEnv(first), "/inboxes/inbox-a/send", jsonInit("POST", { draftId }));
    expect(failed.status).toBe(502);
    const body = (await failed.json()) as { exhausted: boolean; failed: { error: string }[] };
    expect(body.exhausted).toBe(true);
    expect(body.failed[0]!.error).toBe("E_RECIPIENT_NOT_ALLOWED");

    const again = await apiCall(app, sendingEnv(fakeEmail()), "/inboxes/inbox-a/send", jsonInit("POST", { draftId }));
    expect(again.status).toBe(409);
    expect(await again.json()).toEqual({ error: "send_retries_exhausted" });
    const kept = (await (await apiCall(app, bindings, `/inboxes/inbox-a/drafts/${draftId}`)).json()) as { draft: { sendError?: string } };
    expect(kept.draft.sendError).toContain("E_RECIPIENT_NOT_ALLOWED");
  });

  it("retries a rate-limited draft on a later attempt", async () => {
    const draftId = "draft-ratelimit-1";
    await apiCall(app, bindings, `/inboxes/inbox-a/drafts/${draftId}`, jsonInit("PUT", { from: FROM, to: [{ address: "rate@example.test" }], subject: "r", textBody: "x" }));
    const limited = codedEmail("E_RATE_LIMIT_EXCEEDED", 1);
    const first = await apiCall(app, codedSendingEnv(limited), "/inboxes/inbox-a/send", jsonInit("POST", { draftId }));
    expect(first.status).toBe(502);
    expect(((await first.json()) as { exhausted: boolean }).exhausted).toBe(false);

    const second = fakeEmail();
    const retry = await apiCall(app, sendingEnv(second), "/inboxes/inbox-a/send", jsonInit("POST", { draftId }));
    expect(retry.status).toBe(200);
    expect(second.sent.map((s) => s.to)).toEqual(["rate@example.test"]);
  });
});

/** A message whose base64 attachment is `megabytes` MiB (a repeated 76-column base64 line). */
function bigAttachmentMail(messageId: string, subject: string, megabytes: number): string {
  const bytes = megabytes * 1024 * 1024;
  const base64Length = Math.ceil(bytes / 3) * 4;
  const line = "QUJD".repeat(19);
  const lines: string[] = [];
  for (let remaining = base64Length; remaining > 0; remaining -= 76) lines.push(remaining >= 76 ? line : line.slice(0, remaining));
  return [
    "From: Alice <alice@example.org>",
    "To: a@example.test",
    `Subject: ${subject}`,
    `Message-ID: ${messageId}`,
    "Date: Tue, 03 Mar 2026 09:30:00 +0000",
    'Content-Type: multipart/mixed; boundary="BIG"',
    "",
    "--BIG",
    "Content-Type: text/plain; charset=utf-8",
    "",
    "See attached.",
    "--BIG",
    'Content-Type: application/octet-stream; name="big.bin"',
    'Content-Disposition: attachment; filename="big.bin"',
    "Content-Transfer-Encoding: base64",
    "",
    lines.join("\r\n"),
    "--BIG--",
    "",
  ].join("\r\n");
}

describe("inbound timing (wall-clock estimate, not CPU time)", () => {
  it("times handleEmail for a 10 KB message and 1, 5 and 20 MB attachments", async () => {
    const results: Record<string, number> = {};
    const body = "Body text line. ".repeat(Math.ceil((10 * 1024) / 16));
    const cases: { label: string; raw: string }[] = [
      {
        label: "10KB-message",
        raw: [
          "From: Alice <alice@example.org>",
          "To: a@example.test",
          "Subject: timing-10kb",
          "Message-ID: <timing-10kb@example.org>",
          "Date: Tue, 03 Mar 2026 09:30:00 +0000",
          "Content-Type: text/plain; charset=utf-8",
          "",
          body,
        ].join("\r\n"),
      },
      { label: "1MB-attachment", raw: bigAttachmentMail("<timing-1mb@example.org>", "timing-1mb", 1) },
      { label: "5MB-attachment", raw: bigAttachmentMail("<timing-5mb@example.org>", "timing-5mb", 5) },
      { label: "20MB-attachment", raw: bigAttachmentMail("<timing-20mb@example.org>", "timing-20mb", 20) },
    ];
    for (const c of cases) {
      const start = performance.now();
      await ingest(c.raw);
      results[c.label] = Math.round(performance.now() - start);
    }
    console.log("INBOUND_TIMING_MS " + JSON.stringify(results));
    expect(Object.keys(results)).toHaveLength(4);
  });
});
