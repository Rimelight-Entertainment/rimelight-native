import { Hono } from "hono";
import api from "#api/server";
import { receiveEmail } from "#workers/inbox";
import type { Env as InboxEnv } from "#workers/inbox/types";
import { runTrashCleanup } from "#tasks/cleanup";
import { runNotificationProducers } from "#tasks/notifications";
import { ownerId } from "#api/lib/owner";

export { MailboxDO } from "./workers/inbox/durableObject/index";

/** The inbox worker reads its mailbox bucket as `BUCKET`; here that is the personal R2 bucket. */
const inboxEnv = (env: Env): InboxEnv =>
  ({ ...env, BUCKET: (env as any).PERSONAL_BLOB }) as unknown as InboxEnv;

/** The cron schedules in `cloudflare.config.ts` and `wrangler.bundle.jsonc`. Each one runs one job. */
export const CRON_TRASH_CLEANUP = "0 3 * * *";
export const CRON_NOTIFICATIONS = "*/15 * * * *";

export const scheduled = async (controller: ScheduledController, env: Env, ctx: ExecutionContext) => {
  if (!env.DB) return;
  if (controller.cron === CRON_TRASH_CLEANUP) {
    ctx.waitUntil(runTrashCleanup(env.DB));
    return;
  }
  if (controller.cron === CRON_NOTIFICATIONS) {
    ctx.waitUntil(
      runNotificationProducers(env.DB, ownerId()).then((result) => {
        if (result.error) console.error("[Notifications] run finished with errors:", result.error);
      }),
    );
  }
};

export const email = async (event: { raw: ReadableStream; rawSize: number }, env: Env) => {
  try {
    await receiveEmail(event, inboxEnv(env));
  } catch (e) {
    console.error("Failed to process incoming email:", (e as Error).message, (e as Error).stack);
    throw e;
  }
};

const app = new Hono<{ Bindings: Env }>();
app.route("/api", api);
app.notFound((c) => c.json({ error: "not_found" }, 404));

export default app;
