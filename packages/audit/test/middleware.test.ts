import { describe, expect, it } from "vite-plus/test";
import { Hono } from "hono";
import { auditMiddleware, requestMeta } from "../src/middleware.ts";
import type { AuditEventInput, Recorder } from "../src/types.ts";

function recorderSpy(): { record: Recorder; events: AuditEventInput[] } {
  const events: AuditEventInput[] = [];
  return {
    events,
    record: async (e) => {
      events.push(e);
    },
  };
}

function app(record: Recorder, actor: string | null = "user-1") {
  const app = new Hono();
  app.use(
    "*",
    auditMiddleware({
      record,
      area: "space",
      actor: () => actor,
    }),
  );
  app.post("/items/:itemId/tags", (c) => c.json({ ok: true }, 201));
  app.put("/items/:itemId", (c) => c.json({ ok: true }));
  app.delete("/items/:itemId", (c) => c.json({ ok: false }, 404));
  app.get("/items/:itemId", (c) => c.json({ ok: true }));
  app.patch("/plain", (c) => c.json({ ok: true }, 200));
  return app;
}

describe("auditMiddleware", () => {
  it("records a 2xx POST with the route as action and the first param as target", async () => {
    const { record, events } = recorderSpy();
    const res = await app(record).request("/items/abc/tags", {
      method: "POST",
      headers: { "cf-connecting-ip": "198.51.100.7", "user-agent": "ua/1", "cf-ray": "ray-9" },
    });
    expect(res.status).toBe(201);
    expect(events).toEqual([
      {
        actorId: "user-1",
        area: "space",
        action: "post /items/:itemId/tags",
        targetKind: "route",
        targetId: "abc",
        ip: "198.51.100.7",
        userAgent: "ua/1",
        requestId: "ray-9",
      },
    ]);
  });

  it("records 2xx PUT, PATCH and DELETE but not GET", async () => {
    const { record, events } = recorderSpy();
    const a = app(record);
    await a.request("/items/1", { method: "PUT" });
    await a.request("/plain", { method: "PATCH" });
    await a.request("/items/1", { method: "GET" });
    expect(events.map((e) => e.action)).toEqual(["put /items/:itemId", "patch /plain"]);
  });

  it("does not record error responses", async () => {
    const { record, events } = recorderSpy();
    const res = await app(record).request("/items/1", { method: "DELETE" });
    expect(res.status).toBe(404);
    expect(events).toHaveLength(0);
  });

  it("uses custom action and target functions when given", async () => {
    const { record, events } = recorderSpy();
    const custom = new Hono();
    custom.use(
      "*",
      auditMiddleware({
        record,
        area: "drive",
        actor: () => null,
        action: () => "file.rename",
        target: () => ({ kind: "file", id: "f-7" }),
      }),
    );
    custom.patch("/files/:id", (c) => c.json({}));
    await custom.request("/files/x", { method: "PATCH" });
    expect(events[0]).toMatchObject({
      actorId: null,
      area: "drive",
      action: "file.rename",
      targetKind: "file",
      targetId: "f-7",
    });
  });

  it("generates a request id when cf-ray is absent", async () => {
    const { record, events } = recorderSpy();
    await app(record).request("/items/1", { method: "PUT" });
    expect(events[0]!.requestId).toMatch(/^[0-9a-f-]{36}$/);
    expect(events[0]!.ip).toBeNull();
  });

  it("hands the write to executionCtx.waitUntil when available", async () => {
    const { record, events } = recorderSpy();
    const waited: Promise<unknown>[] = [];
    const executionCtx = {
      waitUntil: (p: Promise<unknown>) => waited.push(p),
      passThroughOnException() {},
    };
    const res = await app(record).request(
      "/items/1",
      { method: "PUT" },
      undefined,
      executionCtx as unknown as ExecutionContext,
    );
    expect(res.status).toBe(200);
    expect(waited).toHaveLength(1);
    await Promise.all(waited);
    expect(events).toHaveLength(1);
  });
});

describe("requestMeta", () => {
  it("reads cloudflare headers and falls back to nulls and a generated id", async () => {
    const probe = new Hono();
    probe.get("/m", (c) => c.json(requestMeta(c)));
    const bare = (await (await probe.request("/m")).json()) as {
      ip: unknown;
      userAgent: unknown;
      requestId: string;
    };
    expect(bare.ip).toBeNull();
    expect(bare.userAgent).toBeNull();
    expect(bare.requestId.length).toBeGreaterThan(10);
    const full = await (
      await probe.request("/m", { headers: { "cf-connecting-ip": "1.2.3.4", "cf-ray": "abc" } })
    ).json();
    expect(full).toMatchObject({ ip: "1.2.3.4", requestId: "abc" });
  });
});
