import { describe, expect, it } from "vite-plus/test";
import { decideAccess, originAllowed, SIGN_IN_PROBE_WINDOW_MS, takeSignInProbeSlot } from "./auth.logic";

const config = { teamDomain: "https://team.example.cloudflareaccess.com", policyAud: "aud-1" };

describe("decideAccess", () => {
  it("allows a verified Access identity with an email", async () => {
    const d = await decideAccess({
      config,
      identify: async () => ({ email: "owner@example.com" }),
    });
    expect(d).toEqual({ ok: true, email: "owner@example.com" });
  });

  it("returns 401 when no valid Access token is present", async () => {
    const d = await decideAccess({ config, identify: async () => null });
    expect(d).toMatchObject({ ok: false, status: 401 });
  });

  it("returns 403 when the identity has no email", async () => {
    const d = await decideAccess({ config, identify: async () => ({ email: undefined }) });
    expect(d).toMatchObject({ ok: false, status: 403 });
  });

  it("fails closed with 500 and never calls identify when TEAM_DOMAIN is missing", async () => {
    let called = false;
    const d = await decideAccess({
      config: { ...config, teamDomain: undefined },
      identify: async () => {
        called = true;
        return { email: "x@example.com" };
      },
    });
    expect(d).toMatchObject({ ok: false, status: 500 });
    expect(called).toBe(false);
  });

  it("fails closed with 500 when POLICY_AUD is missing", async () => {
    const d = await decideAccess({
      config: { ...config, policyAud: "" },
      identify: async () => ({ email: "x@example.com" }),
    });
    expect(d).toMatchObject({ ok: false, status: 500 });
  });

  it("returns 500 when verification throws", async () => {
    const d = await decideAccess({
      config,
      identify: async () => {
        throw new Error("jwks unavailable");
      },
    });
    expect(d).toMatchObject({ ok: false, status: 500 });
  });
});

describe("originAllowed", () => {
  const url = "https://rimelight-personal.owner.workers.dev/api/mail/events";

  it("allows the same origin as the API", () => {
    expect(originAllowed("https://rimelight-personal.owner.workers.dev", url)).toBe(true);
  });

  it("refuses another site", () => {
    expect(originAllowed("https://attacker.example", url)).toBe(false);
  });

  it("refuses an origin that only starts with the API origin", () => {
    expect(originAllowed("https://rimelight-personal.owner.workers.dev.attacker.example", url)).toBe(false);
  });

  it("refuses the opaque origin null", () => {
    expect(originAllowed("null", url)).toBe(false);
  });

  it("refuses a different scheme or port on the same host", () => {
    expect(originAllowed("http://rimelight-personal.owner.workers.dev", url)).toBe(false);
    expect(originAllowed("https://rimelight-personal.owner.workers.dev:8443", url)).toBe(false);
  });

  it("lets a native client through, which sends no Origin", () => {
    expect(originAllowed(undefined, url)).toBe(true);
  });
});

describe("takeSignInProbeSlot", () => {
  it("records the first failure from an IP, then holds back repeats inside the window", () => {
    const probes = new Map();
    expect(takeSignInProbeSlot(probes, "1.2.3.4", 0)).toBe(0);
    expect(takeSignInProbeSlot(probes, "1.2.3.4", 1000)).toBeNull();
    expect(takeSignInProbeSlot(probes, "1.2.3.4", SIGN_IN_PROBE_WINDOW_MS - 1)).toBeNull();
  });

  it("reports the held-back count on the next recorded event, then starts again", () => {
    const probes = new Map();
    takeSignInProbeSlot(probes, "1.2.3.4", 0);
    takeSignInProbeSlot(probes, "1.2.3.4", 1);
    takeSignInProbeSlot(probes, "1.2.3.4", 2);
    expect(takeSignInProbeSlot(probes, "1.2.3.4", SIGN_IN_PROBE_WINDOW_MS)).toBe(2);
    expect(takeSignInProbeSlot(probes, "1.2.3.4", SIGN_IN_PROBE_WINDOW_MS + 1)).toBeNull();
    expect(takeSignInProbeSlot(probes, "1.2.3.4", SIGN_IN_PROBE_WINDOW_MS * 2)).toBe(1);
  });

  it("keeps each IP's window separate", () => {
    const probes = new Map();
    expect(takeSignInProbeSlot(probes, "1.2.3.4", 0)).toBe(0);
    expect(takeSignInProbeSlot(probes, "5.6.7.8", 0)).toBe(0);
  });

  it("treats a missing IP as one shared key", () => {
    const probes = new Map();
    expect(takeSignInProbeSlot(probes, null, 0)).toBe(0);
    expect(takeSignInProbeSlot(probes, null, 10)).toBeNull();
  });
});
