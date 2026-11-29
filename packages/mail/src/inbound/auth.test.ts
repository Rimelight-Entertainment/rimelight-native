import { describe, expect, it } from "vite-plus/test";
import { parseAuthResults, spamVerdict, topmostAuthResults, trustedAuthResults } from "./auth.ts";

describe("topmostAuthResults", () => {
  it("returns the first Authentication-Results header, ignoring a forged lower copy", () => {
    const headers = [
      { key: "received", value: "from mx" },
      { key: "authentication-results", value: "mx.receiver.example; dmarc=pass" },
      { key: "authentication-results", value: "forged.example; dmarc=fail" },
    ];
    expect(topmostAuthResults(headers)).toBe("mx.receiver.example; dmarc=pass");
  });

  it("returns null when there is no Authentication-Results header", () => {
    expect(topmostAuthResults([{ key: "subject", value: "hi" }])).toBeNull();
  });
});

describe("parseAuthResults", () => {
  it("parses spf, dkim and dmarc results", () => {
    const header =
      "mx.example.com; spf=pass smtp.mailfrom=a@example.org; dkim=pass header.d=example.org; dmarc=pass header.from=example.org";
    expect(parseAuthResults(header)).toEqual({ spf: "pass", dkim: "pass", dmarc: "pass" });
  });

  it("treats missing results as none", () => {
    expect(parseAuthResults("mx.example.com; dkim=fail header.d=x.org")).toEqual({
      spf: "none",
      dkim: "fail",
      dmarc: "none",
    });
  });

  it("returns all none for a null header", () => {
    expect(parseAuthResults(null)).toEqual({ spf: "none", dkim: "none", dmarc: "none" });
  });

  it("maps unknown values to none", () => {
    expect(parseAuthResults("mx; spf=temperror; dkim=bogus; dmarc=fail")).toEqual({
      spf: "none",
      dkim: "none",
      dmarc: "fail",
    });
  });
});

describe("spamVerdict", () => {
  it("flags dmarc failures", () => {
    expect(spamVerdict({ spf: "pass", dkim: "pass", dmarc: "fail" })).toBe("dmarc_fail");
  });

  it("flags spf and dkim both failing", () => {
    expect(spamVerdict({ spf: "fail", dkim: "fail", dmarc: "none" })).toBe("spf_dkim_fail");
  });

  it("returns undefined when only one of spf or dkim fails", () => {
    expect(spamVerdict({ spf: "fail", dkim: "pass", dmarc: "none" })).toBeUndefined();
  });

  it("returns undefined for a clean verdict", () => {
    expect(spamVerdict({ spf: "pass", dkim: "pass", dmarc: "pass" })).toBeUndefined();
  });
});

describe("trustedAuthResults", () => {
  const real = { key: "authentication-results", value: "mx.cloudflare.net; spf=pass; dkim=pass; dmarc=pass" };
  const forgedSender = { key: "authentication-results", value: "mx.sender.example; spf=pass; dkim=pass; dmarc=pass" };

  it("trusts the first header when its authserv-id is mx.cloudflare.net", () => {
    expect(trustedAuthResults([real, forgedSender])).toBe(real.value);
  });

  it("ignores case, comments and a version number on the authserv-id", () => {
    const value = "MX.Cloudflare.NET (edge) 1; dmarc=pass";
    expect(trustedAuthResults([{ key: "authentication-results", value }])).toBe(value);
  });

  it("rejects a lookalike authserv-id", () => {
    const lookalike = { key: "authentication-results", value: "mx.cloudflare.net.evil.com; spf=pass; dmarc=pass" };
    expect(trustedAuthResults([lookalike, real])).toBeNull();
  });

  it("rejects a forged first header even when a genuine one sits below it", () => {
    const forgedFirst = { key: "authentication-results", value: "mx.cloudflare.net.evil.com; dmarc=pass" };
    expect(trustedAuthResults([forgedFirst, real])).toBeNull();
  });

  it("does not trust a genuine-looking second header", () => {
    expect(trustedAuthResults([forgedSender, real])).toBeNull();
  });

  it("returns null when there is no header", () => {
    expect(trustedAuthResults([{ key: "subject", value: "x" }])).toBeNull();
  });
});
