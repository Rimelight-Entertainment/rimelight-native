import { describe, expect, it } from "vite-plus/test";
import { evaluateAlerts } from "../src/alerts.ts";
import { appendAuditEvent } from "../src/append.ts";
import { createRecorder } from "../src/recorder.ts";
import type { AlertRule, AuditRecord } from "../src/types.ts";
import { MemoryStore } from "./memory-store.ts";

const rule: AlertRule = {
  id: "rule-1",
  name: "Failed logins",
  enabled: true,
  area: "auth",
  action: "login.fail",
  threshold: { count: 3, windowMinutes: 10 },
};

function at(minute: number): Date {
  return new Date(Date.UTC(2026, 11, 7, 10, minute, 0));
}

function fail(store: MemoryStore, when: Date, actorId: string | null = null) {
  return appendAuditEvent(
    store,
    { actorId, area: "auth", action: "login.fail", targetKind: "user", targetId: "u" },
    when,
  );
}

describe("alert threshold", () => {
  it("does not fire below the threshold and fires when the count reaches it", async () => {
    const store = new MemoryStore();
    store.settings.alertRules = [rule];
    const recorder = createRecorder(store, { now: () => at(0) });

    await recorder({
      actorId: null,
      area: "auth",
      action: "login.fail",
      targetKind: "user",
      targetId: "u",
    });
    await recorder({
      actorId: null,
      area: "auth",
      action: "login.fail",
      targetKind: "user",
      targetId: "u",
    });
    expect(store.rows.filter((r) => r.action === "alert.fired")).toHaveLength(0);

    await recorder({
      actorId: null,
      area: "auth",
      action: "login.fail",
      targetKind: "user",
      targetId: "u",
    });
    const alerts = store.rows.filter((r) => r.action === "alert.fired");
    expect(alerts).toHaveLength(1);
    expect(alerts[0]!.area).toBe("audit");
    expect(alerts[0]!.targetKind).toBe("alert-rule");
    expect(alerts[0]!.targetId).toBe("rule-1");
    expect(alerts[0]!.detail).toMatchObject({ name: "Failed logins", count: 3, windowMinutes: 10 });
    expect(alerts[0]!.detail["trigger"]).toBe(store.rows[2]!.id);
  });

  it("ignores events outside the window", async () => {
    const store = new MemoryStore();
    store.settings.alertRules = [rule];
    const minutes = [0, 1, 30];
    for (const m of minutes) {
      const recorder = createRecorder(store, { now: () => at(m) });
      await recorder({
        actorId: null,
        area: "auth",
        action: "login.fail",
        targetKind: "user",
        targetId: "u",
      });
    }
    // At minute 30 the window starts at minute 20, so only one event is inside it.
    expect(store.rows.filter((r) => r.action === "alert.fired")).toHaveLength(0);
  });

  it("fires at most once per window for a burst", async () => {
    const store = new MemoryStore();
    store.settings.alertRules = [rule];
    const recorder = createRecorder(store, { now: () => at(5) });
    for (let i = 0; i < 6; i += 1) {
      await recorder({
        actorId: null,
        area: "auth",
        action: "login.fail",
        targetKind: "user",
        targetId: "u",
      });
    }
    expect(store.rows.filter((r) => r.action === "alert.fired")).toHaveLength(1);
  });

  it("does not fire disabled rules", async () => {
    const store = new MemoryStore();
    store.settings.alertRules = [{ ...rule, enabled: false }];
    const recorder = createRecorder(store, { now: () => at(0) });
    for (let i = 0; i < 4; i += 1) {
      await recorder({
        actorId: null,
        area: "auth",
        action: "login.fail",
        targetKind: "user",
        targetId: "u",
      });
    }
    expect(store.rows.filter((r) => r.action === "alert.fired")).toHaveLength(0);
  });

  it("respects the actor filter", async () => {
    const store = new MemoryStore();
    const actor = "22222222-2222-4222-8222-222222222222";
    const other = "33333333-3333-4333-8333-333333333333";
    store.settings.alertRules = [{ ...rule, actor }];
    const recorder = createRecorder(store, { now: () => at(0) });
    for (let i = 0; i < 3; i += 1) {
      await recorder({
        actorId: other,
        area: "auth",
        action: "login.fail",
        targetKind: "user",
        targetId: "u",
      });
    }
    expect(store.rows.filter((r) => r.action === "alert.fired")).toHaveLength(0);
    for (let i = 0; i < 3; i += 1) {
      await recorder({
        actorId: actor,
        area: "auth",
        action: "login.fail",
        targetKind: "user",
        targetId: "u",
      });
    }
    expect(store.rows.filter((r) => r.action === "alert.fired")).toHaveLength(1);
  });

  it("never evaluates alerts for area audit events", async () => {
    const store = new MemoryStore();
    store.settings.alertRules = [
      { id: rule.id, name: rule.name, enabled: true, threshold: rule.threshold },
    ];
    const recorder = createRecorder(store, { now: () => at(0) });
    for (let i = 0; i < 4; i += 1) {
      await recorder({
        actorId: null,
        area: "audit",
        action: "audit.view",
        targetKind: "audit",
        targetId: "log",
      });
    }
    // The rule matches every event, yet audit-area events never evaluate alerts.
    expect(store.rows.filter((r) => r.action === "alert.fired")).toHaveLength(0);
  });

  it("evaluateAlerts can be called directly on a stored event", async () => {
    const store = new MemoryStore();
    store.settings.alertRules = [{ ...rule, threshold: { count: 1, windowMinutes: 5 } }];
    const event: AuditRecord = await fail(store, at(0));
    await evaluateAlerts(store, store.settings, event, at(0));
    expect(store.rows.filter((r) => r.action === "alert.fired")).toHaveLength(1);
  });
});
