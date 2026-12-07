import { createMiddleware } from "hono/factory";
import { env } from "cloudflare:workers";
import { requestMeta } from "@rimelight/audit";
import { decideAccess, originAllowed, takeSignInProbeSlot, type ProbeEntry } from "./auth.logic";
import { verifyAccessJwt } from "./access-jwt";
import { record } from "../../audit.ts";

/** Failed sign-ins by IP, for coalescing (see takeSignInProbeSlot). In-memory: one map per isolate. */
const signInProbes = new Map<string, ProbeEntry>();

/**
 * Worker-side check for /api/*. The edge Access application already gates the path; this verifies the Access JWT again
 * (defence in depth). Fails closed: see `decideAccess`. On success the verified email is kept on the request as
 * `accessEmail`, so routes such as /api/me can read it without verifying again.
 */
export const requireAccess = createMiddleware(async (c, next) => {
  // A cross-site page or WebSocket carries the owner's cookie, so a foreign Origin is refused before the token is read.
  if (!originAllowed(c.req.header("Origin"), c.req.url)) {
    // No actor: the request is refused before any identity is read.
    await record({
      actorId: null,
      area: "auth",
      action: "request.refused",
      targetKind: "session",
      targetId: "access",
      detail: { reason: "origin", path: new URL(c.req.url).pathname },
      ...requestMeta(c),
    });
    return c.json({ error: "Forbidden", message: "This request came from another origin." }, 403);
  }
  const e = env as any;
  const teamDomain: string | undefined = e?.TEAM_DOMAIN;
  const policyAud: string | undefined = e?.POLICY_AUD;
  const decision = await decideAccess({
    config: { teamDomain, policyAud },
    identify: async () => {
      if (!teamDomain || !policyAud) return null;
      const claims = await verifyAccessJwt(c.req.raw, teamDomain, policyAud);
      return claims ? { email: claims.email } : null;
    },
  });
  if (!decision.ok) {
    // A failed sign-in has no verified identity, so the actor is null. Repeats from one IP are coalesced: one event
    // per IP per minute, carrying how many failures were held back since the last one.
    const meta = requestMeta(c);
    const suppressed = takeSignInProbeSlot(signInProbes, meta.ip, Date.now());
    if (suppressed !== null) {
      await record({
        actorId: null,
        area: "auth",
        action: "sign_in.failed",
        targetKind: "session",
        targetId: "access",
        detail: { status: decision.status, reason: decision.error, suppressed },
        ...meta,
      });
    }
    return c.json({ error: decision.error, message: decision.message }, decision.status);
  }
  c.set("accessEmail", decision.email);
  return next();
});
