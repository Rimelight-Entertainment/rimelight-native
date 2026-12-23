import { InboxDO as MailInboxDO } from "../src/inbox-do/index.ts";
import type { InboxId } from "../src/types.ts";

/** Records what the alarm asked to send. It reads through its own stub first, as `runScheduled` does. */
export class InboxDO extends MailInboxDO {
  protected override async sendDueDrafts(inboxId: InboxId, now: number): Promise<void> {
    const self = this.env.INBOX.get(this.env.INBOX.idFromName(inboxId)) as unknown as MailInboxDO;
    const due = await self.dueScheduled(now);
    await this.ctx.storage.put("sent", due.map((d) => d.id));
  }
}

export { MailEventsDO } from "../src/events/index.ts";
