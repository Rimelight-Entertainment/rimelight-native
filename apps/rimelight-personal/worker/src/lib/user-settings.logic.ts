// Pure rules for the owner's settings and profile: defaults, the JSON shape, and validation of a PATCH body.
import { isValidTimeZone, DEFAULT_TIME_ZONE } from "#tasks/notifications.logic";

export const PRESENCE = ["online", "away", "busy"] as const;
export const THEMES = ["system", "light", "dark"] as const;
export const LANGUAGES = ["en", "pt"] as const;
export const ZOOM_MIN = 50;
export const ZOOM_MAX = 200;
const DISPLAY_NAME_MAX = 80;
const AVATAR_URL_MAX = 2048;

/** The settings as the API returns them. */
export type SettingsJson = {
  timezone: string;
  displayName: string | null;
  avatarUrl: string | null;
  presence: (typeof PRESENCE)[number];
  theme: (typeof THEMES)[number];
  language: (typeof LANGUAGES)[number];
  zoom: number;
  notifyTasks: boolean;
  notifyInbox: boolean;
  notifyDigest: boolean;
};

/** A stored row. Missing or null columns take the defaults. */
export type SettingsRow = {
  timezone?: string | null;
  displayName?: string | null;
  avatarUrl?: string | null;
  presence?: string | null;
  theme?: string | null;
  language?: string | null;
  zoom?: number | null;
  notifyTasks?: boolean | null;
  notifyInbox?: boolean | null;
  notifyDigest?: boolean | null;
};

export function toSettingsJson(row?: SettingsRow | null): SettingsJson {
  return {
    timezone: row?.timezone || DEFAULT_TIME_ZONE,
    displayName: row?.displayName ?? null,
    avatarUrl: row?.avatarUrl ?? null,
    presence: (PRESENCE as readonly string[]).includes(row?.presence ?? "")
      ? (row!.presence as SettingsJson["presence"])
      : "online",
    theme: (THEMES as readonly string[]).includes(row?.theme ?? "")
      ? (row!.theme as SettingsJson["theme"])
      : "system",
    language: (LANGUAGES as readonly string[]).includes(row?.language ?? "")
      ? (row!.language as SettingsJson["language"])
      : "en",
    zoom: row?.zoom ?? 100,
    notifyTasks: row?.notifyTasks ?? true,
    notifyInbox: row?.notifyInbox ?? true,
    notifyDigest: row?.notifyDigest ?? true,
  };
}

/** A PATCH body after validation. Only the fields the client sent are present. */
export type SettingsPatch = Partial<SettingsJson>;

export type PatchPlan = { ok: true; patch: SettingsPatch } | { ok: false; error: string };

const fail = (error: string): PatchPlan => ({ ok: false, error });

type Check = (value: unknown) => { ok: true; value: unknown } | { ok: false; error: string };

const oneOf =
  (name: string, allowed: readonly string[]): Check =>
  (value) =>
    typeof value === "string" && allowed.includes(value)
      ? { ok: true, value }
      : { ok: false, error: `${name} must be one of ${allowed.join(", ")}` };

const boolean =
  (name: string): Check =>
  (value) =>
    typeof value === "boolean" ? { ok: true, value } : { ok: false, error: `${name} must be true or false` };

const checks: Record<keyof SettingsJson, Check> = {
  timezone: (value) =>
    isValidTimeZone(value)
      ? { ok: true, value }
      : { ok: false, error: "timezone must be an IANA time zone name" },
  displayName: (value) => {
    if (value === null) return { ok: true, value: null };
    if (typeof value !== "string") return { ok: false, error: "displayName must be a string or null" };
    const name = value.trim();
    if (name.length > DISPLAY_NAME_MAX) {
      return { ok: false, error: `displayName must be ${DISPLAY_NAME_MAX} characters or fewer` };
    }
    return { ok: true, value: name || null };
  },
  avatarUrl: (value) => {
    if (value === null || value === "") return { ok: true, value: null };
    if (typeof value !== "string" || value.length > AVATAR_URL_MAX) {
      return { ok: false, error: `avatarUrl must be an https URL of ${AVATAR_URL_MAX} characters or fewer` };
    }
    try {
      const url = new URL(value);
      if (url.protocol !== "https:") return { ok: false, error: "avatarUrl must be an https URL" };
      return { ok: true, value: url.toString() };
    } catch {
      return { ok: false, error: "avatarUrl must be an https URL" };
    }
  },
  presence: oneOf("presence", PRESENCE),
  theme: oneOf("theme", THEMES),
  language: oneOf("language", LANGUAGES),
  zoom: (value) =>
    typeof value === "number" && Number.isInteger(value) && value >= ZOOM_MIN && value <= ZOOM_MAX
      ? { ok: true, value }
      : { ok: false, error: `zoom must be a whole number from ${ZOOM_MIN} to ${ZOOM_MAX}` },
  notifyTasks: boolean("notifyTasks"),
  notifyInbox: boolean("notifyInbox"),
  notifyDigest: boolean("notifyDigest"),
};

/** Validates a PATCH body. Any subset of the fields is allowed; unknown fields are an error. */
export function planSettingsPatch(body: unknown): PatchPlan {
  if (!body || typeof body !== "object" || Array.isArray(body)) {
    return fail("The body must be a JSON object");
  }
  const input = body as Record<string, unknown>;
  const known = Object.keys(checks);
  const unknown = Object.keys(input).filter((key) => !known.includes(key));
  if (unknown.length > 0) return fail(`Unknown field: ${unknown.join(", ")}`);

  const patch: Record<string, unknown> = {};
  for (const key of Object.keys(input)) {
    const result = checks[key as keyof SettingsJson](input[key]);
    if (!result.ok) return fail(result.error);
    patch[key] = result.value;
  }
  return { ok: true, patch: patch as SettingsPatch };
}
