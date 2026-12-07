import type { AttachmentMeta, InboxId, MailEnv, MailHost, StoredMessage } from "../types.ts";
import { auditSafely, deleteBlobs } from "../outbound/index.ts";
import { spamVerdict, parseAuthResults, trustedAuthResults } from "./auth.ts";
import { makeSnippet, parseMime } from "./parse.ts";

/** RPC surface of the inbox Durable Object used by the inbound handler. */
interface InboxStub {
  storeInbound(input: Omit<StoredMessage, "threadId" | "id">): Promise<{ message: StoredMessage; duplicate: boolean }>;
}

/** The Worker `email()` handler: parse the message with postal-mime, save it, and notify. */
export async function handleEmail(message: ForwardableEmailMessage, env: MailEnv, host: MailHost): Promise<void> {
  const inboxIds = await host.resolveRecipient(message.to);
  if (inboxIds.length === 0) {
    await auditSafely(host, {
      inboxId: "",
      actorId: null,
      action: "mail.receive.rejected",
      targetKind: "inbox",
      targetId: message.to.trim().toLowerCase(),
      detail: { reason: "unknown_recipient", from: message.from, size: message.rawSize },
    });
    message.setReject("Unknown recipient");
    return;
  }

  const raw = await new Response(message.raw).arrayBuffer();
  const mail = await parseMime(raw);
  const auth = parseAuthResults(trustedAuthResults(mail.headers));
  const spamReason = spamVerdict(auth);

  for (const inboxId of inboxIds) {
    const rawR2Key = `raw/${inboxId}/${crypto.randomUUID()}.eml`;
    await env.MAIL_BLOB.put(rawR2Key, raw, { httpMetadata: { contentType: "message/rfc822" } });
    const attachments: AttachmentMeta[] = [];
    for (const att of mail.attachments) {
      const id = crypto.randomUUID();
      const r2Key = `att/${inboxId}/${id}`;
      await env.MAIL_BLOB.put(r2Key, att.content, { httpMetadata: { contentType: att.mimeType } });
      attachments.push({ id, filename: att.filename, mimeType: att.mimeType, size: att.size, contentId: att.contentId, r2Key });
    }

    const stub = env.INBOX.get(env.INBOX.idFromName(inboxId)) as unknown as InboxStub;
    const result = await stub.storeInbound({
      inboxId,
      messageId: mail.messageId ?? "",
      inReplyTo: mail.inReplyTo,
      references: mail.references,
      from: mail.from,
      to: mail.to,
      cc: mail.cc,
      bcc: mail.bcc,
      replyTo: mail.replyTo,
      subject: mail.subject,
      snippet: makeSnippet(mail.text, mail.html),
      textBody: mail.text,
      htmlBody: mail.html,
      date: mail.date,
      receivedAt: Date.now(),
      folder: spamReason ? "spam" : "inbox",
      labels: [],
      read: false,
      starred: false,
      attachments,
      rawR2Key,
      auth,
      spamReason,
      calendar: mail.calendar,
      deliveredTo: [message.to.trim().toLowerCase()],
    });

    if (result.duplicate) {
      await deleteBlobs(env, [rawR2Key, ...attachments.map((a) => a.r2Key)]);
      continue;
    }
    await auditSafely(host, {
      inboxId,
      actorId: null,
      action: "mail.receive.stored",
      targetKind: "message",
      targetId: result.message.id,
      detail: {
        from: mail.from.address,
        subject: mail.subject,
        size: raw.byteLength,
        spam: result.message.folder === "spam",
      },
    });
    await notify(host, inboxId, result.message);
  }
}

/** A notification failure must not bounce mail that is already stored. */
async function notify(host: MailHost, inboxId: InboxId, message: StoredMessage): Promise<void> {
  if (message.folder === "spam") return;
  try {
    await host.onStored?.(inboxId, message);
  } catch (err) {
    console.error("on_stored_failed", inboxId, err);
  }
}
