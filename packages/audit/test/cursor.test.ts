import { describe, expect, it } from "vite-plus/test";
import { decodeCursor, encodeCursor, nextCursor } from "../src/cursor.ts";
import { parseAuditQuery } from "../src/query.ts";
import { MemoryStore } from "./memory-store.ts";
import { appendAuditEvent } from "../src/append.ts";

const T = "2026-12-07T10:00:00.000Z";

describe("cursor encoding", () => {
  it("round-trips at and id through base64url", () => {
    const c = { at: T, id: "00000042" };
    const encoded = encodeCursor(c);
    expect(encoded).toMatch(/^[A-Za-z0-9_-]+$/);
    expect(decodeCursor(encoded)).toEqual(c);
  });

  it("rejects values that are not cursors", () => {
    expect(decodeCursor("")).toBeNull();
    expect(decodeCursor("not a cursor!")).toBeNull();
    expect(decodeCursor(encodeCursor({ at: "not-a-date", id: "1" }))).toBeNull();
    expect(decodeCursor(encodeCursor({ at: T, id: "" }))).toBeNull();
  });

  it("returns a cursor only for a full page", () => {
    const events = [
      { at: T, id: "2" },
      { at: T, id: "1" },
    ];
    expect(nextCursor(events, 2)).toBe(encodeCursor({ at: T, id: "1" }));
    expect(nextCursor(events, 3)).toBeNull();
    expect(nextCursor([], 1)).toBeNull();
  });

  it("parseAuditQuery decodes a cursor parameter", () => {
    const cursor = encodeCursor({ at: T, id: "9" });
    const parsed = parseAuditQuery({ cursor });
    expect(parsed).toEqual({ ok: true, query: { limit: 50, cursor: { at: T, id: "9" } } });
    expect(parseAuditQuery({ cursor: "%%%" })).toEqual({
      ok: false,
      message: "cursor is not valid.",
    });
  });
});

describe("keyset paging tie-break", () => {
  it("pages through events that share one instant without skipping or repeating any", async () => {
    const store = new MemoryStore();
    const at = new Date(T);
    for (let i = 0; i < 7; i += 1) {
      await appendAuditEvent(
        store,
        { actorId: null, area: "x", action: "tick", targetKind: "t", targetId: String(i) },
        at,
      );
    }
    // Plus older and newer events around the tie.
    await appendAuditEvent(
      store,
      { actorId: null, area: "x", action: "old", targetKind: "t", targetId: "o" },
      new Date("2026-12-06T00:00:00Z"),
    );
    await appendAuditEvent(
      store,
      { actorId: null, area: "x", action: "new", targetKind: "t", targetId: "n" },
      new Date("2026-12-08T00:00:00Z"),
    );

    const seen: string[] = [];
    let cursor: { at: string; id: string } | undefined;
    for (let page = 0; page < 10; page += 1) {
      const events = await store.list({ limit: 3, ...(cursor ? { cursor } : {}) });
      for (const e of events) seen.push(e.id);
      const next = nextCursor(
        events.map((e) => ({ at: e.at, id: e.id })),
        3,
      );
      if (next === null) break;
      cursor = decodeCursor(next) ?? undefined;
    }

    expect(seen).toHaveLength(9);
    expect(new Set(seen).size).toBe(9);
    // Newest first, and the tied events come out in descending id order.
    expect(seen[0]).toBe(store.rows[store.rows.length - 1]!.id);
    const tied = seen.filter((id) => store.rows.find((r) => r.id === id)!.at === T);
    expect(tied).toEqual([...tied].sort((a, b) => (a < b ? 1 : -1)));
  });
});
