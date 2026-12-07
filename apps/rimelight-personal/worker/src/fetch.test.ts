import { beforeEach, describe, expect, it, vi } from "vite-plus/test";

// The entry point's three handlers, and nothing else exported but the Durable Object classes. The modules that read
// the runtime's `env` or bind Durable Objects are replaced here, so the test runs in plain Node.
const mocks = vi.hoisted(() => ({
  handleEmail: vi.fn(),
  runScheduled: vi.fn(),
  runTrashCleanup: vi.fn(),
  runNotificationProducers: vi.fn(),
  allInboxIds: vi.fn(),
  runPersonalAuditJobs: vi.fn(),
}));

vi.mock("@rimelight/mail", () => ({
  handleEmail: mocks.handleEmail,
  runScheduled: mocks.runScheduled,
  InboxDO: class InboxDO {},
  MailEventsDO: class MailEventsDO {},
}));
// The drive module binds a Durable Object from cloudflare:workers, which Node cannot load; the test only needs the names.
vi.mock("@rimelight/drive", async () => {
  const { Hono } = await import("hono");
  return { publicDriveApi: () => new Hono(), DriveDO: class DriveDO {} };
});
vi.mock("#tasks/cleanup", () => ({ runTrashCleanup: mocks.runTrashCleanup }));
vi.mock("./audit.ts", () => ({ runPersonalAuditJobs: mocks.runPersonalAuditJobs }));
vi.mock("#tasks/notifications", () => ({ runNotificationProducers: mocks.runNotificationProducers }));
vi.mock("#api/lib/owner", () => ({ ownerId: () => "owner@example.com" }));
vi.mock("#api/lib/canvas-room", () => ({ CanvasRoom: class CanvasRoom {} }));
vi.mock("./mail", () => ({
  allInboxIds: mocks.allInboxIds,
  personalMailHost: () => ({}),
}));
vi.mock("#api/server", async () => {
  const { Hono } = await import("hono");
  return { default: new Hono().get("/ping", (c) => c.text("pong")) };
});

const CRON_TRASH_CLEANUP = "0 3 * * *";
const CRON_NOTIFICATIONS = "*/15 * * * *";
const CRON_MAIL = "*/5 * * * *";
const CRON_AUDIT = "30 3 * * *";

const env = {
  DB: {} as D1Database,
  MAIL_BLOB: {},
  INBOX: {},
  MAIL_EVENTS: {},
  EMAIL: {},
  SENDING_ENABLED: "false",
} as unknown as Env;

/** Runs a scheduled event and waits for every job it started with `waitUntil`. */
async function fireCron(cron: string): Promise<void> {
  const pending: Promise<unknown>[] = [];
  const ctx = { waitUntil: (p: Promise<unknown>) => pending.push(p) } as unknown as ExecutionContext;
  const { default: handler } = await import("./fetch");
  handler.scheduled({ cron, scheduledTime: 0, noRetry: () => {} } as unknown as ScheduledController, env, ctx);
  await Promise.all(pending);
}

describe("the Worker's default export", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    mocks.runTrashCleanup.mockResolvedValue({ success: true });
    mocks.runNotificationProducers.mockResolvedValue({ inserted: 0 });
    mocks.runScheduled.mockResolvedValue(undefined);
    mocks.allInboxIds.mockResolvedValue(["inbox-1"]);
    mocks.runPersonalAuditJobs.mockResolvedValue(undefined);
    mocks.handleEmail.mockResolvedValue(undefined);
  });

  it("is the one handler object, and the only other exports are the Durable Object classes", async () => {
    const module = await import("./fetch");
    expect(Object.keys(module).sort()).toEqual(["CanvasRoom", "DriveDO", "InboxDO", "MailEventsDO", "default"]);
    const handler = module.default;
    expect(typeof handler.fetch).toBe("function");
    expect(typeof handler.scheduled).toBe("function");
    expect(typeof handler.email).toBe("function");
  });

  it("serves the API through fetch", async () => {
    const { default: handler } = await import("./fetch");
    const response = await handler.fetch(new Request("https://worker.example/api/ping"), env, {} as ExecutionContext);
    expect(await response.text()).toBe("pong");
    const missing = await handler.fetch(new Request("https://worker.example/nope"), env, {} as ExecutionContext);
    expect(missing.status).toBe(404);
  });

  it("runs only the trash clean-up on its schedule", async () => {
    await fireCron(CRON_TRASH_CLEANUP);
    expect(mocks.runTrashCleanup).toHaveBeenCalledTimes(1);
    expect(mocks.runNotificationProducers).not.toHaveBeenCalled();
    expect(mocks.runScheduled).not.toHaveBeenCalled();
  });

  it("runs only the notification producers on their schedule", async () => {
    await fireCron(CRON_NOTIFICATIONS);
    expect(mocks.runNotificationProducers).toHaveBeenCalledWith(env.DB, "owner@example.com");
    expect(mocks.runTrashCleanup).not.toHaveBeenCalled();
    expect(mocks.runScheduled).not.toHaveBeenCalled();
  });

  it("runs only the mail scheduler on its schedule, over every inbox", async () => {
    await fireCron(CRON_MAIL);
    expect(mocks.runScheduled).toHaveBeenCalledTimes(1);
    expect(mocks.runScheduled.mock.calls[0][2]).toEqual(["inbox-1"]);
    expect(mocks.runTrashCleanup).not.toHaveBeenCalled();
    expect(mocks.runNotificationProducers).not.toHaveBeenCalled();
  });

  it("runs only the audit jobs on their schedule", async () => {
    await fireCron(CRON_AUDIT);
    expect(mocks.runPersonalAuditJobs).toHaveBeenCalledTimes(1);
    expect(mocks.runTrashCleanup).not.toHaveBeenCalled();
    expect(mocks.runScheduled).not.toHaveBeenCalled();
  });

  it("logs a failed job and does not reject, so the event finishes", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.runScheduled.mockRejectedValue(new Error("boom"));
    await expect(fireCron(CRON_MAIL)).resolves.toBeUndefined();
    expect(error).toHaveBeenCalledWith("[Mail] failed:", "boom", expect.any(String));
    error.mockRestore();
  });

  it("hands an email to the mail module", async () => {
    const { default: handler } = await import("./fetch");
    const message = { to: "anyone@example.com" } as unknown as ForwardableEmailMessage;
    await handler.email(message, env);
    expect(mocks.handleEmail).toHaveBeenCalledWith(message, expect.objectContaining({ SENDING_ENABLED: "false" }), {});
  });
});
