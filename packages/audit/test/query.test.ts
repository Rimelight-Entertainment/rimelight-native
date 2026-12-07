import { describe, expect, it } from "vite-plus/test";
import { filterOf, parseAuditQuery } from "../src/query.ts";

describe("parseAuditQuery", () => {
  it("defaults the limit to 50 and returns only the given filters", () => {
    expect(parseAuditQuery({})).toEqual({ ok: true, query: { limit: 50 } });
  });

  it("trims values and drops blank ones", () => {
    const parsed = parseAuditQuery({ area: "  space ", action: "   ", q: " invoice " });
    expect(parsed).toEqual({ ok: true, query: { limit: 50, area: "space", q: "invoice" } });
  });

  it("accepts a UUID actor and lowercases it", () => {
    const parsed = parseAuditQuery({ actor: "AB12CD34-0000-4000-8000-0123456789AB" });
    expect(parsed).toEqual({
      ok: true,
      query: { limit: 50, actor: "ab12cd34-0000-4000-8000-0123456789ab" },
    });
  });

  it("rejects a non-UUID actor", () => {
    expect(parseAuditQuery({ actor: "someone" })).toEqual({
      ok: false,
      message: "actor must be a user id (UUID).",
    });
  });

  it("normalises after and before to UTC ISO instants", () => {
    const parsed = parseAuditQuery({
      after: "2026-12-07T12:00:00+02:00",
      before: "2026-12-07T11:00:00.5Z",
    });
    expect(parsed).toEqual({
      ok: true,
      query: { limit: 50, after: "2026-12-07T10:00:00.000Z", before: "2026-12-07T11:00:00.500Z" },
    });
  });

  it("rejects dates that are not ISO 8601 date-times", () => {
    expect(parseAuditQuery({ after: "yesterday" })).toEqual({
      ok: false,
      message: "after must be an ISO 8601 date-time.",
    });
    expect(parseAuditQuery({ before: "2026-12-07" })).toEqual({
      ok: false,
      message: "before must be an ISO 8601 date-time.",
    });
    expect(parseAuditQuery({ before: "2026-13-45T00:00:00Z" }).ok).toBe(false);
  });

  it("accepts limits from 1 to 200 and rejects anything else", () => {
    expect(parseAuditQuery({ limit: "1" })).toMatchObject({ ok: true, query: { limit: 1 } });
    expect(parseAuditQuery({ limit: "200" })).toMatchObject({ ok: true, query: { limit: 200 } });
    for (const bad of ["0", "201", "-3", "2.5", "ten", "1e2"]) {
      expect(parseAuditQuery({ limit: bad })).toEqual({
        ok: false,
        message: "limit must be an integer from 1 to 200.",
      });
    }
  });

  it("passes the free-text and target filters through", () => {
    const parsed = parseAuditQuery({
      q: "acme",
      targetKind: "file",
      targetId: "f-1",
      scope: "drive:1",
    });
    expect(parsed).toEqual({
      ok: true,
      query: { limit: 50, q: "acme", targetKind: "file", targetId: "f-1", scope: "drive:1" },
    });
  });

  it("filterOf drops paging", () => {
    const parsed = parseAuditQuery({ area: "space", limit: "10" });
    if (!parsed.ok) throw new Error("expected ok");
    expect(filterOf(parsed.query)).toEqual({ area: "space" });
  });
});
