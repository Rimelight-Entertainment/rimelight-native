/**
 * Granular drive permissions (README "Permissions"). Roles are bundles of these; the host resolves a caller's roles
 * into one effective set. Pure: no I/O.
 */

export const DRIVE_PERMISSIONS = [
  "drive.view",
  "drive.download",
  "drive.upload",
  "drive.folder.create",
  "drive.rename",
  "drive.move",
  "drive.copy_out",
  "drive.tag",
  "drive.trash",
  "drive.restore",
  "drive.purge",
  "drive.public_link",
  "drive.permissions.manage",
  "drive.quota.view",
] as const;

export type DrivePermission = (typeof DRIVE_PERMISSIONS)[number];

export type DriveRole = "viewer" | "editor" | "manager" | "owner";

const VIEWER: readonly DrivePermission[] = ["drive.view", "drive.download", "drive.quota.view"];

const EDITOR: readonly DrivePermission[] = [
  ...VIEWER,
  "drive.upload",
  "drive.folder.create",
  "drive.rename",
  "drive.move",
  "drive.tag",
  "drive.trash",
  "drive.restore",
  "drive.copy_out",
];

/** Every permission, as a set. Read-only so callers cannot widen it. */
export const ALL_PERMISSIONS: ReadonlySet<DrivePermission> = new Set(DRIVE_PERMISSIONS);

/** The default role bundles. `manager` and `owner` hold everything. */
export const DEFAULT_ROLES: Readonly<Record<DriveRole, readonly DrivePermission[]>> = {
  viewer: VIEWER,
  editor: EDITOR,
  manager: DRIVE_PERMISSIONS,
  owner: DRIVE_PERMISSIONS,
};

/** The union of the given role bundles. An empty list resolves to the empty set. */
export function resolvePermissions(
  roleBundles: readonly (readonly DrivePermission[])[],
): Set<DrivePermission> {
  const out = new Set<DrivePermission>();
  for (const bundle of roleBundles) {
    for (const p of bundle) out.add(p);
  }
  return out;
}

/** True when the set holds the permission. */
export function can(set: ReadonlySet<DrivePermission>, p: DrivePermission): boolean {
  return set.has(p);
}
