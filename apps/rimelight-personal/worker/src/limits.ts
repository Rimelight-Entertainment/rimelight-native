import type { DriveLimits } from "@rimelight/drive";

const MIB = 1024 * 1024;
const GIB = 1024 * MIB;

/**
 * The central per-app limits. Personal is single-user, so the one user drive gets the whole quota; the other drive
 * kinds do not exist here and have no quota.
 */
export const DRIVE_LIMITS: DriveLimits = {
  quotaBytes: (kind) => (kind === "user" ? 500 * GIB : 0),
  maxFileBytes: 5 * GIB,
  partBytes: 50 * MIB,
  trashRetentionDays: 30,
};

/** The canvas quota: the bytes of all canvas assets, across every canvas of the owner. */
export const CANVAS_QUOTA_BYTES = 10 * GIB;
