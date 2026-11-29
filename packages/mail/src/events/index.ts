import { DurableObject } from "cloudflare:workers";
import type { InboxId, MailEnv, MailEvent, StoredMessage } from "../types.ts";

/**
 * One per user (named by the app's user key). Holds the WebSocket connections of that
 * user's open clients using the hibernation API, so idle sockets do not keep it running.
 */
export class MailEventsDO extends DurableObject<MailEnv> {
  override async fetch(req: Request): Promise<Response> {
    if (req.headers.get("Upgrade") !== "websocket") {
      return new Response("expected websocket upgrade", { status: 426 });
    }
    const pair = new WebSocketPair();
    const client = pair[0];
    const server = pair[1];
    this.ctx.acceptWebSocket(server);
    return new Response(null, { status: 101, webSocket: client });
  }

  /** Send an event as JSON to every connected socket of this user. */
  async publish(event: MailEvent): Promise<void> {
    const payload = JSON.stringify(event);
    for (const ws of this.ctx.getWebSockets()) {
      try {
        ws.send(payload);
      } catch {
        // The socket is already closing; its close handler removes it.
      }
    }
  }

  // Clients only receive events; inbound frames are ignored.
  override webSocketMessage(_ws: WebSocket, _message: string | ArrayBuffer): void {}

  override webSocketClose(ws: WebSocket, code: number, reason: string, _wasClean: boolean): void {
    ws.close(code, reason);
  }

  override webSocketError(ws: WebSocket, _error: unknown): void {
    ws.close(1011, "error");
  }
}

/**
 * Publish a "changed" event for an inbox to each of the given users, after a message of it was parsed.
 * Failures are logged, never thrown: the event is a refresh hint, and the data is already stored.
 */
export async function notifyChanged(env: MailEnv, userKeys: string[], inboxId: InboxId): Promise<void> {
  const ns = env.MAIL_EVENTS;
  if (!ns) return;
  const event: MailEvent = { type: "changed", inboxId };
  await Promise.all(
    [...new Set(userKeys)].map(async (key) => {
      try {
        await (ns.get(ns.idFromName(key)) as unknown as DurableObjectStub<MailEventsDO>).publish(event);
      } catch (err) {
        console.error("notify_changed_failed", key, err);
      }
    }),
  );
}

/**
 * Publish a "message" event for a newly stored message to each of the given users.
 * Apps call this from MailHost.onStored. Spam is never announced. Failures are logged and
 * never thrown, because the message is already stored and the caller must not see an error.
 */
export async function notifyStored(
  env: MailEnv,
  userKeys: string[],
  inboxId: InboxId,
  msg: StoredMessage,
): Promise<void> {
  const ns = env.MAIL_EVENTS;
  if (!ns || msg.folder === "spam") return;
  const event: MailEvent = {
    type: "message",
    inboxId,
    threadId: msg.threadId,
    messageId: msg.messageId,
    subject: msg.subject,
    from: msg.from,
  };
  await Promise.all(
    [...new Set(userKeys)].map(async (key) => {
      try {
        await (ns.get(ns.idFromName(key)) as unknown as DurableObjectStub<MailEventsDO>).publish(event);
      } catch (err) {
        console.error("notify_stored_failed", key, err);
      }
    }),
  );
}
