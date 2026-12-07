export type AccessConfig = {
  teamDomain?: string | undefined;
  policyAud?: string | undefined;
};

export type AccessDecision =
  | { ok: true; email: string }
  | { ok: false; status: 401 | 403 | 500; error: string; message: string };

/**
 * Decides whether a request to /api/* carries a valid Cloudflare Access identity.
 * Fails closed: missing TEAM_DOMAIN or POLICY_AUD is a 500, a failed verification (or a thrown
 * JWKS error) is a 500 or 401, and a verified identity without an email is a 403.
 * `identify` returns the verified Access identity, or null when there is no valid token.
 */
export async function decideAccess(input: {
  config: AccessConfig;
  identify: () => Promise<{ email?: string | undefined } | null>;
}): Promise<AccessDecision> {
  const { teamDomain, policyAud } = input.config;
  if (!teamDomain || !policyAud) {
    return {
      ok: false,
      status: 500,
      error: "Internal Server Error",
      message: "Server access control is not configured.",
    };
  }
  let identity: { email?: string | undefined } | null;
  try {
    identity = await input.identify();
  } catch {
    return {
      ok: false,
      status: 500,
      error: "Internal Server Error",
      message: "Access verification is unavailable.",
    };
  }
  if (!identity) {
    return {
      ok: false,
      status: 401,
      error: "Unauthorized",
      message: "A valid Cloudflare Access token is required.",
    };
  }
  if (!identity.email) {
    return { ok: false, status: 403, error: "Forbidden", message: "Access identity has no email." };
  }
  return { ok: true, email: identity.email };
}

/**
 * Whether a request's `Origin` header lets it through. A browser sends Origin on every cross-site request and on every
 * WebSocket, so the Access cookie cannot be used from another site: only the API's own origin is accepted, and "null" is
 * refused like any other foreign origin. A request without Origin is a native client, and goes on to the token check.
 */
export function originAllowed(origin: string | undefined, requestUrl: string): boolean {
  if (origin === undefined) return true;
  return origin === new URL(requestUrl).origin;
}

/** One recorded failed sign-in per IP per window. Failures in between are counted, not written. */
export const SIGN_IN_PROBE_WINDOW_MS = 60_000;
/** Above this many tracked IPs, entries whose window has passed are dropped, so the map stays bounded. */
const PROBE_MAP_LIMIT = 1000;

export type ProbeEntry = { lastRecordedAt: number; suppressed: number };

/**
 * Coalesces failed sign-ins per IP so unauthenticated probes cannot flood the audit log. Returns null while the IP is
 * inside its window (the failure is counted on its entry). Otherwise returns how many failures were suppressed since the
 * last recorded one, for the event that is recorded now. The map lives in one isolate, so the limit is per isolate.
 */
export function takeSignInProbeSlot(
  probes: Map<string, ProbeEntry>,
  ip: string | null,
  now: number,
): number | null {
  const key = ip ?? "unknown";
  const entry = probes.get(key);
  if (entry && now - entry.lastRecordedAt < SIGN_IN_PROBE_WINDOW_MS) {
    entry.suppressed += 1;
    return null;
  }
  const suppressed = entry?.suppressed ?? 0;
  probes.set(key, { lastRecordedAt: now, suppressed: 0 });
  if (probes.size > PROBE_MAP_LIMIT) {
    for (const [k, v] of probes) {
      if (now - v.lastRecordedAt >= SIGN_IN_PROBE_WINDOW_MS) probes.delete(k);
    }
  }
  return suppressed;
}
