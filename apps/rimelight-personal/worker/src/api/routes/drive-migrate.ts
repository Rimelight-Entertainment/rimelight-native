import { Hono } from "hono";
import { env as workerEnv } from "cloudflare:workers";
import { eq, sql } from "drizzle-orm";
import { formatDriveId, partRange, type DriveEnv, type DriveFile, type DriveFolder, type DriveId } from "@rimelight/drive";
import type { DriveDO, UploadReservation } from "@rimelight/drive/do";
import { db } from "#db";
import { music } from "#db/schema";
import { ownerId } from "#api/lib/owner";
import { DRIVE_LIMITS } from "../../limits.ts";
import { MUSIC_SOURCE_KIND, driveRefsOf, driveUri, replaceStorageKey } from "./music.logic.ts";

/**
 * POST /api/admin/drive/migrate-storage: moves the old storage feature's files (the storage_files rows and their R2
 * objects under PERSONAL_BLOB) into the owner's drive. A key's directory segments become folders; the last segment is
 * the file name. Each batch moves up to `limit` rows (default 10, at most 50) and answers {moved, failed, remaining}.
 * Music attachments that name a moved key are rewritten to the drive file's `drive://` reference, with the refs registered.
 *
 * Idempotent and resumable: a row is deleted only after its drive file is complete and its old object is removed. If a
 * run stopped in between, the next run sees the ready drive file with the same name and size and only finishes the
 * cleanup. A failed row stays for the next run and is listed in `failures`.
 *
 * The storage_files table is read with raw SQL, since its schema is gone from the app; it is dropped by
 * drizzle/0005_drop_storage_files.sql once `remaining` is 0.
 */

type StorageRow = { id: string; key: string; mime_type: string; size: number };
type Stub = DurableObjectStub<DriveDO>;

const DEFAULT_BATCH = 10;
const MAX_BATCH = 50;

/** The R2 bucket and the drive bindings, from the Worker env. */
const bindings = () => workerEnv as unknown as DriveEnv & { PERSONAL_BLOB: R2Bucket };

/** The value of a drive call, or an Error carrying the failure. */
function ok<R extends { ok: boolean }>(result: R): Extract<R, { ok: true }> {
  if (result.ok) return result as Extract<R, { ok: true }>;
  throw new Error(`drive call failed: ${JSON.stringify(result)}`);
}

/** Where a migrated file goes: the folder path (created when missing) and the name. */
async function folderFor(stub: Stub, owner: string, segments: string[], cache: Map<string, string>): Promise<string | null> {
  let parent: string | null = null;
  let path = "";
  for (const name of segments) {
    path = path === "" ? name : `${path}/${name}`;
    const known = cache.get(path);
    if (known !== undefined) {
      parent = known;
      continue;
    }
    const listing: { folders: DriveFolder[] } = ok(await stub.list(parent, false));
    const existing: DriveFolder | undefined = listing.folders.find((f) => f.name === name);
    const folder: DriveFolder = existing ?? ok(await stub.createFolder(parent, name, owner)).folder;
    cache.set(path, folder.id);
    parent = folder.id;
  }
  return parent;
}

/** Copies one old object into the drive as a new file. Multipart when the file is larger than one part. */
async function copyIntoDrive(
  stub: Stub,
  bucket: R2Bucket,
  owner: string,
  row: StorageRow,
  folderId: string | null,
  name: string,
  size: number,
): Promise<DriveFile> {
  const mime = row.mime_type || "application/octet-stream";
  const limits = {
    quotaBytes: DRIVE_LIMITS.quotaBytes("user"),
    maxFileBytes: DRIVE_LIMITS.maxFileBytes,
    partBytes: DRIVE_LIMITS.partBytes,
  };
  let begun = await stub.beginUpload(
    { folderId, name, size, mime },
    owner,
    limits,
  );
  // The name is taken by something that is not this row's copy: keep both, as the drive does for every upload.
  if (!begun.ok && begun.error === "name_taken") {
    begun = await stub.beginUpload({ folderId, name: begun.suggestion, size, mime }, owner, limits);
  }
  const reservation: UploadReservation = ok(begun);
  const fileId = reservation.file.id;
  try {
    if (reservation.uploadId === null) {
      const object = await bucket.get(row.key);
      if (!object) throw new Error("the old object is missing");
      ok(await stub.putSingle(fileId, await object.arrayBuffer(), size));
    } else {
      for (let n = 1; n <= reservation.totalParts; n += 1) {
        const { offset, length } = partRange(n, size, reservation.partBytes);
        const piece = await bucket.get(row.key, { range: { offset, length } });
        if (!piece) throw new Error("the old object is missing");
        ok(await stub.uploadPart(fileId, n, await piece.arrayBuffer(), length));
      }
      ok(await stub.completeUpload(fileId));
    }
  } catch (err) {
    // Remove the half-made file, so the next run starts clean instead of leaving a pending duplicate.
    await stub.abortUpload(fileId).catch(() => undefined);
    throw err;
  }
  return ok(await stub.getFile(fileId)).file;
}

/** Moves one row. Returns when the row is gone from storage_files. */
async function moveRow(stub: Stub, owner: string, row: StorageRow, folders: Map<string, string>): Promise<void> {
  const bucket = bindings().PERSONAL_BLOB;
  const segments = row.key.split("/").filter((s) => s !== "");
  const name = segments.pop();
  if (name === undefined) throw new Error("the key has no file name");

  const head = await bucket.head(row.key);
  if (!head) throw new Error("the old object is missing");
  const size = head.size;

  const folderId = await folderFor(stub, owner, segments, folders);
  const listing = ok(await stub.list(folderId, false));
  const copy = listing.files.find((f) => f.name === name && f.size === size);
  const file = copy ?? (await copyIntoDrive(stub, bucket, owner, row, folderId, name, size));
  await repointMusic(stub, owner, row.key, file);
  await bucket.delete(row.key);
  await db.run(sql`DELETE FROM storage_files WHERE id = ${row.id}`);
}

/**
 * Points the music attachments that name the old key at the drive file's `drive://` reference, and registers their refs.
 * The refs go in before the blob is written: a run that stops in between leaves the blob naming the key, so the next run
 * repeats this step (the ref registration is idempotent) and then finishes the move.
 */
async function repointMusic(stub: Stub, owner: string, key: string, file: DriveFile): Promise<void> {
  const uri = driveUri(formatDriveId("user", owner), file.id);
  const rows = await db.select().from(music).where(eq(music.userId, owner));
  for (const row of rows) {
    const next = replaceStorageKey(row.data, key, uri);
    if (next === null) continue;
    for (const ref of driveRefsOf(next)) {
      if (ref.fileId !== file.id) continue;
      ok(await stub.addRef(file.id, { sourceKind: MUSIC_SOURCE_KIND, sourceId: ref.sourceId, sourceTitle: ref.title }));
    }
    await db.update(music).set({ data: next }).where(eq(music.id, row.id));
  }
}

/** One batch: up to `limit` rows, each moved on its own so one failure does not stop the rest. */
export async function migrateStorageBatch(limit: number): Promise<{
  moved: number;
  failed: number;
  remaining: number;
  failures: { id: string; key: string; message: string }[];
}> {
  const owner = ownerId();
  const driveId: DriveId = formatDriveId("user", owner);
  const drive = bindings();
  const stub = drive.DRIVE_DO.get(drive.DRIVE_DO.idFromName(driveId));
  ok(await stub.init(driveId, DRIVE_LIMITS.trashRetentionDays));

  const rows = await db.all<StorageRow>(
    sql`SELECT id, key, mime_type, size FROM storage_files WHERE user_id = ${owner} ORDER BY key LIMIT ${limit}`,
  );
  const folders = new Map<string, string>();
  const failures: { id: string; key: string; message: string }[] = [];
  let moved = 0;
  for (const row of rows) {
    try {
      await moveRow(stub, owner, row, folders);
      moved += 1;
    } catch (err) {
      const message = err instanceof Error ? err.message : String(err);
      console.error("drive migrate-storage: row failed", row.key, message);
      failures.push({ id: row.id, key: row.key, message });
    }
  }
  const [left] = await db.all<{ n: number }>(sql`SELECT COUNT(*) AS n FROM storage_files WHERE user_id = ${owner}`);
  return { moved, failed: failures.length, remaining: Number(left?.n ?? 0), failures };
}

const driveMigrate = new Hono();

driveMigrate.post("/drive/migrate-storage", async (c) => {
  const raw = Number(c.req.query("limit") ?? DEFAULT_BATCH);
  const limit = Number.isInteger(raw) && raw >= 1 ? Math.min(raw, MAX_BATCH) : DEFAULT_BATCH;
  try {
    return c.json(await migrateStorageBatch(limit));
  } catch (err) {
    console.error("drive migrate-storage failed", err);
    return c.json({ error: "internal_error" }, 500);
  }
});

/** The migration route, mounted under /api/admin by drive.ts. */
export function driveMigrateRoutes(): Hono {
  return driveMigrate;
}

