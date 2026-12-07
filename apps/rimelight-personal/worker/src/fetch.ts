import { Hono } from "hono";
import api from "#api/server";
import { handleEmail, runScheduled, type MailEnv } from "@rimelight/mail";
import { publicDriveApi } from "@rimelight/drive";
import { runTrashCleanup } from "#tasks/cleanup";
import { runNotificationProducers } from "#tasks/notifications";
import { ownerId } from "#api/lib/owner";
import { allInboxIds, personalMailHost } from "./mail";
import { runPersonalAuditJobs } from "./audit.ts";

export { InboxDO, MailEventsDO } from "@rimelight/mail";
export { CanvasRoom } from "#api/lib/canvas-room";
export { DriveDO } from "@rimelight/drive";

/** The mail module reads these bindings from the worker's env. */
const mailEnv = (env: Env): MailEnv => ({
  MAIL_BLOB: env.MAIL_BLOB,
  INBOX: env.INBOX,
  MAIL_EVENTS: env.MAIL_EVENTS,
  EMAIL: env.EMAIL,
  SENDING_ENABLED: env.SENDING_ENABLED,
});

/** The cron schedules in `cloudflare.config.ts`, `wrangler.bundle.jsonc` and `crates/core/src/provision.rs`. */
const CRON_TRASH_CLEANUP = "0 3 * * *";
const CRON_NOTIFICATIONS = "*/15 * * * *";
const CRON_MAIL = "*/5 * * * *";
/** 03:30 daily: the audit jobs (retention, archive, scheduled exports and alerts). After the trash clean-up. */
const CRON_AUDIT = "30 3 * * *";

/** Runs one job. A failure is logged here, so it does not stop the other jobs of the same event. */
async function runJob(name: string, job: () => Promise<unknown>): Promise<void> {
  try {
    await job();
  } catch (e) {
    console.error(`[${name}] failed:`, (e as Error).message, (e as Error).stack);
  }
}

/** Each schedule runs its own job. The handler reads the bindings from its `env` argument, like a request does. */
const scheduled = (controller: ScheduledController, env: Env, ctx: ExecutionContext): void => {
  if (!env.DB) return;
  if (controller.cron === CRON_TRASH_CLEANUP) {
    ctx.waitUntil(
      runJob("Cleanup Cron", async () => {
        const result = await runTrashCleanup(env.DB);
        if (!result.success) throw new Error(result.error ?? "trash clean-up failed");
      }),
    );
    return;
  }
  if (controller.cron === CRON_NOTIFICATIONS) {
    ctx.waitUntil(
      runJob("Notifications", async () => {
        const result = await runNotificationProducers(env.DB, ownerId());
        if (result.error) throw new Error(result.error);
      }),
    );
    return;
  }
  if (controller.cron === CRON_MAIL) {
    ctx.waitUntil(
      runJob("Mail", async () => {
        await runScheduled(mailEnv(env), personalMailHost(env), await allInboxIds(), Date.now());
      }),
    );
    return;
  }
  if (controller.cron === CRON_AUDIT) {
    ctx.waitUntil(runJob("Audit", () => runPersonalAuditJobs()));
  }
};

const email = async (message: ForwardableEmailMessage, env: Env): Promise<void> => {
  try {
    await handleEmail(message, mailEnv(env), personalMailHost(env));
  } catch (e) {
    console.error("Failed to process incoming email:", (e as Error).message, (e as Error).stack);
    throw e;
  }
};

const app = new Hono<{ Bindings: Env }>();
// The public drive files: no session, only files the owner made public (see packages/drive). Outside /api, so the
// Access check does not run here.
app.route("/public/drive", publicDriveApi());
app.route("/api", api);
app.notFound((c) => c.json({ error: "not_found" }, 404));

// The one entry point: Cloudflare calls fetch, scheduled and email on this default object. The Durable Object classes
// are the only other exports.
export default {
  fetch: (request: Request, env: Env, ctx: ExecutionContext) => app.fetch(request, env, ctx),
  scheduled,
  email,
} satisfies ExportedHandler<Env>;
