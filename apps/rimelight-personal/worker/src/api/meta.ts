import { Hono } from "hono";
import { env } from "cloudflare:workers";

/**
 * `GET /api/meta`: what this instance is and which optional modules are configured. The version and build are the stamp
 * the setup writes last (`BACKEND_VERSION`, `BACKEND_BUILD`), so they are null on a backend from before the stamp. The app
 * reads it on start to know whether the backend needs an update, and to hide modules that are not set up (R2.4, R4.3).
 */
export const meta = new Hono().get("/", (c) => {
  const e = env as any;
  const domains = String(e?.DOMAINS ?? "")
    .split(",")
    .map((d: string) => d.trim())
    .filter(Boolean);
  return c.json({
    version: e?.BACKEND_VERSION ?? null,
    build: e?.BACKEND_BUILD ?? null,
    modules: {
      files: Boolean(e?.PERSONAL_BLOB),
      mail: domains.length > 0,
      sending: e?.SENDING_ENABLED === "true",
    },
  });
});
