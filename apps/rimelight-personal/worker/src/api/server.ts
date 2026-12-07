import { Hono } from "hono";
import financesRoutes from "./routes/finances";
import groceriesRoutes from "./routes/groceries";
import habitsRoutes from "./routes/habits";
import healthRoutes from "./routes/health";
import housingRoutes from "./routes/housing";
import musicRoutes from "./routes/music";
import notesRoutes from "./routes/notes";
import notebooksRoutes from "./routes/notebooks";
import notificationsRoutes from "./routes/notifications";
import settingsRoutes from "./routes/settings";
import meRoutes from "./routes/me";
import projectsRoutes from "./routes/projects";
import todosRoutes from "./routes/todos";
import watchlistRoutes from "./routes/watchlist";
import { personalMailApi } from "../mail";
import { driveAdminApi, personalDriveApi } from "../drive";
import { personalAuditApi } from "../audit";
import canvasAssetRoutes from "./routes/canvas-assets";
import canvasRoutes from "./routes/canvases";
import { liveSocketRoutes, liveTicketRoutes } from "./routes/canvas-live";
import { requireAccess } from "#api/lib/auth";
import { meta } from "#api/meta";

// Every route is behind Cloudflare Access (checked again here, defence in depth). The paths are the same as the native
// client expects, under /api: /api/todos, /api/notes, and so on. The mail API is mounted at /api/mail, the drive API at
// /api/drive and the admin routes (tags, audit) at /api/admin.
const api = new Hono()
  // The live socket is authorised by its single-use ticket, not by an Access identity: a native WebSocket cannot send
  // the Access token. It is mounted before requireAccess, so only this route skips the check.
  .route("/", liveSocketRoutes)
  .use("*", requireAccess)
  .route("/meta", meta)
  .route("/finances", financesRoutes)
  .route("/groceries", groceriesRoutes)
  .route("/habits", habitsRoutes)
  .route("/health", healthRoutes)
  .route("/housing", housingRoutes)
  .route("/music", musicRoutes)
  .route("/notes", notesRoutes)
  .route("/notebooks", notebooksRoutes)
  .route("/notifications", notificationsRoutes)
  .route("/settings", settingsRoutes)
  .route("/me", meRoutes)
  .route("/projects", projectsRoutes)
  .route("/todos", todosRoutes)
  .route("/watchlist", watchlistRoutes)
  .route("/", canvasRoutes)
  .route("/", canvasAssetRoutes)
  .route("/", liveTicketRoutes)
  .route("/mail", personalMailApi())
  .route("/drive", personalDriveApi())
  .route("/admin", driveAdminApi())
  .route("/admin", personalAuditApi());

export type ApiType = typeof api;
export default api;
