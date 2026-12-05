import { DurableObject } from "cloudflare:workers";
import { mimeGroup, quotaRefusal, type MimeGroup } from "../media.ts";
import { partCount, R2Multipart, validatePart } from "../multipart.ts";
import type { DriveEnv, DriveFile, DriveFolder, DriveRef } from "../types.ts";
import { migrations } from "./schema.ts";

type Row = Record<string, SqlStorageValue>;

const DAY_MS = 86_400_000;
const MAX_NAME_CHARS = 255;

/** Expected refusals come back as data; each one carries what the caller needs to show it. */
export type Failure =
  | { ok: false; error: "name_taken"; suggestion: string }
  | { ok: false; error: "not_found" }
  | { ok: false; error: "quota"; message: string }
  | { ok: false; error: "referenced"; refs: DriveRef[] }
  | { ok: false; error: "invalid"; message: string };

export type Result<T extends object = object> = ({ ok: true } & T) | Failure;

/** The item ids a trash, restore or purge acts on. Folders carry their whole subtree. */
export interface Targets {
  files: string[];
  folders: string[];
}

/** The per-call limits the app passes in (the DO does not read the host). */
export interface UploadLimits {
  quotaBytes: number;
  maxFileBytes: number;
  partBytes: number;
}

export interface UploadReservation {
  file: DriveFile;
  r2Key: string;
  uploadId: string | null;
  partBytes: number;
  totalParts: number;
}

export type SearchHit<T> = T & { path: string };

const NOT_FOUND: Failure = { ok: false, error: "not_found" };
const invalid = (message: string): Failure => ({ ok: false, error: "invalid", message });
const nameTaken = (suggestion: string): Failure => ({ ok: false, error: "name_taken", suggestion });

/** The first free "name (2).ext", "name (3).ext"... Folders pass splitExt false so the whole name is the base. */
function suggestName(name: string, taken: (candidate: string) => boolean, splitExt: boolean): string {
  const dot = splitExt ? name.lastIndexOf(".") : -1;
  const base = dot > 0 ? name.slice(0, dot) : name;
  const ext = dot > 0 ? name.slice(dot) : "";
  for (let n = 2; ; n += 1) {
    const candidate = `${base} (${n})${ext}`;
    if (!taken(candidate)) return candidate;
  }
}

/** The trimmed name, or the reason it is not a valid name. */
function checkName(raw: string): { ok: true; name: string } | { ok: false; message: string } {
  const name = raw.trim();
  if (name === "") return { ok: false, message: "A name cannot be empty." };
  if (/[\\/]/.test(name)) return { ok: false, message: "A name cannot contain / or \\." };
  if (Array.from(name).length > MAX_NAME_CHARS) return { ok: false, message: `A name can be at most ${MAX_NAME_CHARS} characters.` };
  return { ok: true, name };
}

/** Applies pending migrations in order. Each migration and its version record commit together. */
function applyMigrations(storage: DurableObjectStorage): void {
  const sql = storage.sql;
  sql.exec(`CREATE TABLE IF NOT EXISTS _migrations (version INTEGER PRIMARY KEY, applied_at INTEGER NOT NULL)`);
  const current = sql.exec<{ v: number | null }>(`SELECT MAX(version) AS v FROM _migrations`).toArray()[0];
  const applied = current?.v ?? 0;
  migrations.forEach((statement, index) => {
    const version = index + 1;
    if (version <= applied) return;
    storage.transactionSync(() => {
      sql.exec(statement);
      sql.exec(`INSERT INTO _migrations (version, applied_at) VALUES (?, ?)`, version, Date.now());
    });
  });
}

/** Folder rows with `child_folder_count`: the live subfolders each folder holds. Every folder read goes through this. */
const FOLDER_SELECT = `SELECT f.*, (SELECT COUNT(*) FROM folders c WHERE c.parent_id = f.id AND c.trashed_at IS NULL) AS child_folder_count FROM folders f`;

function toFolder(r: Row): DriveFolder {
  return {
    id: r["id"] as string,
    parentId: (r["parent_id"] as string | null) ?? null,
    name: r["name"] as string,
    createdAt: r["created_at"] as number,
    createdBy: r["created_by"] as string,
    trashedAt: (r["trashed_at"] as number | null) ?? null,
    trashedBy: (r["trashed_by"] as string | null) ?? null,
    childFolderCount: r["child_folder_count"] as number,
  };
}

function toFile(r: Row, tags: string[]): DriveFile {
  return {
    id: r["id"] as string,
    folderId: (r["folder_id"] as string | null) ?? null,
    name: r["name"] as string,
    mime: r["mime"] as string,
    size: r["size"] as number,
    hasThumb: r["has_thumb"] === 1,
    width: (r["width"] as number | null) ?? null,
    height: (r["height"] as number | null) ?? null,
    durationMs: (r["duration_ms"] as number | null) ?? null,
    public: r["public"] === 1,
    createdAt: r["created_at"] as number,
    createdBy: r["created_by"] as string,
    updatedAt: r["updated_at"] as number,
    trashedAt: (r["trashed_at"] as number | null) ?? null,
    trashedBy: (r["trashed_by"] as string | null) ?? null,
    uploadState: r["upload_state"] as "pending" | "ready",
    tags,
  };
}

function toRef(r: Row): DriveRef {
  return {
    fileId: r["file_id"] as string,
    sourceKind: r["source_kind"] as string,
    sourceId: r["source_id"] as string,
    sourceTitle: r["source_title"] as string,
    createdAt: r["created_at"] as number,
  };
}

/** A JSON array for `IN (SELECT value FROM json_each(?))`, which avoids the bound-parameter limit. */
const jsonList = (ids: readonly string[]): string => JSON.stringify(ids);

/** Parts already received for an open multipart upload, as stored in uploads.parts_json. */
type PartRecord = { n: number; etag: string };

/**
 * One drive: folders, files, tags, references and open uploads for a single DriveId, in SQLite. Bytes live in R2
 * (DRIVE_BUCKET); this object only touches R2 when it purges, aborts an upload, or stores a thumbnail.
 * Expected refusals are returned as Failure values; RPC methods do not throw for them.
 */
export class DriveDO extends DurableObject<DriveEnv> {
  private readonly sql: SqlStorage;

  constructor(ctx: DurableObjectState, env: DriveEnv) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    void ctx.blockConcurrencyWhile(async () => applyMigrations(ctx.storage));
  }

  // ---- helpers -----------------------------------------------------------------------------------------------------

  private all<T extends Row = Row>(query: string, ...args: SqlStorageValue[]): T[] {
    return this.sql.exec<T>(query, ...args).toArray();
  }

  private one(query: string, ...args: SqlStorageValue[]): Row | undefined {
    return this.sql.exec(query, ...args).toArray()[0];
  }

  private driveId(): string {
    const row = this.one(`SELECT value FROM meta WHERE key = 'driveId'`);
    if (!row) throw new Error("drive is not initialised");
    return row["value"] as string;
  }

  /** "user/0b1f" for the id "user:0b1f" (the first colon becomes a slash, as in the R2 key layout). */
  private pathPart(): string {
    return this.driveId().replace(":", "/");
  }

  private objectKey(fileId: string): string {
    return `drive/${this.pathPart()}/${fileId}`;
  }

  private thumbKey(fileId: string): string {
    return `drive-thumbs/${this.pathPart()}/${fileId}.webp`;
  }

  private trashRetentionDays(): number {
    const row = this.one(`SELECT value FROM meta WHERE key = 'trashRetentionDays'`);
    return row ? Number(row["value"]) : 30;
  }

  private fileRow(id: string): Row | undefined {
    return this.one(`SELECT * FROM files WHERE id = ?`, id);
  }

  private folderRow(id: string): Row | undefined {
    return this.one(`${FOLDER_SELECT} WHERE f.id = ?`, id);
  }

  /** File rows as DriveFiles, with their tags read in one query (no per-file lookups). */
  private toFiles(rows: readonly Row[]): DriveFile[] {
    if (rows.length === 0) return [];
    const tags = new Map<string, string[]>();
    const links = this.all<{ file_id: string; tag_id: string }>(
      `SELECT file_id, tag_id FROM file_tags WHERE file_id IN (SELECT value FROM json_each(?)) ORDER BY tag_id`,
      jsonList(rows.map((r) => r["id"] as string)),
    );
    for (const link of links) {
      const list = tags.get(link.file_id);
      if (list) list.push(link.tag_id);
      else tags.set(link.file_id, [link.tag_id]);
    }
    return rows.map((r) => toFile(r, tags.get(r["id"] as string) ?? []));
  }

  private fileById(id: string): DriveFile | null {
    const row = this.fileRow(id);
    return row ? this.toFiles([row])[0]! : null;
  }

  private requireFile(id: string): DriveFile {
    const file = this.fileById(id);
    if (!file) throw new Error(`file ${id} vanished`);
    return file;
  }

  /** True for the root (null) and for a folder that exists and is not trashed. */
  private isLiveFolder(id: string | null): boolean {
    if (id === null) return true;
    const row = this.folderRow(id);
    return row !== undefined && row["trashed_at"] === null;
  }

  /** The folder and everything below it, depth first, following folders only. liveOnly skips trashed folders. */
  private subtree(rootId: string, liveOnly: boolean): string[] {
    const filter = liveOnly ? "WHERE f.trashed_at IS NULL" : "";
    return this.all<{ id: string }>(
      `WITH RECURSIVE sub(id) AS (
         SELECT ?
         UNION
         SELECT f.id FROM folders f JOIN sub ON f.parent_id = sub.id ${filter}
       )
       SELECT id FROM sub`,
      rootId,
    ).map((r) => r.id);
  }

  /** Files whose folder is one of the given folders. */
  private filesIn(folderIds: readonly string[], liveOnly: boolean): Row[] {
    const filter = liveOnly ? "AND trashed_at IS NULL" : "";
    return this.all(`SELECT * FROM files WHERE folder_id IN (SELECT value FROM json_each(?)) ${filter}`, jsonList(folderIds));
  }

  private refsOf(fileIds: readonly string[]): DriveRef[] {
    if (fileIds.length === 0) return [];
    return this.all(`SELECT * FROM refs WHERE file_id IN (SELECT value FROM json_each(?))`, jsonList(fileIds)).map(toRef);
  }

  /** Folder names from the root down to the folder itself (empty for the root). */
  private pathNames(folderId: string | null): { id: string; name: string }[] {
    const out: { id: string; name: string }[] = [];
    let cur = folderId;
    for (let guard = 0; cur !== null && guard < 10_000; guard += 1) {
      const row = this.folderRow(cur);
      if (!row) break;
      out.unshift({ id: row["id"] as string, name: row["name"] as string });
      cur = (row["parent_id"] as string | null) ?? null;
    }
    return out;
  }

  /** "Projects/Art/cat.png": the path of an item with the given parent folder and own name. */
  private textPath(parentId: string | null, name: string): string {
    return [...this.pathNames(parentId).map((p) => p.name), name].join("/");
  }

  /** True when `candidate` is `ancestor` or sits below it. */
  private isWithin(candidate: string | null, ancestor: string): boolean {
    let cur = candidate;
    for (let guard = 0; cur !== null && guard < 10_000; guard += 1) {
      if (cur === ancestor) return true;
      const row = this.folderRow(cur);
      cur = row ? ((row["parent_id"] as string | null) ?? null) : null;
    }
    return false;
  }

  /**
   * The suggested name when `name` is already taken by a live sibling (excluding `exceptId`), else null.
   * Files and folders have separate namespaces, and each is per parent folder.
   */
  private conflict(table: "folders" | "files", parentId: string | null, name: string, exceptId: string | null, splitExt: boolean): string | null {
    const parentCol = table === "folders" ? "parent_id" : "folder_id";
    const taken = (candidate: string): boolean =>
      this.one(
        `SELECT 1 AS x FROM ${table} WHERE COALESCE(${parentCol}, '') = ? AND name = ? AND trashed_at IS NULL AND id IS NOT ?`,
        parentId ?? "",
        candidate,
        exceptId,
      ) !== undefined;
    if (!taken(name)) return null;
    return suggestName(name, taken, splitExt);
  }

  /** Distinct ids in first-seen order. */
  private static unique(ids: readonly string[]): string[] {
    return [...new Set(ids)];
  }

  /** Deletes R2 objects and aborts open multipart uploads. Runs after the metadata transaction, so failures are logged. */
  private async removeBlobs(keys: string[], uploads: { key: string; uploadId: string }[]): Promise<void> {
    const bucket = this.env.DRIVE_BUCKET;
    for (const u of uploads) {
      try {
        await R2Multipart.abort(bucket, u.key, u.uploadId);
      } catch (err) {
        console.warn("drive: could not abort multipart upload", u.key, err);
      }
    }
    for (let i = 0; i < keys.length; i += 1000) {
      try {
        await bucket.delete(keys.slice(i, i + 1000));
      } catch (err) {
        console.warn("drive: could not delete objects", err);
      }
    }
  }

  // ---- drive lifecycle ---------------------------------------------------------------------------------------------

  /** Records the drive id and trash retention, and schedules the daily purge. Safe to call again. */
  async init(driveId: string, trashRetentionDays: number): Promise<Result> {
    if (!Number.isSafeInteger(trashRetentionDays) || trashRetentionDays < 1) {
      return invalid("trashRetentionDays must be a whole number of days, at least 1.");
    }
    const existing = this.one(`SELECT value FROM meta WHERE key = 'driveId'`);
    if (existing && existing["value"] !== driveId) return invalid("This object already belongs to another drive.");
    this.ctx.storage.transactionSync(() => {
      this.sql.exec(
        `INSERT INTO meta (key, value) VALUES ('driveId', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
        driveId,
      );
      this.sql.exec(
        `INSERT INTO meta (key, value) VALUES ('trashRetentionDays', ?) ON CONFLICT(key) DO UPDATE SET value = excluded.value`,
        String(trashRetentionDays),
      );
    });
    if ((await this.ctx.storage.getAlarm()) === null) {
      await this.ctx.storage.setAlarm(Date.now() + DAY_MS);
    }
    return { ok: true };
  }

  /** Bytes used: every file, including trashed and still-uploading ones. */
  usage(): number {
    return Number(this.one(`SELECT COALESCE(SUM(size), 0) AS total FROM files`)?.["total"] ?? 0);
  }

  // ---- browsing ----------------------------------------------------------------------------------------------------

  /**
   * The live contents of a folder (null is the root), with the breadcrumb path down to it. With trash=true it lists
   * the items trashed directly (not ones taken along by a trashed folder), wherever they were.
   */
  list(
    folderId: string | null,
    trash: boolean,
  ): Result<{ folders: DriveFolder[]; files: DriveFile[]; path: { id: string; name: string }[] }> {
    if (trash) {
      return {
        ok: true,
        folders: this.all(`${FOLDER_SELECT} WHERE f.trashed_at IS NOT NULL AND f.trashed_via IS NULL ORDER BY f.name COLLATE NOCASE`).map(toFolder),
        files: this.toFiles(this.all(`SELECT * FROM files WHERE trashed_at IS NOT NULL AND trashed_via IS NULL ORDER BY name COLLATE NOCASE`)),
        path: [],
      };
    }
    if (!this.isLiveFolder(folderId)) return NOT_FOUND;
    const parent = folderId ?? "";
    return {
      ok: true,
      folders: this.all(
        `${FOLDER_SELECT} WHERE COALESCE(f.parent_id, '') = ? AND f.trashed_at IS NULL ORDER BY f.name COLLATE NOCASE`,
        parent,
      ).map(toFolder),
      files: this.toFiles(
        this.all(
          `SELECT * FROM files WHERE COALESCE(folder_id, '') = ? AND trashed_at IS NULL AND upload_state = 'ready' ORDER BY name COLLATE NOCASE`,
          parent,
        ),
      ),
      path: this.pathNames(folderId),
    };
  }

  /**
   * Live, ready items whose name contains `q` (case-insensitive). `type` is a mime group; `tag` a tag id. Both
   * narrow to files, since folders have neither. Each hit carries its full path, its own name included.
   */
  search(
    q: string,
    type?: MimeGroup,
    tag?: string,
  ): Result<{ files: SearchHit<DriveFile>[]; folders: SearchHit<DriveFolder>[] }> {
    const pattern = `%${q.trim().replace(/[\\%_]/g, "\\$&")}%`;
    const tagFilter = tag === undefined ? "" : "AND EXISTS (SELECT 1 FROM file_tags t WHERE t.file_id = f.id AND t.tag_id = ?)";
    const args: SqlStorageValue[] = [pattern];
    if (tag !== undefined) args.push(tag);
    const fileRows = this.all(
      `SELECT f.* FROM files f
       WHERE f.trashed_at IS NULL AND f.upload_state = 'ready' AND f.name LIKE ? ESCAPE '\\' ${tagFilter}
       ORDER BY f.name COLLATE NOCASE`,
      ...args,
    );
    const files = this.toFiles(fileRows)
      .filter((f) => type === undefined || mimeGroup(f.mime) === type)
      .map((f) => ({ ...f, path: this.textPath(f.folderId, f.name) }));
    const folders =
      type === undefined && tag === undefined
        ? this.all(
            `${FOLDER_SELECT} WHERE f.trashed_at IS NULL AND f.name LIKE ? ESCAPE '\\' ORDER BY f.name COLLATE NOCASE`,
            pattern,
          )
            .map(toFolder)
            .map((f) => ({ ...f, path: this.textPath(f.parentId, f.name) }))
        : [];
    return { ok: true, files, folders };
  }

  // ---- folders and files -------------------------------------------------------------------------------------------

  createFolder(parentId: string | null, rawName: string, actor: string): Result<{ folder: DriveFolder }> {
    const name = checkName(rawName);
    if (!name.ok) return invalid(name.message);
    if (!this.isLiveFolder(parentId)) return NOT_FOUND;
    const suggestion = this.conflict("folders", parentId, name.name, null, false);
    if (suggestion !== null) return nameTaken(suggestion);
    const id = crypto.randomUUID();
    this.sql.exec(
      `INSERT INTO folders (id, parent_id, name, created_at, created_by) VALUES (?, ?, ?, ?, ?)`,
      id,
      parentId,
      name.name,
      Date.now(),
      actor,
    );
    return { ok: true, folder: toFolder(this.folderRow(id)!) };
  }

  /** Renames a folder and/or moves it. A folder cannot move into itself or into its own subtree. */
  updateFolder(id: string, patch: { name?: string | undefined; parentId?: string | null | undefined }): Result<{ folder: DriveFolder }> {
    const row = this.folderRow(id);
    if (!row || row["trashed_at"] !== null) return NOT_FOUND;
    let name = row["name"] as string;
    if (patch.name !== undefined) {
      const checked = checkName(patch.name);
      if (!checked.ok) return invalid(checked.message);
      name = checked.name;
    }
    const parentId = patch.parentId === undefined ? ((row["parent_id"] as string | null) ?? null) : patch.parentId;
    if (parentId !== null) {
      if (!this.isLiveFolder(parentId)) return NOT_FOUND;
      if (this.isWithin(parentId, id)) return invalid("A folder cannot be moved into itself or one of its subfolders.");
    }
    const suggestion = this.conflict("folders", parentId, name, id, false);
    if (suggestion !== null) return nameTaken(suggestion);
    this.sql.exec(`UPDATE folders SET name = ?, parent_id = ? WHERE id = ?`, name, parentId, id);
    return { ok: true, folder: toFolder(this.folderRow(id)!) };
  }

  /** Renames, moves, retags or (un)publishes a file. Tags are replaced as a set; the caller has validated them. */
  updateFile(
    id: string,
    patch: { name?: string | undefined; folderId?: string | null | undefined; tags?: string[] | undefined; public?: boolean | undefined },
  ): Result<{ file: DriveFile }> {
    const row = this.fileRow(id);
    if (!row || row["trashed_at"] !== null) return NOT_FOUND;
    let name = row["name"] as string;
    if (patch.name !== undefined) {
      const checked = checkName(patch.name);
      if (!checked.ok) return invalid(checked.message);
      name = checked.name;
    }
    const folderId = patch.folderId === undefined ? ((row["folder_id"] as string | null) ?? null) : patch.folderId;
    if (!this.isLiveFolder(folderId)) return NOT_FOUND;
    const suggestion = this.conflict("files", folderId, name, id, true);
    if (suggestion !== null) return nameTaken(suggestion);

    this.ctx.storage.transactionSync(() => {
      this.sql.exec(
        `UPDATE files SET name = ?, folder_id = ?, public = ?, updated_at = ? WHERE id = ?`,
        name,
        folderId,
        patch.public === undefined ? (row["public"] as number) : patch.public ? 1 : 0,
        Date.now(),
        id,
      );
      if (patch.tags !== undefined) {
        this.sql.exec(`DELETE FROM file_tags WHERE file_id = ?`, id);
        for (const tag of new Set(patch.tags)) {
          this.sql.exec(`INSERT INTO file_tags (file_id, tag_id) VALUES (?, ?)`, id, tag);
        }
      }
    });
    return { ok: true, file: this.requireFile(id) };
  }

  getFile(fileId: string): Result<{ file: DriveFile; r2Key: string }> {
    const row = this.fileRow(fileId);
    if (!row) return NOT_FOUND;
    return { ok: true, file: this.toFiles([row])[0]!, r2Key: row["r2_key"] as string };
  }

  // ---- trash, restore, purge ---------------------------------------------------------------------------------------

  /**
   * Moves items to the trash. A trashed folder takes its live contents along (marked with trashed_via). Refused with
   * the references when an affected file is referenced, unless `force`. Already-trashed items are skipped.
   */
  trash(targets: Targets, actor: string, force: boolean): Result<{ trashed: { files: number; folders: number } }> {
    const folderRoots: string[] = [];
    for (const id of DriveDO.unique(targets.folders)) {
      const row = this.folderRow(id);
      if (!row) return NOT_FOUND;
      if (row["trashed_at"] === null) folderRoots.push(id);
    }
    const fileRoots: string[] = [];
    for (const id of DriveDO.unique(targets.files)) {
      const row = this.fileRow(id);
      if (!row) return NOT_FOUND;
      if (row["trashed_at"] === null) fileRoots.push(id);
    }

    const folderSet = new Set<string>();
    for (const root of folderRoots) for (const f of this.subtree(root, true)) folderSet.add(f);
    const fileSet = new Set<string>(fileRoots);
    for (const row of this.filesIn([...folderSet], true)) fileSet.add(row["id"] as string);

    if (!force) {
      const refs = this.refsOf([...fileSet]);
      if (refs.length > 0) return { ok: false, error: "referenced", refs };
    }

    const now = Date.now();
    this.ctx.storage.transactionSync(() => {
      for (const id of fileRoots) {
        this.sql.exec(
          `UPDATE files SET trashed_at = ?, trashed_by = ?, trashed_via = NULL WHERE id = ? AND trashed_at IS NULL`,
          now,
          actor,
          id,
        );
      }
      for (const root of folderRoots) {
        if (this.folderRow(root)?.["trashed_at"] !== null) continue;
        const live = this.subtree(root, true);
        for (const id of live) {
          this.sql.exec(
            `UPDATE folders SET trashed_at = ?, trashed_by = ?, trashed_via = ? WHERE id = ?`,
            now,
            actor,
            id === root ? null : root,
            id,
          );
        }
        this.sql.exec(
          `UPDATE files SET trashed_at = ?, trashed_by = ?, trashed_via = ?
           WHERE trashed_at IS NULL AND folder_id IN (SELECT value FROM json_each(?))`,
          now,
          actor,
          root,
          jsonList(live),
        );
      }
    });
    return { ok: true, trashed: { files: fileSet.size, folders: folderSet.size } };
  }

  /**
   * Brings trashed items back. Items taken along by a folder come back with it. An item whose folder is gone or still
   * trashed goes to the root. A name that now clashes is renamed to the first free suggestion (reported in `renamed`).
   */
  restore(targets: Targets): Result<{ restored: { files: number; folders: number }; renamed: { id: string; from: string; to: string }[] }> {
    const folderRoots: string[] = [];
    for (const id of DriveDO.unique(targets.folders)) {
      const row = this.folderRow(id);
      if (!row) return NOT_FOUND;
      if (row["trashed_at"] !== null) folderRoots.push(id);
    }
    const fileRoots: string[] = [];
    for (const id of DriveDO.unique(targets.files)) {
      const row = this.fileRow(id);
      if (!row) return NOT_FOUND;
      if (row["trashed_at"] !== null) fileRoots.push(id);
    }

    const restoredFolders: string[] = [];
    const restoredFiles: string[] = [];
    const renamed: { id: string; from: string; to: string }[] = [];

    this.ctx.storage.transactionSync(() => {
      // A parent is live after the restore when it is live now, or is being restored (directly or along with its root).
      const restoring = new Set(folderRoots);
      const liveAfter = (id: string | null): boolean => {
        if (id === null || restoring.has(id)) return true;
        const row = this.folderRow(id);
        if (!row) return false;
        return row["trashed_at"] === null || restoring.has(row["trashed_via"] as string);
      };
      const rootTargets = folderRoots.map((id) => {
        const parent = (this.folderRow(id)?.["parent_id"] as string | null | undefined) ?? null;
        return { id, parent: liveAfter(parent) ? parent : null };
      });
      const fileTargets = fileRoots.map((id) => {
        const folder = (this.fileRow(id)?.["folder_id"] as string | null | undefined) ?? null;
        return { id, folder: liveAfter(folder) ? folder : null };
      });

      // Each item is parented and renamed before it is un-trashed: a live sibling with its name would otherwise
      // violate the unique index on live names.
      const restoreFolder = (id: string, parent: string | null): void => {
        const row = this.folderRow(id);
        if (!row) return;
        const name = row["name"] as string;
        this.sql.exec(`UPDATE folders SET parent_id = ? WHERE id = ?`, parent, id);
        const suggestion = this.conflict("folders", parent, name, id, false);
        if (suggestion !== null) {
          this.sql.exec(`UPDATE folders SET name = ? WHERE id = ?`, suggestion, id);
          renamed.push({ id, from: name, to: suggestion });
        }
        this.sql.exec(`UPDATE folders SET trashed_at = NULL, trashed_by = NULL, trashed_via = NULL WHERE id = ?`, id);
        restoredFolders.push(id);
      };
      const restoreFile = (id: string, folder: string | null): void => {
        const row = this.fileRow(id);
        if (!row) return;
        const name = row["name"] as string;
        this.sql.exec(`UPDATE files SET folder_id = ? WHERE id = ?`, folder, id);
        const suggestion = this.conflict("files", folder, name, id, true);
        if (suggestion !== null) {
          this.sql.exec(`UPDATE files SET name = ? WHERE id = ?`, suggestion, id);
          renamed.push({ id, from: name, to: suggestion });
        }
        this.sql.exec(`UPDATE files SET trashed_at = NULL, trashed_by = NULL, trashed_via = NULL WHERE id = ?`, id);
        restoredFiles.push(id);
      };

      for (const { id, parent } of rootTargets) {
        // What the folder took along: read before the trash marks are cleared.
        const members = this.all<{ id: string; parent_id: string | null }>(
          `SELECT id, parent_id FROM folders WHERE trashed_via = ?`,
          id,
        );
        const memberFiles = this.all<{ id: string; folder_id: string | null }>(`SELECT id, folder_id FROM files WHERE trashed_via = ?`, id);
        restoreFolder(id, parent);
        for (const m of members) restoreFolder(m.id, (m.parent_id as string | null) ?? null);
        for (const f of memberFiles) restoreFile(f.id, (f.folder_id as string | null) ?? null);
      }
      for (const { id, folder } of fileTargets) restoreFile(id, folder);
    });
    return {
      ok: true,
      restored: { files: restoredFiles.length, folders: restoredFolders.length },
      renamed,
    };
  }

  /**
   * Deletes items for good: their rows, tags, references and upload records, and their R2 objects and thumbnails.
   * Folders take their whole subtree. Refused with the references unless `force` (the retention purge passes it).
   */
  async purge(targets: Targets, force = false): Promise<Result<{ purged: { files: number; folders: number } }>> {
    const folderSet = new Set<string>();
    for (const id of DriveDO.unique(targets.folders)) {
      if (this.folderRow(id)) for (const f of this.subtree(id, false)) folderSet.add(f);
    }
    const fileSet = new Set<string>();
    for (const id of DriveDO.unique(targets.files)) if (this.fileRow(id)) fileSet.add(id);
    for (const row of this.filesIn([...folderSet], false)) fileSet.add(row["id"] as string);
    const fileIds = [...fileSet];

    if (!force) {
      const refs = this.refsOf(fileIds);
      if (refs.length > 0) return { ok: false, error: "referenced", refs };
    }

    const files = fileIds.map((id) => this.fileRow(id)).filter((r): r is Row => r !== undefined);
    const uploads = this.all(`SELECT * FROM uploads WHERE file_id IN (SELECT value FROM json_each(?))`, jsonList(fileIds));
    const uploadKeys = uploads.map((u) => {
      const file = files.find((f) => f["id"] === u["file_id"]);
      return { key: (file?.["r2_key"] as string) ?? "", uploadId: u["r2_upload_id"] as string };
    });

    this.ctx.storage.transactionSync(() => {
      const ids = jsonList(fileIds);
      this.sql.exec(`DELETE FROM refs WHERE file_id IN (SELECT value FROM json_each(?))`, ids);
      this.sql.exec(`DELETE FROM file_tags WHERE file_id IN (SELECT value FROM json_each(?))`, ids);
      this.sql.exec(`DELETE FROM uploads WHERE file_id IN (SELECT value FROM json_each(?))`, ids);
      this.sql.exec(`DELETE FROM files WHERE id IN (SELECT value FROM json_each(?))`, ids);
      this.sql.exec(`DELETE FROM folders WHERE id IN (SELECT value FROM json_each(?))`, jsonList([...folderSet]));
    });

    const keys: string[] = [];
    for (const f of files) {
      keys.push(f["r2_key"] as string);
      if (f["has_thumb"] === 1) keys.push(this.thumbKey(f["id"] as string));
    }
    await this.removeBlobs(keys, uploadKeys.filter((u) => u.key !== ""));
    return { ok: true, purged: { files: fileIds.length, folders: folderSet.size } };
  }

  /** Daily: purges what has been in the trash longer than the retention, then schedules the next run. */
  override async alarm(): Promise<void> {
    const cutoff = Date.now() - this.trashRetentionDays() * DAY_MS;
    const folders = this.all<{ id: string }>(`SELECT id FROM folders WHERE trashed_via IS NULL AND trashed_at < ?`, cutoff).map((r) => r.id);
    const files = this.all<{ id: string }>(`SELECT id FROM files WHERE trashed_via IS NULL AND trashed_at < ?`, cutoff).map((r) => r.id);
    if (folders.length > 0 || files.length > 0) await this.purge({ files, folders }, true);
    await this.ctx.storage.setAlarm(Date.now() + DAY_MS);
  }

  // ---- uploads -----------------------------------------------------------------------------------------------------

  /** Validates a new file, reserves its row (and its quota), and opens an R2 multipart upload when it is larger than a part. */
  private async reserve(
    input: { folderId: string | null; name: string; size: number; mime: string; width?: number | null; height?: number | null; durationMs?: number | null },
    actor: string,
    limits: UploadLimits,
  ): Promise<Result<UploadReservation>> {
    const name = checkName(input.name);
    if (!name.ok) return invalid(name.message);
    const mime = input.mime.trim() === "" ? "application/octet-stream" : input.mime.trim();
    if (mime.length > 255) return invalid("The file type is too long.");
    if (!Number.isSafeInteger(input.size) || input.size < 0) return invalid("The file size must be a whole number of bytes.");
    if (input.size > limits.maxFileBytes) return invalid(`A file can be at most ${limits.maxFileBytes} bytes.`);
    if (!this.isLiveFolder(input.folderId)) return NOT_FOUND;
    const suggestion = this.conflict("files", input.folderId, name.name, null, true);
    if (suggestion !== null) return nameTaken(suggestion);
    const refusal = quotaRefusal(this.usage(), limits.quotaBytes, input.size);
    if (refusal !== null) return { ok: false, error: "quota", message: refusal };

    const id = crypto.randomUUID();
    const r2Key = this.objectKey(id);
    const now = Date.now();
    const totalParts = partCount(input.size, limits.partBytes);
    const multipart = input.size > limits.partBytes;

    // The row (and so the quota reservation and the name) is written in the same synchronous step as the checks.
    this.sql.exec(
      `INSERT INTO files (id, folder_id, name, mime, size, r2_key, has_thumb, width, height, duration_ms, public,
                          created_at, created_by, updated_at, upload_state)
       VALUES (?, ?, ?, ?, ?, ?, 0, ?, ?, ?, 0, ?, ?, ?, 'pending')`,
      id,
      input.folderId,
      name.name,
      mime,
      input.size,
      r2Key,
      input.width ?? null,
      input.height ?? null,
      input.durationMs ?? null,
      now,
      actor,
      now,
    );

    let uploadId: string | null = null;
    if (multipart) {
      try {
        uploadId = await R2Multipart.begin(this.env.DRIVE_BUCKET, r2Key, mime);
      } catch (err) {
        this.sql.exec(`DELETE FROM files WHERE id = ?`, id);
        throw err;
      }
      this.sql.exec(
        `INSERT INTO uploads (file_id, r2_upload_id, part_bytes, total_parts, parts_json, created_at) VALUES (?, ?, ?, ?, '[]', ?)`,
        id,
        uploadId,
        limits.partBytes,
        totalParts,
        now,
      );
    }
    return { ok: true, file: this.requireFile(id), r2Key, uploadId, partBytes: limits.partBytes, totalParts };
  }

  /** Starts an upload. A file up to partBytes is sent in one PUT (uploadId null); a larger one in parts. */
  beginUpload(
    input: { folderId: string | null; name: string; size: number; mime: string },
    actor: string,
    limits: UploadLimits,
  ): Promise<Result<UploadReservation>> {
    return this.reserve(input, actor, limits);
  }

  /** Reserves a file that another drive is sending over, with its metadata already known. The caller then uploads and completes. */
  importFile(
    input: { folderId: string | null; name: string; mime: string; size: number; width?: number | null; height?: number | null; durationMs?: number | null },
    actor: string,
    limits: UploadLimits,
  ): Promise<Result<UploadReservation>> {
    return this.reserve(input, actor, limits);
  }

  /** Stores one part of a multipart upload. The part must be the size the file layout requires. */
  async uploadPart(fileId: string, n: number, body: ReadableStream | ArrayBuffer, length: number): Promise<Result<{ part: number; etag: string }>> {
    const file = this.fileRow(fileId);
    if (!file || file["trashed_at"] !== null) return NOT_FOUND;
    const up = this.one(`SELECT * FROM uploads WHERE file_id = ?`, fileId);
    if (!up) return invalid("This file has no multipart upload open.");
    const problem = validatePart(n, length, file["size"] as number, up["part_bytes"] as number);
    if (problem !== null) return invalid(problem);

    const { etag } = await R2Multipart.uploadPart(
      this.env.DRIVE_BUCKET,
      file["r2_key"] as string,
      up["r2_upload_id"] as string,
      n,
      body,
    );
    // Read and write the part list in one synchronous step, after the await, so concurrent parts do not lose records.
    const parts = this.partsOf(fileId).filter((p) => p.n !== n);
    parts.push({ n, etag });
    parts.sort((a, b) => a.n - b.n);
    this.sql.exec(`UPDATE uploads SET parts_json = ? WHERE file_id = ?`, JSON.stringify(parts), fileId);
    return { ok: true, part: n, etag };
  }

  private partsOf(fileId: string): PartRecord[] {
    const row = this.one(`SELECT parts_json FROM uploads WHERE file_id = ?`, fileId);
    return row ? (JSON.parse(row["parts_json"] as string) as PartRecord[]) : [];
  }

  /** Stores a whole file in one PUT (a file no larger than a part) and marks it ready. */
  async putSingle(fileId: string, body: ReadableStream | ArrayBuffer, length: number): Promise<Result<{ file: DriveFile }>> {
    const file = this.fileRow(fileId);
    if (!file || file["trashed_at"] !== null) return NOT_FOUND;
    if (this.one(`SELECT 1 AS x FROM uploads WHERE file_id = ?`, fileId)) return invalid("This file is uploaded in parts.");
    if (length !== (file["size"] as number)) {
      return invalid(`The file must be ${file["size"] as number} bytes but is ${length}.`);
    }
    await this.env.DRIVE_BUCKET.put(file["r2_key"] as string, body, {
      httpMetadata: { contentType: file["mime"] as string },
    });
    this.sql.exec(`UPDATE files SET upload_state = 'ready', updated_at = ? WHERE id = ?`, Date.now(), fileId);
    return { ok: true, file: this.requireFile(fileId) };
  }

  /** Which parts have arrived, so an interrupted upload can resume. */
  uploadStatus(fileId: string): Result<{ receivedParts: number[]; totalParts: number }> {
    if (!this.fileRow(fileId)) return NOT_FOUND;
    const up = this.one(`SELECT total_parts FROM uploads WHERE file_id = ?`, fileId);
    return {
      ok: true,
      receivedParts: this.partsOf(fileId).map((p) => p.n).sort((a, b) => a - b),
      totalParts: up ? (up["total_parts"] as number) : 0,
    };
  }

  /**
   * Finishes an upload and marks the file ready. A multipart upload must have every part. A single-PUT file
   * (or one streamed by an import) must already be in R2 at its full size. Idempotent for a ready file.
   */
  async completeUpload(
    fileId: string,
    meta?: { width?: number | null; height?: number | null; durationMs?: number | null },
  ): Promise<Result<{ file: DriveFile }>> {
    const file = this.fileRow(fileId);
    if (!file || file["trashed_at"] !== null) return NOT_FOUND;
    const up = this.one(`SELECT * FROM uploads WHERE file_id = ?`, fileId);
    const key = file["r2_key"] as string;
    const bucket = this.env.DRIVE_BUCKET;

    if (up) {
      const parts = this.partsOf(fileId).sort((a, b) => a.n - b.n);
      const have = new Set(parts.map((p) => p.n));
      const missing: number[] = [];
      for (let n = 1; n <= (up["total_parts"] as number); n += 1) if (!have.has(n)) missing.push(n);
      if (missing.length > 0) return invalid(`Parts still missing: ${missing.join(", ")}.`);
      await R2Multipart.complete(
        bucket,
        key,
        up["r2_upload_id"] as string,
        parts.map((p) => ({ partNumber: p.n, etag: p.etag })),
      );
    } else if (file["upload_state"] !== "ready") {
      const head = await bucket.head(key);
      if (!head) return invalid("The file has not been uploaded yet.");
      if (head.size !== (file["size"] as number)) {
        return invalid(`The uploaded file is ${head.size} bytes but should be ${file["size"] as number}.`);
      }
    }

    this.ctx.storage.transactionSync(() => {
      this.sql.exec(
        `UPDATE files SET upload_state = 'ready', updated_at = ?,
           width = COALESCE(?, width), height = COALESCE(?, height), duration_ms = COALESCE(?, duration_ms)
         WHERE id = ?`,
        Date.now(),
        meta?.width ?? null,
        meta?.height ?? null,
        meta?.durationMs ?? null,
        fileId,
      );
      this.sql.exec(`DELETE FROM uploads WHERE file_id = ?`, fileId);
    });
    return { ok: true, file: this.requireFile(fileId) };
  }

  /** Abandons a pending upload: aborts its multipart upload and removes the file row. Ready files are not abandoned. */
  async abortUpload(fileId: string): Promise<Result> {
    const file = this.fileRow(fileId);
    if (!file) return NOT_FOUND;
    if (file["upload_state"] === "ready") return invalid("The upload is already complete.");
    const up = this.one(`SELECT r2_upload_id FROM uploads WHERE file_id = ?`, fileId);
    const key = file["r2_key"] as string;
    this.ctx.storage.transactionSync(() => {
      this.sql.exec(`DELETE FROM uploads WHERE file_id = ?`, fileId);
      this.sql.exec(`DELETE FROM file_tags WHERE file_id = ?`, fileId);
      this.sql.exec(`DELETE FROM files WHERE id = ?`, fileId);
    });
    await this.removeBlobs(up ? [] : [key], up ? [{ key, uploadId: up["r2_upload_id"] as string }] : []);
    return { ok: true };
  }

  /** Stores a thumbnail (webp, made by the client) and records it on the file. */
  async setThumb(fileId: string, bytes: ArrayBuffer): Promise<Result> {
    if (!this.fileRow(fileId)) return NOT_FOUND;
    await this.env.DRIVE_BUCKET.put(this.thumbKey(fileId), bytes, { httpMetadata: { contentType: "image/webp" } });
    this.sql.exec(`UPDATE files SET has_thumb = 1 WHERE id = ?`, fileId);
    return { ok: true };
  }

  // ---- references --------------------------------------------------------------------------------------------------

  addRef(fileId: string, ref: { sourceKind: string; sourceId: string; sourceTitle: string }): Result<{ ref: DriveRef }> {
    if (!this.fileRow(fileId)) return NOT_FOUND;
    this.sql.exec(
      `INSERT INTO refs (file_id, source_kind, source_id, source_title, created_at) VALUES (?, ?, ?, ?, ?)
       ON CONFLICT(file_id, source_kind, source_id) DO UPDATE SET source_title = excluded.source_title`,
      fileId,
      ref.sourceKind,
      ref.sourceId,
      ref.sourceTitle,
      Date.now(),
    );
    const row = this.one(`SELECT * FROM refs WHERE file_id = ? AND source_kind = ? AND source_id = ?`, fileId, ref.sourceKind, ref.sourceId);
    return { ok: true, ref: toRef(row!) };
  }

  removeRef(fileId: string, source: { sourceKind: string; sourceId: string }): Result {
    this.sql.exec(`DELETE FROM refs WHERE file_id = ? AND source_kind = ? AND source_id = ?`, fileId, source.sourceKind, source.sourceId);
    return { ok: true };
  }

  listRefs(fileId: string): DriveRef[] {
    return this.refsOf([fileId]);
  }

  // ---- transfers ---------------------------------------------------------------------------------------------------

  /** The ready, live files of a transfer, with their R2 keys, for the API to stream into another drive. */
  exportFiles(fileIds: string[]): Result<{ files: { file: DriveFile; r2Key: string }[] }> {
    const rows: Row[] = [];
    for (const id of DriveDO.unique(fileIds)) {
      const row = this.fileRow(id);
      if (!row || row["trashed_at"] !== null || row["upload_state"] !== "ready") return NOT_FOUND;
      rows.push(row);
    }
    const files = this.toFiles(rows);
    return { ok: true, files: rows.map((row, i) => ({ file: files[i]!, r2Key: row["r2_key"] as string })) };
  }

  /**
   * Deletes the rows of files that moved to another drive. The R2 objects are returned for the caller to delete once the
   * copy is safe; open multipart uploads are aborted here because nothing will complete them.
   */
  async removeFilesForMove(fileIds: string[]): Promise<Result<{ r2Keys: string[]; thumbKeys: string[] }>> {
    const rows = DriveDO.unique(fileIds)
      .map((id) => this.fileRow(id))
      .filter((r): r is Row => r !== undefined);
    const ids = jsonList(rows.map((r) => r["id"] as string));
    const uploads = this.all(`SELECT * FROM uploads WHERE file_id IN (SELECT value FROM json_each(?))`, ids);
    this.ctx.storage.transactionSync(() => {
      this.sql.exec(`DELETE FROM refs WHERE file_id IN (SELECT value FROM json_each(?))`, ids);
      this.sql.exec(`DELETE FROM file_tags WHERE file_id IN (SELECT value FROM json_each(?))`, ids);
      this.sql.exec(`DELETE FROM uploads WHERE file_id IN (SELECT value FROM json_each(?))`, ids);
      this.sql.exec(`DELETE FROM files WHERE id IN (SELECT value FROM json_each(?))`, ids);
    });
    const abort = uploads.map((u) => {
      const row = rows.find((r) => r["id"] === u["file_id"]);
      return { key: (row?.["r2_key"] as string) ?? "", uploadId: u["r2_upload_id"] as string };
    });
    await this.removeBlobs([], abort.filter((a) => a.key !== ""));
    return {
      ok: true,
      r2Keys: rows.map((r) => r["r2_key"] as string),
      thumbKeys: rows.filter((r) => r["has_thumb"] === 1).map((r) => this.thumbKey(r["id"] as string)),
    };
  }
}
