import { sqliteTable, text, integer, primaryKey, uniqueIndex, index } from "drizzle-orm/sqlite-core";

// The drive's D1 tables (the files themselves live in the DriveDO and R2). Timestamps are epoch milliseconds.

/** A named bundle of drive permissions. `permissions` is a JSON array of DRIVE_PERMISSIONS names. */
export const roles = sqliteTable("roles", {
  id: text("id").primaryKey(),
  name: text("name").notNull(),
  permissions: text("permissions", { mode: "json" }).$type<string[]>().notNull(),
  builtIn: integer("built_in", { mode: "boolean" }).notNull().default(false),
});

/** Grants a role to a user for a scope: a DriveId, or "*" for every drive. */
export const roleAssignments = sqliteTable(
  "role_assignments",
  {
    userId: text("user_id").notNull(),
    scope: text("scope").notNull(),
    roleId: text("role_id")
      .notNull()
      .references(() => roles.id, { onDelete: "cascade" }),
  },
  (t) => [primaryKey({ columns: [t.userId, t.scope, t.roleId] })],
);

/** A tag files can carry. Files store the tag's id; the name and colour are for display. */
export const driveTags = sqliteTable(
  "drive_tags",
  {
    id: text("id").primaryKey(),
    name: text("name").notNull(),
    color: text("color").notNull(),
    sort: integer("sort").notNull().default(0),
  },
  (t) => [uniqueIndex("drive_tags_name_unique").on(t.name)],
);

/**
 * The audit log (packages/audit, see the audit section of src/audit.ts). Append-only, enforced by triggers in 0006_audit.
 * `seq`, `prev_hash` and `hash` are the hash chain; a legacy row has no hash (genesis).
 */
export const auditEvents = sqliteTable(
  "audit_events",
  {
    id: text("id").primaryKey(),
    at: integer("at", { mode: "timestamp_ms" }).notNull(),
    seq: integer("seq"),
    actorId: text("actor_id"),
    area: text("area").notNull(),
    action: text("action").notNull(),
    targetKind: text("target_kind").notNull(),
    targetId: text("target_id").notNull(),
    scope: text("scope"),
    detail: text("detail", { mode: "json" }).$type<Record<string, unknown>>().notNull().$defaultFn(() => ({})),
    ip: text("ip"),
    userAgent: text("user_agent"),
    requestId: text("request_id"),
    prevHash: text("prev_hash"),
    hash: text("hash"),
  },
  (t) => [
    index("audit_events_area_at_idx").on(t.area, t.at),
    uniqueIndex("audit_events_seq_unique").on(t.seq),
    index("audit_events_actor_at_idx").on(t.actorId, t.at),
    index("audit_events_target_at_idx").on(t.targetKind, t.targetId, t.at),
    index("audit_events_at_id_idx").on(t.at, t.id),
  ],
);

/** Which purge is running: the delete trigger only allows a delete while the 'purge' row is 'on'. */
export const auditControl = sqliteTable("audit_control", {
  key: text("key").primaryKey(),
  value: text("value"),
});

/** The audit settings (retention, read logging, alert rules, schedules), one JSON row. */
export const auditSettings = sqliteTable("audit_settings", {
  id: integer("id").primaryKey(),
  value: text("value", { mode: "json" }).$type<Record<string, unknown>>().notNull(),
  updatedAt: integer("updated_at", { mode: "timestamp_ms" }),
});

export type Role = typeof roles.$inferSelect;
export type DriveTag = typeof driveTags.$inferSelect;
export type AuditEventRow = typeof auditEvents.$inferSelect;
