import { describe, expect, it } from "vite-plus/test";
import { appendAuditEvent } from "../src/append.ts";
import { isDue, runAuditJobs } from "../src/jobs.ts";
import { createRecorder } from "../src/recorder.ts";
import type { ExportSchedule } from "../src/types.ts";
import { MemoryStore } from "./memory-store.ts";
import { FakeArchive } from "./fake-archive.ts";

const NOW = new Date("2026-12-07T10:00:00.000Z");

function schedule(over: Partial<ExportSchedule> = {}): ExportSchedule {
  return {
    id: "s1",
    name: "Daily CSV",
    enabled: true,
    format: "csv",
    cadence: "daily",
    filter: {},
    driveId: "d1",
    folderId: null,
    lastRunAt: null,
    ...over,
  };
}

describe("isDue", () => {
  it("is due when never run, and once the cadence has elapsed", () => {
    expect(isDue(schedule(), NOW)).toBe(true);
    const ran = "2026-12-06T10:00:00.000Z";
    expect(isDue(schedule({ lastRunAt: ran }), NOW)).toBe(true);
    expect(isDue(schedule({ lastRunAt: "2026-12-06T12:00:00.000Z" }), NOW)).toBe(false);
    expect(isDue(schedule({ cadence: "weekly", lastRunAt: ran }), NOW)).toBe(false);
    expect(isDue(schedule({ cadence: "weekly", lastRunAt: "2026-11-29T10:00:00.000Z" }), NOW)).toBe(
      true,
    );
    expect(
      isDue(schedule({ cadence: "monthly", lastRunAt: "2026-11-07T10:00:00.000Z" }), NOW),
    ).toBe(true);
    expect(
      isDue(schedule({ cadence: "monthly", lastRunAt: "2026-11-20T10:00:00.000Z" }), NOW),
    ).toBe(false);
  });
});

describe("runAuditJobs: scheduled exports", () => {
  it("uploads due schedules through driveSink and advances lastRunAt", async () => {
    const store = new MemoryStore();
    store.settings.schedules = [schedule()];
    await appendAuditEvent(
      store,
      { actorId: null, area: "space", action: "a.create", targetKind: "t", targetId: "1" },
      new Date(NOW.getTime() - 60_000),
    );
    const uploads: { filename: string; type: string; text: string }[] = [];
    const record = createRecorder(store, { now: () => NOW });

    const summary = await runAuditJobs({
      store,
      record,
      now: () => NOW,
      driveSink: async (_s, filename, type, bytes) => {
        uploads.push({ filename, type, text: new TextDecoder().decode(bytes) });
      },
    });

    expect(uploads).toHaveLength(1);
    expect(uploads[0]!.filename).toMatch(/\.csv$/);
    expect(uploads[0]!.type).toBe("text/csv; charset=utf-8");
    expect(uploads[0]!.text.split("\r\n")[1]).toContain("a.create");
    expect(summary.exports).toHaveLength(1);
    expect(store.settings.schedules[0]!.lastRunAt).toBe(NOW.toISOString());
  });

  it("skips schedules when no drive sink is configured, leaving lastRunAt alone", async () => {
    const store = new MemoryStore();
    store.settings.schedules = [schedule()];
    const summary = await runAuditJobs({ store, record: async () => {}, now: () => NOW });
    expect(summary.skipped).toEqual([{ scheduleId: "s1", reason: "no drive sink configured" }]);
    expect(store.settings.schedules[0]!.lastRunAt).toBeNull();
  });

  it("does not run disabled or not-yet-due schedules", async () => {
    const store = new MemoryStore();
    store.settings.schedules = [
      schedule({ id: "off", enabled: false }),
      schedule({ id: "later", lastRunAt: "2026-12-07T09:00:00.000Z" }),
    ];
    let calls = 0;
    await runAuditJobs({
      store,
      record: async () => {},
      now: () => NOW,
      driveSink: async () => {
        calls += 1;
      },
    });
    expect(calls).toBe(0);
  });
});

describe("runAuditJobs: retention", () => {
  it("archives then purges per area, and leaves recent events alone", async () => {
    const store = new MemoryStore();
    const archive = new FakeArchive();
    store.settings.retention = { "*": null, drive: 30 };
    const old = new Date("2026-01-01T00:00:00.000Z");
    const fresh = new Date("2026-12-06T00:00:00.000Z");
    await appendAuditEvent(
      store,
      { actorId: null, area: "drive", action: "f.create", targetKind: "f", targetId: "1" },
      old,
    );
    await appendAuditEvent(
      store,
      { actorId: null, area: "drive", action: "f.create", targetKind: "f", targetId: "2" },
      fresh,
    );
    await appendAuditEvent(
      store,
      { actorId: null, area: "space", action: "s.create", targetKind: "s", targetId: "1" },
      old,
    );

    const summary = await runAuditJobs({
      store,
      archive: archive as unknown as R2Bucket,
      record: async () => {},
      now: () => NOW,
    });

    expect(summary.retention).toEqual([
      expect.objectContaining({ area: "drive", olderThanDays: 30, archived: 1, purged: 1 }),
    ]);
    expect(store.rows.some((r) => r.area === "drive" && r.targetId === "1")).toBe(false);
    expect(store.rows.some((r) => r.area === "space")).toBe(true); // "*" is null: kept forever
    expect([...archive.objects.keys()].some((k) => k.startsWith("audit/archive/drive/"))).toBe(
      true,
    );
  });

  it("applies the default to areas without their own rule", async () => {
    const store = new MemoryStore();
    const archive = new FakeArchive();
    store.settings.retention = { "*": 7 };
    await appendAuditEvent(
      store,
      { actorId: null, area: "space", action: "s.create", targetKind: "s", targetId: "old" },
      new Date("2026-01-01T00:00:00.000Z"),
    );
    await runAuditJobs({
      store,
      archive: archive as unknown as R2Bucket,
      record: async () => {},
      now: () => NOW,
    });
    expect(store.rows).toHaveLength(0);
  });

  it("does nothing to events when no archive bucket is configured", async () => {
    const store = new MemoryStore();
    store.settings.retention = { "*": 1 };
    await appendAuditEvent(
      store,
      { actorId: null, area: "space", action: "s.create", targetKind: "s", targetId: "old" },
      new Date("2026-01-01T00:00:00.000Z"),
    );
    await runAuditJobs({ store, record: async () => {}, now: () => NOW });
    expect(store.rows).toHaveLength(1);
  });
});
