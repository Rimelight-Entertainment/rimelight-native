import { auditArea } from "../../audit.ts";
/**
 * Canvas routes (Space CV.1, decision 0045, ported to Personal): list, create, read, rename, archive, unarchive, delete
 * for good, the snapshot the live room starts from, and the storage quota. One owner per install: every canvas is the
 * owner's, and the shared and project scopes are listed empty. Asset bytes are in canvas-assets.ts.
 */
import { Hono } from "hono";
import { and, asc, desc, eq, isNotNull, isNull } from "drizzle-orm";
import { env } from "cloudflare:workers";
import { db } from "#db";
import { canvases, canvasItems, canvasAssets } from "#db/schema";
import { ownerId } from "#api/lib/owner";
import {
  type CanvasEnv,
  apiError,
  assetView,
  badRequest,
  canvasView,
  cleanTitle,
  json,
  loadCanvas,
  quotaUsage,
  readBody,
  serverError,
} from "#api/lib/canvas-access";
import { notifyRoom } from "./canvas-live";

/** The canvas as the owner sees it, with a status (201 after a create). */
async function viewOf(id: string, status = 200, includeArchived = false): Promise<Response> {
  const canvas = await loadCanvas(ownerId(), id, { includeArchived });
  if (canvas instanceof Response) return canvas;
  return json(canvasView(canvas), status);
}

const noContent = () => new Response(null, { status: 204, headers: { "Cache-Control": "no-store" } });

const canvasRoutes = new Hono();
// Only the canvas paths: this router is mounted at "/", so a wildcard here would also catch other areas.
for (const path of ["/canvases", "/canvases/:id", "/canvases/:id/archive", "/canvases/:id/unarchive", "/canvases/:id/snapshot", "/me/quota"]) {
  canvasRoutes.use(path, auditArea("canvases"));
}

/**
 * GET /api/canvases?scope=personal|shared|project&archived=true: the owner's canvases, most recently updated first.
 * `shared` and `project` are empty here (no sharing, no projects). `archived=true` lists the archived canvases.
 */
canvasRoutes.get("/canvases", async (c) => {
  try {
    const scope = c.req.query("scope");
    if (scope !== "personal" && scope !== "shared" && scope !== "project") {
      return badRequest("scope is personal, shared or project.");
    }
    const includeArchived = c.req.query("archived") === "true";
    if (includeArchived && scope === "shared") {
      return badRequest("Archived canvases are only listed for personal and project canvases.");
    }
    if (scope !== "personal") return json({ canvases: [] });

    const rows = await db
      .select()
      .from(canvases)
      .where(
        and(
          eq(canvases.ownerId, ownerId()),
          includeArchived ? isNotNull(canvases.archivedAt) : isNull(canvases.archivedAt),
        ),
      )
      .orderBy(desc(canvases.updatedAt), asc(canvases.id));
    return json({ canvases: rows.map((r) => canvasView(r)) });
  } catch (err) {
    console.error("canvas GET /canvases failed", err);
    return serverError();
  }
});

/** POST /api/canvases { title? }: a new personal canvas. 201 with the canvas. Project keys are refused (no projects). */
canvasRoutes.post("/canvases", async (c) => {
  try {
    const body = await readBody(c);
    if (body === null) return badRequest("The body must be a JSON object.");
    const title = cleanTitle(body["title"]);
    if (title === null) return badRequest("A title is 1 to 200 characters.");
    if (body["project_key"] !== undefined && body["project_key"] !== null) {
      return badRequest("Canvases in this instance have no projects.");
    }
    const owner = ownerId();
    const id = crypto.randomUUID();
    const now = new Date();
    await db.insert(canvases).values({
      id,
      title,
      ownerId: owner,
      createdBy: owner,
      seq: 0,
      createdAt: now,
      updatedAt: now,
    });
    return await viewOf(id, 201);
  } catch (err) {
    console.error("canvas POST /canvases failed", err);
    return serverError();
  }
});

/** GET /api/canvases/{id}: the canvas. An archived canvas is returned too (`archived: true`), read-only. */
canvasRoutes.get("/canvases/:id", async (c) => {
  try {
    return await viewOf(c.req.param("id"), 200, true);
  } catch (err) {
    console.error("canvas GET /canvases/:id failed", err);
    return serverError();
  }
});

/** PATCH /api/canvases/{id} { title }: renames the canvas. */
canvasRoutes.patch("/canvases/:id", async (c) => {
  try {
    const found = await loadCanvas(ownerId(), c.req.param("id"));
    if (found instanceof Response) return found;
    const body = await readBody(c);
    if (body === null) return badRequest("The body must be a JSON object.");
    if (typeof body["title"] !== "string") return badRequest("A title is 1 to 200 characters.");
    const title = cleanTitle(body["title"]);
    if (title === null) return badRequest("A title is 1 to 200 characters.");
    await db
      .update(canvases)
      .set({ title, updatedAt: new Date() })
      .where(eq(canvases.id, found.id));
    await notifyRoom(found.id, { type: "title", title });
    return await viewOf(found.id);
  } catch (err) {
    console.error("canvas PATCH /canvases/:id failed", err);
    return serverError();
  }
});

/** POST /api/canvases/{id}/archive: archives the canvas. Its images and thumbnails are kept. */
canvasRoutes.post("/canvases/:id/archive", async (c) => {
  try {
    const found = await loadCanvas(ownerId(), c.req.param("id"), { includeArchived: true });
    if (found instanceof Response) return found;
    if (found.archivedAt !== null) return apiError(409, "conflict", "This canvas is already archived.");
    const now = new Date();
    await db
      .update(canvases)
      .set({ archivedAt: now, updatedAt: now })
      .where(and(eq(canvases.id, found.id), isNull(canvases.archivedAt)));
    await notifyRoom(found.id, { type: "archived" });
    return await viewOf(found.id, 200, true);
  } catch (err) {
    console.error("canvas POST /canvases/:id/archive failed", err);
    return serverError();
  }
});

/** POST /api/canvases/{id}/unarchive: takes a canvas out of the archive. */
canvasRoutes.post("/canvases/:id/unarchive", async (c) => {
  try {
    const found = await loadCanvas(ownerId(), c.req.param("id"), { includeArchived: true });
    if (found instanceof Response) return found;
    if (found.archivedAt === null) return apiError(409, "conflict", "This canvas is not archived.");
    await db
      .update(canvases)
      .set({ archivedAt: null, updatedAt: new Date() })
      .where(eq(canvases.id, found.id));
    await notifyRoom(found.id, { type: "unarchived" });
    return await viewOf(found.id);
  } catch (err) {
    console.error("canvas POST /canvases/:id/unarchive failed", err);
    return serverError();
  }
});

/**
 * DELETE /api/canvases/{id}: deletes the canvas for good, with its items and assets (their rows cascade in D1; their
 * R2 objects under space/canvases/{id}/ are removed here). Archive keeps them instead.
 */
canvasRoutes.delete("/canvases/:id", async (c) => {
  try {
    const found = await loadCanvas(ownerId(), c.req.param("id"), { includeArchived: true });
    if (found instanceof Response) return found;
    await db.delete(canvases).where(eq(canvases.id, found.id));
    await notifyRoom(found.id, { type: "deleted" });
    const prefix = `space/canvases/${found.id}/`;
    try {
      const bucket = (env as unknown as CanvasEnv).PERSONAL_BLOB;
      let cursor: string | undefined;
      for (;;) {
        const listed = await bucket.list(
          cursor === undefined ? { prefix, limit: 1000 } : { prefix, cursor, limit: 1000 },
        );
        if (listed.objects.length > 0) {
          await bucket.delete(listed.objects.map((o) => o.key));
        }
        if (listed.truncated) cursor = listed.cursor;
        else break;
      }
    } catch (err) {
      // The rows are gone; the bytes are orphaned under a known prefix.
      console.error("canvas DELETE /canvases/:id R2 cleanup failed", found.id, err);
    }
    return noContent();
  } catch (err) {
    console.error("canvas DELETE /canvases/:id failed", err);
    return serverError();
  }
});

/**
 * GET /api/canvases/{id}/snapshot: the canvas, its live items (in draw order) and its assets. The live room starts
 * from this.
 */
canvasRoutes.get("/canvases/:id/snapshot", async (c) => {
  try {
    const found = await loadCanvas(ownerId(), c.req.param("id"), { includeArchived: true });
    if (found instanceof Response) return found;
    const items = await db
      .select()
      .from(canvasItems)
      .where(and(eq(canvasItems.canvasId, found.id), eq(canvasItems.deleted, false)))
      .orderBy(asc(canvasItems.z), asc(canvasItems.id));
    const assets = await db
      .select()
      .from(canvasAssets)
      .where(eq(canvasAssets.canvasId, found.id))
      .orderBy(asc(canvasAssets.createdAt), asc(canvasAssets.id));
    return json({
      canvas: canvasView(found),
      items: items.map((r) => ({
        id: r.id,
        kind: r.kind,
        z: r.z,
        version: Number(r.version),
        props: r.props,
        updated_by: r.updatedBy,
        updated_at: r.updatedAt.toISOString(),
      })),
      assets: assets.map((r) => assetView(found.id, r)),
    });
  } catch (err) {
    console.error("canvas GET /canvases/:id/snapshot failed", err);
    return serverError();
  }
});

/** GET /api/me/quota: the owner's canvas storage use and limit. */
canvasRoutes.get("/me/quota", async (c) => {
  try {
    const owner = ownerId();
    const q = await quotaUsage(owner);
    return json({
      scope: "User",
      subject_id: owner,
      usage_bytes: q.usage,
      limit_bytes: q.limit,
    });
  } catch (err) {
    console.error("canvas GET /me/quota failed", err);
    return serverError();
  }
});

export default canvasRoutes;
