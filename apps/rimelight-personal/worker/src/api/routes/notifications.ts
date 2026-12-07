import { auditArea } from "../../audit.ts";
import { Hono } from "hono";
import { db } from "#db";
import { notifications } from "#db/schema";
import { and, desc, eq, isNull } from "drizzle-orm";
import { env } from "cloudflare:workers";
import { ownerId } from "#api/lib/owner";
import { planOwnedId } from "#api/lib/owned.logic";

const LIST_LIMIT = 200;

const app = new Hono()
  .use("*", auditArea("notifications"))
  // GET /api/notifications -> { notifications: [newest first], unreadCount }
  .get("/", async (c) => {
    const d1 = env?.DB;
    if (!d1) return c.json({ notifications: [], unreadCount: 0 });
    const userId = ownerId();
    try {
      const list = await db
        .select()
        .from(notifications)
        .where(eq(notifications.userId, userId))
        .orderBy(desc(notifications.createdAt))
        .limit(LIST_LIMIT);
      const unreadCount = list.filter((n) => n.readAt === null).length;
      return c.json({ notifications: list, unreadCount });
    } catch (err: any) {
      return c.json({ error: err.message }, 500);
    }
  })
  // PATCH /api/notifications with { id } -> marks one notification read.
  .patch("/", async (c) => {
    const d1 = env?.DB;
    if (!d1) return c.json({ error: "No D1 DB binding" }, 500);
    const body = (await c.req.json().catch(() => ({}))) as any;
    const target = planOwnedId(body.id, ownerId());
    if (!target.ok) return c.json({ error: target.error }, 400);
    try {
      const rows = await db
        .update(notifications)
        .set({ readAt: new Date() })
        .where(and(eq(notifications.id, target.id), eq(notifications.userId, target.owner)))
        .returning({ id: notifications.id });
      if (rows.length === 0) return c.json({ error: "Not found" }, 404);
      return c.json({ success: true });
    } catch (err: any) {
      return c.json({ error: err.message }, 500);
    }
  })
  // POST /api/notifications/read-all -> marks every unread notification read. count is how many changed.
  .post("/read-all", async (c) => {
    const d1 = env?.DB;
    if (!d1) return c.json({ error: "No D1 DB binding" }, 500);
    const userId = ownerId();
    try {
      const rows = await db
        .update(notifications)
        .set({ readAt: new Date() })
        .where(and(eq(notifications.userId, userId), isNull(notifications.readAt)))
        .returning({ id: notifications.id });
      return c.json({ success: true, count: rows.length });
    } catch (err: any) {
      return c.json({ error: err.message }, 500);
    }
  })
  // DELETE /api/notifications?id=<id>
  .delete("/", async (c) => {
    const d1 = env?.DB;
    if (!d1) return c.json({ error: "No D1 DB binding" }, 500);
    const target = planOwnedId(c.req.query("id"), ownerId());
    if (!target.ok) return c.json({ error: target.error }, 400);
    try {
      const rows = await db
        .delete(notifications)
        .where(and(eq(notifications.id, target.id), eq(notifications.userId, target.owner)))
        .returning({ id: notifications.id });
      if (rows.length === 0) return c.json({ error: "Not found" }, 404);
      return c.json({ success: true });
    } catch (err: any) {
      return c.json({ error: err.message }, 500);
    }
  });

export default app;
