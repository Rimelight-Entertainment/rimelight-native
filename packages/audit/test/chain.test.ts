import { describe, expect, it } from "vite-plus/test";
import { canonical, GENESIS_HASH, hashEvent, verifyChain, type ChainFields } from "../src/chain.ts";
import { appendAuditEvent } from "../src/append.ts";
import { MemoryStore } from "./memory-store.ts";

const fields: ChainFields = {
  seq: 1,
  at: "2026-12-07T10:00:00.000Z",
  actorId: null,
  area: "space",
  action: "tag.create",
  targetKind: "tag",
  targetId: "t1",
  scope: null,
  detail: { name: "x" },
  ip: null,
  userAgent: null,
  requestId: null,
};

async function fill(store: MemoryStore, n: number): Promise<void> {
  for (let i = 0; i < n; i += 1) {
    await appendAuditEvent(
      store,
      {
        actorId: "u1",
        area: "space",
        action: `act.${i}`,
        targetKind: "item",
        targetId: String(i),
        detail: { i, nested: { b: 2, a: 1 } },
      },
      new Date(Date.UTC(2026, 11, 7, 10, 0, i)),
    );
  }
}

describe("canonical form", () => {
  it("is independent of key order, including nested detail keys", () => {
    const one = { ...fields, detail: { a: { y: 1, x: 2 }, b: 1 } };
    const two = { ...fields, detail: { b: 1, a: { x: 2, y: 1 } } };
    expect(canonical(one)).toBe(canonical(two));
  });

  it("is sorted and keeps null for absent optional fields", () => {
    const text = canonical(fields);
    expect(text.indexOf('"action"')).toBeLessThan(text.indexOf('"area"'));
    expect(text).toContain('"ip":null');
  });
});

describe("hashEvent", () => {
  it("is a 64-character hex SHA-256 and depends on prevHash", async () => {
    const a = await hashEvent(GENESIS_HASH, fields);
    const b = await hashEvent("f".repeat(64), fields);
    expect(a).toMatch(/^[0-9a-f]{64}$/);
    expect(a).not.toBe(b);
    expect(await hashEvent(GENESIS_HASH, fields)).toBe(a);
  });

  it("changes when any hashed field changes", async () => {
    const base = await hashEvent(GENESIS_HASH, fields);
    expect(await hashEvent(GENESIS_HASH, { ...fields, targetId: "t2" })).not.toBe(base);
    expect(await hashEvent(GENESIS_HASH, { ...fields, detail: { name: "y" } })).not.toBe(base);
  });
});

describe("hash chain", () => {
  it("starts at genesis and links each event to the previous hash", async () => {
    const store = new MemoryStore();
    await fill(store, 4);
    expect(store.rows.map((r) => r.seq)).toEqual([1, 2, 3, 4]);
    expect(store.rows[0]!.prevHash).toBe(GENESIS_HASH);
    for (let i = 1; i < store.rows.length; i += 1) {
      expect(store.rows[i]!.prevHash).toBe(store.rows[i - 1]!.hash);
    }
  });

  it("verifies an untouched log", async () => {
    const store = new MemoryStore();
    await fill(store, 5);
    expect(await verifyChain(store, { batch: 2 })).toEqual({
      ok: true,
      checked: 5,
      firstBadSeq: null,
    });
  });

  it("verifies an empty log", async () => {
    expect(await verifyChain(new MemoryStore())).toEqual({
      ok: true,
      checked: 0,
      firstBadSeq: null,
    });
  });

  it("detects an edited detail field at the edited event", async () => {
    const store = new MemoryStore();
    await fill(store, 5);
    store.rows[2]!.detail = { i: 999, nested: { b: 2, a: 1 } };
    expect(await verifyChain(store)).toEqual({ ok: false, checked: 2, firstBadSeq: 3 });
  });

  it("detects an edited actor", async () => {
    const store = new MemoryStore();
    await fill(store, 3);
    store.rows[1]!.actor = { id: "someone-else", name: null };
    expect(await verifyChain(store)).toEqual({ ok: false, checked: 1, firstBadSeq: 2 });
  });

  it("detects a removed event as a sequence gap", async () => {
    const store = new MemoryStore();
    await fill(store, 4);
    store.rows.splice(1, 1);
    const result = await verifyChain(store);
    expect(result.ok).toBe(false);
    expect(result.firstBadSeq).toBe(2);
  });

  it("detects a rewritten hash on the event itself", async () => {
    const store = new MemoryStore();
    await fill(store, 3);
    store.rows[0]!.hash = "a".repeat(64);
    const result = await verifyChain(store);
    expect(result.ok).toBe(false);
    expect(result.firstBadSeq).toBe(1);
  });

  it("anchors on the first retained event after a purge of the oldest events", async () => {
    const store = new MemoryStore();
    await fill(store, 4);
    await store.purge("*", new Date(Date.UTC(2026, 11, 7, 10, 0, 2)));
    expect(store.rows.map((r) => r.seq)).toEqual([3, 4]);
    expect(await verifyChain(store)).toEqual({ ok: true, checked: 2, firstBadSeq: null });
  });

  it("rejects a log whose first event is seq 1 but has a non-genesis prevHash", async () => {
    const store = new MemoryStore();
    await fill(store, 2);
    store.rows[0]!.prevHash = "b".repeat(64);
    expect(await verifyChain(store)).toEqual({ ok: false, checked: 0, firstBadSeq: 1 });
  });
});
