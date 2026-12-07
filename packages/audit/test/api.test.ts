import { describe, expect, it } from "vite-plus/test";
import { auditApi } from "../src/api.ts";
import { appendAuditEvent } from "../src/append.ts";
import { createRecorder } from "../src/recorder.ts";
import type { AuditRecord } from "../src/types.ts";
import { MemoryStore } from "./memory-store.ts";
import { FakeArchive } from "./fake-archive.ts";

const ADA = "11111111-1111-4111-8111-111111111111";

function setup(opts: { archive?: boolean } = {}) {
  const store = new MemoryStore();
  store.names[ADA] = "Ada";
  const archive = new FakeArchive();
  const record = createRecorder(store);
  const api = auditApi({
    store,
    record,
    gate: async (c) =>
      c.req.header("x-deny")
        ? new Response("nope", { status: 403 })
        : { actorId: ADA, name: "Ada" },
    ...(opts.archive === false ? {} : { archive: archive as unknown as R2Bucket }),
  });
  return { store, api, archive, record };
}

async function seed(
  store: MemoryStore,
  n: number,
  area = "space",
  at = new Date("2026-12-06T09:00:00.000Z"),
) {
  for (let i = 0; i < n; i += 1) {
    await appendAuditEvent(
      store,
      { actorId: ADA, area, action: "tag.create", targetKind: "tag", targetId: `t${i}` },
      new Date(at.getTime() + i),
    );
  }
}

describe("audit api", () => {
  it("rejects requests the gate refuses", async () => {
    const { api } = setup();
    const res = await api.request("/audit", { headers: { "x-deny": "1" } });
    expect(res.status).toBe(403);
  });

  it("pages events and records audit.view on the first page only", async () => {
    const { api, store } = setup();
    await seed(store, 5);
    const first = await api.request("/audit?limit=2");
    expect(first.status).toBe(200);
    const body = (await first.json()) as { events: AuditRecord[]; next: string | null };
    expect(body.events).toHaveLength(2);
    expect(body.next).not.toBeNull();
    const views = store.rows.filter((r) => r.action === "audit.view");
    expect(views).toHaveLength(1);

    const second = await api.request(`/audit?limit=2&cursor=${encodeURIComponent(body.next!)}`);
    const page2 = (await second.json()) as { events: AuditRecord[] };
    expect(page2.events).toHaveLength(2);
    expect(store.rows.filter((r) => r.action === "audit.view")).toHaveLength(1);
    expect(page2.events.map((e) => e.id)).not.toContain(body.events[0]!.id);
  });

  it("returns 400 with error and message for bad parameters", async () => {
    const { api } = setup();
    const res = await api.request("/audit?limit=999");
    expect(res.status).toBe(400);
    expect(await res.json()).toMatchObject({ error: "bad_request" });
  });

  it("exports csv with an attachment filename and records audit.export", async () => {
    const { api, store } = setup();
    await seed(store, 3);
    const res = await api.request("/audit/export?format=csv&area=space");
    expect(res.status).toBe(200);
    expect(res.headers.get("content-type")).toBe("text/csv; charset=utf-8");
    expect(res.headers.get("content-disposition")).toMatch(
      /^attachment; filename="audit-.*\.csv"$/,
    );
    const lines = (await res.text()).split("\r\n").filter(Boolean);
    expect(lines).toHaveLength(4);
    const exp = store.rows.find((r) => r.action === "audit.export");
    expect(exp?.detail).toMatchObject({ format: "csv", count: 3 });
  });

  it("exports jsonl and pdf and rejects unknown formats", async () => {
    const { api, store } = setup();
    await seed(store, 2);
    const jsonl = await api.request("/audit/export?format=jsonl");
    expect((await jsonl.text()).trim().split("\n")).toHaveLength(2);
    const pdf = await api.request("/audit/export?format=pdf");
    expect(pdf.headers.get("content-type")).toBe("application/pdf");
    expect(new Uint8Array(await pdf.arrayBuffer()).subarray(0, 4)).toEqual(
      new Uint8Array([0x25, 0x50, 0x44, 0x46]),
    );
    const bad = await api.request("/audit/export?format=exe");
    expect(bad.status).toBe(400);
  });

  it("verifies the chain and records audit.verify", async () => {
    const { api, store } = setup();
    await seed(store, 3);
    const ok = await api.request("/audit/verify");
    expect(await ok.json()).toEqual({ ok: true, checked: 3, firstBadSeq: null });
    store.rows[1]!.targetId = "forged";
    const bad = await api.request("/audit/verify");
    expect(await bad.json()).toMatchObject({ ok: false, firstBadSeq: 2 });
    expect(store.rows.filter((r) => r.action === "audit.verify")).toHaveLength(2);
  });

  it("returns stats for the filter", async () => {
    const { api, store } = setup();
    await seed(store, 2, "space");
    await seed(store, 1, "drive");
    const res = await api.request("/audit/stats");
    const body = (await res.json()) as { byArea: { key: string; count: number }[] };
    expect(body.byArea).toEqual(
      expect.arrayContaining([
        { key: "space", count: 2 },
        { key: "drive", count: 1 },
      ]),
    );
  });

  it("lists alert.fired events", async () => {
    const { api, store } = setup();
    store.settings.alertRules = [
      { id: "r1", name: "Burst", enabled: true, threshold: { count: 1, windowMinutes: 5 } },
    ];
    await seed(store, 1);
    await createRecorder(store, { now: () => new Date("2026-12-06T09:00:30.000Z") })({
      actorId: ADA,
      area: "space",
      action: "tag.delete",
      targetKind: "tag",
      targetId: "x",
    });
    const body = (await (await api.request("/audit/alerts")).json()) as { events: AuditRecord[] };
    expect(body.events.every((e) => e.action === "alert.fired" && e.area === "audit")).toBe(true);
    expect(body.events.length).toBeGreaterThan(0);
  });

  it("reads and replaces settings, validating the body and auditing the diff", async () => {
    const { api, store } = setup();
    const invalid = await api.request("/audit/settings", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        retention: { "*": 0 },
        logReads: "yes",
        alertRules: [],
        schedules: [],
      }),
    });
    expect(invalid.status).toBe(400);

    const next = {
      retention: { "*": null, drive: 30 },
      logReads: false,
      alertRules: [],
      schedules: [],
    };
    const res = await api.request("/audit/settings", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(next),
    });
    expect(res.status).toBe(200);
    expect(store.settings).toMatchObject(next);
    const audit = store.rows.find((r) => r.action === "audit.settings.update");
    expect(audit?.detail).toMatchObject({ before: { logReads: true }, after: { logReads: false } });
  });

  it("purges by archiving to R2 first", async () => {
    const { api, store, archive } = setup();
    await seed(store, 3, "space", new Date("2020-01-01T00:00:00.000Z"));
    await seed(store, 1, "space", new Date("2026-12-06T00:00:00.000Z"));
    const res = await api.request("/audit/purge", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ area: "space", olderThanDays: 30 }),
    });
    expect(res.status).toBe(200);
    const body = (await res.json()) as { archived: number; purged: number; key: string };
    expect(body.archived).toBe(3);
    expect(body.purged).toBe(3);
    expect(body.key).toMatch(/^audit\/archive\/space\/.+\.jsonl\.gz$/);
    expect(archive.objects.has(body.key)).toBe(true);
    expect(store.rows.filter((r) => r.action === "audit.purge")).toHaveLength(1);
  });

  it("refuses to purge without an archive bucket", async () => {
    const { api } = setup({ archive: false });
    const res = await api.request("/audit/purge", {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ area: "space", olderThanDays: 30 }),
    });
    expect(res.status).toBe(400);
    expect(await res.json()).toMatchObject({ error: "no_archive" });
  });
});
