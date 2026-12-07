import { appendAuditEvent } from "./append.ts";
import { evaluateAlerts } from "./alerts.ts";
import { isReadAction } from "./reads.ts";
import {
  DEFAULT_AUDIT_SETTINGS,
  type AuditSettings,
  type AuditStore,
  type Recorder,
} from "./types.ts";

const SETTINGS_TTL_MS = 60_000;

export type RecorderOptions = { now?: () => Date };

/**
 * Creates the recorder apps use to write events. The returned function never throws: a failed write (or a failed
 * alert evaluation) is logged and swallowed, so it cannot fail the action it records. Read actions are skipped when
 * settings.logReads is false; settings are cached for 60 seconds. Events in area "audit" never trigger alerts.
 */
export function createRecorder(store: AuditStore, opts: RecorderOptions = {}): Recorder {
  const now = opts.now ?? (() => new Date());
  let cached: { at: number; settings: AuditSettings } | null = null;

  async function settings(): Promise<AuditSettings> {
    const nowMs = now().getTime();
    if (cached !== null && nowMs - cached.at < SETTINGS_TTL_MS) return cached.settings;
    try {
      const s = await store.getSettings();
      cached = { at: nowMs, settings: s };
      return s;
    } catch (err) {
      console.error("audit settings read failed", err);
      return DEFAULT_AUDIT_SETTINGS;
    }
  }

  return async (e) => {
    try {
      const s = await settings();
      if (isReadAction(e.action) && !s.logReads) return;
      const at = now();
      const event = await appendAuditEvent(store, e, at);
      if (e.area !== "audit") await evaluateAlerts(store, s, event, at);
    } catch (err) {
      console.error("audit record failed", err);
    }
  };
}
