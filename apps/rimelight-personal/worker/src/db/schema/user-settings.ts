import { sqliteTable, text, integer } from "drizzle-orm/sqlite-core";

export const userSettings = sqliteTable("user_settings", {
  userId: text("user_id").primaryKey(),
  /** An IANA time zone name. Null means UTC. */
  timezone: text("timezone"),
  displayName: text("display_name"),
  avatarUrl: text("avatar_url"),
  presence: text("presence", { enum: ["online", "away", "busy"] }).notNull().default("online"),
  theme: text("theme", { enum: ["system", "light", "dark"] }).notNull().default("system"),
  language: text("language", { enum: ["en", "pt"] }).notNull().default("en"),
  zoom: integer("zoom").notNull().default(100),
  notifyTasks: integer("notify_tasks", { mode: "boolean" }).notNull().default(true),
  notifyInbox: integer("notify_inbox", { mode: "boolean" }).notNull().default(true),
  notifyDigest: integer("notify_digest", { mode: "boolean" }).notNull().default(true),
});

export type UserSettings = typeof userSettings.$inferSelect;
