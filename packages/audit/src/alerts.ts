import { appendAuditEvent } from "./append.ts";
import type { AuditRecord, AuditSettings, AuditStore } from "./types.ts";

/**
 * Evaluates enabled alert rules against a freshly appended event. A rule matches when its area, action and actor
 * filters (where set) match the event. When the matching events in the rule's window reach the threshold, one
 * area "audit" action "alert.fired" event is appended. Within one window a rule fires at most once, so a burst
 * does not write an alert per event.
 */
export async function evaluateAlerts(
  store: AuditStore,
  settings: AuditSettings,
  event: AuditRecord,
  now: Date,
): Promise<void> {
  for (const rule of settings.alertRules) {
    if (!rule.enabled) continue;
    if (rule.area !== undefined && rule.area !== event.area) continue;
    if (rule.action !== undefined && rule.action !== event.action) continue;
    if (rule.actor !== undefined && rule.actor.toLowerCase() !== event.actor?.id) continue;

    const windowStart = new Date(
      now.getTime() - rule.threshold.windowMinutes * 60_000,
    ).toISOString();
    const count = await store.count({
      limit: 1,
      after: windowStart,
      ...(rule.area !== undefined ? { area: rule.area } : {}),
      ...(rule.action !== undefined ? { action: rule.action } : {}),
      ...(rule.actor !== undefined ? { actor: rule.actor } : {}),
    });
    if (count < rule.threshold.count) continue;

    const alreadyFired = await store.list({
      area: "audit",
      action: "alert.fired",
      targetId: rule.id,
      after: windowStart,
      limit: 1,
    });
    if (alreadyFired.length > 0) continue;

    await appendAuditEvent(
      store,
      {
        actorId: null,
        area: "audit",
        action: "alert.fired",
        targetKind: "alert-rule",
        targetId: rule.id,
        detail: {
          name: rule.name,
          count,
          windowMinutes: rule.threshold.windowMinutes,
          trigger: event.id,
        },
      },
      now,
    );
  }
}
