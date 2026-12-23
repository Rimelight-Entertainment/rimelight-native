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
  InboxDO: class InboxDO {},
  allInboxIds: mocks.allInboxIds,
  personalMailHost: () => ({}),
}));
vi.mock("#api/server", async () => {
  const { Hono } = await import("hono");
  return { default: new Hono().get("/ping", (c) => c.text("pong")) };
});

const CRON = "*/15 * * * *";
const at = (hour: number, minute: number) => Date.UTC(2026, 0, 1, hour, minute);
const NOON = at(12, 0);
const CLEANUP_TICK = at(3, 0);
const AUDIT_TICK = at(3, 30);

const env = {
  DB: {} as D1Database,
  MAIL_BLOB: {},
  INBOX: {},
  MAIL_EVENTS: {},
  EMAIL: {},
  SENDING_ENABLED: "false",
} as unknown as Env;

/** Runs a scheduled event and waits for every job it started with `waitUntil`. */
async function fireCron(scheduledTime: number): Promise<void> {
  const pending: Promise<unknown>[] = [];
  const ctx = { waitUntil: (p: Promise<unknown>) => pending.push(p) } as unknown as ExecutionContext;
  const { default: handler } = await import("./fetch");
  handler.scheduled({ cron: CRON, scheduledTime, noRetry: () => {} } as unknown as ScheduledController, env, ctx);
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

  it("runs only the notification producers on an ordinary tick", async () => {
    await fireCron(NOON);
    expect(mocks.runNotificationProducers).toHaveBeenCalledWith(env.DB, "owner@example.com");
    expect(mocks.runTrashCleanup).not.toHaveBeenCalled();
    expect(mocks.runScheduled).not.toHaveBeenCalled();
    expect(mocks.runPersonalAuditJobs).not.toHaveBeenCalled();
  });

  it("adds the trash clean-up and the mail sweep over every inbox at 03:00", async () => {
    await fireCron(CLEANUP_TICK);
    expect(mocks.runTrashCleanup).toHaveBeenCalledTimes(1);
    expect(mocks.runScheduled.mock.calls[0][2]).toEqual(["inbox-1"]);
    expect(mocks.runNotificationProducers).toHaveBeenCalledTimes(1);
    expect(mocks.runPersonalAuditJobs).not.toHaveBeenCalled();
  });

  it("adds the audit jobs at 03:30", async () => {
    await fireCron(AUDIT_TICK);
    expect(mocks.runPersonalAuditJobs).toHaveBeenCalledTimes(1);
    expect(mocks.runTrashCleanup).not.toHaveBeenCalled();
    expect(mocks.runScheduled).not.toHaveBeenCalled();
  });

  it("logs a failed job and does not reject, so the event finishes", async () => {
    const error = vi.spyOn(console, "error").mockImplementation(() => {});
    mocks.runScheduled.mockRejectedValue(new Error("boom"));
    await expect(fireCron(CLEANUP_TICK)).resolves.toBeUndefined();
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
