import { createMiddleware } from "hono/factory";
import { env } from "cloudflare:workers";
import { decideAccess, originAllowed } from "./auth.logic";
import { verifyAccessJwt } from "./access-jwt";

/**
 * Worker-side check for /api/*. The edge Access application already gates the path; this verifies the Access JWT again
 * (defence in depth). Fails closed: see `decideAccess`. On success the verified email is kept on the request as
 * `accessEmail`, so routes such as /api/me can read it without verifying again.
 */
export const requireAccess = createMiddleware(async (c, next) => {
  // A cross-site page or WebSocket carries the owner's cookie, so a foreign Origin is refused before the token is read.
  if (!originAllowed(c.req.header("Origin"), c.req.url)) {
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
    return c.json({ error: decision.error, message: decision.message }, decision.status);
  }
  c.set("accessEmail", decision.email);
  return next();
});
