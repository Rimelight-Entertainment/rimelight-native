import { Hono, type Context } from "hono";
import { z } from "zod";
import type { DriveDO, Failure, UploadLimits } from "../drive-do/index.ts";
import type { DrivePermission } from "../permissions.ts";
import { parseRange, quotaRefusal, type MimeGroup } from "../media.ts";
import { partRange } from "../multipart.ts";
import {
  parseDriveId,
  type DriveEnv,
  type DriveFile,
  type DriveHost,
  type DriveId,
  type DriveKind,
} from "../types.ts";

/**
 * The drive HTTP API (README "HTTP API"). Every /drives/:id route checks the caller's permissions first; a caller
 * without drive.view gets 404 so the drive's existence is not leaked. DO results of the form {ok:false} become HTTP
 * errors in one place (failure()).
 */

type DriveStub = DurableObjectStub<DriveDO>;
export type DriveContext = Context<{ Bindings: DriveEnv }>;

/** A failure that becomes a JSON response with the given status and body. */
class ApiError extends Error {
  constructor(
    readonly status: 400 | 403 | 404 | 409 | 411 | 413 | 416 | 500,
    readonly body: Record<string, unknown>,
  ) {
    super(typeof body["error"] === "string" ? body["error"] : "error");
  }
}

/** Thumbnails are small webp images made by the client; anything bigger is refused. */
const MAX_THUMB_BYTES = 2 * 1024 * 1024;
const MIME_GROUPS = ["image", "video", "audio", "document", "archive", "other"] as const satisfies readonly MimeGroup[];

const idList = z.array(z.string()).default([]);
const targetsSchema = z.object({ files: idList, folders: idList });
const folderCreateSchema = z.object({ parent: z.string().nullable().optional(), name: z.string().min(1) });
const folderPatchSchema = z.object({
  name: z.string().min(1).optional(),
  parent: z.string().nullable().optional(),
});
const filePatchSchema = z.object({
  name: z.string().min(1).optional(),
  folder: z.string().nullable().optional(),
  tags: z.array(z.string()).optional(),
  public: z.boolean().optional(),
});
const uploadCreateSchema = z.object({
  folder: z.string().nullable().optional(),
  name: z.string().min(1),
  size: z.number().int().nonnegative(),
  mime: z.string().default(""),
});
const completeSchema = z.object({
  width: z.number().int().positive().nullable().optional(),
  height: z.number().int().positive().nullable().optional(),
  durationMs: z.number().int().nonnegative().nullable().optional(),
});
const refCreateSchema = z.object({
  source_kind: z.string().min(1),
  source_id: z.string().min(1),
  source_title: z.string().default(""),
});
const refDeleteSchema = z.object({ source_kind: z.string().min(1), source_id: z.string().min(1) });
const transferSchema = z.object({
  to: z.string().min(1),
  files: idList,
  folders: idList,
  mode: z.enum(["copy", "move"]),
  folder: z.string().nullable().optional(),
});
const searchSchema = z.object({
  q: z.string().default(""),
  type: z.enum(MIME_GROUPS).optional(),
  tag: z.string().optional(),
});

/** Drives this isolate has already initialised. init() is idempotent, so a miss only costs one call. */
const initialised = new Set<string>();

const unique = (ids: readonly string[]): string[] => [...new Set(ids)];

/** The name, or the first free "name (2).ext" style suggestion, matching the DO's own rule. */
function suggestName(name: string, taken: (candidate: string) => boolean, splitExt: boolean): string {
  const dot = splitExt ? name.lastIndexOf(".") : -1;
  const base = dot > 0 ? name.slice(0, dot) : name;
  const ext = dot > 0 ? name.slice(dot) : "";
  for (let n = 2; ; n += 1) {
    const candidate = `${base} (${n})${ext}`;
    if (!taken(candidate)) return candidate;
  }
}

/** Records a name in a taken set, or throws the 409 with a suggestion. Used by the transfer pre-check. */
function claim(taken: Set<string>, name: string, splitExt: boolean): void {
  if (!taken.has(name)) {
    taken.add(name);
    return;
  }
  throw new ApiError(409, {
    error: "name_taken",
    suggestion: suggestName(name, (c) => taken.has(c), splitExt),
  });
}

/** Maps a DO failure object to its HTTP error. */
function failure(f: Failure): ApiError {
  switch (f.error) {
    case "name_taken":
      return new ApiError(409, { error: "name_taken", suggestion: f.suggestion });
    case "referenced":
      return new ApiError(409, { error: "referenced", refs: f.refs });
    case "quota":
      return new ApiError(413, { error: "quota", message: f.message });
    case "not_found":
      return new ApiError(404, { error: "not_found" });
    case "invalid":
      return new ApiError(400, { error: "invalid", message: f.message });
  }
}

type Ok<R> = Extract<R, { ok: true }>;

/** The success part of a DO result, or throws the mapped HTTP error. */
function unwrap<R extends { ok: boolean }>(res: R): Ok<R> {
  if (res.ok) return res as Ok<R>;
  throw failure(res as unknown as Failure);
}

/** Parses a JSON body against a zod schema, or fails with 400. A missing body uses `fallback` when given. */
async function readBody<S extends z.ZodType>(c: DriveContext, schema: S, fallback?: unknown): Promise<z.output<S>> {
  const json: unknown = await c.req.json().catch(() => fallback);
  const parsed = schema.safeParse(json);
  if (!parsed.success) throw new ApiError(400, { error: "invalid_body", issues: parsed.error.issues });
  return parsed.data as z.output<S>;
}

/** The Content-Length of the request. Required for uploads, so the bytes can be checked against the file size. */
function contentLength(c: DriveContext): number {
  const raw = c.req.header("content-length");
  if (raw === undefined) throw new ApiError(411, { error: "length_required" });
  if (!/^\d+$/.test(raw)) throw new ApiError(400, { error: "invalid", message: "Content-Length must be a whole number of bytes." });
  return Number(raw);
}

/** A safe Content-Type for a stored mime type: active or malformed types become octet-stream. */
const ACTIVE_TYPES = /^(text\/html|application\/xhtml\+xml|image\/svg\+xml|text\/xml|application\/xml)$/i;
function downloadType(mime: string): string {
  const clean = (mime.split(";")[0] ?? "").trim();
  if (!/^[a-z0-9!#$&^_.+-]+\/[a-z0-9!#$&^_.+-]+$/i.test(clean) || ACTIVE_TYPES.test(clean)) {
    return "application/octet-stream";
  }
  return clean;
}

/** Content-Disposition: attachment when downloading, inline otherwise. The name is ASCII-safe and RFC 5987 encoded. */
function contentDisposition(name: string, download: boolean): string {
  const type = download ? "attachment" : "inline";
  const ascii = name.replace(/[^\x20-\x7e]/g, "_").replace(/["\\;]/g, "_").trim() || "download";
  const encoded = encodeURIComponent(name).replace(
    /[!'()*]/g,
    (ch) => `%${ch.charCodeAt(0).toString(16).toUpperCase()}`,
  );
  return `${type}; filename="${ascii}"; filename*=UTF-8''${encoded}`;
}

/** The R2 key of a file's thumbnail. Must match DriveDO's thumbKey(). */
const thumbKey = (driveId: string, fileId: string): string => `drive-thumbs/${driveId.replace(":", "/")}/${fileId}.webp`;

/** Streams a stored file: whole, or one Range (206 with Content-Range), with ETag and 304 for a matching If-None-Match. */
async function sendFile(
  c: DriveContext,
  bucket: R2Bucket,
  file: DriveFile,
  r2Key: string,
  opts: { download: boolean; cache: string },
): Promise<Response> {
  const range = parseRange(c.req.header("range"), file.size);
  if (range === "unsatisfiable") {
    return new Response(null, { status: 416, headers: { "Content-Range": `bytes */${file.size}` } });
  }
  const obj =
    range === null
      ? await bucket.get(r2Key)
      : await bucket.get(r2Key, { range: { offset: range.offset, length: range.length } });
  if (!obj) throw new ApiError(404, { error: "not_found" });

  const headers = new Headers({
    "Content-Type": downloadType(file.mime),
    "Content-Disposition": contentDisposition(file.name, opts.download),
    "Content-Length": String(range === null ? obj.size : range.length),
    ETag: obj.httpEtag,
    "Accept-Ranges": "bytes",
    "Cache-Control": opts.cache,
    "X-Content-Type-Options": "nosniff",
  });
  if (range !== null) headers.set("Content-Range", `bytes ${range.offset}-${range.offset + range.length - 1}/${file.size}`);
  if (range === null && c.req.header("if-none-match") === obj.httpEtag) {
    return new Response(null, { status: 304, headers });
  }
  return new Response(obj.body, { status: range === null ? 200 : 206, headers });
}

/** Turns any thrown error into its JSON response. */
function errorResponse(c: Context, err: unknown): Response {
  if (err instanceof ApiError) return c.json(err.body, err.status as 400);
  console.error(err);
  return c.json({ error: "internal_error" }, 500);
}

/** Deletes R2 objects in batches of 1000. A failure is logged: the metadata is already gone. */
async function deleteObjects(bucket: R2Bucket, keys: string[]): Promise<void> {
  for (let i = 0; i < keys.length; i += 1000) {
    try {
      await bucket.delete(keys.slice(i, i + 1000));
    } catch (err) {
      console.warn("drive: could not delete objects", err);
    }
  }
}

interface TreeNode {
  id: string;
  name: string;
  folders: TreeNode[];
  files: DriveFile[];
}

function flattenFiles(nodes: TreeNode[], out: DriveFile[] = []): DriveFile[] {
  for (const n of nodes) {
    out.push(...n.files);
    flattenFiles(n.folders, out);
  }
  return out;
}

const countFolders = (nodes: TreeNode[]): number => nodes.reduce((n, f) => n + 1 + countFolders(f.folders), 0);

export function driveApi(opts: { host: DriveHost }): Hono<{ Bindings: DriveEnv }> {
  const { host } = opts;
  const app = new Hono<{ Bindings: DriveEnv }>();

  app.onError((c) => errorResponse(c, c.error));

  /** Initialises the drive once per isolate, before the first DO call. */
  async function ensureInit(stub: DriveStub, id: DriveId): Promise<void> {
    if (initialised.has(id)) return;
    unwrap(await stub.init(id, host.limits.trashRetentionDays));
    initialised.add(id);
  }

  /**
   * The request's drive: parsed id (400), permissions from the host, view (404 otherwise), each permission in `need`
   * (403 `{error:"forbidden", permission}`), then init and the DO stub.
   */
  async function accessDrive(c: DriveContext, rawId: string, need: readonly DrivePermission[] = []) {
    const parsed = parseDriveId(rawId);
    if (!parsed) throw new ApiError(400, { error: "invalid", message: "That is not a drive id." });
    const id = rawId as DriveId;
    const perms = await host.permissions(c, id);
    if (!perms.has("drive.view")) throw new ApiError(404, { error: "not_found" });
    for (const p of need) {
      if (!perms.has(p)) throw new ApiError(403, { error: "forbidden", permission: p });
    }
    const stub = c.env.DRIVE_DO.get(c.env.DRIVE_DO.idFromName(id));
    await ensureInit(stub, id);
    return { id, kind: parsed.kind, stub, actor: host.actorId(c), perms };
  }
  type Access = Awaited<ReturnType<typeof accessDrive>>;

  const uploadLimits = (kind: DriveKind): UploadLimits => ({
    quotaBytes: host.limits.quotaBytes(kind),
    maxFileBytes: host.limits.maxFileBytes,
    partBytes: host.limits.partBytes,
  });

  async function audit(
    a: Access,
    action: string,
    targetKind: "file" | "folder" | "drive",
    targetId: string,
    detail: Record<string, unknown> = {},
  ): Promise<void> {
    await host.audit({ driveId: a.id, actorId: a.actor, action, targetKind, targetId, detail });
  }

  /** A file that can be read: live and fully uploaded. Anything else is 404. */
  async function readyFile(stub: DriveStub, fileId: string) {
    const got = unwrap(await stub.getFile(fileId));
    if (got.file.trashedAt !== null || got.file.uploadState !== "ready") {
      throw new ApiError(404, { error: "not_found" });
    }
    return got;
  }

  /** The folder with its live subfolders and files, down to the bottom of the tree. */
  async function readTree(stub: DriveStub, id: string, name: string): Promise<TreeNode> {
    const { folders, files } = unwrap(await stub.list(id, false));
    const children: TreeNode[] = [];
    for (const child of folders) children.push(await readTree(stub, child.id, child.name));
    return { id, name, folders: children, files };
  }

  // ---- drives -------------------------------------------------------------------------------------------------------

  app.get("/drives", async (c) => {
    const drives = [];
    for (const d of await host.listDrives(c)) {
      const parsed = parseDriveId(d.id);
      if (!parsed) continue;
      const perms = await host.permissions(c, d.id);
      if (!perms.has("drive.view")) continue;
      const stub = c.env.DRIVE_DO.get(c.env.DRIVE_DO.idFromName(d.id));
      await ensureInit(stub, d.id);
      drives.push({
        id: d.id,
        title: d.title,
        usage: await stub.usage(),
        limit: host.limits.quotaBytes(parsed.kind),
        permissions: [...perms],
      });
    }
    return c.json({ drives });
  });

  app.get("/drives/:id", async (c) => {
    const a = await accessDrive(c, c.req.param("id"));
    const title = (await host.listDrives(c)).find((d) => d.id === a.id)?.title ?? a.id;
    return c.json({
      drive: { id: a.id, title },
      usage: await a.stub.usage(),
      limit: host.limits.quotaBytes(a.kind),
      limits: {
        maxFileBytes: host.limits.maxFileBytes,
        partBytes: host.limits.partBytes,
        trashRetentionDays: host.limits.trashRetentionDays,
      },
      permissions: [...a.perms],
    });
  });

  // ---- browsing -----------------------------------------------------------------------------------------------------

  app.get("/drives/:id/list", async (c) => {
    const a = await accessDrive(c, c.req.param("id"));
    const folder = c.req.query("folder") || null;
    const trash = c.req.query("trash") === "1";
    const { folders, files, path } = unwrap(await a.stub.list(folder, trash));
    return c.json({ folders, files, path });
  });

  app.get("/drives/:id/search", async (c) => {
    const a = await accessDrive(c, c.req.param("id"));
    const parsed = searchSchema.safeParse({
      q: c.req.query("q") ?? "",
      type: c.req.query("type") || undefined,
      tag: c.req.query("tag") || undefined,
    });
    if (!parsed.success) throw new ApiError(400, { error: "invalid_query", issues: parsed.error.issues });
    const { files, folders } = unwrap(await a.stub.search(parsed.data.q, parsed.data.type, parsed.data.tag));
    return c.json({ files, folders });
  });

  // ---- folders ------------------------------------------------------------------------------------------------------

  app.post("/drives/:id/folders", async (c) => {
    const body = await readBody(c, folderCreateSchema);
    const a = await accessDrive(c, c.req.param("id"), ["drive.folder.create"]);
    const { folder } = unwrap(await a.stub.createFolder(body.parent ?? null, body.name, a.actor));
    await audit(a, "folder.create", "folder", folder.id, { name: folder.name, parent: folder.parentId });
    return c.json({ folder }, 201);
  });

  app.patch("/drives/:id/folders/:fid", async (c) => {
    const body = await readBody(c, folderPatchSchema);
    const need: DrivePermission[] = [];
    if (body.name !== undefined) need.push("drive.rename");
    if (body.parent !== undefined) need.push("drive.move");
    const a = await accessDrive(c, c.req.param("id"), need);
    const fid = c.req.param("fid");
    const patch: { name?: string; parentId?: string | null } = {};
    if (body.name !== undefined) patch.name = body.name;
    if (body.parent !== undefined) patch.parentId = body.parent;
    const { folder } = unwrap(await a.stub.updateFolder(fid, patch));
    if (patch.name !== undefined) await audit(a, "folder.rename", "folder", fid, { name: folder.name });
    if (patch.parentId !== undefined) await audit(a, "folder.move", "folder", fid, { parent: folder.parentId });
    return c.json({ folder });
  });

  // ---- files --------------------------------------------------------------------------------------------------------

  app.patch("/drives/:id/files/:fid", async (c) => {
    const body = await readBody(c, filePatchSchema);
    const need: DrivePermission[] = [];
    if (body.name !== undefined) need.push("drive.rename");
    if (body.folder !== undefined) need.push("drive.move");
    if (body.tags !== undefined) need.push("drive.tag");
    if (body.public !== undefined) need.push("drive.public_link");
    const a = await accessDrive(c, c.req.param("id"), need);
    const fid = c.req.param("fid");
    if (body.tags !== undefined) {
      const valid = new Set(await host.validTags(a.id));
      const unknown = body.tags.filter((t) => !valid.has(t));
      if (unknown.length > 0) throw new ApiError(400, { error: "invalid", message: `Unknown tags: ${unknown.join(", ")}` });
    }
    const patch: { name?: string; folderId?: string | null; tags?: string[]; public?: boolean } = {};
    if (body.name !== undefined) patch.name = body.name;
    if (body.folder !== undefined) patch.folderId = body.folder;
    if (body.tags !== undefined) patch.tags = body.tags;
    if (body.public !== undefined) patch.public = body.public;
    const { file } = unwrap(await a.stub.updateFile(fid, patch));
    if (patch.name !== undefined) await audit(a, "file.rename", "file", fid, { name: file.name });
    if (patch.folderId !== undefined) await audit(a, "file.move", "file", fid, { folder: file.folderId });
    if (patch.tags !== undefined) await audit(a, "file.tag", "file", fid, { tags: patch.tags });
    if (patch.public !== undefined) await audit(a, "file.public", "file", fid, { public: file.public });
    return c.json({ file });
  });

  app.get("/drives/:id/files/:fid/content", async (c) => {
    const a = await accessDrive(c, c.req.param("id"), ["drive.download"]);
    const fid = c.req.param("fid");
    const { file, r2Key } = await readyFile(a.stub, fid);
    const download = c.req.query("download") === "1";
    const res = await sendFile(c, c.env.DRIVE_BUCKET, file, r2Key, { download, cache: "private, no-cache" });
    await audit(a, "file.download", "file", fid, { download, range: res.status === 206 });
    return res;
  });

  app.get("/drives/:id/files/:fid/thumb", async (c) => {
    const a = await accessDrive(c, c.req.param("id"));
    const { file } = await readyFile(a.stub, c.req.param("fid"));
    if (!file.hasThumb) throw new ApiError(404, { error: "not_found" });
    const obj = await c.env.DRIVE_BUCKET.get(thumbKey(a.id, file.id));
    if (!obj) throw new ApiError(404, { error: "not_found" });
    return new Response(obj.body, {
      headers: {
        "Content-Type": "image/webp",
        "Content-Length": String(obj.size),
        ETag: obj.httpEtag,
        "Cache-Control": "private, no-cache",
      },
    });
  });

  app.put("/drives/:id/files/:fid/thumb", async (c) => {
    const a = await accessDrive(c, c.req.param("id"), ["drive.upload"]);
    const fid = c.req.param("fid");
    const length = contentLength(c);
    if (length > MAX_THUMB_BYTES) throw new ApiError(413, { error: "thumb_too_large", limit: MAX_THUMB_BYTES });
    const bytes = await c.req.raw.arrayBuffer();
    if (bytes.byteLength !== length) throw new ApiError(400, { error: "invalid", message: "The body length does not match Content-Length." });
    unwrap(await a.stub.setThumb(fid, bytes));
    await audit(a, "file.thumb", "file", fid);
    return c.json({ ok: true });
  });

  app.get("/drives/:id/files/:fid/refs", async (c) => {
    const a = await accessDrive(c, c.req.param("id"));
    const fid = c.req.param("fid");
    unwrap(await a.stub.getFile(fid));
    return c.json({ refs: await a.stub.listRefs(fid) });
  });

  app.post("/drives/:id/files/:fid/refs", async (c) => {
    const body = await readBody(c, refCreateSchema);
    const a = await accessDrive(c, c.req.param("id"));
    const fid = c.req.param("fid");
    const { ref } = unwrap(
      await a.stub.addRef(fid, { sourceKind: body.source_kind, sourceId: body.source_id, sourceTitle: body.source_title }),
    );
    await audit(a, "file.ref.add", "file", fid, { sourceKind: ref.sourceKind, sourceId: ref.sourceId });
    return c.json({ ref }, 201);
  });

  app.delete("/drives/:id/files/:fid/refs", async (c) => {
    const body = await readBody(c, refDeleteSchema);
    const a = await accessDrive(c, c.req.param("id"));
    const fid = c.req.param("fid");
    unwrap(await a.stub.removeRef(fid, { sourceKind: body.source_kind, sourceId: body.source_id }));
    await audit(a, "file.ref.remove", "file", fid, { sourceKind: body.source_kind, sourceId: body.source_id });
    return c.json({ ok: true });
  });

  // ---- uploads ------------------------------------------------------------------------------------------------------

  app.post("/drives/:id/uploads", async (c) => {
    const body = await readBody(c, uploadCreateSchema);
    const a = await accessDrive(c, c.req.param("id"), ["drive.upload"]);
    const res = unwrap(
      await a.stub.beginUpload(
        { folderId: body.folder ?? null, name: body.name, size: body.size, mime: body.mime },
        a.actor,
        uploadLimits(a.kind),
      ),
    );
    return c.json({ file: res.file, uploadId: res.uploadId, partBytes: res.partBytes, totalParts: res.totalParts }, 201);
  });

  /**
   * One part of a multipart upload. A single-part file (no open multipart upload) is sent as part 1 and stored
   * whole, so clients use the same route for both.
   */
  app.put("/drives/:id/uploads/:fid/parts/:n", async (c) => {
    const a = await accessDrive(c, c.req.param("id"), ["drive.upload"]);
    const fid = c.req.param("fid");
    const n = Number(c.req.param("n"));
    if (!Number.isInteger(n) || n < 1) throw new ApiError(400, { error: "invalid", message: "The part number must be a whole number from 1." });
    const length = contentLength(c);
    const body: ReadableStream | ArrayBuffer = c.req.raw.body ?? new ArrayBuffer(0);

    const status = unwrap(await a.stub.uploadStatus(fid));
    if (status.totalParts === 0) {
      const file = unwrap(await a.stub.getFile(fid)).file;
      if (file.uploadState === "ready") throw new ApiError(409, { error: "already_complete" });
      if (n !== 1) throw new ApiError(400, { error: "invalid", message: "A single-part file has one part, part 1." });
      const { file: stored } = unwrap(await a.stub.putSingle(fid, body, length));
      await audit(a, "file.upload", "file", fid, { size: stored.size });
      return c.json({ file: stored });
    }
    const part = unwrap(await a.stub.uploadPart(fid, n, body, length));
    return c.json({ part: part.part, etag: part.etag });
  });

  /** Resume state: which parts have arrived. */
  app.get("/drives/:id/uploads/:fid", async (c) => {
    const a = await accessDrive(c, c.req.param("id"), ["drive.upload"]);
    const { receivedParts, totalParts } = unwrap(await a.stub.uploadStatus(c.req.param("fid")));
    return c.json({ receivedParts, totalParts });
  });

  app.post("/drives/:id/uploads/:fid/complete", async (c) => {
    const body = await readBody(c, completeSchema, {});
    const a = await accessDrive(c, c.req.param("id"), ["drive.upload"]);
    const fid = c.req.param("fid");
    const { file } = unwrap(
      await a.stub.completeUpload(fid, {
        width: body.width ?? null,
        height: body.height ?? null,
        durationMs: body.durationMs ?? null,
      }),
    );
    await audit(a, "file.upload", "file", fid, { size: file.size });
    return c.json({ file });
  });

  app.delete("/drives/:id/uploads/:fid", async (c) => {
    const a = await accessDrive(c, c.req.param("id"), ["drive.upload"]);
    const fid = c.req.param("fid");
    unwrap(await a.stub.abortUpload(fid));
    await audit(a, "file.upload.abort", "file", fid);
    return c.json({ ok: true });
  });

  // ---- trash, restore, purge ----------------------------------------------------------------------------------------

  app.post("/drives/:id/trash", async (c) => {
    const body = await readBody(c, targetsSchema);
    const a = await accessDrive(c, c.req.param("id"), ["drive.trash"]);
    const force = c.req.query("force") === "1";
    const { trashed } = unwrap(await a.stub.trash(body, a.actor, force));
    await audit(a, "items.trash", "drive", a.id, { files: body.files, folders: body.folders, trashed });
    return c.json({ trashed });
  });

  app.post("/drives/:id/restore", async (c) => {
    const body = await readBody(c, targetsSchema);
    const a = await accessDrive(c, c.req.param("id"), ["drive.restore"]);
    const { restored, renamed } = unwrap(await a.stub.restore(body));
    await audit(a, "items.restore", "drive", a.id, { files: body.files, folders: body.folders, restored });
    return c.json({ restored, renamed });
  });

  app.delete("/drives/:id/purge", async (c) => {
    const body = await readBody(c, targetsSchema);
    const a = await accessDrive(c, c.req.param("id"), ["drive.purge"]);
    const force = c.req.query("force") === "1";
    const { purged } = unwrap(await a.stub.purge(body, force));
    await audit(a, "items.purge", "drive", a.id, { files: body.files, folders: body.folders, purged });
    return c.json({ purged });
  });

  // ---- transfer -----------------------------------------------------------------------------------------------------

  /**
   * Copies (or moves) files and folders from this drive to another. The host decides which pairs may transfer. The
   * target name clashes are checked before any bytes move, so a clash stops with 409 and nothing is copied.
   */
  app.post("/drives/:id/transfer", async (c) => {
    const body = await readBody(c, transferSchema);
    const srcNeed: DrivePermission[] = body.mode === "move" ? ["drive.copy_out", "drive.trash"] : ["drive.copy_out"];
    const src = await accessDrive(c, c.req.param("id"), srcNeed);
    const toId = body.to as DriveId;
    if (!parseDriveId(toId)) throw new ApiError(400, { error: "invalid", message: "That is not a drive id." });
    if (toId === src.id) throw new ApiError(400, { error: "invalid", message: "Choose a different drive." });
    if (!host.canTransfer(src.id, toId, body.mode)) throw new ApiError(403, { error: "transfer_not_allowed" });

    const dstNeed: DrivePermission[] = ["drive.upload"];
    if (body.folders.length > 0) dstNeed.push("drive.folder.create");
    const dst = await accessDrive(c, toId, dstNeed);
    const targetFolder = body.folder ?? null;
    if (body.files.length === 0 && body.folders.length === 0) {
      throw new ApiError(400, { error: "invalid", message: "Nothing to transfer." });
    }

    // Source tree: top-level folders with their contents, and loose top-level files (not already in a folder).
    const topFolders: TreeNode[] = [];
    for (const fid of unique(body.folders)) {
      const { path } = unwrap(await src.stub.list(fid, false));
      topFolders.push(await readTree(src.stub, fid, path[path.length - 1]?.name ?? ""));
    }
    const inTrees = new Set(flattenFiles(topFolders).map((f) => f.id));
    const looseIds = unique(body.files).filter((id) => !inTrees.has(id));
    const allIds = [...inTrees, ...looseIds];
    const exported = unwrap(await src.stub.exportFiles(allIds));
    const byId = new Map(exported.files.map((e) => [e.file.id, e]));
    const looseFiles = looseIds.map((id) => byId.get(id)!);

    // Pre-check: names clash on the target (files and folders are separate namespaces) and the quota.
    const listing = unwrap(await dst.stub.list(targetFolder, false));
    const takenFolders = new Set(listing.folders.map((f) => f.name));
    const takenFiles = new Set(listing.files.map((f) => f.name));
    for (const node of topFolders) claim(takenFolders, node.name, false);
    for (const e of looseFiles) claim(takenFiles, e.file.name, true);

    const total = allIds.reduce((sum, id) => sum + byId.get(id)!.file.size, 0);
    const refusal = quotaRefusal(await dst.stub.usage(), host.limits.quotaBytes(dst.kind), total);
    if (refusal !== null) throw new ApiError(413, { error: "quota", message: refusal });

    // Recreate the folders on the target and list what to copy, with its target folder.
    const jobs: { file: DriveFile; r2Key: string; folderId: string | null }[] = [];
    const createTree = async (node: TreeNode, parent: string | null): Promise<void> => {
      const { folder } = unwrap(await dst.stub.createFolder(parent, node.name, dst.actor));
      for (const f of node.files) jobs.push({ file: f, r2Key: byId.get(f.id)!.r2Key, folderId: folder.id });
      for (const child of node.folders) await createTree(child, folder.id);
    };
    for (const node of topFolders) await createTree(node, targetFolder);
    for (const e of looseFiles) jobs.push({ file: e.file, r2Key: e.r2Key, folderId: targetFolder });

    const bucket = c.env.DRIVE_BUCKET;
    for (const job of jobs) {
      await copyFile(bucket, dst.stub, job.file, job.r2Key, job.folderId, dst.actor, uploadLimits(dst.kind));
    }

    if (body.mode === "move") {
      if (allIds.length > 0) {
        const removed = unwrap(await src.stub.removeFilesForMove(allIds));
        await deleteObjects(bucket, [...removed.r2Keys, ...removed.thumbKeys]);
      }
      const roots = topFolders.map((f) => f.id);
      if (roots.length > 0) unwrap(await src.stub.purge({ files: [], folders: roots }, true));
    }

    const transferred = { files: jobs.length, folders: countFolders(topFolders) };
    await audit(src, "items.transfer", "drive", toId, { mode: body.mode, to: toId, ...transferred });
    await audit(dst, "items.transfer", "drive", dst.id, { mode: body.mode, from: src.id, ...transferred });
    return c.json({ transferred, mode: body.mode });
  });

  /** Reserves the file on the target, copies its bytes R2 to R2 (per part for multipart), and completes it. */
  async function copyFile(
    bucket: R2Bucket,
    dstStub: DriveStub,
    file: DriveFile,
    srcKey: string,
    folderId: string | null,
    actor: string,
    limits: UploadLimits,
  ): Promise<void> {
    const reserved = unwrap(
      await dstStub.importFile(
        {
          folderId,
          name: file.name,
          mime: file.mime,
          size: file.size,
          width: file.width,
          height: file.height,
          durationMs: file.durationMs,
        },
        actor,
        limits,
      ),
    );
    const id = reserved.file.id;
    try {
      if (reserved.uploadId === null) {
        const obj = await bucket.get(srcKey);
        if (!obj) throw new Error(`source object ${srcKey} is missing`);
        await bucket.put(reserved.r2Key, obj.body, { httpMetadata: { contentType: file.mime } });
      } else {
        for (let n = 1; n <= reserved.totalParts; n += 1) {
          const part = partRange(n, file.size, reserved.partBytes);
          const obj = await bucket.get(srcKey, { range: { offset: part.offset, length: part.length } });
          if (!obj) throw new Error(`source object ${srcKey} is missing`);
          unwrap(await dstStub.uploadPart(id, n, obj.body, part.length));
        }
      }
      unwrap(
        await dstStub.completeUpload(id, { width: file.width, height: file.height, durationMs: file.durationMs }),
      );
    } catch (err) {
      await dstStub.abortUpload(id).catch(() => undefined);
      throw err;
    }
  }

  return app;
}

/**
 * The public file route, mount-relative: `GET /:driveId/:fid/:name`. The app picks the prefix it mounts this at (Personal
 * `/public/drive`, Space `/v1/drive-public`). No session: only a file with public=1 that is ready and not in the trash,
 * and only under its own name. The DO is not initialised here (there is no host to supply the retention), so this only
 * reads.
 */
export function publicDriveApi(): Hono<{ Bindings: DriveEnv }> {
  const app = new Hono<{ Bindings: DriveEnv }>();
  app.onError((c) => errorResponse(c, c.error));

  app.get("/:driveId/:fid/:name", async (c) => {
    const rawId = c.req.param("driveId");
    if (!parseDriveId(rawId)) throw new ApiError(400, { error: "invalid", message: "That is not a drive id." });
    const stub = c.env.DRIVE_DO.get(c.env.DRIVE_DO.idFromName(rawId));
    const { file, r2Key } = unwrap(await stub.getFile(c.req.param("fid")));
    const public_ =
      file.public && file.trashedAt === null && file.uploadState === "ready" && file.name === c.req.param("name");
    if (!public_) throw new ApiError(404, { error: "not_found" });
    return sendFile(c, c.env.DRIVE_BUCKET, file, r2Key, { download: false, cache: "public, max-age=86400" });
  });

  return app;
}
