import { Hono } from "hono";
import { db } from "#db";
import { userSettings } from "#db/schema";
import { eq } from "drizzle-orm";
import { env } from "cloudflare:workers";
import { ownerId } from "#api/lib/owner";
import { planSettingsPatch, toSettingsJson, type SettingsJson } from "#lib/user-settings.logic";

const app = new Hono()
  // GET /api/settings -> every setting and profile field, with defaults for anything unset.
  .get("/", async (c) => {
    const d1 = env?.DB;
    if (!d1) return c.json(toSettingsJson());
    const userId = ownerId();
    try {
      const [row] = await db
        .select()
        .from(userSettings)
        .where(eq(userSettings.userId, userId))
        .limit(1);
      return c.json(toSettingsJson(row));
    } catch (err: any) {
      return c.json({ error: err.message }, 500);
    }
  })
  // PATCH /api/settings with any subset of the fields -> { success: true, ...all fields after the update }
  .patch("/", async (c) => {
    const d1 = env?.DB;
    if (!d1) return c.json({ error: "No D1 DB binding" }, 500);
    const body = await c.req.json().catch(() => undefined);
    const plan = planSettingsPatch(body);
    if (!plan.ok) return c.json({ error: plan.error }, 400);
    const userId = ownerId();
    const patch: Partial<SettingsJson> = plan.patch;
    try {
      if (Object.keys(patch).length > 0) {
        await db
          .insert(userSettings)
          .values({ userId, ...patch })
          .onConflictDoUpdate({ target: userSettings.userId, set: patch });
      }
      const [row] = await db
        .select()
        .from(userSettings)
        .where(eq(userSettings.userId, userId))
        .limit(1);
      return c.json({ success: true, ...toSettingsJson(row) });
    } catch (err: any) {
      return c.json({ error: err.message }, 500);
    }
  });

export default app;
