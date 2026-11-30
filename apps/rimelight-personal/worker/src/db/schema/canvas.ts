import { sqliteTable, text, integer, primaryKey } from "drizzle-orm/sqlite-core";

// Canvases (Space CV.1, decisions 0045 and 0046), ported for one owner per install: no projects and no shares, so every
// row belongs to the owner (owner_id). Timestamps are epoch milliseconds. Asset bytes live in the PERSONAL_BLOB bucket.

export const canvases = sqliteTable("canvases", {
  id: text("id").primaryKey(),
  title: text("title").notNull().default("Untitled canvas"),
  ownerId: text("owner_id").notNull(),
  createdBy: text("created_by").notNull(),
  seq: integer("seq").notNull().default(0),
  createdAt: integer("created_at", { mode: "timestamp_ms" }).notNull(),
  updatedAt: integer("updated_at", { mode: "timestamp_ms" }).notNull(),
  archivedAt: integer("archived_at", { mode: "timestamp_ms" }),
});

export type Canvas = typeof canvases.$inferSelect;

export const canvasItems = sqliteTable(
  "canvas_items",
  {
    canvasId: text("canvas_id")
      .notNull()
      .references(() => canvases.id, { onDelete: "cascade" }),
    id: text("id").notNull(),
    kind: text("kind", { enum: ["Image", "Text", "Shape", "Stroke", "Frame", "Video"] }).notNull(),
    z: text("z").notNull(),
    version: integer("version").notNull().default(1),
    props: text("props", { mode: "json" })
      .$type<Record<string, unknown>>()
      .notNull()
      .$defaultFn(() => ({})),
    deleted: integer("deleted", { mode: "boolean" }).notNull().default(false),
    createdBy: text("created_by").notNull(),
    createdAt: integer("created_at", { mode: "timestamp_ms" }).notNull(),
    updatedBy: text("updated_by").notNull(),
    updatedAt: integer("updated_at", { mode: "timestamp_ms" }).notNull(),
  },
  (t) => [primaryKey({ columns: [t.canvasId, t.id] })],
);

export type CanvasItem = typeof canvasItems.$inferSelect;

export const canvasAssets = sqliteTable("canvas_assets", {
  id: text("id").primaryKey(),
  canvasId: text("canvas_id")
    .notNull()
    .references(() => canvases.id, { onDelete: "cascade" }),
  sha256: text("sha256").notNull(),
  media: text("media", { enum: ["Image", "Video"] }).notNull().default("Image"),
  mime: text("mime").notNull(),
  bytes: integer("bytes").notNull(),
  width: integer("width").notNull(),
  height: integer("height").notNull(),
  frameCount: integer("frame_count").notNull().default(1),
  fileName: text("file_name").notNull().default(""),
  sourceUrl: text("source_url").notNull().default(""),
  objectKey: text("object_key").notNull(),
  thumbKeys: text("thumb_keys", { mode: "json" })
    .$type<Record<string, string>>()
    .notNull()
    .$defaultFn(() => ({})),
  durationMs: integer("duration_ms"),
  hasAudio: integer("has_audio", { mode: "boolean" }).notNull().default(false),
  createdBy: text("created_by").notNull(),
  createdAt: integer("created_at", { mode: "timestamp_ms" }).notNull(),
});

export type CanvasAsset = typeof canvasAssets.$inferSelect;
