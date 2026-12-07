import { describe, expect, it } from "vite-plus/test";
import { createRecorder } from "../src/recorder.ts";
import { isReadAction } from "../src/reads.ts";
import { MemoryStore } from "./memory-store.ts";

const T0 = new Date("2026-12-07T10:00:00.000Z");

describe("isReadAction", () => {
  it("matches read-like suffixes only", () => {
    for (const a of [
      "file.download",
      "thumb.thumb",
      "photo.view",
      "note.read",
      "audit.export",
      "audit.list",
    ]) {
      expect(isReadAction(a)).toBe(true);
    }
    for (const a of ["tag.create", "file.delete", "viewer.update", "reader"]) {
      expect(isReadAction(a)).toBe(false);
    }
  });
});

describe("recorder", () => {
  it("appends events with the hash chain", async () => {
    const store = new MemoryStore();
    const record = createRecorder(store, { now: () => T0 });
    await record({
      actorId: null,
      area: "space",
      action: "a.create",
      targetKind: "x",
      targetId: "1",
    });
    await record({
      actorId: null,
      area: "space",
      action: "a.update",
      targetKind: "x",
      targetId: "1",
    });
    expect(store.rows.map((r) => r.seq)).toEqual([1, 2]);
    expect(store.rows[1]!.prevHash).toBe(store.rows[0]!.hash);
    expect(store.rows[0]!.at).toBe(T0.toISOString());
  });

  it("skips read actions when logReads is false", async () => {
    const store = new MemoryStore();
    store.settings.logReads = false;
    const record = createRecorder(store, { now: () => T0 });
    await record({
      actorId: null,
      area: "drive",
      action: "file.download",
      targetKind: "file",
      targetId: "f",
    });
    await record({
      actorId: null,
      area: "drive",
      action: "file.delete",
      targetKind: "file",
      targetId: "f",
    });
    expect(store.rows.map((r) => r.action)).toEqual(["file.delete"]);
  });

  it("records reads when logReads is true", async () => {
    const store = new MemoryStore();
    const record = createRecorder(store, { now: () => T0 });
    await record({
      actorId: null,
      area: "drive",
      action: "file.download",
      targetKind: "file",
      targetId: "f",
    });
    expect(store.rows).toHaveLength(1);
  });

  it("caches settings for 60 seconds", async () => {
    const store = new MemoryStore();
    let now = T0.getTime();
    const record = createRecorder(store, { now: () => new Date(now) });
    await record({ actorId: null, area: "a", action: "x.create", targetKind: "t", targetId: "1" });
    await record({ actorId: null, area: "a", action: "x.create", targetKind: "t", targetId: "2" });
    expect(store.settingsReads).toBe(1);
    now += 61_000;
    await record({ actorId: null, area: "a", action: "x.create", targetKind: "t", targetId: "3" });
    expect(store.settingsReads).toBe(2);
  });

  it("never throws, even when the write fails", async () => {
    const store = new MemoryStore();
    store.failAppend = true;
    const errors: unknown[] = [];
    const original = console.error;
    console.error = (...args: unknown[]) => errors.push(args);
    try {
      const record = createRecorder(store, { now: () => T0 });
      await expect(
        record({ actorId: null, area: "a", action: "x.create", targetKind: "t", targetId: "1" }),
      ).resolves.toBeUndefined();
    } finally {
      console.error = original;
    }
    expect(errors.length).toBeGreaterThan(0);
  });
});
