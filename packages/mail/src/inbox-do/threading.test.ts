import { describe, expect, it } from "vite-plus/test";
import { normalizeSubject, pickThreadId } from "./threading.ts";

describe("normalizeSubject", () => {
  it("strips a single prefix", () => {
    expect(normalizeSubject("Re: Hello")).toBe("Hello");
  });

  it("strips repeated and mixed-case prefixes", () => {
    expect(normalizeSubject("RE: fwd: Re:  AW: sv: Plan")).toBe("Plan");
    expect(normalizeSubject("Fw: Fwd: Re: Re: Budget")).toBe("Budget");
  });

  it("trims whitespace and leaves unprefixed subjects alone", () => {
    expect(normalizeSubject("   Lunch?   ")).toBe("Lunch?");
    expect(normalizeSubject("Reply later")).toBe("Reply later");
  });

  it("returns an empty string for a prefix-only subject", () => {
    expect(normalizeSubject("Re:")).toBe("");
  });
});

describe("pickThreadId", () => {
  it("reuses the thread of a matching inReplyTo", () => {
    const lookup = (id: string) => (id === "<a@x>" ? "thread-1" : undefined);
    expect(pickThreadId({ inReplyTo: "<a@x>", references: [] }, lookup)).toBe("thread-1");
  });

  it("falls back to references when inReplyTo does not match", () => {
    const lookup = (id: string) => (id === "<root@x>" ? "thread-root" : undefined);
    const msg = { inReplyTo: "<unknown@x>", references: ["<root@x>", "<unknown@x>"] };
    expect(pickThreadId(msg, lookup)).toBe("thread-root");
  });

  it("prefers the closest matching reference", () => {
    const lookup = (id: string) => (id === "<a@x>" || id === "<b@x>" ? `t-${id}` : undefined);
    const msg = { references: ["<a@x>", "<b@x>"] };
    expect(pickThreadId(msg, lookup)).toBe("t-<b@x>");
  });

  it("starts a new thread when nothing matches", () => {
    const id = pickThreadId({ inReplyTo: "<x@y>", references: ["<z@y>"] }, () => undefined);
    expect(id).toMatch(/^[0-9a-f-]{36}$/);
  });

  it("does not group by subject", () => {
    const a = pickThreadId({ references: [] }, () => undefined);
    const b = pickThreadId({ references: [] }, () => undefined);
    expect(a).not.toBe(b);
  });
});
