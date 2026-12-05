import type { Context } from "hono";
import type { DriveDO } from "./drive-do/index.ts";
import type { DrivePermission } from "./permissions.ts";

export type DriveKind = "user" | "project" | "org";

/** A drive's identity: "<kind>:<subject>", e.g. "user:0b1f...", "project:<uuid>", "org:org". */
export type DriveId = `${DriveKind}:${string}`;

const DRIVE_KINDS: readonly DriveKind[] = ["user", "project", "org"];

/** Splits a DriveId into its kind and subject; null when the kind is unknown or the subject is empty. */
export function parseDriveId(id: string): { kind: DriveKind; subject: string } | null {
  const at = id.indexOf(":");
  if (at < 0) return null;
  const kind = id.slice(0, at);
  const subject = id.slice(at + 1);
  if (subject === "" || !(DRIVE_KINDS as readonly string[]).includes(kind)) return null;
  return { kind: kind as DriveKind, subject };
}

/** Builds a DriveId from its kind and subject. */
export function formatDriveId(kind: DriveKind, subject: string): DriveId {
  return `${kind}:${subject}`;
}

/** Limits the app configures in its limits.ts. The module never hardcodes these. */
export interface DriveLimits {
  quotaBytes(kind: DriveKind): number;
  maxFileBytes: number;
  partBytes: number;
  trashRetentionDays: number;
}

/** A folder row as the API returns it. Timestamps are epoch milliseconds. */
export interface DriveFolder {
  id: string;
  parentId: string | null;
  name: string;
  createdAt: number;
  createdBy: string;
  trashedAt: number | null;
  trashedBy: string | null;
  /** Live subfolders directly under this folder. Zero means the folder has nothing to expand. */
  childFolderCount: number;
}

/** A file row as the API returns it. */
export interface DriveFile {
  id: string;
  folderId: string | null;
  name: string;
  mime: string;
  size: number;
  hasThumb: boolean;
  width: number | null;
  height: number | null;
  durationMs: number | null;
  public: boolean;
  createdAt: number;
  createdBy: string;
  updatedAt: number;
  trashedAt: number | null;
  trashedBy: string | null;
  uploadState: "pending" | "ready";
  /** Tag ids on the file, sorted. */
  tags: string[];
}

/** A reference from another item (a page, doc, issue, canvas...) to a file. */
export interface DriveRef {
  fileId: string;
  sourceKind: string;
  sourceId: string;
  sourceTitle: string;
  createdAt: number;
}

export interface AuditEvent {
  driveId: DriveId;
  actorId: string;
  action: string;
  targetKind: "file" | "folder" | "drive";
  targetId: string;
  detail?: Record<string, unknown>;
}

/** Bindings for the drive. Apps bind their R2 bucket a second time as DRIVE_BUCKET for the DO. */
export interface DriveEnv {
  DRIVE_DO: DurableObjectNamespace<DriveDO>;
  DRIVE_BUCKET: R2Bucket;
}

/** What each app implements: identity, permissions, tags, transfers, audit, limits and storage. */
export interface DriveHost {
  actorId(c: Context): string;
  permissions(c: Context, driveId: DriveId): Promise<Set<DrivePermission>>;
  listDrives(c: Context): Promise<{ id: DriveId; title: string }[]>;
  validTags(driveId: DriveId): Promise<string[]>;
  canTransfer(from: DriveId, to: DriveId, mode: "copy" | "move"): boolean;
  audit(e: AuditEvent): Promise<void>;
  limits: DriveLimits;
}
