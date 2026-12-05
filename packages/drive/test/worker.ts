import { Hono } from "hono";
import {
  DEFAULT_ROLES,
  driveApi,
  parseDriveId,
  publicDriveApi,
  resolvePermissions,
  type AuditEvent,
  type DriveEnv,
  type DriveHost,
  type DriveRole,
} from "../src/index.ts";

export { DriveDO } from "../src/index.ts";

/** Audit events from the test host, read back by the API tests through GET /__audit. */
const audits: AuditEvent[] = [];

/**
 * A fake host for the API tests. The caller's role comes from the x-test-role header (viewer, editor, manager; none
 * means no access at all). Transfers are allowed org -> project, org -> user, and project -> user (copy only).
 * User drives have a 1000-byte quota so quota refusals are easy to reach. Parts are 5 MiB: R2 refuses to complete a
 * multipart upload whose non-final parts are smaller than that.
 */
const host: DriveHost = {
  actorId: (c) => c.req.header("x-test-actor") ?? "user-1",
  permissions: async (c) => {
    const role = c.req.header("x-test-role");
    if (role !== "viewer" && role !== "editor" && role !== "manager") return new Set();
    return resolvePermissions([DEFAULT_ROLES[role as DriveRole]]);
  },
  listDrives: async () => [],
  validTags: async () => ["red", "blue"],
  canTransfer: (from, to, mode) => {
    const a = parseDriveId(from)?.kind;
    const b = parseDriveId(to)?.kind;
    if (a === "org" && (b === "project" || b === "user")) return true;
    if (a === "project" && b === "user") return mode === "copy";
    return false;
  },
  audit: async (e) => {
    audits.push(e);
  },
  limits: {
    quotaBytes: (kind) => (kind === "user" ? 1000 : 100 * 1024 * 1024),
    maxFileBytes: 64 * 1024 * 1024,
    partBytes: 5 * 1024 * 1024,
    trashRetentionDays: 30,
  },
};

const app = new Hono<{ Bindings: DriveEnv }>();
app.route("/public/drive", publicDriveApi());
app.route("/", driveApi({ host }));
app.get("/__audit", (c) => c.json(audits));

export default app;
