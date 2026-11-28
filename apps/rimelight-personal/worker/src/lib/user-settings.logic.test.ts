import { describe, expect, it } from "vite-plus/test";
import { planSettingsPatch, toSettingsJson } from "./user-settings.logic";

describe("toSettingsJson", () => {
  it("fills every field with its default when there is no row", () => {
    expect(toSettingsJson(undefined)).toEqual({
      timezone: "UTC",
      displayName: null,
      avatarUrl: null,
      presence: "online",
      theme: "system",
      language: "en",
      zoom: 100,
      notifyTasks: true,
      notifyInbox: true,
      notifyDigest: true,
    });
  });
});

describe("planSettingsPatch", () => {
  it("accepts any subset of valid fields", () => {
    const plan = planSettingsPatch({ theme: "dark", zoom: 125, notifyDigest: false });
    expect(plan).toEqual({ ok: true, patch: { theme: "dark", zoom: 125, notifyDigest: false } });
  });

  it("accepts an empty object as a no-op", () => {
    expect(planSettingsPatch({})).toEqual({ ok: true, patch: {} });
  });

  it("turns an empty display name and an empty avatar into null", () => {
    expect(planSettingsPatch({ displayName: "   ", avatarUrl: "" })).toEqual({
      ok: true,
      patch: { displayName: null, avatarUrl: null },
    });
  });

  it("trims the display name", () => {
    expect(planSettingsPatch({ displayName: "  Ana " })).toEqual({
      ok: true,
      patch: { displayName: "Ana" },
    });
  });

  it("rejects an invalid enum value", () => {
    expect(planSettingsPatch({ presence: "invisible" }).ok).toBe(false);
    expect(planSettingsPatch({ theme: "blue" }).ok).toBe(false);
    expect(planSettingsPatch({ language: "fr" }).ok).toBe(false);
  });

  it("rejects zoom outside 50 to 200, and non-integers", () => {
    expect(planSettingsPatch({ zoom: 49 }).ok).toBe(false);
    expect(planSettingsPatch({ zoom: 201 }).ok).toBe(false);
    expect(planSettingsPatch({ zoom: 100.5 }).ok).toBe(false);
    expect(planSettingsPatch({ zoom: "100" }).ok).toBe(false);
  });

  it("requires the avatar to be an https URL", () => {
    expect(planSettingsPatch({ avatarUrl: "http://example.com/a.png" }).ok).toBe(false);
    expect(planSettingsPatch({ avatarUrl: "not a url" }).ok).toBe(false);
    expect(planSettingsPatch({ avatarUrl: "https://example.com/a.png" })).toEqual({
      ok: true,
      patch: { avatarUrl: "https://example.com/a.png" },
    });
  });

  it("requires booleans for the notify flags", () => {
    expect(planSettingsPatch({ notifyTasks: "yes" }).ok).toBe(false);
  });

  it("rejects an invalid timezone and unknown fields", () => {
    expect(planSettingsPatch({ timezone: "Mars/Olympus" }).ok).toBe(false);
    expect(planSettingsPatch({ color: "red" }).ok).toBe(false);
    expect(planSettingsPatch(null).ok).toBe(false);
  });
});
