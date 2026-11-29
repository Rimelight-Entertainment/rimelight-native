import { sqliteTable, text, integer, uniqueIndex } from "drizzle-orm/sqlite-core";

/**
 * The mail inboxes this instance owns. A "named" inbox has its own address. The "catchall" inbox receives every
 * address on DOMAINS that has no named inbox; its row is created lazily the first time such mail arrives.
 * Addresses are stored lower-case.
 */
export const mailInboxes = sqliteTable(
  "mail_inboxes",
  {
    id: text("id").primaryKey(),
    address: text("address").notNull(),
    displayName: text("display_name"),
    kind: text("kind", { enum: ["named", "catchall"] }).notNull(),
    createdAt: integer("created_at", { mode: "timestamp" })
      .notNull()
      .$defaultFn(() => new Date()),
  },
  (t) => [uniqueIndex("mail_inboxes_address_unique").on(t.address)],
);

export type MailInbox = typeof mailInboxes.$inferSelect;
export type NewMailInbox = typeof mailInboxes.$inferInsert;
