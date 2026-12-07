import { auditArea } from "../../audit.ts";
import { Hono } from "hono";
import { db } from "#db";
import { userSettings } from "#db/schema";
import { eq } from "drizzle-orm";
import { env } from "cloudflare:workers";
import { ownerId } from "#api/lib/owner";
import { toSettingsJson } from "#lib/user-settings.logic";

const app = new Hono<{ Variables: { accessEmail: string } }>()
  .use("*", auditArea("me"))
  // GET /api/me -> { email, displayName, avatarUrl, presence }. The email is the verified Access identity.
  .get("/", async (c) => {
    const email = c.get("accessEmail");
    if (!email) return c.json({ error: "Unauthorized", message: "No Access identity." }, 401);
    const d1 = env?.DB;
    if (!d1) {
      const defaults = toSettingsJson();
      return c.json({ email, displayName: null, avatarUrl: null, presence: defaults.presence });
    }
    const userId = ownerId();
    try {
      const [row] = await db
        .select()
        .from(userSettings)
        .where(eq(userSettings.userId, userId))
        .limit(1);
      const settings = toSettingsJson(row);
      return c.json({
        email,
        displayName: settings.displayName,
        avatarUrl: settings.avatarUrl,
        presence: settings.presence,
      });
    } catch (err: any) {
      return c.json({ error: err.message }, 500);
    }
  });

export default app;
