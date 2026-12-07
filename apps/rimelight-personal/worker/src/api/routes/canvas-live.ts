import { auditArea } from "../../audit.ts";
/**
 * Live canvas routes (Space CV.3, decision 0045, ported to Personal): the ticket that opens a live socket, the socket
 * itself, and notifyRoom, which tells an open room about a change made through the REST routes.
 *
 * The ticket route sits behind requireAccess like every /api route. The socket route is mounted before requireAccess
 * (server.ts) and checks no Access identity: a native WebSocket cannot send the Access token, so the single-use ticket
 * is the credential, and the room checks it. See the report for what Cloudflare Access must allow on this path.
 */
import { Hono } from "hono";
import { env } from "cloudflare:workers";
import { ownerId } from "#api/lib/owner";
import { originAllowed } from "#api/lib/auth.logic";
import {
  type CanvasEnv,
  API_PREFIX,
  json,
  loadCanvas,
  serverError,
  uuidOr404,
  NO_CANVAS,
} from "#api/lib/canvas-access";

/** An event the REST routes send to an open room after a change. */
export type RoomEvent = {
  type: "archived" | "unarchived" | "deleted" | "reconnect" | "title";
  title?: string;
};

/** The room for one canvas: a Durable Object named by the canvas id. */
function roomStub(canvasId: string) {
  const ns = (env as unknown as CanvasEnv).CANVAS_ROOM;
  return ns.get(ns.idFromName(canvasId));
}

/** POST /api/canvases/{id}/live-ticket: a single-use ticket for the live socket, with the path to connect to. */
export const liveTicketRoutes = new Hono<{ Variables: { accessEmail: string } }>()
  .use("/canvases/:id/live-ticket", auditArea("canvas-live"))
  .post(
  "/canvases/:id/live-ticket",
  async (c) => {
    try {
      const owner = ownerId();
      const canvas = await loadCanvas(owner, c.req.param("id"), { includeArchived: true });
      if (canvas instanceof Response) return canvas;
      const res = await roomStub(canvas.id).fetch("https://canvas-room/ticket", {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          canvas_id: canvas.id,
          user_id: owner,
          name: c.get("accessEmail") ?? "Owner",
          access: "manage",
        }),
      });
      if (!res.ok) return serverError();
      const { ticket } = (await res.json()) as { ticket: string };
      return json({
        ticket,
        expires_in_s: 60,
        path: `${API_PREFIX}/canvases/${canvas.id}/live?ticket=${ticket}`,
      });
    } catch (err) {
      console.error("canvas POST /canvases/:id/live-ticket failed", err);
      return serverError();
    }
  },
);

/**
 * GET /api/canvases/{id}/live?ticket=...: upgrades to the live WebSocket of the canvas's room. Mounted outside
 * requireAccess; the ticket is the credential and the room checks it. A browser's cross-site Origin is still refused.
 */
export const liveSocketRoutes = new Hono().get("/canvases/:id/live", async (c) => {
  if (!originAllowed(c.req.header("Origin"), c.req.url)) {
    return c.json({ error: "Forbidden", message: "This request came from another origin." }, 403);
  }
  if (c.req.header("Upgrade")?.toLowerCase() !== "websocket") {
    return json({ error: "upgrade_required", message: "Connect with a WebSocket." }, 426);
  }
  const id = uuidOr404(c.req.param("id"), NO_CANVAS);
  if (typeof id !== "string") return id;
  const ticket = c.req.query("ticket") ?? "";
  return roomStub(id).fetch(
    new Request(`https://canvas-room/connect?ticket=${encodeURIComponent(ticket)}&canvas=${id}`, {
      headers: c.req.raw.headers,
    }),
  );
});

/**
 * Tells the canvas's open room about a change. Called after the D1 change has succeeded. Never throws: a room that
 * cannot be reached is logged, and its sockets learn the new state when they next connect.
 */
export async function notifyRoom(canvasId: string, event: RoomEvent): Promise<void> {
  try {
    const res = await roomStub(canvasId).fetch("https://canvas-room/event", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify(event),
    });
    if (!res.ok) {
      console.error("canvas room notify failed", canvasId, res.status);
    }
  } catch (err) {
    console.error("canvas room notify failed", canvasId, err);
  }
}
