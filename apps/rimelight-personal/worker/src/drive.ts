import { and, asc, eq, inArray } from "drizzle-orm";
import { Hono } from "hono";
import { z } from "zod";
import {
  DRIVE_PERMISSIONS,
  driveApi,
  formatDriveId,
  resolvePermissions,
  type AuditEvent,
  type DriveEnv,
  type DriveHost,
  type DrivePermission,
} from "@rimelight/drive";
import { env as workerEnv } from "cloudflare:workers";
import type { DriveDO } from "@rimelight/drive/do";
import { db } from "#db";
import { driveTags, roleAssignments, roles } from "#db/schema";
import { ownerId } from "#api/lib/owner";
import { DRIVE_LIMITS } from "./limits.ts";
import { record } from "./audit.ts";
import {
  MUSIC_SOURCE_KIND,
  driveRefsOf,
  refsToRemove,
  type MusicDriveRef,
} from "#api/routes/music.logic";

/**
 * The Personal drive: the DriveHost (identity, roles, tags, audit, limits) behind the shared drive API, the admin
 * routes for tags, and the roles the owner holds. Like mail.ts, this file is the app's side of the
 * shared module. Personal has one owner, who holds the built-in `owner` role on every drive.
 */

const OWNER_ROLE_ID = "owner";
/** The scope of a role assignment that covers every drive. */
const ALL_DRIVES = "*";

/* ---------- roles ---------- */

/** Seeded once per isolate: the built-in owner role (all permissions) and the owner's grant on every drive. */
let ownerSeeded = false;

/** Makes sure the owner role and the owner's assignment exist, then returns the owner's id. */
async function seedOwner(): Promise<string> {
  const owner = ownerId();
  if (!ownerSeeded) {
    const permissions = [...DRIVE_PERMISSIONS];
    await db
      .insert(roles)
      .values({ id: OWNER_ROLE_ID, name: "Owner", permissions, builtIn: true })
      .onConflictDoUpdate({ target: roles.id, set: { name: "Owner", permissions, builtIn: true } });
    await db
      .insert(roleAssignments)
      .values({ userId: owner, scope: ALL_DRIVES, roleId: OWNER_ROLE_ID })
      .onConflictDoNothing();
    ownerSeeded = true;
  }
  return owner;
}

/** The permissions the user holds on one drive: every role assigned to them for that drive or for every drive. */
async function permissionsFor(userId: string, driveId: string): Promise<Set<DrivePermission>> {
  const rows = await db
    .select({ permissions: roles.permissions })
    .from(roleAssignments)
    .innerJoin(roles, eq(roles.id, roleAssignments.roleId))
    .where(and(eq(roleAssignments.userId, userId), inArray(roleAssignments.scope, [ALL_DRIVES, driveId])));
  return resolvePermissions(rows.map((r) => r.permissions as DrivePermission[]));
}

/* ---------- music refs ---------- */

/** The Durable Object stub of one drive, by drive id. */
function driveStub(driveId: string): DurableObjectStub<DriveDO> {
  const bindings = workerEnv as unknown as DriveEnv;
  return bindings.DRIVE_DO.get(bindings.DRIVE_DO.idFromName(driveId));
}

/** One ref call on the drive that holds the file. A failure is logged, never thrown. */
async function refCall(
  ref: MusicDriveRef,
  what: string,
  call: (stub: DurableObjectStub<DriveDO>) => Promise<{ ok: boolean }> | { ok: boolean },
): Promise<void> {
  try {
    const result = await call(driveStub(ref.driveId));
    if (!result.ok) console.error(`drive ${what} failed`, ref, result);
  } catch (err) {
    console.error(`drive ${what} threw`, ref, err);
  }
}

/**
 * Keeps the music blob's drive refs in step with a save. Every drive attachment of the new blob is referenced again
 * (an existing ref is kept and its title refreshed), and the refs that the save dropped or repointed are removed. The
 * blob is already saved when this runs, so it never throws.
 */
export async function syncDriveRefs(previous: unknown, next: unknown): Promise<void> {
  const nextRefs = driveRefsOf(next);
  for (const ref of nextRefs) {
    await refCall(ref, "addRef", (stub) =>
      stub.addRef(ref.fileId, { sourceKind: MUSIC_SOURCE_KIND, sourceId: ref.sourceId, sourceTitle: ref.title }),
    );
  }
  for (const ref of refsToRemove(driveRefsOf(previous), nextRefs)) {
    await refCall(ref, "removeRef", (stub) =>
      stub.removeRef(ref.fileId, { sourceKind: MUSIC_SOURCE_KIND, sourceId: ref.sourceId }),
    );
  }
}

/* ---------- the DriveHost ---------- */

/** The owner's drive id: the one drive Personal has. */
const ownerDriveId = () => formatDriveId("user", ownerId());

/** The Personal DriveHost. Tags are matched by id; there are no org or project drives, so nothing transfers. */
export function personalDriveHost(): DriveHost {
  return {
    actorId: () => ownerId(),
    async permissions(_c, driveId) {
      return permissionsFor(await seedOwner(), driveId);
    },
    async listDrives() {
      return [{ id: ownerDriveId(), title: "My files" }];
    },
    async validTags() {
      const rows = await db.select({ id: driveTags.id }).from(driveTags).orderBy(asc(driveTags.sort), asc(driveTags.name));
      return rows.map((r) => r.id);
    },
    canTransfer: () => false,
    async audit(e: AuditEvent) {
      await record({
        actorId: e.actorId,
        area: "drive",
        action: e.action,
        targetKind: e.targetKind,
        targetId: e.targetId,
        scope: e.driveId,
        ...(e.detail !== undefined ? { detail: e.detail } : {}),
      });
    },
    limits: DRIVE_LIMITS,
  };
}

/** The drive API, mounted at /api/drive (behind the Access check, like the other /api routes). */
export function personalDriveApi(): Hono<{ Bindings: DriveEnv }> {
  return driveApi({ host: personalDriveHost() });
}

/* ---------- admin: tags ---------- */

const COLOR = /^#[0-9a-fA-F]{6}$/;
const tagCreate = z.object({
  name: z.string().trim().min(1).max(40),
  color: z.string().regex(COLOR, "color is #rrggbb"),
  sort: z.number().int().optional(),
});
const tagPatch = z.object({
  name: z.string().trim().min(1).max(40).optional(),
  color: z.string().regex(COLOR, "color is #rrggbb").optional(),
  sort: z.number().int().optional(),
});

/** The tag routes, mounted at /api/admin (the audit log is at /api/admin too, see audit.ts). Access already guards /api. */
export function driveAdminApi(): Hono {
  const app = new Hono();

  app.get("/tags", async (c) => {
    const tags = await db.select().from(driveTags).orderBy(asc(driveTags.sort), asc(driveTags.name));
    return c.json({ tags });
  });

  app.post("/tags", async (c) => {
    const parsed = tagCreate.safeParse(await c.req.json().catch(() => undefined));
    if (!parsed.success) return c.json({ error: "invalid_body", issues: parsed.error.issues }, 400);
    const tag = { id: crypto.randomUUID(), name: parsed.data.name, color: parsed.data.color, sort: parsed.data.sort ?? 0 };
    const [clash] = await db.select({ id: driveTags.id }).from(driveTags).where(eq(driveTags.name, tag.name)).limit(1);
    if (clash) return c.json({ error: "name_taken" }, 409);
    await db.insert(driveTags).values(tag);
    await record({ actorId: ownerId(), area: "drive", action: "tag.create", targetKind: "tag", targetId: tag.id, detail: { name: tag.name } });
    return c.json({ tag }, 201);
  });

  app.patch("/tags/:id", async (c) => {
    const id = c.req.param("id");
    const parsed = tagPatch.safeParse(await c.req.json().catch(() => undefined));
    if (!parsed.success) return c.json({ error: "invalid_body", issues: parsed.error.issues }, 400);
    const [current] = await db.select().from(driveTags).where(eq(driveTags.id, id)).limit(1);
    if (!current) return c.json({ error: "not_found" }, 404);
    if (parsed.data.name !== undefined && parsed.data.name !== current.name) {
      const [clash] = await db.select({ id: driveTags.id }).from(driveTags).where(eq(driveTags.name, parsed.data.name)).limit(1);
      if (clash) return c.json({ error: "name_taken" }, 409);
    }
    const [tag] = await db
      .update(driveTags)
      .set({ name: parsed.data.name ?? current.name, color: parsed.data.color ?? current.color, sort: parsed.data.sort ?? current.sort })
      .where(eq(driveTags.id, id))
      .returning();
    await record({ actorId: ownerId(), area: "drive", action: "tag.update", targetKind: "tag", targetId: id, detail: { ...parsed.data } });
    return c.json({ tag });
  });

  // Files keep a deleted tag's id until it is removed from them; the drive API refuses new uses of it.
  app.delete("/tags/:id", async (c) => {
    const id = c.req.param("id");
    const deleted = await db.delete(driveTags).where(eq(driveTags.id, id)).returning({ id: driveTags.id });
    if (deleted.length === 0) return c.json({ error: "not_found" }, 404);
    await record({ actorId: ownerId(), area: "drive", action: "tag.delete", targetKind: "tag", targetId: id });
    return c.json({ ok: true });
  });

  return app;
}
