import { runInDurableObject } from "cloudflare:test";
import { env } from "cloudflare:workers";
import { describe, expect, it, vi } from "vitest";
import type { InboxDO } from "../src/inbox-do/index.ts";
import type { Address, StoredMessage } from "../src/types.ts";

type NewMessage = Omit<StoredMessage, "threadId" | "id">;

const ME: Address = { address: "me@example.test" };

function message(overrides: Partial<NewMessage> & Pick<NewMessage, "messageId">): NewMessage {
  return {
    inboxId: "inbox",
    references: [],
    from: { address: "alice@example.test", name: "Alice" },
    to: [ME],
    cc: [],
    bcc: [],
    subject: "Hello",
    snippet: "",
    textBody: "",
    date: 1000,
    receivedAt: 1000,
    folder: "inbox",
    labels: [],
    read: false,
    starred: false,
    attachments: [],
    rawR2Key: `raw/${overrides.messageId}.eml`,
    ...overrides,
  };
}

function inbox(name: string) {
  return env.INBOX.get(env.INBOX.idFromName(name)) as unknown as DurableObjectStub<InboxDO>;
}

describe("InboxDO", () => {
  it("threads a reply with the message it answers", async () => {
    const stub = inbox("threads");
    const first = await stub.storeMessage(message({ messageId: "<a@example.test>", subject: "Plan", date: 1000 }));
    const reply = await stub.storeMessage(
      message({
        messageId: "<b@example.test>",
        inReplyTo: "<a@example.test>",
        references: ["<a@example.test>"],
        subject: "Re: Plan",
        date: 2000,
      }),
    );

    expect(reply.threadId).toBe(first.threadId);
    const threads = await stub.listThreads({ limit: 10 });
    expect(threads).toHaveLength(1);
    expect(threads[0].count).toBe(2);
  });

  it("finds a message by a word from its body", async () => {
    const stub = inbox("search");
    await stub.storeMessage(message({ messageId: "<s@example.test>", textBody: "The quarterly budget review is Friday" }));

    const hits = await stub.search("budget", 10);
    expect(hits).toHaveLength(1);
    expect(hits[0].messageId).toBe("<s@example.test>");
  });

  it("sends mail from a blocklisted domain to spam", async () => {
    const stub = inbox("blocklist");
    await stub.addBlock("@spam.test");
    const msg = await stub.storeMessage(message({ messageId: "<x@spam.test>", from: { address: "x@spam.test" } }));

    expect(msg.folder).toBe("spam");
    expect(msg.spamReason).toBe("blocklist");
  });

  it("returns drafts whose scheduled time has passed", async () => {
    const stub = inbox("scheduled");
    const now = Date.now();
    await stub.saveDraft({
      id: "draft-1",
      inboxId: "scheduled",
      authorId: "user-1",
      from: ME,
      to: [{ address: "bob@example.test" }],
      cc: [],
      bcc: [],
      subject: "Later",
      htmlBody: "<p>hi</p>",
      textBody: "hi",
      references: [],
      attachments: [],
      scheduledAt: now - 60_000,
    });

    const due = await stub.dueScheduled(now);
    expect(due.map((d) => d.id)).toEqual(["draft-1"]);
    expect(due[0].from).toEqual(ME);
    expect(due[0].authorId).toBe("user-1");
  });

  it("sends a scheduled draft from an alarm set for its time", async () => {
    const stub = inbox("alarm");
    const at = Date.now() + 3_600_000;
    const draft = {
      id: "draft-alarm",
      inboxId: "alarm",
      authorId: "user-1",
      from: ME,
      to: [{ address: "bob@example.test" }],
      cc: [],
      bcc: [],
      subject: "Later",
      htmlBody: "",
      textBody: "",
      references: [],
      attachments: [],
    };
    const alarmAt = () => runInDurableObject(stub, (_, state) => state.storage.getAlarm());

    await stub.saveDraft(draft);
    expect(await alarmAt()).toBeNull();
    await stub.saveDraft({ ...draft, scheduledAt: at });
    expect(await alarmAt()).toBe(at);

    // Now due: the alarm sends it. The test sender leaves it there, so it is tried again later, not at once.
    await stub.saveDraft({ ...draft, scheduledAt: Date.now() - 1000 });
    await vi.waitFor(async () => {
      expect(await runInDurableObject(stub, (_, state) => state.storage.get("sent"))).toEqual(["draft-alarm"]);
    });
    expect(await alarmAt()).toBeGreaterThan(Date.now() + 60_000);
  });

  it("stores a sent message in the sent folder, read, without the blocklist", async () => {
    const stub = inbox("sent");
    await stub.addBlock("@spam.test");
    const sent = await stub.storeSent(
      message({ messageId: "<sent@example.test>", from: { address: "x@spam.test" }, folder: "inbox", read: false }),
    );

    expect(sent.folder).toBe("sent");
    expect(sent.read).toBe(true);
    expect(sent.spamReason).toBeUndefined();
  });

  it("releases a shared raw object only when no message refers to it any more", async () => {
    const stub = inbox("shared-raw");
    const shared = "raw/shared-raw/one.eml";
    const first = await stub.storeMessage(message({ messageId: "<shared-1@example.test>", rawR2Key: shared }));
    const second = await stub.storeMessage(message({ messageId: "<shared-2@example.test>", rawR2Key: shared }));

    expect(await stub.deleteForever([first.id])).toEqual([]);
    expect(await stub.deleteForever([second.id])).toEqual([shared]);
  });
});
