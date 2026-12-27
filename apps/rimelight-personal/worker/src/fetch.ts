import { Hono } from "hono";
import api from "#api/server";
import { handleEmail, runScheduled, type MailEnv } from "@rimelight/mail";
import { publicDriveApi } from "@rimelight/drive";
import { runTrashCleanup } from "#tasks/cleanup";
import { runNotificationProducers } from "#tasks/notifications";
import { ownerId } from "#api/lib/owner";
import { allInboxIds, personalMailHost } from "./mail";
import { runPersonalAuditJobs } from "./audit.ts";

export { MailEventsDO } from "@rimelight/mail";
export { InboxDO } from "./mail";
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

/** Runs one job. A failure is logged here, so it does not stop the other jobs of the same event. */
async function runJob(name: string, job: () => Promise<unknown>): Promise<void> {
  try {
    await job();
  } catch (e) {
    console.error(`[${name}] failed:`, (e as Error).message, (e as Error).stack);
  }
}

/**
 * The one cron, every 15 minutes (`cloudflare.config.ts`, `wrangler.bundle.jsonc` and `crates/personal_core/src/provision.rs`): the
 * free plan allows 5 per account. Notifications run on every tick. At 03:00 UTC the trash clean-up and the mail sweep run
 * too, and at 03:30 the audit jobs (retention, archive, exports and alerts). Scheduled mail is sent by each inbox's alarm;
 * the sweep only catches a draft whose alarm was lost.
 */
const scheduled = (controller: ScheduledController, env: Env, ctx: ExecutionContext): void => {
  if (!env.DB) return;
  const at = new Date(controller.scheduledTime);
  const atThree = at.getUTCHours() === 3;

  ctx.waitUntil(
    runJob("Notifications", async () => {
      const result = await runNotificationProducers(env.DB, ownerId());
      if (result.error) throw new Error(result.error);
    }),
  );
  if (atThree && at.getUTCMinutes() === 0) {
    ctx.waitUntil(
      runJob("Cleanup Cron", async () => {
        const result = await runTrashCleanup(env.DB);
        if (!result.success) throw new Error(result.error ?? "trash clean-up failed");
      }),
    );
    ctx.waitUntil(
      runJob("Mail", async () => {
        await runScheduled(mailEnv(env), personalMailHost(env), await allInboxIds(), Date.now());
      }),
    );
  }
  if (atThree && at.getUTCMinutes() === 30) {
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
